//! Mermaid diagrams and maths formulas, drawn by a library that isn't in the download: the
//! first-use part `diagrams-maths` (tooling/diagrams-maths, which says what crosses the boundary).
//! The chat, the Files view and the diagram window all draw through here.
//!
//! CDXC:FirstUseParts 2026-12-27 DECISION: the user picked diagrams and maths on the "Heaviest
//! features" page (Q10, "mermaid" and "math") to leave the download and arrive the first time one is
//! shown. Until then a diagram shows its source with a line that says so, a formula shows as it was
//! written, and both are drawn by themselves once the part is here.
//!
//! A local build carries the library in the app (`diagrams-maths/` beside the code colours, see
//! native_docs/code_grammars.rs), so it is looked for there first.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};

use futures::channel::{mpsc, oneshot};
use ghostex_first_use::Phase;
use gpui::{App, AsyncApp};

use crate::app::first_use::{self, DIAGRAMS_MATHS};

mod library;

pub(crate) use library::FormulaMask;
use library::{LIBRARY, Library};

/// Why there is no drawing.
pub(crate) enum NoDrawing {
    /// The part isn't here yet.
    Waiting,
    /// It can't be drawn: what the renderer said, or that this build has none.
    Refused(String),
}

/// Mermaid text to SVG, waiting for the part when it has to be downloaded first. Drawing blocks:
/// run it on the background executor.
pub(crate) async fn diagram(source: &str, light: bool) -> Result<String, String> {
    loop {
        match library() {
            Ok(library) => return library.diagram(source, light),
            Err(NoDrawing::Refused(why)) => return Err(why),
            Err(NoDrawing::Waiting) => arrival().await,
        }
    }
}

/// [`formula_now`], waiting for the part when it has to be downloaded first.
pub(crate) async fn formula(
    latex: &str,
    font_size: f32,
    padding: f32,
    dpr: f32,
) -> Option<FormulaMask> {
    loop {
        match formula_now(latex, font_size, padding, dpr) {
            Ok(mask) => return Some(mask),
            Err(NoDrawing::Refused(_)) => return None,
            Err(NoDrawing::Waiting) => arrival().await,
        }
    }
}

/// `latex` typeset at `font_size` logical pixels per em and `dpr` device pixels per logical pixel,
/// with `padding` logical pixels around it.
pub(crate) fn formula_now(
    latex: &str,
    font_size: f32,
    padding: f32,
    dpr: f32,
) -> Result<FormulaMask, NoDrawing> {
    library()?
        .formula(latex, font_size, padding, dpr)
        .map_err(NoDrawing::Refused)
}

/// What a diagram's card says while the part is on its way, or why it didn't come. `None` once
/// diagrams can be drawn. `source_below` when the card shows the diagram's source under it.
pub(crate) fn waiting_note(source_below: bool) -> Option<String> {
    if STATE.load(Ordering::Acquire) != MISSING {
        return None;
    }
    let mut note = match first_use::parts().status(DIAGRAMS_MATHS).phase {
        Phase::Failed { failure, .. } => format!(
            "The diagram tool didn’t download. {}",
            failure.reason.sentence_without_details()
        ),
        _ => "Downloading the diagram tool. This happens once.".to_string(),
    };
    if source_below {
        note.push_str(" This is the diagram’s source.");
    }
    Some(note)
}

/// Whether the download failed, so [`waiting_note`] says why and [`again`] is worth offering.
pub(crate) fn failed() -> bool {
    STATE.load(Ordering::Acquire) == MISSING
        && matches!(
            first_use::parts().status(DIAGRAMS_MATHS).phase,
            Phase::Failed { .. }
        )
}

/// Try again was pressed, or a file was opened again: a failed download is tried now instead of at
/// its next turn, up to 15 minutes later. What was asked for before is still waiting and is drawn
/// when the part comes.
pub(crate) fn again() {
    if failed() {
        first_use::parts().again(DIAGRAMS_MATHS);
    }
}

/// Changes when what [`waiting_note`] says does, and when drawing becomes possible, so a view that
/// remembers heights measures again.
pub(crate) fn generation() -> u64 {
    GENERATION.load(Ordering::Acquire)
}

const UNKNOWN: u8 = 0;
const MISSING: u8 = 1;
static STATE: AtomicU8 = AtomicU8::new(UNKNOWN);
static GENERATION: AtomicU64 = AtomicU64::new(0);
static WAITING: Mutex<Vec<oneshot::Sender<()>>> = Mutex::new(Vec::new());
static CHANGES: OnceLock<mpsc::UnboundedSender<()>> = OnceLock::new();

