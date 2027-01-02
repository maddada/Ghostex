use serde_json::{json, Value};

use crate::ghostex_cli::{
    args::parse_args,
    output::print_json,
    rpc::{call_gxserver_rpc, CliError, CliResult},
    usage::resources_usage,
};

/*
CDXC:Resources 2026-12-17 WHY:
`ghostex resources` reads `/api/readResources` straight from gxserver, the same canonical
PSS/phys_footprint/private-working-set snapshot the desktop popup, remote computers and the phone draw.
It no longer requires the desktop window to be open, works on remote targets, and prints the exact
grouped breakdown (Temp files, Builds, Apps, Connectors, Agents) plus per-pid audit data with `--json`.
SEE-ALSO: server/src/resources/mod.rs, apps/desktop/src/app/window/titlebar_panels/resources.rs.
*/
pub fn resources_command(args: &[String]) -> CliResult<()> {
    if args
        .iter()
        .any(|arg| arg == "help" || arg == "-h" || arg == "--help")
    {
        println!("{}", resources_usage());
        return Ok(());
    }
    let parsed = parse_args(args);
    if let Some(argument) = parsed.rest.first() {
        return Err(CliError::Other(format!(
            "Unknown resources argument: {argument}\n\n{}",
            resources_usage()
        )));
    }
    let fresh = parsed.flags.truthy("fresh");
    let snapshot = call_gxserver_rpc(
        "/api/readResources",
        &json!({ "fresh": fresh }),
        &parsed.flags,
    )?;
    if parsed.flags.truthy("json") {
        print_json(&snapshot);
        return Ok(());
    }
    print_snapshot(&snapshot);
    Ok(())
}

fn print_snapshot(snapshot: &Value) {
    let machine = snapshot.get("machine").cloned().unwrap_or(Value::Null);
    println!(
        "Resources ({})  sampled {}  metric: {}  pressure: {}",
        text(&machine, "computerName"),
        text(&machine, "sampledAt"),
        text(&machine, "memoryMetric"),
        text(&machine, "pressure"),
    );
    let tmp_note = if machine.get("tmpfsIsRam") == Some(&Value::Bool(true)) {
        format!(
            "  /tmp {} ({} safe)",
            format_memory(number(&machine, "tmpfsMb")),
            format_memory(number(&machine, "tmpfsSafeMb")),
        )
    } else {
        String::new()
    };
    println!(
        "CPU {}  Apps & agents {} / {}  Swap {}  Free {}{}  Idle sleep: {} ({})",
        format_cpu(number(&machine, "totalCpu")),
        format_memory(number(&machine, "appsAndAgentsMb")),
        format_memory(number(&machine, "totalRamMb")),
        format_memory(number(&machine, "swapUsedMb")),
        format_memory(number(&machine, "availableRamMb")),
        tmp_note,
        integer(&machine, "idleSleepCount"),
        format_memory(number(&machine, "idleSleepMb")),
    );

    let list = |key: &str| {
        snapshot
            .get(key)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    let mut rows = list("rows");
    // Connectors are in the agent rows too: each is shown once, in its own section.
    for row in &mut rows {
        row["memoryMb"] = json!(number(row, "memoryMb") - number(row, "connectorsMb"));
    }
    rows.extend(list("connectors").into_iter().map(|mut row| {
        row["kind"] = json!("connector");
        row
    }));
    if rows.is_empty() {
        println!("\nNo active resources sampled.");
        return;
    }

    for (kind, heading) in [
        ("tmp", "TEMP FILES"),
        ("build", "BUILDS"),
        ("app", "APPS"),
        ("connector", "CONNECTORS"),
        ("agent", "AGENTS"),
        ("orphan", "OTHER"),
    ] {
        let group: Vec<&Value> = rows
            .iter()
            .filter(|row| row.get("kind").and_then(Value::as_str) == Some(kind))
            .collect();
        if group.is_empty() {
            continue;
        }
        let sec_mem: f64 = group.iter().map(|r| number(r, "memoryMb")).sum();
        let sec_cpu: f64 = group
            .iter()
            .filter_map(|r| r.get("cpu").and_then(Value::as_f64))
            .sum();
        let cpu_part = if kind == "tmp" {
            String::new()
        } else {
            format!("  CPU {}", format_cpu(sec_cpu))
        };
        println!(
            "\n{}{}  RAM {}  {}",
            heading,
            cpu_part,
            format_memory(sec_mem),
            ghostex_gx_protocol::plural(group.len(), "row", "rows"),
        );
        for row in group {
            let cpu_col = row
                .get("cpu")
                .and_then(Value::as_f64)
                .map(format_cpu)
                .unwrap_or_else(|| "-".to_string());
            let mut flags = Vec::new();
            if row.get("idle") == Some(&Value::Bool(true)) {
                flags.push("idle");
            }
            if row.get("bloated") == Some(&Value::Bool(true)) {
                flags.push("bloated");
            }
            let flag_text = if flags.is_empty() {
                String::new()
            } else {
                format!("  [{}]", flags.join(", "))
            };
            println!(
                "  {:<38} {:<30} CPU {:>5}  RAM {:>8}{}",
                truncate(&text(row, "title"), 38),
                truncate(&text(row, "subtitle"), 30),
                cpu_col,
                format_memory(number(row, "memoryMb")),
                flag_text,
            );
            if let Some(children) = row.get("children").and_then(Value::as_array) {
                for child in children {
                    let id_text = if let Some(pid) = child.get("pid").and_then(Value::as_u64) {
                        format!("pid {pid}")
                    } else {
                        text(child, "subtitle")
                    };
                    let c_cpu = child
                        .get("cpu")
                        .and_then(Value::as_f64)
                        .map(format_cpu)
                        .unwrap_or_else(|| "-".to_string());
                    println!(
                        "      {:<34} {:<16} CPU {:>5}  RAM {:>8}",
                        truncate(&text(child, "label"), 34),
                        truncate(&id_text, 16),
                        c_cpu,
                        format_memory(number(child, "memoryMb")),
                    );
                }
            }
        }
    }
}

/// CDXC:Resources 2026-12-18 WHY: Windows splits CPU across many cores, so an idle app reads 0.1 to 0.9%; truncating to a whole percent printed 0% on every row while `--json` showed the real number. Below 10% the text keeps one decimal.
fn format_cpu(cpu: f64) -> String {
    let cpu = cpu.max(0.0);
    if cpu > 0.0 && cpu < 10.0 {
        let tenths = (cpu * 10.0).round() / 10.0;
        if tenths >= 0.1 {
            return format!("{tenths:.1}%");
        }
    }
    format!("{:.0}%", cpu.trunc())
}

fn format_memory(memory_mb: f64) -> String {
    let memory_mb = memory_mb.max(0.0);
    if memory_mb >= 1024.0 {
        let gb = (memory_mb / 1024.0 * 10.0).round() / 10.0;
        if gb.fract() == 0.0 {
            format!("{gb:.0} GB")
        } else {
            format!("{gb:.1} GB")
        }
    } else {
        format!("{memory_mb:.0} MB")
    }
}

fn text(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn number(value: &Value, key: &str) -> f64 {
    value.get(key).and_then(Value::as_f64).unwrap_or_default()
}

fn integer(value: &Value, key: &str) -> String {
    match value.get(key) {
        Some(Value::Number(number)) => number.to_string(),
        Some(Value::Null) | None => "-".to_string(),
        Some(other) => other.to_string(),
    }
}

fn truncate(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let mut out = text
        .chars()
        .take(max_chars.saturating_sub(1))
        .collect::<String>();
    out.push('…');
    out
}
