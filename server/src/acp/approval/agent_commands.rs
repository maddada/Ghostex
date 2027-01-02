//! Which agent commands a caller other than the user's own devices may set.

use super::*;

/// True when a shell command or startup text contains flags that bypass approvals or launch ACP
/// above `Ask` (`--dangerously-skip-permissions`, `--yolo`, `--accept-all`, `--approval-level`
/// above `ask`, `danger-full-access`, `bypassPermissions`, `--full-auto`, `--ask-for-approval never`,
/// Kiro's `--trust-all-tools`, Muse Code's `--disable-approval` and `--disable-sandbox`, Grok
/// Build's `--always-approve`, OpenCode's `--auto`, Amp's `--dangerously-allow-all`, Kimi's
/// `--auto-approve` and `-y`/`--yes`, Cursor CLI's (`cursor-agent` or `agent`) `--force`, `-f` and
/// `--auto-review`, Copilot's `--allow-all-tools`, `--allow-all-paths`, `--allow-all-urls` and
/// `COPILOT_ALLOW_ALL`, Codex's `--approve-for-me`, and Mastra Code's `MASTRACODE_YOLO=1`). The short or common forms
/// (`-f`, `-y`, `--yes`) count only when the command runs that agent's program.
///
/// CDXC:GBots 2026-11-30 WHY: GBots on every agent (PR #918 review): a GBot set to Ask is refused
/// on a row whose command already skips asking, and that check is this list. It missed switches
/// the agents' own `--help` documents (Copilot's `--allow-all-tools` started a GBot at Ask that
/// asked nothing), so each agent's list here is read from its help, not only from the switches
/// Ghostex adds itself.
/// SEE-ALSO: `accept_all_spec` in agents/accept_all.rs and `cli_accept_all_flag` in acp/spec.rs,
/// the flags Ghostex itself adds for accept-all, which this must keep seeing.
pub fn command_has_accept_all_flag(cmd: &str) -> bool {
    let lower = cmd.to_ascii_lowercase();
    let tokens: Vec<String> = lower
        .split_whitespace()
        .map(|tok| {
            tok.trim_matches(|c: char| {
                matches!(c, '\'' | '"' | ';' | '&' | '|' | '(' | ')' | '\r' | '\n')
            })
            .to_string()
        })
        .filter(|tok| !tok.is_empty())
        .collect();
    // A Kiro command: Kiro is one of the words before the first flag, so a launcher in front
    // (`env kiro-cli chat -a`) does not hide it.
    let runs = |programs: &[&str]| {
        tokens
            .iter()
            .take_while(|tok| !tok.starts_with('-'))
            .any(|word| {
                word.rsplit(['/', '\\'])
                    .next()
                    .is_some_and(|name| programs.contains(&name.trim_end_matches(".exe")))
            })
    };
    let is_kiro = runs(&["kiro-cli", "kiro"]);
    // Cursor installs its CLI as both `cursor-agent` and `agent` (its own messages say `agent login`).
    let is_cursor = runs(&["cursor-agent", "agent"]);
    let is_kimi = runs(&["kimi"]);
    for (idx, tok) in tokens.iter().enumerate() {
        let next = tokens.get(idx + 1).map(String::as_str);
        if matches!(
            tok.as_str(),
            "--dangerously-skip-permissions"
                | "--dangerously-bypass-approvals-and-sandbox"
                | "--yolo"
                | "--accept-all"
                | "--full-auto"
                | "--allow-all"
                | "--bypass-permissions"
                // Kiro CLI: every tool trusted, nothing asked.
                | "--trust-all-tools"
                // Muse Code: no approval prompts, or no sandbox.
                | "--disable-approval"
                | "--disable-sandbox"
                // Grok Build: every tool call approved.
                | "--always-approve"
                // OpenCode 2: approves what is not explicitly denied.
                | "--auto"
                // Amp: every tool call allowed.
                | "--dangerously-allow-all"
                // Kimi: every action approved.
                | "--auto-approve"
                // Cursor CLI: every command allowed unless denied.
                | "--force"
                // Mastra Code: the variable Ghostex puts in front of its command (lowercased here).
                | "mastracode_yolo=1"
                // Copilot: each part of `--allow-all`.
                | "--allow-all-tools"
                | "--allow-all-paths"
                | "--allow-all-urls"
                // Codex: approvals answered by an automatic review.
                | "--approve-for-me"
                // Cursor CLI: a classifier runs the calls it deems safe without asking.
                | "--auto-review"
        ) {
            return true;
        }
        // Copilot: "true", "1", "yes", "on" or "y" in front of its command allows everything.
        if let Some(value) = tok.strip_prefix("copilot_allow_all=") {
            if matches!(value, "true" | "1" | "yes" | "on" | "y") {
                return true;
            }
        }
        // Cursor CLI's `-f` (its `--force`) and Kimi's `-y`/`--yes`: common short forms, so only
        // for those programs (`npx -y` fetches a package).
        if (is_cursor && tok == "-f") || (is_kimi && matches!(tok.as_str(), "-y" | "--yes")) {
            return true;
        }
        // Kiro's short form of the same flag, alone or bundled with others (`-ra`). `-a` is
        // Codex's `--ask-for-approval` elsewhere, so it counts only when the program is Kiro.
        if is_kiro
            && tok.len() > 1
            && tok.starts_with('-')
            && tok[1..].chars().all(|ch| ch.is_ascii_alphabetic())
            && tok.contains('a')
        {
            return true;
        }
        // Codex: `-c approval_policy=never`, with or without quotes around the value.
        if tok
            .replace(['"', '\''], "")
            .contains("approval_policy=never")
        {
            return true;
        }
        if tok.contains("danger-full-access")
            || tok.contains("bypasspermissions")
            || tok.contains("dangerously-skip-permissions")
            || tok.contains("dangerously-bypass-approvals-and-sandbox")
        {
            return true;
        }
        if let Some(val) = tok.strip_prefix("--approval-level=") {
            if AcpApprovalLevel::parse(val) != Some(AcpApprovalLevel::Ask) {
                return true;
            }
        } else if tok == "--approval-level" {
            if next.and_then(AcpApprovalLevel::parse) != Some(AcpApprovalLevel::Ask) {
                return true;
            }
        }
        if let Some(val) = tok
            .strip_prefix("--permission-mode=")
            .or_else(|| tok.strip_prefix("--approval-mode="))
            .or_else(|| tok.strip_prefix("--ask-for-approval="))
        {
            if matches!(
                val,
                "bypasspermissions" | "bypass" | "yolo" | "auto" | "never" | "full-auto"
            ) {
                return true;
            }
        } else if matches!(
            tok.as_str(),
            "--permission-mode" | "--approval-mode" | "--ask-for-approval" | "-a"
        ) {
            if matches!(
                next,
                Some("bypasspermissions" | "bypass" | "yolo" | "auto" | "never" | "full-auto")
            ) {
                return true;
            }
        }
    }
    false
}

