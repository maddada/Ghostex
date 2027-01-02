use std::path::PathBuf;
use std::time::Duration;

use crate::agent_cli::answers::{self, Question};

use super::{default_agent_icon_to_id, default_agent_session_title_name};

const NO_DAEMON_FLAG: &str = "--no-daemon";
/// Codex 0.156.0 added `--no-daemon`; older releases reject it as an unknown argument.
const FIRST_VERSION_WITH_NO_DAEMON: (u64, u64, u64) = (0, 156, 0);
/// `codex --version`. The first launch waits longer for it: without the answer Codex starts without
/// `--no-daemon`.
const VERSION: Question = Question {
    id: "codex-version",
    stands: Duration::from_secs(60),
    wait: Duration::from_secs(3),
    can_mislead: false,
};

/// CDXC:AgentProviders 2026-09-28 DECISION:
/// User: every Codex launch, resume and fork runs with `--no-daemon` on all platforms, for Codex 0.156 and newer. Codex 0.157 turned on its shared background server by default, and that one process keeps the environment of whichever Ghostex terminal started it, so every other Codex's hooks and tool commands reported as that session and the newest Codex took over the first session's conversation (or reached another Ghostex instance's gxserver). Supersedes the 2026-09-26 PlatformSupport decision to keep Codex on its shared server on Windows.
/// SEE-ALSO: server/src/platform/standard_user.rs; server/src/acp/codex_share/mod.rs (Native chats share a Codex of Ghostex's own instead, 2026-12-28).
pub(crate) fn with_codex_no_daemon(agent_id: &str, icon: Option<&str>, command: &str) -> String {
    let is_codex = agent_id == "codex"
        || (default_agent_session_title_name(agent_id).is_none()
            && icon.and_then(default_agent_icon_to_id) == Some("codex"));
    let tokens = command.split_whitespace().collect::<Vec<_>>();
    // `--remote` connects to a chosen server, which Codex refuses to combine with `--no-daemon`.
    if !is_codex
        || tokens.is_empty()
        || tokens
            .iter()
            .any(|token| *token == NO_DAEMON_FLAG || token.starts_with("--remote"))
        || !installed_codex_supports_no_daemon()
    {
        return command.to_string();
    }
    format!("{command} {NO_DAEMON_FLAG}")
}

/// Whether the installed Codex accepts `--no-daemon`; `false` while it has not said its version.
pub(crate) fn installed_codex_supports_no_daemon() -> bool {
    supports_no_daemon(installed_codex_version())
}

/// The same for a session of any agent, which a slow Codex must not hold up.
pub(crate) fn installed_codex_supports_no_daemon_so_far() -> bool {
    let soon = Question {
        wait: answers::SHORT_WAIT,
        ..VERSION
    };
    supports_no_daemon(installed_codex_answer(soon, "--version"))
}

fn supports_no_daemon(version: Option<String>) -> bool {
    version
        .and_then(|version| parse_codex_version(&version))
        .is_some_and(|version| version >= FIRST_VERSION_WITH_NO_DAEMON)
}

/// What the installed Codex prints for `--version`.
pub(super) fn installed_codex_version() -> Option<String> {
    installed_codex_answer(VERSION, "--version")
}

/// Has the installed `codex` say what new chats need to know before one is made: what it has not
/// said yet, or everything `again`.
pub(crate) fn ask_codex_ahead(again: bool) {
    let Some(program) = installed_codex() else {
        return;
    };
    if again || !answers::is_answered(VERSION, &program) {
        installed_codex_version();
    }
    if again || !answers::is_answered(super::codex_lean::FEATURES, &program) {
        super::codex_lean::installed_codex_feature_names();
    }
}

/// The installed `codex`'s answer to `question`, which is asked with `args`.
pub(super) fn installed_codex_answer(question: Question, args: &'static str) -> Option<String> {
    let program = installed_codex()?;
    answers::ask(question, &program, codex_says(args, &program))
}

/// [`installed_codex_answer`] for a caller that holds nobody up: it waits for the answer.
pub(super) fn installed_codex_answer_patiently(
    question: Question,
    args: &'static str,
) -> Option<String> {
    let program = installed_codex()?;
    answers::ask_patiently(question, &program, codex_says(args, &program))
}

fn codex_says(
    args: &'static str,
    program: &std::path::Path,
) -> impl FnOnce(Duration) -> Option<String> + Send + 'static {
    let asked = program.to_path_buf();
    move |limit| {
        #[cfg(windows)]
        {
            let mut command = crate::platform::process::background_command(asked);
            command.args(args.split(' '));
            crate::agent_hooks::probing::run_command_stdout_with_timeout(command, limit)
        }
        #[cfg(not(windows))]
        {
            let codex = crate::agent_hooks::plugin_sources::shell_quote(&asked.to_string_lossy());
            let home = crate::resume_lookup::home_dir();
            crate::agent_hooks::probing::cli_script_stdout(&format!("{codex} {args}"), &home, limit)
        }
    }
}

/// The `codex` new sessions run. Not an install-on-demand wrapper: a question would install Codex
/// (agent_hooks/on_demand.rs).
pub(super) fn installed_codex() -> Option<PathBuf> {
    // Unit tests assert exact commands, which must not depend on the Codex installed on the machine.
    if cfg!(test) {
        return None;
    }
    let home = crate::resume_lookup::home_dir();
    // The native launcher that new sessions resolve, without PowerShell's stale PATH or .ps1 precedence.
    #[cfg(windows)]
    return crate::platform::live_path::find("codex", &[]).and_then(|executable| {
        crate::agent_hooks::on_demand::probe_target_path(executable, "codex", &home)
    });
    #[cfg(not(windows))]
    crate::agent_hooks::probing::resolve_probe_command("codex", &home).map(PathBuf::from)
}

/// `codex --version` prints `codex-cli 0.157.0`; prerelease suffixes such as `0.158.0-alpha.3` compare by their release numbers.
pub(crate) fn parse_codex_version(output: &str) -> Option<(u64, u64, u64)> {
    let version = output
        .split_whitespace()
        .find(|token| token.starts_with(|ch: char| ch.is_ascii_digit()))?;
    let mut parts = version
        .split(|ch: char| !ch.is_ascii_digit())
        .map(str::parse::<u64>);
    Some((
        parts.next()?.ok()?,
        parts.next()?.ok()?,
        parts.next()?.ok()?,
    ))
}
