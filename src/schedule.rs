use anyhow::{bail, Context, Result};
use chrono::{Datelike, NaiveDate, Weekday};
use std::collections::HashMap;

use crate::barcelona_holidays;

/// Expected hours per calendar day: weekdays at `hours_per_workday`, weekends 0 unless `include_weekends`.
/// When `exclude_barcelona_public_holidays` is set, dates listed in `data/barcelona_holidays.txt` count as 0 expected hours (same as a non-workday).
#[derive(Clone, Debug)]
pub struct Schedule {
    pub hours_per_workday: f64,
    pub include_weekends: bool,
    pub exclude_barcelona_public_holidays: bool,
    /// Hours of PTO from BambooHR iCal per calendar day (reduces expected hours on that day).
    pub bamboo_pto_hours_by_day: Option<HashMap<NaiveDate, f64>>,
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
            .bamboo_pto_hours_by_day
            .as_ref()
            .and_then(|m| m.get(&date).copied())
            .unwrap_or(0.0);

        if base > 0.0 && pto > 0.0 {
            base = (base - pto.min(base)).max(0.0);
        }

        base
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
