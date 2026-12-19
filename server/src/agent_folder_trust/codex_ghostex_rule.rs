//! The Codex rule that lets Codex run Ghostex's own `ghostex` command outside its sandbox.
//!
//! CDXC:AgentSandbox 2026-11-18 WHY:
//! GitHub #655: in Codex's `workspace-write` sandbox (its default in a trusted folder) every
//! `ghostex` command that needs gxserver failed with "Could not connect to local gxserver at
//! http://127.0.0.1:<port>": the sandbox cuts all network access, the loopback port included, and
//! Codex reported the failure instead of asking to run it outside. So a Codex session could not
//! run `ghostex agents send`, `needs-you add` or `secret request`, which Ghostex's own instructions
//! tell it to. Measured with Codex 0.169.0 on macOS: turning the sandbox's network on, or Codex's
//! experimental network proxy with local binding allowed, also gets through, but both reach every
//! command Codex runs (all of the internet, or every local port), and a gxserver Unix socket would
//! need a socket gxserver does not have plus Codex's proxy feature. A Codex rule
//! `prefix_rule(pattern=["ghostex"], decision="allow")`, the same line Codex itself saves when the
//! user answers "always allow" for a command, runs only `ghostex` outside the sandbox and without
//! asking, while every other command stays sandboxed with its network off (checked: `ghostex agents
//! whoami` answered, `curl https://example.com` still could not resolve). Codex reads rules only
//! from the `rules` folder of its config folders, never from a `-c` launch flag, so the rule is a
//! file of its own in each Codex home, written before a Codex session starts, as the folder-trust
//! entries are. A rule of the user's own for `ghostex` with "prompt" or "forbidden" still wins,
//! since Codex keeps the strictest match.
//!
//! CDXC:AgentSandbox 2026-12-19 DECISION:
//! User (Q1994, Q1997, Q1998, Q1999): Native chats use Ghostex's tools (ghostex_tools/), Terminal-based chats keep the `ghostex` command, and for Codex in a terminal the rule is a short list of exact commands instead of `["ghostex"]`: Codex asks before any other one, as it does for every command. No rule for Skip permissions, where Codex has no sandbox to leave: only a launch that keeps the sandbox writes it. The file is shared by every chat on a Codex home, so a Skip permissions launch leaves one that is already there alone.
//! CDXC:AgentSandbox 2026-12-19 WHY:
//! A rule covers every word and flag after its prefix, so a command belongs in `RULE_COMMANDS` only when each of its flags is fine without a question. The list is what Ghostex's own notes tell an agent to run by itself, plus what a coordinator's thread reads to follow on from others (`read-session-chat`, `item list` and `item show`: they print and change nothing), kept as short as it can be (`visual check` is not on it: `ghostex show` runs that check). A `"prompt"` entry is no way to make the others ask: Codex refuses such a command outright in a chat that never asks, Skip permissions included.
//! SEE-ALSO: server/src/ghostex_cli/codex_shell.rs (what a command outside the list tells Codex),
//! server/src/agent_hooks/ancestor_session.rs (a `ghostex` command finds its session when Codex
//! passes no GHOSTEX_* variable), server/src/agent_folder_trust/stores.rs (`codex_config_files`,
//! the same Codex homes).

use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use super::files::{env_folder_or, write_atomically};

const RULE_FILE_NAME: &str = "ghostex.rules";

/// The commands Codex runs outside its sandbox without asking: the words after `ghostex`, each
/// with its alternatives. They act for the chat that runs them, or only read.
const RULE_COMMANDS: &[&[&[&str]]] = &[
    &[&["show"]],
    &[&["needs-you"], &["add", "status", "list", "done", "drop"]],
    &[&["secret"], &["request"]],
    &[
        &["work", "coordinator"],
        &["item"],
        &["now", "step", "ask", "wait", "done", "list", "show"],
    ],
    &[&["coordinator"], &["note", "rename-self"]],
    &[&["read-session-chat"]],
];

/// Whether the rule lets Codex run `ghostex <words>` outside its sandbox without asking.
pub(crate) fn codex_rule_covers(words: &[String]) -> bool {
    RULE_COMMANDS.iter().any(|command| {
        words.len() >= command.len()
            && command
                .iter()
                .zip(words)
                .all(|(allowed, word)| allowed.contains(&word.as_str()))
    })
}

