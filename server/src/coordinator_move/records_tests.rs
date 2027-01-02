use super::*;
use crate::coordinators::{
    self, CoordinatorVersion, HeldDoneCard, RuleTrigger, WorkItem, WorkThread,
};

fn database() -> Connection {
    let mut db = Connection::open_in_memory().expect("db");
    crate::storage::run_gxserver_migrations(&mut db).expect("migrations");
    db
}

fn chat(id: &str) -> Key {
    ("P1".to_string(), id.to_string())
}

/// A coordinator with something in every place, written by the functions that write it for real.
fn a_whole_one(db: &Connection, key: &Key) {
    coordinators::insert_coordinator(db, &key.0, &key.1, "Ship it", "Ask first").expect("row");
    let mut item = WorkItem {
        title: "The door".into(),
        status: "moving".into(),
        threads: vec![
            WorkThread {
                server_id: String::new(),
                project_id: "P1".into(),
                session_id: "G5".into(),
            },
            WorkThread {
                server_id: "S2".into(),
                project_id: "P7".into(),
                session_id: "G6".into(),
            },
        ],
        ..WorkItem::default()
    };
    coordinators::insert_new_work_item(db, key, &mut item).expect("item");
    for (sql, what) in [
        (
            "INSERT INTO coordinator_work_archive (coordinatorProjectId, coordinatorSessionId, \
             itemNumber, title, createdAt, finishedAt) VALUES (?1, ?2, 40, 'Old', '', '')",
            "archive",
        ),
        (
            "INSERT INTO coordinator_user_requests (coordinatorProjectId, coordinatorSessionId, \
             requestNumber, text, createdAt) VALUES (?1, ?2, 1, 'Please', '')",
            "request",
        ),
        (
            "INSERT INTO coordinator_board_items (coordinatorProjectId, coordinatorSessionId, \
             itemNumber, boardGroup, threadProjectId, threadSessionId, createdAt, updatedAt) \
             VALUES (?1, ?2, 3, 'later', 'P1', 'G5', '', '')",
            "board item",
        ),
        (
            "INSERT INTO coordinator_coming_pages (coordinatorProjectId, coordinatorSessionId, \
             builderProjectId, builderSessionId, title, askedAt) \
             VALUES (?1, ?2, 'P1', 'G5', 'A page', '')",
            "coming page",
        ),
        (
            "INSERT INTO session_secret_lines (projectId, sessionId, lineId, label, outcome, atMs) \
             VALUES (?1, ?2, 'L1', 'A key', 'given', 5)",
            "secret line",
        ),
        (
            "INSERT INTO session_inbox_deliveries (projectId, sessionId, deliveryId, place, kind, title, threadRef, atMs) \
             VALUES (?1, ?2, 'S1', 'finished', 'result', 'It is live', 'P1:G5', 5)",
            "delivery",
        ),
    ] {
        db.execute(sql, params![key.0, key.1]).expect(what);
    }
    coordinators::raise_work_number_floor(db, key, 77).expect("floor");
    coordinators::record_memory_high_water(db, key, 9);
    coordinators::upsert_item_outcome(db, key, 1, None, Some("main"), Some("it is in"));
    coordinators::add_standing_rule(db, key, RuleTrigger::default(), "Push at night", true)
        .expect("rule");
    coordinators::record_coordinator_digest(db, key, "A page was answered");
    coordinators::hold_done_card(
        db,
        key,
        HeldDoneCard {
            item: 1,
            ..HeldDoneCard::default()
        },
    );
    coordinators::stamp_coordinator(db, key, CoordinatorVersion::V2).expect("version");
    // Written through many layers for real; the shape is what counts here.
    for (row, value) in [
        (
            format!("coordinatorControl/v1/{}/{}", key.0, key.1),
            json!({ "config": { "mode": "ghostex" }, "firstRequest": "" }),
        ),
        (
            format!("coordinatorControl/v1/{}/{}/changes", key.0, key.1),
            json!({ "changes": [] }),
        ),
        (
            format!("coordinatorStepLines/pending/v1/{}/{}", key.0, key.1),
            json!({ "rows": [{ "kind": "result", "of": "W1", "title": "The door", "text": "It is green.", "at": 9 }] }),
        ),
        (
            format!("coordinatorStepLines/shown/v1/{}/{}", key.0, key.1),
            json!({ "lines": [{ "at": 5, "text": "**The wall:** done.", "of": [["W2", 4]] }] }),
        ),
        (
            format!("coordinatorUnlinkedPages:{}:{}", key.0, key.1),
            json!([]),
        ),
        (
            format!("coordinatorAfterApprovalWaiting/v1/{}/{}", key.0, key.1),
            json!({ "cards": [{
                "tag": "Q1", "coordinator": key,
                "waiting": [
                    { "key": format!("{}:{}:Q5", key.0, key.1), "reference": "Q5", "title": "Door" },
                    { "key": "P1:G77:Q5", "reference": "Q5", "title": "Its worker's" },
                ],
            }] }),
        ),
        (
            format!("coordinatorLeftOverPoints:{}:{}", key.0, key.1),
            json!([]),
        ),
        (
            format!("coordinatorAllDoneOwed/{}/{}", key.0, key.1),
            json!({ "owed": true }),
        ),
        (
            format!("coordinatorStuckTold/{}/{}", key.0, key.1),
            json!({ "workers": [["", "P1", "G5"], ["S2", "P7", "G6"], ["S3", "P8", "G7"]] }),
        ),
        (
            "sessionWorkTopics".to_string(),
            json!({ format!("{}:{}", key.0, key.1): { "text": "Doors" }, "P1:G5": { "text": "x" } }),
        ),
        (
            "coordinatorFirstReplyLines".to_string(),
            json!({ format!("{}:{}", key.0, key.1): "then" }),
        ),
    ] {
        // The last two are rows that all chats share.
        let mut all = coordinators::read_metadata(db, &row).expect("metadata");
        let all_of_them = all.as_object_mut().expect("entries");
        match value {
            Value::Object(entries) => all_of_them.extend(entries),
            list => all = list,
        }
        write_metadata(db, &row, &all.to_string()).expect("metadata");
    }
}

