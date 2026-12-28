//! The sharing program: owns one `codex app-server --stdio` and lets the chat hosts of its group
//! talk to it, until some minutes after the last one left.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::Shutdown;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::connect::{read_line, ShareFiles, StartLock};
use super::router::{Router, NOBODY};
use crate::acp::child_lifetime::{end_with_host, force_kill_child, ChildLifetime};
use crate::ghostex_cli::launchers::{cli_command, running_program};

/// The first Codex that may be shared.
///
/// CDXC:AgentProviders 2026-12-28 WHY: Everything sharing relies on was checked with 0.180.0: a chat's own variables, tool servers and features in the conversation's `config`, `threadId` on every message about a chat, and `thread_unload_delay_secs` (acp/spec.rs passes 0), without which a closed chat's conversation stays locked for half an hour. An older Codex takes the unknown setting without a word, so the version is the only way to tell.
const FIRST_SHARED_VERSION: (u64, u64, u64) = (0, 180, 0);
/// How long Codex stays after its last chat left: closing one chat and opening the next is common.
const IDLE_LIMIT: Duration = Duration::from_secs(180);
const INITIALIZE_TIMEOUT: Duration = Duration::from_secs(40);
const LOG_LIMIT: u64 = 512 * 1024;

pub(super) fn run(args: &[String]) -> i32 {
    match args {
        [word, key] if word == "detach" => detach(key),
        [word, key] if word == "serve" => serve(key),
        _ => {
            eprintln!("This command is only used by Ghostex itself.");
            2
        }
    }
}

