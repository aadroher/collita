//! BambooHR "Who's Out" (or similar) iCalendar feed — fetch and parse PTO for one employee.
//!
//! The feed URL is a secret capability link; keep it in `.env` and never commit it.

use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

use anyhow::{anyhow, Context, Result};
use chrono::NaiveDate;
use regex::Regex;

/// Categories the BambooHR leave SUMMARY text is bucketed into for visualisation.
/// Mapping is substring-based on the parenthesised reason in the iCal SUMMARY
/// (e.g. `"Test User (Vacation - 3 days)"`).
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

/// Extract the parenthesised reason (before the first `-`) and bucket it.
/// Falls back to `OtherLeave` when no parentheses are present or no keyword matches.
fn classify_leave(summary: &str) -> LeaveBucket {
    let inner: &str = match (summary.find('('), summary.rfind(')')) {
        (Some(a), Some(b)) if b > a + 1 => &summary[a + 1..b],
        _ => summary,
    };
    let head = inner.split('-').next().unwrap_or(inner).to_ascii_lowercase();

    if ["vacation", "annual", "holiday", "pto"]
        .iter()
        .any(|k| head.contains(k))
    {
        LeaveBucket::Annual
    } else if ["sick", "accident", "medical", "illness"]
        .iter()
        .any(|k| head.contains(k))
    {
        LeaveBucket::Sick
    } else if ["compassion", "bereavement", "funeral"]
        .iter()
        .any(|k| head.contains(k))
    {
        LeaveBucket::Compassionate
    } else if ["maternity", "paternity", "parental", "newborn"]
        .iter()
        .any(|k| head.contains(k))
    {
        LeaveBucket::Parental
    } else {
        LeaveBucket::Other
    }
}

/// Download the `.ics` document (plain text).
pub fn fetch_ics(url: &str, user_agent: &str) -> Result<String> {
    let client = reqwest::blocking::Client::builder()
        .user_agent(user_agent)
        .timeout(Duration::from_secs(45))
        .build()
        .context("build HTTP client for BambooHR feed")?;
    let text = client
        .get(url)
        .send()
        .context("BambooHR feed HTTP request")?
        .error_for_status()
        .context("BambooHR feed HTTP status")?
        .text()
        .context("read BambooHR feed body")?;
    Ok(text)
}

/// Download the `.ics` document and write it to `path`, creating parent directories as needed.
pub fn fetch_ics_to_file(url: &str, user_agent: &str, path: &Path) -> Result<()> {
    let text = fetch_ics(url, user_agent)?;
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("create directory {}", parent.display()))?;
        }
    }
    std::fs::write(path, text).with_context(|| format!("write iCal to {}", path.display()))?;
    Ok(())
}

/// For each calendar day, total hours of PTO taken from feed events whose `SUMMARY` contains
/// `name_substring` (ASCII case-insensitive). Values are capped at `hours_per_workday` per day
/// when merged across overlapping events.
///
/// All-day multi-day blocks: each calendar day in `[DTSTART, DTEND)` is treated as a full
/// `hours_per_workday` absence (iCal `VALUE=DATE` uses an exclusive `DTEND`).
///
/// Single-day (or same-day) events: parse `- X hours`, `- X day(s)` from `SUMMARY` / `DESCRIPTION`;
/// if no amount is found, assume a full `hours_per_workday` day off.
pub fn pto_hours_by_day(
    ical: &str,
    name_substring: &str,
    hours_per_workday: f64,
) -> Result<HashMap<NaiveDate, f64>> {
    if name_substring.trim().is_empty() {
        anyhow::bail!("BambooHR name substring must not be empty");
    }
    let needle = name_substring.trim().to_ascii_lowercase();
    let unfolded = unfold_ical(ical);
    let mut per_day: HashMap<NaiveDate, f64> = HashMap::new();

    for block in split_vevents(&unfolded) {
        let Some(summary) = property_value(block, "SUMMARY") else {
            continue;
        };
        if !summary.to_ascii_lowercase().contains(&needle) {
            continue;
        }
        let description = property_value(block, "DESCRIPTION").unwrap_or_default();
        let text_for_amount = format!("{summary} {description}");

        let Ok(start) = property_date(block, "DTSTART") else {
            continue;
        };
        let end_exclusive = match property_date(block, "DTEND") {
            Ok(e) => e,
            Err(_) => match start.succ_opt() {
                Some(e) => e,
                None => continue,
            },
        };

        if end_exclusive <= start {
            continue;
        }

        let span_days = (end_exclusive - start).num_days();
        if span_days == 1 {
            let hours =
                parse_pto_hours(&text_for_amount, hours_per_workday).unwrap_or(hours_per_workday);
            *per_day.entry(start).or_insert(0.0) += hours;
        } else {
            let mut d = start;
            while d < end_exclusive {
                *per_day.entry(d).or_insert(0.0) += hours_per_workday;
                d = d.succ_opt().ok_or_else(|| anyhow!("date overflow"))?;
            }
        }
    }

    for v in per_day.values_mut() {
        *v = v.min(hours_per_workday);
    }

    Ok(per_day)
}

