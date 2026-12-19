//! Reading a file whose path an agent gave a command (`show <file>`, `visual check <file>`,
//! `--body-file <path>`).
//!
//! CDXC:AgentSandbox 2026-12-19 WHY:
//! These commands keep to the same folders as the agents' own sandbox (`homeSecretFolders`). The file is opened first and the open file is compared with the path's real one, so a link that changes in between gives a refusal, not the other file.

use std::fs::{self, File};
use std::io::{self, Read};
use std::path::Path;

pub(super) fn open(path: &Path) -> io::Result<File> {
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
    if crate::agents::home_secret_paths()
        .iter()
        .any(|folder| real.starts_with(folder))
    {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "agents are kept out of its folder (Settings > Folders agents can't read in your home folder)",
        ));
    }
    Ok(file)
}

pub(super) fn read(path: &Path) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    open(path)?.read_to_end(&mut bytes)?;
    Ok(bytes)
}

pub(super) fn read_to_string(path: &Path) -> io::Result<String> {
    let mut text = String::new();
    open(path)?.read_to_string(&mut text)?;
    Ok(text)
}
