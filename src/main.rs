mod barcelona_holidays;
mod harvest;
mod leave_requests;
mod report;
mod schedule;

use std::env;
use std::path::PathBuf;

use anyhow::{bail, Context, Result};
use chrono::NaiveDate;
use clap::Parser;

use harvest::{HarvestAuth, HarvestClient, MeUser};
use leave_requests::LeaveData;
use report::{
    print_evolution_graph, print_evolution_table, write_evolution_graph_pdf,
    write_evolution_graph_svg,
};
use schedule::Schedule;

#[derive(Parser, Debug)]
#[command(
    name = "collita",
    about = "Compare Harvest logged hours to an expected schedule (8h weekdays by default)."
)]
struct Cli {
    /// Start date (inclusive, YYYY-MM-DD). Used for expected workdays and Harvest `from` filter.
    #[arg(long, value_name = "YYYY-MM-DD")]
    from: String,

    /// End date (inclusive, YYYY-MM-DD). Used for expected workdays and Harvest `to` filter.
    #[arg(long, value_name = "YYYY-MM-DD")]
    to: String,

    /// Expected hours on each scheduled workday (weekdays unless --include-weekends).
    #[arg(long, default_value_t = 8.0)]
    hours_per_workday: f64,

    /// Count Saturday and Sunday as workdays at `--hours-per-workday` each.
    #[arg(long)]
    include_weekends: bool,

    /// Do not subtract [Ajuntament de Barcelona public holidays](https://ajuntament.barcelona.cat/calendarifestius/ca/) from expected hours (by default those dates are non-workdays).
    #[arg(long)]
    no_barcelona_holidays: bool,

    /// Path to the YAML log of leave requests. Approved entries reduce expected hours; pending entries are shown on the chart but don't reduce hours.
    #[arg(long, value_name = "PATH", default_value = "data/leave_requests.yaml")]
    leave_requests: PathBuf,

    /// Harvest user id. Defaults to the authenticated user (`GET /v2/users/me`).
    #[arg(long)]
    user_id: Option<i64>,

    /// Also write the cumulative-hours graph to this SVG file.
    #[arg(long, value_name = "PATH")]
    svg: Option<PathBuf>,

    /// Also write the cumulative-hours graph to this PDF file.
    #[arg(long, value_name = "PATH")]
    pdf: Option<PathBuf>,
}

fn main() {
    if let Err(e) = run() {
        eprintln!("{e:#}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    if let Err(e) = dotenvy::dotenv() {
        if !e.not_found() {
            eprintln!("warning: could not load `.env`: {e}");
        }
    }
    let cli = Cli::parse();

    if cli.hours_per_workday < 0.0 {
        bail!("--hours-per-workday must be non-negative");
    }

    let from = parse_date(&cli.from, "--from")?;
    let to = parse_date(&cli.to, "--to")?;
    let days = Schedule::inclusive_date_range(from, to).context("date range")?;

    let auth = HarvestAuth {
        account_id: env_var("HARVEST_ACCOUNT_ID")?,
        access_token: env_var("HARVEST_ACCESS_TOKEN")?,
        user_agent: env_var("HARVEST_USER_AGENT")?,
    };

    let client = HarvestClient::new(auth).context("Harvest client")?;

    let me: Option<MeUser> = match cli.user_id {
        None => Some(client.current_user().context("fetch /v2/users/me")?),
        Some(_) => None,
    };

    let user_id = match cli.user_id {
        Some(id) => {
            println!("Using Harvest user {id} (--user-id)");
            id
        }
        None => {
            let m = me.as_ref().unwrap();
            println!(
                "Using Harvest user {} ({}) <{}>",
                m.id,
                format_name(m),
                m.email
            );
            m.id
        }
    };

    let recorded = client
        .time_entries_hours_by_day(user_id, from, to)
        .context("fetch time entries")?;

    let leave = leave_requests::load_from_file(&cli.leave_requests, cli.hours_per_workday)
        .with_context(|| format!("loading leave requests from {}", cli.leave_requests.display()))?;
    println!(
        "Loaded leave requests from {}: {} approved day(s), {} pending day(s)",
        cli.leave_requests.display(),
        leave.approved_hours_by_day.len(),
        leave.pending_buckets_by_day.len(),
    );

    let LeaveData {
        approved_hours_by_day,
        approved_buckets_by_day,
        pending_buckets_by_day,
    } = leave;

    let schedule = Schedule {
        hours_per_workday: cli.hours_per_workday,
        include_weekends: cli.include_weekends,
        exclude_barcelona_public_holidays: !cli.no_barcelona_holidays,
        pto_hours_by_day: Some(approved_hours_by_day),
        pto_buckets_by_day: Some(approved_buckets_by_day),
        pending_pto_buckets_by_day: Some(pending_buckets_by_day),
    };

    print_evolution_table(
        &days,
        &schedule,
        &recorded,
        schedule.pto_hours_by_day.as_ref(),
    );

    print_evolution_graph(&days, &schedule, &recorded);

    if let Some(path) = cli.svg.as_deref() {
        write_evolution_graph_svg(&days, &schedule, &recorded, path)
            .with_context(|| format!("writing SVG to {}", path.display()))?;
        println!("wrote SVG: {}", path.display());
    }
    if let Some(path) = cli.pdf.as_deref() {
        write_evolution_graph_pdf(&days, &schedule, &recorded, path)
            .with_context(|| format!("writing PDF to {}", path.display()))?;
        println!("wrote PDF: {}", path.display());
    }

    Ok(())
}

fn parse_date(s: &str, label: &str) -> Result<NaiveDate> {
    NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d")
        .with_context(|| format!("{label}: expected YYYY-MM-DD, got {s:?}"))
}

fn env_var(name: &str) -> Result<String> {
    env::var(name).with_context(|| format!("missing or invalid environment variable {name}"))
}

fn format_name(me: &MeUser) -> String {
    let t = format!("{} {}", me.first_name.trim(), me.last_name.trim());
    let t = t.trim().to_string();
    if t.is_empty() {
        "(no name)".into()
    } else {
        t
    }
}
