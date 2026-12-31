//! One-click crash reports for the desktop app.
//!
//! A crash is saved on disk as it happens (`capture`: a panic on the main thread, an uncaught
//! Objective-C exception) or read back at the next open from the file the Mac app's crash catcher
//! wrote (`catcher`, `native`). The next time Ghostex opens it shows the crash window
//! (app/window/crash_report_modal/), and Send report posts the issue through gxserver's
//! `/api/sendFeedback` to the feedback service, which files it on GitHub.
//!
//! CDXC:CrashReports 2026-11-17 DECISION:
//! User: "on crashes we must have a crash handler that has a button to send an issue with the
//! crash details. so people can easily click 1 button to report the crash to us. and then we can
//! fix it (should include all the relevant info to fix the crash like os / version / etc". Picks
//! (docs/2026-11-17/release-safety-simple, Q3731 and Q3732): the report goes through the existing
//! feedback service at feedback.ghostex.dev (no GitHub account needed), and the crash window
//! shows the next time Ghostex opens. The window says what happened in one line, shows exactly
//! what is sent under "What's sent", and has Send report and Don't send. Home folders, emails,
//! tokens, keys and file paths are removed before anything is shown or sent. The same crash
//! (same version and place) carries the same crash id, so the service files it on one issue.
//! SEE-ALSO: server/src/feedback/relay.rs (the `crash` field passed to the service),
//! app/crash_report_modal_lifecycle.rs (when the window opens),
//! app/window/feedback_modal/offline_issue.rs (`scrub_personal_data`).

mod capture;
#[cfg(target_os = "macos")]
mod catcher;
mod context;
mod helper;
mod native;
mod record;
mod report;
mod system;

use std::time::Duration;

use serde_json::json;

// record.rs, report.rs and system.rs reach the app only through these, so the native-modal-demo
// can build the same report (bin/native_modal_demo/crash_report_core.rs).
pub(crate) use crate::app::window::{FeedbackScrubContext, scrub_personal_data};

fn logs_directory() -> std::path::PathBuf {
    crate::support_logs::logs_directory()
}

pub(crate) use capture::{PendingCrash, collect_pending, record_panic, record_uncaught_exception};
pub(crate) use context::{
    note_cef_phase, note_cef_pump, note_cef_trigger, note_cef_version, note_event, note_screen,
    note_ui_open,
};
pub(crate) use helper::{record_gpu_helper_crash, record_renderer_helper_crash};
pub(crate) use record::{CrashRecord, SentCrash};
pub(crate) use report::{CrashReport, build_report, summary_line};
pub(crate) use system::{APP_VERSION, SystemFacts, os_description, read_system_facts};

/// Before the app starts any other thread: a crash in native code from here on is offered at the
/// next open. The panic hook and the exception handler catch the rest on every platform.
#[cfg(target_os = "macos")]
pub(crate) fn catch_native_crashes() {
    native::start_catcher();
}

/// The feedback service gets 170 s from gxserver; a crash report has no images, so this is
/// generous.
const SEND_TIMEOUT: Duration = Duration::from_secs(60);

/// Opt-in that lets a test copy post crash reports or feedback to a local/made-up
/// `GHOSTEX_FEEDBACK_RELAY_URL` (never to the real feedback service).
/// SEE-ALSO: server/src/feedback/relay.rs (`FEEDBACK_ALLOW_TEST_SEND_ENV`, `is_made_up_relay_url`).
const ALLOW_TEST_SEND_ENV: &str = "GHOSTEX_FEEDBACK_ALLOW_TEST_SEND";
const FEEDBACK_RELAY_URL_ENV: &str = "GHOSTEX_FEEDBACK_RELAY_URL";
const TEST_COPY_FEEDBACK_BLOCKED_CODE: &str = "testCopyFeedbackBlocked";

