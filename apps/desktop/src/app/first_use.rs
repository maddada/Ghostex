//! The desktop's side of the first-use parts (packages/first-use): where they are kept, how they
//! are fetched (the component store's downloader, as for the browser component), and what the
//! window says while someone waits for one.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use ghostex_first_use::{
    DownloadFailureReason, Failure, Host, InstalledPart, Part, Parts, Phase, SealedPart, Status,
};

use crate::app::window::toast::{
    GPUI_APP_TOAST_DEFAULT_DURATION_MS, GpuiAppToast, GpuiAppToastLevel,
};
use crate::component_store;

/// The code-colouring languages the app used to build in (native_docs/code_grammars.rs).
pub(crate) const COMMON_GRAMMARS: &str = "code-grammars-common";
/// GhostexEditor, the window Ctrl+G opens (helpers/remote/editor_daemon.rs).
pub(crate) const PROMPT_EDITOR: &str = "prompt-editor";
/// The notification sounds nobody has picked (helpers/os_cli/native_event_queue.rs).
pub(crate) const SOUNDS: &str = "sounds";

/// What draws Mermaid diagrams and maths formulas (drawings.rs).
pub(crate) const DIAGRAMS_MATHS: &str = "diagrams-maths";

/// Every part the desktop uses.
const USED: &[&str] = &[COMMON_GRAMMARS, PROMPT_EDITOR, SOUNDS, DIAGRAMS_MATHS];

/// How long someone waits for a part before the window says it is downloading.
const NOTICE_AFTER: Duration = Duration::from_millis(700);
const NOTICE_EVERY: Duration = Duration::from_millis(200);

pub(crate) struct Desktop;

static PARTS: LazyLock<Arc<Parts<Desktop>>> = LazyLock::new(|| Parts::new(Desktop));

pub(crate) fn parts() -> &'static Arc<Parts<Desktop>> {
    &PARTS
}

/// The part's folder, when it is here (an older version counts).
pub(crate) fn installed(name: &str) -> Option<PathBuf> {
    parts()
        .installed(name)
        .map(|InstalledPart { path, .. }| path)
}

/// [`installed`] for something about to load the part into the app: a damaged copy is not given out,
/// and a new one is on its way.
pub(crate) fn checked(name: &str) -> Option<PathBuf> {
    parts().checked(name).map(|InstalledPart { path, .. }| path)
}

/// Whether the part can be had: it is here, or this build knows where to get it.
pub(crate) fn obtainable(name: &str) -> bool {
    let status = parts().status(name);
    status.installed.is_some() || status.offered
}

static RAN_BEFORE: AtomicBool = AtomicBool::new(false);

/// The start says whether this computer ran Ghostex before, before this run writes anything.
pub(crate) fn note_install() {
    RAN_BEFORE.store(
        crate::app::helpers::gpui_first_run_onboarding_state_path().is_file(),
        Ordering::Relaxed,
    );
}

/// After the first frame: the parts in use get their new version (off the main thread; a computer
/// that ran Ghostex before keeps every part, CDXC:FirstUseParts 2026-12-26 in packages/first-use).
pub(crate) fn keep_after_first_frame() {
    let _ = std::thread::Builder::new()
        .name("first-use-parts".into())
        .spawn(|| {
            parts().keep(USED, RAN_BEFORE.load(Ordering::Relaxed));
            want_picked_sounds();
        });
}

/// CDXC:FirstUseParts 2026-12-26 DECISION: the user's brief: "A sound the user has picked must
/// always be present". A pick this computer doesn't have yet (settings synced from another one)
/// downloads at the start, not when it should first play.
fn want_picked_sounds() {
    use crate::app::helpers::{
        gpui_completion_sound_file_name, gpui_completion_sound_path,
        gpui_normalize_completion_sound,
    };
    let settings = crate::shared_settings::shared_sidebar_settings_snapshot();
    let missing = ["completionSound", "needsYouSound", "actionCompletionSound"]
        .into_iter()
        .filter_map(|key| settings.object().get(key)?.as_str())
        .filter(|sound| !matches!(*sound, "off" | "same"))
        .map(|sound| gpui_normalize_completion_sound(Some(sound)))
        .any(|sound| gpui_completion_sound_path(gpui_completion_sound_file_name(sound)).is_none());
    if missing {
        parts().want(SOUNDS);
    }
}