/// Like [`pto_hours_by_day`] but returns the *dominant* leave bucket per day
/// (the bucket with the most accumulated hours that day). Days with no matching
/// events are absent from the map.
pub fn pto_buckets_by_day(
    ical: &str,
    name_substring: &str,
    hours_per_workday: f64,
) -> Result<HashMap<NaiveDate, LeaveBucket>> {
    if name_substring.trim().is_empty() {
        anyhow::bail!("BambooHR name substring must not be empty");
    }
    let needle = name_substring.trim().to_ascii_lowercase();
    let unfolded = unfold_ical(ical);

    // Per-day per-bucket accumulated hours; the bucket with the largest
    // total for that day wins.
    let mut per_day: HashMap<NaiveDate, HashMap<LeaveBucket, f64>> = HashMap::new();

    for block in split_vevents(&unfolded) {
        let Some(summary) = property_value(block, "SUMMARY") else {
            continue;
        };
        if !summary.to_ascii_lowercase().contains(&needle) {
            continue;
        }
        let bucket = classify_leave(&summary);
        let description = property_value(block, "DESCRIPTION").unwrap_or_default();
        let text_for_amount = format!("{summary} {description}");

        let Ok(start) = property_date(block, "DTSTART") else {
            continue;
        };
        let end_exclusive = match property_date(block, "DTEND") {
            Ok(e) => e,
            Err(_) => match start.succ_opt() {
                Some(e) => e,
                None => continue,
            },
        };
        if end_exclusive <= start {
            continue;
        }

        let span_days = (end_exclusive - start).num_days();
        if span_days == 1 {
            let hours =
                parse_pto_hours(&text_for_amount, hours_per_workday).unwrap_or(hours_per_workday);
            *per_day
                .entry(start)
                .or_default()
                .entry(bucket)
                .or_insert(0.0) += hours;
        } else {
            let mut d = start;
            while d < end_exclusive {
                *per_day.entry(d).or_default().entry(bucket).or_insert(0.0) += hours_per_workday;
                d = d.succ_opt().ok_or_else(|| anyhow!("date overflow"))?;
            }
        }
    }

    let mut out = HashMap::with_capacity(per_day.len());
    for (day, buckets) in per_day {
        if let Some((&dominant, _)) = buckets
            .iter()
            .max_by(|a, b| a.1.partial_cmp(b.1).unwrap_or(std::cmp::Ordering::Equal))
        {
            out.insert(day, dominant);
        }
    }
    Ok(out)
}

fn unfold_ical(raw: &str) -> String {
    let mut out = String::new();
    for line in raw.lines() {
        let bytes = line.as_bytes();
        if bytes.first() == Some(&b' ') || bytes.first() == Some(&b'\t') {
            if let Some(rest) = line.get(1..) {
                out.push_str(rest);
            }
        } else {
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(line);
        }
    }
    out
}

fn split_vevents(unfolded: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest: &str = unfolded;
    while let Some(i) = rest.find("BEGIN:VEVENT") {
        rest = &rest[i + "BEGIN:VEVENT".len()..];
        if let Some(j) = rest.find("END:VEVENT") {
            out.push(&rest[..j]);
            rest = &rest[j + "END:VEVENT".len()..];
        } else {
            break;
        }
    }
    out
}

fn property_value(block: &str, name: &str) -> Option<String> {
    for line in block.lines() {
        let line = line.trim_end();
        let Some(after) = line.strip_prefix(name) else {
            continue;
        };
        let raw = if let Some(v) = after.strip_prefix(':') {
            v
        } else if after.starts_with(';') {
            let Some(pos) = after.rfind(':') else {
                continue;
            };
            &after[pos + 1..]
        } else {
            continue;
        };
        return Some(unescape_ical_text(raw));
    }
    None
}

