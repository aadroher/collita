use anyhow::{bail, Context, Result};
use chrono::{Datelike, NaiveDate, Weekday};
use std::collections::HashMap;

use crate::barcelona_holidays;
use crate::leave_requests::LeaveBucket;

/// Why a calendar day has zero expected hours. Resolved with priority
/// `Weekend > Holiday > Pto`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NonWorkingKind {
    Weekend,
    Holiday,
    Pto(LeaveBucket),
}

/// Expected hours per calendar day: weekdays at `hours_per_workday`, weekends 0 unless `include_weekends`.
/// When `exclude_barcelona_public_holidays` is set, dates listed in `data/barcelona_holidays.txt` count as 0 expected hours (same as a non-workday).
#[derive(Clone, Debug)]
pub struct Schedule {
    pub hours_per_workday: f64,
    pub include_weekends: bool,
    pub exclude_barcelona_public_holidays: bool,
    /// Hours of approved PTO per calendar day (reduces expected hours on that day).
    pub pto_hours_by_day: Option<HashMap<NaiveDate, f64>>,
    /// Dominant approved leave bucket per calendar day, for visualisation only.
    pub pto_buckets_by_day: Option<HashMap<NaiveDate, LeaveBucket>>,
    /// Dominant pending leave bucket per calendar day. Pending requests do
    /// NOT reduce expected hours; they only paint a band on the chart.
    pub pending_pto_buckets_by_day: Option<HashMap<NaiveDate, LeaveBucket>>,
}

impl Schedule {
    pub fn expected_hours_on_day(&self, date: NaiveDate) -> f64 {
        let mut base = if self.exclude_barcelona_public_holidays
            && barcelona_holidays::is_public_holiday(date)
        {
            0.0
        } else if self.include_weekends {
            self.hours_per_workday
        } else {
            match date.weekday() {
                Weekday::Sat | Weekday::Sun => 0.0,
                _ => self.hours_per_workday,
            }
        };

        let pto = self
            .pto_hours_by_day
            .as_ref()
            .and_then(|m| m.get(&date).copied())
            .unwrap_or(0.0);

        if base > 0.0 && pto > 0.0 {
            base = (base - pto.min(base)).max(0.0);
        }

        base
    }

    /// If `date` is a non-working day, returns the reason (priority
    /// `Weekend > Holiday > Pto`). Working days return `None`.
    pub fn non_working_kind(&self, date: NaiveDate) -> Option<NonWorkingKind> {
        if self.expected_hours_on_day(date) > 0.0 {
            return None;
        }
        if !self.include_weekends
            && matches!(date.weekday(), Weekday::Sat | Weekday::Sun)
        {
            return Some(NonWorkingKind::Weekend);
        }
        if self.exclude_barcelona_public_holidays && barcelona_holidays::is_public_holiday(date) {
            return Some(NonWorkingKind::Holiday);
        }
        if let Some(b) = self
            .pto_buckets_by_day
            .as_ref()
            .and_then(|m| m.get(&date).copied())
        {
            return Some(NonWorkingKind::Pto(b));
        }
        None
    }

    /// Returns the pending leave bucket for `date`, if any. Pending days are
    /// still working days, so this is independent from `non_working_kind` and
    /// is consulted separately by the chart for overlay colouring.
    pub fn pending_pto_bucket(&self, date: NaiveDate) -> Option<LeaveBucket> {
        self.pending_pto_buckets_by_day
            .as_ref()
            .and_then(|m| m.get(&date).copied())
    }

    /// Inclusive range `start`..=`end`. Returns calendar days in order.
    pub fn inclusive_date_range(start: NaiveDate, end: NaiveDate) -> Result<Vec<NaiveDate>> {
        if end < start {
            bail!("--to must be on or after --from (inclusive range)");
        }
        let mut days = Vec::new();
        let mut d = start;
        loop {
            days.push(d);
            if d == end {
                break;
            }
            d = d.succ_opt().context("date overflow iterating range")?;
        }
        Ok(days)
    }
}
