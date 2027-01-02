//! Which guide each coordinator last read, and the note when it changed.

use super::*;

pub(super) fn guide_read_key(key: &SessionKey) -> String {
    format!("{}:{}", key.0, key.1)
}

pub(super) fn recorded<'a>(records: &'a Value, key: &SessionKey) -> Option<&'a str> {
    records.get(guide_read_key(key)).and_then(Value::as_str)
}

/// Whether this coordinator ever read its playbook (`ghostex coordinator guide`).
pub(crate) fn has_read_guide(db: &Connection, key: &SessionKey) -> Result<bool, DomainStateError> {
    Ok(recorded(&read_metadata(db, GUIDE_READS_METADATA_KEY)?, key).is_some())
}

/// The line `ghostex orchestrator status` prints when the guide changed since this orchestrator
/// last read it, or when it never read one (an orchestrator older than the read record).
pub fn playbook_status_notice(
    db: &Connection,
    repository: &DomainRepository<'_>,
    key: &SessionKey,
) -> Result<Option<String>, DomainStateError> {
    let paths = crate::paths::get_gxserver_paths(None);
    let coord_version = super::v2_rollout::coordinator_version(db, key);
    // CDXC:Coordinators 2026-12-16 DECISION (version_upgrades.rs): Coordinator v1 is deprecated
    // and frozen: never tell v1 sessions their playbook changed.
    if coord_version == super::v2_rollout::CoordinatorVersion::V1 {
        return Ok(None);
    }
    let (_, version, _, _) = guide_for_detailed_version(
        db,
        repository,
        &paths,
        Some(&key.0),
        coord_version,
        Some(key),
    )?;
    let reads = read_metadata(db, GUIDE_READS_METADATA_KEY)?;
    Ok(match recorded(&reads, key) {
        Some(read) if read == version => None,
        Some(_) => Some("Your playbook changed since you last read it: run `ghostex coordinator guide --changes` now and follow it from here on.".to_string()),
        None => Some("You have not read your playbook yet: run `ghostex coordinator guide` now and follow it from here on.".to_string()),
    })
}

/// Whether coordinator `key` last read the guide it has now.
pub fn guide_read_is_current(
    db: &Connection,
    repository: &DomainRepository<'_>,
    key: &SessionKey,
) -> Result<bool, DomainStateError> {
    Ok(playbook_status_notice(db, repository, key)?.is_none())
}

/// Everything after the shipped playbook body in a composed guide: reply format, optional Grok Bot
/// note, and `## The user's overrides` (`role.rs` `coordinator_guide_for`).
fn guide_non_shipped_suffix(guide: &str) -> Option<&str> {
    guide.find("\n\nReply format:").map(|index| &guide[index..])
}

/// Records coordinator `key` as having read the guide it has now, when only the shipped playbook
/// changed since its last read: either there are no overrides/section overrides, or the guide's
/// non-shipped suffix (reply format + user overrides) is identical to the coordinator's last-read
/// guide text. Then everything that changed came with the Coordinator minor update note just
/// delivered (`version_upgrades.rs`), so no redundant "playbook changed" notice fires next.
/// Answers whether it recorded the read.
///
/// CDXC:Coordinators 2026-12-07 WHY:
/// The guide's version is a digest of the whole text, overrides and the reply format included, so a shipped change and a change of the user's own overrides look the same to it.
/// CDXC:Coordinators 2026-12-09 WHY:
/// W187: users who keep static global overrides in `coordinatorPlaybooks.overrides` previously had
/// `record_shipped_guide_read` return `false` on every version upgrade, which caused a redundant
/// "Your playbook changed" nag right after the version-upgrade note. Comparing the non-shipped
/// suffix (`\n\nReply format:` onward, which holds the reply format and `## The user's overrides`)
/// against the coordinator's last-read guide text lets static overrides advance cleanly while still
/// notifying whenever the user actually edited their overrides or Marked handovers setting.
pub fn record_shipped_guide_read(
    db: &Connection,
    repository: &DomainRepository<'_>,
    key: &SessionKey,
) -> Result<bool, DomainStateError> {
    let paths = crate::paths::get_gxserver_paths(None);
    let coord_version = super::v2_rollout::coordinator_version(db, key);
    let (guide, version, source, has_section_override) = guide_for_detailed_version(
        db,
        repository,
        &paths,
        Some(&key.0),
        coord_version,
        Some(key),
    )?;
    if source != PlaybookSource::Shipped || has_section_override {
        return Ok(false);
    }
    let has_overrides = !playbook_overrides(db)?.is_empty();
    if has_overrides {
        let reads = read_metadata(db, GUIDE_READS_METADATA_KEY)?;
        let texts = read_metadata(db, GUIDE_TEXTS_METADATA_KEY)?;
        let last_suffix = recorded(&reads, key)
            .and_then(|last_version| texts.get(last_version)?.as_str())
            .and_then(guide_non_shipped_suffix);
        let current_suffix = guide_non_shipped_suffix(&guide);
        if last_suffix.is_none() || last_suffix != current_suffix {
            return Ok(false);
        }
    }
    in_write_transaction(db, |db| record_guide_read(db, key, &version, &guide))?;
    Ok(true)
}

