//! Barcelona public holidays for **expected-hours** calculations.
//!
//! Static list loaded from [`data/barcelona_holidays.txt`](../../data/barcelona_holidays.txt)
//! (via `include_str!`). Dates not present in that file are never treated as holidays here
//! (for example other years until you append them).
//!
//! Calendar source: [Calendari de festius — Ajuntament de Barcelona](https://ajuntament.barcelona.cat/calendarifestius/ca/).

use std::collections::HashSet;
use std::sync::OnceLock;

use chrono::NaiveDate;

const RAW_HOLIDAYS: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/data/barcelona_holidays.txt"
));

static HOLIDAY_SET: OnceLock<HashSet<NaiveDate>> = OnceLock::new();

/// Returns `true` if `date` is listed as a Barcelona labour public holiday.
pub fn is_public_holiday(date: NaiveDate) -> bool {
    HOLIDAY_SET
        .get_or_init(parse_holiday_file)
        .contains(&date)
}

fn parse_holiday_file() -> HashSet<NaiveDate> {
    let mut set = HashSet::new();
    for line in RAW_HOLIDAYS.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        // Allow "YYYY-MM-DD # comment" on the same line
        let token = line.split_whitespace().next().unwrap_or(line);
        if token.starts_with('#') {
            continue;
        }
        if let Ok(d) = NaiveDate::parse_from_str(token, "%Y-%m-%d") {
            set.insert(d);
        }
    }
    set
}
