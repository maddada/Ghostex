//! Signs one Claude account in to one workspace's Slack: `claude mcp login` on that account, in a
//! terminal nobody sees. Claude prints Slack's page and Ghostex hands it on; Slack sends the
//! browser back to this computer. From another computer the user pastes the address Slack sent the
//! browser to, as Claude's own prompt asks for it.

use std::io::{Read as _, Write as _};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use portable_pty::{native_pty_system, CommandBuilder, PtySize};

use crate::accounts::setup_terminal::{LoginTerminal, COLS, ROWS};

use super::store::{server_config, CALLBACK_PORT};

/// Claude's own limit is 5 minutes; this only ends a Claude that hangs.
const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(6 * 60);
const COMMAND_TIMEOUT: Duration = Duration::from_secs(45);
/// Claude's words for a server its settings don't have.
const NO_SERVER: &str = "No MCP server named";
const RAW_OUTPUT_LIMIT: usize = 256 * 1024;

/// The sign-in that runs now. Slack answers only on one port, so there is one at a time.
#[derive(Clone)]
pub(super) struct Run {
    pub(super) workspace: String,
    pub(super) account_id: String,
    pub(super) url: Arc<Mutex<Option<String>>>,
    pasted: mpsc::Sender<String>,
    cancel: Arc<AtomicBool>,
}

static RUN: Mutex<Option<Run>> = Mutex::new(None);
/// Why the last sign-in failed, for its account's row until the next one starts.
static FAILED: Mutex<Option<(String, String, String)>> = Mutex::new(None);

fn note_failure(failure: Option<(String, String, String)>) {
    *FAILED.lock().unwrap_or_else(|error| error.into_inner()) = failure;
}

pub(super) fn failure(workspace: &str, account_id: &str) -> Option<String> {
    FAILED
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .as_ref()
        .filter(|(at, account, _)| at == workspace && account == account_id)
        .map(|(_, _, why)| why.clone())
}

fn slot() -> std::sync::MutexGuard<'static, Option<Run>> {
    RUN.lock().unwrap_or_else(|error| error.into_inner())
}

pub(super) fn running() -> Option<Run> {
    slot().clone()
}

/// Ends this account's sign-in to this workspace's Slack, if it is the one that runs.
pub(super) fn cancel(workspace: &str, account_id: &str) {
    if let Some(run) = slot().take_if(|run| run.is(workspace, account_id)) {
        run.cancel.store(true, Ordering::SeqCst);
    }
}

/// Whether `address` is where Slack sends the browser after Allow. Only that reaches Claude's
/// terminal: one line of plain characters, never something typed on its behalf.
pub(super) fn is_return_address(address: &str) -> bool {
    url::Url::parse(address).is_ok_and(|url| {
        url.scheme() == "http"
            && url.host_str() == Some("localhost")
            && url.port() == Some(CALLBACK_PORT)
            && url.path() == "/callback"
    }) && address.len() < 4000
        && address.bytes().all(|byte| byte.is_ascii_graphic())
}

impl Run {
    pub(super) fn is(&self, workspace: &str, account_id: &str) -> bool {
        self.workspace == workspace && self.account_id == account_id
    }

    /// Whether it was cancelled or another sign-in took its place.
    pub(super) fn stopped(&self) -> bool {
        self.cancel.load(Ordering::SeqCst)
    }

    /// Ends this one, and never one that took its place.
    pub(super) fn stop(&self) {
        self.cancel.store(true, Ordering::SeqCst);
        slot().take_if(|run| Arc::ptr_eq(&run.cancel, &self.cancel));
    }

    pub(super) fn paste(&self, address: &str) -> bool {
        self.pasted.send(address.to_string()).is_ok()
    }
}