/// `{ version: firstSeenAt }`: when each guide version in use was first seen, so Settings >
/// Coordinators can say since when a coordinator is behind.
const GUIDE_SINCE_METADATA_KEY: &str = "coordinatorGuideSince";

/// Whether a coordinator follows the newest rules: `{ state: "current" | "changed" | "unread",
/// since? }` (`since`: when the guide it has not read yet first appeared).
///
/// CDXC:Coordinators 2026-12-08 WHY: The desktop's Settings > Coordinators no longer lists coordinators with Tell it to re-read (user: "remove this section please", superseding Q400/Q402), but `/api/readCoordinatorSettings` keeps answering `rules` and `/api/tellCoordinatorReread` keeps working because phone apps already installed still show that list.
pub fn guide_read_state(
    db: &Connection,
    repository: &DomainRepository<'_>,
    key: &SessionKey,
) -> Result<Value, DomainStateError> {
    let paths = crate::paths::get_gxserver_paths(None);
    let coord_version = super::v2_rollout::coordinator_version(db, key);
    if coord_version == super::v2_rollout::CoordinatorVersion::V1 {
        return Ok(json!({ "state": "current" }));
    }
    let (_, version, _, _) = guide_for_detailed_version(
        db,
        repository,
        &paths,
        Some(&key.0),
        coord_version,
        Some(key),
    )?;
    let reads = read_metadata(db, GUIDE_READS_METADATA_KEY)?;
    let state = match recorded(&reads, key) {
        Some(read) if read == version => return Ok(json!({ "state": "current" })),
        Some(_) => "changed",
        None => "unread",
    };
    let since = in_write_transaction(db, |db| {
        let mut since = read_metadata(db, GUIDE_SINCE_METADATA_KEY)?;
        if let Some(at) = since.get(&version).and_then(Value::as_str) {
            return Ok(at.to_string());
        }
        let at = now_iso();
        since[version.as_str()] = json!(at);
        // Only a few versions are ever in use at once; keep the newest 20.
        if let Some(map) = since.as_object_mut() {
            while map.len() > 20 {
                let oldest = map
                    .iter()
                    .min_by(|a, b| a.1.as_str().cmp(&b.1.as_str()))
                    .map(|(version, _)| version.clone());
                match oldest {
                    Some(oldest) => {
                        map.remove(&oldest);
                    }
                    None => break,
                }
            }
        }
        write_metadata(db, GUIDE_SINCE_METADATA_KEY, &since)?;
        Ok(at)
    })?;
    Ok(json!({ "state": state, "since": since }))
}

/// Whether the next message to an orchestrator carries the note to re-read its guide: its last
/// read is not this version, it was not told about this version yet, and it is not a new
/// orchestrator still on its way to its first read (its first prompt sends it there).
pub(super) fn guide_note_due(read: Option<&str>, noted: Option<&str>, version: &str) -> bool {
    if read == Some(version) || noted == Some(version) {
        return false;
    }
    !(read.is_none() && noted == Some(NEW_COORDINATOR_NOTE))
}

