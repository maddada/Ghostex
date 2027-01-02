use super::{apart::Stays, helpers, model::*, store};
use crate::{
    agent_cli::answers::{self, Question},
    agents::{command_word, quote_shell_arg, reusable_account_command},
    domain::{DomainRepository, DomainStateError},
};
use rusqlite::Connection;
use serde_json::{json, Map, Value};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

/// CDXC:AgentProviders 2026-09-07 DECISION:
/// Picking an account for a custom agent keeps its model, instructions and other command arguments. Replace only the provider invocation, retaining the original command for later account switches and resumes.
pub(crate) fn with_account_command(
    base: &str,
    provider: Provider,
    wrapper: &str,
) -> Result<String, DomainStateError> {
    // The account it was on is replaced, never kept beside the new one.
    let base = if provider == Provider::Grok {
        super::grok_homes::without_prefix(base)
    } else {
        base
    };
    // CDXC:AgentProviders 2026-11-05 WHY: a fork of the built-in claude agent was told to "update this custom agent's command" (#415), so the refusal names no agent kind.
    let invalid = || {
        DomainStateError::bad_request(format!(
            "Account selection needs a command that runs {} (or {} run). If this session uses a custom agent, update that agent's command while keeping its arguments.",
            provider.id(),
            provider.helper()
        ))
    };
    let executable = executable_word(base, |_, _| {}).ok_or_else(invalid)?;
    let start = executable.start;
    // A Grok account is only a folder named in front of the command, which stays as it is.
    if provider == Provider::Grok {
        return if executable.stem == provider.id() {
            let folder = wrapper.strip_suffix(provider.id()).unwrap_or_default();
            Ok(format!("{folder}{base}"))
        } else {
            Err(invalid())
        };
    }
    // `& '…\cswap.exe' …` keeps its own call operator, so a Windows wrapper (`& '…' run N …`) does not add a second one.
    let wrapper = if executable.after_call_operator {
        wrapper.strip_prefix("& ").unwrap_or(wrapper)
    } else {
        wrapper
    };
    if executable.stem == provider.id() {
        return Ok(format!(
            "{}{wrapper}{}",
            &base[..start],
            &base[executable.end..]
        ));
    }
    if executable.stem != provider.helper() {
        return Err(invalid());
    }
    let (_, run_end, run) = command_word(base, executable.end).ok_or_else(invalid)?;
    if run != "run" {
        return Err(invalid());
    }
    let (_, slot_end, _) = command_word(base, run_end).ok_or_else(invalid)?;
    let mut offset = slot_end;
    while let Some((_, end, word)) = command_word(base, offset) {
        if word == "--" {
            return Ok(format!("{}{wrapper}{}", &base[..start], &base[end..]));
        }
        if !matches!(
            word.as_str(),
            "--share-history" | OWN_HISTORY | "--no-share" | "--require-session"
        ) {
            return Ok(format!("{}{wrapper}{}", &base[..start], &base[offset..]));
        }
        offset = end;
    }
    Ok(format!("{}{wrapper}", &base[..start]))
}

/// `base` with a bare `claude` or `codex` run as `command claude`, which a POSIX shell starts as
/// the program on PATH even when the user's shell defines a function or alias of that name.
///
/// CDXC:AgentProviders 2026-11-19 WHY: a session or job On a CLIProxyAPI hub names its profile folder before the CLI (`CLAUDE_CONFIG_DIR=… claude`, hub/launch.rs), and runs in the user's interactive shell. Proving the hub fixes on a test server found a Mac whose `.zshrc` defines `claude` as a function that unsets `CLAUDE_CONFIG_DIR` and starts Claude Swap, so the hub's command ran on a Swap account instead of the hub. `command` skips functions and aliases; a path, a wrapper, PowerShell, or a CLI that isn't on PATH at all (only a function or alias) is left as written.
pub(crate) fn without_shell_function(base: &str, provider: Provider) -> String {
    let Some(word) = executable_word(base, |_, _| {}) else {
        return base.to_string();
    };
    let text = &base[word.start..word.end];
    let already = base[..word.start].trim_end().ends_with("command");
    // Only when the CLI is a program on PATH: a setup where `claude` is nothing but a shell
    // function or alias keeps running it that way (re-review of the hub work).
    if word.after_call_operator
        || already
        || text != provider.id()
        || crate::platform::live_path::find(provider.id(), &[]).is_none()
    {
        return base.to_string();
    }
    format!("{}command {}", &base[..word.start], &base[word.start..])
}

/// The word a command runs, found past its invocation prefixes.
struct ExecutableWord {
    start: usize,
    end: usize,
    /// The file name without its directory or Windows extension, lowercased: `cswap` for `& 'C:\…\cswap.EXE'`.
    stem: String,
    /// It follows PowerShell's call operator `&`.
    after_call_operator: bool,
}

/// CDXC:AgentProviders 2026-11-05 WHY:
/// Account assignment and the own-login check each had their own idea of a command's executable, and only the own-login check skipped PowerShell's `&` and stripped `.exe`. A Windows fork's `& 'C:\…\cswap.exe' run '2' …` was offered the account menu and then refused every switch (#415). Both read the executable here: past environment assignments (`NAME=value`, PowerShell's `$env:NAME = 'value';`, each name reported to `assigned` with whether it is PowerShell's), the call operator, `env`/`exec`/`command`/`export` and their options. `None` when no word runs anything or the quoting is unfinished.
fn executable_word(command: &str, mut assigned: impl FnMut(&str, bool)) -> Option<ExecutableWord> {
    let mut offset = 0;
    let mut skip_value = false;
    let mut in_powershell_assignment = false;
    let mut after_call_operator = false;
    while let Some((start, end, word)) = command_word(command, offset) {
        offset = end;
        if std::mem::take(&mut skip_value) {
            continue;
        }
        // `$env:NAME = 'value';` spans words up to its `;`, and PowerShell names ignore case; `& $env:DIR\claude.exe` runs a path instead.
        let powershell_variable = word
            .get(..5)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("$env:"));
        if powershell_variable
            && !after_call_operator
            && (word.contains('=')
                || command_word(command, end).is_some_and(|(_, _, next)| next.starts_with('=')))
        {
            assigned(word[5..].split('=').next().unwrap_or_default(), true);
            in_powershell_assignment = !word.ends_with(';');
            continue;
        }
        if in_powershell_assignment {
            in_powershell_assignment = !word.ends_with(';');
            continue;
        }
        if let Some((name, _)) = word.split_once('=') {
            assigned(name, false);
            continue;
        }
        if matches!(word.as_str(), "&" | "env" | "exec" | "command" | "export") {
            after_call_operator = word == "&";
            continue;
        }
        // Options of the prefixes above, such as `env -u NAME claude`; `env -u`/`-C` and `exec -a` take the next word as their value.
        if word.starts_with('-') {
            skip_value = matches!(word.as_str(), "-u" | "--unset" | "-C" | "--chdir" | "-a");
            continue;
        }
        // The raw text keeps the backslashes of an unquoted Windows path, which the word reader drops.
        let path = command[start..end].replace(['\'', '"'], "");
        return Some(ExecutableWord {
            start,
            end,
            stem: executable_stem(&path),
            after_call_operator,
        });
    }
    None
}

/// A path's file name without its Windows extension (`.exe`, `.cmd`, `.bat`, `.ps1`), lowercased.
fn executable_stem(path: &str) -> String {
    let path = path.to_ascii_lowercase();
    let name = path.rsplit(['/', '\\']).next().unwrap_or(&path);
    [".exe", ".cmd", ".bat", ".ps1"]
        .iter()
        .find_map(|suffix| name.strip_suffix(suffix))
        .unwrap_or(name)
        .to_string()
}

