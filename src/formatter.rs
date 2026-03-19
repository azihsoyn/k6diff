use crate::types::{K6Result, MetricKind};
use anyhow::Result;
use colored::Colorize;

pub enum OutputFormat {
    Text,
    Json,
    Tsv,
}

impl OutputFormat {
    pub fn from_str(s: &str) -> Result<Self> {
        match s.to_lowercase().as_str() {
            "text" | "txt" => Ok(OutputFormat::Text),
            "json" => Ok(OutputFormat::Json),
            "tsv" => Ok(OutputFormat::Tsv),
            _ => anyhow::bail!("Unsupported format: {}. Use text, json, or tsv", s),
        }
    }
}

pub fn format_result(result: &K6Result, format: &OutputFormat) -> Result<String> {
    match format {
        OutputFormat::Text => format_text(result),
        OutputFormat::Json => format_json(result),
        OutputFormat::Tsv => format_tsv(result),
    }
}

fn format_text(result: &K6Result) -> Result<String> {
    let mut out = String::new();

    // Header
    if let Some(ref script) = result.script {
        out.push_str(&format!("  {} {}\n", "script:".dimmed(), script));
    }
    if !result.scenarios.is_empty() {
        for s in &result.scenarios {
            out.push_str(&format!(
                "  {} {} ({})\n",
                "scenario:".dimmed(),
                s.name.bold(),
                s.description.dimmed()
            ));
        }
    }

    // Checks
    if !result.check_groups.is_empty() {
        out.push('\n');
        for g in &result.check_groups {
            out.push_str(&format!("  {} {}\n", "█".dimmed(), g.name.bold()));
            for c in &g.checks {
                if c.passed {
                    out.push_str(&format!("    {} {}\n", "✓".green(), c.name));
                } else {
                    out.push_str(&format!("    {} {}\n", "✗".red(), c.name.red()));
                }
            }
            out.push('\n');
        }
    }

    // Collect metrics by type
    let mut trends: Vec<(&String, &MetricKind, bool)> = Vec::new();
    let mut rates: Vec<(&String, &MetricKind, bool)> = Vec::new();
    let mut counters: Vec<(&String, &MetricKind, bool)> = Vec::new();
    let mut gauges: Vec<(&String, &MetricKind, bool)> = Vec::new();

    for (name, metric) in &result.metrics {
        match &metric.kind {
            MetricKind::Trend { .. } => trends.push((name, &metric.kind, metric.threshold_crossed)),
            MetricKind::Rate { .. } => rates.push((name, &metric.kind, metric.threshold_crossed)),
            MetricKind::Counter { .. } => {
                counters.push((name, &metric.kind, metric.threshold_crossed))
            }
            MetricKind::Gauge { .. } => gauges.push((name, &metric.kind, metric.threshold_crossed)),
        }
    }

    // Trend metrics table
    if !trends.is_empty() {
        let header = format!(
            "  {:<30} {:>10} {:>10} {:>10} {:>10} {:>10} {:>10}",
            "metric", "avg", "min", "med", "max", "p90", "p95"
        );
        out.push_str(&format!("  {}\n", "Trend Metrics".bold().underline()));
        out.push_str(&format!("{}\n", header.dimmed()));
        out.push_str(&format!("  {}\n", "─".repeat(92).dimmed()));

        for (name, kind, crossed) in &trends {
            if let MetricKind::Trend {
                avg,
                min,
                med,
                max,
                p90,
                p95,
            } = kind
            {
                let mark = if *crossed {
                    "✗ ".red().to_string()
                } else {
                    "  ".to_string()
                };
                let line = format!(
                    "{}{:<28} {:>10} {:>10} {:>10} {:>10} {:>10} {:>10}",
                    mark, name, avg, min, med, max, p90, p95
                );
                if *crossed {
                    out.push_str(&format!("{}\n", line.red()));
                } else {
                    out.push_str(&format!("{}\n", line));
                }
            }
        }
        out.push('\n');
    }

    // Rate metrics table
    if !rates.is_empty() {
        let header = format!(
            "  {:<30} {:>10} {:>10} {:>10}",
            "metric", "rate", "passes", "fails"
        );
        out.push_str(&format!("  {}\n", "Rate Metrics".bold().underline()));
        out.push_str(&format!("{}\n", header.dimmed()));
        out.push_str(&format!("  {}\n", "─".repeat(62).dimmed()));

        for (name, kind, crossed) in &rates {
            if let MetricKind::Rate {
                rate,
                passes,
                fails,
            } = kind
            {
                let mark = if *crossed {
                    "✗ ".red().to_string()
                } else {
                    "  ".to_string()
                };
                let line = format!(
                    "{}{:<28} {:>10} {:>10} {:>10}",
                    mark, name, rate, passes, fails
                );
                if *crossed {
                    out.push_str(&format!("{}\n", line.red()));
                } else {
                    out.push_str(&format!("{}\n", line));
                }
            }
        }
        out.push('\n');
    }

    // Counter metrics table
    if !counters.is_empty() {
        let header = format!("  {:<30} {:>14} {:>16}", "metric", "value", "rate");
        out.push_str(&format!("  {}\n", "Counter Metrics".bold().underline()));
        out.push_str(&format!("{}\n", header.dimmed()));
        out.push_str(&format!("  {}\n", "─".repeat(62).dimmed()));

        for (name, kind, _crossed) in &counters {
            if let MetricKind::Counter { value, rate } = kind {
                out.push_str(&format!(
                    "  {:<30} {:>14} {:>16}\n",
                    name, value, rate
                ));
            }
        }
        out.push('\n');
    }

    // Gauge metrics table
    if !gauges.is_empty() {
        let header = format!(
            "  {:<30} {:>10} {:>10} {:>10}",
            "metric", "value", "min", "max"
        );
        out.push_str(&format!("  {}\n", "Gauge Metrics".bold().underline()));
        out.push_str(&format!("{}\n", header.dimmed()));
        out.push_str(&format!("  {}\n", "─".repeat(62).dimmed()));

        for (name, kind, _crossed) in &gauges {
            if let MetricKind::Gauge { value, min, max } = kind {
                out.push_str(&format!(
                    "  {:<30} {:>10} {:>10} {:>10}\n",
                    name, value, min, max
                ));
            }
        }
        out.push('\n');
    }

    // Thresholds crossed
    if !result.thresholds_crossed.is_empty() {
        out.push_str(&format!(
            "  {}\n",
            "Thresholds Crossed".bold().red().underline()
        ));
        for name in &result.thresholds_crossed {
            out.push_str(&format!("  {} {}\n", "✗".red(), name.red()));
        }
        out.push('\n');
    }

    Ok(out)
}