fn property_date(block: &str, prop: &str) -> Result<NaiveDate> {
    for line in block.lines() {
        let line = line.trim_end();
        let Some(after) = line.strip_prefix(prop) else {
            continue;
        };
        let raw = if let Some(v) = after.strip_prefix(':') {
            v
        } else if after.starts_with(';') {
            let pos = after
                .rfind(':')
                .ok_or_else(|| anyhow!("bad {prop} line (no value)"))?;
            &after[pos + 1..]
        } else {
            continue;
        };
        let value = raw.trim();
        if value.len() == 8 && value.bytes().all(|b| b.is_ascii_digit()) {
            return NaiveDate::parse_from_str(value, "%Y%m%d")
                .with_context(|| format!("parse {prop} value {value:?}"));
        }
        if value.len() >= 10 {
            if let Ok(d) = NaiveDate::parse_from_str(&value[..10], "%Y-%m-%d") {
                return Ok(d);
            }
        }
    }
    Err(anyhow!("missing {prop}"))
}

fn unescape_ical_text(s: &str) -> String {
    s.replace("\\n", "\n")
        .replace("\\N", "\n")
        .replace("\\,", ",")
        .replace("\\;", ";")
        .replace("\\\\", "\\")
}

fn parse_pto_hours(text: &str, hours_per_workday: f64) -> Option<f64> {
    let re_hours = Regex::new(r"(?i)(-|\()\s*(\d+(?:\.\d+)?)\s*hours?\b").ok()?;
    if let Some(c) = re_hours.captures(text) {
        if let Ok(n) = c[2].parse::<f64>() {
            return Some(n);
        }
    }
    let re_days = Regex::new(r"(?i)(-|\()\s*(\d+(?:\.\d+)?)\s*d(?:ays?)?").ok()?;
    if let Some(c) = re_days.captures(text) {
        if let Ok(n) = c[2].parse::<f64>() {
            return Some((n * hours_per_workday).min(hours_per_workday));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unfold_joins_summary() {
        let raw = "SUMMARY:Hello\n world";
        assert_eq!(unfold_ical(raw), "SUMMARY:Helloworld");
    }

    #[test]
    fn split_vevents_finds_one_block() {
        let ical = r#"BEGIN:VCALENDAR
BEGIN:VEVENT
DTSTART;VALUE=DATE:20260501
DTEND;VALUE=DATE:20260502
SUMMARY:Test User (Time off - 4 hours)
END:VEVENT
END:VCALENDAR"#;
        let u = unfold_ical(ical);
        let blocks = split_vevents(&u);
        assert_eq!(blocks.len(), 1, "unfolded={u:?}");
        assert!(
            property_value(blocks[0], "SUMMARY").is_some(),
            "block={:?}",
            blocks[0]
        );
    }

    #[test]
    fn single_day_hours() {
        let ical = r#"BEGIN:VCALENDAR
BEGIN:VEVENT
DTSTART;VALUE=DATE:20260501
DTEND;VALUE=DATE:20260502
SUMMARY:Test User (Time off - 4 hours)
END:VEVENT
END:VCALENDAR"#;
        let m = pto_hours_by_day(ical, "Test User", 8.0).unwrap();
        assert_eq!(
            m.get(&NaiveDate::from_ymd_opt(2026, 5, 1).unwrap()),
            Some(&4.0)
        );
    }

    #[test]
    fn single_day_one_day_phrase() {
        let ical = r#"BEGIN:VCALENDAR
BEGIN:VEVENT
DTSTART;VALUE=DATE:20260508
DTEND;VALUE=DATE:20260509
SUMMARY:Test User (Accident - 1 day)
END:VEVENT
END:VCALENDAR"#;
        let m = pto_hours_by_day(ical, "Test User", 8.0).unwrap();
        assert_eq!(
            m.get(&NaiveDate::from_ymd_opt(2026, 5, 8).unwrap()),
            Some(&8.0)
        );
    }

    #[test]
    fn multi_day_full_days() {
        let ical = r#"BEGIN:VCALENDAR
BEGIN:VEVENT
DTSTART;VALUE=DATE:20260810
DTEND;VALUE=DATE:20260813
SUMMARY:Test User (Vacation - 3 days)
END:VEVENT
END:VCALENDAR"#;
        let m = pto_hours_by_day(ical, "Test User", 8.0).unwrap();
        assert_eq!(m.len(), 3);
        assert_eq!(
            m.get(&NaiveDate::from_ymd_opt(2026, 8, 10).unwrap()),
            Some(&8.0)
        );
        assert_eq!(
            m.get(&NaiveDate::from_ymd_opt(2026, 8, 11).unwrap()),
            Some(&8.0)
        );
        assert_eq!(
            m.get(&NaiveDate::from_ymd_opt(2026, 8, 12).unwrap()),
            Some(&8.0)
        );
    }
}
