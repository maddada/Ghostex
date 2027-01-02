use super::*;

const ROOT: &str = r"c:\users\a\appdata\local\ghostex";
const APP: &str = r"c:\users\a\appdata\local\ghostex\current\ghostex-gpui-runtime.exe";
const SSH: &str = r"c:\windows\system32\openssh\ssh.exe";
const SHELL: &str = r"c:\windows\system32\cmd.exe";
const SETUP: &str = r"c:\users\a\downloads\ghostex-setup.exe";
const OWN: u32 = 900;

fn program(pid: u32, parent: u32, started: u64, executable: &str) -> Program {
    Program {
        pid,
        parent: Some(parent),
        started,
        executable: Some(executable.to_string()),
        name: executable.rsplit('\\').next().unwrap().to_string(),
    }
}

fn planned(programs: &[Program]) -> (Vec<u32>, Vec<u32>) {
    let plan = plan(programs, ROOT, SSH, OWN, false);
    let mut ours: Vec<u32> = plan.started_by_ghostex.into_keys().collect();
    ours.sort();
    (plan.running_from, ours)
}

#[test]
fn an_update_spares_a_retained_terminal_and_its_children_even_when_the_app_started_it() {
    let programs = [
        program(10, 1, 100, APP),
        program(
            11,
            10,
            101,
            r"c:\users\a\appdata\local\ghostexdata\running-programs\1\wmx.exe",
        ),
        program(12, 11, 102, SHELL),
        program(13, 12, 103, SSH),
        program(
            14,
            12,
            104,
            r"c:\users\a\appdata\local\ghostex\current\resources\native\gxserver.exe",
        ),
        program(15, 12, 105, APP),
    ];
    let update = plan(&programs, ROOT, SSH, OWN, true);
    assert_eq!(update.running_from, [10, 14, 15]);
    assert!(update.started_by_ghostex.is_empty());
}

#[test]
fn what_the_app_started_is_ghostex_s() {
    let programs = [
        program(10, 1, 100, APP),
        program(11, 10, 101, SSH),
        program(12, 11, 102, SHELL),
        program(OWN, 1, 200, SETUP),
    ];
    assert_eq!(planned(&programs), (vec![10], vec![11, 12]));
}

#[test]
fn a_tunnel_whose_app_is_gone_is_ghostex_s() {
    // 51472 is gone; 60 has since been given to a program newer than the tunnel.
    let programs = [
        program(20, 51472, 100, SSH),
        program(21, 60, 100, SSH),
        program(22, 21, 101, SHELL),
        program(60, 1, 150, SHELL),
    ];
    assert_eq!(planned(&programs), (vec![], vec![20, 21, 22]));
}

#[test]
fn the_user_s_own_programs_are_not() {
    let programs = [
        program(30, 1, 100, SHELL),
        program(31, 30, 101, SSH),
        // Another ssh, and a folder whose name only starts the same.
        program(32, 51472, 100, r"c:\program files\git\usr\bin\ssh.exe"),
        program(33, 1, 100, r"c:\users\a\appdata\local\ghostexdata\x.exe"),
    ];
    assert_eq!(planned(&programs), (vec![], vec![]));
}

#[test]
fn setup_and_the_terminal_it_was_started_from_are_left_alone() {
    let programs = [
        program(10, 1, 100, APP),
        program(40, 10, 101, SHELL),
        program(OWN, 40, 102, SETUP),
        program(41, 10, 101, SSH),
    ];
    assert_eq!(planned(&programs), (vec![10], vec![41]));
}

#[test]
fn a_loop_of_parents_ends() {
    let programs = [program(50, 51, 100, SHELL), program(51, 50, 100, SHELL)];
    assert_eq!(planned(&programs), (vec![], vec![]));
}