/// Starts the program that stays and ends, so the one that stays has no parent of ours
/// (`connect::start`). It answers on the same output.
fn detach(key: &str) -> i32 {
    let Ok(ghostex) = running_program() else {
        return 1;
    };
    let mut command = cli_command(&ghostex);
    command.args([super::SHARE_COMMAND, "serve", key]);
    // SAFETY: setsid is async-signal-safe and touches only the new process.
    unsafe {
        command.pre_exec(|| {
            if libc::setsid() == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    i32::from(command.spawn().is_err())
}

/// A line in `codex-share.log`, for what no chat can say: this program has no window or chat.
pub(super) fn log(line: &str) {
    if cfg!(test) {
        return;
    }
    let path = crate::paths::get_gxserver_paths(None)
        .logs_dir
        .join("codex-share.log");
    let full = std::fs::metadata(&path).is_ok_and(|meta| meta.len() > LOG_LIMIT);
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .append(!full)
        .truncate(full)
        .mode(0o600)
        .open(path)
    {
        let _ = writeln!(
            file,
            "{} [{}] {line}",
            chrono::Utc::now().to_rfc3339(),
            std::process::id()
        );
    }
}

struct Codex {
    child: Child,
    _lifetime: ChildLifetime,
    lines: mpsc::Receiver<String>,
    last_words: Arc<Mutex<Vec<String>>>,
}

fn serve(key: &str) -> i32 {
    // The CLI lets a closed pipe end it (`reset_sigpipe`); here a chat may write just as Codex dies,
    // and this program must stay to say so and to clean up.
    // SAFETY: only the disposition of one signal, before any thread starts.
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_IGN);
    }
    let answer = |answer: Value| {
        println!("{answer}");
        let _ = std::io::stdout().flush();
    };
    let files = ShareFiles::of(key);
    let started = read_line(&mut std::io::stdin())
        .ok_or_else(|| "it was given nothing to start".to_string())
        .and_then(|order| start_codex(&order, &files));
    let (mut codex, router) = match started {
        Ok(started) => started,
        Err(error) => {
            log(&format!("not started: {error}"));
            answer(json!({ "error": error }));
            return 1;
        }
    };
    let (listener, socket) = match listen(&files.socket) {
        Ok(listening) => listening,
        Err(error) => {
            log(&format!("no socket: {error}"));
            answer(json!({ "error": error.to_string() }));
            force_kill_child(&mut codex.child);
            return 1;
        }
    };
    log("started");
    answer(json!({ "ready": true }));
    leave_stdio();

    let router = Arc::new(router);
    let ended = Arc::new(AtomicBool::new(false));
    let codex_pid = codex.child.id();
    let lines = std::mem::replace(&mut codex.lines, mpsc::channel().1);
    {
        let (router, ended) = (router.clone(), ended.clone());
        let own_socket = (files.socket.clone(), socket);
        thread::spawn(move || {
            for line in lines {
                if router.from_codex(&line) {
                    let router = router.clone();
                    thread::spawn(move || router.leave(NOBODY));
                }
            }
            // The socket goes first: a chat that notices starts a new program at once.
            ended.store(true, Ordering::Release);
            remove_own_socket(&own_socket.0, own_socket.1);
            router.codex_ended();
        });
    }

    let chats = Arc::new(AtomicUsize::new(0));
    let mut empty_since = Instant::now();
    loop {
        if ended.load(Ordering::Acquire) {
            let status = codex.child.wait();
            let words = codex.last_words.lock().map(|words| words.join(" | "));
            log(&format!(
                "Codex ended by itself ({}): {}",
                status.map(|it| it.to_string()).unwrap_or_default(),
                words.unwrap_or_default()
            ));
            let until = Instant::now() + Duration::from_secs(3);
            while chats.load(Ordering::Acquire) > 0 && Instant::now() < until {
                thread::sleep(Duration::from_millis(20));
            }
            return 1;
        }
        if let Some(stream) = next_chat(&listener, Duration::from_millis(500)) {
            welcome(stream, &files, codex_pid, &router, &chats);
        }
        if chats.load(Ordering::Acquire) > 0 {
            empty_since = Instant::now();
        } else if empty_since.elapsed() >= IDLE_LIMIT {
            // Nobody can start or join while this is held, so no chat meets a program that ends.
            let Ok(_lock) = StartLock::take(&files.lock, Duration::ZERO) else {
                continue;
            };
            if let Some(stream) = next_chat(&listener, Duration::ZERO) {
                welcome(stream, &files, codex_pid, &router, &chats);
                continue;
            }
            remove_own_socket(&files.socket, socket);
            drop(listener);
            router.close_codex();
            let until = Instant::now() + Duration::from_secs(5);
            while matches!(codex.child.try_wait(), Ok(None)) && Instant::now() < until {
                thread::sleep(Duration::from_millis(20));
            }
            force_kill_child(&mut codex.child);
            let _ = std::fs::remove_file(&files.record);
            log("ended: no chat left");
            return 0;
        }
    }
}

/// Starts Codex and asks it to begin, which also tells its version.
fn start_codex(order: &Value, files: &ShareFiles) -> Result<(Codex, Router), String> {
    end_left_behind(&files.record);
    let prog = order["prog"].as_str().unwrap_or_default();
    let argv = order["argv"].as_array().into_iter().flatten();
    let mut command = Command::new(prog);
    command
        .args(argv.filter_map(Value::as_str))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = end_with_host(&mut command)
        .spawn()
        .map_err(|error| format!("{prog}: {error}"))?;
    let lifetime = ChildLifetime::attach(&child, None);
    if let Ok(started) = crate::session_chat_fleet_process::process_started_at(child.id().into()) {
        let record = json!({ "codexPid": child.id(), "startedAtMs": started });
        let _ = std::fs::write(&files.record, record.to_string());
    }
    let (Some(mut stdin), Some(stdout), Some(stderr)) =
        (child.stdin.take(), child.stdout.take(), child.stderr.take())
    else {
        force_kill_child(&mut child);
        return Err("no pipes to Codex".to_string());
    };
    let (sender, lines) = mpsc::channel();
    thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if sender.send(line).is_err() {
                break;
            }
        }
    });
    let last_words = Arc::new(Mutex::new(Vec::new()));
    {
        let last_words = last_words.clone();
        thread::spawn(move || {
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                if let Ok(mut words) = last_words.lock() {
                    words.push(line.chars().take(300).collect::<String>());
                    let extra = words.len().saturating_sub(3);
                    words.drain(..extra);
                }
            }
        });
    }
    let mut codex = Codex {
        child,
        _lifetime: lifetime,
        lines,
        last_words,
    };
    match initialize(&mut stdin, &codex.lines, &order["client"]) {
        Ok(initialized) => match shared_version(&initialized) {
            Ok(()) => {
                let _ = writeln!(stdin, "{}", json!({ "method": "initialized" }));
                Ok((codex, Router::new(Box::new(stdin), initialized)))
            }
            Err(too_old) => {
                force_kill_child(&mut codex.child);
                // The key names this very Codex, so the next chat need not try again.
                let _ = std::fs::write(&files.unfit, &too_old);
                Err(too_old)
            }
        },
        Err(error) => {
            force_kill_child(&mut codex.child);
            Err(error)
        }
    }
}

fn initialize(
    stdin: &mut impl Write,
    lines: &mpsc::Receiver<String>,
    client: &Value,
) -> Result<Value, String> {
    let request = json!({
        "id": 0,
        "method": "initialize",
        "params": crate::acp::driver_codex::initialize_params(client.clone()),
    });
    writeln!(stdin, "{request}").map_err(|error| error.to_string())?;
    let until = Instant::now() + INITIALIZE_TIMEOUT;
    loop {
        let line = lines
            .recv_timeout(until.saturating_duration_since(Instant::now()))
            .map_err(|_| "Codex ended or did not answer".to_string())?;
        let Ok(mut answer) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if answer["id"] == 0 {
            return match answer.get("error") {
                Some(error) => Err(error["message"].as_str().unwrap_or("refused").to_string()),
                None => Ok(answer["result"].take()),
            };
        }
    }
}

