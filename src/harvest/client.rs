use std::collections::HashMap;
use std::thread;
use std::time::Duration;

use anyhow::{anyhow, Context, Result};
use chrono::NaiveDate;
use reqwest::blocking::Client;
use reqwest::header::{HeaderMap, HeaderValue, ACCEPT, AUTHORIZATION, USER_AGENT};
use reqwest::StatusCode;
use serde::Deserialize;

const API_BASE: &str = "https://api.harvestapp.com/v2";

pub struct HarvestAuth {
    pub account_id: String,
    pub access_token: String,
    pub user_agent: String,
}

pub struct HarvestClient {
    http: Client,
}

#[derive(Debug, Deserialize)]
pub struct MeUser {
    pub id: i64,
    #[serde(default)]
    pub first_name: String,
    #[serde(default)]
    pub last_name: String,
    #[serde(default)]
    pub email: String,
}

#[derive(Debug, Deserialize)]
struct TimeEntriesPage {
    time_entries: Vec<TimeEntry>,
    #[serde(default)]
    total_pages: u32,
    #[serde(default = "default_page", rename = "page")]
    _page: u32,
}

fn default_page() -> u32 {
    1
}

#[derive(Debug, Deserialize)]
struct TimeEntry {
    spent_date: String,
    hours: f64,
    user: TimeEntryUser,
}

#[derive(Debug, Deserialize)]
struct TimeEntryUser {
    id: i64,
}

impl HarvestClient {
    pub fn new(auth: HarvestAuth) -> Result<Self> {
        let mut headers = HeaderMap::new();
        headers.insert(
            AUTHORIZATION,
            HeaderValue::from_str(&format!("Bearer {}", auth.access_token))
                .map_err(|e| anyhow!("invalid access token for header: {e}"))?,
        );
        headers.insert(
            "Harvest-Account-Id",
            HeaderValue::from_str(&auth.account_id)
                .map_err(|e| anyhow!("invalid account id for header: {e}"))?,
        );
        headers.insert(
            USER_AGENT,
            HeaderValue::from_str(&auth.user_agent)
                .map_err(|e| anyhow!("invalid user agent for header: {e}"))?,
        );
        headers.insert(ACCEPT, HeaderValue::from_static("application/json"));

        let http = Client::builder()
            .default_headers(headers)
            .build()
            .context("build HTTP client")?;

        Ok(Self { http })
    }

    pub fn current_user(&self) -> Result<MeUser> {
        let url = format!("{API_BASE}/users/me");
        let me: MeUser = self
            .get_json_with_retry(&url)?
            .json()
            .context("decode /users/me JSON")?;
        Ok(me)
    }

    /// Fetches all time entries in `[from, to]` for `user_id` (Harvest `from` / `to` are inclusive on `spent_date`).
    pub fn time_entries_hours_by_day(
        &self,
        user_id: i64,
        from: NaiveDate,
        to: NaiveDate,
    ) -> Result<HashMap<NaiveDate, f64>> {
        let mut totals: HashMap<NaiveDate, f64> = HashMap::new();
        let mut page = 1u32;
        loop {
            let url = format!(
                "{API_BASE}/time_entries?user_id={user_id}&from={}&to={}&page={page}&per_page=2000",
                from.format("%Y-%m-%d"),
                to.format("%Y-%m-%d")
            );
            let resp: TimeEntriesPage = self
                .get_json_with_retry(&url)?
                .json()
                .with_context(|| format!("decode time entries page {page}"))?;

            for e in resp.time_entries {
                if e.user.id != user_id {
                    continue;
                }
                let d = NaiveDate::parse_from_str(&e.spent_date, "%Y-%m-%d")
                    .with_context(|| format!("parse spent_date {:?}", e.spent_date))?;
                *totals.entry(d).or_insert(0.0) += e.hours;
            }

            let total_pages = resp.total_pages.max(1);
            if page >= total_pages {
                break;
            }
            page += 1;
        }
        Ok(totals)
    }

    fn get_json_with_retry(&self, url: &str) -> Result<reqwest::blocking::Response> {
        const MAX_ATTEMPTS: u32 = 12;
        for _attempt in 0..MAX_ATTEMPTS {
            let response = self.http.get(url).send().context("HTTP GET request")?;
            let status = response.status();
            if status == StatusCode::TOO_MANY_REQUESTS {
                let wait = retry_after_seconds(&response).unwrap_or(15);
                thread::sleep(Duration::from_secs(wait));
                continue;
            }
            if !status.is_success() {
                let body = response.text().unwrap_or_default();
                anyhow::bail!("Harvest API error {status} for {url}: {body}");
            }
            return Ok(response);
        }
        Err(anyhow!(
            "Harvest API: too many 429 responses for {url} after {MAX_ATTEMPTS} attempts"
        ))
    }
}

fn retry_after_seconds(response: &reqwest::blocking::Response) -> Option<u64> {
    response
        .headers()
        .get("retry-after")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse().ok())
}
