use std::{sync::atomic::AtomicBool, time::Duration};

use super::store::{
    self, CreatedSecretRequest, ForwardedSecretTarget, NewSecretRequest, SecretAnswer, SecretKeep,
    SecretRequestError, SecretRequestStatus, SecretReuse,
};
use crate::paths::get_gxserver_paths;
use ghostex_gx_protocol::SecretLineOutcome;

/// The registry is process-wide and tests run in parallel, so each test uses its own session.
fn request(session: &str) -> String {
    ask("Ptest", session, "Example API token", None, false).id
}

/// Asks as session `project`/`session` for `label`; `coordinator` is the coordinator chat a
/// thread's card is forwarded to.
fn ask(
    project: &str,
    session: &str,
    label: &str,
    coordinator: Option<(&str, &str)>,
    ask_again: bool,
) -> CreatedSecretRequest {
    store::create(NewSecretRequest {
        project_id: project.to_string(),
        session_id: session.to_string(),
        forwarded_to: coordinator.map(|(project, session)| ForwardedSecretTarget {
            coordinator_project_id: project.to_string(),
            coordinator_session_id: session.to_string(),
            thread_title: "Thread".to_string(),
            global_ref: String::new(),
            dismissed_at_ms: None,
        }),
        label: label.to_string(),
        reason: "The example CLI needs it to deploy.".to_string(),
        placeholder: Some("Paste the token".to_string()),
        accepts_reference: false,
        timeout: Duration::from_secs(60),
        ask_again,
    })
    .unwrap()
}

fn save(paths: &crate::paths::GxserverPaths, project: &str, session: &str, id: &str) {
    store::answer(
        paths,
        project,
        session,
        id,
        SecretAnswer::Save("not-a-real-token-dedupe".to_string(), SecretKeep::Always),
    )
    .unwrap();
}

fn collect(id: &str) -> store::WaitOutcome {
    store::wait(id, Duration::from_millis(50), true, &AtomicBool::new(true)).unwrap()
}

#[test]
fn a_saved_secret_reaches_only_an_owner_only_file() {
    let temp = tempfile::tempdir().unwrap();
    let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
    let id = request("save");
    let views = store::list_for_session("Ptest", "save");
    assert_eq!(views.len(), 1);
    assert_eq!(views[0].status, SecretRequestStatus::Pending);
    let shown = serde_json::to_string(&views).unwrap();
    assert!(shown.contains("Example API token"));

    store::answer(
        &paths,
        "Ptest",
        "save",
        &id,
        SecretAnswer::Save("not-a-real-token-123".to_string(), SecretKeep::Always),
    )
    .unwrap();
    // What clients see never carries the value or the file.
    let shown = serde_json::to_string(&store::list_for_session("Ptest", "save")).unwrap();
    assert!(!shown.contains("not-a-real-token-123"));
    assert!(!shown.contains("secret-requests"));

    let outcome =
        store::wait(&id, Duration::from_millis(50), true, &AtomicBool::new(true)).unwrap();
    assert_eq!(outcome.status, SecretRequestStatus::Saved);
    let file = outcome.file.expect("a saved request names its file");
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "not-a-real-token-123"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&file).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let dir_mode = std::fs::metadata(file.parent().unwrap())
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(dir_mode, 0o700);
    }
    // A CLI that lost the reply gets the file again; a wait whose caller left gets nothing.
    let again = store::wait(&id, Duration::from_millis(10), true, &AtomicBool::new(true)).unwrap();
    assert_eq!(again.file.as_ref(), Some(&file));
    let gone = store::wait(
        &id,
        Duration::from_millis(10),
        true,
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(gone.file, None);
    // A second answer is refused.
    assert_eq!(
        store::answer(&paths, "Ptest", "save", &id, SecretAnswer::Decline),
        Err(SecretRequestError::AlreadyAnswered)
    );
}