/// `userAgent` reads `ghostex/0.180.0 (…)`.
fn shared_version(initialized: &Value) -> Result<(), String> {
    let agent = initialized["userAgent"].as_str().unwrap_or_default();
    let version = agent
        .split_once('/')
        .and_then(|(_, rest)| crate::agents::parse_codex_version(rest));
    match version {
        Some(version) if version >= FIRST_SHARED_VERSION => Ok(()),
        _ => Err("this Codex is too old to share".to_string()),
    }
}

/// Ends the Codex a sharing program left when it was killed: it holds the conversations its chats
/// want back. (Linux ends it with the program; macOS leaves that to a watcher.)
fn end_left_behind(record: &Path) {
    let Some(left) = std::fs::read(record)
        .ok()
        .and_then(|text| serde_json::from_slice::<Value>(&text).ok())
    else {
        return;
    };
    let Some(pid) = left["codexPid"].as_i64().filter(|pid| *pid > 1) else {
        return;
    };
    let still_there = || {
        crate::session_chat_fleet_process::process_started_at(pid).ok()
            == left["startedAtMs"].as_i64()
    };
    if still_there() {
        // SAFETY: the start time just showed that this is the Codex we recorded, which leads a
        // process group of its own (`end_with_host`).
        unsafe {
            let _ = libc::kill(-(pid as libc::pid_t), libc::SIGKILL);
        }
        let until = Instant::now() + Duration::from_secs(3);
        while still_there() && Instant::now() < until {
            thread::sleep(Duration::from_millis(20));
        }
        log("ended a Codex that was left behind");
    }
    let _ = std::fs::remove_file(record);
}

/// The socket and which file it is.
fn listen(path: &Path) -> std::io::Result<(UnixListener, (u64, u64))> {
    let _ = std::fs::remove_file(path);
    let listener = UnixListener::bind(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    listener.set_nonblocking(true)?;
    let file = std::fs::symlink_metadata(path)?;
    Ok((listener, (file.dev(), file.ino())))
}

/// Only our own: a program started after us may have put its socket there.
fn remove_own_socket(path: &Path, own: (u64, u64)) {
    if std::fs::symlink_metadata(path).is_ok_and(|file| (file.dev(), file.ino()) == own) {
        let _ = std::fs::remove_file(path);
    }
}

/// The program that started us reads our output to its end.
fn leave_stdio() {
    if let Ok(nothing) = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/null")
    {
        for stdio in 0..=2 {
            // SAFETY: both descriptors are open; dup2 replaces the standard ones.
            unsafe {
                libc::dup2(nothing.as_raw_fd(), stdio);
            }
        }
    }
}

fn next_chat(listener: &UnixListener, wait: Duration) -> Option<UnixStream> {
    let mut poll = libc::pollfd {
        fd: listener.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: one valid pollfd for a descriptor that is open during the call.
    unsafe {
        libc::poll(&mut poll, 1, wait.as_millis() as libc::c_int);
    }
    listener.accept().ok().map(|(stream, _)| stream)
}

/// Serves one chat on threads of its own.
fn welcome(
    stream: UnixStream,
    files: &ShareFiles,
    codex_pid: u32,
    router: &Arc<Router>,
    chats: &Arc<AtomicUsize>,
) {
    let Ok(secret) = files.read_secret() else {
        return;
    };
    chats.fetch_add(1, Ordering::AcqRel);
    let (router, chats) = (router.clone(), chats.clone());
    thread::spawn(move || {
        let _ = serve_chat(stream, &secret, codex_pid, &router);
        chats.fetch_sub(1, Ordering::AcqRel);
    });
}

fn serve_chat(
    mut stream: UnixStream,
    secret: &str,
    codex_pid: u32,
    router: &Router,
) -> std::io::Result<()> {
    // macOS hands the listener's non-blocking mode on.
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    stream.set_write_timeout(Some(Duration::from_secs(30)))?;
    let hello = read_line(&mut stream);
    if hello
        .as_ref()
        .and_then(|hello| hello["ghostexShare"].as_str())
        != Some(secret)
    {
        return Ok(());
    }
    stream.set_read_timeout(None)?;
    writeln!(stream, "{}", json!({ "codexPid": codex_pid }))?;
    let (sender, lines) = mpsc::channel::<String>();
    let mut out = stream.try_clone()?;
    let writer = thread::spawn(move || {
        for mut line in lines {
            line.push('\n');
            if out.write_all(line.as_bytes()).is_err() {
                break;
            }
        }
        let _ = out.shutdown(Shutdown::Both);
    });
    let host = router.join(sender);
    read_chat(&stream, |line| router.from_host(host, line));
    router.leave(host);
    let _ = writer.join();
    Ok(())
}

fn read_chat(stream: &UnixStream, mut each: impl FnMut(&str)) {
    let mut reader = BufReader::new(stream);
    let mut line = Vec::new();
    while reader
        .by_ref()
        .read_until(b'\n', &mut line)
        .is_ok_and(|read| read > 0)
    {
        if let Ok(text) = std::str::from_utf8(&line) {
            if !text.trim().is_empty() {
                each(text);
            }
        }
        line.clear();
    }
}
