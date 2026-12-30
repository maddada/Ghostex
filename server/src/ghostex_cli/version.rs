//! `ghostex version [--computer <name>] [--json]` (also `--version`, `-v`, `-V`):
//! prints this computer's Ghostex version, or asks a connected computer over `/api/health/server`
//! and names that computer in the answer.

use serde_json::{json, Value};

use super::args::{parse_args, reject_unknown_flags};
use super::computers::{
    explicit_computer_arg, fetch_remote_health, refuse_non_local_server, resolve_computer_target,
};
use super::output::print_json;
use super::rpc::{resolve_local_gxserver_target, CliError, CliResult};

const USAGE: &str = "Usage: ghostex version [--computer <name>] [--json]

Prints the Ghostex version of this computer, or asks a connected computer
(`--computer <name>`) over its existing connection and names it in the answer.
";

const ALLOWED_FLAGS: &[&str] = &["computer", "server", "json", "timeout", "help", "h"];

pub(super) fn run(args: &[String]) -> CliResult<()> {
    if super::args::asks_for_help(args) {
        print!("{USAGE}");
        return Ok(());
    }
    refuse_non_local_server(args, "ghostex version")?;
    let wanted = explicit_computer_arg(args)?;
    let parsed = parse_args(args);
    reject_unknown_flags(&parsed.flags, "ghostex version", ALLOWED_FLAGS)?;
    if !parsed.rest.is_empty() {
        return Err(CliError::Other(format!(
            "ghostex version does not accept positional arguments (got \"{}\").",
            parsed.rest[0]
        )));
    }
    let wants_json = parsed.flags.truthy("json");
    let timeout_ms = parsed
        .flags
        .number("timeout")
        .filter(|ms| ms.is_finite() && *ms > 0.0)
        .map(|ms| ms as u64)
        .unwrap_or(15_000);

    if let Some(wanted) = wanted {
        let local = resolve_local_gxserver_target()?;
        if let Some((computer, target)) = resolve_computer_target(&local, &wanted)? {
            let health = fetch_remote_health(&target, &computer, timeout_ms)?;
            let version = health
                .get("version")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .ok_or_else(|| {
                    CliError::Other(format!(
                        "{} ({}) did not report a Ghostex version.",
                        computer.name, computer.server_id
                    ))
                })?;
            if wants_json {
                let mut object = json!({
                    "ok": true,
                    "version": version,
                    "computer": {
                        "name": computer.name,
                        "serverId": computer.server_id,
                    },
                });
                if let Some(build_identity) = health.get("buildIdentity").and_then(Value::as_str) {
                    object["buildIdentity"] = json!(build_identity);
                }
                print_json(&object);
            } else {
                println!(
                    "ghostex {version} ({}, {})",
                    computer.name, computer.server_id
                );
            }
            return Ok(());
        }
    }

    let version = crate::constants::GXSERVER_VERSION;
    if wants_json {
        let mut object = json!({
            "ok": true,
            "version": version,
        });
        let name = crate::connected_computers::this_computer_name();
        let server_id = super::rpc::local_gxserver_server_id();
        object["computer"] = json!({
            "name": name,
            "serverId": server_id,
        });
        print_json(&object);
    } else {
        println!("ghostex {version}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    #[test]
    fn rejects_unknown_flags_positionals_and_missing_computer_value() {
        let err = run(&s(&["--bogus"])).unwrap_err().to_string();
        assert!(err.contains("Unknown flag --bogus"), "{err}");

        let err = run(&s(&["extra"])).unwrap_err().to_string();
        assert!(err.contains("positional"), "{err}");

        let err = run(&s(&["--computer"])).unwrap_err().to_string();
        assert!(err.contains("--computer requires"), "{err}");

        let err = run(&s(&["--computer", "A", "--server", "remote"]))
            .unwrap_err()
            .to_string();
        assert!(err.contains("not both"), "{err}");

        let err = run(&s(&["--server", "remote"])).unwrap_err().to_string();
        assert!(err.contains("--server remote"), "{err}");
    }
}