fn sealed(records: &Records) -> Vec<u8> {
    let mut seal = <sha2::Sha256 as sha2::Digest>::new();
    records.seal(&mut seal);
    sha2::Digest::finalize(seal).to_vec()
}

#[test]
fn a_coordinator_is_the_same_on_the_other_computer() {
    let (old, new) = (database(), database());
    a_whole_one(&old, &chat("G1"));
    // Somebody else's, there and here.
    a_whole_one(&old, &chat("G2"));
    coordinators::stamp_coordinator(&new, &chat("G3"), CoordinatorVersion::V1).expect("version");

    let records = Records::read(&old, &chat("G1")).expect("read");
    for table in &TABLES {
        assert_eq!(records.rows[table.name].len(), 1, "{}", table.name);
    }
    for own in &OWN {
        assert!(records.own.contains_key(&own.name()), "{}", own.name());
    }
    for own in &ALERTS {
        assert!(records.alerts.contains_key(&own.name()), "{}", own.name());
    }
    // Nobody silenced it.
    assert_eq!(records.shared.len(), SHARED.len() - 1);

    // As it goes over the wire, into a chat that has a coordinator's row already.
    let sent: Records =
        serde_json::from_str(&json!(records).to_string()).expect("the same after the way");
    let key = ("P9".to_string(), "G9".to_string());
    coordinators::insert_coordinator(&new, &key.0, &key.1, "", "").expect("row");
    sent.write(&new, &key).expect("written");
    let there = Records::read(&new, &key).expect("read");
    assert_eq!(there, records);
    assert_eq!(there.counts(), records.counts());
    assert_eq!(sealed(&there), sealed(&records));

    // Read by those who read it for real.
    let coordinator = coordinators::read_coordinator(&new, &key.0, &key.1)
        .expect("read")
        .expect("there");
    assert_eq!(coordinator.goal, "Ship it");
    assert_eq!(
        coordinators::coordinator_version(&new, &key),
        CoordinatorVersion::V2
    );
    assert_eq!(
        coordinators::coordinator_version(&new, &chat("G3")),
        CoordinatorVersion::V1
    );
    assert_eq!(
        coordinators::untold_coordinator_digest(&new, &key),
        ["A page was answered"]
    );
    let mut next = WorkItem::default();
    let number = coordinators::insert_new_work_item(&new, &key, &mut next).expect("item");
    assert_eq!(number, 78);

    // Twice is the same as once, and the old one still has everything.
    sent.write(&new, &key).expect("written again");
    assert_eq!(Records::read(&new, &key).expect("read"), records);
    assert_eq!(Records::read(&old, &chat("G1")).expect("read"), records);
}

