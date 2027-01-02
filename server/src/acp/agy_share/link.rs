//! What the host of a chat that may share starts in place of `agy`: it passes the chat's messages
//! to the shared one, or becomes an `agy` of the chat's own.
//!
//! To its host it is the agent's process: it ends when the shared `agy` does, so a crash, a stop and
//! a restart of the chat go the way they always did (host/run_generic.rs), and what it is stopped
//! with reaches this chat alone.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use serde_json::{json, Value};

use super::identity::share_or_own;
use crate::acp::codex_share::connect::{connect, ShareLink};
use crate::acp::codex_share::serve::log_as;
use crate::acp::codex_share::{ENDED_BY_KERNEL, GOODBYE};

/// What a program that Linux ended for its memory returns (acp/out_of_memory.rs reads it so).
const KILLED: i32 = 128 + libc::SIGKILL;
/// Settings of the conversation an `agy` of the chat's own has to be given again.
const SETTINGS: [&str; 2] = ["session/set_model", "session/set_config_option"];

/// `args`: the `agy` the chat would start, with its arguments.
pub(super) fn run(args: &[String]) -> i32 {
    let Some((prog, argv)) = args.split_first() else {
        eprintln!("This command is only used by Ghostex itself.");
        return 2;
    };
    match join(prog, argv) {
        Ok((link, variables)) => Relay::default().run(link, &variables, prog, argv),
        Err(why) => {
            log(&format!("a chat has an Antigravity of its own: {why}"));
            let error = Command::new(prog).args(argv).exec();
            // The words of a start that failed without us (startup_error.rs reads them).
            eprintln!("Failed to start `{prog} {}`: {error}", argv.join(" "));
            127
        }
    }
}

fn log(line: &str) {
    log_as(super::ANTIGRAVITY.folder, line);
}

fn join(prog: &str, argv: &[String]) -> Result<(ShareLink, BTreeMap<String, String>), String> {
    let cwd = std::env::current_dir().map_err(|error| error.to_string())?;
    let mut why = String::new();
    for _ in 0..2 {
        let shared = share_or_own(prog, argv, &cwd)?;
        match connect(&shared.spec) {
            Ok(link) => return Ok((link, shared.variables)),
            Err(error) if error.again => why = error.why,
            Err(error) => return Err(error.why),
        }
    }
    Err(why)
}

/// The chat's messages on their way, both directions.
#[derive(Default)]
struct Relay(Mutex<Passing>);

#[derive(Default)]
struct Passing {
    /// To `agy`: the shared one, later the chat's own. `None` while the chat moves, and at the end.
    to: Option<Box<dyn Write + Send>>,
    /// The chat's messages since it began to move.
    held: Option<Vec<String>>,
    /// The host waits for this request before it changes the mode or sends any more prompts.
    leave_id: Option<Value>,
    closed: bool,
    /// It has an `agy` of its own by now.
    moved: bool,
    /// The host closed our input: the chat ends.
    over: bool,
    /// The chat's requests `agy` has not answered.
    open: BTreeMap<String, Value>,
    begin: Value,
    /// The conversation, as it was opened.
    conversation: Option<Value>,
    settings: Vec<Value>,
    by_kernel: bool,
}

