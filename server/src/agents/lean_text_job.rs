//! The flags that keep Ghostex's own one-shot text jobs (names, commit messages, Catch me up,
//! `ctx.ai.quick`) from loading the user's tools, MCP servers and skills.
//!
//! CDXC:AgentProviders 2026-12-22 WHY:
//! GitHub #2066: a job that turns a short prompt into a short text started the user's whole setup (62,323 input tokens and 18 MCP servers for one title on the reporter's computer, 798 and none with these flags). The user's settings are still read on purpose: Claude's `--setting-sources ""` and Codex's `--ignore-user-config` would also drop a custom endpoint or provider defined there, and those users' jobs would stop working.
//! SEE-ALSO: codex_lean.rs (the Codex features the same jobs run without), server/src/server/title_generation/title_command.rs and commit_message_generation.rs (the callers), apps/desktop/src/app/window/settings_modal/tabs/agents/model.rs (the command preview).

use std::path::{Path, PathBuf};

use toml_edit::{DocumentMut, Item};

use super::session_command::command_word;

/// The flags for a job that runs Claude through `command`: only those the CLI it runs lists in its
/// `--help`, since an older one refuses to start on a flag it does not know.
pub(crate) fn lean_claude_text_job_flags(command: &str) -> String {
    // Unit tests assert exact commands, which must not depend on the Claude installed here.
    if cfg!(test) {
        return String::new();
    }
    let support = crate::acp::claude_chrome::claude_cli_lean_text_job_support(
        program_word(command).as_deref(),
    );
    let mut flags = String::new();
    if support.strict_mcp_config {
        flags.push_str(" --strict-mcp-config");
    }
    if support.tools {
        // No tools at all. Written with `=` because Windows PowerShell drops an empty `""` argument.
        flags.push_str(" --tools=");
    }
    if support.disable_slash_commands {
        flags.push_str(" --disable-slash-commands");
    }
    flags
}

/// The flags for a job that runs Codex through `command`: the lean features off, and each MCP
/// server its `config.toml` starts turned off by name.
pub(crate) fn lean_codex_text_job_flags(command: &str) -> String {
    if cfg!(test) {
        return String::new();
    }
    let servers = codex_config_file(command)
        .and_then(|file| std::fs::read_to_string(file).ok())
        .map(|text| codex_mcp_off_flags(&text))
        .unwrap_or_default();
    format!("{}{servers}", super::lean_codex_flags())
}

/// The Codex features a job without tools can't run with: each of them reads the user's files.
///
/// CDXC:Autopilot 2027-01-02 WHY:
/// Codex can't be limited to a list of tools, so this names what it offers. Tried with Codex 0.180.0, by answering as its model and calling each tool: without these and `CODEX_OTHER_TOOLS` it runs no command, opens no file or picture and reaches no network. Its script tool stays, with no files or network of its own, and so does `apply_patch`, which the read-only sandbox keeps from writing. Look again at what it offers (the `tools` of its request) when a newer Codex brings new tools.
const CODEX_FILE_FEATURES: [&str; 3] = ["shell_tool", "unified_exec", "view_image"];
/// More tools such a job has no use for, turned off where the installed Codex has them.
const CODEX_OTHER_TOOLS: [&str; 7] = [
    "js_repl",
    "multi_agent",
    "multi_agent_v2",
    "goals",
    "sleep_tool",
    "tool_suggest",
    "memories",
];

/// BLOCKING, for a job that holds nobody up: waits until the CLI behind `command` has said which
/// flags it takes, before the job's command is built.
pub(crate) fn wait_for_text_job_flags(family: &str, command: &str) {
    match family {
        "claude" => {
            crate::acp::claude_chrome::wait_for_claude_help(program_word(command).as_deref())
        }
        _ => drop(super::codex_lean::codex_features_that_work()),
    }
}

/// A text job whose model has no tools.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct WithoutTools {
    pub(crate) command: String,
    /// What to run first, the same way as `command`: the job is only for a Codex whose answer says
    /// that `no_server_is_on`.
    pub(crate) servers: Option<String>,
}

