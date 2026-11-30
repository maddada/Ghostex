//! The optional web runtime (CEF): whether it is on this computer, being installed, running or
//! broken, and what a web view shows in its place. Every view that needs a browser engine (the
//! Browser, Code, Files' HTML pages, drawings and media, website and extension views) asks here
//! instead of calling into `cef`, and the Plugins row reads the same state.
//!
//! CDXC:CefRuntime 2026-09-28 DECISION:
//! User: "I want the user to be able to actually use almost all of the app without even installing or running the CEF browser (so we make the browser optional like we did for the code editor)". CEF is an optional component like the Code view's editor: nothing is downloaded until the user presses Install on a web view or in Plugins, and a runtime that cannot start shows its error on the web view instead of stopping the app. Only a web view about to be shown used to start it; since 2026-10-23 an installed runtime is also warmed up after launch (CDXC:CefRuntime 2026-10-23 in app/cef_deferred_startup.rs).
//! SEE-ALSO: docs/2026-09-28/gpui-modals-migration/CEF-OPTIONAL.md, apps/desktop/src/app/web_runtime_install.rs (install, start, uninstall), apps/desktop/src/app/render/web_runtime_prompt.rs (the prompt card), apps/desktop/src/cef_component_window.rs (component checks), apps/desktop/src/cef/windows.rs (the delay-loaded libcef.dll).

use std::sync::Mutex;
use std::sync::OnceLock;

use crate::component_store::ComponentStoreProgressPhase;

/// Where the web runtime stands in this process.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum WebRuntimeState {
    /// No runtime on this computer: none next to the app, no `GHOSTEX_CEF_DIR`, and no current
    /// version in the component store.
    NotInstalled,
    /// The user asked for it; the component store is fetching, verifying or unpacking it.
    Installing(ComponentStoreProgressPhase),
    /// On disk and not started in this process; the first web view that is shown starts it.
    Installed,
    /// `cef::initialize` returned; pages are created once its context is up.
    Running,
    /// Installing, verifying or starting failed before Chromium entered initialization; the
    /// message is shown on the web views with Retry.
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

/// Whether the install that runs replaces an older runtime the user installed, so the web views
/// say "Updating" rather than "Installing".
static WEB_RUNTIME_INSTALL_IS_UPDATE: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

pub(crate) fn set_web_runtime_install_is_update(update: bool) {
    WEB_RUNTIME_INSTALL_IS_UPDATE.store(update, std::sync::atomic::Ordering::Relaxed);
}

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

/// What the prompt's main button does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WebRuntimePromptAction {
    Install,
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

/// The prompt for `subject` ("The Browser", "This file", an extension's name), or `None` while the
/// runtime can show pages.
pub(crate) fn web_runtime_install_prompt(subject: &str) -> Option<WebRuntimePrompt> {
    match web_runtime_state() {
        WebRuntimeState::Installed | WebRuntimeState::Running => None,
        WebRuntimeState::NotInstalled => Some(WebRuntimePrompt {
            title: None,
            message: format!(
                "{subject} needs the web runtime, {} optional install (one-time).\nWould you like to install it?",
                web_runtime_install_size_label()
                    .map(|size| format!("a ~{size}"))
                    .unwrap_or_else(|| "an".to_string())
            ),
            action: Some(WebRuntimePromptAction::Install),
            details_shown: None,
        }),
        WebRuntimeState::Installing(phase) => Some(WebRuntimePrompt {
            title: Some(
                if WEB_RUNTIME_INSTALL_IS_UPDATE.load(std::sync::atomic::Ordering::Relaxed) {
                    "Updating web runtime"
                } else {
                    "Installing web runtime"
                }
                .to_string(),
            ),
            message: web_runtime_install_phase_label(phase).to_string(),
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

pub(crate) fn web_runtime_install_phase_label(phase: ComponentStoreProgressPhase) -> &'static str {
    match phase {
        ComponentStoreProgressPhase::Checking => "Checking the component…",
        ComponentStoreProgressPhase::Downloading => "Downloading the component…",
        ComponentStoreProgressPhase::Verifying => "Verifying the download…",
        ComponentStoreProgressPhase::Installing => "Installing the component…",
        ComponentStoreProgressPhase::Pruning => "Finishing installation…",
        ComponentStoreProgressPhase::Ready => "Starting the web runtime…",
    }
}

/// The download size of this platform's sealed CEF component ("140 MB"), read once from the
/// sealed manifest; `None` when this build has no manifest or no CEF entry for this platform.
pub(crate) fn web_runtime_install_size_label() -> Option<String> {
    static SIZE_BYTES: OnceLock<Option<u64>> = OnceLock::new();
    let bytes = (*SIZE_BYTES.get_or_init(|| {
        let path = crate::app::helpers::on_demand_component_manifest_path()?;
        let manifest = crate::component_store::OnDemandManifest::load(&path).ok()?;
        let platform = crate::component_store::current_platform().ok()?;
        manifest
            .components
            .get("cef")?
            .platforms
            .get(&platform)
            .map(|asset| asset.size_bytes)
            .filter(|bytes| *bytes > 0)
    }))?;
    const MEBIBYTE: u64 = 1024 * 1024;
    Some(format!("{} MB", bytes.div_ceil(MEBIBYTE)))
}
