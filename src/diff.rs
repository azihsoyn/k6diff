use crate::types::{K6Result, MetricKind};
use anyhow::Result;
use colored::Colorize;
use std::collections::BTreeSet;
use unicode_width::UnicodeWidthStr;

/// Get display width of a string (handles multibyte chars like →)
fn display_width(s: &str) -> usize {
    UnicodeWidthStr::width(s)
}

/// Center a bold string within a given width
fn pad_center(s: &str, width: usize) -> String {
    let sw = display_width(s);
    let total_pad = width.saturating_sub(sw);
    let left = total_pad / 2;
    let right = total_pad - left;
    format!("{}{}{}", " ".repeat(left), s.bold(), " ".repeat(right))
}

// ─── Compact (default) ───────────────────────────────────────────────

pub fn diff_results(base: &K6Result, target: &K6Result, threshold_pct: f64) -> Result<String> {
    let mut out = String::new();

    // Check changes
    let check_lines = build_check_changes(base, target);
    if !check_lines.is_empty() {
        out.push('\n');
        for line in &check_lines {
            out.push_str(&format!("  {}\n", line));
        }
    }

    let all_metric_names: BTreeSet<&String> = base
        .metrics
        .keys()
        .chain(target.metrics.keys())
        .collect();

    // Trend metrics ->matrix table
    let mut trend_rows: Vec<TrendMatrixRow> = Vec::new();
    // Other metrics ->simple rows
    let mut other_rows: Vec<SimpleRow> = Vec::new();

    for name in &all_metric_names {
        if is_internal_metric(name) {
            continue;
        }

        let base_metric = base.metrics.get(*name);
        let target_metric = target.metrics.get(*name);

        match (base_metric, target_metric) {
            (Some(b), Some(t)) => match (&b.kind, &t.kind) {
                (
                    MetricKind::Trend { avg: ba, med: bm, p95: bp, .. },
                    MetricKind::Trend { avg: ta, med: tm, p95: tp, .. },
                ) => {
                    trend_rows.push(TrendMatrixRow {
                        name: name.to_string(),
                        avg: build_cell_parts(ba, ta, threshold_pct),
                        med: build_cell_parts(bm, tm, threshold_pct),
                        p95: build_cell_parts(bp, tp, threshold_pct),
                    });
                }
                (MetricKind::Rate { rate: br, .. }, MetricKind::Rate { rate: tr, .. }) => {
                    let bp = parse_percentage(br);
                    let tp = parse_percentage(tr);
                    if let (Some(b), Some(t)) = (bp, tp) {
                        let diff = t - b;
                        if diff.abs() >= threshold_pct || diff.abs() > 0.001 {
                            other_rows.push(SimpleRow {
                                name: name.to_string(),
                                base: br.to_string(),
                                target: tr.to_string(),
                                change: format!("{:+.2}pp", diff),
                            });
                        }
                    }
                }
                (MetricKind::Counter { value: bv, rate: br }, MetricKind::Counter { value: tv, rate: tr }) => {
                    other_rows.push(SimpleRow {
                        name: name.to_string(),
                        base: bv.to_string(),
                        target: tv.to_string(),
                        change: format_counter_change(br, tr),
                    });
                }
                _ => {}
            },
            (Some(_), None) => {
                other_rows.push(SimpleRow {
                    name: name.to_string(),
                    base: "—".into(),
                    target: "—".into(),
                    change: "(removed)".into(),
                });
            }
            (None, Some(_)) => {
                other_rows.push(SimpleRow {
                    name: name.to_string(),
                    base: "—".into(),
                    target: "—".into(),
                    change: "(added)".into(),
                });
            }
            (None, None) => unreachable!(),
        }
    }

    // Draw trend matrix
    if !trend_rows.is_empty() {
        out.push('\n');
        out.push_str(&draw_trend_matrix(&trend_rows));
    }

    // Draw other metrics
    if !other_rows.is_empty() {
        out.push('\n');
        out.push_str(&draw_simple_table(&other_rows));
    }

    // Threshold changes
    let threshold_lines = build_threshold_changes(base, target);
    if !threshold_lines.is_empty() {
        out.push('\n');
        for line in &threshold_lines {
            out.push_str(&format!("  {}\n", line));
        }
    }

    out.push('\n');
    Ok(out)
}