/// The note added under the next message to an orchestrator whose guide changed since it last
/// read it, and the guide version it is about; `None` when it is not due (see [`guide_note_due`]).
///
/// CDXC:Coordinators 2026-11-05 DECISION:
/// User approved: "After an update changes the guide, every existing coordinator is told to re-read it at its next turn, with no action from the user." The status notice alone missed two cases: an orchestrator that never ran `ghostex coordinator guide` (it predates the read record) on the shipped playbook got none, and an old playbook may never send it to `status` again. So every message that reaches an orchestrator (the user's chat box, thread reports, `ghostex agents send`, queued rows) passes the chat send (session_chat_queue_runtime/send.rs), which adds this note under it, once per guide version: the note is recorded once the message is delivered, and reading the guide records the read, so neither repeats it. Idle orchestrators are not woken for it. A never-read orchestrator counts as changed on the shipped playbook too; one created since then is marked `new` at creation (`mark_new_coordinator`), because its first prompt already sends it to the guide.
pub fn playbook_update_note(
    db: &Connection,
    repository: &DomainRepository<'_>,
    key: &SessionKey,
) -> Result<Option<(String, String)>, DomainStateError> {
    if super::records::read_coordinator(db, &key.0, &key.1)?.is_none() {
        return Ok(None);
    }
    let paths = crate::paths::get_gxserver_paths(None);
    let coord_version = super::v2_rollout::coordinator_version(db, key);
    // CDXC:Coordinators 2026-12-16 DECISION (version_upgrades.rs): Coordinator v1 is deprecated
    // and frozen: never append playbook-changed reminders onto v1 sessions.
    if coord_version == super::v2_rollout::CoordinatorVersion::V1 {
        return Ok(None);
    }
    let (_, version, source, has_section_override) = guide_for_detailed_version(
        db,
        repository,
        &paths,
        Some(&key.0),
        coord_version,
        Some(key),
    )?;
    let reads = read_metadata(db, GUIDE_READS_METADATA_KEY)?;
    let notes = read_metadata(db, GUIDE_NOTES_METADATA_KEY)?;
    if !guide_note_due(recorded(&reads, key), recorded(&notes, key), &version) {
        return Ok(None);
    }
    // Written in the chat core, which recognises the note under the turn the agent records
    // (packages/gx-chat-core/src/session/appended_notes.rs), so the user's message shows once.
    use ghostex_gx_chat_core::session::appended_notes::{
        PLAYBOOK_CHANGED_BY_UPDATE_NOTE, PLAYBOOK_CHANGED_NOTE,
    };
    // Ghostex's own playbook with no overrides can only have changed with an update.
    let note = match source {
        PlaybookSource::Shipped if !has_section_override && playbook_overrides(db)?.is_empty() => {
            PLAYBOOK_CHANGED_BY_UPDATE_NOTE
        }
        _ => PLAYBOOK_CHANGED_NOTE,
    };
    Ok(Some((note.to_string(), version)))
}

/// Records that an orchestrator was told about guide `version`, so later messages go without it.
pub fn record_playbook_update_note(
    db: &Connection,
    key: &SessionKey,
    version: &str,
) -> Result<(), DomainStateError> {
    in_write_transaction(db, |db| {
        let mut notes = read_metadata(db, GUIDE_NOTES_METADATA_KEY)?;
        notes[guide_read_key(key)] = json!(version);
        write_metadata(db, GUIDE_NOTES_METADATA_KEY, &notes)
    })
}

/// Marks a just-created orchestrator, whose first prompt sends it to the guide, so its messages
/// before that first read carry no note.
pub fn mark_new_coordinator(db: &Connection, key: &SessionKey) -> Result<(), DomainStateError> {
    in_write_transaction(db, |db| {
        let reads = read_metadata(db, GUIDE_READS_METADATA_KEY)?;
        let notes = read_metadata(db, GUIDE_NOTES_METADATA_KEY)?;
        if recorded(&reads, key).is_some() || recorded(&notes, key).is_some() {
            return Ok(());
        }
        record_playbook_update_note(db, key, NEW_COORDINATOR_NOTE)
    })
}

/// Runs `work` in one `BEGIN IMMEDIATE` transaction, or inside the transaction `db` is already in.
///
/// CDXC:Coordinators 2026-11-11 WHY:
/// The guide records (`coordinatorGuideReads`, `coordinatorGuideNotes`, `coordinatorGuideTexts`) are each one JSON object for every coordinator, read, changed and written back whole, and gxserver serves requests on several SQLite connections at once. Two coordinators reading their guide together each wrote back the object they had read, so the later write dropped the other's last read: it was then told it had never read its playbook, or got the full guide instead of its changes. Every read-and-write of these records takes the write lock first, so the second one reads what the first wrote.
pub(crate) fn in_write_transaction<T>(
    db: &Connection,
    work: impl FnOnce(&Connection) -> Result<T, DomainStateError>,
) -> Result<T, DomainStateError> {
    if !db.is_autocommit() {
        return work(db);
    }
    // Release any fair-busy turn even when `BEGIN IMMEDIATE` commits or rolls back with 0 modified
    // rows (SQLite skips commit/rollback hooks on empty transactions, which would otherwise stall
    // queued writers for 500 ms `HOLDER_GONE`). Declared before `transaction` so the transaction
    // commits/rolls back before the turn is released.
    struct ReleaseFairBusyOnDrop;
    impl Drop for ReleaseFairBusyOnDrop {
        fn drop(&mut self) {
            crate::storage::release_fair_busy_turn();
        }
    }
    let _release_fair_busy = ReleaseFairBusyOnDrop;
    let transaction =
        rusqlite::Transaction::new_unchecked(db, rusqlite::TransactionBehavior::Immediate)
            .map_err(sql_error)?;
    let value = work(&transaction)?;
    transaction.commit().map_err(sql_error)?;
    Ok(value)
}