#[test]
fn a_line_that_waits_is_written_where_its_coordinator_went() {
    let (old, new) = (database(), database());
    let (here, there) = (chat("G1"), ("P9".to_string(), "G9".to_string()));
    let has_it = |db: &Connection, key: &Key| {
        let lines = own("coordinatorStepLines/shown/v1/", '/').key(key);
        let lines = metadata(db, &lines).expect("lines").unwrap_or_default();
        lines.contains("**The door:** It is green.")
    };
    a_whole_one(&old, &here);
    old.execute(
        "INSERT INTO coordinator_moves (moveId, side, state, projectId, sessionId, createdAt, \
         updatedAt) VALUES ('M1', 'old', 'packed', ?1, ?2, '', '')",
        params![here.0, here.1],
    )
    .expect("a move");

    // On its way it stays as it was packed, or the old computer wouldn't let it go.
    let packed = Records::read(&old, &here).expect("read");
    coordinators::write_due_lines(&old, |_| false);
    assert_eq!(Records::read(&old, &here).expect("read"), packed);

    coordinators::insert_coordinator(&new, &there.0, &there.1, "", "").expect("row");
    packed.write(&new, &there).expect("written");
    coordinators::write_due_lines(&new, |_| false);
    assert!(
        has_it(&new, &there),
        "it waited for a chat that isn't there"
    );
    let waiting = own("coordinatorStepLines/pending/v1/", '/').key(&there);
    assert_eq!(metadata(&new, &waiting).expect("waiting"), None);

    // Taken back, it goes on here.
    assert!(!has_it(&old, &here));
    old.execute("UPDATE coordinator_moves SET state = 'takenBack'", [])
        .expect("taken back");
    coordinators::write_due_lines(&old, |_| false);
    assert!(has_it(&old, &here));
}

#[test]
fn every_table_that_names_a_coordinator_goes_along_or_says_why_not() {
    let db = database();
    let mut statement = db
        .prepare(
            "SELECT DISTINCT tables.name FROM sqlite_master AS tables, \
             pragma_table_info(tables.name) AS columns WHERE tables.type = 'table' \
             AND (columns.name IN ('coordinatorSessionId', 'leadSessionId', 'openerSessionId') \
             OR (columns.name = 'targetSessionId' AND tables.name LIKE 'role_%') \
             OR tables.name = 'coordinators')",
        )
        .expect("tables");
    let names: Vec<String> = statement
        .query_map([], |row| row.get(0))
        .expect("names")
        .collect::<rusqlite::Result<_>>()
        .expect("names");
    assert!(names.len() >= TABLES.len());
    for name in names {
        assert!(
            TABLES.iter().any(|table| table.name == name)
                || NOT_AS_THEY_ARE.iter().any(|(table, _)| *table == name),
            "{name} names a coordinator. Does it go along when one moves to another computer? \
             Add it to TABLES or NOT_AS_THEY_ARE."
        );
    }
}

