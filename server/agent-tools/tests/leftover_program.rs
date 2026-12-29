//! A connector's program never outlives its chat (CDXC:Connectors 2026-12-28 in
//! src/relay_program.rs), however the relay in between ends.
#![cfg(unix)]

use std::io::Write;
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::time::{Duration, Instant};

/// Takes no notice of its closed input or of a request to stop, like the program it starts.
const STUBBORN: &str =
    r#"trap '' TERM INT HUP; sleep 600 & echo $$ $! > "$1"; while :; do sleep 1; done"#;
/// Ends when it is asked to, and says so.
const POLITE: &str =
    r#"trap 'echo told >> "$1"; exit' TERM; echo $$ > "$1"; while :; do sleep 0.1; done"#;

struct Relay {
    process: Child,
    input: Option<ChildStdin>,
    folder: tempfile::TempDir,
}

impl Relay {
    fn start(program: &str) -> Relay {
        let folder = tempfile::tempdir().unwrap();
        let mut process = Command::new(env!("CARGO_BIN_EXE_ghostex-mcp"))
            .args(["connectors", "relay", "--name", "test", "--lists"])
            .arg(folder.path())
            .args(["--", "/bin/sh", "-c", program, "sh"])
            .arg(folder.path().join("said"))
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let mut input = process.stdin.take().unwrap();
        writeln!(
            input,
            r#"{{"jsonrpc":"2.0","id":1,"method":"initialize","params":{{}}}}"#
        )
        .unwrap();
        Relay {
            process,
            input: Some(input),
            folder,
        }
    }

    fn said(&self) -> String {
        std::fs::read_to_string(self.folder.path().join("said")).unwrap_or_default()
    }

    /// The program's own process and the one it started.
    fn programs(&self) -> Vec<i32> {
        assert!(within(10, || self.said().ends_with('\n')));
        let said = self.said();
        said.split_whitespace()
            .map(|pid| pid.parse().unwrap())
            .collect()
    }

    fn signal(&self, signal: libc::c_int) {
        // SAFETY: a plain system call on this test's own child.
        unsafe { libc::kill(self.process.id() as i32, signal) };
    }
}

impl Drop for Relay {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

fn within(seconds: u64, done: impl Fn() -> bool) -> bool {
    let start = Instant::now();
    while !done() {
        if start.elapsed() > Duration::from_secs(seconds) {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    true
}

fn runs(pid: i32) -> bool {
    // One that ended and waits to be collected runs no more.
    let ended = std::fs::read_to_string(Path::new("/proc").join(pid.to_string()).join("stat"))
        .is_ok_and(|stat| {
            stat.rsplit(") ")
                .next()
                .is_some_and(|rest| rest.starts_with('Z'))
        });
    // SAFETY: signal 0 only asks whether the process is there.
    !ended && unsafe { libc::kill(pid, 0) } == 0
}

#[test]
fn a_program_that_ignores_everything_ends_with_its_chat() {
    let ends: [(&str, fn(&mut Relay)); 3] = [
        ("the agent closes the connector", |relay| relay.input = None),
        ("the agent ends it", |relay| relay.signal(libc::SIGTERM)),
        ("the chat's host ends everything", |relay| {
            relay.signal(libc::SIGKILL)
        }),
    ];
    for (how, end) in ends {
        let mut relay = Relay::start(STUBBORN);
        let programs = relay.programs();
        assert_eq!(programs.len(), 2);
        assert!(programs.iter().all(|pid| runs(*pid)), "{how}");
        end(&mut relay);
        assert!(
            within(3, || !programs.iter().any(|pid| runs(*pid))),
            "{how}: {programs:?} still run"
        );
    }
}

#[test]
fn a_program_hears_that_it_should_end() {
    let relay = Relay::start(POLITE);
    relay.programs();
    relay.signal(libc::SIGTERM);
    assert!(within(3, || relay.said().ends_with("told\n")));
}