#[test]
fn an_answer_must_come_from_the_asking_session() {
    let temp = tempfile::tempdir().unwrap();
    let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
    let id = request("owner");
    assert_eq!(
        store::answer(&paths, "Ptest", "other", &id, SecretAnswer::Decline),
        Err(SecretRequestError::NotFound)
    );
    store::answer(&paths, "Ptest", "owner", &id, SecretAnswer::Decline).unwrap();
    let outcome =
        store::wait(&id, Duration::from_millis(10), true, &AtomicBool::new(true)).unwrap();
    assert_eq!(outcome.status, SecretRequestStatus::Declined);
    assert_eq!(outcome.file, None);
}

#[test]
fn an_empty_answer_is_refused_and_the_card_stays_open() {
    let temp = tempfile::tempdir().unwrap();
    let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
    let id = request("empty");
    assert!(matches!(
        store::answer(
            &paths,
            "Ptest",
            "empty",
            &id,
            SecretAnswer::Save("   ".to_string(), SecretKeep::Always)
        ),
        Err(SecretRequestError::Invalid(_))
    ));
    assert_eq!(
        store::list_for_session("Ptest", "empty")[0].status,
        SecretRequestStatus::Pending
    );
}

#[test]
fn a_waiter_wakes_when_the_user_answers() {
    let temp = tempfile::tempdir().unwrap();
    let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
    let id = request("wake");
    let waiting_id = id.clone();
    let waiter = std::thread::spawn(move || {
        store::wait(
            &waiting_id,
            Duration::from_secs(10),
            true,
            &AtomicBool::new(true),
        )
    });
    std::thread::sleep(Duration::from_millis(100));
    store::answer(&paths, "Ptest", "wake", &id, SecretAnswer::Decline).unwrap();
    let outcome = waiter.join().unwrap().unwrap();
    assert_eq!(outcome.status, SecretRequestStatus::Declined);
}

#[test]
fn a_request_nobody_waits_for_closes_and_refuses_answers() {
    let temp = tempfile::tempdir().unwrap();
    let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
    let id = request("gone");
    store::backdate_for_tests(&id, store::HEARTBEAT_GRACE + Duration::from_secs(1));
    assert_eq!(
        store::list_for_session("Ptest", "gone")[0].status,
        SecretRequestStatus::Cancelled
    );
    assert_eq!(
        store::answer(
            &paths,
            "Ptest",
            "gone",
            &id,
            SecretAnswer::Save("not-a-real-token".to_string(), SecretKeep::Always)
        ),
        Err(SecretRequestError::Ended)
    );
    assert!(!store::files_dir(&paths).join(&id).exists());
}

#[test]
fn cancelling_closes_the_card() {
    let id = request("cancel");
    assert!(store::cancel(&id));
    assert!(!store::cancel(&id));
    assert_eq!(
        store::wait(&id, Duration::from_millis(10), true, &AtomicBool::new(true))
            .unwrap()
            .status,
        SecretRequestStatus::Cancelled
    );
}

#[test]
fn a_session_cannot_pile_up_cards() {
    for label in ["One", "Two", "Three", "Four"] {
        ask("Ptest", "pile", label, None, false);
    }
    assert!(matches!(
        store::create(NewSecretRequest {
            project_id: "Ptest".to_string(),
            session_id: "pile".to_string(),
            forwarded_to: None,
            label: "One more".to_string(),
            reason: "Too many".to_string(),
            placeholder: None,
            accepts_reference: false,
            timeout: Duration::from_secs(60),
            ask_again: false,
        }),
        Err(SecretRequestError::TooMany)
    ));
}

#[test]
fn only_an_omitted_keep_defaults_to_no_expiry() {
    use super::api::answer_keep;
    use serde_json::json;
    assert_eq!(answer_keep(None).unwrap(), SecretKeep::Always);
    for invalid in [
        json!("future"),
        json!(""),
        json!(1),
        json!(false),
        json!(null),
    ] {
        assert!(answer_keep(Some(&invalid)).is_err());
    }
}

