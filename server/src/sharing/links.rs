//! The share links the user has not ended, one private file each (`sharing/links/<shareId>.json`,
//! mode `0600`): what brings a link back at the same address when gxserver starts again.
//!
//! CDXC:Sharing 2026-12-26 DECISION:
//! User, whose "Until stopped" link died with an app restart: "i created this link to share to someone ... but they say they can't open anymore even tho i picked indefinite i think it was due to app restarting maybe". A link lives until it is stopped or its time is up, whatever restarts meanwhile: Ghostex, gxserver, an update, the computer. Supersedes stopping every link when gxserver stops.
//!
//! CDXC:Sharing 2026-12-26 WHY:
//! A page is kept as it was shared, not read again from the page store: the page may have been replaced since, and pages are pruned after 90 days, while visitors must get exactly what the user shared. A link is ended by deleting its file before its tunnel route goes, so a crash in between can never bring it back. The files hold the passcode, the page and its video grants, so they are never logged.

use std::{
    collections::HashMap,
    fs,
    io::Write,
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use serde::{Deserialize, Serialize};

use super::{
    config::{sharing_dir, ShareExpiry},
    port_program::PortProgram,
};

/// No `Debug`: a saved link must not end up in a log by accident.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct SavedShare {
    pub(super) share_id: String,
    pub(super) route_name: String,
    /// The tunnel's hostname and relay when the link was made: its address exists only there.
    pub(super) hostname: String,
    pub(super) relay_url: String,
    pub(super) target: SavedTarget,
    pub(super) title: String,
    pub(super) created_at_ms: i64,
    pub(super) expires_at_ms: Option<i64>,
    pub(super) expiry: ShareExpiry,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) passcode: Option<String>,
    /// The user was told this link can't come back.
    #[serde(default)]
    pub(super) told_lost: bool,
    /// The copy on GitHub Pages behind this link (online/mod.rs).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) copy: Option<super::online::SavedCopy>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub(super) enum SavedTarget {
    Page {
        page_id: String,
        html: String,
        /// Visitor address to the page's own video address.
        videos: HashMap<String, String>,
        answerable: bool,
    },
    Port {
        port: u16,
        /// What ran on the port when the user shared it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        program: Option<PortProgram>,
    },
}

/// A page a link still shows, for what may not be deleted while it does.
pub(crate) struct SharedPage {
    pub(crate) page_id: String,
    /// The link's whole file: private, only to be searched for the recordings it plays.
    pub(crate) file: Vec<u8>,
}

/// The pages of the links that are not over. Fails when one can't be read. BLOCKING.
pub(crate) fn shared_pages(state_dir: &std::path::Path) -> std::io::Result<Vec<SharedPage>> {
    let entries = match fs::read_dir(sharing_dir(state_dir).join("links")) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let now_ms = chrono::Utc::now().timestamp_millis();
    let mut pages = Vec::new();
    for entry in entries {
        let path = entry?.path();
        if path.extension().and_then(|extension| extension.to_str()) != Some("json") {
            continue;
        }
        let file = match fs::read(&path) {
            Ok(file) => file,
            // Ended since the folder was read.
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        // One nobody can read any more can't come back either (`load`).
        let Ok(share) = serde_json::from_slice::<SavedShare>(&file) else {
            continue;
        };
        if share.is_over(now_ms) {
            continue;
        }
        if let SavedTarget::Page { page_id, .. } = share.target {
            pages.push(SharedPage { page_id, file });
        }
    }
    Ok(pages)
}

impl SavedShare {
    pub(super) fn url(&self) -> String {
        format!("https://{}.{}", self.route_name, self.hostname)
    }

    /// Lets the page's copy online send its answers to this link.
    pub(super) fn answer_key(&self) -> Option<super::proxy::AnswerKey> {
        let copy = self.copy.as_ref()?;
        Some(super::proxy::AnswerKey {
            key: copy.answer_key.clone(),
            origin: copy.origin.clone(),
        })
    }

    pub(super) fn is_over(&self, now_ms: i64) -> bool {
        self.expires_at_ms.is_some_and(|expires| now_ms >= expires)
    }
}

/// Makes `dir` for the user alone.
pub(super) fn private_dir(dir: &std::path::Path) -> std::io::Result<()> {
    let mut folder = fs::DirBuilder::new();
    folder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut folder, 0o700);
    folder.create(dir)?;
    crate::platform::owner_only::restrict_dir(dir);
    Ok(())
}