#[test]
fn a_clock_is_no_change_and_a_new_note_is_one() {
    let db = database();
    let key = chat("G1");
    a_whole_one(&db, &key);
    let before = sealed(&Records::read(&db, &key).expect("read"));
    db.execute(
        "UPDATE coordinator_work_items SET userSeenAt = 'now', updatedAt = 'now'",
        [],
    )
    .expect("seen");
    db.execute("UPDATE coordinators SET updatedAt = 'now'", [])
        .expect("touched");
    db.execute(
        "DELETE FROM metadata WHERE key LIKE 'coordinatorAllDoneOwed/%'",
        [],
    )
    .expect("said");
    assert_eq!(sealed(&Records::read(&db, &key).expect("read")), before);
    coordinators::record_coordinator_digest(&db, &key, "One more");
    assert_ne!(sealed(&Records::read(&db, &key).expect("read")), before);
}

#[test]
fn workers_are_named_with_their_computer() {
    let db = database();
    let key = chat("G1");
    a_whole_one(&db, &key);
    let mut records = Records::read(&db, &key).expect("read");
    records.name_computers("S1", "S2");
    let threads: Vec<WorkThread> = serde_json::from_str(
        records.rows["coordinator_work_items"][0]["threadsJson"]
            .as_str()
            .expect("threads"),
    )
    .expect("threads");
    // The one here is on the old computer from there, the one there is at home.
    assert_eq!(threads[0].server_id, "S1");
    assert_eq!(threads[1].server_id, "");
    assert_eq!(
        records.rows["coordinator_board_items"][0]["threadServerId"],
        "S1"
    );
    assert_eq!(
        records.rows["coordinator_coming_pages"][0]["builderServerId"],
        "S1"
    );
    let sender = |records: &Records| {
        records.rows["session_inbox_deliveries"][0]["threadRef"]
            .as_str()
            .map(str::to_string)
    };
    assert_eq!(sender(&records).as_deref(), Some("S1:P1:G5"));
    // And back again.
    records.name_computers("S2", "S1");
    assert_eq!(sender(&records).as_deref(), Some("P1:G5"));
    assert_eq!(
        records.rows["coordinator_coming_pages"][0]["builderServerId"],
        Value::Null
    );
}

#[test]
fn a_worker_that_followed_is_named_here_where_it_wrote_to_the_inbox() {
    let (old, new) = (database(), database());
    let (here, there) = (chat("G1"), ("P9".to_string(), "G9".to_string()));
    a_whole_one(&old, &here);
    let mut records = Records::read(&old, &here).expect("read");
    records.name_computers("S1", "S2");
    coordinators::insert_coordinator(&new, &there.0, &there.1, "", "").expect("row");
    records.write(&new, &there).expect("written");
    let sender = || {
        Records::read(&new, &there).expect("read").rows["session_inbox_deliveries"][0]["threadRef"]
            .clone()
    };
    let worker = |id: &str| ("S1".to_string(), "P1".to_string(), id.to_string());
    let its_chat = ("P9".to_string(), "G10".to_string());
    name_worker(&new, &there, &worker("G6"), &its_chat).expect("another one");
    assert_eq!(sender(), "S1:P1:G5");
    name_worker(&new, &there, &worker("G5"), &its_chat).expect("named");
    assert_eq!(sender(), "P9:G10");
}

#[test]
fn a_pack_writes_only_what_a_coordinator_has() {
    let db = database();
    let key = chat("G1");
    let row = |name: &str, value: Value| Map::from_iter([(name.to_string(), value)]);
    for records in [
        Records {
            rows: BTreeMap::from([("projects".to_string(), vec![row("name", json!("x"))])]),
            ..Records::default()
        },
        Records {
            rows: BTreeMap::from([(
                "coordinators".to_string(),
                vec![row("goal) VALUES (1); --", json!("x"))],
            )]),
            ..Records::default()
        },
        Records {
            own: BTreeMap::from([("agents.settings.v1".to_string(), "{}".to_string())]),
            ..Records::default()
        },
        Records {
            shared: BTreeMap::from([("coordinatorPlaybooks/".to_string(), json!("x"))]),
            ..Records::default()
        },
    ] {
        let tx = db.unchecked_transaction().expect("transaction");
        let refused = records.write(&tx, &key).expect_err("refused");
        assert!(
            refused.message.starts_with("Update Ghostex"),
            "{}",
            refused.message
        );
    }
}