/// True when an agent command carries anything that widens what its CLI does without asking:
/// an accept-all flag (`command_has_accept_all_flag`, Kiro's `--trust-all-tools` included), or
/// `--add-dir`, `--allowedTools`, `--settings`, `--mcp-config`, Kiro's `--trust-tools`, an
/// `--agent` other than Ghostex's own, a `--permission-mode` other than default or plan, a
/// variable set in front of the command, or anything else `agent_command_widens_reach` refuses.
///
/// CDXC:NativeApprovals 2026-11-30 WHY:
/// The security review of PR #880 found the save gates refused only accept-all flags, so an agent's own session token could save `claude --add-dir /` (which a Native chat now honors, acp/claude_add_dirs.rs, and which turns off its cards for reads outside the project), and the other flags that pre-approve tools or load other settings (`--allowedTools`, `--settings <file or JSON>`, `--permission-mode acceptEdits`, `--mcp-config`, `ANTHROPIC_BASE_URL=… claude`), which a Terminal-based chat types as written. The gates that decide who may save an agent's command or pass one to a new session ask this instead; only the user's own devices pass. `command_has_accept_all_flag` keeps its meaning, because it also says how a stored session ran.
/// SEE-ALSO: `guard_create_session_params`, `guard_update_session_params`, server/src/sidebar_hud/mutations.rs, server/src/server/security_gates.rs.
pub fn command_widens_agent_reach(cmd: &str) -> bool {
    agent_command_widens_reach(cmd, &[], AgentCommandUse::SavedRow)
}