/// Whether a custom agent's command chose its own login, so an automatic account would override or reject it: it assigns the provider's profile directory (`CLAUDE_CONFIG_DIR`, `CODEX_HOME`; also PowerShell's `$env:` form) before its executable, or it never runs the provider CLI or its account helper (a wrapper such as `claude-personal`).
/// Any command that names the provider CLI or helper anywhere (an absolute or quoted path, a Windows `.exe`/`.cmd` shim, `& '…'`, `npx @anthropic-ai/claude-code`, `mise exec -- claude`) keeps the account flow it had before, so only those two shapes change behaviour. Clients can ask this for an agent's command to show that it uses its own login.
///
/// CDXC:AgentProviders 2026-11-06 WHY: `wally codex -m <model>` and `wally claude-code -m <model>` start the CLI on Wally's own key and model, in a config folder Wally sets for that process (its own `CODEX_HOME` and `CLAUDE_CONFIG_DIR`), so a saved account cannot apply. Because `wally codex` names `codex`, it kept the account flow, and once any Codex account was saved the launch failed with "Account selection needs a command that runs codex (or xswap run)".
pub(crate) fn uses_own_login(base: &str, provider: Provider) -> bool {
    let profile_var = match provider {
        Provider::Claude => "CLAUDE_CONFIG_DIR",
        Provider::Codex => "CODEX_HOME",
        Provider::Grok => "GROK_HOME",
    };
    // An empty or unfinished command keeps the error account assignment gave it before.
    if base.trim().is_empty() || reusable_account_command(base, provider.id()).is_err() {
        return false;
    }
    let base = if provider == Provider::Grok {
        super::grok_homes::without_prefix(base)
    } else {
        base
    };
    let mut sets_profile = false;
    let runs_wally = executable_word(base, |name, powershell| {
        sets_profile |=
            name == profile_var || (powershell && name.eq_ignore_ascii_case(profile_var));
    })
    .is_some_and(|executable| executable.stem == "wally");
    sets_profile || runs_wally || !mentions_provider(base, provider)
}

/// Whether any word of a command runs the provider CLI or its account helper, read from the raw text so unquoted Windows paths (whose backslashes a POSIX word reader drops) still count.
fn mentions_provider(command: &str, provider: Provider) -> bool {
    let package = match provider {
        Provider::Claude => Some("@anthropic-ai/claude-code"),
        Provider::Codex => Some("@openai/codex"),
        Provider::Grok => None,
    };
    command
        .split(|c: char| c.is_whitespace() || "'\"`;&|()=,".contains(c))
        .any(|token| {
            let stem = executable_stem(token);
            stem == provider.id()
                || stem == provider.helper()
                || package.is_some_and(|package| token.to_ascii_lowercase().contains(package))
        })
}

/// The provider of a session the automatic pass looks after: Claude and Codex. A Grok chat waits
/// at its limit in quota_wait.rs, whether it runs on a saved account or not; what a person picks
/// for a chat asks [`account_provider`].
pub(crate) fn provider(project: &Value, session: &Value) -> Option<Provider> {
    account_provider(project, session).filter(|provider| *provider != Provider::Grok)
}
/// The provider whose saved accounts a session may be put on.
pub(crate) fn account_provider(project: &Value, session: &Value) -> Option<Provider> {
    match crate::agents::session_agent_family_id(project, session).as_deref() {
        Some("claude") => Some(Provider::Claude),
        Some("codex") => Some(Provider::Codex),
        Some("grok") => Some(Provider::Grok),
        _ => None,
    }
}
/// The saved account a new session of this agent starts on when its creator names one (`ghostex coordinator start-thread --account`): its number, email or id, resolved and refused the way `switch-account` does.
/// CDXC:Coordinators 2026-11-22 DECISION: like `switch-account`, a manual-only account is refused
/// unless `user_named` says the user named it (`start-thread --account <n> --user-named`, the
/// create's `accountUserNamed`), so a coordinator can't start threads on the user's manual-only
/// account on its own (cli.rs `resolve_ready_account`). Since 2026-12-15 start-thread passes it
/// for a coordinator's own Manual (rigid) account (CDXC:AgentProviders 2026-12-15 in
/// ghostex_cli/coordinator/thread_account.rs `coordinator_rigid`).
pub(crate) fn requested_account(
    db: &Connection,
    agent_id: &str,
    icon: Option<&str>,
    command: Option<&str>,
    wanted: &str,
    user_named: bool,
) -> Result<String, DomainStateError> {
    let provider = agent_provider(agent_id, icon).ok_or_else(|| {
        DomainStateError::bad_request(
            "This agent is not Claude, Codex or Grok, so it has no account to choose. Leave out --account.",
        )
    })?;
    if command.is_some_and(|command| uses_own_login(command, provider)) {
        return Err(DomainStateError::bad_request(
            "This agent's command chooses its own login, so it takes no account. Leave out --account.",
        ));
    }
    let registry = store::read(db)?;
    // A hub's name, host or id starts the session On the hub (hub/launch.rs `hub_named`), unless
    // it reads as a saved account: a number, an email or a saved account's name come first.
    let names_account = wanted.trim().parse::<u32>().is_ok()
        || wanted.contains('@')
        || registry
            .accounts
            .iter()
            .any(|a| a.provider == provider && a.name.trim().eq_ignore_ascii_case(wanted.trim()));
    if !names_account {
        if let Some(hub) =
            super::hub::launch::hub_named(&crate::paths::get_gxserver_paths(None), wanted)
        {
            return Ok(format!("{}{hub}", super::hub::launch::ACCOUNT_PREFIX));
        }
    }
    let snapshot = super::runtime::current_snapshot();
    let (account, _) =
        super::cli::resolve_ready_account(&registry, &snapshot, provider, wanted, user_named)?;
    Ok(account.id.clone())
}
/// The account a session is bound to: one set to Manual (rigid), whose sessions never leave it.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct BoundAccount {
    /// The same on every computer the account is signed in on (endpoint.rs `id_of`).
    pub(crate) id: String,
    /// What this computer calls it.
    pub(crate) name: String,
}

pub(crate) fn bound_account(
    db: &Connection,
    project: &Value,
    session: &Value,
) -> Result<Option<BoundAccount>, DomainStateError> {
    let Some(id) = session
        .pointer("/runtimeSettings/accountId")
        .and_then(Value::as_str)
        .filter(|_| account_provider(project, session).is_some())
    else {
        return Ok(None);
    };
    let registry = store::read(db)?;
    let its = registry.accounts.iter().find(|account| account.id == id);
    let bound = its.filter(|account| account.keeps_its_sessions());
    Ok(bound.map(|account| BoundAccount {
        id: account.id.clone(),
        name: account.display_name(),
    }))
}

/// Whether the session's account keeps its chats apart on this computer (apart.rs), one that was
/// removed from Ghostex included. Another computer may share them.
pub(crate) fn is_kept_apart(db: &Connection, session: &Value) -> Result<bool, DomainStateError> {
    let id = session.pointer("/runtimeSettings/accountId");
    match id.and_then(Value::as_str) {
        Some(id) => Ok(super::apart::kept(db)?.contains(id)),
        None => Ok(false),
    }
}

impl BoundAccount {
    /// Whether a session can start on it on this computer.
    pub(crate) fn is_ready(&self, db: &Connection) -> bool {
        let Ok(registry) = store::read(db) else {
            return false;
        };
        let Some(account) = registry.accounts.iter().find(|it| it.id == self.id) else {
            return false;
        };
        let snapshot = super::runtime::current_snapshot();
        let provider = account.provider;
        super::cli::resolve_ready_account(&registry, &snapshot, provider, &self.id, true).is_ok()
    }
}

