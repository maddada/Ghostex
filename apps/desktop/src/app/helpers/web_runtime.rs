//! The web runtime (CEF): whether it is on this computer, being installed, running or broken, and
//! what a web view shows in its place. Every view that needs a browser engine (the Browser, Code,
//! Files' HTML pages, drawings, media and Live pages, website and extension views) asks here
//! instead of calling into `cef`, and the Settings row reads the same state.
//!
//! CDXC:CefRuntime 2026-12-03 DECISION:
//! User (Q5978, "Yes, all platforms"): "On all three OSs we should just install it always because it's really required now", "it should be like running while the first user onboarding is happening", and "if the user opens any browser we just show a message saying the browser component is loading ... I don't want to show the users like the storage it takes". Chromium is required on macOS, Windows and Linux: when it is missing or this release needs a new CEF version, Ghostex downloads it by itself right after launch (`install_web_runtime_after_launch` in app/cef_deferred_startup.rs, no platform gate), with no prompt, setup window, size or Install button. A web view opened before it is ready says only `WEB_RUNTIME_LOADING_MESSAGE` (with the download's percentage once it is known); a failed or offline download is tried again on a backoff and at the next launch, and meanwhile the web views say it failed, with a Try again link (Q352, CDXC:CefRuntime 2026-12-03 in app/web_runtime_install.rs). It stays a separate component so an app update never downloads it again: only a new CEF version does (component_store/). Supersedes the 2026-09-28 decision that CEF is optional and downloads only when the user presses Install; a runtime that cannot start still shows its error on the web view instead of stopping the app.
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
    /// the web views offer Retry only if it can help. A failed download is not this: it goes
    /// back to `NotInstalled` with `web_runtime_download_failure` set, and is tried again on a
    /// backoff (app/web_runtime_install.rs).
    Failed {
        reason: WebRuntimeFailure,
        details: std::sync::Arc<str>,
    },
    /// `cef::initialize` failed in this process and cannot be retried without restarting Ghostex;
    /// browser features stay off and every web view shows this notice with no Retry button.
    Unavailable(String),
}

impl WebRuntimeState {
    pub(crate) fn failure_notice(&self) -> Option<String> {
        match self {
            Self::Failed { reason, .. } => Some(reason.notice().to_string()),
            Self::Unavailable(notice) => Some(notice.clone()),
            _ => None,
        }
    }

    pub(crate) fn failed(&self) -> bool {
        matches!(self, Self::Failed { .. } | Self::Unavailable(_))
    }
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
/// log keeps only this path-free summary and the download status.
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

/// Only these fixed descriptions leave the local Details view. Loader output can include
/// arbitrary paths, and download errors can include signed URLs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WebRuntimeFailure {
    BundledSignature,
    DownloadedSignature,
    ExternalSignature,
    FilesUnusable,
    Other,
}

impl WebRuntimeFailure {
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
    pub(crate) fn from_problem(problem: &crate::cef_component_window::CefRuntimeProblem) -> Self {
        use crate::cef_component_window as runtime;
        if problem.kind == runtime::CefRuntimeProblemKind::SignatureInvalid {
            if runtime::cef_runtime_is_bundled() {
                Self::BundledSignature
            } else if runtime::cef_runtime_is_downloaded_component() {
                Self::DownloadedSignature
            } else {
                Self::ExternalSignature
            }
        } else if problem.kind == runtime::CefRuntimeProblemKind::FilesUnusable {
            Self::FilesUnusable
        } else {
            Self::Other
        }
    }

