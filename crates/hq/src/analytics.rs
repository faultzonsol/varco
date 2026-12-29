//! Visitors (hq's `analytics` plugin): who visits the projects' sites.
//! `GET /api/analytics` with a project is its report; without one, every
//! site the token can read, in one request. Only while
//! [`crate::Me::has_plugin`]`("analytics")`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::client::Client;
use crate::de;
use crate::error::Result;

/// The periods hq knows, in its words: `1d` is today.
pub const VISITOR_RANGES: [(&str, &str); 5] = [
    ("1d", "Today"),
    ("7d", "7 days"),
    ("30d", "30 days"),
    ("90d", "3 months"),
    ("12m", "12 months"),
];

/// A period's sums. Visitors over more than a day are each day's visitors
/// added up (the hash changes every day, by design).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VisitorTotals {
    #[serde(deserialize_with = "de::nullable")]
    pub views: u64,
    #[serde(deserialize_with = "de::nullable")]
    pub visitors: u64,
    #[serde(deserialize_with = "de::nullable")]
    pub visits: u64,
    /// Visits of a single page and nothing else.
    #[serde(deserialize_with = "de::nullable")]
    pub bounces: u64,
    #[serde(deserialize_with = "de::nullable")]
    pub duration_s: u64,
    #[serde(deserialize_with = "de::nullable")]
    pub events: u64,
}

impl VisitorTotals {
    /// Share of visits that left after one page (`None` without visits).
    pub fn bounce_rate(&self) -> Option<f64> {
        (self.visits > 0).then(|| self.bounces as f64 / self.visits as f64)
    }

    /// Seconds from the first page to the last, per visit.
    pub fn time_per_visit(&self) -> Option<f64> {
        (self.visits > 0).then(|| self.duration_s as f64 / self.visits as f64)
    }
}

/// One day of the chart.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VisitorDay {
    /// `YYYY-MM-DD`, UTC.
    #[serde(deserialize_with = "de::nullable")]
    pub day: String,
    #[serde(deserialize_with = "de::nullable")]
    pub views: u64,
    #[serde(deserialize_with = "de::nullable")]
    pub visitors: u64,
}

/// One value of a breakdown: a page, a source, a country…
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VisitorRow {
    /// `""` is a direct visit (for `ref`); `"(other)"` adds up the rest.
    #[serde(deserialize_with = "de::nullable")]
    pub value: String,
    #[serde(deserialize_with = "de::nullable")]
    pub views: u64,
    #[serde(deserialize_with = "de::nullable")]
    pub visitors: u64,
    #[serde(deserialize_with = "de::nullable")]
    pub visits: u64,
    #[serde(deserialize_with = "de::nullable")]
    pub events: u64,
}

/// A breakdown's first rows, and how many more hq has.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VisitorTop {
    #[serde(deserialize_with = "de::nullable")]
    pub rows: Vec<VisitorRow>,
    #[serde(deserialize_with = "de::nullable")]
    pub more: u64,
}

/// What was not counted today: robots, addresses sending too much, hits past
/// the day's cap.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VisitorsIgnored {
    #[serde(deserialize_with = "de::nullable")]
    pub bots: u64,
    #[serde(deserialize_with = "de::nullable")]
    pub limited: u64,
    #[serde(deserialize_with = "de::nullable")]
    pub capped: u64,
}

/// `GET /api/analytics?project=<slug>&range=`: one project's visitors.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VisitorReport {
    #[serde(deserialize_with = "de::nullable")]
    pub project: String,
    #[serde(deserialize_with = "de::nullable")]
    pub name: String,
    #[serde(deserialize_with = "de::nullable")]
    pub range: String,
    /// Its manifest asks to be counted.
    #[serde(deserialize_with = "de::flag")]
    pub tracked: bool,
    /// The sites hits are taken from.
    #[serde(deserialize_with = "de::nullable")]
    pub sites: Vec<String>,
    /// The sites that have visits.
    #[serde(deserialize_with = "de::nullable")]
    pub hosts: Vec<String>,
    #[serde(deserialize_with = "de::nullable")]
    pub totals: VisitorTotals,
    /// The same span just before.
    #[serde(deserialize_with = "de::nullable")]
    pub prev: VisitorTotals,
    #[serde(deserialize_with = "de::nullable")]
    pub series: Vec<VisitorDay>,
    /// By breakdown: `path`, `entry`, `ref`, `utm_source`, `utm_medium`,
    /// `utm_campaign`, `country`, `device`, `browser`, `os`, `event`.
    #[serde(deserialize_with = "de::nullable")]
    pub tops: BTreeMap<String, VisitorTop>,
    /// Some visit has a country (hq has Cloudflare in front).
    #[serde(deserialize_with = "de::flag")]
    pub countries: bool,
    #[serde(deserialize_with = "de::nullable")]
    pub ignored: VisitorsIgnored,
}

impl VisitorReport {
    /// A breakdown's rows (none when hq has nothing for it).
    pub fn top(&self, dim: &str) -> &[VisitorRow] {
        self.tops.get(dim).map(|t| t.rows.as_slice()).unwrap_or(&[])
    }
}

impl Client {
    /// `GET /api/analytics?project=<slug>&range=<range>`: a project's
    /// visitors (`range`: one of [`VISITOR_RANGES`]).
    pub async fn visitors(&self, project: &str, range: &str) -> Result<VisitorReport> {
        self.get(
            "/api/analytics",
            &[
                ("project", project.to_string()),
                ("range", range.to_string()),
            ],
        )
        .await
    }
}
