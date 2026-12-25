//! Claude in Chrome (`--chrome`) for Native and Terminal-based Claude Code sessions.
//!
//! CDXC:AgentProviders 2026-12-22 DECISION:
//! User: "I want it always enabled basically. toggle to turning it off should be only from settings
//! under claude agent -> advanced/power user (in case someone wants to disable it for some reason)
//! i want it enabled in all other cases for native chat and terminal based chats with claude code".
//! One setting, `claudeInChrome` (Settings > Agents > Claude Code, a Power User Flag, on by
//! default), decides for every Claude Code chat this computer starts: new, resumed, forked,
//! coordinator threads, helpers, GBots, every account (cswap slots, CLIProxyAPI hubs), whatever
//! the account's own Claude Code `claudeInChromeDefaultEnabled` says. On passes `--chrome`, off
//! passes `--no-chrome`. This supersedes the Mode menu's per-chat "Claude in Chrome" switch
//! (CDXC:SessionChat 2026-11-28, removed): an old chat's saved `claudeChrome` choice is ignored.
//! `ghostex agents create --chrome` / `start-thread --chrome` are still accepted and change nothing.
//! A Coordinator v2 session itself stays slim and starts without it (Q1094, driver_claude/).
//! WHY: GitHub #790: Claude Code ignores `claudeInChromeDefaultEnabled` in non-interactive
//! (`stream-json`) mode, so Native Claude needs the explicit flag. Ghostex checks `claude --help`
//! first so a Claude CLI without the flag skips it instead of failing startup, and leaves out
//! sessions in a box or brought in from outside (external, Claude cloud), which cannot reach this
//! computer's Chrome or do not run Ghostex's command.

use std::collections::HashMap;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

use serde_json::{Map, Value};

use crate::accounts::claude_resets::ClaudeSlot;
use crate::domain::DomainStateError;

use super::spec::AcpLaunchProfile;

/// The create param `ghostex agents create --chrome` and `ghostex coordinator start-thread --chrome` send.
pub const CLAUDE_CHROME_PARAM: &str = "chrome";
/// Settings > Agents > Claude Code > Claude in Chrome, on when a settings file holds none.
pub(crate) const CLAUDE_IN_CHROME_SETTING: &str = "claudeInChrome";

const HELP_PROBE_TIMEOUT: Duration = Duration::from_secs(5);

/// What the installed `claude --help` lists.
#[derive(Clone, Copy, Default)]
struct ChromeFlags {
    chrome: bool,
    no_chrome: bool,
    /// `--prompt-suggestions`, which Native Claude passes (driver_claude/launch.rs `PROMPT_SUGGESTION_ENV`).
    prompt_suggestions: bool,
    /// `--tools`, used to whitelist slim built-in tools on Coordinator v2 sessions.
    tools: bool,
    /// `--setting-sources`, used to skip project settings/skills on Coordinator v2 sessions.
    setting_sources: bool,
    /// `--strict-mcp-config`, used to skip unrelated global MCPs on Coordinator v2 sessions.
    strict_mcp_config: bool,
    /// `--disable-slash-commands`, used to skip skills on Ghostex's own text jobs.
    disable_slash_commands: bool,
    /// Claude Code runs a plugin's hooks module, as `CLAUDE_HOOK_MODULES_VERSION` says.
    hook_modules: bool,
}

/// CDXC:AgentProviders 2026-12-23 WHY: the first Claude Code Quick Compact's plugin was tried on. Its help lists no flag for hooks modules, and an older one would report the plugin's `hooks.json` as broken, so the version decides.
const CLAUDE_HOOK_MODULES_VERSION: (u64, u64, u64) = (2, 1, 357);

/// Which flags of a text job that needs no tools (agents/lean_text_job.rs) a `claude` accepts.
pub(crate) struct LeanTextJobSupport {
    pub(crate) strict_mcp_config: bool,
    pub(crate) tools: bool,
    pub(crate) disable_slash_commands: bool,
}

type HelpCacheKey = PathBuf;
type HelpCacheEntry = (Option<SystemTime>, u64, ChromeFlags);

