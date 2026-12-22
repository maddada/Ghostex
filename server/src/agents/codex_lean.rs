//! Lean Codex: Codex started without its own computer use, browser use, image generation, apps,
//! plugins and skill search, for work that never needs them.
//!
//! CDXC:AgentProviders 2026-11-20 DECISION:
//! The user picked option B of the "Codex dry mode" research (Pietro Schirano's `codex exec`
//! subagent command, measured at about 3.2k fewer prompt tokens per request, about 12%, and about
//! 1.7s faster to start, all of it from the feature flags): Ghostex's own background Codex calls
//! (title generation, Catch me up, commit messages) always pass `--disable` for these features,
//! and "Lean Codex workers" (Settings > Agents, off by default) gives Codex threads a coordinator
//! starts the same flags; sessions the user starts never get them.
//! CDXC:AgentProviders 2026-11-21 DECISION: GitHub #700, item 3 (the user picked all three, Q4328
//! A): Lean Codex workers also covers the Codex sessions a lead starts with `ghostex agents create
//! --lead` (`LEAD_WORKER_KEY`, written by the link once it holds and read at the session's first
//! start, zmx/session_glue.rs), which work for another session the way a coordinator's threads do;
//! a session later linked with `agents link` was started by the user and keeps everything, and an
//! unlinked one loses the flags at its next start, as an unlinked thread does. `plugin_discovery_prefetch` is
//! left out (removed upstream, so it does nothing) and so is the post's `-c 'mcp_servers={}'`:
//! Codex merges `-c` tables key by key, so an empty table turns off no MCP server.
//! WHY: Codex refuses to start on a feature name it does not know ("Unknown feature flag"), so only
//! the names the installed Codex lists in `codex features list` are passed, read once per Codex
//! version (`codex --version`, checked at most once a minute); no list, no flags.
//! SEE-ALSO: server/src/agents/launch_plan.rs and resume_plan.rs (the launch hook),
//! server/src/server/title_generation/title_command.rs and commit_message_generation.rs (the
//! background calls), server/src/ghostex_cli/coordinator/threads.rs (`start-thread` marks the
//! create), apps/desktop/src/app/window/settings_modal/tabs/agents/model.rs (the title command
//! preview names the same features), packages/settings-catalog/src/pages/agents.rs (the row).

use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{Map, Value};

/// The Codex features a lean Codex runs without.
pub(crate) const LEAN_CODEX_FEATURES: [&str; 11] = [
    "plugins",
    "apps",
    "remote_plugin",
    "plugin_sharing",
    "browser_use",
    "browser_use_external",
    "computer_use",
    "image_generation",
    "in_app_browser",
    "skill_search",
    "skill_mcp_dependency_install",
];

/// The Codex multi-agent features a coordinator runs without so it starts Ghostex worker threads
/// instead of native Codex subagents (CDXC:Coordinators 2026-12-09 in coordinators/question_ping.rs).
/// Worker threads and ordinary sessions keep them.
pub(crate) const COORDINATOR_CODEX_SUBAGENT_FEATURES: [&str; 2] = ["multi_agent", "multi_agent_v2"];

/// Settings > Agents > Lean Codex workers.
pub(crate) const LEAN_CODEX_WORKERS_SETTING: &str = "leanCodexWorkers";

/// The create param `coordinator start-thread` sends, and the runtime setting that keeps it on the
/// session: this session was started as a coordinator's thread.
pub(crate) const COORDINATOR_THREAD_KEY: &str = "coordinatorThread";

/// The runtime setting a lead link writes on a session `agents create --lead` started for its lead
/// (agents/lead_links `link` with `startedForLead`).
pub(crate) const LEAD_WORKER_KEY: &str = "leadLinkWorker";

const VERSION_CHECK_INTERVAL: Duration = Duration::from_secs(60);
const PROBE_TIMEOUT: Duration = Duration::from_secs(3);

struct KnownFeatures {
    checked_at: Instant,
    version: String,
    known: Vec<String>,
}

/// First-column feature names from `codex features list`, cached once per installed Codex version.
fn installed_codex_feature_names() -> Vec<String> {
    installed_codex_features().1
}