/// Moves a coordinator's guide records (its last read and the last note it was told about) from
/// session `from` to session `to`, replacing any stale record at `to`: a restored coordinator, a
/// moved coordinator and a Chief of Staff's new chat keep their place, and the old key stops
/// holding a guide text.
pub fn carry_guide_records(
    db: &Connection,
    from: &SessionKey,
    to: &SessionKey,
) -> Result<(), DomainStateError> {
    if from == to {
        return Ok(());
    }
    in_write_transaction(db, |db| {
        super::control::carry(db, from, to)?;
        let from_k = guide_read_key(from);
        let to_k = guide_read_key(to);
        for metadata_key in [GUIDE_READS_METADATA_KEY, GUIDE_NOTES_METADATA_KEY] {
            let mut records = read_metadata(db, metadata_key)?;
            let Some(records_map) = records.as_object_mut() else {
                continue;
            };
            let removed_to = records_map.remove(&to_k).is_some();
            let moved = if let Some(value) = records_map.remove(&from_k) {
                records_map.insert(to_k.clone(), value);
                true
            } else {
                false
            };
            if moved || removed_to {
                write_metadata(db, metadata_key, &records)?;
            }
        }
        Ok(())
    })
}

/// The `projectId:sessionId` keys of every coordinator this computer has.
fn coordinator_keys(
    db: &Connection,
) -> Result<std::collections::HashSet<String>, DomainStateError> {
    let mut statement = db
        .prepare("SELECT projectId, sessionId FROM coordinators")
        .map_err(sql_error)?;
    let rows = statement
        .query_map([], |row| {
            Ok(format!(
                "{}:{}",
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?
            ))
        })
        .map_err(sql_error)?;
    rows.collect::<Result<_, _>>().map_err(sql_error)
}

/// What `guide --changes` prints for orchestrator `key` instead of the full `guide`: only what
/// changed since its last read, or a line saying nothing did. `None` when it has to read the
/// whole guide: it never read one, the text it read was not kept (read before `--changes`
/// existed), or most of the guide changed.
pub(super) fn changes_since_last_read(
    db: &Connection,
    key: &SessionKey,
    guide: &str,
) -> Result<Option<String>, DomainStateError> {
    let reads = read_metadata(db, GUIDE_READS_METADATA_KEY)?;
    let texts = read_metadata(db, GUIDE_TEXTS_METADATA_KEY)?;
    let Some(last) = recorded(&reads, key).and_then(|version| texts.get(version)?.as_str()) else {
        return Ok(None);
    };
    Ok(match super::guide_changes::guide_changes(last, guide) {
        super::guide_changes::GuideChanges::Unchanged => Some(
            "Your playbook has not changed since you last read it: keep following it.\n"
                .to_string(),
        ),
        super::guide_changes::GuideChanges::Changed(text) => Some(text),
        super::guide_changes::GuideChanges::MostlyNew => None,
    })
}

/// Records that orchestrator `key` read guide `version`, keeps that version's text for its next
/// `--changes`, drops the records of sessions that are no longer coordinators, and drops the
/// texts no coordinator's last read names any more. Runs inside the caller's write transaction.
pub(super) fn record_guide_read(
    db: &Connection,
    key: &SessionKey,
    version: &str,
    guide: &str,
) -> Result<(), DomainStateError> {
    let coordinators = coordinator_keys(db)?;
    let mut reads = read_metadata(db, GUIDE_READS_METADATA_KEY)?;
    reads[guide_read_key(key)] = json!(version);
    if let Some(reads) = reads.as_object_mut() {
        reads.retain(|key, _| coordinators.contains(key));
    }
    write_metadata(db, GUIDE_READS_METADATA_KEY, &reads)?;
    let mut notes = read_metadata(db, GUIDE_NOTES_METADATA_KEY)?;
    if let Some(notes_map) = notes.as_object_mut() {
        let before = notes_map.len();
        notes_map.retain(|key, _| coordinators.contains(key));
        if notes_map.len() != before {
            write_metadata(db, GUIDE_NOTES_METADATA_KEY, &notes)?;
        }
    }
    let mut texts = read_metadata(db, GUIDE_TEXTS_METADATA_KEY)?;
    texts[version] = json!(guide);
    let read_versions: std::collections::HashSet<&str> = reads
        .as_object()
        .into_iter()
        .flat_map(|reads| reads.values().filter_map(Value::as_str))
        .collect();
    if let Some(texts) = texts.as_object_mut() {
        texts.retain(|version, _| read_versions.contains(version.as_str()));
    }
    write_metadata(db, GUIDE_TEXTS_METADATA_KEY, &texts)
}