/// The account provider of a launcher agent, read the way `apply_new_session` reads it: the icon family, else the agent id.
pub(crate) fn agent_provider(agent_id: &str, icon: Option<&str>) -> Option<Provider> {
    match icon.unwrap_or(agent_id) {
        "claude" => Some(Provider::Claude),
        "codex" => Some(Provider::Codex),
        // Its agent id, and its icon.
        "grok" | "grok-build" => Some(Provider::Grok),
        _ => None,
    }
}
/// Whether a launcher agent (the sidebar HUD's `agentId`, `icon` and `command`) starts sessions on its own login, so the launcher offers it no account.
pub(crate) fn agent_uses_own_login(agent_id: &str, icon: Option<&str>, command: &str) -> bool {
    agent_provider(agent_id, icon).is_some_and(|provider| uses_own_login(command, provider))
}
/// CDXC:AgentProviders 2026-10-09 DECISION:
/// User (#212): a session that runs on its own login (see `uses_own_login`) offers no account choice anywhere: the chat's Switch Account panel, the sidebar row and the terminal bar flyouts, and the launcher and New Thread picker show none, and gxserver refuses a manual or automatic switch, because wrapping the command in an account helper would replace the login the command chose. A session that already has an account keeps the account flow.
/// SEE-ALSO: `usesOwnLogin` on the chat read (session_chat_read.rs, gx-chat-core `account_providers`), on the accounts answer's `session` (endpoint.rs, gx-core `session_account_page`) and on the HUD agent buttons (sidebar_hud/buttons.rs, gx-core `LauncherAgent`, the desktop New Thread picker).
pub(crate) fn session_uses_own_login(provider: Provider, session: &Value) -> bool {
    let runtime = &session["runtimeSettings"];
    runtime["accountId"].as_str().is_none()
        && runtime["accountBaseCommand"]
            .as_str()
            .or_else(|| runtime["agentCommand"].as_str())
            .is_some_and(|base| uses_own_login(base, provider))
}
/// What an account kept apart (apart.rs) runs with instead of `--share-history`.
pub(super) const OWN_HISTORY: &str = "--no-share-history";

pub(crate) const REQUIRE_SESSION: &str = "--require-session";

/// The default-login shortcut ignores --no-share-history. Require a private profile
/// even if the default changes between Ghostex's check and the helper starting.
pub(crate) fn claude_history_flags(apart: bool) -> &'static [&'static str] {
    if apart {
        &[OWN_HISTORY, REQUIRE_SESSION]
    } else {
        &["--share-history"]
    }
}

pub(super) fn history_flag(keep_apart: bool) -> &'static str {
    if keep_apart {
        OWN_HISTORY
    } else {
        "--share-history"
    }
}

pub(crate) fn command(home: &Path, account: &SavedAccount) -> Result<String, DomainStateError> {
    validate_identity(home, account)?;
    if account.provider == Provider::Grok {
        let folder = super::grok_homes::native_folder(&account.selector)
            .map_err(DomainStateError::bad_request)?;
        return Ok(format!(
            "{}{}",
            super::grok_homes::command_prefix(&folder),
            account.provider.id()
        ));
    }
    let executable = helpers::executable(home, account.provider.helper()).ok_or_else(|| {
        DomainStateError::bad_request(format!(
            "Install {} in Settings > Accounts first.",
            helpers::tool_label(account.provider.helper())
        ))
    })?;
    // CDXC:AgentProviders 2026-09-18 WHY:
    // Windows sessions run in PowerShell, where a quoted executable path in command position is a string literal that prints instead of running. The call operator is required, as in agent_cli/endpoint.rs and zmx/scripts_windows.rs.
    let invoke = if cfg!(windows) { "& " } else { "" };
    Ok(format!(
        "{invoke}{} run {} {} --",
        quote_shell_arg(&executable.to_string_lossy()),
        quote_shell_arg(&account.selector),
        if account.provider == Provider::Claude {
            claude_history_flags(account.keep_apart).join(" ")
        } else {
            history_flag(account.keep_apart).to_string()
        }
    ))
}
/// The program and arguments that run `claude` on a saved Claude account (`cswap run <slot>
/// --share-history --`, then Claude's own arguments), for a caller that spawns the CLI itself
/// rather than typing a command into a shell: the cloud runner. Refused like [`launch_command`].
///
/// CDXC:ClaudeCloud 2026-10-23 WHY: a Claude cloud session runs on the claude.ai login of the account that started it, so its start, follow-ups and attach run `claude` through the same account wrapper a local Claude session's command uses, `--share-history` included.
pub(crate) fn claude_account_argv(
    db: &Connection,
    account_id: &str,
) -> Result<Vec<String>, DomainStateError> {
    let registry = store::read(db)?;
    let account = registry
        .accounts
        .iter()
        .find(|account| account.id == account_id && account.provider == Provider::Claude)
        .ok_or_else(|| {
            DomainStateError::bad_request(
                "The Claude account this cloud session started on is no longer registered.",
            )
        })?;
    claude_argv(&home()?, account)
}

/// [`claude_account_argv`] for an account already read from the registry: also how gxserver's
/// hidden `/usage` read starts Claude on an account (usage_screen.rs).
pub(crate) fn claude_argv(
    home: &Path,
    account: &SavedAccount,
) -> Result<Vec<String>, DomainStateError> {
    launch_command(home, account)?;
    let executable = helpers::executable(home, account.provider.helper()).ok_or_else(|| {
        DomainStateError::bad_request(format!(
            "Install {} in Settings > Accounts first.",
            helpers::tool_label(account.provider.helper())
        ))
    })?;
    // A slot whose account is the signed-out default login starts in its own profile, as a local
    // start's command does (default_login.rs); `env` carries the variable for an argv spawn.
    let mut argv = super::default_login::signed_out_default_config_dir(&account.selector)
        .map(|profile| {
            vec![
                "/usr/bin/env".to_string(),
                format!("CLAUDE_CONFIG_DIR={profile}"),
            ]
        })
        .unwrap_or_default();
    argv.extend([
        executable.to_string_lossy().into_owned(),
        "run".to_string(),
        account.selector.clone(),
    ]);
    argv.extend(
        claude_history_flags(account.keep_apart)
            .iter()
            .map(|flag| flag.to_string()),
    );
    argv.push("--".into());
    Ok(argv)
}

/// `command` for a session that is about to start on `account`: refused when the helper would only print an error.
pub(crate) fn launch_command(
    home: &Path,
    account: &SavedAccount,
) -> Result<String, DomainStateError> {
    let command = command(home, account)?;
    if account.keep_apart {
        return super::apart::ready(home, account)
            .map(|()| command)
            .map_err(|reason| {
                DomainStateError::bad_request(format!(
                    "{} can't be used: {reason}.",
                    account.display_name()
                ))
            });
    }
    if account.provider == Provider::Grok {
        return match super::grok_homes::sandbox_refusal(&account.selector) {
            Some(why) => Err(DomainStateError::bad_request(why)),
            None => Ok(command),
        };
    }
    if account.provider != Provider::Claude {
        return Ok(command);
    }
    let support = helpers::executable(home, account.provider.helper())
        .and_then(|executable| share_history_support(&executable));
    let refusal = match support {
        None | Some(ShareHistory::Supported) => return Ok(command),
        // CDXC:AgentProviders 2026-11-07 DECISION in claude_swap_build.rs: a Claude Swap that shares history on Windows replaces one that refuses.
        Some(ShareHistory::RefusedOnWindows) => {
            if super::claude_swap_switch::pending().is_some() {
                return Err(DomainStateError::bad_request("Claude Swap on this computer can't share conversation history on Windows. A newer Claude Swap that can is ready and replaces it as soon as no program uses the installed one; Settings > Accounts shows when. Start the session again then."));
            }
            match super::helper_tools::install_wanted_in_background(home) {
                Ok(()) => "Claude Swap on this computer can't share conversation history on Windows, so Ghostex is updating it now (Settings > Accounts shows the progress). Start the session again in a minute.".to_string(),
                Err(reason) => format!("Claude Swap on this computer can't share conversation history on Windows, so this account's conversations would never reach the chat. {reason}"),
            }
        }
        Some(ShareHistory::Missing) => "Claude Swap on this computer is too old to share conversation history between accounts. Update it in Settings > Accounts, then try again.".to_string(),
    };
    Err(DomainStateError::bad_request(refusal))
}

/// Whether a cswap can start an account with `--share-history` here, from its `run --help`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ShareHistory {
    Supported,
    /// The flag does not exist (before 0.16.0).
    Missing,
    /// Every release from 0.16.0 through 0.30.0 refuses the flag on Windows.
    RefusedOnWindows,
}

/// `cswap run --help`.
const RUN_HELP: Question = Question {
    id: "cswap-run-help",
    stands: Duration::from_secs(10 * 60),
    wait: answers::SHORT_WAIT,
    can_mislead: true,
};

