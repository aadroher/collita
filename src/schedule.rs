use anyhow::{bail, Context, Result};
use chrono::{Datelike, NaiveDate, Weekday};

use crate::barcelona_holidays;

/// Expected hours per calendar day: weekdays at `hours_per_workday`, weekends 0 unless `include_weekends`.
/// When `exclude_barcelona_public_holidays` is set, dates listed in `data/barcelona_holidays.txt` count as 0 expected hours (same as a non-workday).
#[derive(Clone, Debug)]
pub struct Schedule {
    pub hours_per_workday: f64,
    pub include_weekends: bool,
    pub exclude_barcelona_public_holidays: bool,
}

impl Schedule {
    pub fn expected_hours_on_day(&self, date: NaiveDate) -> f64 {
        if self.exclude_barcelona_public_holidays && barcelona_holidays::is_public_holiday(date) {
            return 0.0;
        }
        if self.include_weekends {
            return self.hours_per_workday;
        }
        match date.weekday() {
            Weekday::Sat | Weekday::Sun => 0.0,
            _ => self.hours_per_workday,
        }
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