/// Outcome of [`send_report`]: filed publicly, or saved beside the crash without posting.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum CrashReportSendResult {
    Sent(SentCrash),
    SavedLocally {
        message: String,
    },
    /// It can't go out now: gxserver keeps it and sends it by itself (server/src/feedback/outbox.rs).
    Kept {
        message: String,
    },
}

/// Whether `raw_url` points at a local loopback or RFC 2606/6761 reserved test address rather than
/// a real public host such as `feedback.ghostex.dev`.
fn is_made_up_relay_url(raw_url: &str) -> bool {
    let Ok(parsed) = url::Url::parse(raw_url.trim()) else {
        return false;
    };
    if !matches!(parsed.scheme(), "http" | "https") {
        return false;
    }
    match parsed.host() {
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => {
            ip.is_loopback() || ip.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback())
        }
        Some(url::Host::Domain(domain)) => {
            let domain = domain.trim_end_matches('.').to_ascii_lowercase();
            domain == "localhost"
                || domain.ends_with(".localhost")
                || domain == "test"
                || domain.ends_with(".test")
                || domain == "invalid"
                || domain.ends_with(".invalid")
                || domain == "example"
                || domain.ends_with(".example")
                || matches!(
                    domain.as_str(),
                    "example.com" | "example.net" | "example.org"
                )
                || domain.ends_with(".example.com")
                || domain.ends_with(".example.net")
                || domain.ends_with(".example.org")
        }
        None => false,
    }
}

/// CDXC:CrashReports 2026-12-27 DECISION:
/// User (S793, after a test copy clicked Send report in the crash window and filed public issue #2756): a test copy (`GHOSTEX_OWNER_KEYS_STORE=file` with its own absolute `GHOSTEX_HOME`, `ghostex_owner_keys::opted_in_to_file_store`) never posts a crash report publicly; it saves the report beside the crash as dry run does and says so in one plain line.
/// Real installs (normal, dev-signed local builds, moved `GHOSTEX_HOME`, Linux without a keyring, WSL) never opt into the file key store, so they go on sending.
/// Explicit send tests stay possible only with `GHOSTEX_FEEDBACK_ALLOW_TEST_SEND=1` and a local/made-up `GHOSTEX_FEEDBACK_RELAY_URL`.
/// SEE-ALSO: server/src/feedback/relay.rs (`feedback_send_blocked_reason`), apps/desktop/src/app/window/crash_report_modal.rs.
pub(crate) fn test_copy_blocks_send() -> bool {
    test_copy_blocks_send_for(
        ghostex_owner_keys::opted_in_to_file_store(),
        std::env::var(ALLOW_TEST_SEND_ENV).ok().as_deref(),
        std::env::var(FEEDBACK_RELAY_URL_ENV).ok().as_deref(),
    )
}

fn test_copy_blocks_send_for(
    is_test_copy: bool,
    allow_test_send: Option<&str>,
    relay_url_override: Option<&str>,
) -> bool {
    if !is_test_copy {
        return false;
    }
    let explicitly_allowed = allow_test_send
        .map(str::trim)
        .is_some_and(|value| value == "1" || value.eq_ignore_ascii_case("true"));
    !(explicitly_allowed && relay_url_override.is_some_and(is_made_up_relay_url))
}

fn save_locally_message(test_copy: bool, payload: &serde_json::Value) -> String {
    let text = serde_json::to_string_pretty(payload).unwrap_or_default();
    match record::save_dry_run_request(&text) {
        Ok(path) if test_copy => format!(
            "Test copy: nothing was sent publicly. Saved to {}.",
            path.display()
        ),
        Ok(path) => format!(
            "Dry run: nothing was sent. The request is in {}.",
            path.display()
        ),
        Err(error) if test_copy => format!(
            "Test copy: nothing was sent publicly, and the request could not be saved: {error}"
        ),
        Err(error) => {
            format!("Dry run: nothing was sent, and the request could not be saved: {error}")
        }
    }
}

