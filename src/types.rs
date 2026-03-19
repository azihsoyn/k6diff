use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct K6Result {
    pub script: Option<String>,
    pub scenarios: Vec<Scenario>,
    pub check_groups: Vec<CheckGroup>,
    pub metrics: BTreeMap<String, Metric>,
    pub thresholds_crossed: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Scenario {
    pub name: String,
    pub description: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CheckGroup {
    pub name: String,
    pub checks: Vec<Check>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Check {
    pub name: String,
    pub passed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Metric {
    pub kind: MetricKind,
    pub threshold_crossed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum MetricKind {
    Trend {
        avg: String,
        min: String,
        med: String,
        max: String,
        p90: String,
        p95: String,
    },
    Counter {
        value: String,
        rate: String,
    },
    Rate {
        rate: String,
        passes: u64,
        fails: u64,
    },
    Gauge {
        value: String,
        min: String,
        max: String,
    },
}
