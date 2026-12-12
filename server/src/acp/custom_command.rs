//! A custom agent that works like a built-in Native agent runs its own saved Command in Native
//! mode too: the host starts that command followed by the agent's Native arguments (`omp acp`
//! becomes `<the custom Command> acp`), instead of the built-in agent's own program.
//!
//! CDXC:AgentProviders 2026-12-03 WHY:
//! GitHub #1091: a custom agent with Works like OMP and Command `omp --profile claude-api` (or a wrapper script that sets `OMP_PROFILE` and runs `omp`) ran the built-in `omp acp` in Native mode, in OMP's default profile, on its default profile's login and model. The custom Command is what runs in both modes. The host reads it by agent id from this computer's own state folder, copied from the saved agent (`customAgents`, which only the user's own devices may set to a wrapper, path, variable or other flags) each time the agent starts or wakes, so a launch line or a session record never carries it (as acp/local_command.rs does for Any ACP agents). OMP takes it whenever its Command is more than the plain CLI: its Native arguments are one subcommand that follows the profile and model flags (`omp --profile x acp`, checked on omp 19.3.0). Claude takes it only for a Command that starts a wrapper program, not a `claude` binary (2026-12-12 below); the other agents still drop a custom Command's extras in Native and say so on the chat's ignored-flags card.
//!
//! CDXC:AgentProviders 2026-12-12 WHY:
//! GitHub #1580: a user who starts Claude Code through an account switcher (a wrapper script that sets its own `CLAUDE_CONFIG_DIR` and login, then runs the real `claude`) had the wrapper skipped in Native: Ghostex started the bare `claude` directly, on the default profile's login, and the chat hung on an OAuth error. A shell alias or function is no program a Native chat can start, so PATH lookup cannot honor it. A custom agent that works like Claude and whose Command starts a wrapper (a program whose file name is not `claude`, after leading variables and a `command` word, which a Native start skips as a shell would) now runs that Command in Native, with its leading variables and flags, followed by Claude's Native arguments (all flags, so a wrapper that passes its arguments on to `claude` works). A Command whose program is a `claude` binary, plain or by path (`/opt/older/claude`), keeps the built-in Native start, so the selected Ghostex account and the binary's own `--help` probe apply as before, so its extra flags and variables still show on the ignored-flags card and only `CLAUDE_CONFIG_DIR` is honored (CDXC:NativeApprovals 2026-12-09 in acp/claude_config_dir.rs).
//! SEE-ALSO: server/src/agents/launch_plan.rs (`native_custom_agent`), server/src/agents/resume_plan.rs, server/src/agents/fork.rs, server/src/acp/spec.rs (`build_acp_server_argv`, `build_cli_switch_argv_with_options`).

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// Native families whose custom agents run their own Command in Native mode.
const OWN_COMMAND_FAMILIES: &[&str] = &["omp"];

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct SavedCommand {
    id: String,
    command: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct StoreFile {
    #[serde(default)]
    commands: Vec<SavedCommand>,
}

/// A custom agent id as Settings makes them (`custom-<letters, digits, dashes>`).
pub(crate) fn is_valid_custom_agent_id(id: &str) -> bool {
    id.strip_prefix("custom-").is_some_and(|rest| {
        !rest.is_empty()
            && id.len() <= 100
            && rest
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
    })
}

/// Whether a custom agent of `family` with this saved `command` runs its own command in Native:
/// the family takes one, and the command is more than the family's plain CLI with a model and an
/// effort (a wrapper, a path, a variable or other flags).
/// For Claude, only a command whose program file is not named `claude` (a wrapper script, not a
/// path to a `claude` binary or Ghostex's account wrapper) runs as its own.
pub(crate) fn runs_own_command(family: &str, command: &str) -> bool {
    if family == "claude" {
        return starts_other_program(family, command);
    }
    OWN_COMMAND_FAMILIES.contains(&family)
        && !command.trim().is_empty()
        && (!super::spec::ignored_owner_command_tokens(family, Some(command)).is_empty()
            // An account wrapper typed into a custom agent's command is its own command
            // (the card ignores it only because Ghostex writes it for saved accounts).
            || super::spec::account_wrapper_width(
                family,
                &super::spec::split_leading_env_assignments(super::spec::tokenize_cli_command(
                    command,
                ))
                .1,
            ) > 0)
}

/// Whether `command` (after its leading variables and an optional `command`) starts a program
/// whose file name is not `family`'s plain CLI name.
fn starts_other_program(family: &str, command: &str) -> bool {
    let words = program_words(
        super::spec::split_leading_env_assignments(super::spec::tokenize_cli_command(command)).1,
    );
    // Ghostex's own account wrapper (`cswap run <slot> --`) keeps the built-in start, which resolves it.
    super::spec::account_wrapper_width(family, &words) == 0
        && words.first().is_some_and(|program| {
            // The host's own separators: a `\` is part of a Unix file name.
            let name = std::path::Path::new(program)
                .file_name()
                .map_or(program.as_str(), |name| name.to_str().unwrap_or(program))
                .to_ascii_lowercase();
            name != family && name != format!("{family}.exe")
        })
}

/// The words after a leading `command`, which a shell skips and a Native start cannot run.
fn program_words(words: Vec<String>) -> Vec<String> {
    match words.split_first() {
        Some((first, rest)) if first == "command" && !rest.is_empty() => rest.to_vec(),
        _ => words,
    }
}

fn store_path() -> PathBuf {
    ghostex_paths::GhostexPaths::resolve()
        .gxserver_state_dir()
        .join("native-custom-agent-commands.json")
}

fn list() -> Vec<SavedCommand> {
    std::fs::read(store_path())
        .ok()
        .and_then(|raw| serde_json::from_slice::<StoreFile>(&raw).ok())
        .map(|store| store.commands)
        .unwrap_or_default()
}

fn find(id: &str) -> Option<String> {
    list()
        .into_iter()
        .find(|saved| saved.id == id)
        .map(|saved| saved.command)
        .filter(|command| !command.trim().is_empty())
}

/// Copies a custom agent's saved command into the store before its Native host starts.
/// Unchanged entries are left as they are.
pub(crate) fn sync(id: &str, command: &str) -> Result<(), String> {
    if !is_valid_custom_agent_id(id) {
        return Err(format!("\"{id}\" is not a custom agent id."));
    }
    let command = command.trim();
    // One read-modify-write at a time, so two starts at once never drop each other's entry.
    static WRITE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = WRITE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut commands = list();
    if commands
        .iter()
        .any(|saved| saved.id == id && saved.command == command)
    {
        return Ok(());
    }
    commands.retain(|saved| saved.id != id);
    commands.push(SavedCommand {
        id: id.to_string(),
        command: command.to_string(),
    });
    let path = store_path();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)
            .map_err(|e| format!("Could not create {}: {e}", dir.display()))?;
    }
    let body = serde_json::to_vec_pretty(&StoreFile { commands })
        .map_err(|e| format!("Could not save the command: {e}"))?;
    // A name of its own per write, so two saves at once never write the same file.
    let tmp = path.with_extension(format!(
        "json.{}-{}.tmp",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or_default()
    ));
    std::fs::write(&tmp, body).map_err(|e| format!("Could not write {}: {e}", tmp.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
    }
    std::fs::rename(&tmp, &path).map_err(|e| format!("Could not save {}: {e}", path.display()))?;
    crate::platform::owner_only::restrict_file(&path);
    Ok(())
}

