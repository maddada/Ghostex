//! Antigravity: the usage of the Antigravity CLI (`agy`) signed in on this computer, read from what
//! agy hands its own status line command. Ghostex never signs in to Google for it, never holds or
//! reads a token and never calls a Google service: a plain interactive agy asks with its own
//! sign-in, as itself, and Ghostex only keeps the numbers it prints to its status line.
//!
//! CDXC:AgentProviders 2026-11-29 DECISION:
//! User (Q187): "run just regular agy and write the status command to get usage of it every X mins (pick number that makes sense) and if i hit refresh in the usage pop up also refresh the usage. this way it's safest i believe. but make sure to not start mcp, see if there's a way to disable them when we launch". So a read starts a hidden interactive agy (no print mode, no ACP) in a terminal of its own, with a Ghostex `statusLine` command for that run only (`--settings`, never saved), keeps the `quota` agy passes it, and stops agy. Nothing is typed into agy: it fetches its quota when it starts (agy 1.5.19), so no screen it shows (sign-in, consent) is ever answered. Reads come every 15 minutes while an Antigravity chat ran in the last two hours and hourly otherwise, only while something shows the meter; Refresh reads at once, at most once a minute.
//!
//! CDXC:AgentProviders 2026-11-29 WHY:
//! agy has no switch to start without MCP servers: `--settings` refuses every MCP key (`mcpServers`, `allowedMcpServers`, `mcpEnabled`), the docs name only a per-server `disabled`, and agy starts the servers in `~/.gemini/config/mcp_config.json` even before sign-in. So the hidden agy runs with a home folder of Ghostex's own whose `.gemini/config/` holds an empty `mcp_config.json` (no plugins, hooks or skills either), while `.gemini/antigravity-cli` links to the user's real one so agy finds its settings and sign-in; the system keychain sign-in does not depend on the home folder. The user's agy settings are never edited.
//! SEE-ALSO: server/src/accounts/usage_only/retire.rs (the 2026-11-27 rule this replaced), server/src/cli.rs (`antigravity-usage-status-line`), server/src/acp/host.rs (`note_antigravity_chat`).

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use portable_pty::CommandBuilder;
use serde_json::{json, Value};

use super::http::{self, Failure};
use super::signin::{Progress, SignedIn};
use super::store::{Credential, UsageAccount};
use super::Reading;
use crate::accounts::model::UsageWindow;
use crate::agent_model_pickers::Hidden;
use crate::paths::GxserverPaths;

/// The least time between two reads, even for Refresh.
pub(super) const AT_MOST_EVERY: Duration = Duration::from_secs(60);
/// How long a reading is kept while an Antigravity chat ran in the last [`RECENT_CHAT`].
const BUSY_EVERY: Duration = Duration::from_secs(15 * 60);
/// How long a reading is kept otherwise.
const QUIET_EVERY: Duration = Duration::from_secs(60 * 60);
const RECENT_CHAT: Duration = Duration::from_secs(2 * 60 * 60);
/// How long after Switch Google account reads come every minute, so the entry shows the new
/// account soon after the browser sign-in ends.
const AFTER_SWITCH: Duration = Duration::from_secs(10 * 60);
/// How long agy may take to start and hand its status line a quota.
const READ_TIMEOUT: Duration = Duration::from_secs(45);
/// The first agy that takes `--settings` (1.5.8, its changelog), which this read needs.
const OLDEST_AGY: [u64; 3] = [1, 5, 8];
/// The one identity of this computer's Antigravity entry: agy's own sign-in, whoever it is.
const IDENTITY: &str = "antigravity:this-computer";
/// The folder under gxserver's cache folder the hidden agy runs in.
const FOLDER: &str = "antigravity-usage";
/// gxserver's own command the status line runs (server/src/cli.rs).
pub(crate) const STATUS_LINE_COMMAND: &str = "antigravity-usage-status-line";

const NOT_INSTALLED: &str =
    "The Antigravity CLI isn't installed on this computer. Install it, then try again.";