/// CDXC:AgentProviders 2026-10-16 WHY:
/// Ghostex starts every Claude account as `cswap run <N> --share-history`, and without the flag the account's conversations fork into its own profile where the chat never looks, so the flag is never dropped. No released Claude Swap (0.16.0, which added the flag, through 0.29.0) runs it on Windows: `cswap run` printed "--share-history is not supported on Windows yet", PowerShell stayed open, and a customer's chat sat at "starting" with "hello" queued for good (2026-10-16). Ghostex's Windows build (claude_swap_build.rs) and any cswap built from realiti4/claude-swap#429 can, and the version number cannot tell them apart, but cswap's own `run --help` can: every refusing release ends the flag's help with "Not supported on Windows.", and the PR removes that sentence. `None` when the help could not be read, which refuses nothing.
/// CDXC:AgentProviders 2026-11-07 WHY: claude-swap 1.0.0 shares history on Windows itself (realiti4/claude-swap#559) and its help says how ("On Windows, projects/ is shared either way…") without that sentence, so the same reading accepts it and every later release.
fn share_history_support(executable: &Path) -> Option<ShareHistory> {
    let program = executable.to_path_buf();
    answers::ask(RUN_HELP, executable, move |limit| {
        let mut command = crate::platform::process::background_command(program);
        command.args(["run", "--help"]).env("COLUMNS", "200");
        crate::agent_hooks::probing::run_command_stdout_with_timeout(command, limit)
    })
    .map(|help| share_history_in_help(&help, cfg!(windows)))
}

/// Has the installed cswap say what a chat on one of its accounts needs to know before one is made:
/// what it has not said yet, or everything `again`.
pub(crate) fn ask_claude_swap_ahead(home: &Path, again: bool) {
    let Some(executable) = helpers::executable(home, Provider::Claude.helper()) else {
        return;
    };
    if again || !answers::is_answered(RUN_HELP, &executable) {
        share_history_support(&executable);
    }
}

/// What `cswap run --help` says about `--share-history` on Windows (`windows`) or elsewhere.
fn share_history_in_help(help: &str, windows: bool) -> ShareHistory {
    // argparse wraps help text at the terminal width, so a sentence can span lines.
    let help = help.split_whitespace().collect::<Vec<_>>().join(" ");
    if !help.contains("--share-history") {
        ShareHistory::Missing
    } else if windows && help.contains("Not supported on Windows") {
        ShareHistory::RefusedOnWindows
    } else {
        ShareHistory::Supported
    }
}

pub(crate) fn assign(
    runtime: &mut Map<String, Value>,
    account: &SavedAccount,
    command: String,
) -> Result<String, DomainStateError> {
    let base = runtime
        .get("accountBaseCommand")
        .or_else(|| runtime.get("agentCommand"))
        .and_then(Value::as_str)
        .unwrap_or(account.provider.id());
    let base = reusable_account_command(base, account.provider.id())?;
    let command = with_account_command(&base, account.provider, &command)?;
    runtime.insert("accountBaseCommand".into(), json!(base));
    for (k, v) in [
        ("accountId", json!(account.id)),
        ("accountProvider", json!(account.provider)),
        ("accountName", json!(account.name)),
        ("accountSlot", json!(account.selector)),
        ("accountCommand", json!(command)),
        ("agentCommand", json!(command)),
    ] {
        runtime.insert(k.into(), v);
    }
    Ok(command)
}
pub(crate) fn apply_new_session(
    db: &Connection,
    agent_id: &str,
    icon: Option<&str>,
    pool: Option<&super::workspace_pool::Pool>,
    runtime: &mut Map<String, Value>,
) -> Result<Option<String>, DomainStateError> {
    let Some(provider) = agent_provider(agent_id, icon) else {
        return Ok(None);
    };
    // CDXC:AgentProviders 2026-10-08 WHY:
    // Upstream #208: a custom agent whose command sets its own profile (CLAUDE_CONFIG_DIR or CODEX_HOME) or runs a wrapper such as `claude-personal` had that profile replaced by cswap's session profile, or failed to launch, as soon as any account was registered. Such a command already chose its login, so it runs as-is. The sidebar launcher sends the rule's account as `accountId`, so an automatic choice cannot be told apart from a picked one here.
    if runtime
        .get("accountBaseCommand")
        .or_else(|| runtime.get("agentCommand"))
        .and_then(Value::as_str)
        .is_some_and(|base| uses_own_login(base, provider))
    {
        return Ok(None);
    }
    // Explicit `"accountId": null` marks a chat switched onto this computer's own login
    // (`endpoint::select_target(None)`): later draft/no-conversation launch rebuilds keep it
    // unbound instead of re-binding a saved account.
    if runtime.get("accountId").is_some_and(Value::is_null) {
        return Ok(None);
    }
    let registry = store::read(db)?;
    // CDXC:AgentProviders 2026-09-11 DECISION: User: use the current CLI login until an account is added to Ghostex for that provider (2026-09-09); once accounts exist, a launch without an explicit account uses the provider's Account for new sessions rule from Settings (Most limit remaining by default, see default_account.rs), which supersedes the lowest-slot choice. When that rule yields no account the launch keeps the current CLI login, so a normal CLI launch needs no account switcher.
    let snapshot = super::runtime::current_snapshot();
    let base = runtime
        .get("accountBaseCommand")
        .or_else(|| runtime.get("agentCommand"))
        .and_then(Value::as_str);
    let model = super::default_account::launch_model(provider, base);
    // CDXC:Workspaces 2026-10-09 DECISION:
    // User: each workspace can pick one or more of the user's Claude accounts for its agents; it
    // applies when a session starts in one of the workspace's projects, unless the user picked an
    // account for that session. User (27 Dec, Q3065, issue #2274): "Start a thread for Codex accounts and post the reply", so a workspace picks its Codex accounts the same way; waiting instead of leaving them (a strict mode) was offered apart and not picked. A picked account (`accountId`) wins, then the workspace's account
    // pool (ranked by the provider's rule when several are chosen), then the provider's rule.
    let pool_account = pool.and_then(|pool| {
        super::default_account::quick_launch_account_from_pool(
            &registry, &snapshot, provider, &model, pool,
        )
        .map(|account| account.id.clone())
    });
    let id = runtime
        .get("accountId")
        .and_then(Value::as_str)
        .map(str::to_string)
        .or(pool_account)
        .or_else(|| {
            // A Space's chats never start on another account by themselves: this one asks when it
            // starts (space_hold.rs).
            if pool.is_some_and(|pool| pool.space.is_some()) {
                return None;
            }
            // The model the session starts on decides which usage windows apply (#664).
            super::default_account::quick_launch_account(&registry, &snapshot, provider, &model)
                .map(|a| a.id.clone())
        });
    let Some(id) = id else {
        return Ok(None);
    };
    let account = registry
        .accounts
        .iter()
        .find(|a| a.id == id && a.provider == provider)
        .ok_or_else(|| {
            DomainStateError::bad_request(
                "The selected account is no longer registered. Choose another account.",
            )
        })?;
    let home = home()?;
    let cmd = launch_command(&home, account)?;
    let assigned = assign(runtime, account, cmd)?;
    super::default_account::record_last_used(db, &registry, provider, &account.id)?;
    Ok(Some(assigned))
}
/// CDXC:AgentProviders 2026-10-17 WHY:
/// The one-shot jobs (Generate Commit Message, Catch me up, Generate Name and the automatic title) run the bare `claude` or `codex` through the user's interactive shell, which lets the shell's own `claude` function or alias choose the login. On one Mac that function ran `cswap run` for the personal account last remembered in a cache file, a login the user had turned off, and every job failed with "Account-3 has no stored credentials" (2026-10-17). The job now names its account itself, like a session start does: the session's own account while that login works, else the provider's new-session account (default_account.rs), never one that is turned off, disabled or signed out. With no usable account the command stays as it was, on the CLI's own login.
/// CDXC:AgentProviders 2026-11-19 WHY: with a CLIProxyAPI hub as New sessions start on, the rule names no Swap account, so the jobs ran the bare CLI on whatever login the computer had (security review of the hub work). A job of a session on a hub, or with no account while the rule names a hub, runs on that hub in its profile folder; a hub that can't be used falls back to the rule's Auto choice.
/// SEE-ALSO: server/src/server/title_generation/title_command.rs, server/src/server/commit_message_generation.rs, server/src/session_chat_catch_up.rs (the three one-shot launchers).
pub(crate) fn one_shot_command(
    state: &crate::server::AppState,
    agent_id: &str,
    command: &str,
    session: Option<&Value>,
) -> String {
    one_shot_account_command(state, agent_id, command, session)
        .unwrap_or_else(|| command.to_string())
}

