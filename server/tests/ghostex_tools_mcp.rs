//! `ghostex tools mcp`, started the way an install starts it: through a `ghostex` link to the
//! gxserver program. gxserver's part is a stand-in on loopback that answers every call with the
//! command to run, so what comes back is what the tool server itself ran.
#![cfg(unix)]

use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    os::unix::fs::symlink,
    path::Path,
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    thread,
};

use serde_json::{json, Value};

/// Answers `/api/callGhostexTool` with `ghostex visual guide pages`, a real command that needs no
/// gxserver.
fn serve(mut stream: TcpStream) {
    let mut reader = BufReader::new(stream.try_clone().expect("clone stream"));
    let mut length = 0;
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header).unwrap_or(0) == 0 || header == "\r\n" {
            break;
        }
        if let Some((name, value)) = header.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                length = value.trim().parse().unwrap_or(0);
            }
        }
    }
    let _ = reader.read_exact(&mut vec![0; length]);
    let body = json!({
        "ok": true,
        "requestId": "test",
        "result": { "run": { "args": ["visual", "guide", "pages"], "stdin": null } },
    })
    .to_string();
    let _ = write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
}

struct ToolServer {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

impl ToolServer {
    fn start(cli: &Path, home: &Path) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let url = format!("http://{}", listener.local_addr().expect("address"));
        thread::spawn(move || listener.incoming().flatten().for_each(serve));
        let token = home.join("token");
        fs::write(&token, "test-token").expect("token");
        let mut child = Command::new(cli)
            .args(["tools", "mcp"])
            .env_clear()
            .env("HOME", home)
            .env("GHOSTEX_HOME", home.join("ghostex"))
            .env("TMPDIR", home)
            .env("PATH", "/usr/bin:/bin")
            .env("GHOSTEX_GLOBAL_SESSION_REF", "S1:P1:G1")
            .env("GHOSTEX_GXSERVER_BASE_URL", url)
            .env("GHOSTEX_GXSERVER_AUTH_TOKEN_FILE", token)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("start the tool server");
        Self {
            stdin: child.stdin.take().expect("stdin"),
            stdout: BufReader::new(child.stdout.take().expect("stdout")),
            child,
        }
    }

    fn answer(&mut self, method: &str, params: Value) -> Value {
        let message = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
        writeln!(self.stdin, "{message}").expect("send the message");
        let mut line = String::new();
        self.stdout.read_line(&mut line).expect("read the answer");
        serde_json::from_str::<Value>(&line).expect("a JSON answer")["result"].clone()
    }

    fn assert_runs_the_cli(&mut self) {
        let params = json!({ "name": "visual_guide", "arguments": { "topic": "pages" } });
        let result = self.answer("tools/call", params);
        let text = result["content"][0]["text"].as_str().unwrap_or_default();
        assert_eq!(result["isError"], json!(false), "{text}");
        assert!(text.contains("Ghostex"), "{text}");
    }
}

impl Drop for ToolServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn a_tool_runs_the_cli_through_the_installed_link_and_after_an_update() {
    // Beside the build, so the program can be linked into it instead of copied.
    let install = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).expect("install");
    let program = install.path().join("gxserver");
    let put_program = || {
        fs::hard_link(env!("CARGO_BIN_EXE_gxserver"), &program).expect("install gxserver");
    };
    put_program();
    let cli = install.path().join("ghostex");
    symlink("gxserver", &cli).expect("ghostex link");

    let mut server = ToolServer::start(&cli, install.path());
    server.answer("initialize", json!({}));
    server.assert_runs_the_cli();

    // An update replaces the program while the chat is open.
    fs::remove_file(&program).expect("remove the old program");
    put_program();
    server.assert_runs_the_cli();
}
