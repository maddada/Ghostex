use super::{discover, discover_before_listing, read_zcode_conversations};
use crate::{
    domain::DomainRepository,
    paths::get_gxserver_paths,
    presentation::list_previous_sessions,
    storage::{initialize_gxserver_storage, open_gxserver_database},
};
use rusqlite::Connection;
use serde_json::{json, Map, Value};
use std::{fs, path::Path};

/// ZCode's CLI store with one interactive conversation in `cwd`, closed the way a ZCode that quits
/// cleanly leaves it: WAL mode, with no `-wal` or `-shm` file beside it.
fn write_closed_zcode_store(zcode_home: &Path, cwd: &Path) -> std::path::PathBuf {
    let db_path = zcode_home.join("cli").join("db").join("db.sqlite");
    fs::create_dir_all(db_path.parent().unwrap()).unwrap();
    let store = Connection::open(&db_path).unwrap();
    store
        .execute_batch(
            "PRAGMA journal_mode = WAL; \
             CREATE TABLE session (id TEXT PRIMARY KEY, directory TEXT NOT NULL, title TEXT, \
             time_updated INTEGER NOT NULL, task_type TEXT, parent_id TEXT, time_archived INTEGER);",
        )
        .unwrap();
    store
        .execute(
            "INSERT INTO session (id, directory, title, time_updated, task_type) \
             VALUES ('sess_one', ?1, 'Fix the build', 1793297367000, 'interactive')",
            [cwd.to_str().unwrap()],
        )
        .unwrap();
    store
        .execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
        .unwrap();
    drop(store);
    for suffix in ["-wal", "-shm"] {
        let _ = fs::remove_file(format!("{}{suffix}", db_path.display()));
    }
    db_path
}

#[test]
fn a_cleanly_closed_zcode_store_is_read_without_changing_it() {
    let temp = tempfile::tempdir().unwrap();
    let work = temp.path().join("work");
    fs::create_dir_all(&work).unwrap();
    let zcode_home = temp.path().join(".zcode");
    let db_path = write_closed_zcode_store(&zcode_home, &work);
    let before = fs::read(&db_path).unwrap();

    let conversations = read_zcode_conversations(&zcode_home).expect("the store reads");

    assert_eq!(conversations.len(), 1);
    assert_eq!(conversations[0].id, "sess_one");
    assert_eq!(conversations[0].title, "Fix the build");
    assert_eq!(fs::read(&db_path).unwrap(), before);
}

#[test]
fn the_closed_list_answers_when_an_outside_store_cannot_be_read() {
    let temp = tempfile::tempdir().unwrap();
    let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
    initialize_gxserver_storage(&paths).unwrap();
    let db = open_gxserver_database(&paths).unwrap();
    let work = temp.path().join("work");
    fs::create_dir_all(&work).unwrap();
    let repository = DomainRepository::new(&db, "S7k");
    let project = repository
        .create_project(
            json!({ "name": "Ghostex", "path": work })
                .as_object()
                .unwrap(),
        )
        .unwrap();
    let session = repository
        .create_session(
            json!({
                "agentId": "codex",
                "kind": "agent",
                "lifecycleState": "stopped",
                "projectId": project["projectId"],
                "providerState": {
                    "lifecycleState": "missing",
                    "probedAt": "2026-10-29T12:00:00.000Z",
                    "provider": "zmx",
                },
                "runtimeSettings": { "titleSource": "terminal-auto" },
                "title": "Closed today",
            })
            .as_object()
            .unwrap(),
            false,
        )
        .unwrap();
    let zcode_db = temp.path().join(".zcode").join("cli").join("db");
    fs::create_dir_all(&zcode_db).unwrap();
    fs::write(zcode_db.join("db.sqlite"), "not a database").unwrap();
    assert!(discover(&db, "S7k", &paths, true).is_err());

    // What `/api/listPreviousSessions` runs.
    discover_before_listing(&db, "S7k", &paths, true);
    let mut params = Map::new();
    params.insert("projectId".to_string(), project["projectId"].clone());
    let result = list_previous_sessions(&db, "S7k", &params).unwrap();

    let results = result["results"].as_array().unwrap();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0]["sessionId"], session["sessionId"]);
    assert_eq!(result["projects"][0]["projectId"], project["projectId"]);
    assert_eq!(result["projects"][0]["name"], Value::from("Ghostex"));
}

