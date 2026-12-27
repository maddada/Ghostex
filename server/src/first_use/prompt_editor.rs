//! The prompt editor for `ghostex prompt-editor`, which is `$EDITOR` in Ghostex's terminals. The
//! desktop downloads it when its own key is pressed; an agent's own Ctrl+G and `git commit` reach
//! the command without passing the desktop, so the command downloads it too.

use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, OnceLock};
use std::time::Duration;

pub use ghostex_first_use::NotReady;
use ghostex_first_use::{Failure, Host, InstalledPart, Part, Parts, SealedPart};

use crate::components;

const NAME: &str = "prompt-editor";

/// About 1 MB: past this the computer's own editor opens, and the download starts again next time.
const PATIENCE: Duration = Duration::from_secs(60);

struct EditorCommand;

/// Where the command writes about a download. Its log lives in the crate on top of this one.
static LOG: OnceLock<fn(&str)> = OnceLock::new();

static PARTS: LazyLock<Arc<Parts<EditorCommand>>> = LazyLock::new(|| Parts::new(EditorCommand));

/// The desktop's component store, where both keep the editor.
fn store_root() -> Option<PathBuf> {
    #[cfg(not(windows))]
    return Some(components::store_root());
    // The desktop's store on Windows is its own (component_store_root in
    // apps/desktop/src/component_store/asset_download.rs).
    #[cfg(windows)]
    std::env::var_os("GHOSTEX_COMPONENT_STORE_DIR")
        .map(PathBuf::from)
        .or_else(|| ghostex_paths::portable::current().map(|copy| copy.data_dir.join("components")))
        .or_else(ghostex_paths::windows_component_store_dir)
}

/// The editor's folder, when it is here.
pub fn installed() -> Option<PathBuf> {
    ghostex_first_use::installed_in(&store_root()?, NAME).map(|part| part.path)
}

/// Whether the installed app knows where to get the editor.
pub fn offered() -> bool {
    PARTS.status(NAME).offered
}

/// Downloads the editor and waits for it. A failed download goes on trying while the command runs.
pub fn download(log: fn(&str)) -> Result<PathBuf, NotReady> {
    LOG.get_or_init(|| log);
    let settings =
        crate::shared_settings_file::read_shared_settings(&crate::paths::get_gxserver_paths(None));
    components::proxy::settings_read(settings.as_ref());
    PARTS
        .wait(NAME, PATIENCE)
        .map(|InstalledPart { path, .. }| path)
}

/// The installed app's list of parts, for a command that runs from the managed package on Windows,
/// which holds only the programs.
#[cfg(windows)]
fn installed_app_manifest() -> Option<PathBuf> {
    crate::platform::windows_app_dirs::windows_app_dirs()
        .into_iter()
        .map(|app| app.join("resources").join("on-demand-resources.json"))
        .find(|manifest| manifest.is_file())
}

#[cfg(not(windows))]
fn installed_app_manifest() -> Option<PathBuf> {
    None
}

impl Host for EditorCommand {
    fn store_root(&self) -> Option<PathBuf> {
        store_root()
    }

    fn manifest(&self) -> Option<PathBuf> {
        components::manifest_path().or_else(installed_app_manifest)
    }

    fn fetch(&self, part: &SealedPart, to: &Path, progress: &dyn Fn(u64)) -> Result<(), Failure> {
        super::fetch(part, to, progress)
    }

    fn log(&self, _part: &'static Part, line: &str) {
        if let Some(log) = LOG.get() {
            log(line);
        }
    }
}
