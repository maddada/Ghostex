//! The current Language's file: asked of this computer's gxserver (server/src/languages.rs, which
//! downloads and checks it), installed into `ghostex_i18n`, and its download as the Language row's
//! status line shows it. The GPUI web build runs this same file (symlinked) through its own
//! `gx_rpc`.
//!
//! CDXC:Languages 2026-12-03 DECISION:
//! The user picked "Language row while downloading: status line" and "English stays built in".
//! The app-size page: "Downloading Deutsch (220 KB)…" while it downloads; on failure "Couldn't
//! download Deutsch, so Ghostex stays in English." with a "Try again" button. The words switch as
//! soon as the file is installed, with no restart. While an app update's new file downloads, the
//! old one stays in use (only brand-new words show in English), and the new one replaces it when
//! it arrives.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use ghostex_gx_protocol::download_failure::DownloadFailureReason;
use ghostex_i18n::Language;
use serde_json::{Value, json};

use super::gx_rpc;

const LANGUAGES_PATH: &str = "/api/languages";
/// How often the loop looks at the Language when nothing is under way.
const IDLE_TICK: Duration = Duration::from_secs(1);
/// How often a download under way is read.
const DOWNLOAD_TICK: Duration = Duration::from_millis(400);

/// The current Language's download, as the Language row shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum LanguageFileStatus {
    Downloading {
        language: Language,
        total_bytes: u64,
    },
    Failed {
        language: Language,
        /// Why, as gxserver names it (`Other` from a gxserver before 2026-12-10).
        reason: DownloadFailureReason,
        error: String,
    },
}

static STATUS: Mutex<Option<LanguageFileStatus>> = Mutex::new(None);
static TRY_AGAIN: AtomicBool = AtomicBool::new(false);
static STARTED: AtomicBool = AtomicBool::new(false);

/// The Language row's status line, if its language's file is downloading or failed.
pub(crate) fn status() -> Option<LanguageFileStatus> {
    let status = STATUS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()?;
    let language = match &status {
        LanguageFileStatus::Downloading { language, .. }
        | LanguageFileStatus::Failed { language, .. } => *language,
    };
    (language == ghostex_i18n::language()).then_some(status)
}

/// The status line's words: "Downloading Deutsch (220 KB)…", or "Couldn't download Deutsch, so
/// Ghostex stays in English." followed by why and what to do (offline, blocked, server error,
/// checksum; CDXC:Languages 2026-12-10 in packages/gx-protocol/src/download_failure.rs).
pub(crate) fn status_text(status: &LanguageFileStatus) -> String {
    match status {
        LanguageFileStatus::Downloading {
            language,
            total_bytes,
        } => ghostex_i18n::tr_args(
            "Downloading {language} ({size})…",
            &[
                ("language", language.native_name()),
                ("size", &size_label(*total_bytes)),
            ],
        ),
        LanguageFileStatus::Failed {
            language,
            reason,
            error,
        } => {
            let failed = ghostex_i18n::tr_args(
                "Couldn't download {language}, so Ghostex stays in English.",
                &[("language", language.native_name())],
            );
            if *reason == DownloadFailureReason::Other && error.is_empty() {
                failed
            } else {
                format!("{failed} {}", ghostex_i18n::tr(reason.sentence()))
            }
        }
    }
}

fn size_label(bytes: u64) -> String {
    if bytes >= 1_000_000 {
        format!("{:.1} MB", bytes as f64 / 1_000_000.0)
    } else {
        format!("{} KB", bytes.div_ceil(1000).max(1))
    }
}

/// The status line's Try again.
pub(crate) fn try_again() {
    TRY_AGAIN.store(true, Ordering::Relaxed);
}

fn set_status(status: Option<LanguageFileStatus>) -> bool {
    let mut current = STATUS.lock().unwrap_or_else(PoisonError::into_inner);
    let changed = *current != status;
    *current = status;
    changed
}

/// What one answer from gxserver means for the app.
fn read_status(language: Language, answer: &Value) -> Option<LanguageFileStatus> {
    match answer["phase"].as_str() {
        Some("downloading") => Some(LanguageFileStatus::Downloading {
            language,
            total_bytes: answer["totalBytes"]
                .as_u64()
                .or_else(|| answer["sizeBytes"].as_u64())
                .unwrap_or_default(),
        }),
        Some("failed") => Some(LanguageFileStatus::Failed {
            language,
            reason: DownloadFailureReason::from_code(answer["reason"].as_str()),
            error: answer["error"].as_str().unwrap_or_default().to_string(),
        }),
        _ => None,
    }
}

/// Redraws every window (and the menu bar) after the words or the status line changed.
fn redraw(words_changed: bool, cx: &mut gpui::App) {
    cx.refresh_windows();
    #[cfg(not(ghostex_web))]
    if words_changed {
        crate::app::helpers::refresh_ghostex_gpui_main_menus(cx);
    }
    #[cfg(ghostex_web)]
    let _ = words_changed;
}

/// Starts following the Language for the life of the app (once).
pub(crate) fn start(cx: &mut gpui::App) {
    if STARTED.swap(true, Ordering::Relaxed) {
        return;
    }
    cx.spawn(async move |cx| {
        // The language last asked for, so a new pick asks again.
        let mut asked: Option<Language> = None;
        loop {
            let language = ghostex_i18n::language();
            let try_again = TRY_AGAIN.swap(false, Ordering::Relaxed);
            if language == Language::English {
                asked = None;
                if set_status(None) {
                    let _ = cx.update(|cx| redraw(false, cx));
                }
                cx.background_executor().timer(IDLE_TICK).await;
                continue;
            }
            let under_way = matches!(
                STATUS.lock().unwrap_or_else(PoisonError::into_inner).as_ref(),
                Some(LanguageFileStatus::Downloading { language: downloading, .. })
                    if *downloading == language
            );
            let op = if try_again {
                "retry"
            } else if asked != Some(language) {
                // A new pick (or the app's start) tries a failed download again.
                "retry"
            } else if under_way {
                "status"
            } else {
                cx.background_executor().timer(IDLE_TICK).await;
                continue;
            };
            let answer = gx_rpc(
                None,
                LANGUAGES_PATH,
                json!({ "op": op, "language": language.code() }),
            )
            .await;
            let Ok(answer) = answer else {
                // gxserver is not up yet: ask again shortly.
                asked = None;
                cx.background_executor().timer(IDLE_TICK * 2).await;
                continue;
            };
            asked = Some(language);
            let mut words_changed = false;
            if let Some(version) = answer["version"].as_str()
                && ghostex_i18n::installed_version(language).as_deref() != Some(version)
                && let Ok(table) = gx_rpc(
                    None,
                    LANGUAGES_PATH,
                    json!({ "op": "table", "language": language.code() }),
                )
                .await
                && let Some(version) = table["version"].as_str()
            {
                let strings = table["strings"].to_string();
                words_changed =
                    ghostex_i18n::install_table(language, version, &strings).unwrap_or(false);
            }
            let status_changed = set_status(read_status(language, &answer));
            if words_changed || status_changed {
                let _ = cx.update(|cx| redraw(words_changed, cx));
            }
            let tick = if read_status(language, &answer)
                .is_some_and(|status| matches!(status, LanguageFileStatus::Downloading { .. }))
            {
                DOWNLOAD_TICK
            } else {
                IDLE_TICK
            };
            cx.background_executor().timer(tick).await;
        }
    })
    .detach();
}
