//! The SSH key lines still here of phones that are out: Windows asks for an administrator before one
//! goes, and a file can refuse to be written.
//!
//! CDXC:RemotePairing 2026-12-26 WHY:
//! SSH takes such a phone until its line is gone, whatever gxserver says. So these have a file of
//! their own, which doesn't hang on the list of computers: they are shown, and tried again, also
//! after this computer left the others or that list was damaged.
use crate::paths::GxserverPaths;
use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::PathBuf, sync::Mutex};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Line {
    pub(super) name: String,
    /// The phone's device key.
    #[serde(default)]
    pub(super) key: String,
}

/// By the id of the pairing that is over.
pub(super) type Lines = BTreeMap<String, Line>;

static ONE: Mutex<()> = Mutex::new(());

fn file(paths: &GxserverPaths) -> PathBuf {
    paths.root_dir.join("pairing").join("phone-key-lines.json")
}

pub(super) fn read(paths: &GxserverPaths) -> Lines {
    let bytes = std::fs::read(file(paths)).ok();
    bytes
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

pub(super) fn keep(paths: &GxserverPaths, id: &str, line: Line) -> Result<()> {
    change(paths, |lines| {
        lines.insert(id.to_owned(), line);
    })
}

pub(super) fn gone(paths: &GxserverPaths, id: &str) -> Result<()> {
    change(paths, |lines| {
        lines.remove(id);
    })
}

fn change(paths: &GxserverPaths, change: impl FnOnce(&mut Lines)) -> Result<()> {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let mut lines = read(paths);
    let before = lines.clone();
    change(&mut lines);
    if lines == before {
        return Ok(());
    }
    let path = file(paths);
    let bytes = serde_json::to_vec(&lines)?;
    crate::remote_access::server_links::write_private(&path, &bytes);
    ensure!(
        std::fs::read(&path).is_ok_and(|written| written == bytes),
        "Couldn't save the change. Make room on the disk."
    );
    Ok(())
}