/// BLOCKING. `command`, the bare name of its agent or an account's runner, as it has to be for
/// [`without_tools`]: the bare name becomes the path of the installed program, the one that was
/// asked for its flags. `None` when it isn't found, or when the shell would still decide what the
/// name is.
///
/// CDXC:Autopilot 2027-01-02 WHY:
/// The job runs in the user's own shell, where the bare name can be an alias or a function with flags of its own. A path is always the program that was asked, and a runner starts the program itself, without the shell.
pub(crate) fn by_its_path(family: &str, command: &str) -> Option<String> {
    if command.trim() != family {
        // An account's runner by its path, or the name after `command`. Anything else
        // (PowerShell's `$env:CODEX_HOME = …; codex`) leaves it to the shell what the name is.
        let program = program_word(command)?;
        let named =
            program == "command" || (program.contains(['/', '\\']) && !program.starts_with('$'));
        return named.then(|| command.to_string());
    }
    let program = match family {
        "claude" => crate::acp::claude_chrome::installed_claude(),
        "codex" => super::codex_daemon::installed_codex(),
        _ => None,
    }?;
    Some(path_command(&program))
}

fn path_command(program: &Path) -> String {
    // PowerShell prints a quoted path instead of running it without the call operator.
    let invoke = if cfg!(windows) { "& " } else { "" };
    format!(
        "{invoke}{}",
        super::quote_shell_arg(&program.to_string_lossy())
    )
}

/// BLOCKING. The text job `command` as one whose model has no tools, or `None` when the installed
/// CLI doesn't confirm that. For a job that reads what other chats wrote, where the flags above are
/// not just about its price.
pub(crate) fn without_tools(family: &str, command: &str) -> Option<WithoutTools> {
    match family {
        "claude" => claude_without_tools(command),
        "codex" => codex_without_tools(command, &super::codex_lean::codex_features_that_work()),
        _ => None,
    }
}

fn claude_without_tools(command: &str) -> Option<WithoutTools> {
    let words = command_words(command);
    let with = |flag: &str| -> Vec<&String> {
        let is = |word: &&String| {
            word.strip_prefix(flag)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('='))
        };
        words.iter().filter(is).collect()
    };
    // `--strict-mcp-config` still starts the servers `--mcp-config` names.
    let confirmed = with("--tools") == ["--tools="]
        && with("--strict-mcp-config") == ["--strict-mcp-config"]
        && with("--mcp-config").is_empty();
    confirmed.then(|| WithoutTools {
        command: command.to_string(),
        servers: None,
    })
}

/// `known`: what the installed Codex can turn off.
fn codex_without_tools(command: &str, known: &[String]) -> Option<WithoutTools> {
    let knows = |feature: &str| known.iter().any(|name| name == feature);
    if !CODEX_FILE_FEATURES.iter().all(|feature| knows(feature)) {
        return None;
    }
    let words = command_words(command);
    let is_off = |feature: &str| {
        words
            .windows(2)
            .any(|pair| pair[0] == "--disable" && pair[1] == feature)
    };
    let off: String = CODEX_FILE_FEATURES
        .iter()
        .chain(&CODEX_OTHER_TOOLS)
        .chain(&super::codex_lean::LEAN_CODEX_FEATURES)
        .filter(|feature| knows(feature) && !is_off(feature))
        .map(|feature| format!(" --disable {feature}"))
        .collect();
    let command = format!("{command}{off} -c web_search=disabled");
    let servers = codex_servers_question(&command)?;
    Some(WithoutTools {
        command,
        servers: Some(servers),
    })
}

/// How to ask the Codex that `command` runs for its MCP servers: the same start, the same settings.
///
/// CDXC:Autopilot 2027-01-02 WHY:
/// The servers turned off by name come from the `config.toml` gxserver finds, and the user's shell can set another `CODEX_HOME`. `codex mcp list` names the ones the job would really get, and follows its `-c` flags (tried with 0.180.0); the seconds it takes hold nobody up here.
fn codex_servers_question(command: &str) -> Option<String> {
    let (start, job) = command.split_once(" exec ")?;
    let words: Vec<&str> = job.split_whitespace().collect();
    let settings: String = words
        .windows(2)
        .filter(|pair| matches!(pair[0], "-c" | "--disable"))
        .map(|pair| format!(" {} {}", pair[0], pair[1]))
        .collect();
    Some(format!("{start}{settings} mcp list --json"))
}

