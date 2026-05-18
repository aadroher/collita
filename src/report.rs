use std::collections::HashMap;

use chrono::NaiveDate;

use crate::schedule::Schedule;

/// Formats a duration given in (possibly fractional) hours as `Hh MMm`.
/// Rounds to the nearest minute. Preserves sign (`-1h 30m`).
fn fmt_hm(hours: f64) -> String {
    let sign = if hours < 0.0 { "-" } else { "" };
    let total_minutes = (hours.abs() * 60.0).round() as i64;
    let h = total_minutes / 60;
    let m = total_minutes % 60;
    format!("{sign}{h}h {m:02}m")
}

/// Same as [`fmt_hm`] but always emits an explicit sign (`+1h 30m` / `-1h 30m`).
fn fmt_hm_signed(hours: f64) -> String {
    let sign = if hours < 0.0 { "-" } else { "+" };
    let total_minutes = (hours.abs() * 60.0).round() as i64;
    let h = total_minutes / 60;
    let m = total_minutes % 60;
    format!("{sign}{h}h {m:02}m")
}

/// Prints one row per calendar day in `days` (inclusive range).
/// **Gap** = cumulative recorded minus cumulative expected (positive = surplus).
pub fn print_evolution_table(
    days: &[NaiveDate],
    schedule: &Schedule,
    recorded_by_day: &HashMap<NaiveDate, f64>,
    bamboo_pto_by_day: Option<&HashMap<NaiveDate, f64>>,
) {
    if bamboo_pto_by_day.is_some() {
        println!(
            "{:<12} {:>8} {:>9} {:>9} {:>11} {:>11} {:>11} {:>11}",
            "date", "bamboo", "exp_day", "rec_day", "cum_exp", "cum_rec", "cum_gap", "day_gap",
        );
        println!("{}", "-".repeat(95));
    } else {
        println!(
            "{:<12} {:>9} {:>9} {:>11} {:>11} {:>11} {:>11}",
            "date", "exp_day", "rec_day", "cum_exp", "cum_rec", "cum_gap", "day_gap",
        );
        println!("{}", "-".repeat(85));
    }

    let mut cum_expected = 0.0_f64;
    let mut cum_recorded = 0.0_f64;

    for &d in days {
        let exp_day = schedule.expected_hours_on_day(d);
        let rec_day = *recorded_by_day.get(&d).unwrap_or(&0.0);
        cum_expected += exp_day;
        cum_recorded += rec_day;
        let cum_gap = cum_recorded - cum_expected;
        let day_gap = rec_day - exp_day;

        if let Some(bamboo) = bamboo_pto_by_day {
            let b = *bamboo.get(&d).unwrap_or(&0.0);
            println!(
                "{:<12} {:>8} {:>9} {:>9} {:>11} {:>11} {:>11} {:>11}",
                d.format("%Y-%m-%d"),
                fmt_hm(b),
                fmt_hm(exp_day),
                fmt_hm(rec_day),
                fmt_hm(cum_expected),
                fmt_hm(cum_recorded),
                fmt_hm_signed(cum_gap),
                fmt_hm_signed(day_gap),
            );
        } else {
            println!(
                "{:<12} {:>9} {:>9} {:>11} {:>11} {:>11} {:>11}",
                d.format("%Y-%m-%d"),
                fmt_hm(exp_day),
                fmt_hm(rec_day),
                fmt_hm(cum_expected),
                fmt_hm(cum_recorded),
                fmt_hm_signed(cum_gap),
                fmt_hm_signed(day_gap),
            );
        }
    }

    let sep_len = if bamboo_pto_by_day.is_some() { 95 } else { 85 };
    println!("{}", "-".repeat(sep_len));
    let total_gap = cum_recorded - cum_expected;
    println!(
        "Totals (inclusive {} → {}): expected {} | recorded {} | difference (recorded − expected) {}",
        days.first().map(|x| x.format("%Y-%m-%d").to_string()).unwrap_or_default(),
        days.last().map(|x| x.format("%Y-%m-%d").to_string()).unwrap_or_default(),
        fmt_hm(cum_expected),
        fmt_hm(cum_recorded),
        fmt_hm_signed(total_gap),
    );
}