#[test]
fn scan_cache_uses_dedicated_cache_db_with_incremental_vacuum_and_prunes_deleted_files() {
    use super::scan_cache::{clear_legacy_state_db_scan_cache, ScanCache};

    let temp = tempfile::tempdir().unwrap();
    let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
    initialize_gxserver_storage(&paths).unwrap();
    let db = open_gxserver_database(&paths).unwrap();

    let file_live = temp.path().join("live.jsonl");
    let file_dead = temp.path().join("dead.jsonl");
    let backup_dir = temp.path().join(".claude-swap-backup");
    fs::create_dir_all(&backup_dir).unwrap();
    let file_backup = backup_dir.join("old.jsonl");
    fs::write(&file_live, "live").unwrap();
    fs::write(&file_dead, "dead").unwrap();
    fs::write(&file_backup, "backup").unwrap();

    // First pass caches live + dead, skips backup path.
    {
        let mut cache = ScanCache::load(Some(&paths.app_cache_dir), &db).unwrap();
        let _ = cache
            .read(&file_live, || Ok(Some("live_val".to_string())))
            .unwrap();
        let _ = cache
            .read(&file_dead, || Ok(Some("dead_val".to_string())))
            .unwrap();
        let _ = cache
            .read(&file_backup, || Ok(Some("backup_val".to_string())))
            .unwrap();
        cache.save(true).unwrap();
    }

    // state.db must NOT have external_session_scan_cache created inside it.
    let in_state_db: bool = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'external_session_scan_cache')",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(!in_state_db, "scan cache must live outside state.db");

    let cache_db_path = paths
        .app_cache_dir
        .join("external-session-scan-cache.sqlite3");
    assert!(cache_db_path.is_file());
    {
        let conn = Connection::open(&cache_db_path).unwrap();
        let av: i64 = conn
            .pragma_query_value(None, "auto_vacuum", |row| row.get(0))
            .unwrap();
        let count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM external_session_scan_cache",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(
            av, 2,
            "external scan cache must use INCREMENTAL auto_vacuum"
        );
        assert_eq!(count, 2, "backup path must not be cached");
    }

    // Delete dead file and run a second pass -> dead row is pruned, live row stays.
    fs::remove_file(&file_dead).unwrap();
    {
        let mut cache = ScanCache::load(Some(&paths.app_cache_dir), &db).unwrap();
        let mut called = false;
        let cached = cache
            .read(&file_live, || {
                called = true;
                Ok(Some("recomputed".to_string()))
            })
            .unwrap();
        assert!(!called, "live unchanged file must hit cache");
        assert_eq!(cached.as_deref(), Some("live_val"));
        cache.save(true).unwrap();
    }
    let conn = Connection::open(&cache_db_path).unwrap();
    let count_after: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM external_session_scan_cache",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        count_after, 1,
        "missing file must be pruned from scan cache"
    );
    assert_eq!(clear_legacy_state_db_scan_cache(&db), 0);
}

#[test]
fn scan_cache_seeds_live_rows_from_legacy_state_db_and_preserves_table_for_go_back() {
    use super::scan_cache::{clear_legacy_state_db_scan_cache, ScanCache};

    let temp = tempfile::tempdir().unwrap();
    let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
    initialize_gxserver_storage(&paths).unwrap();
    let db = open_gxserver_database(&paths).unwrap();

    let file_live = temp.path().join("live.jsonl");
    let file_missing = temp.path().join("missing.jsonl");
    let backup_dir = temp.path().join(".claude-swap-backup");
    fs::create_dir_all(&backup_dir).unwrap();
    let file_backup = backup_dir.join("archived.jsonl");
    fs::write(&file_live, "live").unwrap();
    fs::write(&file_backup, "backup").unwrap();

    let meta = fs::metadata(&file_live).unwrap();
    let modified: chrono::DateTime<chrono::Utc> = meta.modified().unwrap().into();
    let stamp_modified = modified.to_rfc3339_opts(chrono::SecondsFormat::Nanos, true);
    let stamp_size = meta.len() as i64;

    // Populate legacy table inside state.db (exact schema used by older releases).
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS external_session_scan_cache (
            path TEXT PRIMARY KEY, modified TEXT NOT NULL,
            size INTEGER NOT NULL, payload TEXT NOT NULL
        )",
    )
    .unwrap();
    for (path, payload) in [
        (&file_live, "\"seeded_live\""),
        (&file_missing, "\"stale_missing\""),
        (&file_backup, "\"stale_backup\""),
    ] {
        db.execute(
            "INSERT INTO external_session_scan_cache (path, modified, size, payload) VALUES (?1, ?2, ?3, ?4)",
            rusqlite::params![
                path.to_string_lossy().as_ref(),
                &stamp_modified,
                stamp_size,
                payload,
            ],
        )
        .unwrap();
    }

    // Upgrade load seeds live row without re-reading disk, skips missing & backup rows.
    {
        let mut cache = ScanCache::load(Some(&paths.app_cache_dir), &db).unwrap();
        let mut called = false;
        let val = cache
            .read(&file_live, || {
                called = true;
                Ok(Some("disk_read".to_string()))
            })
            .unwrap();
        assert!(
            !called,
            "live entry seeded from legacy table must hit cache"
        );
        assert_eq!(val.as_deref(), Some("seeded_live"));
        cache.save(true).unwrap();
    }

    // Clear legacy state.db rows: rows are gone, table stays intact so going back works.
    assert_eq!(clear_legacy_state_db_scan_cache(&db), 3);
    let table_still_exists: bool = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'external_session_scan_cache')",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let legacy_remaining: i64 = db
        .query_row(
            "SELECT COUNT(*) FROM external_session_scan_cache",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(table_still_exists, "legacy table must remain for go-back");
    assert_eq!(legacy_remaining, 0);

    let cache_db_path = paths
        .app_cache_dir
        .join("external-session-scan-cache.sqlite3");
    let conn = Connection::open(&cache_db_path).unwrap();
    let new_cache_rows: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM external_session_scan_cache",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        new_cache_rows, 1,
        "only live non-backup row should be seeded into dedicated cache DB"
    );

    // Simulate going back: older binary inserts back into state.db's intact table cleanly.
    db.execute(
        "INSERT INTO external_session_scan_cache (path, modified, size, payload) VALUES (?1, ?2, ?3, ?4)",
        rusqlite::params![
            file_live.to_string_lossy().as_ref(),
            &stamp_modified,
            stamp_size,
            "\"from_old_release\"",
        ],
    )
    .unwrap();
    assert_eq!(clear_legacy_state_db_scan_cache(&db), 1);
}