fn is_internal_metric(name: &str) -> bool {
    matches!(
        name.as_ref(),
        "http_req_blocked"
            | "http_req_connecting"
            | "http_req_receiving"
            | "http_req_sending"
            | "http_req_tls_handshaking"
            | "http_req_waiting"
            | "group_duration"
            | "vus"
            | "vus_max"
            | "data_received"
            | "data_sent"
            | "{ expected_response:true }"
    )
}

// ─── Cell parts ──────────────────────────────────────────────────────

struct CellParts {
    base: String,
    target: String,
    pct: String,  // e.g. "-57.2%"
    mult: String, // e.g. "(2.3x)" or ""
}

fn build_cell_parts(base_val: &str, target_val: &str, threshold_pct: f64) -> CellParts {
    let b_ms = parse_duration_to_ms(base_val);
    let t_ms = parse_duration_to_ms(target_val);

    let (pct, mult) = match (b_ms, t_ms) {
        (Some(b), Some(t)) => {
            let p = if b != 0.0 { ((t - b) / b) * 100.0 } else { 0.0 };
            if p.abs() < threshold_pct {
                (String::new(), String::new())
            } else {
                let pct_str = format!("{:+.1}%", p);
                let mult_str = if b > 0.0 && t > 0.0 {
                    let ratio = if p < 0.0 { b / t } else { t / b };
                    if ratio >= 1.5 {
                        format!("({:.1}x)", ratio)
                    } else {
                        String::new()
                    }
                } else {
                    String::new()
                };
                (pct_str, mult_str)
            }
        }
        _ => (String::new(), String::new()),
    };

    CellParts {
        base: base_val.to_string(),
        target: target_val.to_string(),
        pct,
        mult,
    }
}

fn colorize_change(s: &str) -> String {
    if s.is_empty() || s == "—" {
        return s.dimmed().to_string();
    }

    // Parse the percentage value from strings like "+3.2%" or "-57.2%"
    let pct = s.trim_end_matches('%').parse::<f64>().unwrap_or(0.0);
    let abs_pct = pct.abs();

    if abs_pct <= 5.0 {
        // Small change: dim
        s.dimmed().to_string()
    } else if pct < 0.0 {
        // Improvement (faster)
        if abs_pct >= 30.0 {
            s.green().bold().to_string()
        } else {
            s.green().to_string()
        }
    } else {
        // Regression (slower)
        if abs_pct >= 30.0 {
            s.red().to_string()
        } else {
            s.yellow().to_string()
        }
    }
}

/// Colorize a string using the same color as the pct value
fn colorize_change_with_pct(s: &str, pct_str: &str) -> String {
    if s.is_empty() {
        return s.to_string();
    }
    let pct = pct_str.trim_end_matches('%').parse::<f64>().unwrap_or(0.0);
    let abs_pct = pct.abs();

    if abs_pct <= 5.0 {
        s.dimmed().to_string()
    } else if pct < 0.0 {
        if abs_pct >= 30.0 { s.green().bold().to_string() } else { s.green().to_string() }
    } else {
        if abs_pct >= 30.0 { s.red().to_string() } else { s.yellow().to_string() }
    }
}

/// Colorize change strings for simple table (rate/counter)
fn colorize_simple_change(display: &str, raw: &str) -> String {
    if raw == "—" || raw == "+0.00pp" {
        return display.dimmed().to_string();
    }
    // Parse numeric value: "+5.3%", "-10.2%", "+0.05pp"
    let val = raw
        .trim_start_matches('+')
        .trim_start_matches('-')
        .trim_end_matches('%')
        .trim_end_matches("pp")
        .parse::<f64>()
        .unwrap_or(0.0);
    let is_negative = raw.starts_with('-');

    if val <= 5.0 {
        display.dimmed().to_string()
    } else if is_negative {
        display.green().to_string()
    } else {
        if val >= 30.0 {
            display.red().to_string()
        } else {
            display.yellow().to_string()
        }
    }
}