impl Relay {
    fn passing(&self) -> MutexGuard<'_, Passing> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn run(
        self,
        link: ShareLink,
        variables: &BTreeMap<String, String>,
        prog: &str,
        argv: &[String],
    ) -> i32 {
        // SAFETY: only the disposition of one signal, before any thread starts. A shared agy that
        // ends while the chat writes must not take this program along before it could say so.
        unsafe {
            libc::signal(libc::SIGPIPE, libc::SIG_IGN);
        }
        let (Ok(from), Ok(mut to)) = (link.reader(), link.writer()) else {
            return 1;
        };
        let chat = json!({ "jsonrpc": "2.0", "method": super::CHAT, "params": variables });
        if writeln!(to, "{chat}").is_err() {
            return 1;
        }
        self.passing().to = Some(Box::new(to));
        let shared = json!({ "agentPid": link.codex_pid, "linkedAtMs": link.linked_at_ms });
        say(&json!({ "jsonrpc": "2.0", "method": super::SHARED, "params": shared }).to_string());

        // For as long as the program runs, whatever becomes of the thread below.
        let relay: &'static Relay = Box::leak(Box::new(self));
        std::thread::spawn(move || {
            each_line(std::io::stdin(), |line| {
                relay.from_host(line);
                true
            });
            let mut passing = relay.passing();
            passing.over = true;
            passing.to = None;
        });
        each_line(from, |line| relay.from_agy(line));
        // Here the shared agy is done with this chat, or gone.
        drop(link);
        let (moves, over, by_kernel) = {
            let passing = relay.passing();
            (
                passing.closed && passing.leave_id.is_some(),
                passing.over,
                passing.by_kernel,
            )
        };
        match (over, moves) {
            (true, _) => 0,
            (_, true) => relay.move_out(prog, argv),
            _ if by_kernel => KILLED,
            _ => 1,
        }
    }

    fn from_host(&self, line: &str) {
        let message = serde_json::from_str::<Value>(line).unwrap_or_default();
        let mut passing = self.passing();
        if message["method"] == super::LEAVE {
            if let Some(params) = &passing.conversation {
                let cancel = json!({"jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": params["sessionId"]}});
                passing.send(&cancel.to_string(), &cancel);
            }
            let leaving = json!({"jsonrpc": "2.0", "method": super::LEAVE});
            passing.send(&leaving.to_string(), &leaving);
            passing.leave_id = Some(message["id"].clone());
            passing.held = Some(Vec::new());
            passing.to = None;
            return;
        }
        if passing.held.is_some() && message.get("method").is_none() {
            // A late answer to the old agent must never answer a question of the new one.
            return;
        }
        passing.note_request(&message);
        match passing.held.as_mut() {
            Some(held) => held.push(line.to_string()),
            None => passing.send(line, &message),
        }
    }

    /// Says whether to go on.
    fn from_agy(&self, line: &str) -> bool {
        let message = serde_json::from_str::<Value>(line).unwrap_or_default();
        if message["method"] == GOODBYE {
            self.passing().by_kernel = message["params"]["why"] == ENDED_BY_KERNEL;
            return true;
        }
        let mut passing = self.passing();
        if message["method"] == super::router::CLOSED {
            passing.closed = true;
            return true;
        }
        if passing.leave_id.is_some() && message.get("method").is_some() {
            return true;
        }
        passing.note_answer(&message);
        say(line)
    }

    fn move_out(&self, prog: &str, argv: &[String]) -> i32 {
        let moved = self.start_own(prog, argv);
        let (mut agy, from) = match moved {
            Ok(own) => own,
            Err(why) => {
                log(&format!("a chat could not move out: {why}"));
                eprintln!("Antigravity did not start again after the permissions changed: {why}");
                return 1;
            }
        };
        log("a chat moved to an Antigravity of its own");
        each_line(from, say);
        self.passing().to = None;
        match agy.wait() {
            Ok(status) => status
                .code()
                .or_else(|| status.signal().map(|signal| 128 + signal))
                .unwrap_or(1),
            Err(_) => 1,
        }
    }

    fn start_own(
        &self,
        prog: &str,
        argv: &[String],
    ) -> Result<(Child, BufReader<ChildStdout>), String> {
        {
            let mut passing = self.passing();
            if !passing.closed || passing.leave_id.is_none() || passing.conversation.is_none() {
                return Err("The shared conversation did not close.".into());
            }
            // A closing agent need not answer outstanding requests. End the old turn once.
            for (id, request) in std::mem::take(&mut passing.open) {
                let id: Value = serde_json::from_str(&id).map_err(|e| e.to_string())?;
                let mut answer = json!({"jsonrpc": "2.0", "id": id});
                if request.is_null() {
                    answer["result"] = json!({"stopReason": "cancelled"});
                } else {
                    answer["error"] =
                        json!({"code": -32800, "message": "Antigravity changed processes."});
                }
                say(&answer.to_string());
            }
        }
        let mut command = Command::new(prog);
        command
            .args(argv)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        #[cfg(target_os = "linux")]
        // SAFETY: prctl is async-signal-safe and touches only the new process. It stays in our
        // process group, which is what the host stops, and ends with this (the main) thread.
        unsafe {
            command.pre_exec(|| {
                if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM as libc::c_ulong) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let mut agy = command.spawn().map_err(|error| error.to_string())?;
        let (Some(mut to), Some(from)) = (agy.stdin.take(), agy.stdout.take()) else {
            return Err("no pipes".to_string());
        };
        let mut from = BufReader::new(from);
        let (begin, conversation, settings) = {
            let passing = self.passing();
            let conversation = passing.conversation.clone().expect("opened before leaving");
            (
                passing.begin.clone(),
                conversation,
                passing.settings.clone(),
            )
        };
        let mut ask = |method: &str, params: &Value| ask(&mut to, &mut from, method, params);
        let opened = ask("initialize", &begin)
            .and_then(|()| {
                ask("session/resume", &conversation).or_else(|_| ask("session/load", &conversation))
            })
            .and_then(|()| {
                settings.iter().try_for_each(|it| {
                    ask(it["method"].as_str().unwrap_or_default(), &it["params"])
                })
            });
        if let Err(why) = opened {
            let _ = agy.kill();
            let _ = agy.wait();
            return Err(why);
        }
        let mut passing = self.passing();
        let held = passing.held.take().unwrap_or_default();
        passing.moved = true;
        if !passing.over {
            passing.to = Some(Box::new(to));
            let id = passing.leave_id.take();
            say(&json!({"jsonrpc": "2.0", "id": id, "result": {"private": true}}).to_string());
            for line in held {
                let message = serde_json::from_str::<Value>(&line).unwrap_or_default();
                passing.send(&line, &message);
            }
        }
        drop(passing);
        Ok((agy, from))
    }
}

impl Passing {
    /// The shared `agy` has a message only once the sharing program says so, one of the chat's own
    /// has it here.
    fn send(&mut self, line: &str, message: &Value) {
        let Some(to) = self.to.as_mut() else {
            return;
        };
        let written = writeln!(to, "{line}").and_then(|()| to.flush());
        if written.is_ok() && self.moved && message["method"] == "session/prompt" {
            say(&super::taken(&message["id"]).to_string());
        }
    }

    fn note_request(&mut self, message: &Value) {
        let id = message.get("id").filter(|id| !id.is_null());
        let (Some(method), Some(id)) = (message["method"].as_str(), id) else {
            return;
        };
        if method == "initialize" {
            self.begin = message["params"].clone();
        }
        // While the chat moves, its messages go to the new agy as they are.
        if self.held.is_some() || self.moved {
            return;
        }
        // Only what is needed again is kept: a message can carry pictures.
        let again = method.starts_with("session/") && method != "session/prompt";
        let request = if again { message.clone() } else { Value::Null };
        self.open.insert(id.to_string(), request);
    }

    fn note_answer(&mut self, message: &Value) {
        if message.get("method").is_some() {
            return;
        }
        let Some(mut request) = self.open.remove(&message["id"].to_string()) else {
            return;
        };
        if message.get("error").is_some() || request.is_null() {
            return;
        }
        match request["method"].as_str().unwrap_or_default() {
            "session/new" | "session/fork" | "session/resume" | "session/load" => {
                let mut opened = request["params"].take();
                if let Some(id) = message["result"]["sessionId"].as_str() {
                    opened["sessionId"] = json!(id);
                }
                self.conversation = Some(opened);
            }
            "session/set_config_option" if request["params"]["configId"] == "mode" => {}
            method if SETTINGS.contains(&method) => {
                let what = |it: &Value| (it["method"].clone(), it["params"]["configId"].clone());
                self.settings.retain(|it| what(it) != what(&request));
                self.settings.push(request);
            }
            _ => {}
        }
    }
}

/// One request of our own to an `agy` nobody else talks to yet. What it says meanwhile (the
/// messages `session/load` repeats) the host has already.
fn ask(
    to: &mut impl Write,
    from: &mut impl BufRead,
    method: &str,
    params: &Value,
) -> Result<(), String> {
    const ID: u64 = 1 << 52;
    let request = json!({ "jsonrpc": "2.0", "id": ID, "method": method, "params": params });
    writeln!(to, "{request}").map_err(|error| error.to_string())?;
    let mut line = String::new();
    loop {
        line.clear();
        if from
            .read_line(&mut line)
            .map_err(|error| error.to_string())?
            == 0
        {
            return Err(format!("it ended at {method}"));
        }
        let answer = serde_json::from_str::<Value>(&line).unwrap_or_default();
        if answer["id"] == ID && answer.get("method").is_none() {
            return match answer.get("error") {
                Some(error) => Err(format!("{method}: {}", error["message"])),
                None => Ok(()),
            };
        }
    }
}

/// To the host, which ends us when it is gone.
fn say(line: &str) -> bool {
    let mut out = std::io::stdout().lock();
    writeln!(out, "{line}").and_then(|()| out.flush()).is_ok()
}

fn each_line(from: impl Read, mut each: impl FnMut(&str) -> bool) {
    let mut reader = BufReader::new(from);
    let mut line = Vec::new();
    loop {
        line.clear();
        match reader.read_until(b'\n', &mut line) {
            Ok(0) => return,
            Ok(_) => {
                let text = String::from_utf8_lossy(&line);
                let text = text.trim_end_matches(['\n', '\r']);
                if !text.is_empty() && !each(text) {
                    return;
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {
                std::thread::sleep(Duration::from_millis(1));
            }
            Err(_) => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixStream;

    /// A message lost or sent twice here would show only as a reply that never came or came twice.
    #[test]
    fn a_chat_that_moves_out_sends_each_message_once_and_in_order() {
        let relay = Relay::default();
        let (to_shared, mut shared) = UnixStream::pair().unwrap();
        relay.passing().to = Some(Box::new(to_shared));
        let host = |message: Value| relay.from_host(&message.to_string());
        let agy = |message: Value| {
            let mut passing = relay.passing();
            passing.note_answer(&message);
        };
        let prompt = |id: u64, text: &str| json!({ "jsonrpc": "2.0", "id": id, "method": "session/prompt", "params": { "text": text } });
        let mode = |id: u64, mode: &str| json!({ "jsonrpc": "2.0", "id": id, "method": "session/set_mode", "params": { "modeId": mode } });
        host(json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "v": 1 } }));
        agy(json!({ "id": 1, "result": {} }));
        host(
            json!({ "jsonrpc": "2.0", "id": 2, "method": "session/new", "params": { "cwd": "/a" } }),
        );
        agy(json!({ "id": 2, "result": { "sessionId": "one" } }));
        host(mode(3, "yolo"));
        agy(json!({ "id": 3, "result": {} }));
        host(prompt(4, "first"));
        host(json!({ "id": 10, "method": super::super::LEAVE, "params": {} }));
        host(mode(5, "default"));
        host(prompt(6, "second"));
        assert!(relay.start_own("sh", &[]).is_err());
        assert!(relay.from_agy(&json!({"method": super::super::router::CLOSED}).to_string()));
        host(prompt(7, "third"));
        host(prompt(8, "fourth"));

        let mut there = String::new();
        shared.read_to_string(&mut there).unwrap();
        let texts = |all: &str| -> Vec<String> {
            all.lines()
                .filter_map(|line| {
                    let message = serde_json::from_str::<Value>(line).unwrap();
                    Some(message["params"]["text"].as_str()?.to_string())
                })
                .collect()
        };
        assert_eq!(texts(&there), ["first"]);
        assert!(there.contains("session/cancel"));
        assert!(!there.contains("default"));
        assert!(there.contains(super::super::LEAVE));

        let heard =
            std::env::temp_dir().join(format!("ghostex-agy-link-{}.jsonl", std::process::id()));
        let _ = std::fs::remove_file(&heard);
        let script = r#"while IFS= read -r line; do printf '%s\n' "$line" >> "$0"
case "$line" in *4503599627370496*) echo '{"jsonrpc":"2.0","id":4503599627370496,"result":{}}';; esac; done"#;
        let argv = ["-c".to_string(), script.into(), heard.display().to_string()];
        let (mut own, _from) = relay.start_own("sh", &argv).unwrap();
        host(prompt(9, "fifth"));
        relay.passing().to = None;
        own.wait().unwrap();
        let here = std::fs::read_to_string(&heard).unwrap();
        let _ = std::fs::remove_file(&heard);
        assert_eq!(texts(&here), ["second", "third", "fourth", "fifth"]);
        assert!(!here.contains("yolo"));
        let asked: Vec<Value> = here
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .take(3)
            .collect();
        assert_eq!(asked[0]["method"], "initialize");
        assert_eq!(asked[1]["method"], "session/resume");
        assert_eq!(asked[1]["params"]["sessionId"], "one");
        assert_eq!(asked[2]["params"]["modeId"], "default");
    }
}