    pub(crate) fn log_name(self) -> &'static str {
        match self {
            Self::BundledSignature | Self::DownloadedSignature | Self::ExternalSignature => {
                "codeSignatureInvalid"
            }
            Self::FilesUnusable => "filesUnusable",
            Self::Other => "startFailed",
        }
    }

    pub(crate) fn can_retry(self) -> bool {
        !matches!(self, Self::BundledSignature | Self::ExternalSignature)
    }

    /// CDXC:CefRuntime 2026-11-30 WHY:
    /// GitHub #889: the card showed the check's own sentence, "The verified CEF component is missing its runtime library at C:\…\libcef.dll": internal words and a raw path, against the card wording rule (CDXC decision 2026-11-03: plain sentences, raw output only behind Details). The card now says what happened and what Retry does, and the exact reason opens with Details.
    pub(crate) fn notice(self) -> &'static str {
        match self {
            Self::BundledSignature => {
                "macOS rejected the built-in browser’s signature. Reinstall Ghostex from a trusted source or rebuild it for this Mac, then reopen it."
            }
            Self::DownloadedSignature => {
                "macOS rejected the downloaded browser’s signature. Press Retry to download a clean copy."
            }
            Self::ExternalSignature => {
                "macOS rejected the browser’s signature in the configured folder. Replace it with a trusted copy, then restart Ghostex."
            }
            Self::FilesUnusable => {
                "Some of the web runtime's files are missing or damaged. Press Retry to download a clean copy."
            }
            Self::Other => "The web runtime could not start. Press Retry to try again.",
        }
    }
}

static WEB_RUNTIME_STATE: Mutex<WebRuntimeState> = Mutex::new(WebRuntimeState::NotInstalled);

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
    WEB_RUNTIME_DETAILS_SHOWN.store(false, std::sync::atomic::Ordering::Relaxed);
}

static WEB_RUNTIME_DETAILS_SHOWN: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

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
/// downloaded again): no size and no button, the download's percentage once it is known
/// (`web_runtime_loading_message`, CDXC:CefRuntime 2026-12-03 above).
pub(crate) const WEB_RUNTIME_LOADING_MESSAGE: &str = "The browser component is loading…";

/// What a web view says once a download failed, until the next one starts.
pub(crate) const WEB_RUNTIME_DOWNLOAD_FAILED_TITLE: &str =
    "Couldn't download the browser component";
pub(crate) const WEB_RUNTIME_DOWNLOAD_RETRY_LATER: &str =
    "Ghostex tries again by itself in a few minutes.";
pub(crate) const WEB_RUNTIME_DOWNLOAD_OFFLINE: &str =
    "You're offline. Ghostex tries again when you're back online.";
/// The plain link under it that starts a download now.
pub(crate) const WEB_RUNTIME_TRY_AGAIN: &str = "Try again";
/// What a web view says while the user has uninstalled the runtime (CDXC:CefRuntime 2026-12-08 in
/// app/helpers/web_runtime_removed.rs), and its link that installs it again.
pub(crate) const WEB_RUNTIME_REMOVED_TITLE: &str = "The built-in browser is uninstalled";
pub(crate) const WEB_RUNTIME_REMOVED_LINE: &str = "Links open in your default browser instead.";
pub(crate) const WEB_RUNTIME_INSTALL_AGAIN: &str = "Install it again";

/// Whether the runtime is still on its way: not on disk yet or being installed. Web views show
/// `WEB_RUNTIME_LOADING_MESSAGE`, or the failed download (`web_runtime_download_failure`), and
/// wait.
pub(crate) fn web_runtime_loading() -> bool {
    matches!(
        web_runtime_state(),
        WebRuntimeState::NotInstalled | WebRuntimeState::Installing(_)
    )
}

/// Why the last download of the runtime failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WebRuntimeDownloadFailure {
    /// The download could not be reached (component_store's no-connection check, GitHub #889).
    Offline,
    Other,
    /// Not a failure: the user uninstalled it in Settings > Browser, so nothing downloads it until
    /// they install it again (app/helpers/web_runtime_removed.rs). Web views show it the way they
    /// show a failed download, with its own title and an Install it again link.
    Removed,
}

/// The last download's failure (0 none, 1 offline, 2 other), kept until the next download starts
/// (`set_web_runtime_download_failure(None)` in app/web_runtime_install.rs).
static WEB_RUNTIME_DOWNLOAD_FAILURE: std::sync::atomic::AtomicU8 =
    std::sync::atomic::AtomicU8::new(0);

