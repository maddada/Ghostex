use super::*;

pub(crate) const GROK_PERMISSION_MODE_FLAG: &str = "--permission-mode";
pub(crate) const GROK_BYPASS_PERMISSIONS_VALUE: &str = "bypassPermissions";

/// The configured agent command for a one-shot text job (commit message, session title, Catch me
/// up) with every permission-bypass, approval and sandbox flag removed; the job's builder then
/// pins its own read-only mode (Codex `exec --sandbox read-only`, Claude `--permission-mode
/// dontAsk`).
///
/// CDXC:AgentProviders 2026-10-25 WHY:
/// These jobs used to force `--yolo` / `--dangerously-skip-permissions` (and Cursor's title job `--yolo`) whatever the Agent approvals policy said, while their prompt carries text other people write: a staged diff, a session's first message, the last 30 agent messages. A prompt injected there ran tools with the user's full authority and no sandbox (security audit 2026-10-25). The jobs only need text back, and print/exec modes never stop to ask, so they run read-only instead.
pub(crate) fn one_shot_text_job_command(command: &str, agent_id: &str) -> String {
    let trimmed = command.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let (single_token_alternatives, paired_alternatives): (&[&str], &[&str]) = match agent_id {
        "codex" | "command-code" => (
            &[
                "--yolo",
                "--approve-for-me",
                "--dangerously-bypass-approvals-and-sandbox",
                "--full-auto",
            ],
            &["-a", "--ask-for-approval", "-s", "--sandbox"],
        ),
        "claude" => (
            &[
                "--dangerously-skip-permissions",
                "--allow-dangerously-skip-permissions",
            ],
            &["--permission-mode"],
        ),
        _ => return trimmed.to_string(),
    };
    let tokens = trimmed.split_whitespace().collect::<Vec<_>>();
    let mut output = Vec::new();
    let mut index = 0;
    while index < tokens.len() {
        let token = tokens[index];
        if single_token_alternatives.iter().any(|flag| {
            token == *flag
                || token
                    .strip_prefix(flag)
                    .is_some_and(|rest| rest.starts_with('='))
        }) {
            index += 1;
            continue;
        }
        if paired_alternatives.contains(&token) {
            index += if tokens.get(index + 1).is_some() {
                2
            } else {
                1
            };
            continue;
        }
        if paired_alternatives.iter().any(|flag| {
            token
                .strip_prefix(flag)
                .is_some_and(|rest| rest.starts_with('='))
        }) {
            index += 1;
            continue;
        }
        output.push(token);
        index += 1;
    }
    output.join(" ")
}

pub(crate) fn apply_accept_all_spec(
    command: &str,
    agent_id: &str,
    enabled: bool,
    icon: Option<&str>,
    strip_when_disabled: bool,
) -> String {
    let trimmed = command.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let spec = accept_all_spec(agent_id).or_else(|| {
        icon.and_then(default_agent_icon_to_id)
            .and_then(accept_all_spec)
    });
    let Some(spec) = spec else {
        return trimmed.to_string();
    };
    let without_retired = strip_retired_opencode_accept_all(trimmed);
    let trimmed = without_retired.as_str();
    if let AcceptAllSpec::Environment {
        assignments,
        legacy_aliases,
    } = spec
    {
        let stripped = strip_accept_all_markers(trimmed, &assignments, &legacy_aliases);
        return if enabled {
            format!("{} {}", assignments.join(" "), stripped)
                .trim()
                .to_string()
        } else {
            stripped
        };
    }
    let AcceptAllSpec::Flag { aliases, canonical } = spec else {
        unreachable!();
    };
    if !enabled {
        return if strip_when_disabled {
            strip_accept_all_flags(trimmed, &aliases)
        } else {
            trimmed.to_string()
        };
    }
    let deduped = strip_duplicate_accept_all_flags(trimmed, &aliases);
    if command_includes_accept_all_flag(&deduped, &aliases) {
        deduped
    } else {
        format!("{deduped} {canonical}").trim().to_string()
    }
}

