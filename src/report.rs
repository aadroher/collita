use std::collections::{HashMap, HashSet};
use std::path::Path;

use anyhow::{anyhow, Context, Result};
use chrono::{Duration, NaiveDate};
use plotters::prelude::*;
use textplots::{Chart, ColorPlot, Shape};

use crate::leave_requests::LeaveBucket;
use crate::schedule::{NonWorkingKind, Schedule};

/// One painted band on the chart. Approved PTO and weekends/holidays come in
/// via `NonWorkingKind`; pending PTO is rendered as a faded variant of the
/// matching approved-bucket colour but does NOT reduce expected hours.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum BandKind {
    NonWorking(NonWorkingKind),
    Pending(LeaveBucket),
}

/// Background fill colour for an approved non-working day. Alpha is kept
/// low so the chart lines stay legible on top.
fn non_working_color(kind: NonWorkingKind) -> RGBAColor {
    match kind {
        NonWorkingKind::Weekend => RGBAColor(210, 210, 210, 0.55),
        NonWorkingKind::Holiday => RGBAColor(170, 200, 250, 0.45),
        NonWorkingKind::Pto(LeaveBucket::Annual) => RGBAColor(170, 230, 180, 0.50),
        NonWorkingKind::Pto(LeaveBucket::Sick) => RGBAColor(255, 195, 170, 0.55),
        NonWorkingKind::Pto(LeaveBucket::Compassionate) => RGBAColor(220, 195, 235, 0.55),
        NonWorkingKind::Pto(LeaveBucket::Parental) => RGBAColor(255, 195, 220, 0.55),
        NonWorkingKind::Pto(LeaveBucket::Other) => RGBAColor(230, 220, 175, 0.55),
    }
}

/// Faded version of the approved bucket colour, used to show pending requests.
fn pending_color(bucket: LeaveBucket) -> RGBAColor {
    let RGBAColor(r, g, b, _) = non_working_color(NonWorkingKind::Pto(bucket));
    RGBAColor(r, g, b, 0.22)
}

fn band_color(band: BandKind) -> RGBAColor {
    match band {
        BandKind::NonWorking(k) => non_working_color(k),
        BandKind::Pending(b) => pending_color(b),
    }
}

fn band_label(band: BandKind) -> String {
    match band {
        BandKind::NonWorking(NonWorkingKind::Weekend) => "Weekend".to_string(),
        BandKind::NonWorking(NonWorkingKind::Holiday) => "Public holiday".to_string(),
        BandKind::NonWorking(NonWorkingKind::Pto(b)) => b.label().to_string(),
        BandKind::Pending(b) => format!("{} (pending)", b.label()),
    }
}

/// Stable display order for legend entries.
fn band_sort_key(band: BandKind) -> u8 {
    match band {
        BandKind::NonWorking(NonWorkingKind::Weekend) => 0,
        BandKind::NonWorking(NonWorkingKind::Holiday) => 1,
        BandKind::NonWorking(NonWorkingKind::Pto(LeaveBucket::Annual)) => 2,
        BandKind::NonWorking(NonWorkingKind::Pto(LeaveBucket::Sick)) => 3,
        BandKind::NonWorking(NonWorkingKind::Pto(LeaveBucket::Compassionate)) => 4,
        BandKind::NonWorking(NonWorkingKind::Pto(LeaveBucket::Parental)) => 5,
        BandKind::NonWorking(NonWorkingKind::Pto(LeaveBucket::Other)) => 6,
        BandKind::Pending(LeaveBucket::Annual) => 7,
        BandKind::Pending(LeaveBucket::Sick) => 8,
        BandKind::Pending(LeaveBucket::Compassionate) => 9,
        BandKind::Pending(LeaveBucket::Parental) => 10,
        BandKind::Pending(LeaveBucket::Other) => 11,
    }
}