/// Whether Codex's answer to [`WithoutTools::servers`] says that every server is off.
pub(crate) fn no_server_is_on(answer: &str) -> bool {
    // After whatever the account's runner had to say.
    let list = answer
        .starts_with('[')
        .then_some(answer)
        .or_else(|| answer.find("\n[").map(|at| &answer[at..]));
    list.and_then(|list| serde_json::from_str::<Vec<serde_json::Value>>(list).ok())
        .is_some_and(|servers| servers.iter().all(|server| server["enabled"] == false))
}

/// Whether Codex's own start lines say that this run could only read; `None` when it never got to
/// them. They come before anything the prompt or the model says.
pub(crate) fn codex_ran_read_only(stderr: &str) -> Option<bool> {
    let mut lines = stderr
        .lines()
        .map(str::trim)
        .skip_while(|line| !line.starts_with("OpenAI Codex"))
        .skip(1);
    let is_rule = |line: &str| line.len() > 2 && line.chars().all(|c| c == '-');
    is_rule(lines.next()?).then(|| {
        lines
            .take_while(|line| !is_rule(line))
            .any(|line| line == "sandbox: read-only")
    })
}

/// The program a command runs, past PowerShell's call operator, `env` and variable assignments.
fn program_word(command: &str) -> Option<String> {
    command_words(command)
        .into_iter()
        .find(|word| word != "&" && word != "env" && !is_assignment(word))
}

