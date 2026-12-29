//! Whom the `ghostex` CLI speaks as, from the variables a session's processes inherit. The real
//! program calls a stand-in gxserver that notes the key of every call.
#![cfg(unix)]

use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    os::unix::fs::symlink,
    path::Path,
    process::Command,
    sync::{Arc, Mutex},
    thread,
};

const OWNER: &str = "the-token-file-of-the-user";
const SESSION: &str = "gxs_present";
const OLDER: &str = "gxs_value_of_an_older_session";

struct Computer {
    folder: tempfile::TempDir,
    port: u16,
    /// Who made each call, never the key itself: a failing test prints this.
    calls: Arc<Mutex<Vec<&'static str>>>,
}

fn who(key: &str) -> &'static str {
    match key {
        OWNER => "user",
        SESSION => "session",
        OLDER => "older session",
        _ => "unknown key",
    }
}

fn serve(stream: TcpStream, calls: &Mutex<Vec<&'static str>>) {
    let mut reader = BufReader::new(stream);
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
    calls.lock().unwrap().push(caller);
    let body = r#"{"ok":true,"result":{"sessions":[],"projects":[]}}"#;
    let _ = write!(
        reader.into_inner(),
        "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    );
}

impl Computer {
    fn new() -> Self {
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
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                serve(stream, &noted);
            }
        });
        let computer = Self {
            folder,
            port,
            calls,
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

    /// Runs the CLI with only `variables` of a session; whether it succeeded, what it said, and who
    /// it called as.
    fn run(&self, args: &[&str], variables: &[(&str, &Path)]) -> (bool, String, Vec<&'static str>) {
        self.calls.lock().unwrap().clear();
        let output = Command::new(self.folder.path().join("ghostex"))
            .args(args)
            .env_clear()
            .env("HOME", self.folder.path())
            .env("TMPDIR", self.folder.path())
            .env("PATH", "/usr/bin:/bin")
            .env("GHOSTEX_HOME", self.home())
            .env("GHOSTEX_GXSERVER_DEV_PORT", self.port.to_string())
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
const REFERENCE: &str = "GHOSTEX_GLOBAL_SESSION_REF";

#[test]
fn a_command_speaks_as_the_session_whose_key_it_holds() {
    let computer = Computer::new();
    let file = computer.key_file();
    fs::write(&file, SESSION).unwrap();
    let (_, said, calls) = computer.run(CALL, &[(FILE, &file)]);
    assert!(
        !calls.is_empty() && calls.iter().all(|call| *call == "session"),
        "{calls:?} {said}"
    );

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
    for variables in [
        vec![(FILE, gone.as_path())],
        vec![(FILE, gone.as_path()), (REFERENCE, Path::new("S1:P1:G1"))],
        vec![(FILE, gone.as_path()), (VALUE, Path::new(OLDER))],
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
    ] {
        let (ok, said, calls) = computer.run(&["agents", "whoami"], &[(name, Path::new(value))]);
        assert!(!ok, "{name} {said}");
        assert!(!calls.contains(&"session"), "{name} {calls:?}");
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
}
