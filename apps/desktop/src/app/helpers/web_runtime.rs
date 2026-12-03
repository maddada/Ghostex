//! The web runtime (CEF): whether it is on this computer, being installed, running or broken, and
//! what a web view shows in its place. Every view that needs a browser engine (the Browser, Code,
//! Files' HTML pages, drawings, media and Live pages, website and extension views) asks here
//! instead of calling into `cef`, and the Settings row reads the same state.
//!
//! CDXC:CefRuntime 2026-12-03 DECISION:
//! User (Q5978, "Yes, all platforms"): "On all three OSs we should just install it always because it's really required now", "it should be like running while the first user onboarding is happening", and "if the user opens any browser we just show a message saying the browser component is loading ... I don't want to show the users like the storage it takes". Chromium is required on macOS, Windows and Linux: when it is missing or this release needs a new CEF version, Ghostex downloads it by itself right after launch (`install_web_runtime_after_launch` in app/cef_deferred_startup.rs, no platform gate), with no prompt, setup window, size or Install button. A web view opened before it is ready says only `WEB_RUNTIME_LOADING_MESSAGE`; a failed or offline download stays quiet and is tried again on a backoff and at the next launch. It stays a separate component so an app update never downloads it again: only a new CEF version does (component_store/). Supersedes the 2026-09-28 decision that CEF is optional and downloads only when the user presses Install; a runtime that cannot start still shows its error on the web view instead of stopping the app.
//! SEE-ALSO: apps/desktop/src/app/web_runtime_install.rs (install, quiet retry, start), apps/desktop/src/app/cef_deferred_startup.rs (the launch-time install and warm-up), apps/desktop/src/app/render/web_runtime_prompt.rs (the card), apps/desktop/src/cef_component_window.rs (component checks), apps/desktop/src/cef/windows.rs (the delay-loaded libcef.dll).

use std::sync::Mutex;

use crate::component_store::ComponentStoreProgressPhase;

/// Where the web runtime stands in this process.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum WebRuntimeState {
    /// No runtime on this computer: none next to the app, no `GHOSTEX_CEF_DIR`, and no current
    /// version in the component store.
    NotInstalled,
    /// The component store is fetching, verifying or unpacking it.
    Installing(ComponentStoreProgressPhase),
    /// On disk and not started in this process; the first web view that is shown starts it.
    Installed,
    /// `cef::initialize` returned; pages are created once its context is up.
    Running,
    /// Verifying or starting the runtime on disk failed before Chromium entered initialization;
    /// the message is shown on the web views with Retry. A failed download is not this: it goes
    /// back to `NotInstalled` and is tried again quietly (app/web_runtime_install.rs).
    Failed(String),
    /// `cef::initialize` failed in this process and cannot be retried without restarting Ghostex;
    /// browser features stay off and every web view shows this notice with no Retry button.
    Unavailable(String),
}

/// Plain notice shown on web views when the web runtime cannot start again in this process:
/// `cef::initialize` failed, or the Chromium runtime it loaded is not this version's (that notice
/// names the file and what to do, cef/shell/lifecycle.rs).
pub(crate) fn cef_init_unavailable_notice() -> String {
    if let Some(notice) = crate::cef::refused_library_notice() {
        notice
    } else if crate::cef::init_failed_process_notified() {
        "Browser features could not start because another copy of Ghostex is already using them. Close any other Ghostex windows and restart Ghostex to try again.".to_string()
    } else {
        "Browser features could not start, so they are off for now. Restart Ghostex to try again."
            .to_string()
    }
}

/// What the web views say when installing the runtime failed, in plain words: the two causes a
/// person can act on (no connection; on Windows, files another process still holds open, which
/// read as "Access is denied. (os error 5)"), otherwise that it could not be installed. The
/// installer's own message goes behind Details (`set_web_runtime_failure`), and the log keeps it
/// (`gpui.cefRuntime.installFailed`).
pub(crate) fn web_runtime_install_failure_notice(error: &str) -> String {
    if crate::component_store::is_no_connection_failure(error) {
        return "Ghostex could not reach the download for the web runtime. Check the internet connection, then press Retry.".to_string();
    }
    let in_use = cfg!(target_os = "windows")
        && ["(os error 5)", "(os error 32)"]
            .iter()
            .any(|code| error.contains(code));
    if in_use {
        return "Windows is still using the web runtime's files, so they could not be replaced. Restart Ghostex, then press Retry.".to_string();
    }
    "The web runtime could not be installed. Press Retry to try again.".to_string()
}

/// What the web views say when the runtime on disk did not start, by the kind of problem its
/// check found (cef_component_window.rs).
///
/// CDXC:CefRuntime 2026-11-30 WHY:
/// GitHub #889: the card showed the check's own sentence, "The verified CEF component is missing its runtime library at C:\…\libcef.dll": internal words and a raw path, against the card wording rule (CDXC decision 2026-11-03: plain sentences, raw output only behind Details). The card now says what happened and what Retry does, and the exact reason opens with Details.
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
pub(crate) fn web_runtime_start_failure_notice(
    kind: crate::cef_component_window::CefRuntimeProblemKind,
) -> String {
    use crate::cef_component_window::CefRuntimeProblemKind;
    match kind {
        CefRuntimeProblemKind::FilesUnusable => {
            "Some of the web runtime's files are missing or damaged. Press Retry to download a clean copy."
        }
        CefRuntimeProblemKind::Other => "The web runtime could not start. Press Retry to try again.",
    }
    .to_string()
}

