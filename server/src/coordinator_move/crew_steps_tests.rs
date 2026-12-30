//! The coordinator's worker follows it, with its worktree, there and back.

use super::*;
use crate::coordinator_move::{crew, crew_arriving, crew_leaving};
use std::path::{Path, PathBuf};

fn git(at: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .current_dir(at)
        .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .output()
        .expect("git runs");
    let said = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(out.status.success(), "git {args:?}: {said}");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// Two computers with the same project, and a worker with a worktree on the old one.
struct Shop {
    old: Computer,
    new: Computer,
    lead: Key,
    worker: Key,
    folder: PathBuf,
    _hub: tempfile::TempDir,
}

fn with_project(server_id: &str, hub: &Path) -> Computer {
    let mut on = Computer::new(server_id);
    let home = std::fs::canonicalize(on._folder.path()).expect("real path");
    let shop = home.join("code/shop");
    std::fs::create_dir_all(home.join("code")).expect("folder");
    git(&home, &["clone", "-q", &hub.to_string_lossy(), "code/shop"]);
    let project = DomainRepository::new(&on.db(), server_id)
        .create_project(&params(json!({ "name": "Shop", "path": shop })))
        .expect("project");
    on.project = project["projectId"].as_str().expect("id").to_string();
    on
}

impl Shop {
    fn new() -> Self {
        let hub = tempfile::tempdir().expect("hub");
        let at = std::fs::canonicalize(hub.path()).expect("real path");
        git(&at, &["init", "-q", "-b", "main", "first"]);
        let first = at.join("first");
        std::fs::write(first.join("door.txt"), "one\n").expect("file");
        git(&first, &["add", "-A"]);
        git(&first, &["commit", "-q", "-m", "Base"]);
        git(&at, &["clone", "-q", "--bare", "first", "hub.git"]);
        let hub_git = at.join("hub.git");
        let (old, new) = (with_project("S1a", &hub_git), with_project("S2b", &hub_git));
        let lead = old.with_coordinator();
        let code = std::fs::canonicalize(old._folder.path())
            .expect("path")
            .join("code");
        let folder = code.join("shop-door");
        let path = folder.to_string_lossy().into_owned();
        git(
            &code.join("shop"),
            &["worktree", "add", "-q", "-b", "fix/door", &path],
        );
        std::fs::write(folder.join("door.txt"), "one\ntwo\n").expect("file");
        git(&folder, &["commit", "-qam", "Not pushed"]);
        std::fs::write(folder.join("door.txt"), "one\ntwo\nthree\n").expect("file");
        let open = coordinators::list_open_threads_for(&old.db(), &lead.0, &lead.1);
        let worker = open.expect("threads")[0].key();
        let marker = crate::worktree_sessions::worktree_session_marker_value(
            "fix/door",
            &path,
            "Painter",
            "2026-12-30T08:00:00.000Z",
        );
        DomainRepository::new(&old.db(), old.id())
            .update_session(&params(json!({
                "projectId": worker.0, "sessionId": worker.1, "cwd": path,
                "runtimeSettings": { "agentName": "claude", "worktreeSession": marker },
            })))
            .expect("worktree");
        Self {
            old,
            new,
            lead,
            worker,
            folder,
            _hub: hub,
        }
    }
}

/// The coordinator goes, and `worker` is to follow. Answers its chat there.
fn lead_goes(from: &Computer, to: &Computer, lead: &Key, worker: &Key) -> Key {
    let parcel = from.pack(lead, to);
    let follower = json!({
        "projectId": worker.0, "sessionId": worker.1, "title": "Painter", "toProject": to.project,
    });
    let followers = vec![serde_json::from_value(follower).expect("follower")];
    let got = arriving::receive(&to.state, json!(parcel), &to.project, None, followers);
    let there = place(&got.expect("received"));
    let secret = from.let_go(&parcel, &there).expect("key");
    to.open(&parcel, &secret).expect("open");
    from.close(&parcel, &there, &[]).expect("closed");
    key(&there)
}

fn stopped() -> crew::Stopped {
    crew::Stopped {
        turn: true,
        jobs: Vec::new(),
    }
}

fn pack_worker(from: &Computer, to: &Computer, worker: &Key) -> Result<Parcel> {
    let db = from.db();
    let found = durable::write(&db, |step| {
        let found = ledger::pack(
            step,
            from.id(),
            worker,
            to.id(),
            now_ms(),
            now_ms() + 60_000,
        )?;
        let counts = json!({ ledger::WORKER: true, "stopped": stopped() });
        ledger::is_a_workers(step, &found.id, &counts)?;
        ledger::known(step, &found.id)
    })?;
    let names = (from.id().to_string(), to.id().to_string());
    crew_leaving::wrap(&from.state, &db, &found, names, (stopped(), None), &[])
}

fn session(on: &Computer, key: &Key) -> Value {
    DomainRepository::new(&on.db(), on.id())
        .get_session(&key.0, &key.1)
        .expect("read")
        .expect("there")
}

#[test]
fn a_worker_follows_with_its_worktree_and_is_told() {
    let shop = Shop::new();
    let (old, new) = (&shop.old, &shop.new);
    let lead = lead_goes(old, new, &shop.lead, &shop.worker);
    // Until it came nobody starts another in its place, and nobody takes its stop for an end.
    assert!(crew::waits_for_them(&new.db(), &lead)
        .expect("read")
        .is_some());
    let its = (
        "S1a".to_string(),
        shop.worker.0.clone(),
        shop.worker.1.clone(),
    );
    assert!(followers_on_their_way(&new.db()).contains(&its));

    let parcel = pack_worker(old, new, &shop.worker).expect("packed");
    assert!(!old.may_start(&shop.worker));
    let there = place(&new.receive(&parcel).expect("received"));
    let here = key(&there);
    assert!(!new.may_start(&here) && !old.may_start(&shop.worker));
    let secret = old.let_go(&parcel, &there).expect("key");
    assert!(!old.may_start(&shop.worker));
    new.open(&parcel, &secret).expect("open");
    old.close(&parcel, &there, &[]).expect("closed");
    assert!(new.may_start(&here) && !old.may_start(&shop.worker));

    let row = session(new, &here);
    let folder = PathBuf::from(row["cwd"].as_str().expect("its folder"));
    let text = std::fs::read_to_string(folder.join("door.txt")).expect("its work");
    assert_eq!(text, "one\ntwo\nthree\n");
    assert_eq!(git(&folder, &["log", "-1", "--format=%s"]), "Not pushed");
    assert_eq!(git(&folder, &["branch", "--show-current"]), "fix/door");
    let marker = crate::worktree_sessions::read_worktree_session_marker(&row).expect("marker");
    assert_eq!(marker.path, folder.to_string_lossy());

    // It is its coordinator's worker here, no longer one from elsewhere.
    let thread = coordinators::read_thread(&new.db(), &here.0, &here.1).expect("read");
    let thread = thread.expect("linked");
    assert_eq!(
        (thread.coordinator_key(), thread.task.as_str()),
        (lead.clone(), "Paint the door")
    );
    assert!(coordinators::list_remote_threads(&new.db())
        .expect("read")
        .is_empty());
    assert!(crew_arriving::is_linked(&new.db(), &here).expect("read"));

    let told = new.queued(&here);
    assert!(
        told[0].starts_with("Ghostex note: ") && told[0].contains("look first"),
        "{told:?}"
    );
    let heard = new.queued(&lead);
    let last = heard.last().expect("told");
    assert!(
        last.contains("“Painter”") && last.contains(&here.1),
        "{last}"
    );
    assert!(crew::waits_for_them(&new.db(), &lead)
        .expect("read")
        .is_none());
    // The old folder is as it was.
    let text = std::fs::read_to_string(shop.folder.join("door.txt")).expect("kept");
    assert_eq!(text, "one\ntwo\nthree\n");
}

#[test]
fn it_comes_back_into_the_folder_it_left() {
    let shop = Shop::new();
    let (old, new) = (&shop.old, &shop.new);
    let go = |from: &Computer, to: &Computer, lead: &Key, worker: &Key| -> (Key, Key) {
        let lead = lead_goes(from, to, lead, worker);
        let parcel = pack_worker(from, to, worker).expect("packed");
        let there = place(&to.receive(&parcel).expect("received"));
        let secret = from.let_go(&parcel, &there).expect("key");
        to.open(&parcel, &secret).expect("open");
        from.close(&parcel, &there, &[]).expect("closed");
        (lead, key(&there))
    };
    let (lead, worker) = go(old, new, &shop.lead, &shop.worker);
    let folder = PathBuf::from(session(new, &worker)["cwd"].as_str().expect("folder"));
    git(&folder, &["commit", "-qam", "On the new one"]);
    let (_, back) = go(new, old, &lead, &worker);
    assert_ne!(back, shop.worker);
    assert_eq!(session(old, &back)["cwd"], json!(shop.folder));
    assert_eq!(
        git(&shop.folder, &["log", "-1", "--format=%s"]),
        "On the new one"
    );
    assert_eq!(git(&shop.folder, &["status", "--porcelain"]), "");
    assert!(old.may_start(&back) && !new.may_start(&worker));
}

#[test]
fn a_worker_whose_move_breaks_off_goes_on_where_it_was_and_is_told() {
    let shop = Shop::new();
    let (old, new) = (&shop.old, &shop.new);
    let lead = lead_goes(old, new, &shop.lead, &shop.worker);
    let parcel = pack_worker(old, new, &shop.worker).expect("packed");
    let there = place(&new.receive(&parcel).expect("received"));
    let made = std::fs::canonicalize(new._folder.path())
        .expect("path")
        .join("code");
    let folders = |at: &Path| std::fs::read_dir(at).expect("folder").count();
    assert_eq!(folders(&made), 2);
    let ended = durable::write(&old.db(), |step| ledger::end(step, &parcel.move_id));
    assert!(ended.expect("ended"));
    arriving::drop_it(&new.state, &new.db(), &parcel.move_id).expect("dropped");
    assert!(old.may_start(&shop.worker) && !new.may_start(&key(&there)));
    assert!(old.let_go(&parcel, &there).is_err());
    let told = old.queued(&shop.worker);
    assert!(
        told[0].contains("that didn't happen") && told[0].contains("look first"),
        "{told:?}"
    );
    // What was made for it there is gone.
    assert_eq!(folders(&made), 1);
    assert_eq!(
        git(&made.join("shop"), &["branch", "--list", "fix/door"]),
        ""
    );

    let why = "its disk is full";
    crew::stays(&new.db(), &lead, "S1a", &shop.worker, why).expect("said");
    let heard = new.queued(&lead);
    let last = heard.last().expect("told");
    assert!(
        last.contains("Stayed on S1a") && last.contains(why),
        "{last}"
    );
}

#[test]
fn a_file_changed_after_it_was_packed_keeps_the_key_here() {
    let shop = Shop::new();
    let (old, new) = (&shop.old, &shop.new);
    lead_goes(old, new, &shop.lead, &shop.worker);
    let parcel = pack_worker(old, new, &shop.worker).expect("packed");
    let there = place(&new.receive(&parcel).expect("received"));
    std::fs::write(shop.folder.join("door.txt"), "changed\n").expect("file");
    let error = old.let_go(&parcel, &there).expect_err("kept");
    assert_eq!(error.code, ledger::CHANGED_CODE);
}

#[test]
fn a_worker_that_changed_the_shared_folder_or_is_marked_stays() {
    let shop = Shop::new();
    let old = &shop.old;
    let look = |worker: &Key| -> Value {
        let run = tokio::runtime::Runtime::new().expect("runtime");
        run.block_on(crew_leaving::look(&old.state, worker.clone()))
            .expect("looked")
    };
    assert_eq!(look(&shop.worker)["stays"], Value::Null);
    let own = shop.folder.to_string_lossy().into_owned();
    assert_eq!(look(&shop.worker)["code"]["worksIn"], json!(own));
    let mut runtime = session(old, &shop.worker)["runtimeSettings"].clone();
    runtime[STAYS_KEY] = json!(true);
    DomainRepository::new(&old.db(), old.id())
        .update_session(&params(json!({
            "projectId": shop.worker.0, "sessionId": shop.worker.1, "runtimeSettings": runtime,
        })))
        .expect("marked");
    let why = look(&shop.worker)["stays"]
        .as_str()
        .expect("stays")
        .to_string();
    assert!(why.contains("marked to stay"), "{why}");
}
