//! `/api/checkVisualPage`: gxserver runs a page check for the `ghostex` CLI.
//!
//! CDXC:AgentSandbox 2026-12-18 WHY:
//! GitHub #1797 (@markovdigital, Native Codex on macOS): `ghostex visual check` and `ghostex show` started Chrome inside Codex's sandbox, where macOS kills it with a "quit unexpectedly" popup, and the page was never checked or published. Agents now never start the browser: the CLI sends the prepared page and gxserver, which runs outside every agent's sandbox, checks it. Because that hands work from a sandboxed agent to a process that is not sandboxed, the request carries only the page's HTML and which sizes to open it at. It names no file, address, program or browser flag, the answer is the reports and the pictures' bytes (the CLI writes the files itself, with its own rights), and the page reaches no more than gate.rs lets through. A CLI whose sandbox cuts the network (Codex's `workspace-write`) cannot reach gxserver either and says how to run it outside (rpc.rs `connection_error_for_target`); it never falls back to a browser of its own, which is what crashed. Native Windows keeps the check in the CLI: the crash is macOS's, and gxserver offers the route only where the browser is driven over a pipe (browser.rs).

use axum::http::StatusCode;
use base64::{engine::general_purpose::STANDARD as BASE64_STANDARD, Engine as _};
use serde_json::{json, Value};

use super::{limits, Inspected, PageCheck, PageCheckResult, PageCheckRun};
use crate::{
    domain::{read_domain_rpc_params, DomainStateError},
    ghostex_cli::{
        args::Flags,
        rpc::{self, CliError, CliResult},
    },
    protocol::rpc_success,
    server::{domain_error_response, routed_json, RoutedResponse},
    visual_pages::VISUAL_PAGE_MAX_BYTES,
};

pub(crate) const CHECK_VISUAL_PAGE_ENDPOINT: &str = "/api/checkVisualPage";
/// The JSON body carries the page as an escaped string, which can grow it to twice its size.
pub(crate) const CHECK_VISUAL_PAGE_BODY_LIMIT_BYTES: usize = 2 * VISUAL_PAGE_MAX_BYTES + 64 * 1024;

/// Sizes in one request; the CLI sends a longer list in several.
const CHECKS_MAX: usize = 8;
const WIDTH_MAX: u64 = 3840;
const TEXT_SCALES: std::ops::RangeInclusive<f64> = 0.5..=3.0;
const SCREEN_NAME_MAX_CHARS: usize = 200;
/// What the page itself can put in its report (its texts and selectors).
const REPORT_MAX_BYTES: usize = 1024 * 1024;
/// An answer stops before the size that would pass this, and the CLI asks again for the rest. The
/// CLI reads at most 32 MiB (rpc.rs), and one size is at most 25 MiB of it.
const ANSWER_MAX_BYTES: usize = 28 * 1024 * 1024;

/// `{html, checks: [{width, textScale, light, screenshot, screen?}]}` answers
/// `{results: [{report, screenshots: [base64 PNG]}]}`, in the checks' order and possibly fewer than
/// asked (at least one).
pub(crate) async fn handle_check_visual_page_http(
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let (html, checks) = match read_request(body) {
        Ok(request) => request,
        Err(error) => return domain_error_response(endpoint_path, request_id, error),
    };
    // On a thread of its own: a check takes seconds and may wait its turn, and gxserver's shared
    // blocking threads serve everything else.
    let (reply, answer) = tokio::sync::oneshot::channel();
    let started = std::thread::Builder::new()
        .name("gx-visual-check".to_string())
        .spawn(move || {
            let _ = reply.send(run(&html, &checks));
        });
    let outcome = match started {
        Ok(_) => answer
            .await
            .unwrap_or_else(|_| Err(CliError::Other("The page check stopped.".to_string()))),
        Err(error) => Err(CliError::from(error)),
    };
    match outcome {
        Ok((results, error)) => {
            let mut data = json!({ "results": results });
            if let Some(error) = error {
                data["error"] = json!(error);
            }
            routed_json(
                Some(endpoint_path),
                StatusCode::OK,
                rpc_success(request_id, data),
            )
        }
        Err(error) => domain_error_response(
            endpoint_path,
            request_id,
            DomainStateError {
                code: "internalError",
                message: error.to_string(),
            },
        ),
    }
}

fn read_request(body: &Value) -> Result<(String, Vec<PageCheck>), DomainStateError> {
    let bad = |message: &str| DomainStateError::bad_request(message);
    if cfg!(windows) {
        return Err(bad("On Windows the ghostex command checks pages itself."));
    }
    let params = read_domain_rpc_params(body)?;
    let html = params
        .get("html")
        .and_then(Value::as_str)
        .filter(|html| !html.trim().is_empty())
        .ok_or_else(|| bad("checkVisualPage requires html."))?;
    if html.len() > VISUAL_PAGE_MAX_BYTES {
        return Err(bad("The page is larger than the 8 MiB limit."));
    }
    let checks = params
        .get("checks")
        .and_then(Value::as_array)
        .filter(|checks| (1..=CHECKS_MAX).contains(&checks.len()))
        .ok_or_else(|| bad("checkVisualPage takes 1 to 8 checks."))?
        .iter()
        .map(|check| {
            let flag = |key: &str| check.get(key).and_then(Value::as_bool) == Some(true);
            Some(PageCheck {
                width: check
                    .get("width")
                    .and_then(Value::as_u64)
                    .filter(|width| (1..=WIDTH_MAX).contains(width))? as u32,
                text_scale: check
                    .get("textScale")
                    .and_then(Value::as_f64)
                    .filter(|scale| TEXT_SCALES.contains(scale))?,
                light: flag("light"),
                // Only whether one is wanted: the bytes go back to the caller.
                screenshot: flag("screenshot").then(Default::default),
                screen: match check.get("screen") {
                    None | Some(Value::Null) => None,
                    Some(screen) => Some(
                        screen
                            .as_str()
                            .filter(|name| name.chars().count() <= SCREEN_NAME_MAX_CHARS)?
                            .to_string(),
                    ),
                },
            })
        })
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| {
            bad("Each check needs a width from 1 to 3840, a textScale from 0.5 to 3, and a screen name of at most 200 characters.")
        })?;
    Ok((html.to_string(), checks))
}

