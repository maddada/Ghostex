//! Two computers are two clones of one repository.

use super::*;

struct Two {
    _all: tempfile::TempDir,
    old: PathBuf,
    new: PathBuf,
}

fn run_git(at: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .current_dir(at)
        .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
        .args([
            "-c",
            "init.defaultBranch=main",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .output()
        .expect("git runs");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn write(folder: &Path, name: &str, text: &str) {
    let path = folder.join(name);
    std::fs::create_dir_all(path.parent().expect("a folder")).expect("folder");
    std::fs::write(path, text).expect("written");
}

fn read(folder: &str, name: &str) -> Option<String> {
    std::fs::read_to_string(Path::new(folder).join(name)).ok()
}

impl Two {
    fn new() -> Self {
        let all = tempfile::tempdir().expect("folder");
        let at = std::fs::canonicalize(all.path()).expect("real path");
        let hub = at.join("hub.git");
        std::fs::create_dir_all(&hub).expect("hub");
        run_git(&hub, &["init", "-q", "--bare"]);
        let first = at.join("first");
        run_git(&at, &["clone", "-q", "hub.git", "first"]);
        run_git(&first, &["checkout", "-q", "-B", "main"]);
        write(&first, "door.txt", "one\ntwo\nthree\n");
        write(&first, "old.txt", "goes\n");
        write(&first, ".gitignore", "target/\n.env\nnotes.local\n");
        run_git(&first, &["add", "-A"]);
        run_git(&first, &["commit", "-q", "-m", "Base"]);
        run_git(&first, &["push", "-q", "origin", "main"]);
        run_git(&hub, &["symbolic-ref", "HEAD", "refs/heads/main"]);
        for name in ["old/shop", "new/shop"] {
            std::fs::create_dir_all(at.join(name).parent().expect("parent")).expect("folder");
            run_git(&at, &["clone", "-q", "hub.git", name]);
        }
        Self {
            old: at.join("old/shop"),
            new: at.join("new/shop"),
            _all: all,
        }
    }

    /// The worker's worktree on the old computer, with every kind of change.
    fn work(&self) -> PathBuf {
        let folder = self.old.parent().expect("parent").join("shop-door");
        let path = folder.to_string_lossy().into_owned();
        run_git(
            &self.old,
            &["worktree", "add", "-q", "-b", "fix/door", &path],
        );
        write(&folder, "door.txt", "one\n2\nthree\n");
        run_git(&folder, &["commit", "-qam", "Not pushed"]);
        write(&folder, "staged.txt", "staged\n");
        run_git(&folder, &["add", "staged.txt"]);
        write(&folder, "door.txt", "one\n2\n3\n");
        write(&folder, "new file.txt", "new, never added\n");
        std::fs::remove_file(folder.join("old.txt")).expect("removed");
        write(&folder, ".env", "KEY=secret\n");
        folder
    }

    fn moved(&self, folder: &Path) -> (Place, Here) {
        let mut place = look(folder, true).expect("it can go").expect("something");
        take(&mut place).expect("read");
        let have = has(&self.new, &place.known);
        let bundle = bundle(&place, &have).expect("bundled");
        unpack(&self.new, &place, &bundle).expect("arrived");
        let here = make(&self.new, &place, "Laptop", false).expect("made");
        (place, here)
    }
}

#[test]
fn everything_of_a_worktree_comes_and_what_was_not_committed_is_not_committed_again() {
    let two = Two::new();
    let folder = two.work();
    let before = run_git(&folder, &["status", "--porcelain"]);
    let (place, here) = two.moved(&folder);
    assert_eq!(here.branch, "fix/door");
    assert_eq!(read(&here.path, "door.txt").as_deref(), Some("one\n2\n3\n"));
    assert_eq!(read(&here.path, "staged.txt").as_deref(), Some("staged\n"));
    let new = read(&here.path, "new file.txt");
    assert_eq!(new.as_deref(), Some("new, never added\n"));
    assert_eq!(read(&here.path, "old.txt"), None);
    let there = Path::new(&here.path);
    assert_eq!(run_git(there, &["log", "-1", "--format=%s"]), "Not pushed");
    assert_eq!(run_git(there, &["rev-parse", "HEAD"]), place.head);
    let status = run_git(there, &["status", "--porcelain"]);
    for line in ["door.txt", "staged.txt", "new file.txt", "old.txt"] {
        assert!(status.contains(line), "{line} is open there: {status}");
    }
    // The private file stays and is named, and the old folder is as it was.
    assert_eq!(read(&here.path, ".env"), None);
    assert!(
        place.left_out.iter().any(|left| left.contains(".env")),
        "{:?}",
        place.left_out
    );
    assert_eq!(run_git(&folder, &["status", "--porcelain"]), before);
    assert!(is_unchanged(&place));
}

#[test]
fn a_folder_that_changed_after_it_was_read_is_found() {
    let two = Two::new();
    let folder = two.work();
    let (place, _) = two.moved(&folder);
    write(&folder, "new file.txt", "written on\n");
    assert!(!is_unchanged(&place));
    write(&folder, "new file.txt", "new, never added\n");
    assert!(is_unchanged(&place));
    run_git(&folder, &["checkout", "-q", "-b", "other"]);
    assert!(!is_unchanged(&place));
}

#[test]
fn coming_back_goes_on_in_the_folder_it_left() {
    let two = Two::new();
    let folder = two.work();
    let (place, here) = two.moved(&folder);
    let left = Here::left_behind(&place);
    let there = PathBuf::from(&here.path);
    run_git(&there, &["add", "-A"]);
    run_git(&there, &["commit", "-q", "-m", "On the new one"]);
    write(&there, "door.txt", "one\n2\n3\nfour\n");

    let mut back = look(&there, true).expect("can go").expect("something");
    take(&mut back).expect("read");
    let bundle = bundle(&back, &has(&two.old, &back.known)).expect("bundled");
    unpack(&two.old, &back, &bundle).expect("arrived");
    let now = bring_to(&left, &back).expect("goes on");
    assert_eq!(now.path, folder.to_string_lossy());
    assert_eq!(
        read(&now.path, "door.txt").as_deref(),
        Some("one\n2\n3\nfour\n")
    );
    assert_eq!(
        run_git(&folder, &["log", "-1", "--format=%s"]),
        "On the new one"
    );
    assert_eq!(run_git(&folder, &["status", "--porcelain"]), "M door.txt");
    assert_eq!(read(&now.path, ".env").as_deref(), Some("KEY=secret\n"));
}

#[test]
fn a_folder_that_was_worked_on_since_is_left_alone() {
    let two = Two::new();
    let folder = two.work();
    let (place, here) = two.moved(&folder);
    let left = Here::left_behind(&place);
    write(&folder, "door.txt", "someone else was here\n");
    let there = PathBuf::from(&here.path);
    run_git(&there, &["commit", "-qam", "On the new one"]);

    let mut back = look(&there, true).expect("can go").expect("something");
    take(&mut back).expect("read");
    let bundle = bundle(&back, &has(&two.old, &back.known)).expect("bundled");
    unpack(&two.old, &back, &bundle).expect("arrived");
    assert!(bring_to(&left, &back).is_err());
    let text = std::fs::read_to_string(folder.join("door.txt")).expect("read");
    assert_eq!(text, "someone else was here\n");
    assert_eq!(
        run_git(&folder, &["log", "-1", "--format=%s"]),
        "Not pushed"
    );

    let beside = make(&two.old, &back, "Studio PC", true).expect("beside it");
    assert_eq!(beside.branch, "fix/door-from-studio-pc");
    assert_ne!(beside.path, folder.to_string_lossy());
    assert_eq!(
        read(&beside.path, "door.txt").as_deref(),
        Some("one\n2\n3\n")
    );
}

#[test]
fn a_branch_with_other_commits_there_keeps_the_worker_here() {
    let two = Two::new();
    let folder = two.work();
    run_git(&two.new, &["checkout", "-q", "-b", "fix/door"]);
    write(&two.new, "door.txt", "another way\n");
    run_git(&two.new, &["commit", "-qam", "Another way"]);
    run_git(&two.new, &["checkout", "-q", "main"]);
    let mut place = look(&folder, true).expect("can go").expect("something");
    take(&mut place).expect("read");
    let bundle = bundle(&place, &has(&two.new, &place.known)).expect("bundled");
    unpack(&two.new, &place, &bundle).expect("arrived");
    let why = make(&two.new, &place, "Laptop", false).expect_err("stays");
    assert!(why.contains("other commits"), "{why}");
    assert_eq!(
        run_git(&two.new, &["log", "-1", "--format=%s", "fix/door"]),
        "Another way"
    );
}

#[test]
fn a_new_folder_nobody_used_goes_away_again_and_a_used_one_stays() {
    let two = Two::new();
    let folder = two.work();
    let (_, here) = two.moved(&folder);
    write(Path::new(&here.path), "mine.txt", "work\n");
    remove(&two.new, &here);
    assert!(Path::new(&here.path).is_dir());
    std::fs::remove_file(Path::new(&here.path).join("mine.txt")).expect("removed");
    remove(&two.new, &here);
    assert!(!Path::new(&here.path).exists());
    assert_eq!(run_git(&two.new, &["branch", "--list", "fix/door"]), "");
}

#[test]
fn what_git_is_in_the_middle_of_keeps_a_worker_here() {
    let two = Two::new();
    let folder = two.work();
    let why = |folder: &Path| look(folder, true).expect_err("stays");
    let own = run_git(
        &folder,
        &["rev-parse", "--path-format=absolute", "--git-dir"],
    );
    let own = PathBuf::from(own);
    write(&own, "index.lock", "");
    assert!(why(&folder).contains("lock"), "{}", why(&folder));
    std::fs::remove_file(own.join("index.lock")).expect("removed");
    let head = run_git(&folder, &["rev-parse", "HEAD"]);
    write(&own, "MERGE_HEAD", &format!("{head}\n"));
    assert!(why(&folder).contains("merge"), "{}", why(&folder));
    std::fs::remove_file(own.join("MERGE_HEAD")).expect("removed");
    assert!(look(&folder, true).expect("can go").is_some());
    run_git(&folder, &["checkout", "-q", "--detach"]);
    assert!(why(&folder).contains("no branch"), "{}", why(&folder));
}

#[test]
fn a_repository_inside_with_work_of_its_own_keeps_a_worker_here() {
    let two = Two::new();
    let folder = two.work();
    let inner = folder.join("tools/inner");
    let hub = two.old.parent().and_then(Path::parent).expect("top");
    let hub = hub.join("hub.git").to_string_lossy().into_owned();
    run_git(&folder, &["clone", "-q", &hub, "tools/inner"]);
    let place = look(&folder, true).expect("pushed").expect("something");
    assert!(place
        .left_out
        .iter()
        .any(|left| left.contains("tools/inner")));
    write(&inner, "door.txt", "open work\n");
    let why = look(&folder, true).expect_err("stays");
    assert!(why.contains("tools/inner"), "{why}");
    run_git(&inner, &["commit", "-qam", "Only here"]);
    let why = look(&folder, true).expect_err("stays");
    assert!(why.contains("aren't pushed"), "{why}");
}

#[test]
fn a_clean_folder_whose_work_is_merged_has_nothing_to_bring() {
    let two = Two::new();
    let folder = two.old.parent().expect("parent").join("shop-look");
    let path = folder.to_string_lossy().into_owned();
    run_git(&two.old, &["worktree", "add", "-q", "-b", "look", &path]);
    assert!(look(&folder, false).expect("can go").is_none());
    assert!(look(&folder, true).expect("can go").is_some());
    write(&folder, "door.txt", "changed\n");
    assert!(look(&folder, false).expect("can go").is_some());
}

#[cfg(target_os = "linux")]
#[test]
fn a_command_in_the_folder_is_named_and_a_shell_is_not() {
    let two = Two::new();
    let folder = two.work();
    assert_eq!(still_works_in(&[&folder]), None);
    let mut runs = std::process::Command::new("sleep")
        .arg("30")
        .current_dir(&folder)
        .spawn()
        .expect("runs");
    let mut found = None;
    for _ in 0..50 {
        found = still_works_in(&[&folder]);
        if found.as_deref() == Some("sleep") {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let _ = runs.kill();
    let _ = runs.wait();
    assert_eq!(found.as_deref(), Some("sleep"));
}

/// The worker goes on in `there` and comes back: its state, unpacked on the old computer.
fn comes_back(two: &Two, there: &str) -> Place {
    let mut back = look(Path::new(there), true)
        .expect("can go")
        .expect("something");
    take(&mut back).expect("read");
    let bundle = bundle(&back, &has(&two.old, &back.known)).expect("bundled");
    unpack(&two.old, &back, &bundle).expect("arrived");
    back
}

/// Everything in a folder and what git says of it.
fn state_of(folder: &Path) -> Vec<String> {
    let mut all = vec![
        run_git(folder, &["log", "-1", "--format=%H %D"]),
        run_git(folder, &["status", "--porcelain", "--ignored"]),
    ];
    let files = run_git(folder, &["ls-files", "-co"]);
    for name in files.lines() {
        let text = std::fs::read_to_string(folder.join(name)).ok();
        all.push(format!("{name}: {text:?}"));
    }
    all
}

#[test]
fn a_file_git_ignores_is_never_overwritten() {
    let two = Two::new();
    let folder = two.work();
    let (place, here) = two.moved(&folder);
    let left = Here::left_behind(&place);
    write(&folder, "notes.local", "only here\n");
    let there = Path::new(&here.path);
    write(there, "notes.local", "from the new one\n");
    run_git(there, &["add", "-f", "notes.local"]);
    run_git(there, &["commit", "-q", "-m", "Notes"]);
    let back = comes_back(&two, &here.path);
    let before = state_of(&folder);
    let why = bring_to(&left, &back).expect_err("left alone");
    assert!(why.contains("notes.local"), "{why}");
    assert_eq!(state_of(&folder), before);
    let beside = make(&two.old, &back, "Studio PC", true).expect("beside it");
    assert_eq!(
        read(&beside.path, "notes.local").as_deref(),
        Some("from the new one\n")
    );

    // A file where a folder goes is in the way too.
    let folder = two.old.parent().expect("parent").join("shop-notes");
    let path = folder.to_string_lossy().into_owned();
    run_git(
        &two.old,
        &["worktree", "add", "-q", "-b", "fix/notes", &path],
    );
    write(&folder, "door.txt", "changed\n");
    let (place, here) = two.moved(&folder);
    write(&folder, "target", "a file of the user's\n");
    let there = Path::new(&here.path);
    write(there, "target/list.txt", "kept in git\n");
    run_git(there, &["add", "-f", "target/list.txt"]);
    run_git(there, &["commit", "-q", "-m", "List"]);
    let back = comes_back(&two, &here.path);
    // `target/` ignores only a folder, so this one is seen as a change.
    assert!(bring_to(&Here::left_behind(&place), &back).is_err());
    assert_eq!(
        read(&path, "target").as_deref(),
        Some("a file of the user's\n")
    );
}

#[test]
fn a_private_file_changed_since_stays_as_it_is() {
    let two = Two::new();
    let folder = two.work();
    run_git(&folder, &["add", "-f", ".env"]);
    run_git(&folder, &["commit", "-q", "-m", "Settings", ".env"]);
    let (place, here) = two.moved(&folder);
    let left = Here::left_behind(&place);
    write(&folder, ".env", "KEY=mine\n");
    let there = Path::new(&here.path);
    write(there, "door.txt", "On the new one\n");
    let back = comes_back(&two, &here.path);
    let now = bring_to(&left, &back).expect("goes on");
    assert_eq!(read(&now.path, ".env").as_deref(), Some("KEY=mine\n"));
    assert_eq!(
        read(&now.path, "door.txt").as_deref(),
        Some("On the new one\n")
    );

    // Changed on both: this computer's stays, and nothing else moves either.
    let left = Here::left_behind(&{
        let mut again = look(&folder, true).expect("can go").expect("something");
        take(&mut again).expect("read");
        again
    });
    write(there, ".env", "KEY=other\n");
    run_git(there, &["commit", "-q", "-am", "Other settings"]);
    let back = comes_back(&two, &here.path);
    let before = state_of(&folder);
    let why = bring_to(&left, &back).expect_err("left alone");
    assert!(why.contains(".env"), "{why}");
    assert_eq!(state_of(&folder), before);
}

#[test]
fn a_folder_that_could_not_be_filled_is_as_before() {
    let two = Two::new();
    let folder = two.work();
    let (place, here) = two.moved(&folder);
    let left = Here::left_behind(&place);
    let there = Path::new(&here.path);
    write(there, "deep/er/new.txt", "added\n");
    write(there, "door.txt", "other\n");
    std::fs::remove_file(there.join("staged.txt")).expect("removed");
    run_git(there, &["add", "-A"]);
    run_git(there, &["commit", "-q", "-m", "On the new one"]);
    let mut back = comes_back(&two, &here.path);
    // As on a disk where two names are one file: what git reads back is something else.
    back.tree = place.tree.clone();
    let before = state_of(&folder);
    let why = bring_to(&left, &back).expect_err("doesn't fit");
    assert!(why.contains("don't fit"), "{why}");
    assert_eq!(state_of(&folder), before);
    assert!(!folder.join("deep").exists());

    // A new one goes again, with its branch.
    let beside = |two: &Two| {
        std::fs::read_dir(two.old.parent().expect("parent"))
            .expect("folder")
            .count()
    };
    let (folders, branches) = (beside(&two), run_git(&two.old, &["branch", "--list"]));
    make(&two.old, &back, "Studio PC", true).expect_err("doesn't fit");
    assert_eq!(beside(&two), folders);
    assert_eq!(run_git(&two.old, &["branch", "--list"]), branches);
}

#[test]
fn commits_that_are_only_here_are_counted() {
    let two = Two::new();
    let long_ago = std::time::UNIX_EPOCH;
    let count = |places: &[Place]| only_here(&two.old, long_ago, places).expect("counted");
    assert_eq!(count(&[]), 0);
    write(&two.old, "door.txt", "on main\n");
    run_git(&two.old, &["commit", "-qam", "On main"]);
    assert_eq!(count(&[]), 1);
    // A worktree made from there brings it along.
    let folder = two.work();
    let place = look(&folder, true).expect("can go").expect("something");
    assert_eq!(count(&[place]), 0);
    let later = std::time::SystemTime::now() + std::time::Duration::from_secs(3600);
    assert_eq!(only_here(&two.old, later, &[]), Ok(0));
    run_git(&two.old, &["push", "-q", "origin", "main"]);
    assert_eq!(count(&[]), 0);
}

#[test]
fn a_file_that_could_not_be_put_back_is_named() {
    let two = Two::new();
    let folder = two.work();
    run_git(&folder, &["add", "-A"]);
    run_git(&folder, &["commit", "-q", "-m", "Before"]);
    let before = run_git(&folder, &["rev-parse", "HEAD"]);
    write(&folder, "door.txt", "after\n");
    write(&folder, "lamp.txt", "after\n");
    run_git(&folder, &["add", "-A"]);
    run_git(&folder, &["commit", "-q", "-m", "After"]);
    let after = run_git(&folder, &["rev-parse", "HEAD"]);
    let change = Change::between(&folder, &before, &after).expect("compared");
    // Half written on a full disk.
    write(&folder, "door.txt", "aft");
    let why = change.take_back(&folder).expect_err("one is left");
    assert!(why.contains("door.txt") && why.contains(&before), "{why}");
    assert!(!why.contains("lamp.txt"), "{why}");
    assert!(!folder.join("lamp.txt").exists());
}

#[test]
fn a_private_file_that_was_added_stays_too() {
    let two = Two::new();
    let folder = two.work();
    write(&folder, ".env.local", "KEY=mine\n");
    run_git(&folder, &["add", "-f", ".env", ".env.local"]);
    write(&folder, "shop.pem", "a key\n");
    run_git(&folder, &["add", "-N", "shop.pem"]);
    write(&folder, "door.txt", "staged and nothing else\n");
    run_git(&folder, &["add", "door.txt"]);
    let names = changed(&folder).expect("listed");
    let is = |name: &str, known: bool| names.contains(&(name.to_string(), known));
    assert!(is(".env", false) && is("staged.txt", false), "{names:?}");
    assert!(is("door.txt", true) && is("old.txt", true), "{names:?}");
    assert!(
        is("new file.txt", false) && is("shop.pem", false),
        "{names:?}"
    );
    let (place, here) = two.moved(&folder);
    assert_eq!(read(&here.path, ".env"), None);
    assert_eq!(read(&here.path, ".env.local"), None);
    assert_eq!(read(&here.path, "shop.pem"), None);
    let kept = run_git(&two.new, &["ls-tree", "-r", "--name-only", &place.kept]);
    assert!(
        !kept.contains(".env") && !kept.contains("shop.pem"),
        "{kept}"
    );
    assert_eq!(
        read(&here.path, "door.txt").as_deref(),
        Some("staged and nothing else\n")
    );
    // The user's own index is as it was.
    let staged = run_git(&folder, &["diff", "--cached", "--name-only"]);
    assert!(staged.contains(".env"), "{staged}");
}