/// The installed Codex's `--version` line (empty when it can't be asked) and its feature names.
fn installed_codex_features() -> (String, Vec<String>) {
    // Unit tests assert exact commands, which must not depend on the Codex installed here.
    if cfg!(test) {
        return (String::new(), Vec::new());
    }
    static CACHE: Mutex<Option<KnownFeatures>> = Mutex::new(None);
    let mut cache = CACHE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(known) = cache
        .as_ref()
        .filter(|known| known.checked_at.elapsed() < VERSION_CHECK_INTERVAL)
    {
        return (known.version.clone(), known.known.clone());
    }
    let Some(version) = run_installed_codex(&["--version"])
        .map(|output| output.trim().to_string())
        .filter(|version| !version.is_empty())
    else {
        return (String::new(), Vec::new());
    };
    if let Some(known) = cache.as_mut().filter(|known| known.version == version) {
        known.checked_at = Instant::now();
        return (version, known.known.clone());
    }
    let Some(listed) = run_installed_codex(&["features", "list"]) else {
        return (version, Vec::new());
    };
    let known = parse_codex_feature_names(&listed);
    let lean_flags = format_disable_flags(&LEAN_CODEX_FEATURES, &known);
    eprintln!("[codex-lean] {version}: background calls and lean workers run with{lean_flags}");
    *cache = Some(KnownFeatures {
        checked_at: Instant::now(),
        version: version.clone(),
        known: known.clone(),
    });
    (version, known)
}

fn parse_codex_feature_names(listed: &str) -> Vec<String> {
    listed
        .lines()
        .filter_map(|line| line.split_whitespace().next())
        .map(str::to_string)
        .collect()
}

fn matching_features(wanted: &[&str], known: &[String]) -> Vec<String> {
    wanted
        .iter()
        .filter(|feature| known.iter().any(|name| name == **feature))
        .map(|feature| (*feature).to_string())
        .collect()
}

fn format_disable_flags(wanted: &[&str], known: &[String]) -> String {
    matching_features(wanted, known)
        .into_iter()
        .map(|feature| format!(" --disable {feature}"))
        .collect()
}

/// ` --disable <feature>` for each lean feature the installed Codex knows, or an empty string when
/// Codex can't be asked.
pub(crate) fn lean_codex_flags() -> String {
    format_disable_flags(&LEAN_CODEX_FEATURES, &installed_codex_feature_names())
}

/// Feature names to pass to `--disable` for a Codex coordinator so native subagents are off at
/// launch, filtered to features the installed Codex actually lists.
pub(crate) fn coordinator_codex_disabled_features() -> Vec<String> {
    matching_features(
        &COORDINATOR_CODEX_SUBAGENT_FEATURES,
        &installed_codex_feature_names(),
    )
}

/// Feature names to pass to `--disable` for a Coordinator v2 Codex session: native subagents plus
/// the lean Codex feature set (plugins, apps, browser/computer use, image generation, skill
/// search), filtered to features the installed Codex actually lists (Q1094).
pub(crate) fn coordinator_v2_codex_disabled_features() -> Vec<String> {
    let known = installed_codex_feature_names();
    let mut features = matching_features(&COORDINATOR_CODEX_SUBAGENT_FEATURES, &known);
    for feat in matching_features(&LEAN_CODEX_FEATURES, &known) {
        if !features.contains(&feat) {
            features.push(feat);
        }
    }
    features
}

/// Whether "Lean Codex workers" is on (off by default).
fn lean_codex_workers_enabled() -> bool {
    crate::session_lifecycle::read_sidebar_settings(&crate::paths::get_gxserver_paths(None))
        .and_then(|settings| {
            settings
                .get(LEAN_CODEX_WORKERS_SETTING)
                .and_then(Value::as_bool)
        })
        .unwrap_or(false)
}

/// Whether a session was started as a coordinator's thread (`COORDINATOR_THREAD_KEY`) or by a lead
/// to report to it (`LEAD_WORKER_KEY`).
pub(crate) fn is_lean_worker(runtime_settings: Option<&Map<String, Value>>) -> bool {
    [COORDINATOR_THREAD_KEY, LEAD_WORKER_KEY].iter().any(|key| {
        runtime_settings
            .and_then(|settings| settings.get(*key))
            .and_then(Value::as_bool)
            == Some(true)
    })
}

/// Feature names to pass to `--disable` for a Non-CLI lean Codex worker when "Lean Codex workers"
/// is enabled in Settings.
pub(crate) fn lean_codex_disabled_features_if_enabled() -> Vec<String> {
    if cfg!(test) || !lean_codex_workers_enabled() {
        return Vec::new();
    }
    lean_codex_flags()
        .split_whitespace()
        .filter(|tok| *tok != "--disable")
        .map(str::to_string)
        .collect()
}