static CLAUDE_CHROME_HELP_CACHE: OnceLock<Mutex<HashMap<HelpCacheKey, HelpCacheEntry>>> =
    OnceLock::new();

/// Whether a create request explicitly asked to connect Chrome (accepted, changes nothing: the
/// setting decides).
pub fn claude_chrome_requested(params: &Map<String, Value>) -> bool {
    params.get(CLAUDE_CHROME_PARAM).and_then(Value::as_bool) == Some(true)
}

/// The setting as a settings file holds it (`None`: no file); on when it holds none.
pub(crate) fn enabled_in(settings: Option<&Value>) -> bool {
    settings
        .and_then(|settings| settings.get(CLAUDE_IN_CHROME_SETTING))
        .and_then(Value::as_bool)
        .unwrap_or(true)
}

/// This computer's setting.
pub(crate) fn enabled() -> bool {
    enabled_in(
        crate::shared_settings_file::read_shared_settings_arc(&crate::paths::get_gxserver_paths(
            None,
        ))
        .as_deref(),
    )
}

/// Whether a session runs where Ghostex's Chrome flag does not belong: in a box (which cannot
/// reach this computer's Chrome), or brought in from outside (external, Claude cloud, Teleport).
fn runs_outside_ghostex(runtime_settings: Option<&Map<String, Value>>) -> bool {
    runtime_settings.is_some_and(|runtime| {
        runtime.get("agentbox").is_some_and(Value::is_object)
            || runtime.get("externalSession").and_then(Value::as_bool) == Some(true)
            || runtime.get("claudeCloud").is_some_and(Value::is_object)
            || runtime
                .get(crate::claude_cloud::TELEPORT_RUNTIME_KEY)
                .and_then(Value::as_str)
                .is_some_and(crate::claude_cloud::is_cloud_session_id)
    })
}

/// The Chrome flag a Claude chat starts with: `Some(true)` `--chrome`, `Some(false)`
/// `--no-chrome`, `None` no flag (a box or a session from outside Ghostex). The setting decides;
/// a chat's old saved `claudeChrome` choice is ignored.
pub fn claude_chrome_choice(runtime_settings: Option<&Map<String, Value>>) -> Option<bool> {
    choice_with(runtime_settings, enabled)
}

fn choice_with(
    runtime_settings: Option<&Map<String, Value>>,
    setting_on: impl FnOnce() -> bool,
) -> Option<bool> {
    (!runs_outside_ghostex(runtime_settings)).then(setting_on)
}

/// Whether this chat starts with Chrome connected.
pub fn is_claude_chrome_session(runtime_settings: Option<&Map<String, Value>>) -> bool {
    claude_chrome_choice(runtime_settings) == Some(true)
}

/// Whether this chat starts with Chrome turned off (`--no-chrome`).
pub fn is_claude_chrome_off(runtime_settings: Option<&Map<String, Value>>) -> bool {
    claude_chrome_choice(runtime_settings) == Some(false)
}

/// Refuses `--chrome` on non-Claude agents or sandboxed boxes that cannot reach host Chrome.
pub fn check_claude_chrome_family(
    family: Option<&str>,
    in_box: bool,
) -> Result<(), DomainStateError> {
    if in_box {
        return Err(DomainStateError::bad_request(
            "A session that runs in a box cannot connect Chrome on this computer. Leave out --chrome or the box.",
        ));
    }
    if family == Some("claude") {
        return Ok(());
    }
    let name = family
        .and_then(crate::agents::default_agent_session_title_name)
        .unwrap_or("This agent");
    Err(DomainStateError::bad_request(format!(
        "{name} cannot connect Chrome. --chrome works only with Claude Code sessions."
    )))
}

/// Appends the setting's Chrome flag to a Claude command (`--chrome` or `--no-chrome`; none in a
/// box or a session from outside Ghostex): to a Terminal-mode command only when the installed
/// `claude` CLI accepts the flag, to an `acp-host` command always (its Native driver checks the CLI
/// itself, `native_chrome_flag`).
pub(crate) fn with_claude_chrome_flag(
    family: Option<&str>,
    runtime_settings: Option<&Map<String, Value>>,
    command: &str,
) -> String {
    command_with_flag(
        family,
        command,
        || claude_chrome_choice(runtime_settings),
        || claude_cli_chrome_flags(None),
    )
}