static WEB_RUNTIME_STATE: Mutex<WebRuntimeState> = Mutex::new(WebRuntimeState::NotInstalled);

/// Whether the failure the web views show came from starting the runtime (not from downloading
/// it), so Retry knows the files on disk were tried and did not work.
static WEB_RUNTIME_START_FAILED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

pub(crate) fn set_web_runtime_start_failed(failed: bool) {
    WEB_RUNTIME_START_FAILED.store(failed, std::sync::atomic::Ordering::Relaxed);
}

pub(crate) fn web_runtime_start_failed() -> bool {
    WEB_RUNTIME_START_FAILED.load(std::sync::atomic::Ordering::Relaxed)
}

pub(crate) fn web_runtime_state() -> WebRuntimeState {
    WEB_RUNTIME_STATE
        .lock()
        .map(|state| state.clone())
        .unwrap_or(WebRuntimeState::NotInstalled)
}

pub(crate) fn set_web_runtime_state(state: WebRuntimeState) {
    if let Ok(mut current) = WEB_RUNTIME_STATE.lock() {
        *current = state;
    }
    // The exact reason belongs to the failure it came with (`set_web_runtime_failure`).
    if let Ok(mut details) = WEB_RUNTIME_FAILURE_DETAILS.lock() {
        *details = None;
    }
    WEB_RUNTIME_DETAILS_SHOWN.store(false, std::sync::atomic::Ordering::Relaxed);
}

/// The exact reason behind the failure the web views show, and whether Details has it open.
static WEB_RUNTIME_FAILURE_DETAILS: Mutex<Option<String>> = Mutex::new(None);
static WEB_RUNTIME_DETAILS_SHOWN: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// A failed install or start: `notice` is what the web views say, `details` the exact reason
/// their Details button opens.
pub(crate) fn set_web_runtime_failure(notice: String, details: String) {
    set_web_runtime_state(WebRuntimeState::Failed(notice));
    if let Ok(mut current) = WEB_RUNTIME_FAILURE_DETAILS.lock() {
        *current = Some(details);
    }
}

/// Whether Details has the exact reason open.
pub(crate) fn web_runtime_details_shown() -> bool {
    WEB_RUNTIME_DETAILS_SHOWN.load(std::sync::atomic::Ordering::Relaxed)
}

/// The card's Details / Hide details button.
pub(crate) fn toggle_web_runtime_details() {
    WEB_RUNTIME_DETAILS_SHOWN.fetch_xor(true, std::sync::atomic::Ordering::Relaxed);
}

/// True when a browser area can be created: the runtime is on disk (it starts on first use) or
/// already running.
pub(crate) fn web_runtime_available() -> bool {
    matches!(
        web_runtime_state(),
        WebRuntimeState::Installed | WebRuntimeState::Running
    )
}

/// What a web view says while the runtime is not ready yet (missing, downloading or about to be
/// downloaded again): no size, no progress, no button (CDXC:CefRuntime 2026-12-03 above).
pub(crate) const WEB_RUNTIME_LOADING_MESSAGE: &str = "The browser component is loading…";

/// Whether the runtime is still on its way: not on disk yet or being installed. Web views show
/// `WEB_RUNTIME_LOADING_MESSAGE` and wait.
pub(crate) fn web_runtime_loading() -> bool {
    matches!(
        web_runtime_state(),
        WebRuntimeState::NotInstalled | WebRuntimeState::Installing(_)
    )
}

/// What the prompt's main button does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WebRuntimePromptAction {
    Retry,
}

/// The card a web view shows while it cannot show its page, in the Code view prompt's words.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct WebRuntimePrompt {
    pub(crate) title: Option<String>,
    pub(crate) message: String,
    pub(crate) action: Option<WebRuntimePromptAction>,
    /// `Some` while the failure has an exact reason to show: whether Details has it open (it is
    /// then the second paragraph of `message`).
    pub(crate) details_shown: Option<bool>,
}

/// The card a web view shows in place of its page, or `None` while the runtime can show pages.
pub(crate) fn web_runtime_install_prompt() -> Option<WebRuntimePrompt> {
    match web_runtime_state() {
        WebRuntimeState::Installed | WebRuntimeState::Running => None,
        WebRuntimeState::NotInstalled | WebRuntimeState::Installing(_) => Some(WebRuntimePrompt {
            title: None,
            message: WEB_RUNTIME_LOADING_MESSAGE.to_string(),
            action: None,
            details_shown: None,
        }),
        WebRuntimeState::Failed(message) => {
            let details = WEB_RUNTIME_FAILURE_DETAILS
                .lock()
                .ok()
                .and_then(|details| details.clone());
            let shown = web_runtime_details_shown();
            Some(WebRuntimePrompt {
                title: Some("The web runtime needs another try".to_string()),
                message: match &details {
                    Some(details) if shown => format!("{message}\n\n{details}"),
                    _ => message,
                },
                action: Some(WebRuntimePromptAction::Retry),
                details_shown: details.map(|_| shown),
            })
        }
        WebRuntimeState::Unavailable(message) => Some(WebRuntimePrompt {
            title: Some("Browser features unavailable".to_string()),
            message,
            action: None,
            details_shown: None,
        }),
    }
}