const SIGNED_OUT: &str =
    "The Antigravity CLI on this computer is signed out. Sign in to Antigravity, then try again.";
const NO_USAGE: &str = "The Antigravity CLI didn't report its usage. Ghostex tries again later.";
const NO_FOLDER: &str = "Ghostex couldn't prepare the folder it reads Antigravity usage in.";

/// When an Antigravity chat last sent a message, in seconds since the epoch (0: never).
static LAST_CHAT: AtomicU64 = AtomicU64::new(0);
/// When Switch Google account last ran, in seconds since the epoch (0: never).
static SWITCHED: AtomicU64 = AtomicU64::new(0);
/// One hidden agy per computer at a time.
static ONE_AGY: Mutex<()> = Mutex::new(());

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// An Antigravity chat sent a message: reads come every 15 minutes for the next two hours.
pub(crate) fn note_chat() {
    LAST_CHAT.store(now_secs(), Ordering::Relaxed);
}

/// Whether `at` (seconds since the epoch, 0 for never) lies within `span` of now.
fn within(at: u64, span: Duration) -> bool {
    at > 0 && now_secs().saturating_sub(at) < span.as_secs()
}

/// How long a reading is kept before agy is started again.
pub(super) fn fresh_for() -> Duration {
    if within(SWITCHED.load(Ordering::Relaxed), AFTER_SWITCH) {
        AT_MOST_EVERY
    } else if within(LAST_CHAT.load(Ordering::Relaxed), RECENT_CHAT) {
        BUSY_EVERY
    } else {
        QUIET_EVERY
    }
}

/// Adding Antigravity in Settings > Accounts: no browser and no token, only a first read from agy.
pub(crate) fn sign_in(paths: &GxserverPaths, progress: &Progress) -> Result<SignedIn, Failure> {
    progress.saving();
    let status = read_status(paths)?;
    let email = status["email"].as_str().unwrap_or_default().to_string();
    Ok(SignedIn {
        identity: IDENTITY.into(),
        name: "Antigravity".into(),
        email,
        credential: Credential::default(),
    })
}

pub(crate) fn read(
    paths: &GxserverPaths,
    account: &UsageAccount,
) -> Result<(Reading, Option<Credential>), Failure> {
    let status = read_status(paths)?;
    // The entry names whoever agy is signed in as now (Switch account signs in someone else).
    let email = status["email"].as_str().unwrap_or_default();
    if !email.is_empty() && email != account.email {
        let _ = super::store::update(paths, &account.id, |saved| saved.email = email.to_string());
    }
    Ok((map(&status), None))
}

/// Settings > Accounts' Switch account on the Antigravity entry: agy's own sign-out over ACP (the
/// `logout` its `initialize` offers), then agy's own sign-in, which opens the browser. Ghostex
/// never switches on its own.
///
/// CDXC:AgentProviders 2026-11-29 DECISION:
/// User (Q188, option A): several Antigravity accounts means switching the one account agy is
/// signed in with, through agy's own sign-out and sign-in, only when the user asks. No side-by-side
/// sign-ins, no private agy folders per account, no undocumented switches, and never an automatic
/// switch (Google's FAQ says automating account rotation is not supported on consumer plans).
pub(crate) fn switch_account(paths: &GxserverPaths, id: &str) -> Result<(), String> {
    let home = crate::resume_lookup::home_dir();
    let program = crate::agent_hooks::probing::resolve_probe_command("agy", &home)
        .ok_or_else(|| NOT_INSTALLED.to_string())?;
    acp_logout(&program, &home)?;
    SWITCHED.store(now_secs(), Ordering::Relaxed);
    super::forget_reading(id);
    let _ = super::store::update(paths, id, |saved| saved.email.clear());
    crate::agent_sign_in::start_antigravity_sign_in(&home)
}