fn command_with_flag(
    family: Option<&str>,
    command: &str,
    choice: impl FnOnce() -> Option<bool>,
    cli_flags: impl FnOnce() -> ChromeFlags,
) -> String {
    let trimmed = command.trim_end();
    if family != Some("claude")
        || trimmed.is_empty()
        || trimmed.starts_with("agentbox ")
        || trimmed
            .split_whitespace()
            .any(|token| token == "--chrome" || token == "--no-chrome")
    {
        return command.to_string();
    }
    let Some(on) = choice() else {
        return command.to_string();
    };
    if super::acp_family_from_launch_command(trimmed).is_none() {
        let flags = cli_flags();
        if !(if on { flags.chrome } else { flags.no_chrome }) {
            return command.to_string();
        }
    }
    format!("{trimmed} {}", if on { "--chrome" } else { "--no-chrome" })
}

/// The flag a Native-to-Terminal switch adds, when the installed `claude` accepts it (spec.rs
/// `build_cli_switch_argv_with_options`). A Coordinator v2 stays without Chrome (Q1094).
pub(crate) fn cli_switch_flag(profile: &AcpLaunchProfile) -> Option<&'static str> {
    if !profile.claude_chrome && !profile.claude_chrome_off {
        return None;
    }
    flag_for(
        profile.claude_chrome && !crate::coordinators::launched_as_v2_coordinator(),
        claude_cli_chrome_flags(None),
    )
}

/// The Chrome flag `driver_claude` passes on this Native Claude launch or resume: the profile's
/// (`--chrome`/`--no-chrome` on the `acp-host` command), else the setting, for a launch built
/// without either. None when the installed `claude` does not list the flag. A Coordinator v2
/// starts with `--no-chrome`, keeping its slim tool set (Q1094).
pub(crate) fn native_chrome_flag(
    profile: &AcpLaunchProfile,
    prog: &str,
    v2_coordinator: bool,
) -> Option<&'static str> {
    let on = native_wants_chrome(profile, v2_coordinator, enabled);
    let flags = claude_cli_chrome_flags(Some(prog));
    if on && !flags.chrome {
        eprintln!(
            "[Native] Skipping --chrome: installed Claude Code CLI does not advertise --chrome."
        );
    }
    flag_for(on, flags)
}

fn native_wants_chrome(
    profile: &AcpLaunchProfile,
    v2_coordinator: bool,
    setting_on: impl FnOnce() -> bool,
) -> bool {
    !v2_coordinator
        && if profile.claude_chrome || profile.claude_chrome_off {
            profile.claude_chrome
        } else {
            setting_on()
        }
}

/// `--chrome` or `--no-chrome`, when the installed `claude` lists it.
fn flag_for(on: bool, flags: ChromeFlags) -> Option<&'static str> {
    if on {
        flags.chrome.then_some("--chrome")
    } else {
        flags.no_chrome.then_some("--no-chrome")
    }
}