// ─── Trend Matrix ────────────────────────────────────────────────────

struct TrendMatrixRow {
    name: String,
    avg: CellParts,
    med: CellParts,
    p95: CellParts,
}

/// Column widths for base/target/pct/mult within one stat column
struct ColWidths {
    base: usize,
    target: usize,
    pct: usize,
    mult: usize,
}

impl ColWidths {
    fn total(&self) -> usize {
        // "base -> target pct mult"
        let mut w = self.base + 4 + self.target; // "base -> target"
        if self.pct > 0 {
            w += 1 + self.pct; // " pct"
        }
        if self.mult > 0 {
            w += 1 + self.mult; // " mult"
        }
        w
    }
}

fn calc_col_widths(rows: &[TrendMatrixRow], accessor: fn(&TrendMatrixRow) -> &CellParts) -> ColWidths {
    let bw = rows.iter().map(|r| display_width(&accessor(r).base)).max().unwrap_or(1);
    let tw = rows.iter().map(|r| display_width(&accessor(r).target)).max().unwrap_or(1);
    let pw = rows.iter().map(|r| display_width(&accessor(r).pct)).max().unwrap_or(0);
    let mw = rows.iter().map(|r| display_width(&accessor(r).mult)).max().unwrap_or(0);
    ColWidths { base: bw, target: tw, pct: pw, mult: mw }
}

fn render_cell(parts: &CellParts, widths: &ColWidths) -> (String, String) {
    let base_pad = widths.base.saturating_sub(display_width(&parts.base));
    let target_pad = widths.target.saturating_sub(display_width(&parts.target));

    let mut plain = format!(
        "{}{} -> {}{}",
        " ".repeat(base_pad), parts.base,
        " ".repeat(target_pad), parts.target,
    );
    let mut colored = plain.clone();

    if widths.pct > 0 {
        let pct_pad = widths.pct.saturating_sub(display_width(&parts.pct));
        plain.push_str(&format!(" {}{}", " ".repeat(pct_pad), parts.pct));
        colored.push_str(&format!(" {}{}", " ".repeat(pct_pad), colorize_change(&parts.pct)));
    }

    if widths.mult > 0 {
        let mult_pad = widths.mult.saturating_sub(display_width(&parts.mult));
        let mult_plain = format!(" {}{}", parts.mult, " ".repeat(mult_pad));
        plain.push_str(&mult_plain);
        if parts.mult.is_empty() {
            colored.push_str(&mult_plain);
        } else {
            let colored_mult = colorize_change_with_pct(&parts.mult, &parts.pct);
            colored.push_str(&format!(" {}{}", colored_mult, " ".repeat(mult_pad)));
        }
    }

    (plain, colored)
}

fn draw_trend_matrix(rows: &[TrendMatrixRow]) -> String {
    let nw = rows.iter().map(|r| display_width(&r.name)).max().unwrap_or(10).max(6);
    let avg_widths = calc_col_widths(rows, |r| &r.avg);
    let med_widths = calc_col_widths(rows, |r| &r.med);
    let p95_widths = calc_col_widths(rows, |r| &r.p95);
    let aw = avg_widths.total().max(3);
    let mw = med_widths.total().max(3);
    let pw = p95_widths.total().max(3);

    let mut out = String::new();

    // Top
    out.push_str(&format!(
        "  ┌─{:─<nw$}─┬─{:─<aw$}─┬─{:─<mw$}─┬─{:─<pw$}─┐\n",
        "", "", "", ""
    ));
    // Header
    let metric_hdr = format!("{}{}", "metric".bold(), " ".repeat(nw.saturating_sub(6)));
    let avg_hdr = pad_center("avg", aw);
    let med_hdr = pad_center("med", mw);
    let p95_hdr = pad_center("p95", pw);
    out.push_str(&format!(
        "  │ {} │ {} │ {} │ {} │\n",
        metric_hdr, avg_hdr, med_hdr, p95_hdr
    ));
    // Mid
    out.push_str(&format!(
        "  ├─{:─<nw$}─┼─{:─<aw$}─┼─{:─<mw$}─┼─{:─<pw$}─┤\n",
        "", "", "", ""
    ));
    // Rows
    for row in rows {
        let name_pad = nw.saturating_sub(display_width(&row.name));
        let (avg_plain, avg_colored) = render_cell(&row.avg, &avg_widths);
        let (med_plain, med_colored) = render_cell(&row.med, &med_widths);
        let (p95_plain, p95_colored) = render_cell(&row.p95, &p95_widths);

        let avg_pad = aw.saturating_sub(display_width(&avg_plain));
        let med_pad = mw.saturating_sub(display_width(&med_plain));
        let p95_pad = pw.saturating_sub(display_width(&p95_plain));

        out.push_str(&format!(
            "  │ {}{} │ {}{} │ {}{} │ {}{} │\n",
            row.name, " ".repeat(name_pad),
            avg_colored, " ".repeat(avg_pad),
            med_colored, " ".repeat(med_pad),
            p95_colored, " ".repeat(p95_pad),
        ));
    }
    // Bottom
    out.push_str(&format!(
        "  └─{:─<nw$}─┴─{:─<aw$}─┴─{:─<mw$}─┴─{:─<pw$}─┘\n",
        "", "", "", ""
    ));

    out
}