/// Runs `agy acp` as Native chats do and asks it to sign out.
fn acp_logout(program: &str, home: &Path) -> Result<(), String> {
    use std::io::{BufRead, BufReader, Write};
    use std::process::{Command, Stdio};
    const FAILED: &str = "The Antigravity CLI didn't sign out. Try again.";
    let argv = crate::acp::spec::antigravity_acp_argv();
    let mut command = Command::new(program);
    command
        .args(&argv[1..])
        .current_dir(home)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let (key, value) = crate::agent_hooks::probing::AGY_BACKGROUND_AUTO_UPDATE_OFF;
    command.env(key, value);
    crate::platform::process::NoConsoleWindow::no_console_window(&mut command);
    let mut child = command.spawn().map_err(|_| NOT_INSTALLED.to_string())?;
    let mut stdin = child.stdin.take().ok_or(FAILED)?;
    let stdout = child.stdout.take().ok_or(FAILED)?;
    let (done, answer) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            let Ok(message) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            if message["id"] == json!(2) {
                let _ = done.send(message.get("error").is_none());
                return;
            }
        }
        let _ = done.send(false);
    });
    let requests = [
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": 1,
            "clientCapabilities": {},
            "clientInfo": {"name": "ghostex", "version": crate::constants::GXSERVER_VERSION},
        }}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "logout", "params": {}}),
    ];
    for request in requests {
        let _ = writeln!(stdin, "{request}");
    }
    let _ = stdin.flush();
    let signed_out = answer
        .recv_timeout(Duration::from_secs(20))
        .unwrap_or(false);
    drop(stdin);
    let _ = child.kill();
    let _ = child.wait();
    signed_out.then_some(()).ok_or_else(|| FAILED.to_string())
}

/// What agy handed its status line once it knew its quota, or why there is none.
fn read_status(paths: &GxserverPaths) -> Result<Value, Failure> {
    let _one = ONE_AGY.lock().unwrap_or_else(|e| e.into_inner());
    let home = crate::resume_lookup::home_dir();
    let program = crate::agent_hooks::probing::resolve_probe_command("agy", &home)
        .ok_or_else(|| Failure::Unavailable(NOT_INSTALLED.into()))?;
    let version = crate::agent_model_lineups::agy_version(&home);
    if let Some(message) =
        crate::acp::startup_error::antigravity_older_than(version.as_deref(), OLDEST_AGY)
    {
        return Err(Failure::Unavailable(message));
    }
    let folder =
        Folder::prepare(paths, &home).ok_or_else(|| Failure::Unavailable(NO_FOLDER.into()))?;
    let _ = std::fs::remove_file(&folder.status);
    let mut command = CommandBuilder::new(program);
    command.arg("--settings");
    command.arg(&folder.settings);
    command.cwd(&folder.work);
    command.env("HOME", &folder.home);
    #[cfg(windows)]
    command.env("USERPROFILE", &folder.home);
    command.env(
        "PATH",
        crate::agent_hooks::probing::normalize_gxserver_process_path(
            std::env::var("PATH").ok().as_deref(),
            &home,
        ),
    );
    command.env("NO_COLOR", "1");
    let (key, value) = crate::agent_hooks::probing::AGY_BACKGROUND_AUTO_UPDATE_OFF;
    command.env(key, value);
    // The plan's own sign-in, never an API key gxserver was started with (which has no quota).
    for key in ["GEMINI_API_KEY", "GOOGLE_API_KEY"] {
        command.env_remove(key);
    }
    let agy =
        Hidden::spawn_command(command).ok_or_else(|| Failure::Unavailable(NOT_INSTALLED.into()))?;
    let started = Instant::now();
    let result = loop {
        if let Some(status) = read_json(&folder.status).filter(has_quota) {
            // agy may print a fresher quota a moment later; keep the last one.
            std::thread::sleep(Duration::from_millis(1500));
            break Ok(read_json(&folder.status)
                .filter(has_quota)
                .unwrap_or(status));
        }
        let screen = agy.text().to_lowercase();
        if screen.contains("not signed in") || screen.contains("select login method") {
            break Err(Failure::NeedsSignIn(SIGNED_OUT.into()));
        }
        if started.elapsed() > READ_TIMEOUT || agy.out_of_time() {
            break Err(Failure::Unavailable(NO_USAGE.into()));
        }
        std::thread::sleep(Duration::from_millis(250));
    };
    // agy leaves on two Ctrl+C on any screen; dropping it ends whatever is left.
    agy.press(b"\x03", 200);
    agy.press(b"\x03", 500);
    drop(agy);
    let _ = std::fs::remove_file(&folder.status);
    result
}

