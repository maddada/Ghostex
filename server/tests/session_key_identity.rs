//! Whom the `ghostex` CLI speaks as, from the variables a session's processes inherit. The real
//! program calls a stand-in gxserver that notes the key of every call.
#![cfg(unix)]

use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    os::unix::fs::{symlink, PermissionsExt},
    path::Path,
    process::Command,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    thread,
};

const OWNER: &str = "the-token-file-of-the-user";
const SESSION: &str = "gxs_present";
const OLDER: &str = "gxs_value_of_an_older_session";
const FAR: &str = "the-token-of-another-computer";

/// One test at a time: a program one of them writes can't be started while another starts one too
/// ("Text file busy": the new process still holds the file open for writing).
static ALONE: Mutex<()> = Mutex::new(());

struct Computer {
    _alone: MutexGuard<'static, ()>,
    folder: tempfile::TempDir,
    port: u16,
    /// Who made each call, never the key itself: a failing test prints this.
    calls: Arc<Mutex<Vec<&'static str>>>,
    /// The addresses those calls went to.
    asked: Arc<Mutex<Vec<String>>>,
}

fn who(key: &str) -> &'static str {
    match key {
        OWNER => "user",
        SESSION => "session",
        OLDER => "older session",
        FAR => "user of another computer",
        _ => "unknown key",
    }
}

fn serve(stream: TcpStream, calls: &Mutex<Vec<&'static str>>, asked: &Mutex<Vec<String>>) {
    let mut reader = BufReader::new(stream);
    let mut first = String::new();
    let _ = reader.read_line(&mut first);
    let address = first.split(' ').nth(1).unwrap_or_default().to_string();
    let (mut length, mut caller) = (0, "nobody");
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            return;
        }
        let line = line.trim();
        if line.is_empty() {
            break;
        }
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        match name.to_ascii_lowercase().as_str() {
            "content-length" => length = value.trim().parse().unwrap_or(0),
            "authorization" => caller = who(value.trim().trim_start_matches("Bearer ")),
            _ => {}
        }
    }
    let _ = reader.read_exact(&mut vec![0; length]);
    asked.lock().unwrap().push(address);
    calls.lock().unwrap().push(caller);
    let body = r#"{"ok":true,"result":{"projects":[{"projectId":"P1","name":"one","path":"/"}],"sessions":[{"projectId":"P1","sessionId":"G2","globalRef":"S1:P1:G2","lifecycleState":"running","title":"two"}]}}"#;
    let _ = write!(
        reader.into_inner(),
        "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    );
}

impl Computer {
    fn new() -> Self {
        let alone = ALONE.lock().unwrap_or_else(PoisonError::into_inner);
        // Beside the build, so the program can be linked into it instead of copied.
        let folder = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
        fs::hard_link(
            env!("CARGO_BIN_EXE_gxserver"),
            folder.path().join("gxserver"),
        )
        .unwrap();
        symlink("gxserver", folder.path().join("ghostex")).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let calls = Arc::new(Mutex::new(Vec::new()));
        let noted = calls.clone();
        let asked = Arc::new(Mutex::new(Vec::new()));
        let addresses = asked.clone();
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                serve(stream, &noted, &addresses);
            }
        });
        let computer = Self {
            _alone: alone,
            folder,
            port,
            calls,
            asked,
        };
        let auth = computer.home().join("state/gxserver/auth");
        fs::create_dir_all(&auth).unwrap();
        fs::write(auth.join("token"), OWNER).unwrap();
        computer
    }

    fn home(&self) -> std::path::PathBuf {
        self.folder.path().join("ghostex-home")
    }

    fn key_file(&self) -> std::path::PathBuf {
        self.folder.path().join("session.key")
    }

    /// `program`, with nothing of the session this test may itself run in.
    fn command(&self, program: &Path) -> Command {
        let mut command = Command::new(program);
        command
            .current_dir(self.folder.path())
            .env_clear()
            .env("HOME", self.folder.path())
            .env("TMPDIR", self.folder.path())
            .env("PATH", "/usr/bin:/bin")
            .env("GHOSTEX_HOME", self.home())
            .env("GHOSTEX_GXSERVER_DEV_PORT", self.port.to_string());
        command
    }

    /// The calls that did more than read, since the last [`Self::forget`].
    fn acted(&self) -> Vec<String> {
        let reads = |address: &String| {
            ["/api/list", "/api/find", "/api/read", "/api/health"]
                .iter()
                .any(|read| address.starts_with(read))
        };
        let asked = self.asked.lock().unwrap();
        asked
            .iter()
            .filter(|address| !reads(address))
            .cloned()
            .collect()
    }

    fn forget(&self) {
        self.calls.lock().unwrap().clear();
        self.asked.lock().unwrap().clear();
    }

    /// Runs the CLI with only `variables` of a session; whether it succeeded, what it said, and who
    /// it called as.
    fn run(&self, args: &[&str], variables: &[(&str, &Path)]) -> (bool, String, Vec<&'static str>) {
        self.forget();
        let output = self
            .command(&self.folder.path().join("ghostex"))
            .args(args)
            .envs(variables.iter().copied())
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&output.stderr).into_owned();
        (
            output.status.success(),
            said,
            self.calls.lock().unwrap().clone(),
        )
    }
}