/// True when a save by a caller other than the user's own devices would change an icon to or
/// from one that names an agent Ghostex knows. `current` is the icon of the row (or session)
/// before the save and `next` the one it would have after it. Which agent an icon means is read
/// as a start reads it (`agents::agent_icon_family`), so `kiro-cli` and `claude code` are Kiro's
/// and Claude's; and such an icon is kept as it is written, because other parts of Ghostex know
/// only the plain name: `claude` saved as `claude code` is a change.
///
/// CDXC:Security 2026-11-30 WHY:
/// A row's icon is how Ghostex reads which agent a custom row is, and one of the things that say which list its command is held to (`agent_command_widens_reach`). So the icon of an agent's row is the user's to change: with a new icon in the same request, a command of the icon's CLI would be judged as that CLI's row, and with a new icon alone Ghostex would stop adding the CLI's own words to a command that still runs it, or start adding them to another program. It holds for every agent Ghostex knows, not only Claude, Codex, Kiro and OpenClaude: with the icon and then the command changed in two requests, a row of one agent became a row of another, and some of them ask before nothing. Both save gates and the session guards ask this whether or not the command changes. A row that does not exist yet has no icon to change.
/// SEE-ALSO: server/src/sidebar_hud/mutations.rs (the sidebar save), server/src/server/security_gates.rs (a project's agent list), `guard_create_session_params`, `guard_update_session_params`.
pub fn agent_row_icon_change_refused(current: Option<&str>, next: Option<&str>) -> bool {
    fn icon(icon: Option<&str>) -> Option<&str> {
        icon.map(str::trim).filter(|icon| !icon.is_empty())
    }
    let (current, next) = (icon(current), icon(next));
    let names_agent = |icon: Option<&str>| icon.is_some_and(|icon| hint_agent(icon).is_some());
    current != next && (names_agent(current) || names_agent(next))
}

/// The agent Ghostex knows that a row's id or icon names, in any spelling a start reads as that
/// agent (`agents::agent_icon_family`): one of the built-in agents.
pub fn hint_agent(hint: &str) -> Option<String> {
    let family = crate::agents::agent_icon_family(hint)?;
    crate::sidebar_hud::default_sidebar_agent_identity(&family).map(|_| family)
}

/// The agent a command's program is the CLI of: a name in the table a start reads commands with
/// (`agents::agent_of_executable`, the account wrappers `cswap` and `xswap` included), or the
/// first word of a built-in agent's own command (`fx`).
fn program_agent(program: &str) -> Option<&'static str> {
    crate::agents::agent_of_executable(program)
        .or_else(|| crate::sidebar_hud::default_sidebar_agent_of_program(program))
}

/// True when `cmd` may not take the place of `stored`, the command a row or a session has now:
/// a changed command starts with the same program word, and only when that word is an agent's
/// CLI by bare name. A stored command with anything else in front (the user's own script, a
/// path, a variable, `env`, an account wrapper) stays as the user wrote it.
///
/// CDXC:Security 2026-11-30 WHY:
/// A row without an agent's id or icon is read by what its command runs, so its command is what says which agent it is. Held only to "a known CLI", a caller that is not the user's device could turn the user's own script row, or a row of one agent, into a row of another agent, and the agents differ in what they ask before doing. And what the user put in front of a CLI is theirs: a proxy address, the account a row runs on, a pinned binary. So a changed command keeps the stored command's program, on a saved row and on a session, and a stored row or session keeps its command when a request leaves it out (`agent_list_refusal` in server/security_gates.rs refuses, `guard_update_session_params` puts it back): left out in one request, it would count as new in the next.
pub fn agent_command_changes_agent(stored: &str, cmd: &str) -> bool {
    let stored_words: Vec<&str> = stored.trim().split(' ').collect();
    let (stored_at, stored_program) = command_program(&stored_words);
    let plain_cli = !stored_words[stored_at].contains('/')
        && !matches!(stored_program.as_str(), "cswap" | "xswap")
        && program_agent(&stored_program).is_some();
    let words: Vec<&str> = cmd.trim_matches(' ').split(' ').collect();
    // The same program word in the same place: `command claude` is not `claude` (it skips a
    // shell function or alias the user gave that name).
    !plain_cli || command_program(&words) != (stored_at, stored_program)
}