#[test]
fn keep_deadlines_survive_restart_and_are_readable_after_a_downgrade() {
    use serde_json::json;
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    enum OldKeep {
        Always,
        Week,
        Month,
    }
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct OldRecord {
        keep: OldKeep,
        expires_at_ms: Option<i64>,
    }
    for (key, hours) in [
        ("always", 0_i64),
        ("hour", 1),
        ("day", 24),
        ("threeDays", 72),
        ("week", 168),
        ("month", 720),
    ] {
        let temp = tempfile::tempdir().unwrap();
        let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
        let keep = super::api::answer_keep(Some(&json!(key))).unwrap();
        assert_eq!(keep.as_str(), key);
        assert_eq!(json!(keep), key);
        let file = store::attach(&paths, "fixture", keep, Default::default()).unwrap();
        let dir = store::files_dir(&paths);
        let id = file.file_name().unwrap().to_str().unwrap();
        let record = store::read_saved_record(&dir, id).unwrap();
        assert_eq!(record.kept.keep, keep);
        let sidecar = file.with_extension("keep");
        let legacy: OldRecord = serde_json::from_slice(&std::fs::read(&sidecar).unwrap()).unwrap();
        assert_eq!(legacy.expires_at_ms, record.kept.expires_at_ms);
        let saved = record.about.unwrap().saved_at_ms;
        if hours == 0 {
            assert!(matches!(legacy.keep, OldKeep::Always));
            assert_eq!(legacy.expires_at_ms, None);
            assert_eq!(store::sweep_at(&dir, saved + 31 * 86_400_000).0, 0);
            assert!(file.exists());
            continue;
        }
        assert!(!matches!(legacy.keep, OldKeep::Always));
        let deadline = legacy.expires_at_ms.unwrap();
        assert_eq!(deadline - saved, hours * 3_600_000);
        assert_eq!(store::sweep_at(&dir, deadline - 1), (0, deadline));
        assert!(file.exists());
        assert_eq!(store::sweep_at(&dir, deadline).0, 1);
        assert!(!file.exists() && !sidecar.exists());
    }
}

#[test]
fn old_files_are_swept_and_others_left_alone() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let old = dir.join("0123456789abcdef0123456789abcdef");
    std::fs::write(&old, "x").unwrap();
    let unrelated = dir.join("notes.txt");
    std::fs::write(&unrelated, "x").unwrap();
    let past = std::time::SystemTime::now() - Duration::from_secs(25 * 60 * 60);
    std::fs::File::options()
        .write(true)
        .open(&old)
        .unwrap()
        .set_modified(past)
        .unwrap();
    assert_eq!(store::sweep_expired_files(dir), 1);
    assert!(!old.exists());
    assert!(unrelated.exists());
}

#[test]
fn attachment_only_writes_the_marker_inside_one_private_file() {
    let temp = tempfile::tempdir().unwrap();
    let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
    let marker = format!("ghp_{}{}", "Invented707", "Marker123456789");
    let file = store::attach(&paths, &marker, SecretKeep::Week, Default::default()).unwrap();
    let dir = store::files_dir(&paths);
    assert_eq!(file.parent(), Some(dir.as_path()));
    assert_eq!(std::fs::read(&file).unwrap(), marker.as_bytes());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(dir.metadata().unwrap().permissions().mode() & 0o777, 0o700);
        assert_eq!(file.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    }
    fn scan(dir: &std::path::Path, file: &std::path::Path, marker: &[u8]) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                scan(&path, file, marker);
            } else if path != file {
                assert!(!std::fs::read(path)
                    .unwrap()
                    .windows(marker.len())
                    .any(|w| w == marker));
            }
        }
    }
    scan(temp.path(), &file, marker.as_bytes());
    assert!(store::attach(&paths, " ", SecretKeep::Always, Default::default()).is_err());
    assert!(store::attach(
        &paths,
        &"a".repeat(store::MAX_SECRET_BYTES + 1),
        SecretKeep::Always,
        Default::default()
    )
    .is_err());
}

