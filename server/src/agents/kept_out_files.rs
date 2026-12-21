//! Reading a file an agent named: the one a command is given (`show <file>`, `visual check <file>`,
//! `--body-file <path>`), and the pictures and recordings a page asks for.

use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

/// The folders agents are kept out of, as they are now.
///
/// CDXC:AgentSandbox 2026-12-19 WHY:
/// These reads keep to the same folders as the agents' own sandbox (`homeSecretFolders`). The folder is the one the opened file really lies in (platform/opened_path.rs), not the one its path leads to at some other moment.
pub(crate) struct KeptOut {
    folders: Vec<PathBuf>,
    /// The folder of the page whose files are read, if it is for a page.
    page: Option<PathBuf>,
}

impl KeptOut {
    pub(crate) fn now() -> Self {
        KeptOut {
            folders: super::home_secret_paths(),
            page: None,
        }
    }

    /// For what a page in `folder` shows. A page that lies in one of the folders itself (the user
    /// opened it, an agent can't) still shows the files beside and below it.
    pub(crate) fn for_page_in(folder: &Path) -> Self {
        KeptOut {
            page: fs::canonicalize(folder).ok(),
            ..Self::now()
        }
    }

    pub(crate) fn open(&self, path: &Path) -> io::Result<File> {
        let file = File::open(path)?;
        if self.covers(&crate::platform::opened_path::of(&file)?) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "agents are kept out of its folder (Settings > Folders agents can't read in your home folder)",
            ));
        }
        Ok(file)
    }

    fn covers(&self, file: &Path) -> bool {
        self.folders.iter().any(|closed| {
            let beside_the_page = self
                .page
                .as_deref()
                .is_some_and(|page| page.starts_with(closed) && file.starts_with(page));
            file.starts_with(closed) && !beside_the_page
        })
    }
}
