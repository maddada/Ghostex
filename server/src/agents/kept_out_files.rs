//! Reading a file an agent named: the one a command is given (`show <file>`, `visual check <file>`,
//! `--body-file <path>`), and the pictures and recordings a page asks for.

use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

/// The folders agents are kept out of, as they are now.
///
/// CDXC:AgentSandbox 2026-12-19 WHY:
/// These reads keep to the same folders as the agents' own sandbox (`homeSecretFolders`). The file is opened first and the open file is compared with the path's real one, so a link that changes in between gives a refusal, not the other file.
pub(crate) struct KeptOut(Vec<PathBuf>);

impl KeptOut {
    pub(crate) fn now() -> Self {
        KeptOut(super::home_secret_paths())
    }

    /// For what a page in `folder` shows. A page that lies in one of the folders itself (the user
    /// opened it, an agent can't) still shows its own pictures.
    pub(crate) fn for_page_in(folder: &Path) -> Self {
        let mut kept_out = Self::now();
        if let Ok(folder) = fs::canonicalize(folder) {
            kept_out.0.retain(|closed| !folder.starts_with(closed));
        }
        kept_out
    }

    pub(crate) fn open(&self, path: &Path) -> io::Result<File> {
        let file = File::open(path)?;
        let real = fs::canonicalize(path)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let (opened, named) = (file.metadata()?, fs::metadata(&real)?);
            if (opened.dev(), opened.ino()) != (named.dev(), named.ino()) {
                return Err(io::Error::other("it changed while it was being read"));
            }
        }
        if self.0.iter().any(|folder| real.starts_with(folder)) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "agents are kept out of its folder (Settings > Folders agents can't read in your home folder)",
            ));
        }
        Ok(file)
    }
}