/// Where a command's program stands in its words (after an optional `command`) and its name.
/// Only Windows ignores a program's case and its `.exe` or `.cmd`: elsewhere `CLAUDE` and
/// `claude.exe` are other programs.
fn command_program(words: &[&str]) -> (usize, String) {
    let at = usize::from(words[0] == "command" && words.len() > 1);
    let program = if cfg!(windows) {
        let lower = words[at].to_ascii_lowercase();
        lower
            .trim_end_matches(".exe")
            .trim_end_matches(".cmd")
            .to_string()
    } else {
        words[at].to_string()
    };
    (at, program)
}

/// Where a command named by a caller other than the user's own devices is going.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentCommandUse {
    /// A saved agent row (Settings > Agents, a project's agent list): what every later chat of
    /// that agent starts with.
    SavedRow,
    /// One session's own command, on its create or update.
    Session,
}

/// True when a caller other than the user's own devices may not name this command for an agent:
/// `hints` are the agent's id and icon, which say which agent Ghostex reads the row as whatever
/// its command says.
///
/// CDXC:Security 2026-11-30 WHY:
/// A Terminal-based chat types the command into a shell (bash or zsh, PowerShell on Windows), and Ghostex adds what it needs at the end of the line (the read-only flags of a read-only thread, the deny list for secret folders, a GBot's sandbox profile, Claude's `--settings`). A list of characters a shell treats specially was tried first and kept missing some (a backslash in front of a quote, a quote inside a flag, zsh and PowerShell forms), so the rule is the other way round: from a caller that is not one of the user's own devices, a command is plain words separated by single spaces, each made only of letters, digits and `_ . / = : + % -`. No quotes, no backslash, nothing any of those shells expands, so every shell hands the program exactly the words the checks below read. A list of flags that widen what a CLI does was tried next and could not cover programs Ghostex does not know, so that is the other way round too: the program is the CLI of an agent Ghostex knows, by bare name (`program_agent`; no path, launcher or script stands in for it), it is the CLI of the agent the row's id and icon name, and the words after it are held to that CLI's short list (`claude_flags_allowed`, `codex_words_allowed`, `kiro_words_allowed`, `openclaude_flags_allowed`, `other_cli_words_allowed`): a model, an effort, and for Claude, Codex, Kiro and OpenClaude on a session's own command the conversation to resume. A saved row never names a conversation: every later chat of that agent would open inside it. Any other command is the user's to add or change in Settings > Agents; one that is already saved and sent back unchanged is not asked about (the callers compare first). The user's own devices are never asked.
/// SEE-ALSO: server/src/coordinators/read_only.rs and server/src/agents/launch_plan.rs (what is added to the command).
pub fn agent_command_widens_reach(
    cmd: &str,
    hints: &[Option<&str>],
    usage: AgentCommandUse,
) -> bool {
    let cmd = cmd.trim_matches(' ');
    if cmd.is_empty() {
        return false;
    }
    let words: Vec<&str> = cmd.split(' ').collect();
    // Plain words only. The one quoted form is the model Ghostex itself writes for a 1M-context
    // Claude model, as the value of `--model` (`is_quoted_window_model`).
    let plain = words.iter().enumerate().all(|(index, word)| {
        is_plain_word(word)
            || (index > 0 && words[index - 1] == "--model" && is_quoted_window_model(word))
    });
    if !plain {
        return true;
    }
    if command_has_accept_all_flag(cmd) {
        return true;
    }
    // The program: a bare name, after an optional `command`.
    let (at, program) = command_program(&words);
    if words[at].contains('/') {
        return true;
    }
    let program = program.as_str();
    let Some(agent) = program_agent(program) else {
        return true;
    };
    // A row whose id or icon names an agent runs that agent's CLI: Ghostex goes on reading the
    // row by its id and icon, and adds that agent's own words to whatever the command starts.
    let another_agents_row = hints
        .iter()
        .flatten()
        .filter_map(|hint| hint_agent(hint))
        .any(|named| named != agent);
    if another_agents_row {
        return true;
    }
    // The program and a short list of words, nothing else. Which conversation to open is a
    // session's own matter, never a saved row's.
    let after_program = &words[at + 1..];
    let conversation = usage == AgentCommandUse::Session;
    let allowed = match program {
        "claude" => claude_flags_allowed(after_program, conversation),
        "codex" => codex_words_allowed(after_program, conversation),
        "cswap" => after_account_wrapper(after_program, true)
            .is_some_and(|list| claude_flags_allowed(list, conversation)),
        "xswap" => after_account_wrapper(after_program, false)
            .is_some_and(|list| codex_words_allowed(list, conversation)),
        "kiro-cli" => kiro_words_allowed(after_program, conversation),
        "openclaude" => openclaude_flags_allowed(after_program, conversation),
        _ => other_cli_words_allowed(agent, program, after_program),
    };
    !allowed
}