/// The CLIProxyAPI hub a one-shot job for `session` runs on, as [`one_shot_command`] picks it:
/// `None` for a command with its own login or a session with an account of its own here.
pub(crate) fn one_shot_hub(
    state: &crate::server::AppState,
    agent_id: &str,
    command: &str,
    session: Option<&Value>,
) -> Option<String> {
    let provider = agent_provider(agent_id, None)?;
    if uses_own_login(command, provider) {
        return None;
    }
    let db = crate::storage::open_gxserver_database(&state.paths).ok()?;
    let registry = store::read(&db).ok()?;
    let snapshot = super::runtime::current_snapshot();
    let own_account = session
        .and_then(|session| session.pointer("/runtimeSettings/accountId"))
        .and_then(Value::as_str)
        .and_then(|id| registry.accounts.iter().find(|account| account.id == id))
        .is_some_and(|account| {
            account.provider == provider
                && !account.user_disabled
                && account.disabled.is_none()
                && snapshot
                    .accounts
                    .iter()
                    .find(|row| super::endpoint::account_id(row) == account.id)
                    .is_none_or(|row| row.status == "ready")
        });
    if own_account {
        return None;
    }
    let space = session.and_then(|s| super::space_pool::of_session(&db, s, provider));
    job_hub(&registry, provider, session, space.as_ref())
}

/// The hub a job for `session` runs on when the session has no account of its own: the session's
/// own hub, else the hub New sessions start on, which a chat of a Space with accounts doesn't use.
fn job_hub(
    registry: &Registry,
    provider: Provider,
    session: Option<&Value>,
    space: Option<&super::workspace_pool::Pool>,
) -> Option<String> {
    session
        .and_then(|session| session.pointer("/runtimeSettings/cliproxyHubId"))
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| {
            space
                .is_none()
                .then(|| super::hub::launch::default_hub(registry, provider))?
        })
}

fn one_shot_account_command(
    state: &crate::server::AppState,
    agent_id: &str,
    command: &str,
    session: Option<&Value>,
) -> Option<String> {
    let provider = agent_provider(agent_id, None)?;
    // A command that chose its own login (a profile variable, a wrapper such as `claude-personal`) runs as written.
    if uses_own_login(command, provider) {
        return None;
    }
    let db = crate::storage::open_gxserver_database(&state.paths).ok()?;
    let registry = store::read(&db).ok()?;
    let snapshot = super::runtime::current_snapshot();
    let session_account = session
        .and_then(|session| session.pointer("/runtimeSettings/accountId"))
        .and_then(Value::as_str);
    let usable = |account: &SavedAccount| {
        account.provider == provider
            && !account.user_disabled
            && account.disabled.is_none()
            && snapshot
                .accounts
                .iter()
                .find(|row| super::endpoint::account_id(row) == account.id)
                .is_none_or(|row| row.status == "ready")
    };
    let own_account =
        session_account.and_then(|id| registry.accounts.iter().find(|account| account.id == id));
    let session_account = own_account.filter(|account| usable(account));
    let space = session.and_then(|s| super::space_pool::of_session(&db, s, provider));
    // A session On a CLIProxyAPI hub, or with no account of its own while New sessions start on
    // a hub, runs its jobs on that hub too, in the hub's profile folder (hub/launch.rs `apply`).
    if session_account.is_none() {
        if let Some(hub) = job_hub(&registry, provider, session, space.as_ref()) {
            if let Ok(command) = super::hub::launch::apply(
                &state.paths,
                provider,
                &hub,
                Some(command),
                &mut Map::new(),
            ) {
                return Some(command);
            }
        }
    }
    let account = session_account.or_else(|| {
        let model = super::default_account::launch_model(provider, Some(command));
        if let Some(space) = &space {
            // With none of the Space's accounts usable the job fails on the chat's own.
            return super::default_account::quick_launch_account_from_pool(
                &registry, &snapshot, provider, &model, space,
            )
            .or(own_account);
        }
        super::default_account::quick_launch_account(&registry, &snapshot, provider, &model)
            .filter(|account| usable(account))
    })?;
    let wrapper = launch_command(&home().ok()?, account).ok()?;
    let base = reusable_account_command(command, provider.id()).ok()?;
    with_account_command(&base, provider, &wrapper)
        .ok()
        .map(|command| super::default_login::route_around_signed_out_default(&command))
}
/// CDXC:AgentProviders 2026-09-18 WHY:
/// Windows has no HOME, so reading it alone failed every account launch and resume with "The server's home directory is unavailable."
pub(crate) fn home() -> Result<PathBuf, DomainStateError> {
    ["HOME", "USERPROFILE"]
        .into_iter()
        .filter_map(std::env::var_os)
        .map(PathBuf::from)
        .find(|p| p.is_absolute())
        .ok_or_else(|| DomainStateError::bad_request("The server's home directory is unavailable."))
}
/// Grok Build's sandbox can be turned on after a chat was made, so its next start and a fork ask
/// again, as [`launch_command`] does for a new chat.
pub(crate) fn refuse_under_grok_sandbox(session: &Value) -> Result<(), DomainStateError> {
    let runtime = &session["runtimeSettings"];
    if runtime["accountId"].is_null() || runtime["accountProvider"] != Provider::Grok.id() {
        return Ok(());
    }
    match runtime["accountSlot"]
        .as_str()
        .and_then(super::grok_homes::sandbox_refusal)
    {
        Some(why) => Err(DomainStateError::bad_request(why)),
        None => Ok(()),
    }
}

pub(crate) fn validate_session(
    repository: &DomainRepository<'_>,
    session: &Value,
) -> Result<(), DomainStateError> {
    let Some(id) = session
        .pointer("/runtimeSettings/accountId")
        .and_then(Value::as_str)
    else {
        return Ok(());
    };
    refuse_under_grok_sandbox(session)?;
    let registry = store::read(repository.db)?;
    let Some(account) = registry.accounts.iter().find(|a| a.id == id) else {
        let runtime = &session["runtimeSettings"];
        let provider = match runtime["accountProvider"].as_str() {
            Some("codex") => Some(Provider::Codex),
            Some("claude") => Some(Provider::Claude),
            Some("grok") => Some(Provider::Grok),
            _ => None,
        };
        let label = account_label(
            runtime["accountSlot"].as_str().unwrap_or(""),
            runtime["accountName"].as_str().unwrap_or(""),
        );
        let next = match super::removed_account::stays(repository.db, &registry, session) {
            Stays::WithRemoved => "It kept its chats apart, so this chat stays with it. Add the account again in Settings > Accounts to go on with it".to_string(),
            Stays::With(account) => format!("This conversation belongs to {account}, which keeps its chats apart. Switch to it to go on"),
            Stays::Unclear => "This conversation belongs to an account that keeps its chats apart, so it can't go on here".to_string(),
            Stays::No if provider == Some(Provider::Grok) => {
                "Switch the session to another account before resuming it".to_string()
            }
            Stays::No => "Switch the session to another account or use this computer's login before resuming it".to_string(),
        };
        return Err(account_refusal(
            session,
            provider,
            &format!("{label}, which was removed from Ghostex. {next}"),
        ));
    };
    validate_identity(&home()?, account).map_err(|_| {
        account_refusal(
            session,
            Some(account.provider),
            &format!(
                "{}, whose saved login changed or is unavailable. Refresh Accounts and reconnect it before resuming",
                saved_account_label(account)
            ),
        )
    })
}

/// `account Work`: the account by the name Settings > Accounts shows (its nickname or email,
/// masked while emails are hidden), `account 3` only when it has no name
/// (`card_account_name`, CDXC:AgentProviders 2026-11-06).
pub(crate) fn account_label(selector: &str, name: &str) -> String {
    account_label_inner(selector, name)
}