fn run(html: &str, checks: &[PageCheck]) -> CliResult<(Vec<Value>, Option<String>)> {
    let mut results = Vec::new();
    let mut total = 0;
    let outcome = super::inspect_page(html, checks, |_, inspected| {
        let report = inspected.report.to_string().len();
        if report > REPORT_MAX_BYTES {
            return Err(CliError::Other(
                "The page has too much wrong with it to list; check it at one width (--width 360)."
                    .to_string(),
            ));
        }
        let screenshots: Vec<String> = inspected
            .screenshots
            .iter()
            .map(|png| BASE64_STANDARD.encode(png))
            .collect();
        total += report + screenshots.iter().map(String::len).sum::<usize>();
        if total > ANSWER_MAX_BYTES && !results.is_empty() {
            return Ok(false);
        }
        let mut entry = json!({ "report": inspected.report, "screenshots": screenshots });
        if let Some(cut) = inspected.screenshot_cut {
            entry["screenshotCut"] = json!(cut);
        }
        results.push(entry);
        Ok(true)
    });
    match outcome {
        Ok(()) => Ok((results, None)),
        Err(error) if !results.is_empty() => Ok((results, Some(error.to_string()))),
        Err(error) => Err(error),
    }
}

/// Checks a prepared page for a `ghostex` command: gxserver runs the browser and this process
/// writes the screenshots. Any widths finished before a failure are returned alongside the error.
pub(super) fn check_from_cli(
    prepared_html: &str,
    checks: &[PageCheck],
    flags: &Flags,
    approved_folder: Option<&str>,
) -> PageCheckRun {
    if cfg!(windows) {
        return super::check_prepared_html_partial(prepared_html, checks, approved_folder);
    }
    let target = match rpc::resolve_gxserver_server_target(flags, &json!({})) {
        Ok(target) => target,
        Err(error) => {
            return PageCheckRun {
                results: Vec::new(),
                error: Some(error),
            };
        }
    };
    let mut flags = flags.clone();
    let limit =
        limits::TURN_TIME_LIMIT + limits::RUN_TIME_LIMIT + std::time::Duration::from_secs(15);
    flags.insert_text("timeout", &limit.as_millis().to_string());
    let mut results: Vec<PageCheckResult> = Vec::new();
    while results.len() < checks.len() {
        let left = &checks[results.len()..];
        let asked: Vec<Value> = left
            .iter()
            .take(CHECKS_MAX)
            .map(|check| {
                json!({
                    "width": check.width,
                    "textScale": check.text_scale,
                    "light": check.light,
                    "screenshot": check.screenshot.is_some(),
                    "screen": check.screen,
                })
            })
            .collect();
        let answer = match rpc::request_gxserver_rpc(
            &target,
            CHECK_VISUAL_PAGE_ENDPOINT,
            &json!({ "html": prepared_html, "checks": asked }),
            &flags,
        ) {
            Ok(answer) => answer,
            Err(error) => {
                return PageCheckRun {
                    results,
                    error: Some(error),
                };
            }
        };
        let answered = answer
            .get("results")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        for (check, result) in left.iter().zip(answered) {
            let saved =
                match read_result(result).and_then(|item| item.saved(check, approved_folder)) {
                    Ok(saved) => saved,
                    Err(error) => {
                        return PageCheckRun {
                            results,
                            error: Some(error),
                        };
                    }
                };
            results.push(saved);
        }
        if let Some(error) = answer.get("error").and_then(Value::as_str) {
            return PageCheckRun {
                results,
                error: Some(CliError::Other(error.to_string())),
            };
        }
        if answered.is_empty() {
            return PageCheckRun {
                results,
                error: Some(CliError::Other(
                    "gxserver did not answer the page check.".to_string(),
                )),
            };
        }
    }
    PageCheckRun {
        results,
        error: None,
    }
}

fn read_result(result: &Value) -> CliResult<Inspected> {
    let screenshots = result
        .get("screenshots")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|png| BASE64_STANDARD.decode(png.as_str().unwrap_or_default()))
        .collect::<Result<_, _>>()
        .map_err(|error| CliError::Other(format!("The screenshot could not be read: {error}")))?;
    Ok(Inspected {
        report: result.get("report").cloned().unwrap_or(Value::Null),
        screenshots,
        screenshot_cut: result
            .get("screenshotCut")
            .and_then(Value::as_str)
            .map(str::to_string),
    })
}
