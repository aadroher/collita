//! Manually-maintained YAML log of leave requests (`data/leave_requests.yaml`).
//! Replaces the BambooHR iCal feed as the source of PTO data.
//!
//! Approved requests subtract from expected hours and paint a coloured band on
//! the chart. Pending requests don't change expected hours; they only paint a
//! faded band so the chart shows what's still tentatively planned.

use std::collections::HashMap;
use std::path::Path;

use anyhow::{anyhow, bail, Context, Result};
use chrono::NaiveDate;
use serde::Deserialize;

/// Categories used to colour leave bands on the chart.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LeaveBucket {
    Annual,
    Sick,
    Compassionate,
    Parental,
    Other,
}

impl LeaveBucket {
    pub fn label(self) -> &'static str {
        match self {
            LeaveBucket::Annual => "Annual leave",
            LeaveBucket::Sick => "Sick leave",
            LeaveBucket::Compassionate => "Compassionate leave",
            LeaveBucket::Parental => "Parental leave",
            LeaveBucket::Other => "Other leave",
        }
    }
}

/// One YAML entry. The `days:` field in the YAML is informational (the
/// human-readable working-day count Bamboo shows); per-day hours are derived
/// from `start..=end` and `hours_per_workday`, so it isn't parsed here.
#[derive(Debug, Deserialize)]
struct RawRequest {
    requested_on: NaiveDate,
    status: String,
    #[serde(rename = "type")]
    leave_type: String,
    #[serde(default)]
    hours: Option<f64>,
    start: NaiveDate,
    end: NaiveDate,
}

/// Parsed leave data, ready to hand to `Schedule`.
#[derive(Debug, Default)]
pub struct LeaveData {
    /// Approved PTO hours per calendar day (capped at `hours_per_workday`).
    pub approved_hours_by_day: HashMap<NaiveDate, f64>,
    /// Dominant approved leave bucket per calendar day.
    pub approved_buckets_by_day: HashMap<NaiveDate, LeaveBucket>,
    /// Dominant pending leave bucket per calendar day. Pending requests
    /// do NOT contribute to `approved_hours_by_day`.
    pub pending_buckets_by_day: HashMap<NaiveDate, LeaveBucket>,
}

fn classify(leave_type: &str) -> LeaveBucket {
    match leave_type.trim().to_ascii_lowercase().as_str() {
        "vacation" | "annual" | "pto" | "holiday" => LeaveBucket::Annual,
        "sick" | "accident_illness" | "illness" | "medical" => LeaveBucket::Sick,
        "compassionate" | "bereavement" => LeaveBucket::Compassionate,
        "parental" | "maternity" | "paternity" => LeaveBucket::Parental,
        _ => LeaveBucket::Other,
    }
}

/// Load and parse `path`, mapping each request to per-day hours and buckets.
///
/// - Requests with `status: approved` contribute to all three maps.
/// - Requests with `status: pending` contribute only to `pending_buckets_by_day`.
/// - Any other status (e.g. `cancelled`) is ignored.
pub fn load_from_file(path: &Path, hours_per_workday: f64) -> Result<LeaveData> {
    let raw = std::fs::read_to_string(path)
        .with_context(|| format!("read leave requests from {}", path.display()))?;
    let requests: Vec<RawRequest> = serde_yml::from_str(&raw)
        .with_context(|| format!("parse YAML at {}", path.display()))?;

    let mut approved_hours: HashMap<NaiveDate, f64> = HashMap::new();
    let mut approved_by_bucket: HashMap<NaiveDate, HashMap<LeaveBucket, f64>> = HashMap::new();
    let mut pending_by_bucket: HashMap<NaiveDate, HashMap<LeaveBucket, f64>> = HashMap::new();

    for req in &requests {
        let status = req.status.trim().to_ascii_lowercase();
        if status != "approved" && status != "pending" {
            continue;
        }
        if req.end < req.start {
            bail!(
                "leave request requested_on {} has end {} before start {}",
                req.requested_on,
                req.end,
                req.start,
            );
        }
        let bucket = classify(&req.leave_type);
        let is_approved = status == "approved";

        let mut d = req.start;
        loop {
            let hours = if let Some(h) = req.hours {
                // Hours-based requests are single-day in practice; only the
                // first day carries the explicit amount, the rest fall back to
                // full days.
                if d == req.start {
                    h
                } else {
                    hours_per_workday
                }
            } else {
                hours_per_workday
            };

            if is_approved {
                *approved_hours.entry(d).or_insert(0.0) += hours;
                *approved_by_bucket
                    .entry(d)
                    .or_default()
                    .entry(bucket)
                    .or_insert(0.0) += hours;
            } else {
                *pending_by_bucket
                    .entry(d)
                    .or_default()
                    .entry(bucket)
                    .or_insert(0.0) += hours;
            }

            if d == req.end {
                break;
            }
            d = d.succ_opt().ok_or_else(|| anyhow!("date overflow"))?;
        }
    }

    for v in approved_hours.values_mut() {
        *v = v.min(hours_per_workday);
    }

    Ok(LeaveData {
        approved_hours_by_day: approved_hours,
        approved_buckets_by_day: dominant_per_day(approved_by_bucket),
        pending_buckets_by_day: dominant_per_day(pending_by_bucket),
    })
}

