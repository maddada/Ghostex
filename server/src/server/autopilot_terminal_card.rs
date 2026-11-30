//! Whether a terminal chat's stored approval card is the request its terminal asks about now.
//!
//! CDXC:Autopilot 2026-11-30 WHY:
//! A terminal chat's approval card is stored from hook events, and Autopilot's Allow is a key typed into the terminal, so it answers whatever dialog the terminal shows, not the card. Approval decisions read the request the agent is waiting on: Autopilot approves a terminal chat's card only while the terminal shows a permission dialog that asks the card's request, judges what the dialog shows as well, and answers that dialog by the notice it read. Declining and leaving a card need no such check.
//! SEE-ALSO: server/src/server/autopilot_answers.rs (`decide_prompt`), server/src/session_chat_claude_permission.rs (what Claude's dialog shows), server/src/session_chat_send/omp_approval_answer.rs (OMP's own check, at the answer).

use crate::session_chat_interactive::normalize_session_chat_tool_name;
use crate::session_chat_notice::SessionChatTerminalNotice;

/// What the terminal's permission dialog asks, as Autopilot judges it.
pub(super) struct ShownRequest {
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
) -> Option<ShownRequest> {
    let notice = notice.filter(|notice| notice.kind == "permissionPrompt")?;
    let summary = summary.filter(|summary| !summary.trim().is_empty())?;
    if notice.approval_text_was_cut() {
        return None;
    }
    let card_tool = normalize_session_chat_tool_name(tool);
    match &notice.permission_request {
        // Claude Code's panel: its first line names the tool (measured: "Bash command",
        // "Create file"); any other panel waits.
        Some(request) => match request
            .source
            .split(" · ")
            .next()
            .unwrap_or_default()
            .trim()
        {
            "Bash command" => {
                let content = request.content.clone()?;
                (card_tool == "bash" && same_command(summary, &content)).then_some(ShownRequest {
                    tool: "bash",
                    text: content,
                })
            }
            "Create file" => {
                let path = request.subject.clone()?;
                let path = path.trim();
                (card_tool == "write"
                    && (summary == path || summary.ends_with(&format!("/{path}"))))
                .then(|| ShownRequest {
                    tool: "write",
                    text: path.to_string(),
                })
            }
            _ => None,
        },
        // Another agent's command panel names no tool: the command it shows is judged as one.
        None => {
            let command = notice.approval_command.clone()?;
            same_command(summary, &command).then_some(ShownRequest {
                tool: "",
                text: command,
            })
        }
    }
}

/// The same command, apart from how the terminal wrapped and spaced it.
fn same_command(card: &str, shown: &str) -> bool {
    let words = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    let card = words(card);
    !card.is_empty() && card == words(shown)
}