// ─── Simple Table (rate, counter, gauge) ─────────────────────────────

struct SimpleRow {
    name: String,
    base: String,
    target: String,
    change: String,
}

fn draw_simple_table(rows: &[SimpleRow]) -> String {
    let nw = rows.iter().map(|r| display_width(&r.name)).max().unwrap_or(10).max(6);
    let bw = rows.iter().map(|r| display_width(&r.base)).max().unwrap_or(6).max(4);
    let tw = rows.iter().map(|r| display_width(&r.target)).max().unwrap_or(6).max(6);
    let cw = rows.iter().map(|r| display_width(&r.change)).max().unwrap_or(6).max(6);

    let mut out = String::new();

    out.push_str(&format!(
        "  ┌─{:─<nw$}─┬─{:─<bw$}─┬─{:─<tw$}─┬─{:─<cw$}─┐\n",
        "", "", "", ""
    ));
    let mhdr = format!("{}{}", "metric".bold(), " ".repeat(nw.saturating_sub(6)));
    let bhdr = format!("{}{}", " ".repeat(bw.saturating_sub(4)), "base".bold());
    let thdr = format!("{}{}", " ".repeat(tw.saturating_sub(6)), "target".bold());
    let chdr = format!("{}{}", " ".repeat(cw.saturating_sub(6)), "change".bold());
    out.push_str(&format!(
        "  │ {} │ {} │ {} │ {} │\n",
        mhdr, bhdr, thdr, chdr
    ));
    out.push_str(&format!(
        "  ├─{:─<nw$}─┼─{:─<bw$}─┼─{:─<tw$}─┼─{:─<cw$}─┤\n",
        "", "", "", ""
    ));

    for row in rows {
        let padded = format!("{:>cw$}", row.change);
        let change_display = if row.change == "(removed)" {
            padded.red().to_string()
        } else if row.change == "(added)" {
            padded.green().to_string()
        } else {
            colorize_simple_change(&padded, &row.change)
        };

        out.push_str(&format!(
            "  │ {:<nw$} │ {:>bw$} │ {:>tw$} │ {} │\n",
            row.name, row.base, row.target, change_display
        ));
    }

    out.push_str(&format!(
        "  └─{:─<nw$}─┴─{:─<bw$}─┴─{:─<tw$}─┴─{:─<cw$}─┘\n",
        "", "", "", ""
    ));

    out
}

fn format_counter_change(b_rate: &str, t_rate: &str) -> String {
    let b = b_rate.trim_end_matches("/s").parse::<f64>().ok();
    let t = t_rate.trim_end_matches("/s").parse::<f64>().ok();
    match (b, t) {
        (Some(bv), Some(tv)) if bv > 0.0 => {
            let pct = ((tv - bv) / bv) * 100.0;
            format!("{:+.1}%", pct)
        }
        _ => "—".to_string(),
    }
}

// ─── Verbose (--verbose) ─────────────────────────────────────────────

