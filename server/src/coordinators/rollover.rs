//! The earlier chats of a coordinator that went through a Fresh-chat rollover: they still show above
//! the chat that replaced them (`session_chat_fork_stitch.rs`). Nothing writes a new one any more.
//!
//! CDXC:Coordinators 2026-12-24 DECISION:
//! User (Q2519 "remove"), after a test on Claude Opus 5.6 showed it saved about one message's usage: "i tihnk the benefit isn't about tokens used it's more about remembering old rules and stuff like that". So a long coordinator chat always compacts. Supersedes the experimental switch of 2026-12-13 (Q1117).
//!
//! CDXC:Coordinators 2026-12-24 WHY:
//! On Claude it emptied the chat and never handed anything over. It sent `/clear`, then waited 15 seconds for a new conversation id, but Claude reports that id only with the next turn, so it gave up and compacted an empty chat. Anything that starts a coordinator over must have the handover on its way before the old chat is let go.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

use crate::paths::GxserverPaths;

/// Quiet divider line between the old transcript and the chat that replaced it.
pub const ROLLOVER_DIVIDER_TEXT: &str = "Fresh-chat rollover · earlier chat kept above";

/// Most chained rollovers followed when older chats are shown above a transcript.
const ROLLOVER_CHAIN_LIMIT: usize = 20;

/// One persisted hop from a fresh rolled-over transcript back to the transcript it replaced.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RolloverHop {
    pub prev_path: String,
    pub prev_end_offset: u64,
    pub prev_session_id: String,
    pub created_at_ms: i64,
}

#[derive(Default)]
struct RolloverRegistry {
    loaded_file: Option<(PathBuf, Option<SystemTime>)>,
    hops: HashMap<String, RolloverHop>,
}

fn registry() -> &'static Mutex<RolloverRegistry> {
    static REGISTRY: OnceLock<Mutex<RolloverRegistry>> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(RolloverRegistry::default()))
}

fn registry_path(paths: &GxserverPaths) -> PathBuf {
    paths
        .app_data_dir
        .join("coordinator-rollovers")
        .join("hops.json")
}

fn canonical_key(path: &Path) -> String {
    fs::canonicalize(path)
        .unwrap_or_else(|_| path.to_path_buf())
        .to_string_lossy()
        .into_owned()
}

fn raw_key(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn load_hops_from_disk(path: &Path) -> HashMap<String, RolloverHop> {
    let Ok(raw) = fs::read_to_string(path) else {
        return HashMap::new();
    };
    serde_json::from_str::<HashMap<String, RolloverHop>>(&raw).unwrap_or_default()
}

fn refresh_registry_if_needed(reg: &mut RolloverRegistry, file_path: &Path) {
    let mtime = fs::metadata(file_path).ok().and_then(|m| m.modified().ok());
    let needs_load = match &reg.loaded_file {
        Some((loaded_path, loaded_mtime)) => loaded_path != file_path || *loaded_mtime != mtime,
        None => true,
    };
    if needs_load {
        let on_disk = load_hops_from_disk(file_path);
        if reg
            .loaded_file
            .as_ref()
            .is_some_and(|(loaded_path, _)| loaded_path != file_path)
        {
            reg.hops = on_disk;
        } else {
            for (k, v) in on_disk {
                reg.hops.entry(k).or_insert(v);
            }
        }
        reg.loaded_file = Some((file_path.to_path_buf(), mtime));
    }
}

/// Follows persisted rollover hops backward from `file_path` (newest ancestor first), bounded by
/// [`ROLLOVER_CHAIN_LIMIT`] and guarded against cycles.
pub fn lookup_rollover_chain(file_path: &Path) -> Vec<RolloverHop> {
    let paths = crate::paths::get_gxserver_paths(None);
    let reg_file = registry_path(&paths);
    let hops_snapshot = {
        let mut reg = registry()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        refresh_registry_if_needed(&mut reg, &reg_file);
        if reg.hops.is_empty() {
            return Vec::new();
        }
        reg.hops.clone()
    };

    let mut chain = Vec::new();
    let mut visited = HashSet::new();
    let mut current = file_path.to_path_buf();
    for _ in 0..ROLLOVER_CHAIN_LIMIT {
        let canon = canonical_key(&current);
        let raw = raw_key(&current);
        if !visited.insert(canon.clone()) {
            break;
        }
        let Some(hop) = hops_snapshot
            .get(&canon)
            .or_else(|| hops_snapshot.get(&raw))
            .cloned()
        else {
            break;
        };
        let next = PathBuf::from(&hop.prev_path);
        if hop.prev_path.trim().is_empty() || visited.contains(&canonical_key(&next)) {
            break;
        }
        chain.push(hop);
        current = next;
    }
    chain
}