fn has_quota(status: &Value) -> bool {
    status["quota"]
        .as_object()
        .is_some_and(|quota| !quota.is_empty())
}

fn read_json(path: &Path) -> Option<Value> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

/// The hidden agy's own folder: its home, the folder it runs in, its session settings and the file
/// its status line command writes.
struct Folder {
    home: PathBuf,
    work: PathBuf,
    settings: PathBuf,
    status: PathBuf,
}

impl Folder {
    fn prepare(paths: &GxserverPaths, real_home: &Path) -> Option<Self> {
        let root = paths.app_cache_dir.join(FOLDER);
        let home = root.join("home");
        let work = root.join("work");
        let config = home.join(".gemini").join("config");
        std::fs::create_dir_all(&config).ok()?;
        std::fs::create_dir_all(&work).ok()?;
        // No MCP servers, plugins, hooks or skills: only an empty server list.
        std::fs::write(config.join("mcp_config.json"), "{\"mcpServers\":{}}\n").ok()?;
        let cli = home.join(".gemini").join("antigravity-cli");
        let real_cli = real_home.join(".gemini").join("antigravity-cli");
        if real_cli.is_dir() && std::fs::read_link(&cli).ok().as_deref() != Some(real_cli.as_path())
        {
            if std::fs::symlink_metadata(&cli).is_ok() {
                remove_link_or_folder(&cli).ok()?;
            }
            link_folder(&real_cli, &cli).ok()?;
        }
        let status = root.join("status.json");
        let exe = std::env::current_exe().ok()?;
        let settings = root.join("settings.json");
        let body = json!({
            "statusLine": {
                "type": "command",
                "command": status_line_command(&exe, &status),
                "enabled": true,
            },
            "trustedWorkspaces": [work.to_string_lossy()],
        });
        std::fs::write(&settings, serde_json::to_vec_pretty(&body).ok()?).ok()?;
        Some(Self {
            home,
            work,
            settings,
            status,
        })
    }
}

/// The status line command: gxserver itself, which keeps the payload in `status`.
fn status_line_command(exe: &Path, status: &Path) -> String {
    #[cfg(windows)]
    {
        format!(
            "\"{}\" {STATUS_LINE_COMMAND} \"{}\"",
            exe.display(),
            status.display()
        )
    }
    #[cfg(not(windows))]
    {
        let quote = |text: &str| format!("'{}'", text.replace('\'', "'\\''"));
        format!(
            "{} {STATUS_LINE_COMMAND} {}",
            quote(&exe.to_string_lossy()),
            quote(&status.to_string_lossy())
        )
    }
}