/// The words after the program of any other agent Ghostex knows: the rest of that agent's own
/// command when `program` starts it (`run` after `rovo`), then only the flags Ghostex
/// itself writes for a model and an effort (agents/session_command.rs), each with one value.
fn other_cli_words_allowed(agent: &str, program: &str, words: &[&str]) -> bool {
    let own_words: Vec<&str> = crate::sidebar_hud::default_sidebar_agent_command(agent)
        .map(|command| command.split(' ').collect::<Vec<_>>())
        .filter(|command| command.first() == Some(&program))
        .map(|command| command[1..].to_vec())
        .unwrap_or_default();
    if words.len() < own_words.len() || words[..own_words.len()] != own_words[..] {
        return false;
    }
    let words = &words[own_words.len()..];
    let mut seen: Vec<&str> = Vec::new();
    let mut at = 0;
    while at < words.len() {
        let (flag, glued) = match words[at].split_once('=') {
            Some((flag, value)) => (flag, Some(value)),
            None => (words[at], None),
        };
        let allowed = match flag {
            "--model" | "-m" => flag_value(glued, words, &mut at).is_some_and(is_model_name),
            "--provider" => flag_value(glued, words, &mut at).is_some_and(|value| {
                !value.is_empty()
                    && !value.starts_with(['-', '.'])
                    && value.bytes().all(|byte| {
                        byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"._-".contains(&byte)
                    })
            }),
            "--effort" | "--thinking" | "--reasoning-effort" | "--reasoning" => {
                flag_value(glued, words, &mut at).is_some_and(|value| {
                    !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_lowercase())
                })
            }
            _ => false,
        };
        if !allowed || seen.contains(&flag) {
            return false;
        }
        seen.push(flag);
        at += 1;
    }
    true
}

/// A word no shell changes: letters, digits and `_ . / = : + % -`. A comma is left out because
/// PowerShell reads `a,b` in an argument as a list and hands a program each item as its own word,
/// and `@` because PowerShell reads `@name` as "spread this variable".
fn is_plain_word(word: &str) -> bool {
    !word.is_empty()
        && word
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_./=:+%-".contains(&byte))
}

/// A model name: letters, digits and `. _ : / -`, not starting with a dash. It is a name,
/// `provider/id` or `name:tag`, for every CLI: never an address or a path.
fn is_model_name(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    let address = ["http:", "https:", "file:", "ftp:", "ws:", "wss:"]
        .iter()
        .any(|scheme| lower.starts_with(scheme));
    !value.is_empty()
        && !value.starts_with(['-', '/', '.'])
        && !value.contains("//")
        && !value.contains("..")
        && !address
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._:/-".contains(&byte))
}

