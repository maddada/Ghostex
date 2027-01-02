//! `ghostex phone-log`: where the time goes when a phone connects to this computer.

use std::path::PathBuf;

use chrono::{Local, TimeZone};
use serde_json::{json, Map, Value};

use super::rpc::{CliError, CliResult};
use crate::phone_net_log::{
    read_all, read_folder,
    report::{report, Connection, Report, Step},
};

const HELP: &str = "Usage: ghostex phone-log [--last <n>] [--since <minutes>] [--slow <n>] [--phone <id>] [--from <folder>] [--json]

Shows where the time went each time a phone connected to this computer or opened a chat. Only phones
with the Ghostex Net Test app hand their timings in; the normal app keeps none.

  --last <n>         How many connections to draw, newest last (default 5)
  --since <minutes>  Only what happened in the last minutes
  --slow <n>         How many of the slowest steps to list (default 10)
  --phone <id>       One phone, by the start of its id
  --from <folder>    Only what is in this folder's .jsonl files
  --json             Everything, for a script

It reads what Ghostex kept, and ~/.local/share/ghostex-net-test, where the test app writes on a
computer whose Ghostex keeps no timings yet.

Each connection starts at what made the phone connect (the app opened, the network changed, a link
dropped, a chat opened). Steps marked * were timed by this computer; \"x5\" is five of a kind at the
same time. \"Slow\" in the table is the time 95 of 100 stayed under. After the app's version comes the
build of the test app, as in its file's name; times of two builds are never put together.";
const BAR: usize = 32;

pub(super) fn run(args: &[String]) -> CliResult<()> {
    if super::args::asks_for_help(args) {
        println!("{HELP}");
        return Ok(());
    }
    let (mut last, mut slow, mut json) = (5, 10, false);
    let (mut since, mut phone, mut from_folder) = (None, None, None);
    let mut words = args.iter();
    while let Some(word) = words.next() {
        let mut value = || {
            words
                .next()
                .ok_or_else(|| CliError::Other(format!("{word} needs a value.\n\n{HELP}")))
        };
        let number = |text: &String| {
            text.parse::<u64>()
                .map_err(|_| CliError::Other(format!("{word} takes a whole number, not {text}.")))
        };
        match word.as_str() {
            "--json" => json = true,
            "--last" => last = number(value()?)? as usize,
            "--slow" => slow = number(value()?)? as usize,
            "--since" => since = Some(number(value()?)?),
            "--phone" => phone = Some(value()?.clone()),
            "--from" => from_folder = Some(PathBuf::from(value()?)),
            _ => return Err(CliError::Other(format!("Unknown option {word}.\n\n{HELP}"))),
        }
    }
    let since_ms =
        since.map(|minutes| crate::security::now_ms().saturating_sub(minutes * 60 * 1_000));
    let report = report(&entries(from_folder)?, phone.as_deref(), since_ms);
    if json {
        super::output::print_json(&json!({
            "ok": true, "phones": report.phones, "connections": report.connections,
            "slowest": slowest(&report, slow), "usual": report.usual, "drops": report.drops, "moves": report.moves,
        }));
        return Ok(());
    }
    if report.connections.is_empty() {
        println!("No phone has handed in any connection timings here.");
        return Ok(());
    }
    let from = report.connections.len().saturating_sub(last);
    for one in &report.connections[from..] {
        println!("{}", waterfall(one));
    }
    println!("Slowest steps");
    for row in slowest(&report, slow) {
        println!(
            "  {:>7}  {}  {}  {}, {}, {}",
            ms_text(row["ms"].as_f64().unwrap_or_default()),
            time_text(row["at"].as_i64().unwrap_or_default()),
            row["step"].as_str().unwrap_or_default(),
            row["route"].as_str().unwrap_or_default(),
            row["network"].as_str().unwrap_or_default(),
            row["app"].as_str().unwrap_or_default(),
        );
    }
    println!(
        "\n{:<34} {:<12} {:<14} {:>5} {:>6} {:>9} {:>9}  App",
        "Usual times", "Route", "Network", "Count", "Failed", "Median", "Slow"
    );
    for row in &report.usual {
        println!(
            "{:<34} {:<12} {:<14} {:>5} {:>6} {:>9} {:>9}  {}",
            row.step,
            row.route,
            row.network,
            row.count,
            row.failed,
            ms_text(row.median_ms),
            ms_text(row.slow_ms),
            row.app,
        );
    }
    println!(
        "\nDrops: {}. Replaced by the phone itself: {}",
        report.drops.len(),
        report.moves.len()
    );
    for drop in report.drops.iter().chain(&report.moves) {
        let back = match (drop["backMs"].as_f64(), drop["back"].as_str()) {
            (Some(ms), Some(goal)) => format!("{goal} again after {}", ms_text(ms)),
            _ => "not back before the next event".to_string(),
        };
        println!(
            "  {}  {}  {}, {}, {}  {back}",
            time_text(drop["at"].as_i64().unwrap_or_default()),
            attrs_text(drop["attrs"].as_object().unwrap_or(&Map::new())),
            drop["route"].as_str().unwrap_or_default(),
            drop["network"].as_str().unwrap_or_default(),
            drop["app"].as_str().unwrap_or_default(),
        );
    }
    Ok(())
}