const CALL: &[&str] = &["autopilot", "status"];
const FILE: &str = "GHOSTEX_SESSION_TOKEN_FILE";
const VALUE: &str = "GHOSTEX_SESSION_TOKEN";
const IN_FILE: &str = "gxs_in-file";
const REFERENCE: &str = "GHOSTEX_GLOBAL_SESSION_REF";

#[test]
fn a_command_speaks_as_the_session_whose_key_it_holds() {
    let computer = Computer::new();
    let file = computer.key_file();
    fs::write(&file, SESSION).unwrap();
    for variables in [
        vec![(FILE, file.as_path())],
        vec![(FILE, file.as_path()), (VALUE, Path::new(IN_FILE))],
    ] {
        let (_, said, calls) = computer.run(CALL, &variables);
        assert!(
            !calls.is_empty() && calls.iter().all(|call| *call == "session"),
            "{calls:?} {said}"
        );
    }

    let (_, said, calls) = computer.run(CALL, &[(VALUE, Path::new(OLDER))]);
    assert!(
        !calls.is_empty() && calls.iter().all(|call| *call == "older session"),
        "{calls:?} {said}"
    );
}

/// What an ended session left running (a script, a server it started) must not become the user.
#[test]
fn a_command_of_an_ended_session_never_speaks_as_the_user() {
    let computer = Computer::new();
    let gone = computer.key_file();
    let in_folder = |name: &str| computer.folder.path().join(name);
    let (empty, closed, owners, marker) = (
        in_folder("empty"),
        in_folder("closed"),
        in_folder("owners"),
        in_folder("marker"),
    );
    fs::write(&empty, "").unwrap();
    fs::write(&closed, SESSION).unwrap();
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o0)).unwrap();
    symlink(computer.home().join("state/gxserver/auth/token"), &owners).unwrap();
    fs::write(&marker, IN_FILE).unwrap();
    // SAFETY: only reads this process's user id; root opens every file.
    let closed = if unsafe { libc::geteuid() } == 0 {
        &gone
    } else {
        &closed
    };
    for variables in [
        vec![(FILE, gone.as_path())],
        vec![(FILE, empty.as_path())],
        vec![(FILE, closed.as_path())],
        vec![(FILE, owners.as_path())],
        vec![(FILE, marker.as_path())],
        vec![(FILE, gone.as_path()), (REFERENCE, Path::new("S1:P1:G1"))],
        vec![(FILE, gone.as_path()), (VALUE, Path::new(OLDER))],
        vec![(FILE, gone.as_path()), (VALUE, Path::new(IN_FILE))],
        vec![(VALUE, Path::new(IN_FILE))],
        vec![
            (VALUE, Path::new(IN_FILE)),
            (REFERENCE, Path::new("S1:P1:G1")),
        ],
    ] {
        let (ok, said, calls) = computer.run(CALL, &variables);
        assert!(!ok && calls.is_empty(), "{calls:?} {said}");
        assert!(said.contains("has ended"), "{said}");
    }
}

