//! Whether a terminal chat's stored approval card is the request its terminal asks about now.
//!
//! CDXC:Autopilot 2026-11-30 WHY:
//! A terminal chat's approval card is stored from hook events, and Autopilot's Allow is a key typed into the terminal, so it answers whatever dialog the terminal shows, not the card. Approval decisions read the request the agent is waiting on: Autopilot approves a terminal chat's card only while the terminal shows a permission dialog that asks the card's request, judges what the dialog shows as well, and answers that dialog by the notice it read. Declining and leaving a card need no such check.
//! SEE-ALSO: server/src/server/autopilot_answers.rs (`decide_prompt`), server/src/session_chat_claude_permission.rs (what Claude's dialog shows), server/src/session_chat_send/omp_approval_answer.rs (OMP's own check, at the answer).

use crate::session_chat_interactive::{
    normalize_session_chat_tool_name, SessionChatInteractivePrompt,
};
use crate::session_chat_notice::SessionChatTerminalNotice;

/// What the terminal's permission dialog asks, as Autopilot judges it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ShownRequest {
    /// The tool, in the words Autopilot's rules use (`bash`, `write`; empty for a command panel
    /// that names no tool, which the rules read as a shell command).
    pub tool: &'static str,
    /// The command as the dialog shows it, each screen line on its own line; a file's path.
    pub text: String,
}

/// The request the permission dialog `notice` shows, when it is the stored card's (`tool`,
/// `summary`): the same tool, and the same command (spacing and line breaks aside) or file.
/// `None` when no dialog shows, it shows only part of its request, or it shows another one.
pub(super) fn shown_card_request(
    notice: Option<&SessionChatTerminalNotice>,
    tool: &str,
    summary: Option<&str>,
    folder: Option<&str>,
) -> Option<ShownRequest> {
    let shown = readable_request(notice?)?;
    let summary = summary.filter(|summary| !summary.trim().is_empty())?;
    let card_tool = normalize_session_chat_tool_name(tool);
    // A file's path as the prompt shows it: relative to the chat's folder, or whole.
    let same_file = |path: &str| {
        let path = path.trim();
        if path.is_empty() || path.contains('\n') {
            return false;
        }
        let shown = match (path.starts_with('/'), folder) {
            (true, _) => std::path::PathBuf::from(path),
            (false, Some(folder)) => std::path::Path::new(folder).join(path),
            (false, None) => return false,
        };
        std::path::Path::new(summary) == shown
    };
    let same = match shown.tool {
        "bash" => card_tool == "bash" && same_command(summary, &shown.text),
        "write" => card_tool == "write" && same_file(&shown.text),
        "edit" => matches!(card_tool.as_str(), "edit" | "multiedit") && same_file(&shown.text),
        _ => same_command(summary, &shown.text),
    };
    same.then_some(shown)
}

/// Whether the dialog that asks `shown` certainly asks something else than the stored approval
/// `card`: an agent that makes two requests at once shows the first, and its hooks store the last.
pub(crate) fn asks_another(shown: &ShownRequest, card: &SessionChatInteractivePrompt) -> bool {
    let SessionChatInteractivePrompt::Approval {
        tool,
        summary,
        summary_cut_at,
        ..
    } = card
    else {
        return false;
    };
    let summary = summary.as_deref().filter(|_| summary_cut_at.is_none());
    asks_other_than(shown, tool, summary)
}

/// The same for an approval of `tool` for `summary`, unless that was cut.
pub(crate) fn asks_other_than(shown: &ShownRequest, tool: &str, summary: Option<&str>) -> bool {
    let card_tool = normalize_session_chat_tool_name(tool);
    let same_tool = match shown.tool {
        "" => {
            return card_tool == "bash" && summary.is_some_and(|it| !may_be_same(it, &shown.text))
        }
        // Claude can show a `sed` that edits a file as that file's edit.
        "edit"
            if card_tool == "bash"
                && summary.is_none_or(|it| {
                    it.split(|c: char| !c.is_alphanumeric())
                        .any(|word| word == "sed")
                }) =>
        {
            return false
        }
        "edit" => card_tool.contains("edit"),
        tool => card_tool == tool,
    };
    !same_tool
        || summary.is_some_and(|summary| match shown.tool {
            "bash" => !same_command(summary, &shown.text),
            // The dialog's path can be relative to a folder that is not known here (`../../a/b.md`).
            _ => file_name(summary) != file_name(&shown.text),
        })
}

