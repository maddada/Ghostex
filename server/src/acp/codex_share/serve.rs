//! The sharing program: owns one `codex app-server --stdio` and lets the chat hosts of its group
//! talk to it, until some minutes after the last one left.

use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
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

use super::connect::{read_line, NotShared, ShareFiles, StartLock};
use super::outbox::{outbox, OutboxOut};
use super::router::{Router, NOBODY};
use super::EndReason;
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
const TICK: Duration = Duration::from_millis(500);

/// Set by SIGTERM, which is how the memory guard asks for a Codex with less memory.
static ASKED_TO_END: AtomicBool = AtomicBool::new(false);

extern "C" fn end_was_asked(_signal: libc::c_int) {
    ASKED_TO_END.store(true, Ordering::Release);
}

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

pub(super) struct Codex {
    child: Child,
    _lifetime: ChildLifetime,
    lines: mpsc::Receiver<String>,
    last_words: Arc<Mutex<Vec<String>>>,
}

fn serve(key: &str) -> i32 {
    // The CLI lets a closed pipe end it (`reset_sigpipe`); here a chat may write just as Codex dies,
    // and this program must stay to say so and to clean up.
    // SAFETY: only the dispositions of two signals, before any thread starts; the handler only
    // stores to an atomic.
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_IGN);
        libc::signal(
            libc::SIGTERM,
            end_was_asked as extern "C" fn(libc::c_int) as libc::sighandler_t,
        );
    }
    take_in_orphans();
    let answer = |answer: Value| {
        println!("{answer}");
        let _ = std::io::stdout().flush();
    };
    let files = ShareFiles::of(key);
    let started = read_line(&mut std::io::stdin())
        .ok_or_else(|| NotShared::because("it was given nothing to start"))
        .and_then(|order| start_codex(&order, &files, super::identity::login_of_this_program));
    let (mut codex, router) = match started {
        Ok(started) => started,
        Err(error) => {
            log(&format!("not started: {}", error.why));
            answer(json!({ "error": error.why, "again": error.again }));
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
    super::connect::remove_old_files(&files.dir);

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
                    stop_strays(&router);
                }
            }
            // The socket goes first: a chat that notices starts a new program at once. The loop
            // below tells them, once it knows how Codex went.
            remove_own_socket(&own_socket.0, own_socket.1);
            ended.store(true, Ordering::Release);
        });
    }

    {
        // Not the loop below: a Codex that reads nothing would hold it up here.
        let (router, ended) = (router.clone(), ended.clone());
        thread::spawn(move || {
            while !ended.load(Ordering::Acquire) {
                thread::sleep(TICK);
                if router.tick(Instant::now()) {
                    stop_strays(&router);
                }
                reap_orphans(codex_pid);
            }
        });
    }

    let chats = Arc::new(AtomicUsize::new(0));
    let mut empty_since = Instant::now();
    let mut ending = None;
    let mut looked_at_kernel: Option<Instant> = None;
    let mut looked_at_codex = Instant::now();
    loop {
        // Not every time: what Linux ended a moment before Codex's output ends would count as old.
        if looked_at_kernel.is_none_or(|at| at.elapsed() >= Duration::from_secs(10)) {
            crate::acp::out_of_memory::look();
            looked_at_kernel = Some(Instant::now());
        }
        if ending.is_none() && !ended.load(Ordering::Acquire) {
            let passed = std::mem::replace(&mut looked_at_codex, Instant::now()).elapsed();
            if router.look_whether_alive(passed) {
                // Not here: a Codex that reads nothing would hold up this loop, which has to end it.
                let router = router.clone();
                thread::spawn(move || router.ask_if_there());
            }
            let asked = ASKED_TO_END.load(Ordering::Acquire);
            ending = router
                .must_end()
                .or_else(|| asked.then_some(EndReason::Memory));
            if let Some(why) = ending {
                // In this order: nobody joins any more, every chat knows why before its connection
                // ends, and Codex is gone before any of them opens its conversation elsewhere.
                remove_own_socket(&files.socket, socket);
                if why != EndReason::Frozen {
                    router.say_goodbye(why);
                }
                force_kill_child(&mut codex.child);
                ended.store(true, Ordering::Release);
                router.codex_ended();
            }
        }
        if ended.load(Ordering::Acquire) {
            let status = status_of_ended(&mut codex.child);
            if ending.is_none()
                && crate::acp::out_of_memory::ending(&mut codex.child).was_by_kernel()
            {
                ending = Some(EndReason::Kernel);
                router.say_goodbye(EndReason::Kernel);
            }
            router.codex_ended();
            let words = codex.last_words.lock().map(|words| words.join(" | "));
            log(&match ending {
                Some(why) => format!("Codex was ended: {why:?}"),
                None => format!(
                    "Codex ended by itself ({status}): {}",
                    words.unwrap_or_default()
                ),
            });
            let until = Instant::now() + Duration::from_secs(3);
            while chats.load(Ordering::Acquire) > 0 && Instant::now() < until {
                thread::sleep(Duration::from_millis(20));
            }
            return 1;
        }
        if let Some(stream) = next_chat(&listener, TICK) {
            welcome(stream, &files, codex_pid, &router, &chats);
        }
        if chats.load(Ordering::Acquire) > 0 {
            empty_since = Instant::now();
        } else if empty_since.elapsed() >= IDLE_LIMIT {
            // Nobody can start or join while this is held, so no chat meets a program that ends. Nor
            // where our folder was removed (a test server's): waiting for it kept Codex for good.
            let lock = StartLock::take(&files.lock, Duration::ZERO);
            if lock.is_err() && files.dir.exists() {
                continue;
            }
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

fn stop_strays(router: &Arc<Router>) {
    let router = router.clone();
    thread::spawn(move || router.leave(NOBODY));
}

/// How Codex ended. It may have closed its output and live on, which would hold up its chats.
fn status_of_ended(codex: &mut Child) -> String {
    let until = Instant::now() + Duration::from_secs(1);
    loop {
        match codex.try_wait() {
            Ok(Some(status)) => return status.to_string(),
            Ok(None) if Instant::now() < until => thread::sleep(Duration::from_millis(20)),
            _ => {
                force_kill_child(codex);
                return "it only closed its output".to_string();
            }
        }
    }
}

/// CDXC:AgentProviders 2026-12-28 WHY: a command that detached itself (`setsid`, a double fork) goes to init once the shell that started it ends, and with a cleaned environment nothing then says that an agent started it: it could speak as the user (agent_hooks/ancestor_session.rs). Such processes come to this program instead, so the walk up from them ends here.
fn take_in_orphans() {
    #[cfg(target_os = "linux")]
    // SAFETY: sets one flag of this process.
    unsafe {
        let on: libc::c_ulong = 1;
        libc::prctl(libc::PR_SET_CHILD_SUBREAPER, on);
    }
}

/// Forgets the ended ones among them, as init would. Codex itself is `codex.child`'s to wait for.
fn reap_orphans(codex_pid: u32) {
    #[cfg(target_os = "linux")]
    loop {
        // SAFETY: a plain C buffer the call fills in; `WNOWAIT` leaves the process as it is.
        let pid = unsafe {
            let mut info: libc::siginfo_t = std::mem::zeroed();
            let options = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;
            if libc::waitid(libc::P_ALL, 0, &mut info, options) != 0 {
                return;
            }
            info.si_pid()
        };
        if pid <= 0 || u32::try_from(pid) == Ok(codex_pid) {
            return;
        }
        // SAFETY: an ended child of this process that nothing else here waits for.
        unsafe {
            libc::waitpid(pid, std::ptr::null_mut(), libc::WNOHANG);
        }
    }
    #[cfg(not(target_os = "linux"))]
    let _ = codex_pid;
}

/// Each line of `from`, until its end. One that is no text loses only its broken characters.
fn each_line(from: impl Read, mut each: impl FnMut(String) -> bool) {
    let mut reader = BufReader::new(from);
    let mut line = Vec::new();
    while reader
        .read_until(b'\n', &mut line)
        .is_ok_and(|read| read > 0)
    {
        let text = String::from_utf8_lossy(&line);
        if !each(text.trim_end_matches(['\n', '\r']).to_string()) {
            break;
        }
        line.clear();
    }
}

/// Starts Codex and asks it to begin, which also tells its version.
///
/// CDXC:AgentProviders 2026-12-28 WHY:
/// The login is part of what names this program, and Codex reads it once, when it starts. When the folder's login was switched between a chat's look at it and that moment, a program under the old login's name ran on the new one, and every later chat of the old login joined it. So the login is read again before Codex starts and once it answered; if it is not the one in the name, this Codex is thrown away and the chat looks again.
pub(super) fn start_codex(
    order: &Value,
    files: &ShareFiles,
    login_now: impl Fn() -> String,
) -> Result<(Codex, Router), NotShared> {
    // After an update a chat of the old version can start the new version's program.
    if order["protocol"] != super::identity::SHARE_PROTOCOL {
        return Err(NotShared::because(
            "Ghostex was updated since this chat started",
        ));
    }
    let same_login = || order["login"].as_str() == Some(login_now().as_str());
    let login_changed = || NotShared {
        why: "Codex's login just changed".to_string(),
        again: true,
    };
    if !same_login() {
        return Err(login_changed());
    }
    end_left_behind(&files.record);
    let prog = order["prog"].as_str().unwrap_or_default();
    let argv = order["argv"].as_array().into_iter().flatten();
    let mut command = Command::new(prog);
    if let Some(codex) = order["workerCodex"].as_str() {
        command.env(ghostex_paths::codex_workers::EXEC_ENV, codex);
    }
    command
        .args(argv.filter_map(Value::as_str))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = end_with_host(&mut command)
        .spawn()
        .map_err(|error| NotShared::because(format!("{prog}: {error}")))?;
    let lifetime = ChildLifetime::attach(&child, None);
    if let Ok(started) = crate::session_chat_fleet_process::process_started_at(child.id().into()) {
        let record = json!({ "codexPid": child.id(), "startedAtMs": started });
        let _ = std::fs::write(&files.record, record.to_string());
    }
    let (Some(mut stdin), Some(stdout), Some(stderr)) =
        (child.stdin.take(), child.stdout.take(), child.stderr.take())
    else {
        force_kill_child(&mut child);
        return Err(NotShared::because("no pipes to Codex"));
    };
    let (sender, lines) = mpsc::channel();
    thread::spawn(move || each_line(stdout, |line| sender.send(line).is_ok()));
    let last_words = Arc::new(Mutex::new(Vec::new()));
    {
        let last_words = last_words.clone();
        thread::spawn(move || {
            each_line(stderr, |line| {
                if let Ok(mut words) = last_words.lock() {
                    words.push(line.chars().take(300).collect::<String>());
                    let extra = words.len().saturating_sub(3);
                    words.drain(..extra);
                }
                true
            });
        });
    }
    let mut codex = Codex {
        child,
        _lifetime: lifetime,
        lines,
        last_words,
    };
    match initialize(&mut stdin, &codex.lines, &order["client"]) {
        Ok(_) if !same_login() => {
            force_kill_child(&mut codex.child);
            let _ = std::fs::remove_file(&files.record);
            Err(login_changed())
        }
        Ok(initialized) => match shared_version(&initialized) {
            Ok(()) => {
                let _ = writeln!(stdin, "{}", json!({ "method": "initialized" }));
                Ok((codex, Router::new(Box::new(stdin), initialized)))
            }
            Err(too_old) => {
                force_kill_child(&mut codex.child);
                // The key names this very Codex, so the next chat need not try again.
                let _ = std::fs::write(&files.unfit, &too_old);
                Err(NotShared::because(too_old))
            }
        },
        Err(error) => {
            force_kill_child(&mut codex.child);
            Err(NotShared::because(error))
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
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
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
    let (sender, lines) = outbox();
    let mut out = stream.try_clone()?;
    let writer = thread::spawn(move || {
        while let Some(mut line) = lines.take() {
            line.push('\n');
            if !write_patiently(&mut out, line.as_bytes(), &lines) {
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

/// Waits as long as it takes until the chat reads, unless its connection is to end: how far a chat
/// may fall behind is the outbox's to say.
fn write_patiently(out: &mut UnixStream, mut bytes: &[u8], lines: &OutboxOut) -> bool {
    while !bytes.is_empty() {
        match out.write(bytes) {
            Ok(0) => return false,
            Ok(written) => bytes = &bytes[written..],
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                if lines.is_closed() {
                    return false;
                }
            }
            Err(_) => return false,
        }
    }
    true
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A program named after one login that runs on another gives later chats the wrong account,
    /// and nobody sees it.
    #[test]
    fn a_codex_whose_login_changed_while_it_started_is_thrown_away() {
        let dir = std::env::temp_dir().join(format!("ghostex-codex-share-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let codex = dir.join("codex");
        let stand_in = r#"#!/bin/sh
echo $$ > "$(dirname "$0")/pid"
read -r line
echo '{"id":0,"result":{"userAgent":"ghostex/0.180.0 (test)"}}'
exec sleep 60
"#;
        std::fs::write(&codex, stand_in).unwrap();
        std::fs::set_permissions(&codex, std::fs::Permissions::from_mode(0o755)).unwrap();
        let file = |ending: &str| dir.join(format!("group.{ending}"));
        let files = ShareFiles {
            dir: dir.clone(),
            socket: file("sock"),
            lock: file("lock"),
            record: file("json"),
            unfit: file("unfit"),
            secret: file("key"),
        };
        let order = json!({
            "protocol": super::super::identity::SHARE_PROTOCOL,
            "login": "before",
            "prog": codex,
            "argv": [],
            "client": {},
        });

        let looks = AtomicUsize::new(0);
        let switched_meanwhile = || match looks.fetch_add(1, Ordering::AcqRel) {
            0 => "before".to_string(),
            _ => "after".to_string(),
        };
        let refused = start_codex(&order, &files, switched_meanwhile)
            .err()
            .unwrap();
        assert!(refused.again);
        let pid = std::fs::read_to_string(dir.join("pid")).unwrap();
        // SAFETY: signal 0 only asks whether the process is there.
        assert_ne!(unsafe { libc::kill(pid.trim().parse().unwrap(), 0) }, 0);

        let Ok((mut started, _)) = start_codex(&order, &files, || "before".to_string()) else {
            panic!("the login did not change");
        };
        force_kill_child(&mut started.child);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