/// Resolve a single band kind per day. Non-working kinds win over pending —
/// weekends/holidays stay visually obvious even when a pending request
/// happens to fall on them.
fn day_band(schedule: &Schedule, date: NaiveDate) -> Option<BandKind> {
    if let Some(k) = schedule.non_working_kind(date) {
        return Some(BandKind::NonWorking(k));
    }
    schedule.pending_pto_bucket(date).map(BandKind::Pending)
}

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
    pto_by_day: Option<&HashMap<NaiveDate, f64>>,
) {
    if pto_by_day.is_some() {
        println!(
            "{:<12} {:>8} {:>9} {:>9} {:>11} {:>11} {:>11} {:>11}",
            "date", "pto", "exp_day", "rec_day", "cum_exp", "cum_rec", "cum_gap", "day_gap",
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

        if let Some(pto) = pto_by_day {
            let b = *pto.get(&d).unwrap_or(&0.0);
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

    let sep_len = if pto_by_day.is_some() { 95 } else { 85 };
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

/// Prints a terminal line graph of cumulative expected vs cumulative
/// recorded hours over the given date range. X axis is day index
/// (0..N-1); the date range is shown in the caption.
pub fn print_evolution_graph(
    days: &[NaiveDate],
    schedule: &Schedule,
    recorded_by_day: &HashMap<NaiveDate, f64>,
) {
    if days.len() < 2 {
        println!();
        println!("(graph: need at least 2 days)");
        return;
    }

    let mut cum_expected = 0.0_f64;
    let mut cum_recorded = 0.0_f64;
    let mut exp_pts: Vec<(f32, f32)> = Vec::with_capacity(days.len());
    let mut rec_pts: Vec<(f32, f32)> = Vec::with_capacity(days.len());

    for (i, &d) in days.iter().enumerate() {
        cum_expected += schedule.expected_hours_on_day(d);
        cum_recorded += *recorded_by_day.get(&d).unwrap_or(&0.0);
        let x = i as f32;
        exp_pts.push((x, cum_expected as f32));
        rec_pts.push((x, cum_recorded as f32));
    }

    let x_max = (days.len() - 1) as f32;
    let from = days.first().unwrap().format("%Y-%m-%d");
    let to = days.last().unwrap().format("%Y-%m-%d");

    let expected_color = rgb::RGB8 { r: 0, g: 200, b: 200 };   // cyan
    let recorded_color = rgb::RGB8 { r: 230, g: 200, b: 0 };   // yellow

    println!();
    println!("Cumulative hours: expected vs recorded   {from} → {to}");

    Chart::new(180, 180, 0.0, x_max)
        .linecolorplot(&Shape::Lines(&exp_pts), expected_color)
        .linecolorplot(&Shape::Lines(&rec_pts), recorded_color)
        .display();

    println!("── expected (cyan)   ── recorded (yellow)");
}

/// Computes the cumulative series used by file exports.
///
/// Each entry `(d, cum_e, cum_r)` is the cumulative total **as of the start
/// of day `d`** (i.e. before any of day `d`'s hours are added). One trailing
/// entry at `last + 1 day` carries the final post-last-day totals, so the
/// line segment from `d` to `d + 1 day` represents the contribution of day
/// `d` and visually sits in day `d`'s column — aligning with the background
/// bands.
fn cumulative_series(
    days: &[NaiveDate],
    schedule: &Schedule,
    recorded_by_day: &HashMap<NaiveDate, f64>,
) -> Vec<(NaiveDate, f64, f64)> {
    let mut cum_e = 0.0_f64;
    let mut cum_r = 0.0_f64;
    let mut out: Vec<(NaiveDate, f64, f64)> = Vec::with_capacity(days.len() + 1);
    for &d in days {
        out.push((d, cum_e, cum_r));
        cum_e += schedule.expected_hours_on_day(d);
        cum_r += *recorded_by_day.get(&d).unwrap_or(&0.0);
    }
    if let Some(&last) = days.last() {
        out.push((last + Duration::days(1), cum_e, cum_r));
    }
    out
}

/// Draws the cumulative-hours chart onto a plotters drawing area.
/// Used by both the SVG file export and the in-memory SVG that backs the PDF export.
fn draw_evolution_chart<DB>(
    area: &DrawingArea<DB, plotters::coord::Shift>,
    days: &[NaiveDate],
    series: &[(NaiveDate, f64, f64)],
    schedule: &Schedule,
) -> Result<()>
where
    DB: DrawingBackend,
    DB::ErrorType: 'static,
{
    area.fill(&WHITE).map_err(|e| anyhow!("fill: {e}"))?;

    let first = *days.first().expect("non-empty days");
    let last = *days.last().expect("non-empty days");
    // Pad the x-range by one day on each side. Note that the series itself
    // already extends to `last + 1 day` (the trailing close-out point), so
    // the right padding is measured from there.
    let x_from = first - Duration::days(1);
    let x_to = last + Duration::days(2);

    let y_max = series
        .iter()
        .map(|(_, e, r)| e.max(*r))
        .fold(0.0_f64, f64::max);
    let y_top = if y_max <= 0.0 { 1.0 } else { y_max * 1.05 };

    let mut chart = ChartBuilder::on(area)
        .caption(
            format!(
                "Cumulative hours: expected vs recorded   {} → {}",
                first.format("%Y-%m-%d"),
                last.format("%Y-%m-%d"),
            ),
            ("sans-serif", 24),
        )
        .margin(20)
        .x_label_area_size(50)
        .y_label_area_size(60)
        .build_cartesian_2d(x_from..x_to, 0.0_f64..y_top)
        .map_err(|e| anyhow!("build chart: {e}"))?;

    // Background bands for non-working days AND pending PTO. Drawn FIRST so
    // the grid and lines sit on top.
    let mut bands_present: HashSet<BandKind> = HashSet::new();
    let band_rects: Vec<Rectangle<(NaiveDate, f64)>> = days
        .iter()
        .filter_map(|d| day_band(schedule, *d).map(|b| (*d, b)))
        .map(|(d, band)| {
            bands_present.insert(band);
            let start = d;
            let end = d + Duration::days(1);
            Rectangle::new(
                [(start, 0.0_f64), (end, y_top)],
                band_color(band).filled(),
            )
        })
        .collect();
    chart
        .draw_series(band_rects)
        .map_err(|e| anyhow!("draw bands: {e}"))?;

    chart
        .configure_mesh()
        .x_desc("date")
        .y_desc("hours")
        .x_label_formatter(&|d| d.format("%Y-%m-%d").to_string())
        .x_labels(10)
        .y_labels(10)
        .light_line_style(RGBColor(230, 230, 230))
        .draw()
        .map_err(|e| anyhow!("draw mesh: {e}"))?;

    let expected_color = RGBColor(40, 90, 200); // blue
    let recorded_color = RGBColor(200, 50, 50); // red

    chart
        .draw_series(LineSeries::new(
            series.iter().map(|(d, e, _)| (*d, *e)),
            expected_color.stroke_width(2),
        ))
        .map_err(|e| anyhow!("draw expected: {e}"))?
        .label("expected")
        .legend(move |(x, y)| {
            PathElement::new(vec![(x, y), (x + 20, y)], expected_color.stroke_width(2))
        });

    chart
        .draw_series(LineSeries::new(
            series.iter().map(|(d, _, r)| (*d, *r)),
            recorded_color.stroke_width(2),
        ))
        .map_err(|e| anyhow!("draw recorded: {e}"))?
        .label("recorded")
        .legend(move |(x, y)| {
            PathElement::new(vec![(x, y), (x + 20, y)], recorded_color.stroke_width(2))
        });

    // Add a legend entry for each band that actually appears in the chart.
    // Each entry is registered via an empty series that carries only a
    // coloured-rectangle legend marker.
    let mut ordered: Vec<BandKind> = bands_present.into_iter().collect();
    ordered.sort_by_key(|b| band_sort_key(*b));
    for band in ordered {
        let color = band_color(band);
        chart
            .draw_series(std::iter::empty::<Rectangle<(NaiveDate, f64)>>())
            .map_err(|e| anyhow!("draw legend marker: {e}"))?
            .label(band_label(band))
            .legend(move |(x, y)| {
                Rectangle::new([(x, y - 6), (x + 18, y + 6)], color.filled())
            });
    }

    chart
        .configure_series_labels()
        .position(SeriesLabelPosition::UpperLeft)
        .background_style(WHITE.mix(0.85))
        .border_style(BLACK)
        .draw()
        .map_err(|e| anyhow!("draw legend: {e}"))?;

    area.present().map_err(|e| anyhow!("present: {e}"))?;
    Ok(())
}

/// Writes the cumulative-hours line graph to `path` as SVG.
pub fn write_evolution_graph_svg(
    days: &[NaiveDate],
    schedule: &Schedule,
    recorded_by_day: &HashMap<NaiveDate, f64>,
    path: &Path,
) -> Result<()> {
    if days.len() < 2 {
        return Err(anyhow!("need at least 2 days to render a graph"));
    }
    let series = cumulative_series(days, schedule, recorded_by_day);
    let root = SVGBackend::new(path, (1200, 700)).into_drawing_area();
    draw_evolution_chart(&root, days, &series, schedule)
}

/// Writes the cumulative-hours line graph to `path` as PDF (via in-memory SVG).
pub fn write_evolution_graph_pdf(
    days: &[NaiveDate],
    schedule: &Schedule,
    recorded_by_day: &HashMap<NaiveDate, f64>,
    path: &Path,
) -> Result<()> {
    if days.len() < 2 {
        return Err(anyhow!("need at least 2 days to render a graph"));
    }
    let series = cumulative_series(days, schedule, recorded_by_day);

    let mut svg_buf = String::new();
    {
        let root = SVGBackend::with_string(&mut svg_buf, (1200, 700)).into_drawing_area();
        draw_evolution_chart(&root, days, &series, schedule)?;
    }

    let usvg_options = svg2pdf::usvg::Options::default();
    let tree = svg2pdf::usvg::Tree::from_str(&svg_buf, &usvg_options)
        .map_err(|e| anyhow!("parse svg: {e}"))?;
    let pdf_bytes = svg2pdf::to_pdf(
        &tree,
        svg2pdf::ConversionOptions::default(),
        svg2pdf::PageOptions::default(),
    )
    .map_err(|e| anyhow!("svg2pdf: {e}"))?;

    std::fs::write(path, pdf_bytes).context("write pdf file")?;
    Ok(())
}