fn format_json(result: &K6Result) -> Result<String> {
    Ok(serde_json::to_string_pretty(result)?)
}

fn format_tsv(result: &K6Result) -> Result<String> {
    let mut out = String::new();

    // Header
    out.push_str(
        "metric\ttype\tavg\tmin\tmed\tmax\tp90\tp95\tvalue\trate\tpasses\tfails\tthreshold_crossed\n",
    );

    for (name, metric) in &result.metrics {
        let crossed = if metric.threshold_crossed {
            "true"
        } else {
            "false"
        };
        match &metric.kind {
            MetricKind::Trend {
                avg,
                min,
                med,
                max,
                p90,
                p95,
            } => {
                out.push_str(&format!(
                    "{}\ttrend\t{}\t{}\t{}\t{}\t{}\t{}\t\t\t\t\t{}\n",
                    name, avg, min, med, max, p90, p95, crossed
                ));
            }
            MetricKind::Counter { value, rate } => {
                out.push_str(&format!(
                    "{}\tcounter\t\t\t\t\t\t\t{}\t{}\t\t\t{}\n",
                    name, value, rate, crossed
                ));
            }
            MetricKind::Rate { rate, passes, fails } => {
                out.push_str(&format!(
                    "{}\trate\t\t\t\t\t\t\t\t{}\t{}\t{}\t{}\n",
                    name, rate, passes, fails, crossed
                ));
            }
            MetricKind::Gauge { value, min, max } => {
                out.push_str(&format!(
                    "{}\tgauge\t\t{}\t\t{}\t\t\t{}\t\t\t\t{}\n",
                    name, min, max, value, crossed
                ));
            }
        }
    }

    Ok(out)
}