/// GitHub #1356: a program that only inherited a session's names is not that session.
#[test]
fn inherited_names_without_a_key_prove_no_session() {
    let computer = Computer::new();
    for (name, value) in [
        ("ZMX_SESSION", "S1-P1-G1"),
        (REFERENCE, "S1:P1:G1"),
        (FILE, "/nonexistent/session.key"),
        (VALUE, IN_FILE),
    ] {
        let (ok, said, calls) = computer.run(&["agents", "whoami"], &[(name, Path::new(value))]);
        assert!(!ok, "{name} {said}");
        assert!(!calls.contains(&"session"), "{name} {calls:?}");
        assert!(!calls.contains(&"user"), "{name} {calls:?}");
    }
}

/// "As the user" is refused wherever a session's key is named, readable or not.
#[test]
fn sending_as_the_user_is_refused_with_a_sessions_key_file() {
    let computer = Computer::new();
    let file = computer.key_file();
    for written in [false, true] {
        if written {
            fs::write(&file, SESSION).unwrap();
        }
        let (ok, said, _) = computer.run(
            &["agents", "send", "--as-user", "S1:P1:G2", "hello"],
            &[(FILE, &file)],
        );
        assert!(!ok && said.contains(FILE), "{said}");
    }
    let (ok, said, _) = computer.run(
        &["agents", "send", "--as-user", "S1:P1:G2", "hello"],
        &[(VALUE, Path::new(IN_FILE))],
    );
    assert!(!ok && said.contains(VALUE), "{said}");
}

/// Another computer is asked with that computer's own key, so gxserver here never sees the call:
/// only the CLI can tell that an ended session makes it, and not the user.
#[test]
fn an_ended_session_reaches_no_other_computer_as_the_user() {
    let computer = Computer::new();
    let gone = computer.key_file();
    let far = format!("http://127.0.0.1:{}", computer.port);
    let send = |verb: &str, variables: &[(&str, &Path)]| {
        let args = [verb, "S1:P1:G2", "hello", "--server", &far, "--token", FAR];
        computer.run(&args, variables)
    };
    // Outside every session it goes, as the user's.
    let (_, said, _) = send("send-text", &[]);
    assert!(!computer.acted().is_empty(), "{said}");
    for verb in ["send-text", "send-message", "send-session-chat-message"] {
        for variables in [
            vec![(FILE, gone.as_path())],
            vec![(FILE, gone.as_path()), (VALUE, Path::new(IN_FILE))],
            vec![(VALUE, Path::new(IN_FILE))],
        ] {
            let (ok, said, _) = send(verb, &variables);
            let acted = computer.acted();
            assert!(!ok && acted.is_empty(), "{verb} {acted:?}");
            assert!(said.contains("has ended"), "{verb} {said}");
        }
    }
}

/// A stand-in for a session's terminal: `zmx run S1-P1-G1` with `script` in it, run by a shell
/// named `agent`.
#[cfg(target_os = "linux")]
fn in_a_pane(computer: &Computer, agent: &str, script: &str) -> (String, Vec<&'static str>) {
    let folder = computer.folder.path();
    for name in ["zmx", agent] {
        fs::copy("/bin/sh", folder.join(name)).unwrap();
    }
    fs::write(folder.join("run"), format!("./{agent} ./inner; exit\n")).unwrap();
    fs::write(folder.join("inner"), format!("{script}; exit\n")).unwrap();
    fs::write(computer.key_file(), SESSION).unwrap();
    computer.forget();
    let output = computer
        .command(&folder.join("zmx"))
        .args(["run", "S1-P1-G1"])
        .env("ZMX_SESSION", "S1-P1-G1")
        .env(REFERENCE, "S1:P1:G1")
        .env(FILE, computer.key_file())
        .env(VALUE, IN_FILE)
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&output.stderr).into_owned();
    (said, computer.calls.lock().unwrap().clone())
}