/// A pack from a Ghostex that keeps no such notes, and one with a note not known here: both come
/// in, and only what is known is written.
#[test]
fn a_note_about_an_alert_never_stops_a_move() {
    let db = database();
    let key = chat("G1");
    a_whole_one(&db, &key);
    let mut sent = json!(Records::read(&db, &key).expect("read"));
    sent["alerts"] = json!({ "coordinatorNotKnownHere/{}": "{}" });
    let mut without = sent.clone();
    without.as_object_mut().expect("records").remove("alerts");
    for (to, records) in [("G8", sent), ("G9", without)] {
        let records: Records = serde_json::from_value(records).expect("records");
        records.write(&db, &chat(to)).expect("written");
        let there = Records::read(&db, &chat(to)).expect("read");
        assert!(there.alerts.is_empty());
        assert_eq!(there.own.len(), OWN.len());
    }
    let unknown: i64 = db
        .query_row(
            "SELECT COUNT(*) FROM metadata WHERE key LIKE 'coordinatorNotKnownHere%'",
            [],
            |row| row.get(0),
        )
        .expect("count");
    assert_eq!(unknown, 0);
}

#[test]
fn a_rule_that_waits_for_a_yes_asks_in_the_new_chat() {
    let db = database();
    let key = chat("G1");
    a_whole_one(&db, &key);
    let name = "coordinatorStandingRules/v1/{}".to_string();
    let mut records = Records::read(&db, &key).expect("read");
    records.own.insert(
        name.clone(),
        json!({ "nextId": 1, "rules": [{ "confirmSessionId": "G1" }, { "confirmSessionId": "G4" }] })
            .to_string(),
    );
    records.name_chat(&key, &("P9".into(), "G9".into()));
    let store: Value = serde_json::from_str(&records.own[&name]).expect("rules");
    assert_eq!(store["rules"][0]["confirmSessionId"], "G9");
    assert_eq!(store["rules"][1]["confirmSessionId"], "G4");
}

#[test]
fn what_waits_for_a_yes_starts_the_rules_of_the_new_chat() {
    let db = database();
    let key = chat("G1");
    a_whole_one(&db, &key);
    let mut records = Records::read(&db, &key).expect("read");
    records.name_chat(&key, &("P9".into(), "G9".into()));
    let store = &records.own["coordinatorAfterApprovalWaiting/v1/{}"];
    let store: Value = serde_json::from_str(store).expect("cards");
    let card = &store["cards"][0];
    assert_eq!(card["coordinator"], json!(["P9", "G9"]));
    assert_eq!(card["waiting"][0]["key"], "P9:G9:Q5");
    assert_eq!(card["waiting"][1]["key"], "P1:G77:Q5");
}