/// A 1M-context Claude model in single quotes, exactly as Ghostex writes it into a command:
/// `'opus[1m]'` (agents/session_command.rs `shell_word`). The brackets are a file name pattern to
/// a shell, so the name is only taken quoted: unquoted, zsh refuses the line when no file matches
/// and bash puts a matching file's name in its place. Between single quotes bash, zsh and
/// PowerShell all hand the program the text as written, and nothing but a model name fits here.
fn is_quoted_window_model(word: &str) -> bool {
    word.strip_prefix('\'')
        .and_then(|rest| rest.strip_suffix("[1m]'"))
        .is_some_and(is_model_name)
}

/// The value of a flag: glued on with `=`, or the next word (which `at` then steps over).
fn flag_value<'a>(glued: Option<&'a str>, words: &[&'a str], at: &mut usize) -> Option<&'a str> {
    if glued.is_some() {
        return glued;
    }
    *at += 1;
    words.get(*at).copied()
}

fn is_conversation_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && !value.starts_with('-')
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

fn is_effort(value: &str) -> bool {
    !value.is_empty() && value.len() <= 16 && value.bytes().all(|byte| byte.is_ascii_alphabetic())
}

/// The words after `claude` that a caller other than the user's own devices may save or pass:
/// a model, an effort, which conversation to resume, and the default or plan permission mode.
/// Anything else is refused: a first prompt, a subcommand (`mcp add`), and every other flag.
///
/// CDXC:Security 2026-11-30 WHY:
/// A list of flags to refuse can never be complete: a Claude or Codex command also takes a first prompt, subcommands that change the user's settings, and flags that load plugins, pick which settings files count, or move the folder the sandbox may write in. A saved row is what every later chat of that agent starts with, at the user's own level, so for a row Ghostex reads as Claude or Codex the rule is turned round: the program, and these flags, which are the ones Ghostex itself sets from the model and effort pickers and on a resume. The user's own devices are not checked and save any command.
fn claude_flags_allowed(words: &[&str], conversation: bool) -> bool {
    let mut at = 0;
    while at < words.len() {
        let word = words[at];
        let (flag, glued) = match word.split_once('=') {
            Some((flag, value)) => (flag, Some(value)),
            None => (word, None),
        };
        let allowed = match flag {
            "--model" => flag_value(glued, words, &mut at)
                .is_some_and(|value| is_model_name(value) || is_quoted_window_model(value)),
            "--effort" => flag_value(glued, words, &mut at).is_some_and(is_effort),
            "--session-id" if conversation => {
                flag_value(glued, words, &mut at).is_some_and(is_conversation_id)
            }
            // With a conversation id, or alone (Claude then offers its list).
            "--resume" | "-r" if conversation => match glued {
                Some(value) => is_conversation_id(value),
                None => {
                    if words.get(at + 1).is_some_and(|next| !next.starts_with('-')) {
                        at += 1;
                        is_conversation_id(words[at])
                    } else {
                        true
                    }
                }
            },
            "--continue" | "-c" | "--fork-session" if conversation => glued.is_none(),
            "--permission-mode" => flag_value(glued, words, &mut at)
                .is_some_and(|value| matches!(value, "default" | "plan")),
            _ => false,
        };
        if !allowed {
            return false;
        }
        at += 1;
    }
    true
}

/// The same for `codex`: `resume` with a conversation id or `--last`, a model, and the effort
/// (`-c model_reasoning_effort=<effort>`, the one config key allowed).
fn codex_words_allowed(words: &[&str], conversation: bool) -> bool {
    let mut at = 0;
    if conversation && words.first() == Some(&"resume") {
        at = 1;
        match words.get(1) {
            Some(&"--last") => at = 2,
            Some(next) if !next.starts_with('-') => {
                if !is_conversation_id(next) {
                    return false;
                }
                at = 2;
            }
            _ => {}
        }
    }
    while at < words.len() {
        let word = words[at];
        let (flag, glued) = match word.split_once('=') {
            Some((flag, value)) if flag.starts_with("--") => (flag, Some(value)),
            _ => (word, None),
        };
        let allowed = match flag {
            "--model" | "-m" => flag_value(glued, words, &mut at).is_some_and(is_model_name),
            "-c" | "--config" if glued.is_none() => {
                at += 1;
                words
                    .get(at)
                    .and_then(|value| value.strip_prefix("model_reasoning_effort="))
                    .is_some_and(is_effort)
            }
            _ => false,
        };
        if !allowed {
            return false;
        }
        at += 1;
    }
    true
}

/// The words after `cswap` or `xswap` when they are `run <account> [--share-history|--no-share-history [--require-session]] --`, from
/// the word after `--` on: the CLI's own words, with no CLI name in front, which is how Ghostex
/// writes an account's command (accounts/launch.rs `command`). `None` for any other shape.
fn after_account_wrapper<'a, 'b>(words: &'a [&'b str], claude: bool) -> Option<&'a [&'b str]> {
    let mut at = 0;
    if words.get(at) != Some(&"run") {
        return None;
    }
    at += 1;
    if !crate::acp::spec::is_valid_account_wrapper_slot(words.get(at)?) {
        return None;
    }
    at += 1;
    if matches!(
        words.get(at),
        Some(&("--share-history" | "--no-share-history"))
    ) {
        at += 1;
    }
    if claude
        && words.get(at - 1) == Some(&"--no-share-history")
        && words.get(at) == Some(&"--require-session")
    {
        at += 1;
    }
    if words.get(at) != Some(&"--") {
        return None;
    }
    Some(&words[at + 1..])
}