/// `command` for a launch with a permission mode of its own (`own_mode`, permission_level.rs):
/// Ask for everything (`disabled`) or Auto decides how the agent starts, so the command's own
/// permission switches step back. Everything else in it stays exactly as written, and so does the
/// whole command for any other mode, `inherit` included.
///
/// CDXC:AgentProviders 2026-12-29 WHY:
/// An agent's own mode decides how it starts, in Terminal as in Native (the decision of 2026-11-25 in acp/spec.rs, `owner_command_requests_full_access`). It is a step of its own and not more aliases in [`accept_all_spec`], which also decide whether Skip permissions still adds its own switch. Auto keeps the settings in [`asks_less_width`], which name how the user wants that agent to run.
/// SEE-ALSO: server/src/acp/custom_command.rs `keep_own_mode` (the same for a custom agent's own command in Native).
pub(crate) fn with_own_mode(
    command: &str,
    agent_id: &str,
    icon: Option<&str>,
    own_mode: Option<&str>,
) -> String {
    let asks = own_mode == Some("disabled");
    if !asks && own_mode != Some("auto") {
        return command.to_string();
    }
    let Some(family) = permission_family(agent_id, icon) else {
        return command.to_string();
    };
    let ranges = shell_words(command);
    let words = ranges
        .iter()
        .map(|range| {
            crate::acp::spec::tokenize_cli_command(&command[range.clone()])
                .into_iter()
                .next()
                .unwrap_or_default()
        })
        .collect::<Vec<_>>();
    let mut output = String::new();
    let mut kept_from = 0;
    let mut index = 0;
    while index < words.len() {
        let word = words[index].as_str();
        let next = words.get(index + 1).map(String::as_str);
        let width = permission_switch_width(family, word, next, asks);
        for range in &ranges[index..index + width] {
            output.push_str(command[kept_from..range.start].trim_end());
            kept_from = range.end;
        }
        index += width.max(1);
    }
    output.push_str(&command[kept_from..]);
    output
}

/// The CLI whose permission switches an agent's command takes.
fn permission_family(agent_id: &str, icon: Option<&str>) -> Option<&'static str> {
    let family = |id: &str| match id {
        "openclaude" => Some("claude"),
        "copilot" => Some("copilot"),
        id => crate::acp::canonical_native_family(id),
    };
    family(agent_id).or_else(|| icon.and_then(default_agent_icon_to_id).and_then(family))
}

/// `command`, already started without the switches its agent's row gives it, for a chat that
/// itself names `level`: the switch that says so stands behind everything the command says itself.
pub(crate) fn with_chats_level(
    command: String,
    agent_id: &str,
    icon: Option<&str>,
    level: crate::acp::AcpApprovalLevel,
) -> String {
    let args = permission_family(agent_id, icon)
        .map(|family| crate::acp::spec::chats_level_args(family, level))
        .unwrap_or_default();
    let Some(switch) = args.first().filter(|_| !command.is_empty()) else {
        return command;
    };
    let args = args.join(" ");
    let last = command.rfind(switch).map(|at| &command[at..]);
    if last.is_some_and(|last| last.starts_with(&args)) {
        return command;
    }
    format!("{command} {args}")
}

/// How many words at `word` are a permission switch that steps back for a mode of the agent's own:
/// Auto, or with `asks` Ask for everything. 0 when `word` is none.
pub(crate) fn permission_switch_width(
    family: &str,
    word: &str,
    next: Option<&str>,
    asks: bool,
) -> usize {
    match crate::acp::spec::full_access_flag_width(family, word, next) {
        0 if asks => asks_less_width(family, word, next),
        width => width,
    }
}