/// The metadata rows a coordinator has of its own are made from texts like
/// `"coordinatorDrift:{}:{}"` and prefixes like `"coordinatorDigest"`, so the source says which
/// there are.
#[test]
fn every_metadata_row_of_a_coordinator_goes_along_or_says_why_not() {
    /// Rows, or texts that look like one, that aren't a coordinator's own.
    const OTHERS: [(&str, &str); 8] = [
        (
            "coordinatorProjectMemory/v1",
            "the project's: `take_along_shared`",
        ),
        (
            "coordinatorProjectStandingRules/v1",
            "the project's: `take_along_shared`",
        ),
        (
            "coordinatorActiveSend",
            "a message on its way: a worker's reaches it from here, a wake is made anew there",
        ),
        ("coordinatorActiveSend:cloud-run-ended", "one of those"),
        (
            "coordinatorCloudBoxStayOnNoted",
            "whether it heard a hint about this computer",
        ),
        (
            "coordinator/playbook/project",
            "a name in the settings sync",
        ),
        ("coordinator/playbook/folder", "a name in the settings sync"),
        ("coordinator", "a name in the clean-up"),
    ];
    fn texts(folder: &std::path::Path, found: &mut std::collections::BTreeSet<String>) {
        for entry in std::fs::read_dir(folder).expect("folder") {
            let path = entry.expect("entry").path();
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            if name.contains("test") || name == "coordinator_move" {
                continue;
            }
            if path.is_dir() {
                texts(&path, found);
            } else if name.ends_with(".rs") {
                let source = std::fs::read_to_string(&path).expect("source");
                for line in source.lines().map(str::trim) {
                    let is_prefix = line.starts_with("const ") && line.contains("_PREFIX");
                    for text in line.split('"').skip(1).step_by(2) {
                        let row = text.split_once('{').map(|(before, _)| before);
                        let row = row.filter(|row| row.ends_with([':', '/']));
                        let row = row.or(is_prefix.then_some(text));
                        let row = row.map(|row| row.trim_end_matches([':', '/']));
                        found.extend(
                            row.filter(|row| row.starts_with("coordinator") && !row.contains(' '))
                                .map(str::to_string),
                        );
                    }
                }
            }
        }
    }
    let mut found = std::collections::BTreeSet::new();
    // The crate's own folder, or the one below it for the crate that holds these sources.
    let package = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let source = [package.join("src"), package.join("../src")]
        .into_iter()
        .find(|folder| folder.join("coordinator_move").is_dir())
        .expect("the sources");
    texts(&source, &mut found);
    assert!(found.contains("coordinatorDrift"), "{found:?}");
    let known: Vec<&str> = OWN
        .iter()
        .chain(&ALERTS)
        .map(|own| own.before)
        .chain(OWN_LEFT.iter().chain(&OTHERS).map(|(row, _)| *row))
        .map(|row| row.trim_end_matches([':', '/']))
        .collect();
    let forgotten: Vec<_> = (found.iter())
        .filter(|row| !known.contains(&row.as_str()))
        .collect();
    assert!(
        forgotten.is_empty(),
        "add {forgotten:?} to OWN, or to OWN_LEFT with the reason"
    );
}

#[test]
fn what_the_project_shares_goes_along_as_its_own() {
    let (old, new) = (database(), database());
    let (here, there) = (chat("G1"), ("P9".to_string(), "G9".to_string()));
    a_whole_one(&old, &here);
    let notes = ["The door is green", "Mail is read at noon"].map(str::to_string);
    coordinators::save_owner_shared_memory(&old, "P1", &notes).expect("notes");
    let share = |when: RuleTrigger, text: &str, by_user: bool| {
        coordinators::add_shared_standing_rule(&old, "P1", when, text, by_user).expect("rule");
    };
    share(RuleTrigger::AfterMerge, "Tell the team", true);
    // It has this one itself, and nobody said yes to that one.
    share(RuleTrigger::default(), "Push at night", true);
    share(RuleTrigger::AfterDone, "Ring a bell", false);
    let changes = json!({ "edits": [
        { "number": 1, "pieces": [{ "part": "/sharedMemory" }] },
        { "number": 2, "pieces": [{ "part": "/memory" }, { "part": "/sharedStandingRules" }] },
    ] });
    write_metadata(
        &old,
        "coordinatorControl/v1/P1/G1/changes",
        &changes.to_string(),
    )
    .expect("changes");

    let mut records = Records::read(&old, &here).expect("read");
    records.take_along_shared(&old, &here).expect("taken along");
    let once = records.clone();
    records.take_along_shared(&old, &here).expect("again");
    assert_eq!(records, once, "twice is the same as once");
    records.write(&new, &there).expect("written");
    assert_eq!(
        Records::read(&new, &there).expect("read").counts(),
        records.counts()
    );

    let coordinator = coordinators::read_coordinator(&new, &there.0, &there.1).expect("read");
    let memory = coordinator.expect("a coordinator").memory;
    let texts: Vec<&str> = memory.iter().map(|note| note.text.as_str()).collect();
    assert_eq!(texts, ["The door is green", "Mail is read at noon"]);
    // Number 9 was given out before.
    assert_eq!(memory[0].id, "M10");
    let rules = coordinators::active_standing_rules(&new, &there);
    let texts: Vec<&str> = rules.iter().map(|rule| rule.text.as_str()).collect();
    assert_eq!(texts, ["Push at night", "Tell the team"]);
    // Undo there finds nothing that was changed for the project here.
    let changes = metadata(&new, "coordinatorControl/v1/P9/G9/changes").expect("read");
    let changes: Value = serde_json::from_str(&changes.expect("its changes")).expect("json");
    assert_eq!(
        changes,
        json!({ "edits": [{ "number": 2, "pieces": [{ "part": "/memory" }] }] })
    );
    // Nobody else there follows them.
    assert!(coordinators::read_shared_memory(&new, "P9").is_empty());
    assert!(coordinators::read_shared_standing_rules(&new, "P9").is_empty());
}

