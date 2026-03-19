use anyhow::Result;
use serde::Deserialize;
use std::collections::BTreeMap;

use crate::types::{Check, CheckGroup, K6Result, Metric, MetricKind};

/// Raw k6 handleSummary() JSON structure
#[derive(Debug, Deserialize)]
struct K6Summary {
    #[serde(default)]
    root_group: Option<RootGroup>,
    #[serde(default)]
    metrics: BTreeMap<String, RawMetric>,
}

#[derive(Debug, Deserialize)]
struct RootGroup {
    #[serde(default)]
    name: String,
    #[serde(default)]
    groups: Vec<Group>,
    #[serde(default)]
    checks: Vec<RawCheck>,
}

#[derive(Debug, Deserialize)]
struct Group {
    #[serde(default)]
    name: String,
    #[serde(default)]
    groups: Vec<Group>,
    #[serde(default)]
    checks: Vec<RawCheck>,
}

#[derive(Debug, Deserialize)]
struct RawCheck {
    #[serde(default)]
    name: String,
    #[serde(default)]
    #[allow(dead_code)]
    passes: u64,
    #[serde(default)]
    fails: u64,
}

#[derive(Debug, Deserialize)]
struct RawMetric {
    #[serde(rename = "type")]
    metric_type: String,
    #[serde(default)]
    contains: String,
    #[serde(default)]
    values: BTreeMap<String, f64>,
    #[serde(default)]
    thresholds: BTreeMap<String, ThresholdResult>,
}

#[derive(Debug, Deserialize)]
struct ThresholdResult {
    ok: bool,
}

pub fn parse_k6_json(input: &str) -> Result<K6Result> {
    let summary: K6Summary = serde_json::from_str(input)?;

    let check_groups = if let Some(ref root) = summary.root_group {
        parse_groups(root)
    } else {
        Vec::new()
    };

    let mut metrics = BTreeMap::new();
    let mut thresholds_crossed = Vec::new();

    for (name, raw) in &summary.metrics {
        let threshold_crossed = raw.thresholds.values().any(|t| !t.ok);
        if threshold_crossed {
            thresholds_crossed.push(name.clone());
        }

        let kind = match raw.metric_type.as_str() {
            "trend" => {
                let unit = &raw.contains;
                MetricKind::Trend {
                    avg: format_value(raw.values.get("avg").copied().unwrap_or(0.0), unit),
                    min: format_value(raw.values.get("min").copied().unwrap_or(0.0), unit),
                    med: format_value(raw.values.get("med").copied().unwrap_or(0.0), unit),
                    max: format_value(raw.values.get("max").copied().unwrap_or(0.0), unit),
                    p90: format_value(raw.values.get("p(90)").copied().unwrap_or(0.0), unit),
                    p95: format_value(raw.values.get("p(95)").copied().unwrap_or(0.0), unit),
                }
            }
            "counter" => MetricKind::Counter {
                value: format_counter_value(raw.values.get("count").copied().unwrap_or(0.0)),
                rate: format!("{:.6}/s", raw.values.get("rate").copied().unwrap_or(0.0)),
            },
            "rate" => MetricKind::Rate {
                rate: format!(
                    "{:.2}%",
                    raw.values.get("rate").copied().unwrap_or(0.0) * 100.0
                ),
                passes: raw.values.get("passes").copied().unwrap_or(0.0) as u64,
                fails: raw.values.get("fails").copied().unwrap_or(0.0) as u64,
            },
            "gauge" => MetricKind::Gauge {
                value: format_counter_value(raw.values.get("value").copied().unwrap_or(0.0)),
                min: format_counter_value(raw.values.get("min").copied().unwrap_or(0.0)),
                max: format_counter_value(raw.values.get("max").copied().unwrap_or(0.0)),
            },
            _ => continue,
        };

        metrics.insert(
            name.clone(),
            Metric {
                kind,
                threshold_crossed,
            },
        );
    }

    thresholds_crossed.sort();

    Ok(K6Result {
        script: None,
        scenarios: Vec::new(),
        check_groups,
        metrics,
        thresholds_crossed,
    })
}

fn parse_groups(root: &RootGroup) -> Vec<CheckGroup> {
    let mut result = Vec::new();

    // Root-level checks
    if !root.checks.is_empty() {
        let name = if root.name.is_empty() {
            "(root)".to_string()
        } else {
            root.name.clone()
        };
        result.push(CheckGroup {
            name,
            checks: root.checks.iter().map(convert_check).collect(),
        });
    }

    for group in &root.groups {
        collect_group_checks(group, &mut result);
    }

    result
}

fn collect_group_checks(group: &Group, result: &mut Vec<CheckGroup>) {
    if !group.checks.is_empty() {
        result.push(CheckGroup {
            name: group.name.clone(),
            checks: group.checks.iter().map(convert_check).collect(),
        });
    }
    for sub in &group.groups {
        collect_group_checks(sub, result);
    }
}

fn convert_check(raw: &RawCheck) -> Check {
    Check {
        name: raw.name.clone(),
        passed: raw.fails == 0,
    }
}

/// Format a numeric value with appropriate duration unit
fn format_value(val: f64, unit: &str) -> String {
    if unit == "time" {
        // Values are in milliseconds from k6
        if val >= 1000.0 {
            format!("{:.2}s", val / 1000.0)
        } else if val >= 1.0 {
            format!("{:.2}ms", val)
        } else if val > 0.0 {
            format!("{:.2}µs", val * 1000.0)
        } else {
            "0s".to_string()
        }
    } else {
        format!("{}", val)
    }
}

fn format_counter_value(val: f64) -> String {
    if val == val.floor() {
        format!("{}", val as i64)
    } else {
        format!("{:.2}", val)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_k6_json() {
        let json = r#"{
            "root_group": {
                "name": "",
                "groups": [
                    {
                        "name": "signin",
                        "groups": [],
                        "checks": [
                            { "name": "signin: status 200", "passes": 100, "fails": 0 }
                        ]
                    }
                ],
                "checks": []
            },
            "metrics": {
                "http_req_duration": {
                    "type": "trend",
                    "contains": "time",
                    "values": {
                        "avg": 290.09,
                        "min": 13.39,
                        "med": 63.82,
                        "max": 23790.0,
                        "p(90)": 217.61,
                        "p(95)": 383.53
                    },
                    "thresholds": {
                        "p(95)<500": { "ok": true }
                    }
                },
                "checks": {
                    "type": "rate",
                    "contains": "default",
                    "values": {
                        "rate": 1.0,
                        "passes": 29482,
                        "fails": 0
                    },
                    "thresholds": {}
                }
            }
        }"#;

        let result = parse_k6_json(json).unwrap();
        assert_eq!(result.check_groups.len(), 1);
        assert_eq!(result.check_groups[0].name, "signin");
        assert!(result.check_groups[0].checks[0].passed);
        assert!(result.metrics.contains_key("http_req_duration"));
        assert!(result.metrics.contains_key("checks"));
    }
}
