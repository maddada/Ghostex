//! How a side chat starts: its marker on the session row, its title, and the agent command
//! without accept-all.

use ghostex_gx_chat_core::composer::side_chat::SideChatParentRole;
use serde_json::{json, Value};

/// The runtime setting that makes a session a side chat, holding its main session's id.
pub(crate) const PARENT_KEY: &str = "sideChatParentSessionId";

/// A side chat's own name, its first question. The forked agent reports its main session's name
/// (Claude's fork copies it), so the name a side chat shows is kept apart from the agent's.
const TITLE_KEY: &str = "sideChatTitle";

/// The name a side chat shows: its question, when the session is a side chat that has one.
pub(crate) fn side_chat_title(session: &Value) -> Option<String> {
    parent_of(session)?;
    session
        .pointer(&format!("/runtimeSettings/{TITLE_KEY}"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

/// The main session a session is a side chat of.
pub(crate) fn parent_of(session: &Value) -> Option<String> {
    session
        .pointer(&format!("/runtimeSettings/{PARENT_KEY}"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

/// What a side chat's main session is: a coordinator, a coordinator's thread, or neither. The
/// side chat's note says it is not that role (CDXC:SideChats 2026-12-13 in
/// packages/gx-chat-core/src/composer/side_chat.rs).
pub(crate) fn parent_role(
    db: &rusqlite::Connection,
    project_id: &str,
    parent_session_id: &str,
) -> SideChatParentRole {
    if matches!(
        crate::coordinators::read_coordinator(db, project_id, parent_session_id),
        Ok(Some(_))
    ) {
        SideChatParentRole::Coordinator
    } else if matches!(
        crate::coordinators::read_thread(db, project_id, parent_session_id),
        Ok(Some(_))
    ) {
        SideChatParentRole::Thread
    } else {
        SideChatParentRole::Plain
    }
}

/// A side chat's name: its first question, cut to fit a tab.
pub(crate) fn title_for(question: &str) -> String {
    let line = question
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("Side chat");
    let mut title: String = line.chars().take(60).collect();
    if line.chars().count() > 60 {
        title.push('…');
    }
    title
}

/// Marks fork params as a side chat of `parent_session_id`: its own title, which no fork rename or
/// first-prompt title replaces, and the parent link the session lists and the pill read.
pub(crate) fn mark_fork_params(params: &mut Value, parent_session_id: &str, question: &str) {
    params["title"] = json!(title_for(question));
    if let Some(runtime) = params
        .get_mut("runtimeSettings")
        .and_then(Value::as_object_mut)
    {
        runtime.insert(PARENT_KEY.to_string(), json!(parent_session_id));
        runtime.insert(TITLE_KEY.to_string(), json!(title_for(question)));
        runtime.insert("forkFirstPromptAutoTitlePending".to_string(), json!(false));
        runtime.insert(
            "gxserverForkInitialRenameStatus".to_string(),
            json!("applied"),
        );
        runtime.insert("titleSource".to_string(), json!("user"));
    }
    if let Some(launch) = params
        .get_mut("launchSettings")
        .and_then(Value::as_object_mut)
    {
        launch.insert(PARENT_KEY.to_string(), json!(parent_session_id));
    }
}

/// Flags that make an agent act without asking, by agent: ones that stand alone, and ones that take
/// a value.
fn auto_approve_flags(agent_id: &str) -> (&'static [&'static str], &'static [&'static str]) {
    match agent_id {
        "claude" | "openclaude" => (
            &[
                "--dangerously-skip-permissions",
                "--allow-dangerously-skip-permissions",
            ],
            &["--permission-mode"],
        ),
        "codex" => (
            &[
                "--yolo",
                "--full-auto",
                "--dangerously-bypass-approvals-and-sandbox",
            ],
            &["-a", "--ask-for-approval", "-s", "--sandbox"],
        ),
        "grok" => (&["--always-approve"], &["--permission-mode"]),
        "copilot" => (&["--allow-all", "--allow-all-tools", "--yolo"], &[]),
        _ => (&[], &[]),
    }
}

/// CDXC:SideChats 2026-12-14 DECISION:
/// User (Q1504, "Same as the main chat"): a side chat runs with its main session's permissions, never more. It starts from the main session's own fork command and approval level, and when it wakes it keeps the permission flags it started with (`starting_permissions_command`), whatever the computer's or agent's setting says by then. Supersedes the 2026-11-02 rule that every side chat started in ask-before-edits, which made a coordinator's side chat ask about `git log` while the coordinator itself did not.
/// `command` (a side chat's wake command) with the permission flags of `start_command` (the
/// command it started with) in place of its own, so it never wakes with more than it started with.
pub(crate) fn starting_permissions_command(
    command: &str,
    start_command: &str,
    agent_id: &str,
) -> String {
    let (mut output, _) = split_auto_approve(command, agent_id);
    let (_, flags) = split_auto_approve(start_command, agent_id);
    for flag in flags {
        output.push(' ');
        output.push_str(flag);
    }
    output
}

/// `command` without the flags that make `agent_id` act without asking (`auto_approve_flags`),
/// the rest kept exactly as written. A read-only coordinator thread
/// (`coordinators::read_only_thread_command`) adds its own mode after it too.
pub(crate) fn without_auto_approve(command: &str, agent_id: &str) -> String {
    split_auto_approve(command, agent_id).0
}

/// `command` without its permission flags, and those flags (with their values) as written.
fn split_auto_approve<'a>(command: &'a str, agent_id: &str) -> (String, Vec<&'a str>) {
    let (single, paired) = auto_approve_flags(agent_id);
    // Words with their byte ranges, so what is kept stays exactly as written (quoted paths with
    // spaces included).
    let mut words = Vec::new();
    let mut word_start = None;
    for (index, character) in command.char_indices() {
        match (character.is_whitespace(), word_start) {
            (true, Some(start)) => {
                words.push((start, index));
                word_start = None;
            }
            (false, None) => word_start = Some(index),
            _ => {}
        }
    }
    if let Some(start) = word_start {
        words.push((start, command.len()));
    }
    let mut dropped = vec![false; words.len()];
    let mut index = 0;
    while index < words.len() {
        let word = &command[words[index].0..words[index].1];
        let inline_value = |flag: &&str| {
            word.strip_prefix(*flag)
                .is_some_and(|rest| rest.starts_with('='))
        };
        if single.contains(&word) || single.iter().chain(paired).any(inline_value) {
            dropped[index] = true;
        } else if paired.contains(&word)
            // A side fork starts from its parent's resolved terminal command.
            || (agent_id == "codex" && word == "-c"
                && words.get(index + 1).is_some_and(|&(start, end)| {
                    command[start..end].trim_matches('\'') == crate::connectors::CODEX_GBOT_CONNECTOR_APPROVAL
                }))
        {
            dropped[index] = true;
            if index + 1 < words.len() {
                dropped[index + 1] = true;
                index += 1;
            }
        }
        index += 1;
    }
    let mut output = String::with_capacity(command.len() + 40);
    let mut flags = Vec::new();
    let mut cursor = 0;
    for ((start, end), drop) in words.iter().zip(&dropped) {
        if *drop {
            output.push_str(command[cursor..*start].trim_end());
            cursor = *end;
            flags.push(&command[*start..*end]);
        }
    }
    output.push_str(&command[cursor..]);
    (output.trim().to_string(), flags)
}

#[cfg(test)]
mod tests {
    use super::starting_permissions_command;

    #[test]
    fn a_side_chat_wakes_with_the_permissions_it_started_with() {
        // Started from a main session in Bypass: wakes in Bypass even if the setting now says ask.
        assert_eq!(
            starting_permissions_command(
                "claude --resume abc --permission-mode default",
                "claude --resume main --fork-session --dangerously-skip-permissions",
                "claude",
            ),
            "claude --resume abc --dangerously-skip-permissions"
        );
        // Started from a main session that asks: never wakes with more, whatever the setting.
        assert_eq!(
            starting_permissions_command(
                "codex resume abc --yolo",
                "codex fork main -s workspace-write -a on-request",
                "codex",
            ),
            "codex resume abc -s workspace-write -a on-request"
        );
        assert_eq!(
            starting_permissions_command(
                "claude --resume abc --permission-mode auto",
                "claude --resume main --fork-session",
                "claude",
            ),
            "claude --resume abc"
        );
    }
}