#[cfg(unix)]
fn link_folder(target: &Path, link: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

#[cfg(windows)]
fn link_folder(target: &Path, link: &Path) -> std::io::Result<()> {
    std::os::windows::fs::symlink_dir(target, link)
}

/// Removes a stale link (never what it points at) or a folder agy made before the link existed.
fn remove_link_or_folder(path: &Path) -> std::io::Result<()> {
    let meta = std::fs::symlink_metadata(path)?;
    if meta.file_type().is_symlink() {
        std::fs::remove_file(path).or_else(|_| std::fs::remove_dir(path))
    } else if meta.is_dir() {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    }
}

/// `gxserver antigravity-usage-status-line <file>`: agy's status line command for the hidden read.
/// Keeps the JSON agy pipes in when it carries a quota, and prints nothing (agy would show it).
pub(crate) fn run_status_line_hook(args: Vec<String>) -> std::io::Result<()> {
    let Some(target) = args.first().map(PathBuf::from) else {
        return Ok(());
    };
    let mut text = Vec::new();
    std::io::stdin().take(1024 * 1024).read_to_end(&mut text)?;
    let Ok(payload) = serde_json::from_slice::<Value>(&text) else {
        return Ok(());
    };
    if !has_quota(&payload) {
        return Ok(());
    }
    let temporary = target.with_extension("json.tmp");
    std::fs::write(&temporary, &text)?;
    std::fs::rename(&temporary, &target)
}

/// The quota agy's status line got: `{bucket id: {remaining_fraction, reset_time, disabled}}`. The
/// Gemini 5h and weekly buckets are the account's own `5h` and `7d` windows; every other family
/// (`3p-*`: Claude and GPT) gets the same windows scoped to its name ("Claude/GPT 5h"), as Claude's
/// Sonnet and Codex's Spark limits are.
fn map(status: &Value) -> Reading {
    let mut main = Vec::new();
    let mut scoped = Vec::new();
    let empty = serde_json::Map::new();
    let quota = status["quota"].as_object().unwrap_or(&empty);
    for (id, bucket) in quota {
        if bucket["disabled"].as_bool() == Some(true) {
            continue;
        }
        let Some((family, short, seconds)) = bucket_window(id) else {
            continue;
        };
        let Some(left) = http::number(&bucket["remaining_fraction"]) else {
            continue;
        };
        let model = (family != "gemini").then(|| family_name(family));
        let window = UsageWindow {
            id: match (&model, short) {
                (None, "5h") => "fiveHour".into(),
                (None, _) => "sevenDay".into(),
                (Some(_), _) => id.clone(),
            },
            label: match &model {
                Some(model) => format!("{model} {short}"),
                None => short.into(),
            },
            used_percent: http::clamp_percent(((1.0 - left.clamp(0.0, 1.0)) * 100.0).round()),
            limit_window_seconds: Some(seconds),
            resets_at: reset_time(bucket),
            model: model.clone(),
        };
        if model.is_some() {
            scoped.push(window);
        } else if !main.iter().any(|w: &UsageWindow| w.id == window.id) {
            main.push(window);
        }
    }
    main.sort_by_key(|window| window.id != "fiveHour");
    scoped.sort_by(|a, b| {
        (a.model.as_deref(), a.limit_window_seconds)
            .cmp(&(b.model.as_deref(), b.limit_window_seconds))
    });
    let mut usage = main;
    usage.extend(scoped);
    let plan = status["plan_tier"]
        .as_str()
        .map(str::trim)
        .filter(|plan| !plan.is_empty())
        .map(str::to_string);
    Reading {
        usage,
        plan,
        details: Vec::new(),
    }
}

/// When a bucket resets; agy writes the epoch for a window nothing has used yet.
fn reset_time(bucket: &Value) -> Option<String> {
    let text = bucket["reset_time"].as_str()?;
    let at = chrono::DateTime::parse_from_rfc3339(text).ok()?;
    (at.timestamp() > 0).then(|| text.to_string())
}

/// A bucket id's family and window: `gemini-5h`, `3p-weekly`.
fn bucket_window(id: &str) -> Option<(&str, &'static str, i64)> {
    if let Some(family) = id.strip_suffix("-5h") {
        Some((family, "5h", 5 * 3600))
    } else {
        id.strip_suffix("-weekly")
            .map(|family| (family, "7d", 7 * 86400))
    }
}

/// The short name a non-Gemini family's windows carry: "Claude/GPT" for the third-party models.
fn family_name(family: &str) -> String {
    match family {
        "3p" => "Claude/GPT".into(),
        other => {
            let mut chars = other.chars();
            chars
                .next()
                .map(|first| first.to_uppercase().chain(chars).collect())
                .unwrap_or_else(|| "Other".into())
        }
    }
}