/// Posts `report` through gxserver and remembers it, so this crash is not offered again; the
/// pending crashes are cleared. In a test copy (or `GHOSTEX_CRASH_REPORT_DRY_RUN=1`), saves the
/// report beside the crash without posting publicly.
pub(crate) async fn send_report(
    report: &CrashReport,
    record: &CrashRecord,
) -> Result<CrashReportSendResult, String> {
    // CDXC:CrashReports 2026-11-17 WHY: `GHOSTEX_CRASH_REPORT_DRY_RUN=1` proves the whole send
    // without filing an issue: gxserver answers the request it would post (its `dryRun`), which
    // is saved beside the crash records, and the crash stays pending.
    let explicit_dry_run = std::env::var("GHOSTEX_CRASH_REPORT_DRY_RUN").as_deref() == Ok("1");
    let test_copy = test_copy_blocks_send();
    let dry_run = explicit_dry_run || test_copy;
    let params = json!({
        "app": "desktop",
        "title": report.title,
        "body": report.body,
        "crash": {
            "fingerprint": report.fingerprint,
            "version": record.version,
            "location": report::short_location(record),
        },
        "dryRun": dry_run,
    });
    let rpc_result = crate::app::gx_store::gx_rpc_with_timeout(
        None,
        "/api/sendFeedback",
        params.clone(),
        SEND_TIMEOUT,
    )
    .await;
    if dry_run {
        let saved_value = match rpc_result {
            Ok(answer) => answer,
            Err(_) if test_copy => json!({
                "dryRun": true,
                "testCopy": true,
                "payload": params,
            }),
            Err(error) => return Err(error.message),
        };
        return Ok(CrashReportSendResult::SavedLocally {
            message: save_locally_message(test_copy, &saved_value),
        });
    }
    let answer = match rpc_result {
        Ok(answer) => answer,
        Err(error) if error.code.as_deref() == Some(TEST_COPY_FEEDBACK_BLOCKED_CODE) => {
            let saved_value = json!({
                "dryRun": true,
                "testCopy": true,
                "payload": params,
            });
            return Ok(CrashReportSendResult::SavedLocally {
                message: save_locally_message(true, &saved_value),
            });
        }
        Err(error) => return Err(error.message),
    };
    if answer["waiting"] == true {
        record::clear_pending();
        return Ok(CrashReportSendResult::Kept {
            message: answer["message"].as_str().unwrap_or_default().to_string(),
        });
    }
    let (Some(issue_number), Some(issue_url)) =
        (answer["issueNumber"].as_u64(), answer["issueUrl"].as_str())
    else {
        return Err("The report was sent, but no link came back.".to_string());
    };
    let sent = SentCrash {
        fingerprint: report.fingerprint.clone(),
        issue_number,
        issue_url: issue_url.to_string(),
        at_ms: record.at_ms,
    };
    record::remember_sent(sent.clone());
    record::clear_pending();
    Ok(CrashReportSendResult::Sent(sent))
}

/// Don't send: the pending crashes are dropped and not offered again.
pub(crate) fn dismiss_pending() {
    record::clear_pending();
}

/// For the "go back to the previous version" message's "Also send the crash report" checkbox:
/// sends the newest pending crash, with nothing for the person to review again (that message
/// already said what is sent). `Ok(None)` when there is no crash to send. Run it off the main
/// thread (`cx.background_executor().spawn(send_pending_crash_report(scrub))`); the scrub
/// context is `crate::app::feedback_modal_lifecycle::feedback_scrub_context()`.
pub(crate) async fn send_pending_crash_report(
    scrub: FeedbackScrubContext,
) -> Result<Option<CrashReportSendResult>, String> {
    let Some(pending) = collect_pending() else {
        return Ok(None);
    };
    let facts = read_system_facts();
    let report = build_report(&pending.record, pending.times, &facts, "", &scrub);
    send_report(&report, &pending.record).await.map(Some)
}
