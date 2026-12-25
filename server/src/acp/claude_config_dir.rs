//! The Claude profile folder of a Native Claude chat: `CLAUDE_CONFIG_DIR=<folder>` in front of the
//! agent's own command.
//!
//! CDXC:NativeApprovals 2026-12-09 DECISION:
//! User (GitHub #1514, "keep CLAUDE_CONFIG_DIR in Native mode, only that variable, not every env setting"): a custom Claude agent whose command is `CLAUDE_CONFIG_DIR=~/.claude-profiles/work claude` ran Native on the default `~/.claude` (its login, CLAUDE.md, hooks, skills and memory) and showed the "Custom flags ignored" card, while the guide recommends exactly that setup for a separate profile. Native now starts Claude with that folder as `CLAUDE_CONFIG_DIR`, the one variable of the owner's command it honors; every other leading variable is still skipped and named on the card. A chat on a saved account (the account wrapper) or a hub profile keeps the folder Ghostex gives it, as before.
//! WHY the host also sets it in its own environment: the host finds the chat's transcript, its resume file and its task store through `agent_transcripts::claude_project_roots`, which reads the session's own `CLAUDE_CONFIG_DIR` when the lookup runs inside it, so the transcript path the host reports to gxserver lies under the profile, and gxserver's skills list, task store and account reading follow that path.
//! WHY only the user's own devices can save it: a variable in front of an agent's command is gated like a bypass flag (`approval::command_widens_agent_reach`).
//! SEE-ALSO: server/src/acp/spec.rs (`AcpLaunchProfile::claude_config_dir`, `ignored_owner_command_tokens`, `build_acp_server_argv`, `build_cli_switch_argv_with_options`), server/src/acp/host/args.rs (`--claude-config-dir`), server/src/acp/ignored_flags.rs, server/src/agents/launch_plan.rs, resume_plan.rs and fork.rs (where a launch reads the command), server/src/session_chat_skills.rs.

use std::path::{Path, PathBuf};

use super::spec::{split_leading_env_assignments, tokenize_cli_command};

/// The variable Native honors in front of a Claude command.
pub(crate) const VARIABLE: &str = "CLAUDE_CONFIG_DIR";

/// Whether a leading `name=` of `family`'s command is the honored profile folder.
pub(crate) fn is_honored_variable(family: &str, name: &str) -> bool {
    family == "claude" && name == VARIABLE
}

fn is_plain_folder_text(raw: &str) -> bool {
    !raw.is_empty() && raw.len() <= 4096 && !raw.chars().any(char::is_control)
}

/// The folder `CLAUDE_CONFIG_DIR=` names in front of the owner's saved command for `family`, as
/// typed. `None` for every family but Claude.
pub(crate) fn from_owner_command(family: &str, owner_command: Option<&str>) -> Option<String> {
    if family != "claude" {
        return None;
    }
    let raw = owner_command.map(str::trim).filter(|s| !s.is_empty())?;
    let (envs, _) = split_leading_env_assignments(tokenize_cli_command(raw));
    envs.into_iter()
        .rev()
        .find(|(name, _)| name == VARIABLE)
        .map(|(_, value)| value.trim().to_string())
        .filter(|value| is_plain_folder_text(value))
}

/// `CLAUDE_CONFIG_DIR` for the Claude a launch starts without an account wrapper: the owner's
/// folder, unless `envs` (a hub profile's) already names one. Empty for other families.
pub(crate) fn launch_env(
    family: &str,
    profile: &super::spec::AcpLaunchProfile,
    envs: &[(String, String)],
) -> Option<(String, String)> {
    if family != "claude" || envs.iter().any(|(key, _)| key == VARIABLE) {
        return None;
    }
    let home = crate::resume_lookup::home_dir();
    let folder = resolve(
        profile.claude_config_dir.as_deref()?,
        home.is_absolute().then_some(home.as_path()),
    )?;
    Some((VARIABLE.to_string(), folder.to_string_lossy().into_owned()))
}

/// The full path of the folder a launch gives Claude: `~`, `$HOME` and `${HOME}` are the home
/// folder, as the shell of a Terminal-based chat writes them out. `None` when it is not a full
/// path after that, or is the root.
pub(crate) fn resolve(raw: &str, home: Option<&Path>) -> Option<PathBuf> {
    let text = raw.trim();
    if !is_plain_folder_text(text) {
        return None;
    }
    let expanded = match home {
        Some(home) => {
            let rest = ["~", "$HOME", "${HOME}"].iter().find_map(|prefix| {
                let rest = text.strip_prefix(prefix)?;
                (rest.is_empty() || rest.starts_with('/') || rest.starts_with('\\')).then_some(rest)
            });
            match rest {
                Some("") => home.to_path_buf(),
                Some(rest) => home.join(&rest[1..]),
                None => PathBuf::from(text),
            }
        }
        None => PathBuf::from(text),
    };
    (expanded.is_absolute() && expanded.parent().is_some()).then_some(expanded)
}
