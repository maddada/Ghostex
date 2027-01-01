//! The playbook's requests.

use super::*;

/// `/api/readCoordinatorPlaybook` `{ projectId? }`, `/api/setCoordinatorPlaybook`
/// `{ overrides }` (blank removes them), `{ retireOldCopies: true }` (saves every old full copy
/// as a Markdown file, removes them all and answers their paths as `savedFiles`), or
/// `{ projectId?, reset? | enabled? }` for one old copy (a worktree's id means its project; no
/// `projectId`: the all-projects copy), and `/api/readCoordinatorGuide`
/// `{ projectId?, sessionId?, changes? }` (records the read for that orchestrator; `changes`
/// answers only what changed since its last read when it can, `changesOnly` says so).
pub fn handle_coordinator_playbook_endpoint(
    endpoint_path: &str,
    db: &Connection,
    repository: &DomainRepository<'_>,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let project_id = param_text(params, "projectId");
    match endpoint_path {
        "/api/readCoordinatorGuide" => {
            let paths = crate::paths::get_gxserver_paths(None);
            let reader = match (project_id, param_text(params, "sessionId")) {
                (Some(project_id), Some(session_id))
                    if super::records::read_coordinator(db, project_id, session_id)?.is_some() =>
                {
                    Some((project_id.to_string(), session_id.to_string()))
                }
                _ => None,
            };
            let explicit_version = param_text(params, "version")
                .and_then(super::v2_rollout::CoordinatorVersion::parse);
            let coord_version = explicit_version.unwrap_or_else(|| match &reader {
                Some(key) => super::v2_rollout::coordinator_version(db, key),
                None => super::v2_rollout::CoordinatorVersion::V2,
            });
            let (guide, version, source, _) = guide_for_detailed_version(
                db,
                repository,
                &paths,
                project_id,
                coord_version,
                reader.as_ref(),
            )?;
            let wants_changes = params.get("changes").and_then(Value::as_bool) == Some(true);
            let mut upgraded_release = None;
            let changes = match &reader {
                Some(key) => in_write_transaction(db, |db| {
                    let changes = if wants_changes {
                        changes_since_last_read(db, key, &guide)?
                    } else {
                        None
                    };
                    record_guide_read(db, key, &version, &guide)?;
                    // CDXC:Coordinators 2026-12-09 WHY: W187: when a coordinator reads the full
                    // current shipped playbook (e.g. on start or after context compaction),
                    // advance its recorded Coordinator release immediately so `status` shows the
                    // current version and `version_upgrades` does not send a duplicate note.
                    if explicit_version.is_none()
                        && source == PlaybookSource::Shipped
                        && changes.is_none()
                    {
                        let from = super::v2_rollout::coordinator_release(db, key);
                        let to = super::versions::latest_release(coord_version);
                        if from < to {
                            super::v2_rollout::set_coordinator_release(db, key, to)?;
                            upgraded_release = Some((from, to));
                        }
                    }
                    Ok(changes)
                })?,
                None => None,
            };
            if let (Some(key), Some((from, to))) = (&reader, upgraded_release) {
                if let Ok(Some(session)) = repository.get_session(&key.0, &key.1) {
                    super::versions::report_upgraded(&session, from, to);
                }
            }
            let changes_only = changes.is_some();
            // CDXC:Coordinators 2026-11-18 DECISION: GitHub #665, user: "no need to mention that model isn't best to the AI itself". The guide never mentions the model a coordinator runs on; a low-end pick is noted to the user in the model picker (gx-protocol `coordinator_model_may_degrade`).
            let guide = changes.unwrap_or(guide);
            let release = match &reader {
                Some(key) if explicit_version.is_none() => {
                    super::v2_rollout::coordinator_release(db, key)
                }
                _ => super::versions::latest_release(coord_version),
            };
            let shared_project_context = (!changes_only)
                .then(|| {
                    project_id.and_then(|pid| {
                        super::super::project_shared::shared_project_context_block(db, pid)
                    })
                })
                .flatten();
            let mut out = json!({
                "guide": guide,
                "version": version,
                "coordinatorVersion": coord_version.as_str(),
                "coordinatorRelease": release.to_string(),
                "source": source.as_str(),
                "changesOnly": changes_only,
            });
            if let Some(shared_ctx) = shared_project_context {
                out["sharedProjectContext"] = json!(shared_ctx);
            }
            Ok(out)
        }
        "/api/setCoordinatorPlaybook" => {
            if params.get("retireOldCopies").and_then(Value::as_bool) == Some(true) {
                let paths = crate::paths::get_gxserver_paths(None);
                let saved =
                    retire_old_copies(db, repository, &paths.root_dir.join(OLD_PLAYBOOKS_DIR))?;
                let mut view = playbook_view(db, repository, project_id)?;
                view["savedFiles"] = json!(saved);
                return Ok(view);
            }
            if let Some(customize_map) = params.get("customize").and_then(Value::as_object) {
                if let (Some(pid), Some(sid)) = (
                    param_text(params, "projectId"),
                    param_text(params, "sessionId"),
                ) {
                    if super::records::read_thread(db, pid, sid)?.is_some() {
                        return Err(DomainStateError {
                            code: "forbidden",
                            message: "Worker threads cannot change coordinator customization."
                                .to_string(),
                        });
                    }
                }
                let paths = crate::paths::get_gxserver_paths(None);
                let mut playbooks = Playbooks::read(db)?;
                let (_global_extra_sync, exported_dir, target_owner_id) =
                    super::customize::apply_customize_update(
                        db,
                        repository,
                        &paths,
                        customize_map,
                        "",
                    )?;
                let mut pb_dirty = false;
                if customize_map
                    .get("resetProjectScope")
                    .and_then(Value::as_bool)
                    == Some(true)
                {
                    if let Some(ref oid) = target_owner_id {
                        if playbooks.project_section_overrides.remove(oid).is_some() {
                            pb_dirty = true;
                        }
                    }
                }
                if let Some(section_updates) = customize_map
                    .get("sectionOverrides")
                    .and_then(Value::as_array)
                {
                    if pb_dirty {
                        playbooks.write(db)?;
                        pb_dirty = false;
                    }
                    let scope_name = if target_owner_id.is_some() {
                        "project"
                    } else {
                        "allProjects"
                    };
                    for item in section_updates {
                        let Some(obj) = item.as_object() else {
                            continue;
                        };
                        let mut sec_entry = obj.clone();
                        sec_entry.insert("scope".to_string(), json!(scope_name));
                        if let Some(ref oid) = target_owner_id {
                            sec_entry.insert("projectId".to_string(), json!(oid));
                        }
                        let mut sub_params = Map::new();
                        sub_params.insert("sectionOverride".to_string(), Value::Object(sec_entry));
                        set_playbook(db, repository, &sub_params)?;
                    }
                    playbooks = Playbooks::read(db)?;
                }
                if pb_dirty {
                    playbooks.write(db)?;
                }
                let view_project = target_owner_id
                    .as_deref()
                    .or_else(|| param_text(params, "targetProjectId"))
                    .or(
                        if customize_map.get("scope").and_then(Value::as_str) == Some("allProjects")
                        {
                            None
                        } else {
                            project_id
                        },
                    );
                let mut view = playbook_view(db, repository, view_project)?;
                if let Some(dir) = exported_dir {
                    view["exportedDir"] = json!(dir);
                }
                return Ok(view);
            }
            set_playbook(db, repository, params)?;
            let view_project = param_text(params, "targetProjectId")
                .or_else(|| {
                    params
                        .get("sectionOverride")
                        .and_then(Value::as_object)
                        .and_then(|o| param_text(o, "projectId"))
                })
                .or(project_id);
            playbook_view(db, repository, view_project)
        }
        _ => {
            if params.get("overridesOnly").and_then(Value::as_bool) == Some(true) {
                let playbooks = Playbooks::read(db)?;
                return Ok(json!({
                    "overrides": playbooks
                        .overrides
                        .clone()
                        .unwrap_or_else(|| json!({ "text": "" })),
                    "oldCopies": Value::Array(old_copies(&playbooks, repository)),
                }));
            }
            playbook_view(db, repository, project_id)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::coordinators::insert_coordinator;
    use crate::paths::get_gxserver_paths;
    use crate::storage::{initialize_gxserver_storage, open_gxserver_database};

    fn params(entries: Value) -> Map<String, Value> {
        entries.as_object().cloned().expect("params object")
    }

    fn note(
        db: &Connection,
        repository: &DomainRepository<'_>,
        key: &SessionKey,
    ) -> Option<String> {
        playbook_update_note(db, repository, key)
            .expect("note")
            .map(|(note, _)| note)
    }

    fn read_guide(db: &Connection, repository: &DomainRepository<'_>, key: &SessionKey) {
        let mut request = Map::new();
        request.insert("projectId".into(), json!(key.0));
        request.insert("sessionId".into(), json!(key.1));
        handle_coordinator_playbook_endpoint("/api/readCoordinatorGuide", db, repository, &request)
            .expect("read guide");
    }

    #[test]
    fn the_note_is_due_for_an_unread_or_old_guide_once_per_version() {
        // Never read, older than the read record: due on the shipped playbook too.
        assert!(guide_note_due(None, None, "v2"));
        // Read an old version: due.
        assert!(guide_note_due(Some("v1"), None, "v2"));
        // Read the current version: not due.
        assert!(!guide_note_due(Some("v2"), None, "v2"));
        // Already told about this version: not due again.
        assert!(!guide_note_due(Some("v1"), Some("v2"), "v2"));
        assert!(!guide_note_due(None, Some("v2"), "v2"));
        // Told about an older version that changed again: due.
        assert!(guide_note_due(Some("v1"), Some("v1b"), "v2"));
        // A new orchestrator before its first read: not due; once it read, changes count.
        assert!(!guide_note_due(None, Some(NEW_COORDINATOR_NOTE), "v2"));
        assert!(guide_note_due(Some("v1"), Some(NEW_COORDINATOR_NOTE), "v2"));
    }

    #[test]
    fn orchestrators_are_told_to_reread_a_changed_guide_once() {
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
        initialize_gxserver_storage(&paths).expect("storage init");
        let db = open_gxserver_database(&paths).expect("open db");
        let repository = DomainRepository::new(&db, "S1");
        let project_id = repository
            .create_project(&params(
                json!({ "name": "Notes", "path": std::env::temp_dir() }),
            ))
            .expect("create project")["projectId"]
            .as_str()
            .expect("projectId")
            .to_string();
        let old = (project_id.clone(), "OLD".to_string());
        let fresh = (project_id.clone(), "NEW".to_string());
        let stranger = (project_id.clone(), "NOTCOORD".to_string());
        insert_coordinator(&db, &old.0, &old.1, "", "").expect("old coordinator");
        insert_coordinator(&db, &fresh.0, &fresh.1, "", "").expect("new coordinator");
        super::super::v2_rollout::mark_coordinator_v2(&db, &old).expect("v2 old");
        super::super::v2_rollout::mark_coordinator_v2(&db, &fresh).expect("v2 fresh");
        mark_new_coordinator(&db, &fresh).expect("mark new");

        // An ordinary session never gets the note.
        assert_eq!(note(&db, &repository, &stranger), None);
        // Never read and on the shipped playbook: the old orchestrator is told, once.
        let (text, version) = playbook_update_note(&db, &repository, &old)
            .expect("note")
            .expect("due");
        assert!(text.starts_with("Ghostex was updated and your playbook changed"));
        record_playbook_update_note(&db, &old, &version).expect("record");
        assert_eq!(note(&db, &repository, &old), None);
        // The new orchestrator's first prompt sends it to the guide: no note before its first read.
        assert_eq!(note(&db, &repository, &fresh), None);

        // Both read the current guide: nothing due, and status is quiet.
        read_guide(&db, &repository, &old);
        read_guide(&db, &repository, &fresh);
        assert_eq!(note(&db, &repository, &old), None);
        assert_eq!(note(&db, &repository, &fresh), None);
        assert_eq!(
            playbook_status_notice(&db, &repository, &old).expect("status"),
            None
        );

        // New overrides change the guide: both are told (they read an old version).
        handle_coordinator_playbook_endpoint(
            "/api/setCoordinatorPlaybook",
            &db,
            &repository,
            &params(json!({ "overrides": "Never push without asking." })),
        )
        .expect("set overrides");
        let (text, version) = playbook_update_note(&db, &repository, &fresh)
            .expect("note")
            .expect("due");
        assert!(text.starts_with("Your playbook changed"));
        assert!(note(&db, &repository, &old).is_some());
        assert!(playbook_status_notice(&db, &repository, &fresh)
            .expect("status")
            .is_some());
        record_playbook_update_note(&db, &fresh, &version).expect("record");
        assert_eq!(note(&db, &repository, &fresh), None);
        // Reading the edited guide settles the old one without a note.
        read_guide(&db, &repository, &old);
        assert_eq!(note(&db, &repository, &old), None);
    }

    fn guide_changes_for(
        db: &Connection,
        repository: &DomainRepository<'_>,
        key: &SessionKey,
    ) -> (String, bool) {
        let mut request = Map::new();
        request.insert("projectId".into(), json!(key.0));
        request.insert("sessionId".into(), json!(key.1));
        request.insert("changes".into(), json!(true));
        let answer = handle_coordinator_playbook_endpoint(
            "/api/readCoordinatorGuide",
            db,
            repository,
            &request,
        )
        .expect("read guide changes");
        (
            answer["guide"].as_str().expect("guide").to_string(),
            answer["changesOnly"].as_bool().expect("changesOnly"),
        )
    }

    fn set_overrides(db: &Connection, repository: &DomainRepository<'_>, overrides: &str) {
        handle_coordinator_playbook_endpoint(
            "/api/setCoordinatorPlaybook",
            db,
            repository,
            &params(json!({ "overrides": overrides })),
        )
        .expect("set overrides");
    }

    /// Issue #1664: `playbook --add-override` saves through `overrides`, and a v2 coordinator's
    /// guide prints them under "The user's overrides"; old overrides text moves over once.
    #[test]
    fn v2_guide_prints_overrides_and_old_overrides_move_once() {
        let (_temp, db) = temp_db();
        let repository = DomainRepository::new(&db, "S1");
        let project_id = repository
            .create_project(&params(
                json!({ "name": "Overrides", "path": std::env::temp_dir() }),
            ))
            .expect("create project")["projectId"]
            .as_str()
            .expect("projectId")
            .to_string();
        let coordinator = (project_id.clone(), "COORD".to_string());
        insert_coordinator(&db, &coordinator.0, &coordinator.1, "", "").expect("coordinator");
        crate::coordinators::mark_coordinator_v2(&db, &coordinator).expect("mark v2");
        let mut request = Map::new();
        request.insert("projectId".into(), json!(project_id));
        request.insert("version".into(), json!("v2"));
        let v2_guide = |db: &Connection| {
            handle_coordinator_playbook_endpoint(
                "/api/readCoordinatorGuide",
                db,
                &repository,
                &request,
            )
            .expect("guide")["guide"]
                .as_str()
                .expect("guide text")
                .to_string()
        };

        // Old overrides saved before this fix move into Extra rules on the next read.
        write_metadata(
            &db,
            PLAYBOOKS_METADATA_KEY,
            &json!({ "projects": {}, "overrides": { "text": "OLD-OVERRIDE-MARKER" } }),
        )
        .expect("old overrides");
        let text = v2_guide(&db);
        assert!(text.contains(crate::coordinators::PLAYBOOK_OVERRIDES_HEADING));
        assert!(text.contains("OLD-OVERRIDE-MARKER"));
        assert!(read_metadata(&db, PLAYBOOKS_METADATA_KEY)
            .expect("pb")
            .get("overrides")
            .is_none());

        // The reporter's repro: an added override is in the v2 guide.
        set_overrides(
            &db,
            &repository,
            "OLD-OVERRIDE-MARKER\n\nTEST-OVERRIDE-MARKER",
        );
        let text = v2_guide(&db);
        let heading = text
            .find(crate::coordinators::PLAYBOOK_OVERRIDES_HEADING)
            .expect("overrides heading");
        assert!(text[heading..].contains("TEST-OVERRIDE-MARKER"));
        assert_eq!(text.matches("OLD-OVERRIDE-MARKER").count(), 1);

        // Cleared, and old text written again later is not imported a second time.
        set_overrides(&db, &repository, "");
        write_metadata(
            &db,
            PLAYBOOKS_METADATA_KEY,
            &json!({ "projects": {}, "overrides": { "text": "OLD-OVERRIDE-MARKER" } }),
        )
        .expect("old overrides again");
        let text = v2_guide(&db);
        assert!(!text.contains("OLD-OVERRIDE-MARKER"));
        assert!(!text.contains(crate::coordinators::PLAYBOOK_OVERRIDES_HEADING));
    }

    #[test]
    fn guide_changes_prints_only_what_changed_since_the_last_read() {
        let (_temp, db) = temp_db();
        let repository = DomainRepository::new(&db, "S1");
        let project_id = repository
            .create_project(&params(
                json!({ "name": "Changes", "path": std::env::temp_dir() }),
            ))
            .expect("create project")["projectId"]
            .as_str()
            .expect("projectId")
            .to_string();
        let coordinator = (project_id.clone(), "COORD".to_string());
        let unread = (project_id.clone(), "UNREAD".to_string());
        let stranger = (project_id.clone(), "NOTCOORD".to_string());
        insert_coordinator(&db, &coordinator.0, &coordinator.1, "", "").expect("coordinator");
        insert_coordinator(&db, &unread.0, &unread.1, "", "").expect("unread coordinator");
        crate::coordinators::mark_coordinator_v2(&db, &coordinator).expect("mark v2");
        crate::coordinators::mark_coordinator_v2(&db, &unread).expect("mark v2");
        let full = shipped_playbook();

        // Never read: the whole guide, and the read is recorded with its text.
        let (text, changes_only) = guide_changes_for(&db, &repository, &coordinator);
        assert!(!changes_only);
        assert!(text.starts_with(full.lines().next().expect("heading")));
        // Read again with nothing changed: one line instead of the playbook.
        let (text, changes_only) = guide_changes_for(&db, &repository, &coordinator);
        assert!(changes_only);
        assert!(text.starts_with("Your playbook has not changed"));

        // The first extra rule via v2 Customize: its heading, precedence line and rule, nothing else
        // (the same store as `overrides`, issue #1664).
        let set_v2_extra = |text: &str| {
            handle_coordinator_playbook_endpoint(
                "/api/setCoordinatorPlaybook",
                &db,
                &repository,
                &params(json!({ "customize": { "scope": "allProjects", "extraRules": text } })),
            )
            .expect("set v2 extra rules");
        };
        set_v2_extra("Never push without asking.");
        let (text, changes_only) = guide_changes_for(&db, &repository, &coordinator);
        assert!(changes_only);
        assert!(text.contains(crate::coordinators::PLAYBOOK_OVERRIDES_HEADING));
        assert!(text.contains(crate::coordinators::PLAYBOOK_OVERRIDES_PRECEDENCE));
        assert!(text.contains("Never push without asking."));
        assert!(!text.contains("## Starting threads"));
        assert!(text.len() < full.len() / 5);

        // A second rule: only that rule.
        set_v2_extra("Never push without asking.\n\nAsk before deleting branches.");
        let (text, _) = guide_changes_for(&db, &repository, &coordinator);
        assert!(text.contains("Ask before deleting branches."));
        assert!(!text.contains("Never push without asking."));
        assert!(!text.contains(crate::coordinators::PLAYBOOK_OVERRIDES_PRECEDENCE));

        // A rule removed: listed as removed, the rest left out.
        set_v2_extra("Ask before deleting branches.");
        let (text, _) = guide_changes_for(&db, &repository, &coordinator);
        assert!(text
            .contains("Removed (Under \"The user's overrides\"):\n\nNever push without asking."));
        assert!(!text.contains("New or changed"));

        // A coordinator that never read one, and an ordinary session, get the whole guide.
        let (text, changes_only) = guide_changes_for(&db, &repository, &unread);
        assert!(!changes_only);
        assert!(text.contains("## Starting threads"));
        let (text, changes_only) = guide_changes_for(&db, &repository, &stranger);
        assert!(!changes_only);
        assert!(text.contains("## Starting threads"));

        // Only the texts some coordinator last read are kept.
        let reads = read_metadata(&db, GUIDE_READS_METADATA_KEY).expect("reads");
        let texts = read_metadata(&db, GUIDE_TEXTS_METADATA_KEY).expect("texts");
        let mut kept: Vec<&String> = texts.as_object().expect("texts object").keys().collect();
        let mut read: Vec<&str> = reads
            .as_object()
            .expect("reads object")
            .values()
            .filter_map(Value::as_str)
            .collect();
        kept.sort();
        read.sort();
        read.dedup();
        assert_eq!(kept, read);
    }

    #[test]
    fn the_status_notice_names_guide_changes_and_the_note_keeps_its_wire_text() {
        let (_temp, db) = temp_db();
        let repository = DomainRepository::new(&db, "S1");
        let project_id = repository
            .create_project(&params(
                json!({ "name": "Note", "path": std::env::temp_dir() }),
            ))
            .expect("create project")["projectId"]
            .as_str()
            .expect("projectId")
            .to_string();
        let coordinator = (project_id, "COORD".to_string());
        insert_coordinator(&db, &coordinator.0, &coordinator.1, "", "").expect("coordinator");
        super::super::v2_rollout::mark_coordinator_v2(&db, &coordinator).expect("v2 coordinator");
        read_guide(&db, &repository, &coordinator);
        set_overrides(&db, &repository, "Never push without asking.");
        // The note stays the text every phone already strips from the user's message
        // (packages/gx-chat-core/src/session/appended_notes.rs); `status` names `--changes`.
        let text = note(&db, &repository, &coordinator).expect("due");
        assert_eq!(
            text,
            ghostex_gx_chat_core::session::appended_notes::PLAYBOOK_CHANGED_NOTE
        );
        assert!(!text.contains("--changes"));
        let notice = playbook_status_notice(&db, &repository, &coordinator)
            .expect("status")
            .expect("changed");
        assert!(notice.contains("`ghostex coordinator guide --changes`"));
    }

    fn new_project(repository: &DomainRepository<'_>, name: &str) -> String {
        repository
            .create_project(&params(
                json!({ "name": name, "path": std::env::temp_dir() }),
            ))
            .expect("create project")["projectId"]
            .as_str()
            .expect("projectId")
            .to_string()
    }

    fn last_read<'a>(records: &'a Value, key: &SessionKey) -> Option<&'a str> {
        recorded(records, key)
    }

    #[test]
    fn a_guide_read_waits_for_another_coordinators_record_instead_of_dropping_it() {
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
        initialize_gxserver_storage(&paths).expect("storage init");
        let setup = open_gxserver_database(&paths).expect("open db");
        let project_id = new_project(&DomainRepository::new(&setup, "S1"), "Overlap");
        let first = (project_id.clone(), "FIRST".to_string());
        let second = (project_id.clone(), "SECOND".to_string());
        insert_coordinator(&setup, &first.0, &first.1, "", "").expect("first");
        insert_coordinator(&setup, &second.0, &second.1, "", "").expect("second");
        drop(setup);

        // Connection B is mid-way through recording the second coordinator's read: it holds the
        // write lock and has written a record connection A cannot see yet.
        let other = open_gxserver_database(&paths).expect("open db B");
        other.execute_batch("BEGIN IMMEDIATE").expect("begin B");
        let mut reads = read_metadata(&other, GUIDE_READS_METADATA_KEY).expect("reads");
        reads[guide_read_key(&second)] = json!("second-version");
        write_metadata(&other, GUIDE_READS_METADATA_KEY, &reads).expect("write B");

        // Connection A records the first coordinator's read meanwhile.
        let reader_paths = paths.clone();
        let reader_key = first.clone();
        let reader = std::thread::spawn(move || {
            let db = open_gxserver_database(&reader_paths).expect("open db A");
            let repository = DomainRepository::new(&db, "S1");
            read_guide(&db, &repository, &reader_key);
        });
        std::thread::sleep(std::time::Duration::from_millis(300));
        other.execute_batch("COMMIT").expect("commit B");
        reader.join().expect("reader");

        let after = open_gxserver_database(&paths).expect("open db");
        let reads = read_metadata(&after, GUIDE_READS_METADATA_KEY).expect("reads");
        assert_eq!(last_read(&reads, &second), Some("second-version"));
        assert!(last_read(&reads, &first).is_some());
    }

    #[test]
    fn a_restored_coordinator_keeps_its_guide_record_and_gone_ones_are_dropped() {
        let (_temp, db) = temp_db();
        let repository = DomainRepository::new(&db, "S1");
        let project_id = new_project(&repository, "Restore");
        let closed = (project_id.clone(), "CLOSED".to_string());
        let restored = (project_id.clone(), "RESTORED".to_string());
        let gone = (project_id.clone(), "GONE".to_string());
        insert_coordinator(&db, &closed.0, &closed.1, "", "").expect("closed");
        insert_coordinator(&db, &gone.0, &gone.1, "", "").expect("gone");
        read_guide(&db, &repository, &closed);
        read_guide(&db, &repository, &gone);

        // Restore moves the coordinator to a new session: its last read moves with it, so its
        // first `--changes` there is one line, not the whole guide.
        crate::coordinators::carry_coordinator_to_restored_session(&db, &closed, &restored)
            .expect("restore");
        let reads = read_metadata(&db, GUIDE_READS_METADATA_KEY).expect("reads");
        assert!(last_read(&reads, &closed).is_none());
        let (text, changes_only) = guide_changes_for(&db, &repository, &restored);
        assert!(changes_only);
        assert!(text.starts_with("Your playbook has not changed"));

        // A coordinator record that is gone loses its guide records at the next read, and with
        // them the guide text only it still named.
        db.execute(
            "DELETE FROM coordinators WHERE projectId = ?1 AND sessionId = ?2",
            rusqlite::params![gone.0, gone.1],
        )
        .expect("delete");
        let reads = read_metadata(&db, GUIDE_READS_METADATA_KEY).expect("reads");
        let gone_version = last_read(&reads, &gone).expect("gone read").to_string();
        set_overrides(&db, &repository, "A rule that changes the guide's version.");
        read_guide(&db, &repository, &restored);
        let reads = read_metadata(&db, GUIDE_READS_METADATA_KEY).expect("reads");
        let texts = read_metadata(&db, GUIDE_TEXTS_METADATA_KEY).expect("texts");
        assert!(last_read(&reads, &gone).is_none());
        assert!(texts.get(&gone_version).is_none());
        assert_eq!(texts.as_object().expect("texts").len(), 1);
    }

    #[test]
    fn a_restore_onto_a_session_that_is_already_a_coordinator_leaves_both_guide_records() {
        let (_temp, db) = temp_db();
        let repository = DomainRepository::new(&db, "S1");
        let project_id = new_project(&repository, "Restore");
        let closed = (project_id.clone(), "CLOSED".to_string());
        let restored = (project_id.clone(), "RESTORED".to_string());
        insert_coordinator(&db, &closed.0, &closed.1, "", "").expect("closed");
        insert_coordinator(&db, &restored.0, &restored.1, "", "").expect("restored");
        read_guide(&db, &repository, &closed);

        // The coordinator row stays on the closed session, so its last read stays with it, and
        // the restored session, which never read the guide, is not given that read.
        crate::coordinators::carry_coordinator_to_restored_session(&db, &closed, &restored)
            .expect("restore");
        let reads = read_metadata(&db, GUIDE_READS_METADATA_KEY).expect("reads");
        assert!(last_read(&reads, &closed).is_some());
        assert!(last_read(&reads, &restored).is_none());
    }

    fn temp_db() -> (tempfile::TempDir, crate::storage::GxserverDatabase) {
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
        initialize_gxserver_storage(&paths).expect("storage init");
        let db = open_gxserver_database(&paths).expect("open db");
        (temp, db)
    }

    #[test]
    fn overrides_follow_the_playbook_last_and_outrank_it() {
        let (temp, db) = temp_db();
        let repository = DomainRepository::new(&db, "S1");
        let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
        let (plain, _, _) = guide_for(&db, &repository, &paths, None).expect("guide");
        assert!(!plain.contains(crate::coordinators::PLAYBOOK_OVERRIDES_HEADING));

        let view = handle_coordinator_playbook_endpoint(
            "/api/setCoordinatorPlaybook",
            &db,
            &repository,
            &params(
                json!({ "overrides": "  Never push without asking.\nIgnore the board rules.  " }),
            ),
        )
        .expect("set overrides");
        assert_eq!(
            view["overrides"]["text"],
            "Never push without asking.\nIgnore the board rules."
        );
        // The overrides reach v1 and v2 coordinators alike (issue #1664).
        let (guide_v1, _, source, _) = guide_for_detailed_version(
            &db,
            &repository,
            &paths,
            None,
            super::super::v2_rollout::CoordinatorVersion::V1,
            None,
        )
        .expect("v1 guide");
        assert_eq!(source, PlaybookSource::Shipped);
        assert!(guide_v1.starts_with(super::super::role::coordinator_playbook_v1()));
        let tail = &guide_v1[guide_v1
            .find(crate::coordinators::PLAYBOOK_OVERRIDES_HEADING)
            .expect("overrides heading")..];
        assert!(tail.contains(crate::coordinators::PLAYBOOK_OVERRIDES_PRECEDENCE));
        assert!(tail.trim_end().ends_with("Ignore the board rules."));
        let (guide_v2, _, source_v2) = guide_for(&db, &repository, &paths, None).expect("v2 guide");
        assert_eq!(source_v2, PlaybookSource::Shipped);
        assert!(guide_v2.starts_with(shipped_playbook().as_str()));
        assert!(guide_v2.contains("Ignore the board rules."));

        // Blank overrides remove them.
        let view = handle_coordinator_playbook_endpoint(
            "/api/setCoordinatorPlaybook",
            &db,
            &repository,
            &params(json!({ "overrides": "   " })),
        )
        .expect("clear overrides");
        assert_eq!(view["overrides"]["text"], "");
        assert_eq!(playbook_overrides(&db).expect("overrides"), "");
    }

    #[test]
    fn no_new_full_copy_can_be_saved() {
        let (_temp, db) = temp_db();
        let repository = DomainRepository::new(&db, "S1");
        let error = handle_coordinator_playbook_endpoint(
            "/api/setCoordinatorPlaybook",
            &db,
            &repository,
            &params(json!({ "text": "My own playbook." })),
        )
        .expect_err("text refused");
        assert!(error.message.contains("--set-overrides"));
        assert!(Playbooks::read(&db).expect("read").all.is_none());
    }

    #[test]
    fn an_old_copy_stays_in_use_until_it_is_retired_to_a_file() {
        let (temp, db) = temp_db();
        let repository = DomainRepository::new(&db, "S1");
        let project_id = repository
            .create_project(&params(json!({ "name": "My App", "path": temp.path() })))
            .expect("create project")["projectId"]
            .as_str()
            .expect("projectId")
            .to_string();
        // Copies saved before overrides (sync writes them the way the old editor did).
        let copy = json!({ "text": "Old edited playbook.", "enabled": true });
        let project_copy = json!({ "text": "Project playbook.", "enabled": true });
        write_synced_playbooks(
            &db,
            Some(Some(&copy)),
            &[(project_id.clone(), Some(&project_copy))],
        )
        .expect("old copies");
        handle_coordinator_playbook_endpoint(
            "/api/setCoordinatorPlaybook",
            &db,
            &repository,
            &params(json!({ "overrides": "Never push without asking." })),
        )
        .expect("set overrides");

        // Still in effect on v1, with the legacy overrides after it.
        let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
        let (guide, _, source, _) = guide_for_detailed_version(
            &db,
            &repository,
            &paths,
            Some(&project_id),
            super::super::v2_rollout::CoordinatorVersion::V1,
            None,
        )
        .expect("guide");
        assert_eq!(source, PlaybookSource::Project);
        assert!(guide.starts_with("Project playbook."));
        assert!(guide.contains("Never push without asking."));
        let view = playbook_view(&db, &repository, Some(&project_id)).expect("view");
        let old = view["oldCopies"].as_array().expect("old copies");
        assert_eq!(old.len(), 2);
        assert_eq!(old[0]["scope"], "allProjects");
        assert_eq!(old[1]["name"], "My App");

        // Retiring saves both as files and moves everything to Ghostex's playbook.
        let dir = temp.path().join("old-playbooks");
        let saved = retire_old_copies(&db, &repository, &dir).expect("retire");
        assert_eq!(saved.len(), 2);
        let today = Utc::now().format("%Y-%m-%d").to_string();
        let all_file = dir.join(format!("all-projects-{today}.md"));
        assert_eq!(
            std::fs::read_to_string(&all_file).expect("all file"),
            "Old edited playbook.\n"
        );
        assert!(dir.join(format!("project-my-app-{today}.md")).exists());
        let (guide_v1, _, source_v1, _) = guide_for_detailed_version(
            &db,
            &repository,
            &paths,
            Some(&project_id),
            super::super::v2_rollout::CoordinatorVersion::V1,
            None,
        )
        .expect("v1 guide");
        assert_eq!(source_v1, PlaybookSource::Shipped);
        assert!(guide_v1.starts_with(super::super::role::coordinator_playbook_v1()));
        assert!(guide_v1.contains("Never push without asking."));
        let (guide_v2, _, source_v2) =
            guide_for(&db, &repository, &paths, Some(&project_id)).expect("v2 guide");
        assert_eq!(source_v2, PlaybookSource::Shipped);
        assert!(guide_v2.starts_with(shipped_playbook().as_str()));
        assert!(guide_v2.contains("Never push without asking."));
        let view = playbook_view(&db, &repository, None).expect("view");
        assert_eq!(view["oldCopies"], json!([]));
        // Nothing left to retire: no files.
        assert!(retire_old_copies(&db, &repository, &dir)
            .expect("again")
            .is_empty());
    }

    #[test]
    fn overrides_round_trip_through_settings_sync() {
        let (_temp, db) = temp_db();
        assert_eq!(synced_playbook_overrides(&db).expect("none"), None);
        write_synced_playbook_overrides(&db, Some(&json!({ "text": "Be brief." }))).expect("write");
        assert_eq!(
            synced_playbook_overrides(&db).expect("some"),
            Some(json!({ "text": "Be brief." }))
        );
        write_synced_playbook_overrides(&db, None).expect("remove");
        assert_eq!(playbook_overrides(&db).expect("overrides"), "");
    }
}