#[test]
fn asking_again_while_a_card_is_open_reuses_that_card() {
    let temp = tempfile::tempdir().unwrap();
    let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
    let first = ask("Ptest", "dupe", "Demo Platform Admin login", None, false);
    assert_eq!(first.reused, None);
    // The thread stopped its waiting CLI and ran it again, nearly long enough for the card to
    // close as abandoned: the second ask keeps the same card alive.
    store::backdate_for_tests(&first.id, store::HEARTBEAT_GRACE - Duration::from_secs(5));
    let second = ask(
        "Ptest",
        "dupe",
        "  demo platform ADMIN   login ",
        None,
        false,
    );
    assert_eq!(second.id, first.id);
    assert_eq!(second.reused, Some(SecretReuse::Pending));
    store::backdate_for_tests(&first.id, Duration::from_secs(10));
    let views = store::list_for_session("Ptest", "dupe");
    assert_eq!(views.len(), 1);
    assert_eq!(views[0].status, SecretRequestStatus::Pending);
    // Even --ask-again does not open a second card next to an open one.
    assert_eq!(
        ask("Ptest", "dupe", "Demo Platform Admin login", None, true).id,
        first.id
    );
    // A different secret gets its own card.
    let other = ask("Ptest", "dupe", "Demo student login", None, false);
    assert_ne!(other.id, first.id);
    assert_eq!(store::list_for_session("Ptest", "dupe").len(), 2);
    // One answer reaches every caller waiting on it.
    let waiting_id = first.id.clone();
    let waiter = std::thread::spawn(move || {
        store::wait(
            &waiting_id,
            Duration::from_secs(10),
            true,
            &AtomicBool::new(true),
        )
    });
    std::thread::sleep(Duration::from_millis(100));
    save(&paths, "Ptest", "dupe", &first.id);
    let woken = waiter.join().unwrap().unwrap();
    let again = collect(&second.id);
    assert_eq!(woken.status, SecretRequestStatus::Saved);
    assert!(woken.file.is_some());
    assert_eq!(again.file, woken.file);
}

#[test]
fn a_recent_answer_is_handed_back_without_a_card() {
    let temp = tempfile::tempdir().unwrap();
    let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
    let first = ask("Ptest", "recent", "Staging DB password", None, false);
    save(&paths, "Ptest", "recent", &first.id);
    let file = collect(&first.id).file.unwrap();

    let again = ask("Ptest", "recent", "staging db password", None, false);
    assert_ne!(again.id, first.id);
    assert!(matches!(again.reused, Some(SecretReuse::Saved { .. })));
    // No card: the user sees nothing new; only the waiting CLI collects the file.
    assert!(store::list_for_session("Ptest", "recent")
        .iter()
        .all(|view| view.id != again.id));
    let outcome = collect(&again.id);
    assert_eq!(outcome.status, SecretRequestStatus::Saved);
    assert_eq!(outcome.file.as_ref(), Some(&file));

    // The saved one was wrong: --ask-again shows a new card.
    let fresh = ask("Ptest", "recent", "Staging DB password", None, true);
    assert_eq!(fresh.reused, None);
    assert_eq!(
        store::list_for_session("Ptest", "recent")
            .iter()
            .find(|view| view.id == fresh.id)
            .map(|view| view.status),
        Some(SecretRequestStatus::Pending)
    );
    store::cancel(&fresh.id);

    // Once the file is gone there is nothing to hand back.
    std::fs::remove_file(&file).unwrap();
    let after_delete = ask("Ptest", "recent", "Staging DB password", None, false);
    assert_eq!(after_delete.reused, None);
    store::cancel(&after_delete.id);
}

#[test]
fn a_declined_ask_is_not_handed_back() {
    let temp = tempfile::tempdir().unwrap();
    let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
    let first = ask("Ptest", "declined", "Deploy key", None, false);
    store::answer(
        &paths,
        "Ptest",
        "declined",
        &first.id,
        SecretAnswer::Decline,
    )
    .unwrap();
    let again = ask("Ptest", "declined", "Deploy key", None, false);
    assert_eq!(again.reused, None);
    store::cancel(&again.id);
}

