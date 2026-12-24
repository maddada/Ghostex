//! What the permissions page keeps between runs, in one small file beside Ghostex's other state:
//! the last list, so a permission that goes away is noticed once; which signed copy of Ghostex
//! macOS last allowed, so an entry of an older copy is told apart; and where Allow all was when
//! macOS restarted Ghostex.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ghostex_gx_protocol::mac_permissions::{MacPermissionId, MacPermissions};
use serde::{Deserialize, Serialize};

const FILE: &str = "mac-permissions.json";
/// A restart later than this was not part of allowing something any more.
const RESUME_FOR: Duration = Duration::from_secs(5 * 60);

/// Where to go on after Ghostex restarted to pick a permission up.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct Resume {
    pub(super) at_ms: u64,
    /// What Allow all had not reached yet, by id.
    pub(super) left: Vec<String>,
    /// It began on a notice and not on the page, for this permission.
    pub(super) notice: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct Kept {
    pub(super) last: Option<MacPermissions>,
    /// Ghostex's designated requirement when macOS last allowed each permission.
    pub(super) allowed_copy: BTreeMap<String, String>,
    pub(super) resume: Option<Resume>,
}

static KEPT: Mutex<Option<Kept>> = Mutex::new(None);

fn file() -> std::path::PathBuf {
    ghostex_paths::GhostexPaths::resolve().state_dir.join(FILE)
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since| since.as_millis() as u64)
        .unwrap_or_default()
}

/// Reads or changes what is kept; a change is saved before this returns.
pub(super) fn with<R>(change: impl FnOnce(&mut Kept) -> R) -> R {
    let mut slot = KEPT.lock().unwrap_or_else(|error| error.into_inner());
    let kept = slot.get_or_insert_with(|| {
        std::fs::read(file())
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    });
    let before = kept.clone();
    let answer = change(kept);
    if *kept != before
        && let Ok(bytes) = serde_json::to_vec_pretty(&kept)
    {
        let _ = ghostex_paths::durable_file::write_durably(&file(), &bytes);
    }
    answer
}

/// Notes what is left, in case macOS restarts Ghostex now.
pub(super) fn plan_resume(left: &[MacPermissionId], notice: Option<MacPermissionId>) {
    let resume = Resume {
        at_ms: now_ms(),
        left: left.iter().map(|id| id.id().to_string()).collect(),
        notice: notice.map(|id| id.id().to_string()),
    };
    with(|kept| kept.resume = Some(resume));
}

pub(super) fn drop_resume() {
    with(|kept| kept.resume = None);
}

/// What was left when Ghostex restarted, once; `None` when it restarted for something else.
pub(super) fn take_resume() -> Option<Resume> {
    with(|kept| kept.resume.take()).filter(|resume| still_due(resume, now_ms()))
}

fn still_due(resume: &Resume, now_ms: u64) -> bool {
    now_ms.saturating_sub(resume.at_ms) < RESUME_FOR.as_millis() as u64
}

/// Whether macOS last allowed `id` to another signed copy of Ghostex than `copy`: its list then
/// holds an entry this copy can't use, even with the switch on. Notes `copy` when it is allowed.
pub(super) fn belongs_to_another_copy(id: MacPermissionId, copy: &str, allowed: bool) -> bool {
    with(|kept| {
        if allowed {
            kept.allowed_copy
                .insert(id.id().to_string(), copy.to_string());
            return false;
        }
        kept.allowed_copy
            .get(id.id())
            .is_some_and(|before| before != copy)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_restart_goes_on_only_while_it_is_still_about_the_permission() {
        let resume = Resume {
            at_ms: 1_000_000,
            ..Resume::default()
        };
        assert!(still_due(&resume, 1_000_000 + 60_000));
        assert!(!still_due(&resume, 1_000_000 + 301_000));
    }
}
