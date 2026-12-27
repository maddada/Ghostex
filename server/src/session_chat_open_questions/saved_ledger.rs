//! The copy of a chat's ledger on disk, for after a restart.

use super::*;

/*
CDXC:SessionStatus 2026-11-07 WHY:
The ledger lived in memory only, so every gxserver start (each rebuild, update
or crash) read every running session's transcript from its first byte again,
decoding every row: about 930 MB for the main coordinator alone, on the sweep
that runs right after start (backlog-1107). The ledger is now also kept in
gxserver's state folder, one file per transcript, and a start resumes from it
when it is the same file and has only grown since: same path and file identity,
no shorter than where the copy stops, and the same bytes just before that point
(`boundary_fingerprint`, as session_chat_async_questions.rs checks its cursor).
Anything else reads from the start, as before. The copy holds what the ledger
read (the replies that ask, the answers, the user's message count, the
resource entries, the turns already notified) and not what it derives: `found`
is replayed from the kept replies. It is written at most once a minute while a
transcript grows, so a restart re-reads at most about a minute of rows, and
dropped when unused for two weeks. A copy from another build is not used,
because what the reading keeps may have changed with it; a change to what
`Ledger::observe` keeps within one build bumps `SAVED_LEDGER_FORMAT`.
*/
// 2: `observe` keeps the answers envelopes that name tags (gx-chat-core's `said_in`), so a copy
// written before them is read again (CDXC:SessionStatus 2026-11-08 in
// packages/gx-chat-core/src/transcript/open_questions.rs `tags_answered_in_envelope`).
// 3: the resource entries list one-click questions (gx-chat-core's `resource_index::scan_message`,
// CDXC:SessionStatus 2026-11-08), so a copy whose entries lack them is read again.
// 4: `observe` keeps every answers envelope (gx-chat-core's `Found::Answers`), so a tag's answer
// settles only the copies asked before it (issue #579, `asks_alike`); a copy without them is read
// again.
// 5: a work item ask's answer ("W358 Q2783: words") answers its tag (gx-chat-core's
// `without_work_ref`), so `observe` keeps those messages; a copy without them is read again.
// 6: `observe` keeps the replies whose page waits to be seen (`awaitsSeen`), so a copy without
// them is read again (CDXC:Coordinators 2026-11-14 in `Ledger::observe`).
// 7: `observe` keeps every answers envelope when multiple envelopes share one message (2026-11-14).
const SAVED_LEDGER_FORMAT: u32 = 7;
const SAVED_LEDGERS_DIR: &str = "open-questions";
pub(super) const SAVED_LEDGER_EVERY: Duration = Duration::from_secs(60);
const SAVED_LEDGER_UNUSED_FOR: Duration = Duration::from_secs(14 * 24 * 60 * 60);

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct SavedLedger {
    pub(super) format: u32,
    build: String,
    pub(super) path: PathBuf,
    pub(super) identity: String,
    /// Where the next unread line starts.
    pub(super) offset: u64,
    /// The bytes just before `offset`, to tell an append from a rewrite.
    boundary: String,
    last_message_timestamp: Option<i64>,
    pub(super) asking: Vec<(ChatMessage, usize)>,
    pub(super) answered: Vec<String>,
    pub(super) answers_at: HashMap<String, u64>,
    pub(super) turns: usize,
    pub(super) notified: Vec<String>,
    pub(super) entries: Vec<ResourceEntry>,
}

pub(super) fn saved_ledgers_dir(state: &AppState) -> PathBuf {
    state.paths.root_dir.join(SAVED_LEDGERS_DIR)
}

pub(super) fn saved_ledger_file(dir: &Path, transcript: &Path) -> PathBuf {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(transcript.to_string_lossy().as_bytes());
    dir.join(format!("{}.json", hex::encode(&digest[..16])))
}

fn saved_ledger_build() -> &'static str {
    env!("GHOSTEX_BUILD_MARKETING_VERSION")
}