/// Resolves the `.claude.json` file that Claude Code itself will read for this session's
/// account/home (read-only).
fn resolve_claude_config_json_path(
    profile: &AcpLaunchProfile,
    acp_envs: &[(String, String)],
) -> Option<PathBuf> {
    if let Some((_, dir)) = acp_envs
        .iter()
        .find(|(key, value)| key == "CLAUDE_CONFIG_DIR" && !value.trim().is_empty())
    {
        return Some(PathBuf::from(dir).join(".claude.json"));
    }

    let env_config_dir = std::env::var_os("CLAUDE_CONFIG_DIR")
        .map(PathBuf::from)
        .filter(|path| !path.as_os_str().is_empty());
    let home = crate::accounts::launch::home().ok()?;

    // `cswap run <slot>` starts the slot's own profile, except for the slot whose account is the
    // default login, which cswap starts on the default login unless `CLAUDE_CONFIG_DIR` already
    // names the slot's profile (default_login.rs). A slot Ghostex cannot read gives no answer
    // rather than another account's file.
    if let Some(wrapper) = profile.account_wrapper.as_ref() {
        let slot = ClaudeSlot::read(&home, &wrapper.slot).ok()?;
        let session_dir = PathBuf::from(slot.session_dir());
        let on_default_login = slot.names_default_login(&home)
            && env_config_dir.as_deref() != Some(session_dir.as_path());
        if on_default_login {
            return Some(ghostex_paths::agent_homes::claude_json_path(&home));
        }
        return Some(session_dir.join(".claude.json"));
    }

    Some(match env_config_dir {
        Some(dir) => dir.join(".claude.json"),
        None => ghostex_paths::agent_homes::claude_json_path(&home),
    })
}

/// The folder Claude Code reads its own `settings.json` from for this session's account.
pub(crate) fn resolve_claude_config_dir(
    profile: &AcpLaunchProfile,
    acp_envs: &[(String, String)],
) -> Option<PathBuf> {
    let config_json = resolve_claude_config_json_path(profile, acp_envs)?;
    let dir = config_json.parent()?;
    // The default login keeps `.claude.json` beside `.claude`, every other account inside it.
    let home = crate::accounts::launch::home().ok()?;
    Some(
        if config_json == ghostex_paths::agent_homes::claude_json_path(&home) {
            dir.join(".claude")
        } else {
            dir.to_path_buf()
        },
    )
}

/// Whether the installed `claude` CLI accepts `--prompt-suggestions`; one older than it would
/// refuse to start with it.
pub(crate) fn claude_cli_supports_prompt_suggestions(prog_hint: Option<&str>) -> bool {
    claude_cli_chrome_flags(prog_hint).prompt_suggestions
}

/// Whether the installed `claude` CLI accepts `--tools`.
pub(crate) fn claude_cli_supports_tools(prog_hint: Option<&str>) -> bool {
    claude_cli_chrome_flags(prog_hint).tools
}

/// Whether the installed `claude` CLI accepts `--setting-sources`.
pub(crate) fn claude_cli_supports_setting_sources(prog_hint: Option<&str>) -> bool {
    claude_cli_chrome_flags(prog_hint).setting_sources
}

/// Whether the installed `claude` CLI accepts `--strict-mcp-config`.
pub(crate) fn claude_cli_supports_strict_mcp_config(prog_hint: Option<&str>) -> bool {
    claude_cli_chrome_flags(prog_hint).strict_mcp_config
}

/// Whether the installed `claude` runs a plugin's hooks module (claude_in_place_compaction.rs).
pub(crate) fn claude_cli_takes_hook_modules(prog_hint: Option<&str>) -> bool {
    claude_cli_chrome_flags(prog_hint).hook_modules
}