#[test]
fn a_thread_gets_its_coordinators_recent_answer_in_the_same_project_only() {
    let temp = tempfile::tempdir().unwrap();
    let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
    let coordinator = ask("Pcoord", "coord", "Shared admin login", None, false);
    save(&paths, "Pcoord", "coord", &coordinator.id);
    let file = collect(&coordinator.id).file.unwrap();

    let thread = ask(
        "Pcoord",
        "thread",
        "Shared admin login",
        Some(("Pcoord", "coord")),
        false,
    );
    assert!(matches!(thread.reused, Some(SecretReuse::Saved { .. })));
    assert_eq!(collect(&thread.id).file.as_ref(), Some(&file));

    // A thread in another project, or a session that is not the coordinator's thread, asks the user.
    let elsewhere = ask(
        "Pother",
        "thread",
        "Shared admin login",
        Some(("Pcoord", "coord")),
        false,
    );
    assert_eq!(elsewhere.reused, None);
    store::cancel(&elsewhere.id);
    let unrelated = ask("Pcoord", "unrelated", "Shared admin login", None, false);
    assert_eq!(unrelated.reused, None);
    store::cancel(&unrelated.id);
}

fn outcomes(project: &str, session: &str) -> Vec<(String, SecretLineOutcome)> {
    store::waiting_lines_for_tests(project, session)
        .into_iter()
        .map(|line| (line.label, line.outcome))
        .collect()
}

#[test]
fn every_way_a_request_ends_leaves_one_line() {
    let temp = tempfile::tempdir().unwrap();
    let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
    let label = || "Example API token".to_string();

    let saved = request("line-saved");
    assert_eq!(outcomes("Ptest", "line-saved"), vec![]);
    save(&paths, "Ptest", "line-saved", &saved);
    // Collecting the file, listing and a refused second answer add nothing.
    collect(&saved);
    store::list_for_session("Ptest", "line-saved");
    assert!(store::answer(&paths, "Ptest", "line-saved", &saved, SecretAnswer::Decline).is_err());
    store::answer(&paths, "Ptest", "line-saved", &saved, SecretAnswer::Dismiss).unwrap();
    assert_eq!(
        outcomes("Ptest", "line-saved"),
        vec![(label(), SecretLineOutcome::Saved)]
    );

    let declined = request("line-declined");
    store::answer(
        &paths,
        "Ptest",
        "line-declined",
        &declined,
        SecretAnswer::Decline,
    )
    .unwrap();
    assert_eq!(
        outcomes("Ptest", "line-declined"),
        vec![(label(), SecretLineOutcome::Declined)]
    );

    let cancelled = request("line-cancelled");
    store::cancel(&cancelled);
    store::cancel(&cancelled);
    assert_eq!(
        outcomes("Ptest", "line-cancelled"),
        vec![(label(), SecretLineOutcome::Withdrawn)]
    );

    let gone = request("line-gone");
    store::backdate_for_tests(&gone, store::HEARTBEAT_GRACE + Duration::from_secs(1));
    store::list_for_session("Ptest", "line-gone");
    store::list_for_session("Ptest", "line-gone");
    assert_eq!(
        outcomes("Ptest", "line-gone"),
        vec![(label(), SecretLineOutcome::Withdrawn)]
    );

    let expired = request("line-expired");
    store::expire_for_tests(&expired);
    assert_eq!(collect(&expired).status, SecretRequestStatus::TimedOut);
    assert_eq!(
        outcomes("Ptest", "line-expired"),
        vec![(label(), SecretLineOutcome::Expired)]
    );
}