/// The rules a coordinator is shown under its first message after a compaction.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::coordinators) struct RulesShown {
    pub note: String,
    pub(super) version: String,
    pub(super) guide: String,
}

/// The guide and the memory notes as they stand now, for the message that follows a compaction;
/// `None` for Coordinator v1, which is frozen, or when they can't be read.
///
/// CDXC:Coordinators 2026-12-24 DECISION:
/// User (Q2585 "Yes, automatic"), asked whether a long chat keeps following old rules: after every compaction Ghostex shows the coordinator its current rules and memory notes instead of asking it to read them. In 30 of one coordinator's 44 compactions it had sent `ghostex coordinator guide` to /dev/null, which counted as read, and a rule its own summary had dropped was broken 26 times out of 27 until the guide was shown again. No setting, no button and no fresh chat ("so no need to start new chat yea?").
/// SEE-ALSO: server/src/acp/claude_session_start_hook.rs (what a compaction is told to keep), server/src/coordinators/versions.rs (`upgrade_message`).
pub(in crate::coordinators) fn rules_after_compaction(
    db: &Connection,
    paths: &GxserverPaths,
    key: &SessionKey,
    session: &Value,
) -> Option<RulesShown> {
    let coord_version = super::v2_rollout::coordinator_version(db, key);
    if coord_version == super::v2_rollout::CoordinatorVersion::V1 {
        return None;
    }
    let repository = DomainRepository::new(db, session["serverId"].as_str().unwrap_or_default());
    let (guide, version, _, _) = guide_for_detailed_version(
        db,
        &repository,
        paths,
        Some(&key.0),
        coord_version,
        Some(key),
    )
    .ok()?;
    let record = super::records::read_coordinator(db, &key.0, &key.1).ok()??;
    let mut text = format!(
        "Your context was compacted. These are your current rules and memory notes. Where your summary says something else, follow these. Don't run `ghostex coordinator guide` or `status memory` again now.\n\n{}",
        guide.trim()
    );
    let instructions = record.instructions.trim();
    if !instructions.is_empty() {
        text.push_str(&format!("\n\n## Standing instructions\n\n{instructions}"));
    }
    let shared_notes = super::super::project_shared::read_shared_memory(db, &key.0);
    if !shared_notes.is_empty() {
        text.push_str("\n\n## Shared project memory\n");
        for note in &shared_notes {
            let id = if note.id.is_empty() {
                "PM"
            } else {
                note.id.as_str()
            };
            text.push_str(&format!("\n- [{id}] {}", note.text.trim()));
        }
    }
    if !record.memory.is_empty() {
        text.push_str("\n\n## Memory notes\n");
        for (index, note) in record.memory.iter().enumerate() {
            let id = if note.id.is_empty() {
                format!("M{}", index + 1)
            } else {
                note.id.clone()
            };
            text.push_str(&format!("\n- [{id}] {}", note.text.trim()));
        }
    }
    if let Some(pinned) = super::super::standing_rules::pinned_rules_block(db, key) {
        text.push_str(&format!("\n\n## Standing rules\n\n{pinned}"));
    }
    Some(RulesShown {
        // What a user or an agent wrote must not end the block it rides in.
        note: ghostex_gx_chat_core::session::appended_notes::neutralised_held_note(&text),
        version,
        guide,
    })
}

/// Records the rules shown as read, once the message that carried them is delivered.
pub(in crate::coordinators) fn record_rules_shown(
    db: &Connection,
    key: &SessionKey,
    shown: &RulesShown,
) {
    let _ = in_write_transaction(db, |db| {
        record_guide_read(db, key, &shown.version, &shown.guide)
    });
}
