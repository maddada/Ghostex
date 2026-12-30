//! The reading of one line; coordinator_move/crew_steps_tests.rs has whole workers.

use super::*;

#[test]
fn a_git_command_is_known_by_its_verb() {
    for text in [
        "git commit -m x",
        "cd /x/wt && git -C /x/wt commit",
        "{\"command\":\"git -c user.name=t -C \"/my shop/wt\" commit -qam x\"}",
        "[\"git\",\"--no-pager\",\"commit\"]",
        "git status; /usr/bin/git commit",
    ] {
        assert!(git_does(text, COMMITS), "{text}");
    }
    for text in [
        "git log --grep commit",
        "git status",
        "I'll commit it",
        "git -C /x/commit show",
    ] {
        assert!(!git_does(text, COMMITS), "{text}");
    }
}

#[test]
fn the_longest_name_is_the_one_meant() {
    let names = ["shop-door", "shop-door-2"];
    let names = Names::new(names.iter().map(|name| (name.to_string(), *name))).expect("names");
    let found = |text: &str| -> Vec<&str> { names.found(text).map(|(_, it)| *it).collect() };
    assert_eq!(found("cd /x/shop-door-2 && ls"), ["shop-door-2"]);
    assert_eq!(found("/x/shop-door/a /x/shop-door-2/a"), names_of(2));
    assert!(!names.any("cd /x/shop"));
}

fn names_of(count: usize) -> Vec<&'static str> {
    ["shop-door", "shop-door-2"][..count].to_vec()
}

#[test]
fn a_bare_name_is_a_file_of_the_project_unless_its_path_is_elsewhere() {
    let all = tempfile::tempdir().expect("folder");
    let at = std::fs::canonicalize(all.path()).expect("real path");
    let (shop, other) = (at.join("shop"), at.join("other"));
    for root in [&shop, &other] {
        std::fs::create_dir_all(root.join("src")).expect("folder");
        std::fs::write(root.join(".git"), "").expect("mark");
    }
    let is = |text: &str| {
        let start = text.find("door.txt").expect("named");
        is_file_of(text, start..start + "door.txt".len(), &shop)
    };
    assert!(is("cd shop && echo x > door.txt"));
    assert!(is("sed -i s/a/b/ src/door.txt"));
    assert!(is(&format!("rm '{}/src/door.txt'", shop.display())));
    assert!(is(&format!("rm {}/gone/door.txt", shop.display())));
    assert!(!is(&format!("rm {}/src/door.txt", other.display())));
    assert!(!is("rm /nowhere/door.txt"));
    assert!(!is("cat front-door.txt"));
    assert!(!is("cat door.txt_old"));
}

/// What `lines` do in the worktree /x/shop-door: written in it, named it, made a commit, and
/// whether they name the open file src/lamp.txt.
fn read(agent: Agent, lines: &[Value]) -> (bool, bool, bool, bool) {
    let folder = PathBuf::from("/x/shop-door");
    let main = PathBuf::from("/x/shop");
    let worktrees = [(folder.clone(), "shop-door".to_string())];
    let open = [(main.clone(), vec!["src/lamp.txt".to_string()])];
    let mut reading = Reading::new(&worktrees, &open, vec![main.as_path()]).expect("reading");
    for line in lines {
        reading.read(agent, &line.to_string());
    }
    let (written, named) = (&reading.written, &reading.named);
    (
        written.contains(&folder),
        named.contains(&folder),
        reading.committed_unnamed || !reading.committed_in.is_empty(),
        !reading.open.is_empty(),
    )
}

#[test]
fn commits_in_a_worktree_do_not_blame_the_main_folder() {
    let folder = PathBuf::from("/x/shop-door");
    let main = PathBuf::from("/x/shop");
    let worktrees = [(folder.clone(), "shop-door".to_string())];
    let open = [(main.clone(), Vec::new())];
    let runs = |command: &str| {
        let call = json!([{ "type": "tool_use", "name": "Bash", "input": { "command": command } }]);
        json!({
            "cwd": "/x/shop", "type": "assistant", "message": { "content": call },
        })
        .to_string()
    };

    let mut reading = Reading::new(&worktrees, &open, vec![main.as_path()]).expect("reading");
    reading.read(Agent::Claude, &runs("cd /x/shop-door && git commit -qam x"));
    assert!(reading.committed_in.contains(&folder));
    assert!(!reading.committed_in.contains(&main));
    assert!(!reading.committed_unnamed);

    reading.read(Agent::Claude, &runs("cd /x/shop && git commit -qm Lamp"));
    assert!(reading.committed_in.contains(&main));

    let mut plain = Reading::new(&worktrees, &open, vec![main.as_path()]).expect("reading");
    plain.read(Agent::Claude, &runs("git commit -qm Plain"));
    assert!(plain.committed_unnamed);
}