/// Taking the key's variable away inside a session must not make an agent the user.
#[cfg(target_os = "linux")]
#[test]
fn dropping_the_key_inside_a_session_never_makes_the_user() {
    let computer = Computer::new();
    for command in [
        "autopilot on",
        "clear-command S1:P1:G2",
        "compact-command S1:P1:G2",
        "agents send --as-user S1:P1:G2 hello",
        "send-session-chat-message S1:P1:G2 hello",
    ] {
        let script = format!("env -u {FILE} -u {VALUE} ./ghostex {command}");
        let (said, _) = in_a_pane(&computer, "claude", &script);
        let acted = computer.acted();
        assert!(acted.is_empty(), "{command} {acted:?}");
        assert!(
            said.contains("session token") || said.contains("--as-user is for your own terminal"),
            "{command} {said}"
        );
    }
}

/// GitHub #669: a Codex that hides Ghostex's variables from its commands still has them itself.
#[cfg(target_os = "linux")]
#[test]
fn a_command_of_a_codex_that_hides_the_key_takes_it_from_that_codex() {
    let computer = Computer::new();
    let hidden = format!(
        "env -u {FILE} -u {VALUE} -u {REFERENCE} -u ZMX_SESSION ./ghostex autopilot status"
    );
    let (said, calls) = in_a_pane(&computer, "codex", &hidden);
    assert_eq!(calls, ["session"], "{said}");
}

/// The host's channel secret keeps its agent from posing as the host, so the agent gets neither the
/// secret nor its file.
#[test]
fn a_host_takes_its_secret_file_and_hands_it_to_no_agent() {
    let computer = Computer::new();
    let folder = computer.folder.path();
    let (secret, seen) = (folder.join("host.secret"), folder.join("seen"));
    fs::write(&secret, "gxacp_test").unwrap();
    fs::write(computer.key_file(), SESSION).unwrap();
    // It notes whether the file is still there and the names it was given, never a value.
    let agent = "#!/bin/sh\n[ -e host.secret ] && echo LEFT >> seen\nenv | cut -d= -f1 >> seen\necho end >> seen\ncat > /dev/null\n";
    fs::write(folder.join("claude"), agent).unwrap();
    fs::set_permissions(folder.join("claude"), fs::Permissions::from_mode(0o755)).unwrap();
    let mut host = computer
        .command(&folder.join("ghostex"))
        .args(["acp-host", "--agent", "claude"])
        .env("PATH", format!("{}:/usr/bin:/bin", folder.display()))
        .env(REFERENCE, "S1:P1:G1")
        .env("GHOSTEX_SESSION_ID", "S1-P1-G1")
        .env(FILE, computer.key_file())
        .env(VALUE, IN_FILE)
        .env("GHOSTEX_ACP_CHANNEL_SECRET_FILE", &secret)
        .env(
            "GHOSTEX_GXSERVER_BASE_URL",
            format!("http://127.0.0.1:{}", computer.port),
        )
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let mut noted = String::new();
    for _ in 0..200 {
        noted = fs::read_to_string(&seen).unwrap_or_default();
        if noted.ends_with("end\n") && !secret.exists() {
            break;
        }
        thread::sleep(std::time::Duration::from_millis(50));
    }
    let _ = host.kill();
    let _ = host.wait();
    assert!(!secret.exists(), "the host left its secret's file");
    assert!(noted.contains(FILE) && noted.contains(VALUE), "{noted}");
    assert!(!noted.contains("GHOSTEX_ACP_CHANNEL_SECRET"), "{noted}");
}
