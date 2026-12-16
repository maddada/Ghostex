//! `ghostex-storage`: the Storage extension's disk scanner, a one-shot program gxserver runs.
//!
//! `ghostex-storage scan|sizes|remove` reads one request JSON line on stdin and writes
//! newline-delimited `HelperLine`s on stdout: progress while it scans, then exactly one result or
//! error line. `ghostex-storage version` prints the component and protocol versions.
//! The contract is `packages/gx-protocol/src/storage_component.rs`.

mod output;
mod remove;
mod scan;
mod sizes;

use std::io::{self, BufRead as _};
use std::process::ExitCode;

use ghostex_gx_protocol::storage_component::{
    HelperResult, RemoveRequest, ScanRequest, SizesRequest, STORAGE_PROTOCOL_VERSION,
};
use serde_json::json;

use crate::output::Output;

fn main() -> ExitCode {
    let verb = std::env::args().nth(1).unwrap_or_default();
    let mut out = Output::new();
    match verb.as_str() {
        "version" | "--version" => {
            out.raw(&json!({
                "version": env!("CARGO_PKG_VERSION"),
                "protocol": STORAGE_PROTOCOL_VERSION,
            }));
            ExitCode::SUCCESS
        }
        "scan" | "sizes" | "remove" => match run(&verb, &mut out) {
            Ok(result) => {
                out.result(result);
                ExitCode::SUCCESS
            }
            Err(message) => {
                out.error(message);
                ExitCode::FAILURE
            }
        },
        other => {
            out.error(format!(
                "unknown command {other:?}; expected scan, sizes, remove or version"
            ));
            ExitCode::from(2)
        }
    }
}

fn run(verb: &str, out: &mut Output) -> Result<HelperResult, String> {
    let line = read_request_line()?;
    let value: serde_json::Value =
        serde_json::from_str(&line).map_err(|error| format!("the request is not JSON: {error}"))?;
    let protocol = value.get("protocol").and_then(serde_json::Value::as_u64);
    if protocol != Some(u64::from(STORAGE_PROTOCOL_VERSION)) {
        return Err(format!(
            "this scanner speaks protocol {STORAGE_PROTOCOL_VERSION}, the request asked for {}",
            protocol.map_or_else(|| "none".to_owned(), |p| p.to_string())
        ));
    }
    let bad = |error: serde_json::Error| format!("the {verb} request is not valid: {error}");
    match verb {
        "scan" => {
            let request: ScanRequest = serde_json::from_value(value).map_err(bad)?;
            scan::run(&request, out).map(HelperResult::Scan)
        }
        "sizes" => {
            let request: SizesRequest = serde_json::from_value(value).map_err(bad)?;
            sizes::run(&request).map(HelperResult::Sizes)
        }
        _ => {
            let request: RemoveRequest = serde_json::from_value(value).map_err(bad)?;
            remove::run(&request).map(HelperResult::Remove)
        }
    }
}

fn read_request_line() -> Result<String, String> {
    let mut line = String::new();
    io::stdin()
        .lock()
        .read_line(&mut line)
        .map_err(|error| format!("could not read the request: {error}"))?;
    if line.trim().is_empty() {
        return Err("no request on stdin".to_owned());
    }
    Ok(line)
}

/// Unix seconds (disktree's timestamps) to Unix milliseconds (the contract's).
pub(crate) const fn seconds_to_ms(seconds: i64) -> i64 {
    seconds.saturating_mul(1000)
}

pub(crate) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
        })
}