/// A leading `~` names the home folder, as the terminal's shell reads it.
fn expand_home(token: &str) -> String {
    let rest = if token == "~" {
        ""
    } else if let Some(rest) = token
        .strip_prefix("~/")
        .or_else(|| token.strip_prefix("~\\"))
    {
        rest
    } else {
        return token.to_string();
    };
    let home = crate::resume_lookup::home_dir();
    if rest.is_empty() {
        home.to_string_lossy().into_owned()
    } else {
        home.join(rest).to_string_lossy().into_owned()
    }
}

/// The saved command of custom agent `id` as (variables, program, arguments).
pub(crate) fn command_argv(id: &str) -> Option<(Vec<(String, String)>, String, Vec<String>)> {
    if !is_valid_custom_agent_id(id) {
        return None;
    }
    command_parts(&find(id)?)
}

/// `command` as (variables, program, arguments), without a leading `command` word.
fn command_parts(command: &str) -> Option<(Vec<(String, String)>, String, Vec<String>)> {
    let tokens = super::spec::tokenize_cli_command(command);
    let (envs, rest) = super::spec::split_leading_env_assignments(tokens);
    let rest = program_words(rest);
    let (program, args) = rest.split_first()?;
    let program = expand_home(program);
    // A bare name finds a Windows `.cmd` shim the way the built-in agent's program does.
    let program = if program.contains(['/', '\\']) {
        program
    } else {
        super::spec::windows_batch_program(&program).unwrap_or(program)
    };
    let envs = envs
        .into_iter()
        .map(|(key, value)| (key, expand_home(&value)))
        .collect();
    Some((
        envs,
        program,
        args.iter().map(|arg| expand_home(arg)).collect(),
    ))
}

#[cfg(test)]
mod tests {
    use super::{command_parts, runs_own_command};

    #[test]
    fn claude_runs_own_command_only_for_another_program() {
        // On Unix a `\` is part of the file name, so this is a wrapper, not `claude`.
        #[cfg(unix)]
        assert!(runs_own_command("claude", "'/opt/wrappers/team\\claude'"));
        for command in [
            "claude-wrapper",
            "/opt/bin/claude-wrapper --model opus",
            "command /opt/bin/claude-wrapper",
            "CLAUDE_CONFIG_DIR=~/.claude-work my-switcher run work --",
        ] {
            assert!(runs_own_command("claude", command), "{command}");
        }
        for command in [
            "",
            "claude",
            "CLAUDE.exe",
            "~/bin/claude",
            "/opt/older/claude",
            "/opt/homebrew/bin/claude --model opus",
            "command cswap run 3 --",
            "command claude --dangerously-skip-permissions",
            "CLAUDE_CONFIG_DIR=~/.claude-work claude",
            "FOO=1 claude --model opus",
            "cswap run 3 --share-history --",
        ] {
            assert!(!runs_own_command("claude", command), "{command}");
        }
    }

    #[test]
    fn command_parts_skips_a_leading_command_word() {
        let (envs, program, args) =
            command_parts("FOO=1 command /opt/bin/claude-wrapper --model opus").unwrap();
        assert_eq!(envs, vec![("FOO".to_string(), "1".to_string())]);
        assert_eq!(program, "/opt/bin/claude-wrapper");
        assert_eq!(args, vec!["--model", "opus"]);
    }
}