impl Host for Desktop {
    fn store_root(&self) -> Option<PathBuf> {
        component_store::component_store_root().ok()
    }

    fn manifest(&self) -> Option<PathBuf> {
        crate::app::helpers::source_server::on_demand_component_manifest_path()
    }

    fn fetch(&self, part: &SealedPart, to: &Path, progress: &dyn Fn(u64)) -> Result<(), Failure> {
        component_store::download(&part.url, to, part.size_bytes, &mut |done| progress(done))
            .map_err(|error| {
                let reason = if component_store::is_no_connection_failure(&error) {
                    DownloadFailureReason::Offline
                } else if component_store::is_not_saved_failure(&error) {
                    DownloadFailureReason::Other
                } else {
                    DownloadFailureReason::Server
                };
                Failure::new(reason, error)
            })
    }

    fn changed(&self, part: &'static Part) {
        if part.name == DIAGRAMS_MATHS {
            crate::app::drawings::changed();
        }
    }

    fn log(&self, part: &'static Part, line: &str) {
        crate::support_logs::append_always(
            crate::support_logs::GpuiSupportLog::HostLifecycle,
            "firstUse.part",
            serde_json::json!({ "part": part.name, "line": line }),
        );
    }
}

fn notice_id(name: &str) -> String {
    format!("gpui-app-toast-first-use-{name}")
}

/// What the window says about a part someone waits for: a title, a line, and whether it is over.
fn notice(title: &str, status: &Status) -> Option<(String, Option<String>, bool)> {
    match &status.phase {
        Phase::Downloading { .. } => Some((
            format!("Downloading {title}"),
            Some(format!("{}%", status.percent().unwrap_or(0))),
            false,
        )),
        Phase::Installing => Some((format!("Installing {title}"), None, false)),
        Phase::Failed { failure, .. } => Some((
            format!("{} didn't download", capitalized(title)),
            Some(failure.reason.sentence_without_details().to_string()),
            true,
        )),
        Phase::Idle => None,
    }
}

fn capitalized(text: &str) -> String {
    let mut letters = text.chars();
    letters
        .next()
        .map(|first| first.to_uppercase().chain(letters).collect())
        .unwrap_or_default()
}

impl crate::GhostexGpuiApp {
    /// Someone asked for what `name` does and it isn't here: downloads it (again, after a failure)
    /// and says how far it is, then runs `then` with whether it came. `title` is the part in the
    /// words of a sentence ("the prompt editor").
    pub(crate) fn wait_for_first_use_part(
        &mut self,
        name: &'static str,
        title: &'static str,
        cx: &mut gpui::Context<Self>,
        then: impl FnOnce(&mut Self, bool, &mut gpui::Context<Self>) + 'static,
    ) {
        parts().again(name);
        cx.spawn(async move |this, cx| {
            let timer = cx.background_executor().clone();
            timer.timer(NOTICE_AFTER).await;
            let mut shown: Option<(String, Option<String>, bool)> = None;
            loop {
                let status = parts().status(name);
                let here = status.installed.is_some();
                let next = if here { None } else { notice(title, &status) };
                let over = here || next.as_ref().is_none_or(|(_, _, over)| *over);
                if next != shown {
                    let toast = next.clone();
                    let updated = this.update(cx, |this, cx| match toast {
                        Some((title, description, failed)) => this.upsert_gpui_app_toast(
                            GpuiAppToast {
                                id: notice_id(name),
                                level: if failed {
                                    GpuiAppToastLevel::Warning
                                } else {
                                    GpuiAppToastLevel::Info
                                },
                                title,
                                description,
                                copy_text: None,
                                action: None,
                                loading: !failed,
                                persistent: !failed,
                                duration_ms: GPUI_APP_TOAST_DEFAULT_DURATION_MS * 2,
                                epoch: 0,
                            },
                            cx,
                        ),
                        None => this.remove_gpui_app_toast(&notice_id(name), cx),
                    });
                    if updated.is_err() {
                        return;
                    }
                    shown = next;
                }
                if over {
                    let _ = this.update(cx, |this, cx| then(this, here, cx));
                    return;
                }
                timer.timer(NOTICE_EVERY).await;
            }
        })
        .detach();
    }
}