#[test]
fn a_reused_answer_says_so_once() {
    let temp = tempfile::tempdir().unwrap();
    let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
    let id = request("line-reused");
    save(&paths, "Ptest", "line-reused", &id);
    request("line-reused");
    request("line-reused");
    let label = || "Example API token".to_string();
    assert_eq!(
        outcomes("Ptest", "line-reused"),
        vec![
            (label(), SecretLineOutcome::Saved),
            (label(), SecretLineOutcome::Reused)
        ]
    );
}

#[test]
fn a_forwarded_card_leaves_its_line_in_both_chats() {
    let temp = tempfile::tempdir().unwrap();
    let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
    let coordinator = Some(("Ptest", "line-coordinator"));
    let id = ask("Ptest", "line-worker", "Deploy\n key", coordinator, false).id;
    save(&paths, "Ptest", "line-worker", &id);
    let line = vec![("Deploy key".to_string(), SecretLineOutcome::Saved)];
    assert_eq!(outcomes("Ptest", "line-worker"), line);
    assert_eq!(outcomes("Ptest", "line-coordinator"), line);
    // A reused answer showed no card in the coordinator's chat, so it leaves no line there.
    ask("Ptest", "line-worker", "Deploy key", coordinator, false);
    assert_eq!(outcomes("Ptest", "line-worker").len(), 2);
    assert_eq!(outcomes("Ptest", "line-coordinator"), line);
}

#[test]
fn stored_lines_hold_only_the_label_and_outcome_and_survive() {
    let temp = tempfile::tempdir().unwrap();
    let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
    let marker = "not-a-real-token-line-marker";
    let id = request("line-stored");
    store::answer(
        &paths,
        "Ptest",
        "line-stored",
        &id,
        SecretAnswer::Save(marker.to_string(), SecretKeep::Always),
    )
    .unwrap();
    let waiting = store::waiting_lines_for_tests("Ptest", "line-stored");
    let queued = |line: &ghostex_gx_protocol::SecretLine| super::lines::ChatSecretLine {
        project_id: "Ptest".to_string(),
        session_id: "line-stored".to_string(),
        line: line.clone(),
    };
    crate::storage::initialize_gxserver_storage(&paths).unwrap();
    let db = crate::storage::open_gxserver_database(&paths).unwrap();
    super::lines::write(&db, &[queued(&waiting[0])]).unwrap();
    // Written twice, it is still one line.
    super::lines::write(&db, &[queued(&waiting[0])]).unwrap();
    drop(db);
    let db = crate::storage::open_gxserver_database(&paths).unwrap();
    let read = super::read_stored_secret_lines(&db, "Ptest", "line-stored").unwrap();
    assert_eq!(read, waiting);
    let sent = serde_json::to_value(&read).unwrap();
    let mut keys: Vec<&String> = sent[0].as_object().unwrap().keys().collect();
    keys.sort();
    assert_eq!(keys, ["atMs", "id", "label", "outcome"]);
    // Neither the value nor the request's id, which names the private file.
    assert!(!sent.to_string().contains(marker));
    assert!(!sent.to_string().contains(&id));
    drop(db);
    for entry in std::fs::read_dir(paths.state_db_file.parent().unwrap()).unwrap() {
        let path = entry.unwrap().path();
        if path.is_file() {
            let bytes = std::fs::read(&path).unwrap();
            let holds = |needle: &str| {
                bytes
                    .windows(needle.len())
                    .any(|window| window == needle.as_bytes())
            };
            assert!(!holds(marker), "{}", path.display());
            assert!(!holds(&id), "{}", path.display());
        }
    }

    let db = crate::storage::open_gxserver_database(&paths).unwrap();
    super::carry_lines_to_restored_session(
        &db,
        &("Ptest".to_string(), "line-stored".to_string()),
        &("Ptest".to_string(), "line-restored".to_string()),
    )
    .unwrap();
    assert!(super::read_stored_secret_lines(&db, "Ptest", "line-stored")
        .unwrap()
        .is_empty());
    assert_eq!(
        super::read_stored_secret_lines(&db, "Ptest", "line-restored").unwrap(),
        waiting
    );
}
