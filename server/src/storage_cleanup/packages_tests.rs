use super::*;

const A: &str = "11111111-1111-4111-8111-111111111111";
const B: &str = "22222222-2222-4222-8222-222222222222";
const C: &str = "33333333-3333-4333-8333-333333333333";
const D: &str = "44444444-4444-4444-8444-444444444444";

fn write(path: PathBuf) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, "12345").unwrap();
}

/// Folders are told apart by when they were made.
fn tick() {
    std::thread::sleep(Duration::from_millis(20));
}

/// Hours after the test's folders were made, so none counts as an install in progress.
fn later() -> SystemTime {
    SystemTime::now() + 3 * INSTALL_GRACE
}

fn retire(root: &Path, id: &str) -> PathBuf {
    tick();
    let folder = root.join("package/.retired-native").join(id);
    fs::create_dir_all(folder.join("new")).unwrap();
    for program in ["gxserver.exe", "wmx.exe", "build-identity.json"] {
        write(folder.join("previous").join(program));
    }
    folder
}

fn release(root: &Path, relative: &str) -> PathBuf {
    tick();
    let folder = root.join(relative);
    write(folder.join("bin/gxserver"));
    write(folder.join("bin/zmx"));
    folder
}

fn none_in_use(_names: &[&str]) -> Option<HashSet<String>> {
    Some(HashSet::new())
}

fn clean_windows(root: &Path) -> RemovedPackages {
    remove_packages(
        old_packages(retired_folders(root), later()),
        none_in_use,
        |_| true,
    )
}

#[test]
fn windows_keeps_the_package_and_the_one_before_it() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    write(root.join("package/bin/gxserver.exe"));
    let first = retire(root, A);
    let second = retire(root, B);
    let previous = retire(root, C);
    // The previous version's CLI link is retired right after its server.
    tick();
    let cli = root.join("package/.retired-native").join(D);
    write(cli.join("ghostex.exe"));

    let removed = clean_windows(root);
    assert!(!first.exists() && !second.exists());
    assert!(previous.join("previous/gxserver.exe").is_file());
    assert!(cli.join("ghostex.exe").is_file());
    assert!(root.join("package/bin/gxserver.exe").is_file());
    assert_eq!(removed.names.len(), 2);
    assert_eq!(
        removed.tally,
        Tally {
            files: 6,
            bytes: 30
        }
    );
    assert!(clean_windows(root).names.is_empty());
}

#[test]
fn an_install_in_progress_is_kept() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    retire(root, A);
    retire(root, B);
    assert!(old_packages(retired_folders(root), SystemTime::now()).is_empty());
    // A clock set back is no proof of age either.
    assert!(old_packages(retired_folders(root), SystemTime::UNIX_EPOCH).is_empty());
    assert_eq!(old_packages(retired_folders(root), later()).len(), 1);
}

#[test]
fn unknown_names_and_contents_are_kept() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let mine = retire(root, "my-backup");
    let unhyphenated = retire(root, "55555555555545558555555555555555");
    let with_notes = retire(root, A);
    write(with_notes.join("notes.txt"));
    let with_extra_program = retire(root, B);
    write(with_extra_program.join("previous/other.exe"));
    write(root.join("package/.retired-native/readme.txt"));
    retire(root, C);
    assert!(clean_windows(root).names.is_empty());
    for kept in [mine, unhyphenated, with_notes, with_extra_program] {
        assert!(kept.join("previous/gxserver.exe").is_file(), "{kept:?}");
    }
    assert!(root.join("package/.retired-native/readme.txt").is_file());
}

#[test]
fn packages_in_use_are_kept_and_nothing_goes_when_processes_cannot_be_listed() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let busy = retire(root, A);
    let free = retire(root, B);
    retire(root, C);
    let old = || old_packages(retired_folders(root), later());

    let unknown = remove_packages(old(), |_| None, |_| true);
    assert!(unknown.names.is_empty() && busy.exists() && free.exists());

    let removed = remove_packages(old(), |_| Some(HashSet::from([A.to_string()])), |_| true);
    assert_eq!(removed.names, [B]);
    assert_eq!(removed.in_use, 1);
    assert!(busy.join("previous/wmx.exe").is_file());
    assert!(!free.exists());
}

#[test]
fn a_package_with_a_locked_file_stays_whole_until_the_next_pass() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let locked = retire(root, A);
    let free = retire(root, B);
    retire(root, C);
    let lock = locked.join("previous/wmx.exe");
    let removed = remove_packages(
        old_packages(retired_folders(root), later()),
        none_in_use,
        |file| file != lock,
    );
    assert_eq!((removed.names.len(), removed.in_use), (1, 1));
    assert!(!free.exists());
    for program in ["gxserver.exe", "wmx.exe", "build-identity.json"] {
        assert!(locked.join("previous").join(program).is_file());
    }
    assert_eq!(clean_windows(root).names, [A]);
}