pub(crate) fn set_web_runtime_download_failure(failure: Option<WebRuntimeDownloadFailure>) {
    let value = match failure {
        // Removed is read from its own mark (app/helpers/web_runtime_removed.rs), not stored here.
        None | Some(WebRuntimeDownloadFailure::Removed) => 0,
        Some(WebRuntimeDownloadFailure::Offline) => 1,
        Some(WebRuntimeDownloadFailure::Other) => 2,
    };
    WEB_RUNTIME_DOWNLOAD_FAILURE.store(value, std::sync::atomic::Ordering::Relaxed);
}

/// The failed download web views show instead of the loading line: only while no runtime is on
/// disk and no download is running. A runtime the user uninstalled shows as `Removed`.
pub(crate) fn web_runtime_download_failure() -> Option<WebRuntimeDownloadFailure> {
    if web_runtime_state() != WebRuntimeState::NotInstalled {
        return None;
    }
    if super::web_runtime_removed::web_runtime_removed() {
        return Some(WebRuntimeDownloadFailure::Removed);
    }
    match WEB_RUNTIME_DOWNLOAD_FAILURE.load(std::sync::atomic::Ordering::Relaxed) {
        1 => Some(WebRuntimeDownloadFailure::Offline),
        2 => Some(WebRuntimeDownloadFailure::Other),
        _ => None,
    }
}

/// The line under the failed download's title.
pub(crate) fn web_runtime_download_failure_line(
    failure: WebRuntimeDownloadFailure,
) -> &'static str {
    match failure {
        WebRuntimeDownloadFailure::Offline => WEB_RUNTIME_DOWNLOAD_OFFLINE,
        WebRuntimeDownloadFailure::Other => WEB_RUNTIME_DOWNLOAD_RETRY_LATER,
        WebRuntimeDownloadFailure::Removed => WEB_RUNTIME_REMOVED_LINE,
    }
}

/// The failed download's title.
pub(crate) fn web_runtime_download_failure_title(
    failure: WebRuntimeDownloadFailure,
) -> &'static str {
    match failure {
        WebRuntimeDownloadFailure::Removed => WEB_RUNTIME_REMOVED_TITLE,
        _ => WEB_RUNTIME_DOWNLOAD_FAILED_TITLE,
    }
}

/// The link under it: Try again, or Install it again once the user uninstalled the runtime.
pub(crate) fn web_runtime_try_again_label(failure: WebRuntimeDownloadFailure) -> &'static str {
    match failure {
        WebRuntimeDownloadFailure::Removed => WEB_RUNTIME_INSTALL_AGAIN,
        _ => WEB_RUNTIME_TRY_AGAIN,
    }
}

/// What `ghostex browser open` (with or without `--background`) tells an agent while the runtime
/// cannot open pages. Never send a local path or raw diagnostic to an agent.
pub(crate) fn web_runtime_not_ready_agent_message() -> &'static str {
    // Removed counts while Chromium still runs until the next launch, too.
    let failure = if super::web_runtime_removed::web_runtime_removed() {
        Some(WebRuntimeDownloadFailure::Removed)
    } else {
        match web_runtime_state() {
            WebRuntimeState::Failed { reason, .. } => return reason.notice(),
            WebRuntimeState::Unavailable(_) => {
                return "Browser features could not start. Check the Browser in Ghostex for recovery instructions.";
            }
            _ => web_runtime_download_failure(),
        }
    };
    match failure {
        Some(WebRuntimeDownloadFailure::Removed) => {
            "The user uninstalled Ghostex's built-in browser in Settings > Browser, so pages open in their default browser instead and the browser tools cannot drive them. Ask the user before suggesting they install it again."
        }
        Some(WebRuntimeDownloadFailure::Offline) => {
            "The Browser's web runtime could not be downloaded because this computer is offline. Ghostex tries again by itself once it is back online; the user can also press Try again in the Browser."
        }
        Some(WebRuntimeDownloadFailure::Other) => {
            "The Browser's web runtime could not be downloaded. Ghostex tries again by itself in a few minutes; the user can also press Try again in the Browser."
        }
        None => {
            "The Browser's web runtime is still loading; Ghostex installs it on its own. Open the page again in a minute."
        }
    }
}