/// How many words at `word` set `family`'s CLI to a mode of its own between Ask for everything and
/// Skip permissions.
fn asks_less_width(family: &str, word: &str, next: Option<&str>) -> usize {
    let (switches, settings): (&[&str], &[(&str, &[&str])]) = match family {
        "claude" | "grok" => (&[], &[("--permission-mode", &["auto", "acceptEdits"])]),
        "codex" => (
            &["--approve-for-me", "--full-auto"],
            &[
                ("-a", &["never"]),
                ("--ask-for-approval", &["never"]),
                ("-s", &["danger-full-access"]),
                ("--sandbox", &["danger-full-access"]),
            ],
        ),
        "antigravity" => (&[], &[("--mode", &["auto", "accept-edits"])]),
        "copilot" => (
            &["--allow-all-tools", "--allow-all-paths", "--allow-all-urls"],
            &[],
        ),
        _ => (&[], &[]),
    };
    if switches.contains(&word) {
        return 1;
    }
    let config = || {
        ["-c", "--config"]
            .into_iter()
            .filter(|_| family == "codex")
            .filter_map(|flag| flag_value(flag, word, next))
            .find(|(setting, _)| codex_config_asks_less(setting))
    };
    settings
        .iter()
        .filter_map(|(flag, values)| flag_value(flag, word, next).map(|found| (found, values)))
        .find(|((value, _), values)| values.contains(value))
        .map(|(found, _)| found)
        .or_else(config)
        .map_or(0, |(_, width)| width)
}

/// The value `word` gives `flag` and how many words that takes: `--flag value`, `--flag=value`,
/// and `-fvalue` for a short one.
fn flag_value<'a>(flag: &str, word: &'a str, next: Option<&'a str>) -> Option<(&'a str, usize)> {
    match word.strip_prefix(flag)? {
        "" => next.map(|value| (value, 2)),
        rest => match rest.strip_prefix('=') {
            Some(value) => Some((value, 1)),
            None => (!flag.starts_with("--")).then_some((rest, 1)),
        },
    }
}

/// Whether `setting`, a `key=value` of Codex's `-c`, keeps it from ever asking or runs it without
/// its sandbox. The value is TOML, so it can stand in quotes.
fn codex_config_asks_less(setting: &str) -> bool {
    setting.split_once('=').is_some_and(|(key, value)| {
        let value = value.trim().trim_matches(['"', '\'']);
        matches!(
            (key.trim(), value),
            ("approval_policy", "never") | ("sandbox_mode", "danger-full-access")
        )
    })
}

/// The byte ranges of the words a shell reads in `command`: a quoted text is part of its word, and
/// `;`, `&`, `|` and brackets end one.
fn shell_words(command: &str) -> Vec<std::ops::Range<usize>> {
    let mut words = Vec::new();
    let mut start = None;
    let mut quote = None;
    let mut escaped = false;
    for (index, ch) in command.char_indices() {
        let ends = ch.is_whitespace() || matches!(ch, ';' | '&' | '|' | '(' | ')');
        if ends && quote.is_none() && !escaped {
            words.extend(start.take().map(|start| start..index));
            continue;
        }
        start.get_or_insert(index);
        if escaped {
            escaped = false;
        } else if ch == '\\' && !cfg!(windows) && quote != Some('\'') {
            escaped = true;
        } else if quote == Some(ch) {
            quote = None;
        } else if quote.is_none() && matches!(ch, '\'' | '"') {
            quote = Some(ch);
        }
    }
    words.extend(start.map(|start| start..command.len()));
    words
}

