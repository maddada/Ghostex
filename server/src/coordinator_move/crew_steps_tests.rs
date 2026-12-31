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
    /// Its history on the old computer.
    said: PathBuf,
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
        let said = code.join("painter.jsonl");
        std::fs::write(&said, "").expect("history");
        DomainRepository::new(&old.db(), old.id())
            .update_session(&params(json!({
                "projectId": worker.0, "sessionId": worker.1, "cwd": path,
                "runtimeSettings": {
                    "agentName": "claude", "worktreeSession": marker, "agentSessionPath": said,
                },
            })))
            .expect("worktree");
        Self {
            said,
            old,
            new,
            lead,
            worker,
            folder,
            _hub: hub,
        }
    }

    /// The project's own folder on the old computer.
    fn project(&self) -> PathBuf {
        self.folder.with_file_name("shop")
    }

    /// The worker works in `cwd`, and Ghostex made no worktree for it.
    fn works_in(&self, cwd: &Path) {
        DomainRepository::new(&self.old.db(), self.old.id())
            .update_session(&params(json!({
                "projectId": self.worker.0, "sessionId": self.worker.1, "cwd": cwd,
                "runtimeSettings": { "agentName": "claude", "agentSessionPath": self.said },
            })))
            .expect("moved");
    }

    fn runs(&self, history: &Path, command: &str) {
        let input = json!({ "command": command });
        let call = json!([{ "type": "tool_use", "name": "Bash", "input": input }]);
        self.adds(
            history,
            json!({ "type": "assistant", "message": { "content": call } }),
        );
    }

    fn adds(&self, history: &Path, line: Value) {
        use std::io::Write as _;
        std::fs::create_dir_all(history.parent().expect("parent")).expect("folder");
        let file = std::fs::File::options()
            .create(true)
            .append(true)
            .open(history);
        writeln!(file.expect("history"), "{line}").expect("written");
    }

    fn look(&self) -> Value {
        look_at(&self.old, &self.worker)
    }

    fn stays(&self) -> String {
        self.look()["stays"]
            .as_str()
            .unwrap_or_default()
            .to_string()
    }

    /// The folders that go along.
    fn brings(&self) -> Vec<String> {
        let look = self.look();
        assert_eq!(look["stays"], Value::Null);
        let places = look["code"]["places"].as_array().expect("places");
        let paths = places.iter().filter_map(|place| place["path"].as_str());
        paths.map(str::to_string).collect()
    }
}