/// How far the running download is, in whole percent (`u8::MAX` while unknown: not downloading
/// yet, or the size is not known).
static WEB_RUNTIME_DOWNLOAD_PERCENT: std::sync::atomic::AtomicU8 =
    std::sync::atomic::AtomicU8::new(u8::MAX);

/// Records the download's progress; true when the shown percentage changed.
pub(crate) fn set_web_runtime_download_percent(percent: Option<u8>) -> bool {
    let value = percent.map_or(u8::MAX, |percent| percent.min(100));
    WEB_RUNTIME_DOWNLOAD_PERCENT.swap(value, std::sync::atomic::Ordering::Relaxed) != value
}

/// The loading line, in the current language, with the download's percentage while it is known
/// ("The browser component is loading… 42%").
pub(crate) fn web_runtime_loading_message() -> String {
    let loading = ghostex_i18n::tr(WEB_RUNTIME_LOADING_MESSAGE);
    let percent = WEB_RUNTIME_DOWNLOAD_PERCENT.load(std::sync::atomic::Ordering::Relaxed);
    if percent != u8::MAX
        && matches!(
            web_runtime_state(),
            WebRuntimeState::Installing(ComponentStoreProgressPhase::Downloading)
        )
    {
        format!("{loading} {percent}%")
    } else {
        loading.to_string()
    }
}

/// What the prompt's main button does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WebRuntimePromptAction {
    Retry,
    /// The failed download's Try again link (Install it again after an uninstall): start a
    /// download now.
    TryDownloadAgain,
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
        WebRuntimeState::NotInstalled | WebRuntimeState::Installing(_) => {
            Some(match web_runtime_download_failure() {
                Some(failure) => WebRuntimePrompt {
                    title: Some(
                        ghostex_i18n::tr(web_runtime_download_failure_title(failure)).to_string(),
                    ),
                    message: ghostex_i18n::tr(web_runtime_download_failure_line(failure))
                        .to_string(),
                    action: Some(WebRuntimePromptAction::TryDownloadAgain),
                    details_shown: None,
                },
                None => WebRuntimePrompt {
                    title: None,
                    message: web_runtime_loading_message(),
                    action: None,
                    details_shown: None,
                },
            })
        }
        WebRuntimeState::Failed { reason, details } => {
            Some(reason.prompt(&details, web_runtime_details_shown()))
        }
        WebRuntimeState::Unavailable(message) => Some(WebRuntimePrompt {
            title: Some("Browser features unavailable".to_string()),
            message,
            action: None,
            details_shown: None,
        }),
    }
}

impl WebRuntimeFailure {
    fn prompt(self, details: &str, shown: bool) -> WebRuntimePrompt {
        let notice = self.notice();
        WebRuntimePrompt {
            title: Some("The browser couldn’t start".to_string()),
            message: if shown {
                format!("{notice}\n\n{details}")
            } else {
                notice.to_string()
            },
            action: self.can_retry().then_some(WebRuntimePromptAction::Retry),
            details_shown: Some(shown),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejected_signatures_keep_paths_local_and_retry_only_the_download() {
        let details =
            "dlopen('/Users/me/Clients (Private), Acme; Work/a') https://example.com/?token=secret";
        for reason in [
            WebRuntimeFailure::BundledSignature,
            WebRuntimeFailure::ExternalSignature,
            WebRuntimeFailure::DownloadedSignature,
        ] {
            let prompt = reason.prompt(details, false);
            assert_eq!(prompt.message, reason.notice());
            assert!(!prompt.message.contains("Acme"));
            assert!(!prompt.message.contains("secret"));
            assert_eq!(reason.log_name(), "codeSignatureInvalid");
            assert_eq!(
                prompt.action,
                (reason == WebRuntimeFailure::DownloadedSignature)
                    .then_some(WebRuntimePromptAction::Retry)
            );
            assert_eq!(prompt.action.is_some(), prompt.message.contains("Retry"));
            assert!(reason.prompt(details, true).message.contains(details));
        }
    }
}
