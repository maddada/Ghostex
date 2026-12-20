//! Whether the Storage scanner is installed on this computer, for the rail's Storage button
//! (CDXC:Storage 2026-12-16 in gx-core `sidebar_rail.rs`). Read from `/api/storageState`: when
//! the rail first asks (and whether it can be installed here, for the Install row of the rail's ⋯
//! menu), again a minute after each read, and at once when Settings installs or
//! uninstalls it (`note_storage_installed`).

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use ghostex_gx_protocol::storage_component::{STORAGE_STATE_ENDPOINT, StorageState};
use web_time::Instant;

static INSTALLED: AtomicBool = AtomicBool::new(false);
/// gxserver answered that it has a scanner to install here.
static INSTALLABLE: AtomicBool = AtomicBool::new(false);
static ASKING: AtomicBool = AtomicBool::new(false);
static ASKED_AT: Mutex<Option<Instant>> = Mutex::new(None);

/// How long one reading stands before the rail asks again.
const READ_EVERY: Duration = Duration::from_secs(60);

/// Whether the scanner is installed on this computer, as last read; asks gxserver again when the
/// last reading is a minute old.
pub(crate) fn storage_installed_here(cx: &gpui::App) -> bool {
    let stale = ASKED_AT
        .lock()
        .map(|at| at.is_none_or(|at| at.elapsed() >= READ_EVERY))
        .unwrap_or(true);
    if stale {
        refresh_storage_installed(cx);
    }
    INSTALLED.load(Ordering::Relaxed)
}

/// Whether the scanner is missing here and can be installed: the rail's ⋯ menu then lists Storage
/// with Install (CDXC:Storage 2026-12-19 in gx-core `sidebar_rail.rs`).
pub(crate) fn storage_to_install_here(cx: &gpui::App) -> bool {
    !storage_installed_here(cx) && INSTALLABLE.load(Ordering::Relaxed)
}

/// Reads `/api/storageState` now and redraws the windows when the answer changed the rail.
fn refresh_storage_installed(cx: &gpui::App) {
    if ASKING.swap(true, Ordering::Relaxed) {
        return;
    }
    if let Ok(mut at) = ASKED_AT.lock() {
        *at = Some(Instant::now());
    }
    cx.spawn(async move |cx| {
        let answer =
            crate::app::gx_store::gx_rpc(None, STORAGE_STATE_ENDPOINT, serde_json::json!({}))
                .await
                .ok()
                .and_then(|value| serde_json::from_value::<StorageState>(value).ok());
        ASKING.store(false, Ordering::Relaxed);
        // An unanswered read (an older gxserver without Storage) keeps the button hidden.
        INSTALLABLE.store(
            answer.as_ref().is_some_and(|state| state.installable),
            Ordering::Relaxed,
        );
        let installed = answer.is_some_and(|state| state.installed);
        if INSTALLED.swap(installed, Ordering::Relaxed) != installed {
            let _ = cx.update(|cx| cx.refresh_windows());
        }
    })
    .detach();
}

/// Records a reading the Storage page or Settings made itself.
pub(crate) fn note_storage_installed(installed: bool, cx: &gpui::App) {
    if INSTALLED.swap(installed, Ordering::Relaxed) != installed {
        cx.spawn(async move |cx| {
            let _ = cx.update(|cx| cx.refresh_windows());
        })
        .detach();
    }
}