/// The coordinator goes and its worker follows. Answers both there.
fn both_go(from: &Computer, to: &Computer, lead: &Key, worker: &Key) -> (Key, Key) {
    let lead = lead_goes(from, to, lead, worker);
    let parcel = pack_worker(from, to, worker).expect("packed");
    let there = place(&to.receive(&parcel).expect("received"));
    let secret = from.let_go(&parcel, &there).expect("key");
    to.open(&parcel, &secret).expect("open");
    from.close(&parcel, &there, &[]).expect("closed");
    (lead, key(&there))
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

/// As the app does it: the new computer says first which commits it has.
fn pack_worker(from: &Computer, to: &Computer, worker: &Key) -> Result<Parcel> {
    let look = look_at(from, worker);
    assert_eq!(look["stays"], Value::Null);
    let there = crew_arriving::there(&to.state, &to.db(), &to.project, "New", &look)?;
    assert_eq!(there["stays"], Value::Null);
    let have: Vec<String> = serde_json::from_value(there["have"].clone()).expect("commits");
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
    crew_leaving::wrap(&from.state, &db, &found, names, (stopped(), None), &have)
}

fn look_at(on: &Computer, worker: &Key) -> Value {
    let run = tokio::runtime::Runtime::new().expect("runtime");
    run.block_on(crew_leaving::look(&on.state, worker.clone()))
        .expect("looked")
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
    coordinators::mark_coordinator_v2(&old.db(), &shop.lead).expect("version");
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
    // Its brief names the command, so the end of its turn alone wakes nobody.
    let tells = coordinators::TELL_COMMAND;
    assert!(coordinators::thread_was_told(&new.db(), &here, tells));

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
    let (lead, worker) = both_go(old, new, &shop.lead, &shop.worker);
    let folder = PathBuf::from(session(new, &worker)["cwd"].as_str().expect("folder"));
    git(&folder, &["commit", "-qam", "On the new one"]);
    let (_, back) = both_go(new, old, &lead, &worker);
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
fn a_worker_marked_to_stay_stays() {
    let shop = Shop::new();
    let old = &shop.old;
    assert_eq!(shop.look()["stays"], Value::Null);
    assert_eq!(shop.look()["code"]["worksIn"], json!(shop.folder));
    let mut runtime = session(old, &shop.worker)["runtimeSettings"].clone();
    runtime[STAYS_KEY] = json!(true);
    DomainRepository::new(&old.db(), old.id())
        .update_session(&params(json!({
            "projectId": shop.worker.0, "sessionId": shop.worker.1, "runtimeSettings": runtime,
        })))
        .expect("marked");
    let why = shop.stays();
    assert!(why.contains("marked to stay"), "{why}");
}

#[test]
fn a_worktree_only_its_brief_names_goes_along_there_and_back() {
    let shop = Shop::new();
    let (old, new) = (&shop.old, &shop.new);
    shop.works_in(&shop.project());
    let folder = shop.folder.to_string_lossy().into_owned();
    let brief = format!("Paint the door in {folder}, and git commit it there");
    shop.adds(
        &shop.said,
        json!({ "type": "user", "message": { "content": brief } }),
    );
    // Named and not used: somebody else's, for all anyone knows. The worker hears of it.
    assert!(shop.brings().is_empty());
    let left = shop.look()["code"]["left"].to_string();
    assert!(left.contains("which you only named"), "{left}");

    shop.runs(&shop.said, &format!("cd {folder} && git commit -qam x"));
    assert_eq!(shop.brings(), [folder.clone()]);
    let (lead, worker) = both_go(old, new, &shop.lead, &shop.worker);
    let row = session(new, &worker);
    let there = row["runtimeSettings"][crew::CAME_WITH_KEY][0].as_str();
    let there = PathBuf::from(there.expect("its folder"));
    assert_eq!(git(&there, &["log", "-1", "--format=%s"]), "Not pushed");
    // Nothing it did there says that this folder is its own.
    git(&there, &["commit", "-qam", "On the new one"]);
    let (_, back) = both_go(new, old, &lead, &worker);
    let row = session(old, &back);
    assert_eq!(
        row["runtimeSettings"][crew::CAME_WITH_KEY][0],
        json!(folder)
    );
    let last = git(&shop.folder, &["log", "-1", "--format=%s"]);
    assert_eq!(last, "On the new one");
}

#[test]
fn what_a_helper_agent_changed_goes_along() {
    let shop = Shop::new();
    shop.works_in(&shop.project());
    shop.runs(&shop.said, "ls");
    assert!(shop.brings().is_empty());
    let helper = shop
        .said
        .with_extension("")
        .join("subagents/agent-a1.jsonl");
    let edit = json!([{
        "type": "tool_use", "name": "Edit",
        "input": { "file_path": shop.folder.join("door.txt"), "new_string": "x" },
    }]);
    shop.adds(
        &helper,
        json!({ "type": "assistant", "message": { "content": edit } }),
    );
    assert_eq!(shop.brings(), [shop.folder.to_string_lossy()]);
    // Without its history nobody can tell what is its own.
    std::fs::remove_file(&shop.said).expect("removed");
    let why = shop.stays();
    assert!(why.contains("history"), "{why}");
}

#[test]
fn its_work_in_the_folder_others_use_keeps_a_worker_here() {
    let shop = Shop::new();
    let project = shop.project();
    shop.works_in(&project);
    std::fs::create_dir_all(project.join("src")).expect("folder");
    std::fs::write(project.join("src/lamp.txt"), "someone's\n").expect("file");
    assert!(shop.brings().is_empty());
    let left = shop.look()["code"]["left"].to_string();
    assert!(left.contains("src/lamp.txt"), "{left}");
    shop.runs(&shop.said, "cd src && echo x > lamp.txt");
    let why = shop.stays();
    assert!(why.contains("src/lamp.txt"), "{why}");

    // A commit there that nobody else has.
    git(&project, &["add", "-A"]);
    git(&project, &["commit", "-q", "-m", "Lamp"]);
    assert!(shop.brings().is_empty());
    shop.runs(&shop.said, "git add -A && git commit -qm Lamp");
    let why = shop.stays();
    assert!(why.contains("aren't pushed"), "{why}");
    git(&project, &["push", "-q", "origin", "main"]);
    assert!(shop.brings().is_empty());
}

#[test]
fn a_worker_in_a_subfolder_goes_on_in_it() {
    let shop = Shop::new();
    // In the project's own folder that is still the folder others use.
    let apps = shop.project().join("apps");
    std::fs::create_dir_all(&apps).expect("folder");
    shop.works_in(&apps);
    assert!(shop.brings().is_empty());

    let apps = shop.folder.join("apps");
    std::fs::create_dir_all(&apps).expect("folder");
    std::fs::write(apps.join("web.txt"), "web\n").expect("file");
    shop.works_in(&apps);
    assert_eq!(shop.brings(), [shop.folder.to_string_lossy()]);
    let (_, worker) = both_go(&shop.old, &shop.new, &shop.lead, &shop.worker);
    let row = session(&shop.new, &worker);
    let cwd = PathBuf::from(row["cwd"].as_str().expect("its folder"));
    assert!(cwd.ends_with("apps"), "{cwd:?}");
    assert_eq!(
        std::fs::read_to_string(cwd.join("web.txt")).expect("file"),
        "web\n"
    );
}

#[test]
fn a_worker_nobody_brought_in_time_does_not_come_later() {
    let shop = Shop::new();
    let (old, new) = (&shop.old, &shop.new);
    let lead = lead_goes(old, new, &shop.lead, &shop.worker);
    let parcel = pack_worker(old, new, &shop.worker).expect("packed");
    // While its app is at it, nothing is given up.
    crew::give_up(&new.db(), &lead).expect("asked");
    let follows = || crew::follows(&new.db(), &lead, "S1a", &shop.worker).expect("read");
    assert!(follows());
    new.db()
        .execute(
            "UPDATE metadata SET value = json_set(value, '$.seenMs', 0) \
             WHERE key LIKE 'coordinatorCrew:%'",
            [],
        )
        .expect("long ago");
    crew::give_up(&new.db(), &lead).expect("given up");
    assert!(!follows());
    let error = new.receive(&parcel).expect_err("too late");
    assert!(error.message.contains("doesn't wait"), "{error:?}");
    let heard = new.queued(&lead);
    let last = heard.last().expect("told");
    assert!(last.contains("Stayed on S1a"), "{last}");
}

#[test]
fn only_a_worker_that_waits_for_an_approval_stays_for_it() {
    let shop = Shop::new();
    let says = |activity: Value| {
        let mut runtime = session(&shop.old, &shop.worker)["runtimeSettings"].clone();
        runtime["agentActivity"] = activity;
        DomainRepository::new(&shop.old.db(), shop.old.id())
            .update_session(&params(json!({
                "projectId": shop.worker.0, "sessionId": shop.worker.1,
                "lifecycleState": "running", "runtimeSettings": runtime,
            })))
            .expect("noted");
    };
    // Done with its turn, and nothing is open.
    says(json!({ "activity": "idle", "agentName": "claude" }));
    assert_eq!(shop.stays(), "");
    let prompt = json!({ "kind": "approval", "tool": "Bash", "summary": "npm run build" });
    says(json!({
        "activity": "attention", "agentName": "claude", "sessionChatPrompt": prompt.to_string(),
    }));
    assert_eq!(shop.stays(), "it waits for your approval");
}

#[test]
fn crew_look_with_days_only_returns_recent_and_running_workers() {
    let shop = Shop::new();
    let add_worker = |title: &str| {
        let key = shop.old.chat(
            title,
            json!({ "agentName": "claude", "agentSessionPath": shop.said }),
        );
        link_thread(
            &shop.old.db(),
            &key.0,
            &key.1,
            &shop.lead.0,
            &shop.lead.1,
            title,
        )
        .expect("linked");
        key
    };
    let old_worker = add_worker("Old worker");
    let busy_worker = add_worker("Busy worker");
    let woke_worker = add_worker("Woke worker");
    let recent_at = (chrono::Utc::now() - chrono::Duration::days(1)).to_rfc3339();
    let ten_days_ago = (chrono::Utc::now() - chrono::Duration::days(10)).to_rfc3339();
    let stamp = |key: &Key, last_active: &str, activity: Value| {
        let mut runtime = session(&shop.old, key)["runtimeSettings"].clone();
        runtime["agentActivity"] = activity;
        DomainRepository::new(&shop.old.db(), shop.old.id())
            .update_session(&params(json!({
                "projectId": key.0, "sessionId": key.1,
                "lifecycleState": "running",
                "lastActiveAt": last_active,
                "runtimeSettings": runtime,
            })))
            .expect("stamped");
    };
    stamp(
        &shop.worker,
        &recent_at,
        json!({ "activity": "idle", "agentName": "claude", "lastChangedAt": recent_at }),
    );
    stamp(
        &old_worker,
        &ten_days_ago,
        json!({ "activity": "idle", "agentName": "claude", "lastChangedAt": ten_days_ago }),
    );
    stamp(
        &busy_worker,
        &ten_days_ago,
        json!({ "activity": "working", "agentName": "claude", "lastChangedAt": ten_days_ago }),
    );
    stamp(
        &woke_worker,
        &ten_days_ago,
        json!({ "activity": "idle", "agentName": "claude", "lastChangedAt": recent_at }),
    );
    let rt = tokio::runtime::Runtime::new().expect("runtime");
    let ids = |days: Option<u32>| -> Vec<String> {
        let mut list: Vec<String> = rt
            .block_on(crew_leaving::look_at_all(
                &shop.old.state,
                shop.lead.clone(),
                days,
            ))
            .expect("looked")
            .into_iter()
            .filter_map(|row| row["sessionId"].as_str().map(str::to_string))
            .collect();
        list.sort();
        list
    };
    let mut expected_recent = vec![
        shop.worker.1.clone(),
        busy_worker.1.clone(),
        woke_worker.1.clone(),
    ];
    expected_recent.sort();
    assert_eq!(ids(Some(3)), expected_recent);
    let mut expected_all = vec![
        shop.worker.1.clone(),
        old_worker.1.clone(),
        busy_worker.1.clone(),
        woke_worker.1.clone(),
    ];
    expected_all.sort();
    assert_eq!(ids(Some(14)), expected_all);
    assert_eq!(ids(None), expected_all);
}

#[test]
fn a_worker_whose_account_keeps_its_chats_apart_stays() {
    let shop = Shop::new();
    let mut runtime = session(&shop.old, &shop.worker)["runtimeSettings"].clone();
    runtime["accountId"] = json!("claude-work");
    DomainRepository::new(&shop.old.db(), shop.old.id())
        .update_session(&params(json!({
            "projectId": shop.worker.0, "sessionId": shop.worker.1, "runtimeSettings": runtime,
        })))
        .expect("noted");
    assert_eq!(shop.stays(), "");
    coordinators::write_metadata(
        &shop.old.db(),
        "agents.accounts.apart.v1",
        &json!(["claude-work"]),
    )
    .expect("kept apart");
    assert_eq!(shop.stays(), "its account keeps its chats apart");
}

/// The account it is saved with doesn't say so: only the own history of an account that was
/// removed from Ghostex has its conversation.
#[test]
fn a_worker_whose_conversation_only_a_removed_account_has_stays() {
    const CHAT: &str = "0b9c2f3e-3a63-4d53-9b0c-6f5f3f1f8a44";
    let shop = Shop::new();
    let (state, db) = (&shop.old.state, shop.old.db());
    // For this thread, so the worker is asked about here and not through `look`.
    crate::accounts::apart::use_places_for_test(&state.paths);
    let mut worker = session(&shop.old, &shop.worker);
    let runtime = &mut worker["runtimeSettings"];
    runtime["accountId"] = json!("claude-home");
    runtime["accountProvider"] = json!("claude");
    runtime["agentSessionId"] = json!(CHAT);
    runtime["agentSessionPath"] = Value::Null;
    let own = crate::accounts::apart::files::store(&state.paths.app_data_dir, "claude-work");
    std::fs::create_dir_all(own.join("projects/p")).expect("folder");
    std::fs::write(own.join(format!("projects/p/{CHAT}.jsonl")), "{}\n").expect("history");
    let why = || crew_leaving::why_it_stays(state, &db, &worker, &shop.worker);
    assert_eq!(why(), None);
    let kept = json!(["claude-work"]);
    coordinators::write_metadata(&db, "agents.accounts.apart.v1", &kept).expect("kept apart");
    assert_eq!(why().as_deref(), Some("its account keeps its chats apart"));
}