/// `account ST`: a saved account by the name every account card uses, its short name or else
/// its email (`SavedAccount::display_name`), never its slot number when either is known.
pub(crate) fn saved_account_label(account: &SavedAccount) -> String {
    account_label_inner(&account.selector, &account.display_name())
}

fn account_label_inner(selector: &str, name: &str) -> String {
    match (selector.trim(), name.trim()) {
        ("", "") => "an account".to_string(),
        (selector, "") => format!("account {selector}"),
        (selector, name) => format!(
            "account {}",
            crate::session_chat_notice::card_account_name(selector, Some(name), None)
        ),
    }
}

/// CDXC:AgentProviders 2026-10-24 DECISION:
/// User: "it's not saying which agent and which account it's talking about also should have an action button to take me to the place to fix this". A resume refused because of the session's account names the session (its title), the agent and the account (number and name, as Accounts and the 5h/7d meters show them) and carries the code `accountUnavailable`, which clients read to offer Open Accounts. `problem` continues "“<title>” (<Agent>) is on <Agent> ".
/// SEE-ALSO: wake_account.rs (`refuse_turned_off`), apps/desktop/src/app/workspace_events.rs (the toast and its button), server/src/server/http_endpoints.rs (the status).
pub(crate) fn account_refusal(
    session: &Value,
    provider: Option<Provider>,
    problem: &str,
) -> DomainStateError {
    let title = session["title"]
        .as_str()
        .map(str::trim)
        .filter(|title| !title.is_empty());
    let title: String = match title {
        Some(title) if title.chars().count() > 48 => {
            format!(
                "“{}…”",
                title.chars().take(47).collect::<String>().trim_end()
            )
        }
        Some(title) => format!("“{title}”"),
        None => "This session".to_string(),
    };
    let agent = provider.map(Provider::label).unwrap_or_default();
    let message = if agent.is_empty() {
        format!("{title} is on {problem}.")
    } else {
        format!("{title} ({agent}) is on {agent} {problem}.")
    };
    DomainStateError {
        code: ACCOUNT_UNAVAILABLE,
        message,
    }
}

/// The error code of a resume the session's account refuses (`account_refusal`).
pub(crate) const ACCOUNT_UNAVAILABLE: &str = "accountUnavailable";
/// xswap's data folder: `XSWAP_HOME`, else `codex-swap` in its platform data folder. Its saved Codex accounts are `accounts/<slot>` inside it.
pub(crate) fn xswap_root(home: &Path) -> PathBuf {
    let data_home = ghostex_paths::xdg_dir_for_home(home, "XDG_DATA_HOME", ".local/share");
    // CDXC:AgentProviders 2026-09-18 WHY:
    // xswap's registry is %LOCALAPPDATA%\codex-swap on Windows and $XDG_DATA_HOME/codex-swap elsewhere (its fsutil::default_data_dir).
    // Reading the POSIX location on Windows made every saved Codex account fail identity validation as changed or unavailable.
    let xswap_data_home = if cfg!(windows) {
        ghostex_paths::env_dir_for_home(home, "LOCALAPPDATA").unwrap_or(data_home)
    } else {
        data_home
    };
    ghostex_paths::env_dir_for_home(home, "XSWAP_HOME")
        .unwrap_or_else(|| xswap_data_home.join("codex-swap"))
}

