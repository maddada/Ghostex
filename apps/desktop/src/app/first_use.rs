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

use crate::app::window::native_modal_kit::PartMark;
use crate::app::window::toast::{
    GPUI_APP_TOAST_DEFAULT_DURATION_MS, GpuiAppToast, GpuiAppToastAction, GpuiAppToastLevel,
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

/// How long someone waits for a part before the window shows that it loads.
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

/// What the mark of a part says (window/native_modal_kit/part_mark.rs): how far it is, or why it
/// didn't come. `title` is the part in the words of a sentence ("the prompt editor").
pub(crate) fn mark(title: &str, status: &Status) -> Option<PartMark> {
    let (says, failed) = match &status.phase {
        Phase::Downloading { .. } => (loading(title, status.percent()), false),
        Phase::Installing => (loading(title, None), false),
        Phase::Failed { failure, .. } => (
            ghostex_i18n::tr_args(
                "{part} didn't download. {reason}",
                &[
                    ("part", &capitalized(part_name(title))),
                    (
                        "reason",
                        ghostex_i18n::tr(failure.reason.sentence_without_details()),
                    ),
                ],
            ),
            true,
        ),
        Phase::Idle => return None,
    };
    Some(PartMark { says, failed })
}

fn loading(title: &str, percent: Option<u8>) -> String {
    let part = part_name(title);
    match percent {
        Some(percent) => ghostex_i18n::tr_args(
            "Loading {part} ({percent}%). This happens once.",
            &[("part", part), ("percent", &percent.to_string())],
        ),
        None => ghostex_i18n::tr_args("Loading {part}. This happens once.", &[("part", part)]),
    }
}

/// A part's title in the app's language.
fn part_name(title: &str) -> &str {
    match title {
        "the diagram tool" => ghostex_i18n::tr("the diagram tool"),
        "the prompt editor" => ghostex_i18n::tr("the prompt editor"),
        "the sounds" => ghostex_i18n::tr("the sounds"),
        other => other,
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
    /// with its mark at the bottom of the main window, then runs `then` with whether it came. `title`
    /// is the part in the words of a sentence ("the prompt editor").
    pub(crate) fn wait_for_first_use_part(
        &mut self,
        name: &'static str,
        title: &'static str,
        cx: &mut gpui::Context<Self>,
        then: impl FnOnce(&mut Self, bool, &mut gpui::Context<Self>) + 'static,
    ) {
        self.follow_first_use_part(
            name,
            title,
            cx,
            move |this, mark, cx| match mark {
                Some(PartMark { says, failed }) => this.upsert_gpui_app_toast(
                    GpuiAppToast {
                        id: notice_id(name),
                        level: if failed {
                            GpuiAppToastLevel::Warning
                        } else {
                            GpuiAppToastLevel::Info
                        },
                        title: says,
                        description: None,
                        copy_text: None,
                        action: Some(GpuiAppToastAction::FirstUsePart { name, title }),
                        loading: !failed,
                        persistent: !failed,
                        duration_ms: GPUI_APP_TOAST_DEFAULT_DURATION_MS * 2,
                        epoch: 0,
                    },
                    cx,
                ),
                None => this.remove_gpui_app_toast(&notice_id(name), cx),
            },
            then,
        );
    }

    /// [`Self::wait_for_first_use_part`] with the mark where `show` puts it: `None` takes it away.
    pub(crate) fn follow_first_use_part(
        &mut self,
        name: &'static str,
        title: &'static str,
        cx: &mut gpui::Context<Self>,
        show: impl Fn(&mut Self, Option<PartMark>, &mut gpui::Context<Self>) + 'static,
        then: impl FnOnce(&mut Self, bool, &mut gpui::Context<Self>) + 'static,
    ) {
        // After a failure the mark turns at once.
        let mut shown =
            matches!(parts().status(name).phase, Phase::Failed { .. }).then(|| PartMark {
                says: loading(title, None),
                failed: false,
            });
        if shown.is_some() {
            show(self, shown.clone(), cx);
        }
        parts().again(name);
        cx.spawn(async move |this, cx| {
            let timer = cx.background_executor().clone();
            timer.timer(NOTICE_AFTER).await;
            loop {
                let status = parts().status(name);
                let here = status.installed.is_some();
                let next = if here { None } else { mark(title, &status) };
                let over = here || next.as_ref().is_none_or(|mark| mark.failed);
                if next != shown {
                    let updated = this.update(cx, |this, cx| show(this, next.clone(), cx));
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