pub fn diff_results_verbose(
    base: &K6Result,
    target: &K6Result,
    threshold_pct: f64,
) -> Result<String> {
    let mut out = String::new();

    let base_script = base.script.as_deref().unwrap_or("(unknown)");
    let target_script = target.script.as_deref().unwrap_or("(unknown)");
    out.push_str(&format!(
        "\n  {}\n  {} {}\n  {} {}\n",
        "k6diff".bold(),
        "base:".dimmed(),
        base_script,
        "target:".dimmed(),
        target_script
    ));

    // Check changes
    let check_lines = build_check_changes(base, target);
    if !check_lines.is_empty() {
        out.push_str(&format!("\n  {}\n", "Check Changes".bold().underline()));
        for line in &check_lines {
            out.push_str(&format!("  {}\n", line));
        }
    }

    // Metrics by type
    let all_metric_names: BTreeSet<&String> = base
        .metrics
        .keys()
        .chain(target.metrics.keys())
        .collect();

    let mut trend_rows: Vec<String> = Vec::new();
    let mut rate_rows: Vec<String> = Vec::new();
    let mut counter_rows: Vec<String> = Vec::new();
    let mut gauge_rows: Vec<String> = Vec::new();
    let mut other_rows: Vec<String> = Vec::new();

    for name in &all_metric_names {
        let base_metric = base.metrics.get(*name);
        let target_metric = target.metrics.get(*name);

        match (base_metric, target_metric) {
            (Some(b), Some(t)) => {
                let rows = build_verbose_rows(name, &b.kind, &t.kind, threshold_pct);
                if !rows.is_empty() {
                    match &b.kind {
                        MetricKind::Trend { .. } => trend_rows.extend(rows),
                        MetricKind::Rate { .. } => rate_rows.extend(rows),
                        MetricKind::Counter { .. } => counter_rows.extend(rows),
                        MetricKind::Gauge { .. } => gauge_rows.extend(rows),
                    }
                }
            }
            (Some(_), None) => {
                other_rows.push(format!(
                    "  {} {}\n",
                    format!("{:<34}", name).red(),
                    "(removed)".red()
                ));
            }
            (None, Some(_)) => {
                other_rows.push(format!(
                    "  {} {}\n",
                    format!("{:<34}", name).green(),
                    "(added)".green()
                ));
            }
            (None, None) => unreachable!(),
        }
    }

    if !trend_rows.is_empty() {
        out.push_str(&format!("\n  {}\n", "Trend Metrics".bold().underline()));
        out.push_str(&format!(
            "  {:<34} {:>12} {:>12}   {}\n",
            "metric".dimmed(), "base".dimmed(), "target".dimmed(), "change".dimmed()
        ));
        out.push_str(&format!("  {}\n", "─".repeat(72).dimmed()));
        for row in &trend_rows { out.push_str(row); }
    }
    if !rate_rows.is_empty() {
        out.push_str(&format!("\n  {}\n", "Rate Metrics".bold().underline()));
        out.push_str(&format!(
            "  {:<34} {:>12} {:>12}   {}\n",
            "metric".dimmed(), "base".dimmed(), "target".dimmed(), "change".dimmed()
        ));
        out.push_str(&format!("  {}\n", "─".repeat(72).dimmed()));
        for row in &rate_rows { out.push_str(row); }
    }
    if !counter_rows.is_empty() {
        out.push_str(&format!("\n  {}\n", "Counter Metrics".bold().underline()));
        out.push_str(&format!(
            "  {:<34} {:>12} {:>12}\n",
            "metric".dimmed(), "base".dimmed(), "target".dimmed()
        ));
        out.push_str(&format!("  {}\n", "─".repeat(60).dimmed()));
        for row in &counter_rows { out.push_str(row); }
    }
    if !gauge_rows.is_empty() {
        out.push_str(&format!("\n  {}\n", "Gauge Metrics".bold().underline()));
        out.push_str(&format!(
            "  {:<34} {:>12} {:>12}\n",
            "metric".dimmed(), "base".dimmed(), "target".dimmed()
        ));
        out.push_str(&format!("  {}\n", "─".repeat(60).dimmed()));
        for row in &gauge_rows { out.push_str(row); }
    }
    if !other_rows.is_empty() {
        out.push_str(&format!("\n  {}\n", "Other Changes".bold().underline()));
        for row in &other_rows { out.push_str(row); }
    }

    let threshold_lines = build_threshold_changes(base, target);
    if !threshold_lines.is_empty() {
        out.push_str(&format!("\n  {}\n", "Threshold Changes".bold().underline()));
        for line in &threshold_lines { out.push_str(&format!("  {}\n", line)); }
    }

    out.push('\n');
    Ok(out)
}