pub(crate) fn validate_identity(
    home: &Path,
    account: &SavedAccount,
) -> Result<(), DomainStateError> {
    let fail = || {
        DomainStateError::bad_request("The saved account changed or is unavailable. Refresh Accounts and reconnect it before resuming.")
    };
    let path = match account.provider {
        Provider::Codex => xswap_root(home).join("accounts.json"),
        Provider::Claude => super::claude_resets::swap_root(home).join("sequence.json"),
        Provider::Grok => {
            let same = super::grok_homes::Homes::here()
                .folder(&account.selector)
                .and_then(|folder| super::grok_homes::identity_in(&folder))
                .is_some_and(|identity| identity == account.identity);
            return if same { Ok(()) } else { Err(fail()) };
        }
    };
    let raw = std::fs::read(path).map_err(|_| fail())?;
    let data: Value = serde_json::from_slice(&raw).map_err(|_| fail())?;
    let identity = if account.provider == Provider::Claude {
        let row = &data["accounts"][&account.selector];
        format!(
            "{}:{}",
            row["email"].as_str().unwrap_or("").to_lowercase(),
            row["organizationUuid"].as_str().unwrap_or("")
        )
    } else {
        let row = data["accounts"]
            .as_array()
            .and_then(|rows| {
                rows.iter().find(|r| {
                    r["number"].as_u64().map(|n| n.to_string()).as_deref()
                        == Some(&account.selector)
                })
            })
            .ok_or_else(fail)?;
        super::codex_identity::codex_identity(
            row.pointer("/identity/accountId")
                .and_then(Value::as_str)
                .unwrap_or(""),
            row.pointer("/identity/userId").and_then(Value::as_str),
        )
    };
    if !super::codex_identity::identity_matches(account.provider, &account.identity, &identity) {
        return Err(fail());
    }
    Ok(())
}
/// CDXC:AgentProviders 2026-09-19 DECISION:
/// User: "I literally didn't touch the default in the session or in settings" and the session still did not switch accounts at a limit. A session follows the provider's continuation defaults from Settings > Accounts as they are now, unless it has its own Customize settings. This supersedes the 2026-09-05 copy saved at launch (`accountPolicyDefault`), which forks, restored sessions, CLIs adopted from a terminal, and agent re-detection never received or lost, leaving them off while Settings said on.
/// The Continue automatically rule `session` follows: its own override, else the provider's. A
/// session on an account set to Manual (rigid) waits at a limit instead of moving
/// (`SavedAccount::keeps_its_sessions`, CDXC:AgentProviders 2026-12-15 in model.rs).
pub(crate) fn effective_policy(registry: &Registry, provider: Provider, session: &Value) -> Policy {
    let mut policy: Policy = session
        .pointer("/runtimeSettings/accountPolicyOverride")
        .filter(|v| !v.is_null())
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .or_else(|| registry.defaults.get(&provider).cloned())
        .unwrap_or_default();
    let keeps = session
        .pointer("/runtimeSettings/accountId")
        .and_then(Value::as_str)
        .and_then(|id| registry.accounts.iter().find(|a| a.id == id))
        .is_some_and(SavedAccount::keeps_its_sessions);
    if keeps {
        policy.at_limit = LimitAction::Wait;
    }
    policy
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_grok_account_is_a_folder_in_front_of_the_command() {
        let folder = if cfg!(windows) {
            "$env:GROK_HOME='C:\\g\\2'; "
        } else {
            "GROK_HOME=/g/2 "
        };
        let wrapper = format!("{folder}grok");
        for base in [
            "grok",
            "grok -m grok-build",
            "command X=1 grok --add-dir /a",
        ] {
            assert_eq!(
                with_account_command(base, Provider::Grok, &wrapper).unwrap(),
                format!("{folder}{base}")
            );
            assert!(!uses_own_login(base, Provider::Grok));
            // Back on this computer's own sign-in.
            assert_eq!(
                with_account_command(base, Provider::Grok, "grok").unwrap(),
                base
            );
        }
        assert!(uses_own_login("GROK_HOME=/mine grok", Provider::Grok));
        assert!(uses_own_login("grok-work", Provider::Grok));
        assert!(with_account_command("claude", Provider::Grok, &wrapper).is_err());
        for (id, icon) in [("grok", None), ("custom-1", Some("grok-build"))] {
            assert_eq!(agent_provider(id, icon), Some(Provider::Grok));
        }
    }

    #[test]
    fn share_history_is_read_from_cswap_run_help() {
        // `cswap run --help` at COLUMNS=200, as claude-swap 0.29.0 and 1.0.0 print it.
        let refusing = "  --share-history, --no-share-history\n                        Share conversation history (projects/ and history.jsonl) from ~/.claude into the session profile, so every account sees one unified history. History the profile already\n                        accumulated is merged into ~/.claude first. --no-share-history restores per-account history (the default, unless `cswap config set run.shareHistory true`). Not supported on\n                        Windows.\n";
        let upstream_one = "  --share-history, --no-share-history\n                        Share conversation history (projects/ and history.jsonl) from ~/.claude into the session profile, so every account sees one unified history. This is the default; history the\n                        profile already accumulated is merged into ~/.claude first. --no-share-history keeps this account's history separate for this launch, `cswap config set run.shareHistory\n                        false` for every launch. On Windows, projects/ is shared either way and history.jsonl only when symlinks are allowed (Developer Mode, or an elevated terminal).\n";
        assert_eq!(
            share_history_in_help(refusing, true),
            ShareHistory::RefusedOnWindows
        );
        assert_eq!(
            share_history_in_help(refusing, false),
            ShareHistory::Supported
        );
        assert_eq!(
            share_history_in_help(upstream_one, true),
            ShareHistory::Supported
        );
        assert_eq!(
            share_history_in_help("usage: cswap run [-h] [NUM|EMAIL]", true),
            ShareHistory::Missing
        );
    }

    #[test]
    fn an_account_refusal_names_the_session_agent_and_account() {
        let session = json!({"title": "Fix login bug"});
        let error = account_refusal(
            &session,
            Some(Provider::Claude),
            &format!(
                "{}, which was removed from Ghostex. Switch the session to another account or use this computer's login before resuming it",
                account_label("3", "Work")
            ),
        );
        assert_eq!(error.code, ACCOUNT_UNAVAILABLE);
        assert_eq!(
            error.message,
            "“Fix login bug” (Claude) is on Claude account Work, which was removed from Ghostex. Switch the session to another account or use this computer's login before resuming it."
        );
        let untitled = account_refusal(&json!({}), None, &account_label("", ""));
        assert_eq!(untitled.message, "This session is on an account.");
    }

    /// Commands that name the provider CLI or its account helper, so they keep the account flow.
    const PROVIDER_COMMANDS: &[(Provider, &str)] = &[
        (Provider::Claude, "claude"),
        (
            Provider::Claude,
            "claude --dangerously-skip-permissions --model opus --effort high",
        ),
        (
            Provider::Claude,
            "claude --resume 0b1c2d --model 'opus[1m]'",
        ),
        (
            Provider::Claude,
            "claude --append-system-prompt-file '/Users/me/.ghostex/coordinator.md'",
        ),
        (Provider::Claude, "/opt/homebrew/bin/claude --model sonnet"),
        (Provider::Claude, "~/.local/bin/claude"),
        (
            Provider::Claude,
            "'/Users/me/My Tools/claude' --model sonnet",
        ),
        (Provider::Claude, "env FOO=bar claude"),
        (Provider::Claude, "env -u ANTHROPIC_API_KEY claude"),
        (Provider::Claude, "env -u CLAUDE_CONFIG_DIR claude"),
        (
            Provider::Claude,
            "GHOSTEX_PROMPT_EDITING_ENABLED=1 VISUAL='ghostex-editor --wait' claude",
        ),
        (Provider::Claude, "CODEX_HOME=/tmp/x claude"),
        (Provider::Claude, "command claude"),
        (Provider::Claude, "exec claude --model opus"),
        (Provider::Claude, "export FOO=1; claude"),
        (
            Provider::Claude,
            "cswap run 2 --share-history -- --model opus",
        ),
        (
            Provider::Claude,
            "'/Users/me/.local/bin/cswap' run '1' --share-history --",
        ),
        (
            Provider::Claude,
            r"& 'C:\Users\me\.local\bin\cswap.exe' run '1' --share-history -- --model opus",
        ),
        (
            Provider::Claude,
            r"& 'C:\Users\me\.local\bin\claude.exe' --model opus",
        ),
        (Provider::Claude, r"& 'C:\Program Files\nodejs\claude.cmd'"),
        (
            Provider::Claude,
            r"C:\Users\me\AppData\Roaming\npm\claude.cmd --model opus",
        ),
        (
            Provider::Claude,
            r"& $env:LOCALAPPDATA\Programs\claude\claude.exe",
        ),
        (Provider::Claude, "claude.EXE"),
        (Provider::Claude, "claude.ps1 --model opus"),
        (Provider::Claude, "Claude"),
        (
            Provider::Claude,
            "$env:GHOSTEX_PROMPT_EDITING_ENABLED='1'; claude",
        ),
        (Provider::Claude, "$env:FOO = 'a b'; claude"),
        (
            Provider::Claude,
            "npx @anthropic-ai/claude-code --model opus",
        ),
        (Provider::Claude, "bunx @anthropic-ai/claude-code@latest"),
        (Provider::Claude, "mise exec -- claude"),
        (Provider::Claude, "claude 'unfinished"),
        (Provider::Claude, ""),
        (Provider::Codex, "codex"),
        (
            Provider::Codex,
            "codex --yolo -c model_reasoning_effort=high resume 019a",
        ),
        (Provider::Codex, "CLAUDE_CONFIG_DIR=/tmp/x codex"),
        (Provider::Codex, "xswap run 1 --share-history -- --yolo"),
        (
            Provider::Codex,
            r"& 'C:\Users\me\AppData\Local\Programs\codex-swap\xswap.exe' run '1' --share-history --",
        ),
        (
            Provider::Codex,
            r"& 'C:\Users\me\AppData\Roaming\npm\codex.cmd' --yolo",
        ),
        (Provider::Codex, "npx @openai/codex"),
    ];

    /// (provider, command, sets the profile directory): commands that keep their own login.
    const OWN_LOGIN_COMMANDS: &[(Provider, &str, bool)] = &[
        (
            Provider::Claude,
            "CLAUDE_CONFIG_DIR=\"$HOME/.claude-alt\" command claude",
            true,
        ),
        (
            Provider::Claude,
            "CLAUDE_CONFIG_DIR=~/.claude-profiles/work claude --model opus",
            true,
        ),
        (Provider::Claude, "env CLAUDE_CONFIG_DIR=/x claude", true),
        (
            Provider::Claude,
            "export CLAUDE_CONFIG_DIR=/x; claude",
            true,
        ),
        (
            Provider::Claude,
            r"$env:CLAUDE_CONFIG_DIR='C:\Users\me\.claude-work'; claude",
            true,
        ),
        (
            Provider::Claude,
            r"$env:claude_config_dir = 'C:\x'; & 'C:\Users\me\.local\bin\claude.exe'",
            true,
        ),
        (Provider::Claude, "claude-personal", false),
        (Provider::Claude, "claude-personal --model opus", false),
        (Provider::Claude, "~/bin/claude-work --resume abc", false),
        (Provider::Claude, "c2", false),
        (
            Provider::Codex,
            "CODEX_HOME=~/.codex-profiles/work codex",
            true,
        ),
        (
            Provider::Codex,
            r"$env:CODEX_HOME='C:\x'; codex --yolo",
            true,
        ),
        (Provider::Codex, "codex-work", false),
    ];

    /// What account assignment did before custom agents could keep their own login.
    fn assigned_before(base: &str, provider: Provider) -> bool {
        reusable_account_command(base, provider.id())
            .and_then(|base| with_account_command(&base, provider, "WRAPPER"))
            .is_ok()
    }

    /// Provider commands whose executable is behind something other than an invocation prefix, so account assignment cannot rewrap them.
    fn unwrappable(base: &str) -> bool {
        base.trim().is_empty()
            || base.contains("'unfinished")
            || base.starts_with("npx ")
            || base.starts_with("bunx ")
            || base.starts_with("mise ")
    }

    #[test]
    fn every_wrappable_provider_command_takes_an_account() {
        for (provider, base) in PROVIDER_COMMANDS {
            assert_eq!(
                assigned_before(base, *provider),
                !unwrappable(base),
                "{base}"
            );
        }
    }

    /// #415: the launch command a fork of a Windows Claude session on account 2 kept.
    const WINDOWS_FORK_COMMAND: &str = r"& 'C:\Users\dave\.local\bin\cswap.exe' run '2' --share-history -- --model 'opus[1m]' --effort high";

    #[test]
    fn a_windows_fork_switches_accounts() {
        let wrapper = r"& 'C:\Users\dave\.local\bin\cswap.exe' run '3' --share-history --";
        let base = reusable_account_command(WINDOWS_FORK_COMMAND, "claude").unwrap();
        assert_eq!(
            with_account_command(&base, Provider::Claude, wrapper).unwrap(),
            r"& 'C:\Users\dave\.local\bin\cswap.exe' run '3' --share-history -- --model 'opus[1m]' --effort high"
        );
        assert!(!uses_own_login(WINDOWS_FORK_COMMAND, Provider::Claude));
        // Assignment reads the same command from a fork's `agentCommand`.
        let mut runtime = json!({ "agentCommand": WINDOWS_FORK_COMMAND });
        let account: SavedAccount = serde_json::from_value(json!({
            "id": "claude:3", "provider": "claude", "selector": "3", "identity": "", "name": "",
            "color": "", "eligible": true, "sharedHistory": true,
        }))
        .unwrap();
        let command = assign(runtime.as_object_mut().unwrap(), &account, wrapper.into()).unwrap();
        assert!(command.ends_with("run '3' --share-history -- --model 'opus[1m]' --effort high"));
        assert!(!command.contains("& &"), "{command}");
    }

    #[test]
    fn account_commands_replace_only_the_provider_invocation() {
        let cases: &[(Provider, &str, &str, &str)] = &[
            // (provider, base, wrapper, result)
            (
                Provider::Claude,
                "claude --model opus",
                "cswap run 1 --share-history --",
                "cswap run 1 --share-history -- --model opus",
            ),
            (
                Provider::Claude,
                "/Users/me/.local/bin/cswap run 2 --share-history -- --model 'opus[1m]'",
                "cswap run 1 --share-history --",
                "cswap run 1 --share-history -- --model 'opus[1m]'",
            ),
            (
                Provider::Claude,
                "'/Users/me/.local/bin/cswap' run '2' --share-history",
                "cswap run 1 --share-history --",
                "cswap run 1 --share-history --",
            ),
            (
                Provider::Claude,
                "env -u ANTHROPIC_API_KEY FOO=1 exec claude --effort high",
                "cswap run 1 --share-history --",
                "env -u ANTHROPIC_API_KEY FOO=1 exec cswap run 1 --share-history -- --effort high",
            ),
            (
                Provider::Claude,
                "export FOO=1; claude",
                "cswap run 1 --share-history --",
                "export FOO=1; cswap run 1 --share-history --",
            ),
            (
                Provider::Claude,
                r"$env:FOO = 'a b'; & 'C:\Users\me\.local\bin\claude.EXE' --model opus",
                r"& 'C:\cswap.exe' run '1' --share-history --",
                r"$env:FOO = 'a b'; & 'C:\cswap.exe' run '1' --share-history -- --model opus",
            ),
            (
                Provider::Claude,
                r"& $env:LOCALAPPDATA\Programs\claude\claude.exe --model opus",
                r"& 'C:\cswap.exe' run '1' --share-history --",
                r"& 'C:\cswap.exe' run '1' --share-history -- --model opus",
            ),
            (
                Provider::Claude,
                r"C:\Users\me\AppData\Roaming\npm\claude.cmd --model opus",
                r"& 'C:\cswap.exe' run '1' --share-history --",
                r"& 'C:\cswap.exe' run '1' --share-history -- --model opus",
            ),
            (
                Provider::Codex,
                r"& 'C:\x\xswap.exe' run '1' --share-history -- --yolo",
                r"& 'C:\x\xswap.exe' run '2' --share-history --",
                r"& 'C:\x\xswap.exe' run '2' --share-history -- --yolo",
            ),
        ];
        for (provider, base, wrapper, expected) in cases {
            assert_eq!(
                with_account_command(base, *provider, wrapper).unwrap(),
                *expected,
                "{base}"
            );
        }
    }

    #[test]
    fn the_refusal_names_no_agent_kind() {
        let error = with_account_command("claude-personal", Provider::Claude, "W").unwrap_err();
        assert!(
            !error.message.contains("this custom agent"),
            "{}",
            error.message
        );
        assert!(error.message.contains("runs claude (or cswap run)"));
    }

    #[test]
    fn wally_runs_its_own_login_and_nothing_else_does() {
        for (provider, base) in [
            (Provider::Codex, "wally codex -m kimi"),
            (Provider::Claude, "wally claude-code -m kimi"),
            (Provider::Codex, "WALLY_X=1 wally codex"),
            (Provider::Codex, "env FOO=1 wally codex"),
            (Provider::Codex, "/usr/local/bin/wally codex"),
            (Provider::Codex, "'/opt/my tools/wally' codex"),
            (Provider::Codex, r"C:\Users\me\bin\wally.exe codex"),
            (Provider::Codex, r"& 'C:\Users\me\bin\wally.cmd' codex"),
            (Provider::Claude, "Wally claude-code"),
        ] {
            assert!(uses_own_login(base, provider), "{base}");
        }
        for (provider, base) in [
            (Provider::Codex, "codex"),
            (Provider::Claude, "claude --model opus"),
            (Provider::Codex, "/home/wally/bin/codex --yolo"),
            (Provider::Codex, "~/wally/codex"),
            (
                Provider::Claude,
                r"C:\Users\wally\AppData\Roaming\npm\claude.cmd",
            ),
            (Provider::Codex, "wally-tools codex"),
            (Provider::Codex, "xswap run 2 --share-history -- codex"),
            (Provider::Codex, "mise exec -- codex"),
            (Provider::Codex, "npx @openai/codex"),
            (Provider::Codex, "codex --profile wally"),
            (Provider::Codex, "FOO=wally codex"),
            (Provider::Codex, "xswap run 2 -- wally codex"),
        ] {
            assert!(!uses_own_login(base, provider), "{base}");
        }
    }

    #[test]
    fn provider_commands_keep_the_account_flow() {
        for (provider, base) in PROVIDER_COMMANDS {
            assert!(!uses_own_login(base, *provider), "{base}");
        }
    }

    #[test]
    fn own_login_commands_are_only_profile_assignments_or_other_executables() {
        // Every own-login command that does not set the profile directory was refused by account assignment before.
        for (provider, base, sets_profile) in OWN_LOGIN_COMMANDS {
            assert!(uses_own_login(base, *provider), "{base}");
            if !sets_profile {
                assert!(!assigned_before(base, *provider), "{base}");
            }
        }
    }

    #[test]
    fn provider_sessions_and_launcher_agents_keep_their_accounts() {
        for (provider, base) in PROVIDER_COMMANDS {
            for key in ["agentCommand", "accountBaseCommand"] {
                let session = json!({ "runtimeSettings": { key: base } });
                assert!(!session_uses_own_login(*provider, &session), "{base}");
            }
            assert!(!agent_uses_own_login(provider.id(), None, base), "{base}");
            assert!(
                !agent_uses_own_login("custom-1", Some(provider.id()), base),
                "{base}"
            );
        }
        // A built-in session with no saved command, and agents that are not Claude or Codex.
        assert!(!session_uses_own_login(
            Provider::Claude,
            &json!({ "runtimeSettings": {} })
        ));
        assert!(!agent_uses_own_login("kiro", None, "claude-personal"));
        assert!(!agent_uses_own_login(
            "custom-1",
            Some("kiro"),
            "CLAUDE_CONFIG_DIR=/x claude"
        ));
    }

    #[test]
    fn own_login_sessions_and_launcher_agents_offer_no_account() {
        for (provider, base, _) in OWN_LOGIN_COMMANDS {
            let session = json!({ "runtimeSettings": { "agentCommand": base } });
            assert!(session_uses_own_login(*provider, &session), "{base}");
            // The saved base command decides, as it does for a launch.
            let session = json!({
                "runtimeSettings": { "accountBaseCommand": base, "agentCommand": provider.id() }
            });
            assert!(session_uses_own_login(*provider, &session), "{base}");
            // A session that already runs on an account keeps the account flow.
            let session =
                json!({ "runtimeSettings": { "agentCommand": base, "accountId": "claude:1" } });
            assert!(!session_uses_own_login(*provider, &session), "{base}");
            assert!(
                agent_uses_own_login("custom-1", Some(provider.id()), base),
                "{base}"
            );
        }
    }
}