#[test]
fn only_exact_release_names_match() {
    for name in [
        format!("release-{A}"),
        "release-1754400000123456789".into(),
        "windows-app-1766500000-4242".into(),
    ] {
        assert!(is_release_name(&name), "{name}");
    }
    for name in [
        "release-",
        "release-note",
        "release-123",
        "releases",
        "current",
        "windows-app-",
        "windows-app-1766500000",
        "windows-app-1766500000-x",
        "14.1.0-0123456789ab",
    ] {
        assert!(!is_release_name(name), "{name}");
    }
}

#[cfg(unix)]
mod unix {
    use super::*;
    use std::os::unix::fs::symlink;

    fn clean_linux(root: &Path) -> RemovedPackages {
        remove_packages(
            old_packages(release_folders(root), later()),
            none_in_use,
            |_| true,
        )
    }

    #[test]
    fn linux_keeps_the_install_package_points_at_and_the_one_before_it() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let backup = release(root, &format!("package.backup.release-{A}"));
        let old = release(root, "releases/windows-app-1766500000-4242");
        let previous = release(root, &format!("releases/release-{B}"));
        let current = release(root, &format!("releases/release-{C}"));
        let mine = release(root, "releases/release-mine");
        // Broken off before its programs were unpacked: not a version to go back to.
        fs::create_dir_all(root.join(format!("releases/release-{D}"))).unwrap();
        symlink(&current, root.join("package")).unwrap();

        assert_eq!(clean_linux(root).names.len(), 2);
        assert!(!backup.exists() && !old.exists());
        for kept in [&previous, &current, &mine] {
            assert!(kept.join("bin/zmx").is_file(), "{kept:?}");
        }
    }

    /// Setup run again on an older release makes that one current.
    #[test]
    fn an_older_install_in_use_is_kept() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let current = release(root, &format!("releases/release-{A}"));
        let old = release(root, &format!("releases/release-{B}"));
        let newest = release(root, &format!("releases/release-{C}"));
        symlink(&current, root.join("package")).unwrap();
        clean_linux(root);
        assert!(current.exists() && newest.exists() && !old.exists());
    }

    #[test]
    fn nothing_goes_when_the_install_in_use_is_unknown() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        release(root, &format!("releases/release-{A}"));
        release(root, &format!("releases/release-{B}"));
        assert!(release_folders(root).is_empty());
        symlink(root.join("releases/gone"), root.join("package")).unwrap();
        assert!(release_folders(root).is_empty());
    }

    #[test]
    fn links_out_of_the_folder_are_left_alone() {
        let temp = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let root = temp.path();
        let target = retire(outside.path(), A);
        fs::create_dir_all(root.join("package/.retired-native")).unwrap();
        let link = root.join("package/.retired-native").join(A);
        symlink(&target, &link).unwrap();
        retire(root, B);
        assert!(clean_windows(root).names.is_empty());
        assert!(link.is_symlink() && target.join("previous/gxserver.exe").is_file());

        // The whole folder being a link, or the package itself.
        let linked = tempfile::tempdir().unwrap();
        retire(outside.path(), B);
        symlink(
            outside.path().join("package"),
            linked.path().join("package"),
        )
        .unwrap();
        assert!(retired_folders(linked.path()).is_empty());
        let linked = tempfile::tempdir().unwrap();
        release(outside.path(), &format!("releases/release-{A}"));
        release(outside.path(), &format!("releases/release-{B}"));
        symlink(
            outside.path().join("releases"),
            linked.path().join("releases"),
        )
        .unwrap();
        fs::create_dir(linked.path().join("package")).unwrap();
        assert!(release_folders(linked.path()).is_empty());

        // A link inside an old install goes; what it points at stays.
        let old = release(root, &format!("releases/release-{A}"));
        symlink(&target, old.join("elsewhere")).unwrap();
        release(root, &format!("releases/release-{B}"));
        assert_eq!(clean_linux(root).names.len(), 1);
        assert!(!old.exists() && target.join("previous/gxserver.exe").is_file());
    }

    #[test]
    fn a_hard_linked_program_counts_once() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let old = retire(root, A);
        fs::hard_link(old.join("previous/gxserver.exe"), old.join("ghostex.exe")).unwrap();
        retire(root, B);
        assert_eq!(
            clean_windows(root).tally,
            Tally {
                files: 4,
                bytes: 15
            }
        );
    }

    /// A process whose environment only names the release, as a session's agent has.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_running_session_keeps_the_release_it_was_given() {
        let name = format!("release-{}", uuid::Uuid::new_v4());
        let unused = format!("release-{}", uuid::Uuid::new_v4());
        let mut session = std::process::Command::new("sleep")
            .arg("60")
            .env(
                "GHOSTEX_CLI_EXECUTABLE",
                format!("/x/releases/{name}/bin/ghostex"),
            )
            .spawn()
            .unwrap();
        let used = names_in_use(&[&name, &unused]).unwrap();
        session.kill().unwrap();
        session.wait().unwrap();
        assert_eq!(used, HashSet::from([name]));
    }
}