/// The words after `kiro-cli`: `chat`, Ghostex's own Kiro agent (`--agent ghostex`, the only
/// agent: a Kiro agent file carries its own trusted tools), a model, and for a session's own
/// command the conversation to resume.
fn kiro_words_allowed(words: &[&str], conversation: bool) -> bool {
    let mut at = usize::from(words.first() == Some(&"chat"));
    while at < words.len() {
        let word = words[at];
        let (flag, glued) = match word.split_once('=') {
            Some((flag, value)) => (flag, Some(value)),
            None => (word, None),
        };
        let allowed = match flag {
            "--agent" => flag_value(glued, words, &mut at) == Some("ghostex"),
            "--model" => flag_value(glued, words, &mut at).is_some_and(is_model_name),
            "--resume" if conversation => glued.is_none(),
            "--resume-id" if conversation => {
                flag_value(glued, words, &mut at).is_some_and(is_conversation_id)
            }
            _ => false,
        };
        if !allowed {
            return false;
        }
        at += 1;
    }
    true
}

/// The words after `openclaude`: Claude's list without the effort and the 1M-context model
/// form, which are Claude Code's own.
fn openclaude_flags_allowed(words: &[&str], conversation: bool) -> bool {
    let no_effort = words
        .iter()
        .all(|word| *word != "--effort" && !word.starts_with("--effort="));
    let no_quoted_model = words.iter().all(|word| !word.contains('\''));
    no_effort && no_quoted_model && claude_flags_allowed(words, conversation)
}

/// What a caller that is not one of the user's own devices is told when its agent command is
/// refused.
pub fn refused_agent_command_message(cmd: &str) -> &'static str {
    if command_has_accept_all_flag(cmd) {
        "An agent can't set an agent command with accept-all flags. Ask the user to add or change this command in Settings > Agents."
    } else {
        "An agent can set an agent command only to the CLI of an agent Ghostex knows (for example `claude`, `codex` or `opencode`), the one its row is for, with a model and an effort and nothing else. Ask the user to add or change this command in Settings > Agents."
    }
}

/// What a caller that is not one of the user's own devices is told when it would change which
/// agent a row or a session is, or remove a row.
pub const AGENT_ROW_USER_ONLY_MESSAGE: &str = "An agent can't change an agent's icon, turn it into another agent, or remove it from the list. Ask the user to do that in Settings > Agents.";