/// Starts the sign-in, ending one that runs. `done` gets the outcome, unless another sign-in or a
/// cancel took its place.
pub(super) fn start(
    argv: Vec<String>,
    folder: std::path::PathBuf,
    server: String,
    workspace: &str,
    account_id: &str,
    done: impl FnOnce(Result<(), String>) + Send + 'static,
) -> Run {
    let (pasted, pastes) = mpsc::channel();
    let run = Run {
        workspace: workspace.to_string(),
        account_id: account_id.to_string(),
        url: Arc::new(Mutex::new(None)),
        pasted,
        cancel: Arc::new(AtomicBool::new(false)),
    };
    if let Some(old) = slot().replace(run.clone()) {
        old.cancel.store(true, Ordering::SeqCst);
    }
    note_failure(None);
    let own = run.clone();
    std::thread::spawn(move || {
        let outcome = add_server(&argv, &folder, &server)
            .and_then(|()| log_in(&argv, &folder, &server, &own, &pastes));
        if own.cancel.load(Ordering::SeqCst) {
            return;
        }
        {
            let mut now = slot();
            if now
                .as_ref()
                .is_some_and(|run| Arc::ptr_eq(&run.cancel, &own.cancel))
            {
                *now = None;
            }
        }
        note_failure(
            outcome
                .as_ref()
                .err()
                .map(|why| (own.workspace.clone(), own.account_id.clone(), why.clone())),
        );
        done(outcome);
    });
    run
}

/// Forgets the sign-in in Claude and takes the server out of the folder's settings. Done only when
/// Claude says both: a sign-in left behind would keep working in the workspace's chats.
pub(super) fn sign_out(argv: &[String], folder: &Path, server: &str) -> Result<(), String> {
    let forgot = run_claude(argv, folder, &["mcp", "logout", server])?;
    refused(&forgot)?;
    let after = run_claude(argv, folder, &["mcp", "get", server])?;
    let gone = after.contains("Needs authentication") || after.contains(NO_SERVER);
    // Without a connection Claude can't tell, and its word on the logout counts.
    let forgotten = forgot.contains("Signed out of") && !after.contains("Connected");
    if !gone && !forgotten {
        return Err("Claude is still signed in to this Slack. Try again.".to_string());
    }
    let _ = run_claude(argv, folder, &["mcp", "remove", "-s", "local", server]);
    if !run_claude(argv, folder, &["mcp", "get", server])?.contains(NO_SERVER) {
        return Err("Claude couldn't remove this Slack. Try again.".to_string());
    }
    Ok(())
}

/// Claude Swap's refusal of an account whose own sign-in ended.
fn refused(said: &str) -> Result<(), String> {
    if said.contains("failed validation") {
        return Err(
            "This Claude account needs a new sign-in first, in Settings › Accounts.".to_string(),
        );
    }
    Ok(())
}

fn add_server(argv: &[String], folder: &Path, server: &str) -> Result<(), String> {
    let config = server_config().to_string();
    let said = run_claude(
        argv,
        folder,
        &["mcp", "add-json", "-s", "local", server, &config],
    )?;
    if said.contains("Added") || said.contains("already exists") {
        return Ok(());
    }
    refused(&said)?;
    Err(format!("Claude couldn't add Slack: {}", last_line(&said)))
}