fn dominant_per_day(
    per_day: HashMap<NaiveDate, HashMap<LeaveBucket, f64>>,
) -> HashMap<NaiveDate, LeaveBucket> {
    let mut out = HashMap::with_capacity(per_day.len());
    for (day, buckets) in per_day {
        if let Some((&dominant, _)) = buckets
            .iter()
            .max_by(|a, b| a.1.partial_cmp(b.1).unwrap_or(std::cmp::Ordering::Equal))
        {
            out.insert(day, dominant);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn write_tmp(content: &str) -> std::path::PathBuf {
        let mut path = std::env::temp_dir();
        path.push(format!(
            "collita_leave_{}_{}.yaml",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0),
        ));
        let mut f = std::fs::File::create(&path).unwrap();
        f.write_all(content.as_bytes()).unwrap();
        path
    }

    #[test]
    fn approved_multi_day_expands_calendar_days() {
        let p = write_tmp(
            r#"
- requested_on: 2024-10-28
  status: approved
  type: vacation
  days: 3
  start: 2024-12-23
  end: 2024-12-31
"#,
        );
        let data = load_from_file(&p, 8.0).unwrap();
        // 23rd through 31st inclusive = 9 calendar days
        assert_eq!(data.approved_hours_by_day.len(), 9);
        for (_, h) in &data.approved_hours_by_day {
            assert_eq!(*h, 8.0);
        }
        assert_eq!(
            data.approved_buckets_by_day
                .get(&NaiveDate::from_ymd_opt(2024, 12, 23).unwrap()),
            Some(&LeaveBucket::Annual),
        );
        assert!(data.pending_buckets_by_day.is_empty());
        std::fs::remove_file(p).ok();
    }

    #[test]
    fn hours_based_single_day_sick() {
        let p = write_tmp(
            r#"
- requested_on: 2025-04-01
  status: approved
  type: sick
  hours: 8
  start: 2025-04-01
  end: 2025-04-01
"#,
        );
        let data = load_from_file(&p, 8.0).unwrap();
        assert_eq!(
            data.approved_hours_by_day
                .get(&NaiveDate::from_ymd_opt(2025, 4, 1).unwrap()),
            Some(&8.0),
        );
        assert_eq!(
            data.approved_buckets_by_day
                .get(&NaiveDate::from_ymd_opt(2025, 4, 1).unwrap()),
            Some(&LeaveBucket::Sick),
        );
        std::fs::remove_file(p).ok();
    }

    #[test]
    fn pending_does_not_reduce_hours() {
        let p = write_tmp(
            r#"
- requested_on: 2026-04-30
  status: pending
  type: parental
  days: 5
  start: 2026-08-31
  end: 2026-09-04
"#,
        );
        let data = load_from_file(&p, 8.0).unwrap();
        assert!(data.approved_hours_by_day.is_empty());
        assert!(data.approved_buckets_by_day.is_empty());
        assert_eq!(
            data.pending_buckets_by_day
                .get(&NaiveDate::from_ymd_opt(2026, 8, 31).unwrap()),
            Some(&LeaveBucket::Parental),
        );
        assert_eq!(data.pending_buckets_by_day.len(), 5);
        std::fs::remove_file(p).ok();
    }

    #[test]
    fn cancelled_is_ignored() {
        let p = write_tmp(
            r#"
- requested_on: 2024-11-04
  status: cancelled
  type: vacation
  days: 1
  start: 2024-11-15
  end: 2024-11-15
"#,
        );
        let data = load_from_file(&p, 8.0).unwrap();
        assert!(data.approved_hours_by_day.is_empty());
        assert!(data.pending_buckets_by_day.is_empty());
        std::fs::remove_file(p).ok();
    }

    #[test]
    fn accident_illness_maps_to_sick() {
        assert_eq!(classify("accident_illness"), LeaveBucket::Sick);
    }
}