/// Whether `claude --version`'s answer (`2.1.357 (Claude Code)`) is new enough for hooks modules.
fn takes_hook_modules(version: &str) -> bool {
    let number = version.split_whitespace().next().unwrap_or_default();
    let mut parts = number.split('.').map(|part| {
        let digits = part.split(|ch: char| !ch.is_ascii_digit()).next();
        digits.and_then(|digits| digits.parse::<u64>().ok())
    });
    let (Some(Some(major)), Some(Some(minor)), Some(Some(patch))) =
        (parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    (major, minor, patch) >= CLAUDE_HOOK_MODULES_VERSION
}

/// What the `claude` a text job runs (`prog_hint`) accepts, from one reading of its help.
pub(crate) fn claude_cli_lean_text_job_support(prog_hint: Option<&str>) -> LeanTextJobSupport {
    let flags = claude_cli_chrome_flags(prog_hint);
    LeanTextJobSupport {
        strict_mcp_config: flags.strict_mcp_config,
        tools: flags.tools,
        disable_slash_commands: flags.disable_slash_commands,
    }
}

/// The Chrome flags `claude --help` lists (cached per binary path, mtime, and size). None when
/// Claude is not found or does not answer.
fn claude_cli_chrome_flags(prog_hint: Option<&str>) -> ChromeFlags {
    let Some(executable) = resolve_claude_executable_for_probe(prog_hint) else {
        return ChromeFlags::default();
    };
    let meta = std::fs::metadata(&executable).ok();
    let stamp = meta
        .as_ref()
        .map(|m| (m.modified().ok(), m.len()))
        .unwrap_or((None, 0));

    if let Ok(cache) = CLAUDE_CHROME_HELP_CACHE
        .get_or_init(Default::default)
        .lock()
    {
        if let Some(&(cached_mtime, cached_len, flags)) = cache.get(&executable) {
            if stamp.0.is_some() && cached_mtime == stamp.0 && cached_len == stamp.1 {
                return flags;
            }
        }
    }

    let flags = probe_help_chrome_flags(&executable);
    if stamp.0.is_some() {
        if let Ok(mut cache) = CLAUDE_CHROME_HELP_CACHE
            .get_or_init(Default::default)
            .lock()
        {
            cache.insert(executable, (stamp.0, stamp.1, flags));
        }
    }
    flags
}

fn resolve_claude_executable_for_probe(prog_hint: Option<&str>) -> Option<PathBuf> {
    let home = crate::accounts::launch::home().ok();
    if let Some(hint) = prog_hint.map(str::trim).filter(|s| !s.is_empty()) {
        let stem = Path::new(hint)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(hint);
        if !matches!(stem, "cswap" | "cswap.exe") {
            let candidate = PathBuf::from(hint);
            if candidate.components().count() > 1 {
                if candidate.is_file() {
                    return Some(candidate);
                }
            } else if let Some(home) = home.as_deref() {
                if let Some(found) = crate::accounts::helpers::probe_executable(home, hint) {
                    return Some(found);
                }
            }
        }
    }
    home.as_deref()
        .and_then(|home| crate::accounts::helpers::probe_executable(home, "claude"))
}

/// What the installed `claude` prints for `arg`, or `None` when it fails or does not answer.
fn claude_cli_answer(executable: &Path, arg: &str) -> Option<String> {
    let mut cmd = crate::platform::process::background_command(executable);
    cmd.arg(arg)
        .env_remove("CLAUDECODE")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = cmd.spawn().ok()?;
    let stdout = child.stdout.take();
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut out) = stdout {
            let _ = out.read_to_end(&mut buf);
        }
        buf
    });
    let deadline = Instant::now() + HELP_PROBE_TIMEOUT;
    let ok = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.success(),
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(25));
            }
            Ok(None) | Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                break false;
            }
        }
    };
    let bytes = reader.join().unwrap_or_default();
    ok.then(|| String::from_utf8_lossy(&bytes).into_owned())
}