impl Ledger {
    /// Writes the copy kept across restarts when the ledger read further than the copy, at most
    /// once every [`SAVED_LEDGER_EVERY`].
    pub(super) fn save(&mut self, dir: &Path) {
        let offset = self.incremental.line_start();
        if offset <= self.saved_offset
            || self
                .saved_at
                .is_some_and(|at| at.elapsed() < SAVED_LEDGER_EVERY)
        {
            return;
        }
        let Ok(boundary) = boundary_fingerprint(&self.path, offset) else {
            return;
        };
        let saved = SavedLedger {
            format: SAVED_LEDGER_FORMAT,
            build: saved_ledger_build().to_string(),
            path: self.path.clone(),
            identity: self.identity.clone(),
            offset,
            boundary,
            last_message_timestamp: self.incremental.last_message_timestamp(),
            asking: self.asking.clone(),
            answered: self.answered.clone(),
            answers_at: self.answers_at.clone(),
            turns: self.turns,
            notified: self.notified.iter().cloned().collect(),
            entries: self.entries.clone(),
        };
        let Ok(bytes) = serde_json::to_vec(&saved) else {
            return;
        };
        let file = saved_ledger_file(dir, &self.path);
        // Written beside it and renamed over it, so a crash mid-write never leaves half a copy.
        let partial = file.with_extension("json.partial");
        let written = std::fs::create_dir_all(dir)
            .and_then(|_| std::fs::write(&partial, &bytes))
            .and_then(|_| std::fs::rename(&partial, &file));
        if written.is_ok() {
            self.saved_offset = offset;
            self.saved_at = Some(Instant::now());
        }
        forget_unused_saved_ledgers(dir);
    }

    /// The ledger kept for `path`, when it was saved by this build for this same file and the
    /// file has only grown since.
    pub(super) fn restore(
        dir: &Path,
        path: &Path,
        version: &TranscriptFileVersion,
    ) -> Option<Ledger> {
        let bytes = std::fs::read(saved_ledger_file(dir, path)).ok()?;
        let saved: SavedLedger = serde_json::from_slice(&bytes).ok()?;
        if saved.format != SAVED_LEDGER_FORMAT
            || saved.build != saved_ledger_build()
            || saved.path != path
            || saved.identity != version.identity
            || saved.offset > version.size
            || boundary_fingerprint(path, saved.offset).ok()? != saved.boundary
        {
            return None;
        }
        let mut incremental = SessionChatIncrementalState::new();
        incremental.rebase(saved.offset);
        incremental.seed_last_message_timestamp(saved.last_message_timestamp);
        // `found` and `forms` are what `observe` read off the kept replies, in order.
        let mut found = Vec::new();
        let mut forms = HashMap::new();
        let mut tag_times = TranscriptTagTimes::default();
        for (message, _) in &saved.asking {
            let more = asker_entries(std::slice::from_ref(message), &found);
            tag_times.note(&more, message.timestamp);
            found.extend(more);
            let row = Arc::new(message.clone());
            for form in question_forms(std::slice::from_ref(&row)) {
                forms.insert(form.id.clone(), form);
            }
        }
        Some(Ledger {
            path: saved.path,
            identity: saved.identity,
            incremental,
            last_version: None,
            asking: saved.asking,
            answered: saved.answered,
            answers_at: saved.answers_at,
            taken_back: Arc::default(),
            turns: saved.turns,
            notified: saved.notified.into_iter().collect(),
            entries: saved.entries,
            found,
            forms,
            tag_times,
            cached_tag_states: None,
            cached_settled_key: None,
            cached_open: Vec::new(),
            cached_entry_states: Vec::new(),
            stored: None,
            saved_offset: saved.offset,
            saved_at: Some(Instant::now()),
            last_accessed: Some(Instant::now()),
        })
    }
}

/// Drops the kept ledgers no session used for [`SAVED_LEDGER_UNUSED_FOR`], once per gxserver run.
fn forget_unused_saved_ledgers(dir: &Path) {
    static DONE: OnceLock<()> = OnceLock::new();
    if DONE.set(()).is_err() {
        return;
    }
    let Ok(files) = std::fs::read_dir(dir) else {
        return;
    };
    for file in files.flatten() {
        let unused = file
            .metadata()
            .and_then(|metadata| metadata.modified())
            .ok()
            .and_then(|modified| modified.elapsed().ok())
            .is_some_and(|age| age > SAVED_LEDGER_UNUSED_FOR);
        if unused {
            let _ = std::fs::remove_file(file.path());
        }
    }
}
