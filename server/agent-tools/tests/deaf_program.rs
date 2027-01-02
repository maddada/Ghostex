//! A connector's program that no longer reads its input answers nothing more, and its calls must not
//! wait for it (src/relay_program.rs).
#![cfg(unix)]

use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

/// Answers the greeting, then closes its input and stays.
const DEAF: &str = r#"read -r line
echo '{"jsonrpc":"2.0","id":"ghostex-relay:initialize","result":{"protocolVersion":"2025-06-18","capabilities":{},"serverInfo":{"name":"deaf","version":"1"}}}'
exec <&-
while :; do sleep 0.2; done"#;

#[test]
fn a_call_to_a_program_that_stopped_reading_gets_an_error() {
    let folder = tempfile::tempdir().unwrap();
    let mut relay = Command::new(env!("CARGO_BIN_EXE_ghostex-mcp"))
        .args(["connectors", "relay", "--name", "deaf", "--lists"])
        .arg(folder.path())
        .args(["--", "/bin/sh", "-c", DEAF])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = relay.stdin.take().unwrap();
    let output = BufReader::new(relay.stdout.take().unwrap());
    let (said, lines) = mpsc::channel();
    std::thread::spawn(move || {
        for line in output.lines().map_while(Result::ok) {
            if said.send(line).is_err() {
                break;
            }
        }
    });
    let mut answer_to = |id: u32, question: &str| {
        writeln!(input, "{question}").unwrap();
        loop {
            let line = lines
                .recv_timeout(Duration::from_secs(20))
                .unwrap_or_else(|_| panic!("no answer to {id}"));
            let message: serde_json::Value = serde_json::from_str(&line).unwrap();
            if message["id"] == id {
                return message;
            }
        }
    };
    let greeted = answer_to(
        1,
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#,
    );
    assert!(greeted["result"].is_object(), "{greeted}");
    let called = answer_to(
        2,
        "{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/call\",\"params\":{\"name\":\"x\"}}",
    );
    assert!(called["error"].is_object(), "{called}");
    drop(input);
    relay.wait().unwrap();
}