/// One short Claude command on the account, and what it printed.
fn run_claude(argv: &[String], folder: &Path, arguments: &[&str]) -> Result<String, String> {
    let mut session = Session::open(argv, folder, arguments)?;
    let started = Instant::now();
    while !session.ended() {
        session.read();
        if started.elapsed() >= COMMAND_TIMEOUT {
            return Err("Claude took too long to answer. Try again.".to_string());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    session.read_rest();
    Ok(session.terminal.text())
}

fn log_in(
    argv: &[String],
    folder: &Path,
    server: &str,
    run: &Run,
    pastes: &mpsc::Receiver<String>,
) -> Result<(), String> {
    let mut session = Session::open(argv, folder, &["mcp", "login", server, "--no-browser"])?;
    let started = Instant::now();
    loop {
        session.read();
        {
            let mut url = run.url.lock().unwrap_or_else(|error| error.into_inner());
            if url.is_none() {
                *url = slack_page(&session.raw);
            }
        }
        if let Ok(address) = pastes.try_recv() {
            session.type_line(&address);
        }
        if session.ended() {
            break;
        }
        if run.cancel.load(Ordering::SeqCst) {
            return Err("The sign-in was stopped.".to_string());
        }
        if started.elapsed() >= SIGN_IN_TIMEOUT {
            return Err("The Slack sign-in wasn't finished in time. Try again.".to_string());
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    session.read_rest();
    // Claude's word on the server afterwards counts, not how the command ended.
    let said = run_claude(argv, folder, &["mcp", "get", server])?;
    if said.contains("Connected") {
        return Ok(());
    }
    Err("Slack didn't sign this account in. Try again.".to_string())
}

/// Slack's page as Claude prints it, whole: from its OSC 8 link, since the text is wrapped.
fn slack_page(raw: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(raw);
    text.split("\u{1b}]8;").skip(1).find_map(|link| {
        let (_, rest) = link.split_once(';')?;
        let end = rest.find(['\u{7}', '\u{1b}'])?;
        let url = &rest[..end];
        url.starts_with("https://slack.com/oauth/")
            .then(|| url.to_string())
    })
}

fn last_line(said: &str) -> &str {
    said.lines()
        .map(str::trim)
        .rfind(|line| !line.is_empty())
        .unwrap_or("it stopped")
}

/// A Claude command in a terminal of its own.
struct Session {
    child: Box<dyn portable_pty::Child + Send + Sync>,
    writer: Box<dyn std::io::Write + Send>,
    output: mpsc::Receiver<Vec<u8>>,
    terminal: LoginTerminal,
    raw: Vec<u8>,
    // Kept open for as long as Claude runs.
    _master: Box<dyn portable_pty::MasterPty + Send>,
}

impl Session {
    fn open(argv: &[String], folder: &Path, arguments: &[&str]) -> Result<Self, String> {
        let (program, own) = argv
            .split_first()
            .ok_or_else(|| "Claude Swap isn't set up on this computer.".to_string())?;
        let mut command = CommandBuilder::new(program);
        command.args(own);
        command.args(arguments);
        command.cwd(folder);
        command.env_remove("CLAUDE_CONFIG_DIR");
        for key in crate::zmx::agent_cli_session_identity_environment_keys() {
            command.env_remove(key);
        }
        let failed = |error: &dyn std::fmt::Display| format!("Claude didn't start: {error}");
        let pair = native_pty_system()
            .openpty(PtySize {
                rows: ROWS,
                cols: COLS,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|error| failed(&error))?;
        let mut reader = pair
            .master
            .try_clone_reader()
            .map_err(|error| failed(&error))?;
        let writer = pair.master.take_writer().map_err(|error| failed(&error))?;
        let child = pair
            .slave
            .spawn_command(command)
            .map_err(|error| failed(&error))?;
        drop(pair.slave);
        let (sender, output) = mpsc::channel();
        std::thread::spawn(move || {
            let mut buffer = [0u8; 8192];
            while let Ok(read) = reader.read(&mut buffer) {
                if read == 0 || sender.send(buffer[..read].to_vec()).is_err() {
                    break;
                }
            }
        });
        Ok(Self {
            child,
            writer,
            output,
            terminal: LoginTerminal::new(),
            raw: Vec::new(),
            _master: pair.master,
        })
    }

    fn read(&mut self) {
        while let Ok(chunk) = self.output.try_recv() {
            let replies = self.terminal.process(&chunk);
            if !replies.is_empty() {
                let _ = self.writer.write_all(&replies);
                let _ = self.writer.flush();
            }
            if self.raw.len() < RAW_OUTPUT_LIMIT {
                self.raw.extend_from_slice(&chunk);
            }
        }
    }

    /// Output may still be on its way when the process ends.
    fn read_rest(&mut self) {
        std::thread::sleep(Duration::from_millis(200));
        self.read();
    }

    /// Enter goes on its own, or Claude takes it as part of a paste.
    fn type_line(&mut self, text: &str) {
        let _ = self.writer.write_all(text.as_bytes());
        let _ = self.writer.flush();
        std::thread::sleep(Duration::from_millis(300));
        let _ = self.writer.write_all(b"\r");
        let _ = self.writer.flush();
    }

    fn ended(&mut self) -> bool {
        !matches!(self.child.try_wait(), Ok(None))
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
