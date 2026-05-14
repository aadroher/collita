use std::collections::HashMap;

use chrono::NaiveDate;

use crate::schedule::Schedule;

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
            "{:<12} {:>7} {:>9} {:>9} {:>11} {:>11} {:>11} {:>11}",
            "date", "bamboo", "exp_day", "rec_day", "cum_exp", "cum_rec", "cum_gap", "day_gap",
        );
        println!("{}", "-".repeat(93));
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
                "{:<12} {:>7.2} {:>9.2} {:>9.2} {:>11.2} {:>11.2} {:>11.2} {:>11.2}",
                d.format("%Y-%m-%d"),
                b,
                exp_day,
                rec_day,
                cum_expected,
                cum_recorded,
                cum_gap,
                day_gap,
            );
        } else {
            println!(
                "{:<12} {:>9.2} {:>9.2} {:>11.2} {:>11.2} {:>11.2} {:>11.2}",
                d.format("%Y-%m-%d"),
                exp_day,
                rec_day,
                cum_expected,
                cum_recorded,
                cum_gap,
                day_gap,
            );
        }
    }

    let sep_len = if bamboo_pto_by_day.is_some() { 93 } else { 85 };
    println!("{}", "-".repeat(sep_len));
    let total_gap = cum_recorded - cum_expected;
    println!(
        "Totals (inclusive {} → {}): expected {:>6.2} h | recorded {:>6.2} h | difference (recorded − expected) {:>+6.2} h",
        days.first().map(|x| x.format("%Y-%m-%d").to_string()).unwrap_or_default(),
        days.last().map(|x| x.format("%Y-%m-%d").to_string()).unwrap_or_default(),
        cum_expected,
        cum_recorded,
        total_gap,
    );
}