#[test]
fn a_brief_names_a_folder_and_a_command_writes_in_it() {
    let does = |name: &str, input: Value| {
        let call = json!([{ "type": "tool_use", "name": name, "input": input }]);
        json!({ "type": "assistant", "message": { "content": call } })
    };
    let runs = |command: &str| does("Bash", json!({ "command": command }));
    let read = |lines: &[Value]| read(Agent::Claude, lines);
    let brief = json!({
        "type": "user", "message": { "content": "Work in /x/shop-door and git commit there" },
    });
    let looks = runs("git -C /x/shop-door log");
    assert_eq!(read(&[brief, looks]), (false, true, false, false));
    let commits = runs("cd /x/shop-door && git commit -qam x");
    assert_eq!(read(&[commits]), (true, false, true, false));
    let edits = does("Edit", json!({ "file_path": "/x/shop-door/a.rs" }));
    assert_eq!(read(&[edits]), (true, false, false, false));
    assert_eq!(
        read(&[runs("echo x > lamp.txt")]),
        (false, false, false, true)
    );
    // What came back from a command.
    let shown = json!([{ "type": "tool_result", "content": "/x/shop-door lamp.txt git commit" }]);
    let shown = json!({ "type": "user", "message": { "content": shown } });
    assert_eq!(read(&[shown]), (false, false, false, false));
}

#[test]
fn a_copy_or_a_redirect_into_the_folder_writes_there() {
    let writes = |text: &str| shell_writes(text, |file| file.contains("shop-door"));
    for text in [
        "cp notes.txt /x/shop-door/notes.txt",
        "cd /x/shop-door && echo hi > new.txt",
        "cd /x/shop-door && cp ../a.txt b.txt; ls",
        "echo hi >> '/x/shop-door/new.txt'",
        "cd /x/shop-door && echo hi>new.txt",
        "rsync -a src/ /x/shop-door/src",
    ] {
        assert!(writes(text), "{text}");
    }
    for text in [
        "cp /x/shop-door/notes.txt /tmp/notes.txt",
        "cd /x/shop-door && cargo test 2>&1 | tail",
        "cd /x/shop-door && ls > /tmp/list 2>/dev/null",
        "git -C /x/shop-door log > list.txt",
        "cd /x/shop-door shows a -> b and <b>x</b>",
        "cd /x/shop-door && make 1>&2 2>errors.txt",
        "cat /x/shop-door/a.txt",
    ] {
        assert!(!writes(text), "{text}");
    }
}

#[test]
fn what_the_agents_program_notes_says_nothing_of_the_worker() {
    // Claude Code writes the folder's git status into every conversation.
    let status = json!({
        "type": "attachment",
        "attachment": { "type": "session_context", "context": "Status: ?? src/lamp.txt" },
    });
    let sent = json!({
        "type": "api-request-blob", "data": "git commit in /x/shop-door, src/lamp.txt",
    });
    let nothing = (false, false, false, false);
    assert_eq!(read(Agent::Claude, &[status, sent]), nothing);
    let queued = json!({
        "type": "attachment",
        "attachment": { "type": "queued_command", "prompt": "Change src/lamp.txt too" },
    });
    assert_eq!(read(Agent::Claude, &[queued]), (false, false, false, true));

    let state = json!({ "type": "world_state", "payload": { "status": "M src/lamp.txt" } });
    let item = |item: Value| json!({ "type": "response_item", "payload": item });
    let rules = item(json!({
        "type": "message", "role": "developer", "content": "End with git commit",
    }));
    let answer = item(json!({ "type": "custom_tool_call_output", "output": "M src/lamp.txt" }));
    assert_eq!(read(Agent::Codex, &[state, rules, answer]), nothing);
    let patch = item(json!({
        "type": "custom_tool_call", "name": "exec",
        "input": "apply_patch <<E\n*** Update File: /x/shop-door/a.rs\nE",
    }));
    assert_eq!(read(Agent::Codex, &[patch]), (true, false, false, false));
}

#[test]
fn several_calls_in_one_step_of_antigravity_are_told_apart() {
    let step = |calls: Value| json!({ "type": "PLANNER_RESPONSE", "source": "MODEL", "content": "On it", "tool_calls": calls });
    let reads = json!({ "name": "read_file", "args": { "Path": "/x/shop-door/a.rs" } });
    let edits = |path: &str| json!({ "name": "edit_file", "args": { "Path": path, "Edits": [] } });
    let read = |calls: Value| read(Agent::Antigravity, &[step(calls)]);
    let elsewhere = json!([reads, edits("/x/shop/b.rs")]);
    assert_eq!(read(elsewhere), (false, true, false, false));
    let here = json!([edits("/x/shop-door/a.rs")]);
    assert_eq!(read(here), (true, false, false, false));
    let runs = json!([{
        "name": "run_command", "args": { "CommandLine": "cd /x/shop-door && git commit -qam x" },
    }]);
    assert_eq!(read(runs), (true, false, true, false));
}