/// Writes `dir/name` for the user alone, on disk once this returns. BLOCKING.
pub(super) fn write_private(
    dir: &std::path::Path,
    name: &str,
    bytes: &[u8],
) -> std::io::Result<()> {
    private_dir(dir)?;
    let path = dir.join(name);
    let temp = path.with_extension("tmp");
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options
        .open(&temp)
        .and_then(|mut file| {
            crate::platform::owner_only::restrict_file(&temp);
            file.write_all(bytes)?;
            file.sync_all()
        })
        .and_then(|()| fs::rename(&temp, &path))
        .inspect_err(|_| {
            let _ = fs::remove_file(&temp);
        })?;
    sync_folder(dir);
    Ok(())
}

/// A deleted or renamed file is only certain to stay so after a power cut once its folder is
/// written too.
fn sync_folder(dir: &std::path::Path) {
    #[cfg(unix)]
    if let Ok(folder) = fs::File::open(dir) {
        let _ = folder.sync_all();
    }
    #[cfg(not(unix))]
    let _ = dir;
}

/// The folder of saved links.
#[derive(Clone)]
pub(super) struct LinkFiles {
    dir: PathBuf,
    /// One change at a time, so `mark_told` never writes back a link that was just ended.
    changing: Arc<Mutex<()>>,
}

impl LinkFiles {
    pub(super) fn new(state_dir: &std::path::Path) -> Self {
        Self {
            dir: sharing_dir(state_dir).join("links"),
            changing: Arc::default(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, ()> {
        self.changing.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn path(&self, share_id: &str) -> Option<PathBuf> {
        (!share_id.is_empty() && share_id.bytes().all(|byte| byte.is_ascii_hexdigit()))
            .then(|| self.dir.join(format!("{share_id}.json")))
    }

    /// BLOCKING. Writes the link's file, on disk once this returns.
    pub(super) fn save(&self, share: &SavedShare) -> Result<(), String> {
        let _changing = self.lock();
        self.write(share)
    }

    fn write(&self, share: &SavedShare) -> Result<(), String> {
        if self.path(&share.share_id).is_none() {
            return Err("Could not save the share link.".to_string());
        }
        let bytes = serde_json::to_vec(share)
            .map_err(|error| format!("Could not save the share link: {error}"))?;
        write_private(&self.dir, &format!("{}.json", share.share_id), &bytes)
            .map_err(|error| format!("Could not save the share link: {error}"))
    }

    /// BLOCKING. Ends the link for good: without its file nothing brings it back.
    pub(super) fn remove(&self, share_id: &str) -> Result<(), String> {
        let Some(path) = self.path(share_id) else {
            return Ok(());
        };
        let _changing = self.lock();
        match fs::remove_file(&path) {
            Ok(()) => {
                self.sync_folder();
                Ok(())
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(format!(
                "The link is closed now, but Ghostex could not delete it from this computer, so it may open again after a restart: {error}"
            )),
        }
    }

    fn sync_folder(&self) {
        sync_folder(&self.dir);
    }

    /// BLOCKING. Every saved link, and the ids of files that hold no link any more.
    pub(super) fn load(&self) -> (Vec<SavedShare>, Vec<String>) {
        let mut shares = Vec::new();
        let mut unreadable = Vec::new();
        for entry in fs::read_dir(&self.dir).into_iter().flatten().flatten() {
            let path = entry.path();
            let extension = path.extension().and_then(|extension| extension.to_str());
            if extension == Some("tmp") {
                let _ = fs::remove_file(&path);
                continue;
            }
            let Some(id) = path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .filter(|_| extension == Some("json"))
            else {
                continue;
            };
            // A file that can't be read right now is left for the next start.
            let Ok(bytes) = fs::read(&path) else {
                continue;
            };
            match serde_json::from_slice::<SavedShare>(&bytes) {
                Ok(share) if share.share_id == id => shares.push(share),
                _ => unreadable.push(id.to_string()),
            }
        }
        (shares, unreadable)
    }

    /// BLOCKING. Notes in the link's file that the user was told it can't come back.
    pub(super) fn mark_told(&self, share_id: &str) {
        let Some(path) = self.path(share_id) else {
            return;
        };
        let _changing = self.lock();
        let saved = fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<SavedShare>(&bytes).ok());
        if let Some(mut share) = saved.filter(|share| !share.told_lost) {
            share.told_lost = true;
            let _ = self.write(&share);
        }
    }
}
