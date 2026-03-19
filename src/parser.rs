use anyhow::Result;
use regex::Regex;
use std::collections::BTreeMap;

use crate::types::{Check, CheckGroup, K6Result, Metric, MetricKind, Scenario};

pub fn parse_k6_output(input: &str) -> Result<K6Result> {
    let clean = preprocess(input);
    let script = parse_script(&clean);
    let scenarios = parse_scenarios(&clean);
    let check_groups = parse_check_groups(&clean);
    let metrics = parse_metrics(&clean)?;
    let thresholds_crossed = parse_thresholds_crossed(&clean);

    Ok(K6Result {
        script,
        scenarios,
        check_groups,
        metrics,
        thresholds_crossed,
    })
}

/// Strip ANSI escape codes and remove progress/log lines
fn preprocess(input: &str) -> String {
    // Strip ANSI escape codes: ESC[...m and ESC[...;...m etc.
    let ansi_re = Regex::new(r"\x1b\[[0-9;]*m").unwrap();
    let stripped = ansi_re.replace_all(input, "");

    // Filter out noise lines
    let progress_re = Regex::new(r"^running \(\d+m\d+").unwrap();
    let bar_re = Regex::new(r"^\S+\s+[↓✓]?\s*\[\s*\d+%\s*\]").unwrap();
    // Filter log lines, but keep ones containing threshold info
    let log_re = Regex::new(r#"^(INFO\[|WARN\[)"#).unwrap();
    let log_noise_re = Regex::new(r#"^(time="|ERRO\[)"#).unwrap();
    let threshold_re = Regex::new(r"thresholds on metrics").unwrap();
    let banner_re = Regex::new(r"^(\s*/\\|.*Grafana|.*\|\\|.*\|_\|)").unwrap();

    stripped
        .lines()
        .filter(|line| {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                return true;
            }
            !progress_re.is_match(trimmed)
                && !bar_re.is_match(trimmed)
                && !log_re.is_match(trimmed)
                && !(log_noise_re.is_match(trimmed) && !threshold_re.is_match(trimmed))
                && !banner_re.is_match(trimmed)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn parse_script(input: &str) -> Option<String> {
    let re = Regex::new(r"script:\s+(.+)").unwrap();
    re.captures(input).map(|c| c[1].trim().to_string())
}

fn parse_scenarios(input: &str) -> Vec<Scenario> {
    let re = Regex::new(r"\*\s+(\w+):\s+(.+)").unwrap();
    re.captures_iter(input)
        .map(|c| Scenario {
            name: c[1].to_string(),
            description: c[2].trim().to_string(),
        })
        .collect()
}

fn parse_check_groups(input: &str) -> Vec<CheckGroup> {
    let group_re = Regex::new(r"(?m)^\s+█\s+(.+)$").unwrap();
    let check_re = Regex::new(r"(?m)^\s+([✓✗])\s+(.+)$").unwrap();

    let mut groups = Vec::new();
    let lines: Vec<&str> = input.lines().collect();

    let mut i = 0;
    while i < lines.len() {
        if let Some(cap) = group_re.captures(lines[i]) {
            let name = cap[1].trim().to_string();
            let mut checks = Vec::new();
            let mut j = i + 1;
            while j < lines.len() {
                if group_re.is_match(lines[j]) {
                    break;
                }
                // Stop if we hit the metrics section (lines with "...: ")
                if lines[j].contains("...:") {
                    break;
                }
                if let Some(check_cap) = check_re.captures(lines[j]) {
                    let passed = check_cap[1].contains('✓');
                    let check_name = check_cap[2].trim().to_string();
                    // Check if next line has pass/fail counts (↳ line)
                    // e.g., "↳  99% — ✓ 2831 / ✗ 2"
                    // We still record passed/failed based on the ✓/✗ on the check line
                    checks.push(Check {
                        name: check_name,
                        passed,
                    });
                }
                j += 1;
            }
            groups.push(CheckGroup { name, checks });
            i = j;
        } else {
            i += 1;
        }
    }

    groups
}

fn parse_metrics(input: &str) -> Result<BTreeMap<String, Metric>> {
    let mut metrics = BTreeMap::new();

    // Trend metrics: name...: avg=X min=Y med=Z max=W p(90)=A p(95)=B
    let trend_re = Regex::new(
        r"(?m)^\s+([✓✗])?\s*([\w\.\{\}:_ =]+?)\.{2,}:\s+avg=(\S+)\s+min=(\S+)\s+med=(\S+)\s+max=(\S+)\s+p\(90\)=(\S+)\s+p\(95\)=(\S+)"
    ).unwrap();

    for cap in trend_re.captures_iter(input) {
        let threshold_status = cap.get(1).map(|m| m.as_str().contains('✗'));
        let name = cap[2].trim().to_string();
        let metric = Metric {
            kind: MetricKind::Trend {
                avg: cap[3].to_string(),
                min: cap[4].to_string(),
                med: cap[5].to_string(),
                max: cap[6].to_string(),
                p90: cap[7].to_string(),
                p95: cap[8].to_string(),
            },
            threshold_crossed: threshold_status.unwrap_or(false),
        };
        metrics.insert(name, metric);
    }

    // Counter metrics: name...: 1.6 GB  9.6 MB/s  or  name...: 29484   171.868996/s
    let counter_re = Regex::new(
        r"(?m)^\s+([✓✗])?\s*([\w\.\{\}:_ =]+?)\.{2,}:\s+([\d.]+ \w+)\s+([\d.]+\s*\S+/s)"
    ).unwrap();

    for cap in counter_re.captures_iter(input) {
        let threshold_status = cap.get(1).map(|m| m.as_str().contains('✗'));
        let name = cap[2].trim().to_string();
        if metrics.contains_key(&name) {
            continue;
        }
        let metric = Metric {
            kind: MetricKind::Counter {
                value: cap[3].to_string(),
                rate: cap[4].trim().to_string(),
            },
            threshold_crossed: threshold_status.unwrap_or(false),
        };
        metrics.insert(name, metric);
    }

    // Simple counter: name...: 29484   171.868996/s
    let simple_counter_re = Regex::new(
        r"(?m)^\s+([✓✗])?\s*([\w\.\{\}:_ =]+?)\.{2,}:\s+(\d+)\s+([\d.]+/s)"
    ).unwrap();

    for cap in simple_counter_re.captures_iter(input) {
        let threshold_status = cap.get(1).map(|m| m.as_str().contains('✗'));
        let name = cap[2].trim().to_string();
        if metrics.contains_key(&name) {
            continue;
        }
        let metric = Metric {
            kind: MetricKind::Counter {
                value: cap[3].to_string(),
                rate: cap[4].to_string(),
            },
            threshold_crossed: threshold_status.unwrap_or(false),
        };
        metrics.insert(name, metric);
    }

    // Rate metrics: name...: 100.00% ✓ 29482 ✗ 0
    let rate_re = Regex::new(
        r"(?m)^\s+([✓✗])?\s*([\w\.\{\}:_ =]+?)\.{2,}:\s+([\d.]+%)\s+✓\s+(\d+)\s+✗\s+(\d+)"
    ).unwrap();

    for cap in rate_re.captures_iter(input) {
        let threshold_status = cap.get(1).map(|m| m.as_str().contains('✗'));
        let name = cap[2].trim().to_string();
        if metrics.contains_key(&name) {
            continue;
        }
        let metric = Metric {
            kind: MetricKind::Rate {
                rate: cap[3].to_string(),
                passes: cap[4].parse().unwrap_or(0),
                fails: cap[5].parse().unwrap_or(0),
            },
            threshold_crossed: threshold_status.unwrap_or(false),
        };
        metrics.insert(name, metric);
    }

    // Gauge metrics: name...: 1  min=0  max=100
    let gauge_re = Regex::new(
        r"(?m)^\s+([✓✗])?\s*([\w\.\{\}:_ =]+?)\.{2,}:\s+(\d+)\s+min=(\S+)\s+max=(\S+)"
    ).unwrap();

    for cap in gauge_re.captures_iter(input) {
        let threshold_status = cap.get(1).map(|m| m.as_str().contains('✗'));
        let name = cap[2].trim().to_string();
        if metrics.contains_key(&name) {
            continue;
        }
        let metric = Metric {
            kind: MetricKind::Gauge {
                value: cap[3].to_string(),
                min: cap[4].to_string(),
                max: cap[5].to_string(),
            },
            threshold_crossed: threshold_status.unwrap_or(false),
        };
        metrics.insert(name, metric);
    }

    Ok(metrics)
}

fn parse_thresholds_crossed(input: &str) -> Vec<String> {
    let re = Regex::new(r"thresholds on metrics '([^']+)' have been crossed").unwrap();
    if let Some(cap) = re.captures(input) {
        cap[1].split(", ").map(|s| s.trim().to_string()).collect()
    } else {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_sample_output() {
        let input = include_str!("../testdata/sample1.txt");
        let result = parse_k6_output(input).unwrap();

        assert_eq!(result.script.as_deref(), Some("k6/dashboard-load-test.js"));
        assert_eq!(result.scenarios.len(), 1);
        assert_eq!(result.scenarios[0].name, "dashboard_view");
        assert_eq!(result.check_groups.len(), 2);
        assert!(!result.metrics.is_empty());
        assert!(result.thresholds_crossed.contains(&"aggregate_time".to_string()));
    }

    #[test]
    fn test_strip_ansi_codes() {
        let input = "\x1b[31m✗\x1b[0m aggregate_time\x1b[2m.................:\x1b[0m avg=\x1b[36m5.26s\x1b[0m    min=\x1b[36m41ms\x1b[0m    med=\x1b[36m4.14s\x1b[0m    max=\x1b[36m24.88s\x1b[0m   p(90)=\x1b[36m10.47s\x1b[0m  p(95)=\x1b[36m12.97s\x1b[0m";
        let clean = preprocess(input);
        assert!(clean.contains("avg=5.26s"));
        assert!(!clean.contains("\x1b"));
    }

    #[test]
    fn test_filter_progress_lines() {
        let input = "running (1m30.0s), 500/500 VUs, 733 complete and 0 interrupted iterations\ndashboard_view   [  37% ] 500/500 VUs  1m29.5s/4m00.0s\n     script: test.js\n";
        let clean = preprocess(input);
        assert!(!clean.contains("running (1m30.0s)"));
        assert!(!clean.contains("37%"));
        assert!(clean.contains("script: test.js"));
    }
}