/// Resolves at the next [`changed`] that may have brought the part.
async fn arrival() {
    let (arrived, wait) = oneshot::channel();
    WAITING
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(arrived);
    // It may have come between the look and the line above.
    if STATE.load(Ordering::Acquire) != MISSING {
        return;
    }
    // Someone looks at a diagram again: a download that gave up is tried once more.
    first_use::parts().again(DIAGRAMS_MATHS);
    let _ = wait.await;
}

/// The part's download moved on (`Host::changed` in first_use.rs, from the download's thread).
pub(crate) fn changed() {
    /// What the last change was: a download's percents are not worth a redraw.
    static LAST: AtomicU8 = AtomicU8::new(0);
    let status = first_use::parts().status(DIAGRAMS_MATHS);
    let here = status.installed.is_some();
    let now = match status.phase {
        Phase::Failed { .. } => 1,
        Phase::Idle if here => 2,
        _ => 3,
    };
    if LAST.swap(now, Ordering::AcqRel) == now {
        return;
    }
    if here {
        STATE.store(UNKNOWN, Ordering::Release);
        for waiting in std::mem::take(&mut *WAITING.lock().unwrap_or_else(PoisonError::into_inner))
        {
            let _ = waiting.send(());
        }
    }
    GENERATION.fetch_add(1, Ordering::AcqRel);
    if let Some(changes) = CHANGES.get() {
        let _ = changes.unbounded_send(());
    }
}

/// Redraws the windows when the part comes, or can't: called once, after the first frame.
pub(crate) fn install(cx: &mut App) {
    let (sender, mut changes) = mpsc::unbounded();
    if CHANGES.set(sender).is_err() {
        return;
    }
    cx.spawn(async move |cx: &mut AsyncApp| {
        while futures::StreamExt::next(&mut changes).await.is_some() {
            cx.update(|cx| cx.refresh_windows());
        }
    })
    .detach();
}

static LOADED: OnceLock<Result<Library, String>> = OnceLock::new();

/// The library, loaded once. When it isn't here its download starts and this says `Waiting`.
fn library() -> Result<&'static Library, NoDrawing> {
    let loaded = match LOADED.get() {
        Some(loaded) => loaded,
        None => find()?,
    };
    loaded
        .as_ref()
        .map_err(|error| NoDrawing::Refused(error.clone()))
}

/// Looks for the library and loads it. One at a time: another caller that saw `MISSING` while this
/// one still looks would wait for a download that never comes.
fn find() -> Result<&'static Result<Library, String>, NoDrawing> {
    static LOOKING: Mutex<()> = Mutex::new(());
    let _looking = LOOKING.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(loaded) = LOADED.get() {
        return Ok(loaded);
    }
    if STATE.load(Ordering::Acquire) == MISSING {
        return Err(NoDrawing::Waiting);
    }
    // Said before looking, so a download that ends meanwhile is not forgotten (`changed`).
    STATE.store(MISSING, Ordering::Release);
    let Some(folder) = bundled().or_else(|| first_use::installed(DIAGRAMS_MATHS)) else {
        if first_use::obtainable(DIAGRAMS_MATHS) {
            first_use::parts().want(DIAGRAMS_MATHS);
            return Err(NoDrawing::Waiting);
        }
        STATE.store(UNKNOWN, Ordering::Release);
        return Err(NoDrawing::Refused(
            "This build of Ghostex can’t draw diagrams.".to_string(),
        ));
    };
    STATE.store(UNKNOWN, Ordering::Release);
    Ok(LOADED.get_or_init(|| {
        Library::load(&folder.join(LIBRARY)).inspect_err(|error| {
            crate::support_logs::append_always(
                crate::support_logs::GpuiSupportLog::HostLifecycle,
                "drawings.unavailable",
                serde_json::json!({ "error": error }),
            );
        })
    }))
}

/// The copy a local build carries.
fn bundled() -> Option<PathBuf> {
    let executable = std::env::current_exe().ok()?;
    let folder = executable.parent()?;
    #[cfg(target_os = "macos")]
    let folder = folder.parent()?.join("Resources/Web").join(DIAGRAMS_MATHS);
    #[cfg(not(target_os = "macos"))]
    let folder = folder.join("resources").join(DIAGRAMS_MATHS);
    folder.join(LIBRARY).is_file().then_some(folder)
}