fn is_assignment(word: &str) -> bool {
    word.split_once('=').is_some_and(|(name, _)| {
        !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

fn command_words(command: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut offset = 0;
    while let Some((_, end, word)) = command_word(command, offset) {
        offset = end;
        words.push(word);
    }
    words
}

/// The `config.toml` of the Codex home `command` runs on: the one it sets, else gxserver's, else
/// the default (codex-swap links its accounts' `config.toml` to that one).
fn codex_config_file(command: &str) -> Option<PathBuf> {
    let set = command_words(command)
        .iter()
        .find_map(|word| word.strip_prefix("CODEX_HOME=").map(PathBuf::from));
    let home = match set {
        Some(home) => home,
        // Set in a form not read here (PowerShell's `$env:CODEX_HOME = …`): another home's servers
        // say nothing about this one's.
        None if command.contains("CODEX_HOME") => return None,
        None => std::env::var_os("CODEX_HOME")
            .filter(|home| !home.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                ghostex_paths::agent_homes::codex_default_home(&ghostex_paths::user_home_dir())
            }),
    };
    Some(home.join("config.toml"))
}

/// ` -c mcp_servers.<name>.…` for each server `config` turns on.
///
/// CDXC:AgentProviders 2026-12-22 WHY:
/// `enabled=false` alone stops Codex from starting ("invalid transport") when the home it really runs on has no server of that name (a login shell that exports its own `CODEX_HOME`, a wrapper with its own home). With a command or URL of the same kind beside it, an unknown name is just one more server that is off. `codex mcp list` would name them exactly but takes one to five seconds, since it asks each server about its sign-in. The values are bare words, which Codex reads as text, so no shell has to carry TOML quotes.
fn codex_mcp_off_flags(config: &str) -> String {
    let Ok(document) = config.parse::<DocumentMut>() else {
        return String::new();
    };
    let Some(servers) = document.get("mcp_servers").and_then(Item::as_table_like) else {
        return String::new();
    };
    let mut flags = String::new();
    for (name, server) in servers.iter() {
        let Some(server) = server.as_table_like() else {
            continue;
        };
        let plain_name = !name.is_empty()
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'));
        if !plain_name || server.get("enabled").and_then(Item::as_bool) == Some(false) {
            continue;
        }
        let transport = if server.contains_key("command") {
            "command=off"
        } else if server.contains_key("url") {
            "url=http://localhost"
        } else {
            continue;
        };
        flags.push_str(&format!(
            " -c mcp_servers.{name}.{transport} -c mcp_servers.{name}.enabled=false"
        ));
    }
    flags
}

#[cfg(test)]
mod without_tools_tests {
    use super::*;

    const LISTED: &str = "shell_tool stable true\nunified_exec stable true\nview_image stable true\ngoals stable true\n";

    fn known(listed: &str) -> Vec<String> {
        super::super::codex_lean::parse_codex_features_that_work(listed)
    }

    fn claude(command: &str) -> Option<String> {
        claude_without_tools(command).map(|job| job.command)
    }

    #[test]
    fn claude_runs_only_when_it_has_no_tools_and_no_servers() {
        let confirmed = "claude -p --strict-mcp-config --tools= --disable-slash-commands";
        assert_eq!(claude(confirmed).as_deref(), Some(confirmed));
        for command in [
            "claude -p",
            "claude -p --tools=",
            "claude -p --strict-mcp-config",
            "claude -p --strict-mcp-config --tools=Read",
            "claude --tools Read -p --strict-mcp-config --tools=",
            "claude --tools=Read -p --strict-mcp-config --tools=",
            "claude --mcp-config docs.json -p --strict-mcp-config --tools=",
            "claude '--mcp-config=my docs.json' -p --strict-mcp-config --tools=",
        ] {
            assert_eq!(claude(command), None, "{command}");
        }
    }

    #[test]
    fn a_bare_name_runs_by_its_path_and_a_runner_as_it_is() {
        let runner = "'/bin/codex-swap' run 'work' --";
        assert_eq!(by_its_path("codex", runner).as_deref(), Some(runner));
        let hub = "CODEX_HOME='/hub/a' command codex";
        assert_eq!(by_its_path("codex", hub).as_deref(), Some(hub));
        for shells_own in [
            "$env:CODEX_HOME = 'C:\\hub\\a'; codex",
            "$env:CODEX_HOME='C:\\hub\\a';codex",
            "& { codex }",
        ] {
            assert_eq!(by_its_path("codex", shells_own), None, "{shells_own}");
        }
        // Unit tests see no installed Codex, and then there is no job.
        assert_eq!(by_its_path("codex", "codex"), None);
        #[cfg(not(windows))]
        assert_eq!(path_command(Path::new("/my bin/codex")), "'/my bin/codex'");
        #[cfg(windows)]
        assert!(path_command(Path::new("C:\\my bin\\codex.exe")).starts_with("& "));
    }

    #[test]
    fn codex_runs_only_when_its_file_tools_can_be_turned_off() {
        let listed = format!("{LISTED}plugins stable true\napps stable true\n");
        let job = "codex exec --sandbox read-only -m some --disable plugins -c mcp_servers.docs.enabled=false";
        let run = codex_without_tools(job, &known(&listed)).expect("a job");
        let off = "--disable shell_tool --disable unified_exec --disable view_image --disable goals --disable apps -c web_search=disabled";
        assert_eq!(run.command, format!("{job} {off}"));
        // Asked with the same start and settings.
        assert_eq!(
            run.servers,
            Some(format!(
                "codex --disable plugins -c mcp_servers.docs.enabled=false {off} mcp list --json"
            ))
        );
        assert_eq!(codex_without_tools(job, &[]), None);
        let removed = LISTED.replace("view_image stable", "view_image removed");
        assert_eq!(codex_without_tools(job, &known(&removed)), None);
    }

    #[test]
    fn codex_runs_only_when_it_says_that_every_server_is_off() {
        let on = "[\n  { \"name\": \"docs\", \"enabled\": true }\n]";
        let off = on.replace("true", "false");
        assert!(no_server_is_on("[]\n"));
        assert!(no_server_is_on(&off));
        assert!(no_server_is_on(&format!("Account 2\n{off}\n")));
        let unsaid = on.replace("\"enabled\": true", "\"enabled\": null");
        let both = format!("[{}, {}]", &off[1..off.len() - 1], &on[1..on.len() - 1]);
        for answer in ["", "No MCP servers", on, &unsaid, &both, "[] and more"] {
            assert!(!no_server_is_on(answer), "{answer}");
        }
    }

    #[test]
    fn codex_says_itself_that_it_could_only_read() {
        let said = |sandbox: &str| {
            format!("Reading prompt from stdin...\nOpenAI Codex v0.180.0\n--------\nworkdir: /\n{sandbox}\n--------\nuser\nsandbox: read-only\n")
        };
        assert_eq!(codex_ran_read_only(&said("sandbox: read-only")), Some(true));
        for other in ["sandbox: danger-full-access", "approval: never"] {
            assert_eq!(codex_ran_read_only(&said(other)), Some(false), "{other}");
        }
        assert_eq!(codex_ran_read_only("error: unexpected argument"), None);
    }
}
