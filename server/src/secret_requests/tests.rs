use std::{sync::atomic::AtomicBool, time::Duration};

use super::store::{
    self, CreatedSecretRequest, ForwardedSecretTarget, NewSecretRequest, SecretAnswer, SecretKeep,
    SecretRequestError, SecretRequestStatus, SecretReuse,
};
use crate::paths::get_gxserver_paths;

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
    store::wait(id, Duration::from_millis(50), &AtomicBool::new(true)).unwrap()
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

    let outcome = store::wait(&id, Duration::from_millis(50), &AtomicBool::new(true)).unwrap();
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
    let again = store::wait(&id, Duration::from_millis(10), &AtomicBool::new(true)).unwrap();
    assert_eq!(again.file.as_ref(), Some(&file));
    let gone = store::wait(&id, Duration::from_millis(10), &AtomicBool::new(false)).unwrap();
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
    let outcome = store::wait(&id, Duration::from_millis(10), &AtomicBool::new(true)).unwrap();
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
        store::wait(&waiting_id, Duration::from_secs(10), &AtomicBool::new(true))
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
        store::wait(&id, Duration::from_millis(10), &AtomicBool::new(true))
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
    let file = store::attach(&paths, &marker, SecretKeep::Week).unwrap();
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
    assert!(store::attach(&paths, " ", SecretKeep::Always).is_err());
    assert!(store::attach(
        &paths,
        &"a".repeat(store::MAX_SECRET_BYTES + 1),
        SecretKeep::Always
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
        store::wait(&waiting_id, Duration::from_secs(10), &AtomicBool::new(true))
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