#[test]
fn the_error_names_who_holds_the_folder() {
    let text = |names: &[&str]| {
        let names: Vec<String> = names.iter().map(|name| name.to_string()).collect();
        in_use_text(&names, Path::new("F"))
    };
    let end = "or restart Windows, then run Setup again";
    assert_eq!(
        text(&[]),
        format!("Another program is using files in F. Close it {end}")
    );
    assert_eq!(
        text(&["ssh.exe"]),
        format!("ssh.exe is using files in F. Close it {end}")
    );
    assert_eq!(
        text(&["a.exe", "b.exe", "c.exe"]),
        format!("a.exe, b.exe and c.exe are using files in F. Close them {end}")
    );
    assert_eq!(
        text(&["a.exe", "b.exe", "c.exe", "d.exe", "e.exe"]),
        format!("a.exe, b.exe, c.exe and 2 more are using files in F. Close them {end}")
    );
}

#[cfg(target_os = "windows")]
mod on_windows {
    use super::super::*;
    use std::{
        cell::RefCell,
        fs,
        path::PathBuf,
        process::{Child, Command, Stdio},
        time::Duration,
    };

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let folder =
                std::env::temp_dir().join(format!("gx-setup-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&folder);
            fs::create_dir_all(folder.join("current")).unwrap();
            fs::write(folder.join("current").join("app.txt"), "app").unwrap();
            Self(folder)
        }

        fn current(&self) -> PathBuf {
            self.0.join("current")
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    struct Ended(Child);

    impl Drop for Ended {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    fn holder_names(folder: &std::path::Path) -> Vec<String> {
        let mut names: Vec<String> = programs_holding(folder)
            .into_iter()
            .map(|program| program.name.to_lowercase())
            .collect();
        names.sort();
        names
    }

    /// The bug itself: Windows' ssh, whose starter is gone, working in `current`, with a program of its own there too.
    #[test]
    fn a_leftover_tunnel_no_longer_blocks_the_rename() {
        let folder = Folder::new("leftover");
        let script = format!(
            "Start-Process -WindowStyle Hidden -WorkingDirectory '{}' -FilePath \"$env:SystemRoot\\System32\\OpenSSH\\ssh.exe\" -ArgumentList '-N','-o','ProxyCommand=\"ping -n 120 127.0.0.1\"','nowhere.invalid'",
            folder.current().display()
        );
        let started = Command::new("powershell.exe")
            .args(["-NoProfile", "-Command", &script])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .status()
            .unwrap();
        assert!(started.success());
        std::thread::sleep(Duration::from_secs(1));
        assert!(holder_names(&folder.0).contains(&"ssh.exe".to_string()));
        let moved = folder.0.with_extension("moved");
        assert!(fs::rename(&folder.0, &moved).is_err());

        let lines = RefCell::new(Vec::new());
        stop_programs_using(
            &folder.0,
            &folder.0,
            &|line| lines.borrow_mut().push(line.to_string()),
            false,
        );

        assert_eq!(holder_names(&folder.0), Vec::<String>::new());
        fs::rename(&folder.0, &moved).unwrap();
        fs::rename(&moved, &folder.0).unwrap();
        assert!(lines.borrow().iter().any(|line| line.contains("ssh.exe")));
    }

    /// The user's own program in the folder keeps running and is named.
    #[test]
    fn a_program_the_user_started_is_named_and_kept() {
        let folder = Folder::new("kept");
        let mut kept = Ended(
            Command::new("ping.exe")
                .args(["-n", "120", "127.0.0.1"])
                .current_dir(folder.current())
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .spawn()
                .unwrap(),
        );

        stop_programs_using(&folder.0, &folder.0, &|_| {}, false);

        assert!(matches!(kept.0.try_wait(), Ok(None)));
        assert_eq!(holder_names(&folder.0), vec!["ping.exe".to_string()]);
    }

    #[test]
    fn a_program_running_from_the_folder_is_stopped() {
        let folder = Folder::new("inside");
        let executable = folder.current().join("app.exe");
        let system = PathBuf::from(std::env::var_os("SystemRoot").unwrap());
        fs::copy(system.join(r"System32\ping.exe"), &executable).unwrap();
        let mut app = Ended(
            Command::new(&executable)
                .args(["-n", "120", "127.0.0.1"])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .spawn()
                .unwrap(),
        );

        stop_programs_using(&folder.0, &folder.current(), &|_| {}, false);

        assert!(matches!(app.0.try_wait(), Ok(Some(_))));
    }
}