/// The last line holds the fingerprint of the lines before it, so a later Ghostex tells a text it
/// wrote itself, however old, from one the user changed.
const FINGERPRINT_LINE: &str = "# Fingerprint: ";

/// The text Ghostex wrote from 11.10 on, before the short list: the only one without a fingerprint.
const FIRST_TEXT_SHA256: &str = "49d262ca92b03fac507d53600f3227576599653cceba35c6e820a752a74caedd";

fn sha256(text: &str) -> String {
    hex::encode(Sha256::digest(text.as_bytes()))
}

fn rule_text() -> String {
    let mut text = String::from(
        "# Written by Ghostex. Codex runs the `ghostex` commands below outside its sandbox without\n\
         # asking, so they can reach the Ghostex app on this computer. Any other `ghostex` command\n\
         # is treated like every command: Codex asks before it runs one outside the sandbox.\n\
         # Ghostex leaves this file alone once you change it. Delete it to get Ghostex's list back.\n",
    );
    for command in RULE_COMMANDS {
        let words: String = command
            .iter()
            .map(|allowed| match allowed {
                [word] => format!(", \"{word}\""),
                several => format!(", [\"{}\"]", several.join("\", \"")),
            })
            .collect();
        text.push_str(&format!(
            "prefix_rule(\n    pattern = [\"ghostex\"{words}],\n    decision = \"allow\",\n    justification = \"Ghostex's own command, which talks to the Ghostex app on this computer\",\n)\n"
        ));
    }
    let fingerprint = sha256(&text);
    format!("{text}{FINGERPRINT_LINE}{fingerprint}\n")
}

/// Whether Ghostex wrote `text` and nobody changed it since.
fn written_by_ghostex(text: &str) -> bool {
    let text = text.replace("\r\n", "\n");
    if sha256(&text) == FIRST_TEXT_SHA256 {
        return true;
    }
    text.rsplit_once(FINGERPRINT_LINE)
        .is_some_and(|(rest, fingerprint)| fingerprint.trim() == sha256(rest))
}

/// `text` without its comments and spaces, with one kind of quotes.
fn bare_rules(text: &str) -> String {
    let mut bare = String::new();
    for line in text.lines() {
        let mut quote = None;
        for letter in line.chars() {
            match (quote, letter) {
                (None, '#') => break,
                (None, '"' | '\'') => quote = Some(letter),
                (Some(open), _) if open == letter => quote = None,
                _ => {}
            }
            if !letter.is_whitespace() {
                bare.push(if letter == '\'' { '"' } else { letter });
            }
        }
    }
    bare
}

/// Whether the rules in `text` let Codex run every `ghostex` command without asking: one allows
/// the bare word, and none asks or refuses for a `ghostex` command (Codex keeps the strictest).
fn allows_every_command(text: &str) -> bool {
    let bare = bare_rules(text);
    let mut allowed = false;
    for rule in bare.split("prefix_rule(").skip(1) {
        let Some((_, pattern)) = rule.split_once("pattern=[") else {
            continue;
        };
        // The first word: `"ghostex"`, or several to choose from, `["ghostex","gx"]`.
        let (first, rest) = match pattern.strip_prefix('[') {
            Some(several) => several.split_once(']'),
            None => pattern
                .split_once([',', ']'])
                .map(|(word, _)| (word, &pattern[word.len()..])),
        }
        .unwrap_or_default();
        if !first.split(',').any(|word| word == "\"ghostex\"") {
            continue;
        }
        if rule.contains("decision=\"prompt\"") || rule.contains("decision=\"forbidden\"") {
            return false;
        }
        allowed |= rest.starts_with(']') || rest.starts_with(",]");
    }
    allowed
}

/// The folders that hold a Codex home per saved account and per profile.
fn account_roots(home: &Path) -> [PathBuf; 2] {
    [
        crate::accounts::launch::xswap_root(home).join("accounts"),
        home.join(".codex-profiles"),
    ]
}