/// `command` with the lean flags when it starts Codex for a coordinator's thread or a lead's linked
/// session while "Lean Codex workers" is on; every other command as it is.
///
/// CDXC:AgentProviders 2026-11-25 FIX:
/// GitHub #758: a Native Codex session's command is `ghostex acp-host --agent codex …`, which takes no Codex flags, so the `--disable <feature>` flags added at its first start made every Native Codex thread on a computer with Lean Codex workers on fail with "Unknown acp-host option: --disable" and drop to a shell. A Native Codex gets `--lean-worker` instead (a lead's session is marked only after its plan was made), and the host passes the same `--disable` flags to the Codex it starts (acp/driver_codex.rs).
pub(crate) fn with_lean_codex_worker(
    family: Option<&str>,
    runtime_settings: Option<&Map<String, Value>>,
    command: &str,
) -> String {
    if cfg!(test)
        || family != Some("codex")
        || command.trim().is_empty()
        || !is_lean_worker(runtime_settings)
        || command.contains("--disable plugins")
        || !lean_codex_workers_enabled()
    {
        return command.to_string();
    }
    if crate::acp::acp_family_from_launch_command(command).is_some() {
        if command
            .split_whitespace()
            .any(|word| word == "--lean-worker")
        {
            return command.to_string();
        }
        return format!("{} --lean-worker", command.trim_end());
    }
    format!("{}{}", command.trim_end(), lean_codex_flags())
}

/// The installed `codex`'s stdout for `args`, the way the `--no-daemon` probe finds it
/// (codex_daemon.rs): never through an install-on-demand wrapper.
fn run_installed_codex(args: &[&str]) -> Option<String> {
    #[cfg(windows)]
    {
        let executable = crate::platform::live_path::find("codex", &[]).and_then(|executable| {
            crate::agent_hooks::on_demand::probe_target_path(
                executable,
                "codex",
                &crate::resume_lookup::home_dir(),
            )
        })?;
        let mut command = crate::platform::process::background_command(executable);
        command.args(args);
        crate::agent_hooks::probing::run_command_stdout_with_timeout(command, PROBE_TIMEOUT)
    }
    #[cfg(not(windows))]
    {
        let home = crate::resume_lookup::home_dir();
        let codex = crate::agent_hooks::probing::resolve_probe_command("codex", &home)?;
        let script = std::iter::once(crate::agent_hooks::plugin_sources::shell_quote(&codex))
            .chain(args.iter().map(|arg| arg.to_string()))
            .collect::<Vec<_>>()
            .join(" ");
        crate::agent_hooks::probing::cli_script_stdout(&script, &home, PROBE_TIMEOUT)
    }
}

/// The flags that turn on Codex's own background compaction (`async_compaction`) for a Native
/// Codex chat while Quick Compact is on, or none when the installed Codex lacks it.
///
/// CDXC:AgentProviders 2026-12-22 WHY: Codex writes its summary beside the turn by itself once a
/// thread passes `model_async_compact_threshold_percent` of the model's window (65 by default)
/// and applies it as soon as it is ready, so starting it at 65% would compact chats earlier and
/// more often than with the switch off. As T3 Code found, 85% compacts about as rarely as Codex's
/// own 90% stop and still finishes beside the turn. Codex before 0.163.0 takes only a boolean,
/// and a compact limit the user set (`model_auto_compact_token_limit`) can sit below 85%, so there
/// the plain switch would start at 65%: those chats get it only where the user turned Quick Compact
/// on themselves (`saved_on`), never by default. The feature is still marked under development,
/// hence the warning off.
pub(crate) fn codex_background_compaction_flags(
    codex_home: Option<&std::path::Path>,
    saved_on: bool,
) -> Vec<String> {
    let (version, known) = installed_codex_features();
    if !known.iter().any(|name| name == "async_compaction") {
        return Vec::new();
    }
    let own_limit = codex_home
        .map(std::path::Path::to_path_buf)
        .or_else(|| Some(crate::resume_lookup::home_dir().join(".codex")))
        .and_then(|home| std::fs::read_to_string(home.join("config.toml")).ok())
        .and_then(|config| config.parse::<toml_edit::DocumentMut>().ok())
        .is_some_and(|config| config.contains_key("model_auto_compact_token_limit"));
    let feature = if !own_limit && codex_takes_compaction_threshold(&version) {
        "features.async_compaction={enabled=true,model_async_compact_threshold_percent=85}"
    } else if !saved_on {
        return Vec::new();
    } else {
        "features.async_compaction=true"
    };
    vec![
        "-c".to_string(),
        feature.to_string(),
        "-c".to_string(),
        "suppress_unstable_features_warning=true".to_string(),
    ]
}

/// Whether `codex --version` names 0.163.0 or later, not a prerelease of 0.163.
fn codex_takes_compaction_threshold(version: &str) -> bool {
    let Some(number) = version
        .split_whitespace()
        .find(|word| word.chars().next().is_some_and(|c| c.is_ascii_digit()))
    else {
        return false;
    };
    let (core, prerelease) = number.split_once('-').unwrap_or((number, ""));
    let mut parts = core.split('.').map(|part| part.parse::<u64>().unwrap_or(0));
    let (major, minor) = (parts.next().unwrap_or(0), parts.next().unwrap_or(0));
    major > 0 || minor > 163 || (minor == 163 && prerelease.is_empty())
}