fn build_verbose_rows(
    name: &str,
    base: &MetricKind,
    target: &MetricKind,
    threshold_pct: f64,
) -> Vec<String> {
    let mut rows = Vec::new();

    match (base, target) {
        (
            MetricKind::Trend { avg: b_avg, min: b_min, med: b_med, max: b_max, p90: b_p90, p95: b_p95 },
            MetricKind::Trend { avg: t_avg, min: t_min, med: t_med, max: t_max, p90: t_p90, p95: t_p95 },
        ) => {
            for (label, bv, tv) in [("avg", b_avg, t_avg), ("med", b_med, t_med), ("p90", b_p90, t_p90), ("p95", b_p95, t_p95), ("min", b_min, t_min), ("max", b_max, t_max)] {
                let b_ms = parse_duration_to_ms(bv);
                let t_ms = parse_duration_to_ms(tv);
                if let (Some(b), Some(t)) = (b_ms, t_ms) {
                    let pct = if b != 0.0 { ((t - b) / b) * 100.0 } else { 0.0 };
                    if pct.abs() < threshold_pct { continue; }
                    let change = format_change_verbose(pct);
                    let bar = format_bar(pct);
                    rows.push(format!(
                        "  {:<34} {:>12} {:>12}   {} {}\n",
                        format!("{}.{}", name, label), bv, tv, change, bar
                    ));
                }
            }
        }
        (MetricKind::Rate { rate: b_rate, passes: b_p, fails: b_f }, MetricKind::Rate { rate: t_rate, passes: t_p, fails: t_f }) => {
            let b_pct = parse_percentage(b_rate);
            let t_pct = parse_percentage(t_rate);
            if let (Some(b), Some(t)) = (b_pct, t_pct) {
                let diff = t - b;
                if diff.abs() >= threshold_pct {
                    let change = format!("{:+.2}pp", diff);
                    let change = if diff > 0.0 { change.green().to_string() } else if diff < 0.0 { change.red().to_string() } else { change };
                    rows.push(format!("  {:<34} {:>12} {:>12}   {}\n", name, b_rate, t_rate, change));
                }
            }
            if b_p != t_p || b_f != t_f {
                rows.push(format!("  {:<34} {:>12} {:>12}\n", format!("  {}", "passes/fails".dimmed()), format!("{}/{}", b_p, b_f), format!("{}/{}", t_p, t_f)));
            }
        }
        (MetricKind::Counter { value: bv, rate: br }, MetricKind::Counter { value: tv, rate: tr }) => {
            rows.push(format!("  {:<34} {:>12} {:>12}\n", name, format!("{} ({})", bv, br), format!("{} ({})", tv, tr)));
        }
        (MetricKind::Gauge { value: bv, min: bmin, max: bmax }, MetricKind::Gauge { value: tv, min: tmin, max: tmax }) => {
            if bv != tv || bmin != tmin || bmax != tmax {
                rows.push(format!("  {:<34} {:>12} {:>12}\n", name, format!("{} ({}-{})", bv, bmin, bmax), format!("{} ({}-{})", tv, tmin, tmax)));
            }
        }
        _ => {
            rows.push(format!("  {:<34} {}\n", name, "(type changed)".yellow()));
        }
    }
    rows
}

// ─── Shared helpers ──────────────────────────────────────────────────

