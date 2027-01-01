//! Derived caches and temporary files that Ghostex writes on its own and can safely regenerate
//! or discard past an age limit: `ghostex visual check` PNGs in `$TMPDIR/ghostex-visuals`,
//! derived agent transcript mirrors under `<gxserver state>`, and finished GPUI command-action
//! state files under `<state>/gpui-command-actions`.

use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use super::files::{is_older, prune_tree, remove_file, Since, Tally, DAY};

/// Screenshots written by `ghostex visual check` into `$TMPDIR/ghostex-visuals` are throwaway
/// inspection images for agents.
const VISUAL_CHECK_MAX_AGE: Duration = Duration::from_secs(7 * DAY.as_secs());

/// Derived transcript mirrors rebuilt on demand from each agent's own store, matching
/// `codex-rollout-mirror`'s 30-day limit.
const CHAT_MIRROR_MAX_AGE: Duration = Duration::from_secs(30 * DAY.as_secs());

/// Transient command-action `.state` and `.command.tmp` files written by desktop command panes.
const COMMAND_ACTION_MAX_AGE: Duration = Duration::from_secs(7 * DAY.as_secs());

/// Saved long connector answers (connectors/agent/long_answer.rs): also removed when their chat
/// is deleted; this bounds how long answers of long-lived chats stay on disk.
const CONNECTOR_ANSWER_MAX_AGE: Duration = Duration::from_secs(7 * DAY.as_secs());

/// Only derived transcript mirrors that (1) rebuild unconditionally from the agent's own on-disk
/// store on open and (2) hold no Ghostex-only data.
///
/// Deliberately excluded:
/// - `antigravity-chat-mirror`: `agy` prunes `~/.gemini/antigravity-cli/brain/` after ~10-14 days,
///   so older mirrors can be the only plaintext copy left.
/// - `hermes-chat-mirror`: holds Ghostex-only `<id>.local.jsonl` / `local-*.jsonl` files.
/// - `empryo-chat-mirror`: holds Ghostex-only terminal-scraped `<id>.events.json` sidecars.
/// - `opencode-chat-mirror`: `session_chat_opencode::resolve_transcript` falls back to the mirror
///   when OpenCode's live HTTP service is stopped.
const DERIVED_CHAT_MIRROR_DIRS: &[&str] = &[
    "cursor-chat-mirror",
    "freebuff-chat-mirror",
    "zcode-chat-mirror",
    "dsh-session-mirror",
];

pub fn visual_checks_dir() -> PathBuf {
    std::env::temp_dir().join("ghostex-visuals")
}

/// Deletes `ghostex visual check` PNGs in `$TMPDIR/ghostex-visuals` (including per-page folders)
/// older than [`VISUAL_CHECK_MAX_AGE`] and removes any empty folders left behind.
pub fn prune_visual_checks(now: SystemTime) -> Tally {
    prune_tree(
        &visual_checks_dir(),
        Since::Modified,
        VISUAL_CHECK_MAX_AGE,
        now,
    )
}

/// Deletes derived chat-mirror files older than [`CHAT_MIRROR_MAX_AGE`]. Never touches any
/// agent's own transcript store.
pub(crate) fn prune_chat_mirrors(gxserver_state_dir: &Path, now: SystemTime) -> Tally {
    let mut tally = Tally::default();
    for folder in DERIVED_CHAT_MIRROR_DIRS {
        tally.add(prune_tree(
            &gxserver_state_dir.join(folder),
            Since::Modified,
            CHAT_MIRROR_MAX_AGE,
            now,
        ));
    }
    tally
}

/// Deletes stale `command-session-*.state` and `command-session-*.command.tmp` files in
/// `<state>/gpui-command-actions` older than [`COMMAND_ACTION_MAX_AGE`].
pub(crate) fn prune_command_actions(app_state_dir: &Path, now: SystemTime) -> Tally {
    let dir = app_state_dir.join("gpui-command-actions");
    let mut tally = Tally::default();
    let Ok(entries) = fs::read_dir(&dir) else {
        return tally;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !name.starts_with("command-session-")
            || !(name.ends_with(".state") || name.ends_with(".command.tmp"))
        {
            continue;
        }
        let path = entry.path();
        let Ok(metadata) = fs::symlink_metadata(&path) else {
            continue;
        };
        if metadata.is_file() && is_older(&metadata, Since::Modified, COMMAND_ACTION_MAX_AGE, now) {
            remove_file(&path, &metadata, &mut tally);
        }
    }
    tally
}

/// Deletes saved long connector answers older than [`CONNECTOR_ANSWER_MAX_AGE`] and removes any
/// empty per-chat or per-project folders left behind.
pub(crate) fn prune_connector_answers(app_data_dir: &Path, now: SystemTime) -> Tally {
    prune_tree(
        &app_data_dir.join(crate::connectors::CONNECTOR_ANSWERS_DIR),
        Since::Modified,
        CONNECTOR_ANSWER_MAX_AGE,
        now,
    )
}

#[cfg(test)]
mod connector_answers_tests {
    use super::*;

    #[test]
    fn prunes_old_connector_answers_and_keeps_recent_ones() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let root = tmp
            .path()
            .join(crate::connectors::CONNECTOR_ANSWERS_DIR)
            .join("projhash")
            .join("sesshash");
        fs::create_dir_all(&root).unwrap();
        let file = root.join("answer-1.txt");
        fs::write(&file, b"hello").unwrap();

        let now = SystemTime::now();
        let keep = prune_connector_answers(tmp.path(), now);
        assert_eq!(keep.files, 0);
        assert!(file.exists());

        let later = now + CONNECTOR_ANSWER_MAX_AGE + Duration::from_secs(60);
        let removed = prune_connector_answers(tmp.path(), later);
        assert_eq!(removed.files, 1);
        assert_eq!(removed.bytes, 5);
        assert!(!file.exists());
        assert!(!root.exists());
    }
}