#[test]
fn a_note_the_project_there_shares_stands_once() {
    let (old, new) = (database(), database());
    let (here, there) = (chat("G1"), ("P9".to_string(), "G9".to_string()));
    a_whole_one(&old, &here);
    let notes = ["The door is green", "Mail is read at noon"].map(str::to_string);
    coordinators::save_owner_shared_memory(&old, "P1", &notes).expect("notes");
    coordinators::save_owner_shared_memory(&new, "P9", &notes[..1]).expect("notes");

    let mut records = Records::read(&old, &here).expect("read");
    records.take_along_shared(&old, &here).expect("taken along");
    records.write(&new, &there).expect("written");
    let coordinator = coordinators::read_coordinator(&new, &there.0, &there.1).expect("read");
    let memory = coordinator.expect("a coordinator").memory;
    let texts: Vec<&str> = memory.iter().map(|note| note.text.as_str()).collect();
    assert_eq!(texts, ["Mail is read at noon"]);
}

#[test]
fn what_cannot_be_read_stops_the_move() {
    let db = database();
    let key = chat("G1");
    a_whole_one(&db, &key);
    let taken = |why: &str| {
        let mut records = Records::read(&db, &key).expect("read");
        assert!(records.take_along_shared(&db, &key).is_err(), "{why}");
    };
    for row in [
        "coordinatorProjectMemory/v1/P1",
        "coordinatorProjectStandingRules/v1/P1",
    ] {
        write_metadata(&db, row, "not a list").expect("metadata");
        taken(row);
        db.execute("DELETE FROM metadata WHERE key = ?1", [row])
            .expect("gone");
    }
    db.execute("UPDATE coordinators SET memoryJson = '[{'", [])
        .expect("broken");
    taken("its own notes");
}

/// A stuck worker the user was told of is the same one after the move: one that stayed here, one of
/// the computer the coordinator went to, and one that followed it later.
#[test]
fn the_stuck_workers_the_user_was_told_of_are_the_same_after_the_move() {
    let (old, new) = (database(), database());
    a_whole_one(&old, &chat("G1"));
    let told = |db: &Connection, key: &Key| {
        let row = format!("coordinatorStuckTold/{}/{}", key.0, key.1);
        coordinators::read_metadata(db, &row).expect("read")["workers"].clone()
    };
    let mut records = Records::read(&old, &chat("G1")).expect("read");
    records.name_computers("S1", "S2");
    let key = ("P9".to_string(), "G9".to_string());
    records.write(&new, &key).expect("written");
    assert_eq!(
        told(&new, &key),
        json!([["S1", "P1", "G5"], ["", "P7", "G6"], ["S3", "P8", "G7"]])
    );
    let from = ("S1".to_string(), "P1".to_string(), "G5".to_string());
    name_worker(&new, &key, &from, &("P9".into(), "G12".into())).expect("followed");
    assert_eq!(
        told(&new, &key),
        json!([["", "P9", "G12"], ["", "P7", "G6"], ["S3", "P8", "G7"]])
    );
}