/// Apply the per-agent Auto permission mode to a Terminal-based launch command (`acceptAllMode: "auto"`):
/// Claude gets `--permission-mode auto`, Codex gets `--approve-for-me`, Antigravity gets `--mode auto`
/// (its own Auto, not the skip-all `--dangerously-skip-permissions`; CDXC:AgentProviders 2026-11-25
/// in the desktop's settings_modal/tabs/agents/model.rs `auto_permission_family`), unless the command
/// already specifies an explicit permission/approval flag. Other agents are returned unchanged.
pub(crate) fn apply_auto_permission_mode(
    command: &str,
    agent_id: &str,
    icon: Option<&str>,
) -> String {
    let trimmed = command.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let resolved = match agent_id {
        "claude" | "openclaude" | "codex" | "antigravity" => Some(agent_id),
        _ => icon.and_then(default_agent_icon_to_id),
    };
    let tokens: Vec<&str> = trimmed.split_whitespace().collect();
    match resolved {
        Some("claude" | "openclaude") => {
            let names_mode = tokens.iter().any(|token| {
                *token == "--permission-mode"
                    || token.starts_with("--permission-mode=")
                    || *token == "--dangerously-skip-permissions"
            });
            if names_mode {
                trimmed.to_string()
            } else {
                format!("{trimmed} --permission-mode auto")
            }
        }
        Some("codex") => {
            let names_mode = tokens.iter().any(|token| {
                matches!(
                    *token,
                    "--approve-for-me"
                        | "--yolo"
                        | "--dangerously-bypass-approvals-and-sandbox"
                        | "--full-auto"
                        | "-a"
                        | "--ask-for-approval"
                        | "-s"
                        | "--sandbox"
                ) || token.starts_with("--ask-for-approval=")
                    || token.starts_with("--sandbox=")
            });
            if names_mode {
                trimmed.to_string()
            } else {
                format!("{trimmed} --approve-for-me")
            }
        }
        Some("antigravity") => {
            let names_mode = tokens.iter().any(|token| {
                *token == "--mode"
                    || token.starts_with("--mode=")
                    || *token == "--dangerously-skip-permissions"
            });
            if names_mode {
                trimmed.to_string()
            } else {
                format!("{trimmed} --mode auto")
            }
        }
        _ => trimmed.to_string(),
    }
}

/// CDXC:AgentProviders 2026-10-17 WHY:
/// Accept-all for OpenCode used to be `OPENCODE_CONFIG_CONTENT='{"permission":"allow"}'` in front of the command. OpenCode 2's TUI talks to one shared background service, so the variable is ignored, or, when that TUI starts the service, can be inherited by it and allow everything in every OpenCode session on the computer. OpenCode 2's own switch is `--auto`, which only auto-approves in that TUI, so saved commands lose the old variable.
fn strip_retired_opencode_accept_all(command: &str) -> String {
    const RETIRED: &str = "OPENCODE_CONFIG_CONTENT='{\"permission\":\"allow\"}'";
    if !command.contains(RETIRED) {
        return command.to_string();
    }
    command
        .split_whitespace()
        .filter(|token| *token != RETIRED)
        .collect::<Vec<_>>()
        .join(" ")
}

pub(crate) enum AcceptAllSpec {
    Environment {
        assignments: Vec<String>,
        legacy_aliases: Vec<String>,
    },
    Flag {
        aliases: Vec<String>,
        canonical: &'static str,
    },
}

pub(crate) fn accept_all_spec(agent_id: &str) -> Option<AcceptAllSpec> {
    Some(match agent_id {
        "amp" => AcceptAllSpec::Flag {
            aliases: vec!["--dangerously-allow-all".to_string()],
            canonical: "--dangerously-allow-all",
        },
        // OpenClaude is a Claude-shaped fork and takes Claude's bypass flag
        // verbatim, so it shares Claude's spec rather than getting its own.
        "antigravity" | "claude" | "openclaude" => AcceptAllSpec::Flag {
            aliases: vec!["--dangerously-skip-permissions".to_string()],
            canonical: "--dangerously-skip-permissions",
        },
        "codex" | "command-code" => AcceptAllSpec::Flag {
            aliases: vec!["--yolo".to_string()],
            canonical: "--yolo",
        },
        "kimi" => AcceptAllSpec::Flag {
            aliases: vec![
                "--auto-approve".to_string(),
                "--yes".to_string(),
                "-y".to_string(),
                "--yolo".to_string(),
            ],
            canonical: "--yolo",
        },
        "copilot" => AcceptAllSpec::Flag {
            aliases: vec!["--allow-all".to_string(), "--yolo".to_string()],
            canonical: "--yolo",
        },
        "grok" => AcceptAllSpec::Flag {
            aliases: vec!["--always-approve".to_string()],
            canonical: "--always-approve",
        },
        "mastra" => AcceptAllSpec::Environment {
            assignments: vec!["MASTRACODE_YOLO=1".to_string()],
            legacy_aliases: vec![],
        },
        "opencode" | "neon-hub" => AcceptAllSpec::Flag {
            aliases: vec![
                "--auto".to_string(),
                "--yolo".to_string(),
                "--dangerously-skip-permissions".to_string(),
            ],
            canonical: "--auto",
        },
        _ => return None,
    })
}