fn probe_help_chrome_flags(executable: &Path) -> ChromeFlags {
    let Some(help) = claude_cli_answer(executable, "--help") else {
        return ChromeFlags::default();
    };
    let hook_modules =
        claude_cli_answer(executable, "--version").is_some_and(|text| takes_hook_modules(&text));
    let lists = |flag: &str| {
        help.split_whitespace().any(|token| {
            token.trim_matches(|ch: char| !ch.is_ascii_alphanumeric() && ch != '-') == flag
        })
    };
    ChromeFlags {
        chrome: lists("--chrome"),
        no_chrome: lists("--no-chrome"),
        prompt_suggestions: lists("--prompt-suggestions"),
        tools: lists("--tools"),
        setting_sources: lists("--setting-sources"),
        strict_mcp_config: lists("--strict-mcp-config"),
        disable_slash_commands: lists("--disable-slash-commands"),
        hook_modules,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn runtime(value: Value) -> Map<String, Value> {
        value.as_object().cloned().unwrap()
    }

    const BOTH: ChromeFlags = ChromeFlags {
        chrome: true,
        no_chrome: true,
        prompt_suggestions: false,
        tools: false,
        setting_sources: false,
        strict_mcp_config: false,
        disable_slash_commands: false,
        hook_modules: false,
    };

    #[test]
    fn quick_compacts_plugin_needs_a_claude_that_runs_it() {
        assert!(takes_hook_modules("2.1.357 (Claude Code)"));
        assert!(takes_hook_modules("2.2.0 (Claude Code)"));
        assert!(!takes_hook_modules("2.1.356 (Claude Code)"));
        assert!(!takes_hook_modules("1.9.400"));
        assert!(!takes_hook_modules("not a version"));
    }

    #[test]
    fn the_setting_is_on_unless_turned_off() {
        assert!(enabled_in(None));
        assert!(enabled_in(Some(&json!({}))));
        assert!(enabled_in(Some(&json!({ "claudeInChrome": true }))));
        assert!(!enabled_in(Some(&json!({ "claudeInChrome": false }))));
    }

    #[test]
    fn an_old_saved_choice_no_longer_decides() {
        let off = runtime(json!({ "claudeChrome": false }));
        assert_eq!(choice_with(Some(&off), || true), Some(true));
        let on = runtime(json!({ "claudeChrome": true }));
        assert_eq!(choice_with(Some(&on), || false), Some(false));
        assert_eq!(choice_with(None, || true), Some(true));
    }

    #[test]
    fn boxes_and_sessions_from_outside_get_no_flag() {
        for outside in [
            json!({ "agentbox": { "boxName": "b", "agent": "claude", "provider": "docker" } }),
            json!({ "externalSession": true }),
            json!({ "claudeCloud": { "id": "x" } }),
        ] {
            assert_eq!(choice_with(Some(&runtime(outside)), || true), None);
        }
    }

    #[test]
    fn terminal_commands_get_the_settings_flag() {
        let on = || Some(true);
        let off = || Some(false);
        assert_eq!(
            command_with_flag(Some("claude"), "claude --resume abc", on, || BOTH),
            "claude --resume abc --chrome"
        );
        assert_eq!(
            command_with_flag(
                Some("claude"),
                "cswap run 3 --share-history -- claude",
                off,
                || BOTH
            ),
            "cswap run 3 --share-history -- claude --no-chrome"
        );
    }

    #[test]
    fn other_agents_boxes_and_older_clis_are_left_alone() {
        let on = || Some(true);
        assert_eq!(
            command_with_flag(Some("codex"), "codex", on, || BOTH),
            "codex"
        );
        assert_eq!(
            command_with_flag(Some("claude"), "agentbox run b claude", on, || BOTH),
            "agentbox run b claude"
        );
        assert_eq!(
            command_with_flag(Some("claude"), "claude --chrome", || Some(false), || BOTH),
            "claude --chrome"
        );
        assert_eq!(
            command_with_flag(Some("claude"), "claude", on, ChromeFlags::default),
            "claude"
        );
        assert_eq!(
            command_with_flag(Some("claude"), "claude", || None, || BOTH),
            "claude"
        );
    }

    #[test]
    fn native_follows_the_profile_then_the_setting() {
        let on = AcpLaunchProfile {
            claude_chrome: true,
            ..AcpLaunchProfile::default()
        };
        let off = AcpLaunchProfile {
            claude_chrome_off: true,
            ..AcpLaunchProfile::default()
        };
        let neither = AcpLaunchProfile::default();
        assert!(native_wants_chrome(&on, false, || false));
        assert!(!native_wants_chrome(&off, false, || true));
        assert!(native_wants_chrome(&neither, false, || true));
        assert!(!native_wants_chrome(&neither, false, || false));
        // A Coordinator v2 keeps its slim tool set.
        assert!(!native_wants_chrome(&on, true, || true));
    }

    #[test]
    fn flags_are_passed_only_when_the_cli_lists_them() {
        assert_eq!(flag_for(true, BOTH), Some("--chrome"));
        assert_eq!(flag_for(false, BOTH), Some("--no-chrome"));
        assert_eq!(flag_for(true, ChromeFlags::default()), None);
        assert_eq!(flag_for(false, ChromeFlags::default()), None);
    }
}
