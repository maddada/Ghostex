//! Whether the user uninstalled the web runtime (CEF) from Settings > Browser, kept as a file next
//! to the installed components so it lasts across launches and app updates.
//!
//! CDXC:CefRuntime 2026-12-08 DECISION:
//! User (GitHub triage, #1387): the Chromium runtime keeps downloading on its own as it does today, but Settings gets an option to "uninstall it fully", and links then "open externally by default"; extensions that need the built-in browser ("like grok, visual studio code") are blocked from installing while it is uninstalled. Uninstall removes the downloaded runtime and Chromium's cache (at the next launch when Chromium already runs in this process, app/helpers/web_runtime_pending.rs) and leaves this mark. While it is there Ghostex never downloads the runtime by itself (`install_web_runtime_after_launch`, the quiet retries), links, Live pages and `ghostex browser open` go to the default browser, web views say the built-in browser is uninstalled with an Install it again link, and the Extensions store will not install an extension with web views. Any Install (Settings, a web view's link, the store's button) or Keep installed takes the mark away. Narrows the 2026-12-03 decision that the runtime is required with no way to remove it.
//! SEE-ALSO: apps/desktop/src/app/web_runtime_install.rs (`uninstall_web_runtime`), apps/desktop/src/app/helpers/web_runtime.rs (`WebRuntimeDownloadFailure::Removed`), apps/desktop/src/app/workspace_events.rs (the link door), apps/desktop/src/app/window/settings_modal/tabs/general/web_runtime.rs (the row), apps/desktop/src/app/window/settings_modal/tabs/extensions/data.rs (`needs_built_in_browser`).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// The file in the component store's folder that says the user uninstalled the runtime.
const REMOVED_MARK_FILE: &str = "web-runtime-removed";

/// The mark, read once at launch (`load_web_runtime_removed_at_launch`) so link routing never
/// touches the disk.
static REMOVED: AtomicBool = AtomicBool::new(false);

fn mark_path(root: &Path) -> PathBuf {
    root.join(REMOVED_MARK_FILE)
}

fn read_mark_in(root: &Path) -> bool {
    mark_path(root).is_file()
}

fn write_mark_in(root: &Path, removed: bool) -> Result<(), String> {
    let path = mark_path(root);
    if removed {
        fs::create_dir_all(root)
            .and_then(|()| fs::write(&path, "removed by the user\n"))
            .map_err(|error| format!("Ghostex could not remember the uninstall: {error}"))
    } else {
        match fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(format!("Ghostex could not forget the uninstall: {error}")),
        }
    }
}

/// Reads the mark from disk; `main` calls it before the runtime is looked for.
pub(crate) fn load_web_runtime_removed_at_launch() {
    let removed = crate::component_store::component_store_root()
        .map(|root| read_mark_in(&root))
        .unwrap_or(false);
    REMOVED.store(removed, Ordering::Relaxed);
}

/// Whether the user uninstalled the runtime and has not installed it again.
pub(crate) fn web_runtime_removed() -> bool {
    REMOVED.load(Ordering::Relaxed)
}

/// Sets or clears the mark, on disk and for this process.
pub(crate) fn set_web_runtime_removed(removed: bool) -> Result<(), String> {
    write_mark_in(&crate::component_store::component_store_root()?, removed)?;
    REMOVED.store(removed, Ordering::Relaxed);
    Ok(())
}

/// Removes Chromium's cache and profile folder (cookies, sign-ins, site data and caches) with the
/// runtime, so an uninstall frees all of the space the issue counted (GitHub #1387). Only called
/// when Chromium has not started in this process.
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
pub(crate) fn remove_web_runtime_cache() -> Result<(), String> {
    let folder = crate::cef::cef_root_cache_dir();
    match fs::remove_dir_all(&folder) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!(
            "The browser's saved data could not be removed: {error}"
        )),
    }
}