pub(crate) fn strip_accept_all_markers(
    command: &str,
    assignments: &[String],
    aliases: &[String],
) -> String {
    command
        .split_whitespace()
        .filter(|token| !assignments.iter().any(|assignment| assignment == token))
        .filter(|token| !is_accept_all_flag_token(token, aliases))
        .collect::<Vec<_>>()
        .join(" ")
}

pub(crate) fn strip_accept_all_flags(command: &str, aliases: &[String]) -> String {
    let tokens = command.split_whitespace().collect::<Vec<_>>();
    let mut output = Vec::new();
    let mut index = 0;
    while index < tokens.len() {
        let token = tokens[index];
        if is_accept_all_flag_token(token, aliases) {
            index += 1;
            continue;
        }
        if token == GROK_PERMISSION_MODE_FLAG {
            if let Some(value_token) = tokens.get(index + 1) {
                if is_grok_bypass_value_or_assignment_token(value_token) {
                    index += 2;
                    continue;
                }
            }
        }
        if is_grok_permission_mode_equals_token(token) {
            index += 1;
            continue;
        }
        output.push(token);
        index += 1;
    }
    output.join(" ")
}

pub(crate) fn strip_duplicate_accept_all_flags(command: &str, aliases: &[String]) -> String {
    let mut seen = false;
    let mut output = Vec::new();
    let tokens = command.split_whitespace().collect::<Vec<_>>();
    let mut index = 0;
    while index < tokens.len() {
        let token = tokens[index];
        if is_accept_all_flag_token(token, aliases) {
            if !seen {
                output.push(token);
                seen = true;
            }
            index += 1;
            continue;
        }
        if token == GROK_PERMISSION_MODE_FLAG
            && tokens.get(index + 1) == Some(&GROK_BYPASS_PERMISSIONS_VALUE)
        {
            if !seen {
                output.push(token);
                output.push(tokens[index + 1]);
                seen = true;
            }
            index += 2;
            continue;
        }
        if is_grok_permission_mode_equals_token(token) {
            if !seen {
                output.push(token);
                seen = true;
            }
            index += 1;
            continue;
        }
        output.push(token);
        index += 1;
    }
    output.join(" ")
}

pub(crate) fn command_includes_accept_all_flag(command: &str, aliases: &[String]) -> bool {
    let tokens = command.split_whitespace().collect::<Vec<_>>();
    for (index, token) in tokens.iter().enumerate() {
        if is_accept_all_flag_token(token, aliases) {
            return true;
        }
        if *token == GROK_PERMISSION_MODE_FLAG
            && tokens.get(index + 1) == Some(&GROK_BYPASS_PERMISSIONS_VALUE)
        {
            return true;
        }
        if is_grok_permission_mode_equals_token(token) {
            return true;
        }
    }
    false
}

pub(crate) fn is_accept_all_flag_token(token: &str, aliases: &[String]) -> bool {
    aliases.iter().any(|alias| {
        token == alias
            || token
                .strip_prefix(alias)
                .is_some_and(|rest| rest.starts_with('='))
    })
}

pub(crate) fn is_grok_permission_mode_equals_token(token: &str) -> bool {
    token
        .strip_prefix(GROK_PERMISSION_MODE_FLAG)
        .and_then(|rest| rest.strip_prefix('='))
        .is_some_and(|value| value == GROK_BYPASS_PERMISSIONS_VALUE)
}

pub(crate) fn is_grok_bypass_value_or_assignment_token(token: &str) -> bool {
    token == GROK_BYPASS_PERMISSIONS_VALUE
        || token
            .strip_prefix(GROK_BYPASS_PERMISSIONS_VALUE)
            .is_some_and(|rest| rest.starts_with('='))
}