/// Every Codex home: `CODEX_HOME` (else `~/.codex`), each xswap account and each
/// `~/.codex-profiles` profile that has a `config.toml`.
fn codex_homes(home: &Path) -> Vec<PathBuf> {
    let mut homes = vec![env_folder_or(
        "CODEX_HOME",
        ghostex_paths::agent_homes::codex_default_home(home),
    )];
    for root in account_roots(home) {
        let Ok(entries) = std::fs::read_dir(&root) else {
            continue;
        };
        homes.extend(
            entries
                .filter_map(Result::ok)
                .map(|entry| entry.path())
                .filter(|path| path.join("config.toml").is_file()),
        );
    }
    let mut seen = Vec::new();
    homes.retain(|path| {
        if !path.is_dir() {
            return false;
        }
        let identity = std::fs::canonicalize(path).unwrap_or_else(|_| path.clone());
        if seen.contains(&identity) {
            return false;
        }
        seen.push(identity);
        true
    });
    homes
}

fn rule_file(codex_home: &Path) -> PathBuf {
    codex_home.join("rules").join(RULE_FILE_NAME)
}

/// Writes the rule into `codex_home`'s `rules` folder, over an older text of Ghostex's own. A file
/// the user changed is left as it is (codex_ghostex_rule_update.rs tells them).
fn write_rule(codex_home: &Path) -> std::io::Result<()> {
    let path = rule_file(codex_home);
    let text = rule_text();
    match std::fs::read_to_string(&path) {
        Ok(current) if current == text || !written_by_ghostex(&current) => return Ok(()),
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    write_atomically(&path, &text)
}

/// A rule file the user changed that still lets Codex run every `ghostex` command without asking.
pub(super) struct ChangedRule {
    pub(super) path: PathBuf,
    pub(super) fingerprint: String,
}

/// Brings the rule files that are there already up to date, in every Codex home: an older text of
/// Ghostex's own becomes today's. Answers the ones the user changed that allow every command.
/// Never makes a file: a Codex home that only ever ran at Skip permissions stays without one.
pub(super) fn update_rule_files(home: &Path) -> Vec<ChangedRule> {
    let mut changed = Vec::new();
    let mut homes = codex_homes(home);
    homes.push(ghostex_paths::agent_homes::codex_default_home(home));
    for root in account_roots(home) {
        let Ok(entries) = std::fs::read_dir(&root) else {
            continue;
        };
        homes.extend(entries.filter_map(Result::ok).map(|entry| entry.path()));
    }
    let mut seen = Vec::new();
    for codex_home in homes {
        let path = rule_file(&codex_home);
        let (Ok(text), Ok(identity)) =
            (std::fs::read_to_string(&path), std::fs::canonicalize(&path))
        else {
            continue;
        };
        if seen.contains(&identity) {
            continue;
        }
        seen.push(identity);
        if written_by_ghostex(&text) {
            if let Err(error) = write_rule(&codex_home) {
                eprintln!(
                    "Could not update the Ghostex rule for Codex in {}: {error}",
                    codex_home.display()
                );
            }
        } else if allows_every_command(&text) {
            changed.push(ChangedRule {
                fingerprint: sha256(&text),
                path,
            });
        }
    }
    changed
}

/// Whether a launch or resume command starts Codex at Skip permissions, outside its sandbox: a
/// Native host's approval level, or the bypass flag of a Terminal-based command.
pub(crate) fn codex_launches_at_full_access(command: &str) -> bool {
    if crate::acp::acp_family_from_launch_command(command).is_some() {
        return crate::acp::acp_approval_level_from_launch_command(command)
            == Some(crate::acp::AcpApprovalLevel::FullAccess);
    }
    crate::acp::spec::owner_command_requests_full_access("codex", Some(command))
}

/// Run right before a Codex session's command reaches its terminal, unless it starts at Skip
/// permissions (`full_access`). A box session's Codex keeps its config inside the box, so it is
/// left alone.
pub(crate) fn allow_ghostex_in_codex_before_launch(session: &serde_json::Value, full_access: bool) {
    if cfg!(test) || full_access || session.pointer("/runtimeSettings/agentbox").is_some() {
        return;
    }
    if crate::session_chat_composer::session_chat_composer_agent_id(session).as_deref()
        != Some("codex")
    {
        return;
    }
    for codex_home in codex_homes(&crate::resume_lookup::home_dir()) {
        if let Err(error) = write_rule(&codex_home) {
            eprintln!(
                "Could not write the Ghostex rule for Codex in {}: {error}",
                codex_home.display()
            );
        }
    }
}