fn build_check_changes(base: &K6Result, target: &K6Result) -> Vec<String> {
    let base_checks: Vec<(&str, &str, bool)> = base
        .check_groups
        .iter()
        .flat_map(|g| g.checks.iter().map(move |c| (g.name.as_str(), c.name.as_str(), c.passed)))
        .collect();
    let target_checks: Vec<(&str, &str, bool)> = target
        .check_groups
        .iter()
        .flat_map(|g| g.checks.iter().map(move |c| (g.name.as_str(), c.name.as_str(), c.passed)))
        .collect();

    let mut lines = Vec::new();
    for (group, name, passed) in &target_checks {
        let base_check = base_checks.iter().find(|(g, n, _)| g == group && n == name);
        match base_check {
            Some((_, _, bp)) if bp != passed => {
                if *passed {
                    lines.push(format!("{} {}/{}: {} -> {}", "✓".green(), group, name, "FAIL".red(), "PASS".green()));
                } else {
                    lines.push(format!("{} {}/{}: {} -> {}", "✗".red(), group, name, "PASS".green(), "FAIL".red()));
                }
            }
            None => {
                let mark = if *passed { "✓".green() } else { "✗".red() };
                lines.push(format!("{} {}/{} {}", mark, group, name, "(added)".dimmed()));
            }
            _ => {}
        }
    }
    lines
}

fn build_threshold_changes(base: &K6Result, target: &K6Result) -> Vec<String> {
    let base_set: BTreeSet<&String> = base.thresholds_crossed.iter().collect();
    let target_set: BTreeSet<&String> = target.thresholds_crossed.iter().collect();

    let mut lines = Vec::new();
    for name in target_set.difference(&base_set) {
        lines.push(format!("{} {} {}", "✗".red(), name.red(), "(newly crossed)".red().dimmed()));
    }
    for name in base_set.difference(&target_set) {
        lines.push(format!("{} {} {}", "✓".green(), name.green(), "(resolved)".green().dimmed()));
    }
    lines
}

/// Parse duration strings like "748.6ms", "2.36s", "161.63µs", "31ms", "1m8s" to milliseconds
pub fn parse_duration_to_ms(s: &str) -> Option<f64> {
    let s = s.trim();
    let min_sec_re = regex::Regex::new(r"^(\d+)m([\d.]+)s$").unwrap();
    if let Some(cap) = min_sec_re.captures(s) {
        let mins: f64 = cap[1].parse().ok()?;
        let secs: f64 = cap[2].parse().ok()?;
        return Some((mins * 60.0 + secs) * 1000.0);
    }
    if let Some(rest) = s.strip_suffix("ms") {
        rest.parse::<f64>().ok()
    } else if let Some(rest) = s.strip_suffix("µs") {
        rest.parse::<f64>().ok().map(|v| v / 1000.0)
    } else if let Some(rest) = s.strip_suffix('s') {
        rest.parse::<f64>().ok().map(|v| v * 1000.0)
    } else {
        s.parse::<f64>().ok()
    }
}

fn parse_percentage(s: &str) -> Option<f64> {
    s.strip_suffix('%').and_then(|v| v.parse::<f64>().ok())
}

fn format_change_verbose(pct: f64) -> String {
    let s = format!("{:>+7.1}%", pct);
    if pct.abs() < 0.1 {
        s.dimmed().to_string()
    } else if pct > 0.0 {
        s.red().to_string()
    } else {
        s.green().to_string()
    }
}

fn format_bar(pct: f64) -> String {
    let blocks = (pct.abs() / 5.0).min(20.0) as usize;
    if blocks == 0 { return String::new(); }
    let bar: String = "▓".repeat(blocks);
    if pct > 0.0 { bar.red().to_string() } else { bar.green().to_string() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_duration_to_ms() {
        assert_eq!(parse_duration_to_ms("748.6ms"), Some(748.6));
        assert_eq!(parse_duration_to_ms("2.36s"), Some(2360.0));
        assert_eq!(parse_duration_to_ms("161.63µs"), Some(0.16163));
        assert_eq!(parse_duration_to_ms("31ms"), Some(31.0));
        assert_eq!(parse_duration_to_ms("1m8s"), Some(68000.0));
        assert_eq!(parse_duration_to_ms("2m30.5s"), Some(150500.0));
    }
}