impl ShownRequest {
    /// Whether another reading of a dialog shows this very request.
    pub(crate) fn asks_the_same(&self, other: &ShownRequest) -> bool {
        self.tool == other.tool && same_command(&self.text, &other.text)
    }
}

fn file_name(path: &str) -> Option<&std::ffi::OsStr> {
    std::path::Path::new(path.trim()).file_name()
}

/// The request the permission dialog `notice` shows, when all of it can be read off the screen.
pub(crate) fn readable_request(notice: &SessionChatTerminalNotice) -> Option<ShownRequest> {
    if notice.kind != "permissionPrompt" || notice.approval_text_was_cut() {
        return None;
    }
    match &notice.permission_request {
        // Claude Code's panel: its first line names the tool (measured on 2.1.332: "Bash command",
        // "Create file", "Edit file"); any other panel waits.
        Some(request) => {
            // What may not be all the prompt asks is never read as the card's: a line of rule
            // characters could pass for the panel's own border, a line that fills the panel may go
            // on mid-word, and a `│` (left in a line, or cut at as a side panel the panel's rules
            // do not stop at) may hide the rest of a line.
            if request.content.as_deref().is_some_and(has_rule_line)
                || request.content_fills_a_line
                || request.side_panel_unproven
                || request
                    .content
                    .as_deref()
                    .is_some_and(|content| content.contains('\u{2502}'))
            {
                return None;
            }
            match request
                .source
                .split(" \u{b7} ")
                .next()
                .unwrap_or_default()
                .trim()
            {
                "Bash command" => Some(ShownRequest {
                    tool: "bash",
                    text: request.content.clone()?,
                }),
                "Create file" => Some(ShownRequest {
                    tool: "write",
                    text: request.subject.as_deref()?.trim().to_string(),
                }),
                "Edit file" => Some(ShownRequest {
                    tool: "edit",
                    text: request.subject.as_deref()?.trim().to_string(),
                }),
                _ => None,
            }
        }
        // Another agent's command panel names no tool: the command it shows is judged as one.
        None => {
            let command = notice.approval_command.clone()?;
            (!has_rule_line(&command)).then_some(ShownRequest {
                tool: "",
                text: command,
            })
        }
    }
}

/// Whether a line of `text` is made only of the box-drawing characters panels draw rules with.
fn has_rule_line(text: &str) -> bool {
    text.lines().any(|line| {
        let line = line.trim();
        !line.is_empty() && line.chars().all(|c| ('\u{2500}'..='\u{257f}').contains(&c))
    })
}

/// Whether two texts can be the same command, when one was read off a box that breaks words at its
/// edge and holds other lines too.
fn may_be_same(card: &str, shown: &str) -> bool {
    let letters = |text: &str| text.split_whitespace().collect::<String>();
    let (card, shown) = (letters(card), letters(shown));
    card.contains(&shown) || shown.contains(&card)
}

/// The same command, apart from how the terminal wrapped and spaced it.
fn same_command(card: &str, shown: &str) -> bool {
    let words = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    let card = words(card);
    !card.is_empty() && card == words(shown)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_certain_difference_counts_as_another_request() {
        let other = |tool: &'static str, shown: &str, card: &str| {
            let shown = ShownRequest {
                tool,
                text: shown.into(),
            };
            asks_other_than(&shown, "Bash", Some(card))
        };
        // A box that names no tool, breaks a word at its edge and holds a line of its own.
        assert!(!other(
            "",
            "cat /home/abc/d\nef.txt\nReads a file",
            "cat /home/abc/def.txt"
        ));
        assert!(other("", "rm -rf dist", "npm test"));
        // Claude's way to show a `sed` that edits.
        assert!(!other("edit", "a.txt", "sed -i s/a/b/ a.txt"));
        assert!(other("edit", "a.txt", "rm used.txt"));
        assert!(other("bash", "rm -rf dist", "npm test"));
    }
}