/// The lines of `folder`, or without one everything there is on this computer.
fn entries(folder: Option<PathBuf>) -> CliResult<Vec<Value>> {
    if let Some(folder) = folder {
        return read_folder(&folder)
            .map_err(|error| CliError::Other(format!("Can't read {}: {error}", folder.display())));
    }
    let paths = crate::paths::get_gxserver_paths(None);
    let mut entries = read_all(&paths);
    // Most computers have no such folder.
    let appended = paths.home_dir.join(".local/share/ghostex-net-test");
    entries.extend(read_folder(&appended).unwrap_or_default());
    Ok(entries)
}

fn slowest(report: &Report, count: usize) -> Vec<Value> {
    let mut rows: Vec<(f64, Value)> = report
        .connections
        .iter()
        .flat_map(|one| {
            one.steps
                .iter()
                .filter(|step| !step.moment)
                .filter_map(move |step| {
                    let ms = step.ms?;
                    let row = json!({
                        "at": one.at + step.start_ms as i64, "step": step.name, "ms": ms,
                        "outcome": step.outcome, "route": one.route, "network": one.network, "app": one.app,
                        "computer": step.computer, "attrs": step.attrs,
                    });
                    Some((ms, row))
                })
        })
        .collect();
    rows.sort_by(|a, b| b.0.total_cmp(&a.0));
    rows.into_iter().take(count).map(|(_, row)| row).collect()
}

fn waterfall(one: &Connection) -> String {
    let ready = match (one.ready_ms, one.ready.as_deref()) {
        (Some(ms), Some(goal)) => format!("{goal} after {}", ms_text(ms)),
        _ => "nothing shown before the next event".to_string(),
    };
    let phone: String = one.phone.chars().take(8).collect();
    let mut lines = vec![format!(
        "{}  {}  {ready}  ({}, {}, phone {phone}, app {})",
        time_text(one.at),
        one.trigger,
        one.route,
        one.network,
        one.app,
    )];
    let whole = one
        .steps
        .iter()
        .map(|step| step.start_ms + step.ms.unwrap_or(0.0))
        .fold(1.0, f64::max);
    for same in one.steps.chunk_by(together) {
        let mut step = same[0].clone();
        if same.len() > 1 {
            step.name = format!("{} x{}", step.name, same.len());
            let ends = same.iter().map(|one| one.start_ms + one.ms.unwrap_or(0.0));
            step.ms = Some(ends.fold(0.0, f64::max) - step.start_ms);
        }
        lines.push(line(&step, whole));
    }
    lines.push(String::new());
    lines.join("\n")
}

/// The app opens several channels at a time: one line for them.
fn together(a: &Step, b: &Step) -> bool {
    let ok = |step: &Step| !step.moment && step.outcome.as_deref() == Some("ok");
    a.name == b.name
        && a.computer == b.computer
        && a.attrs == b.attrs
        && ok(a)
        && ok(b)
        && b.start_ms - a.start_ms < 100.0
}

fn line(step: &Step, whole: f64) -> String {
    let column = |ms: f64| ((ms / whole) * BAR as f64).round().clamp(0.0, BAR as f64) as usize;
    let from = column(step.start_ms).min(BAR - 1);
    let to = step
        .ms
        .map_or(BAR, |ms| column(step.start_ms + ms))
        .clamp(from + 1, BAR);
    let mark = if step.moment { "|" } else { "#" };
    let bar = format!(
        "{}{}",
        " ".repeat(from),
        mark.repeat(if step.moment { 1 } else { to - from })
    );
    let took = match (step.moment, step.ms) {
        (true, _) => String::new(),
        (false, Some(ms)) => ms_text(ms),
        (false, None) => "no end".to_string(),
    };
    let outcome = step.outcome.as_deref().filter(|outcome| *outcome != "ok");
    let name = format!("{}{}", step.name, if step.computer { " *" } else { "" });
    format!(
        "  {:>8} [{bar:<BAR$}] {name:<24} {took:>8}  {} {}",
        format!("+{}", ms_text(step.start_ms)),
        outcome.unwrap_or_default(),
        attrs_text(&step.attrs),
    )
    .trim_end()
    .to_string()
}

fn attrs_text(attrs: &Map<String, Value>) -> String {
    attrs
        .iter()
        .map(|(key, value)| match value {
            Value::String(text) => format!("{key}={text}"),
            other => format!("{key}={other}"),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn ms_text(ms: f64) -> String {
    if ms.abs() < 10_000.0 {
        format!("{} ms", ms.round())
    } else {
        format!("{:.1} s", ms / 1_000.0)
    }
}

fn time_text(at: i64) -> String {
    match Local.timestamp_millis_opt(at).single() {
        Some(time) => time.format("%d %b %H:%M:%S").to_string(),
        None => "unknown time".to_string(),
    }
}
