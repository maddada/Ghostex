//! The card that asks before a tool call reaches another agent or changes something, drawn with
//! the connector tools' approval card (connectors/agent/cards.rs).

use crate::agents::quote_shell_arg;
use crate::connectors::CardLook;

use super::argv::Command;
use super::decide::Ask;

/// The question's name is not a connector card's, so Autopilot reads the command on it as a
/// command (server/autopilot_answers.rs).
pub(super) const CARD: CardLook = CardLook {
    tool_name: "ghostex_command_approval",
    always_label: "Always allow in this project",
};

/// How much of a command, its message included, a card shows.
const CARD_COMMAND_LIMIT: usize = 4_000;

/// The command as a shell would take it, with what it reads on standard input under it.
pub(super) fn command_line(command: &Command) -> String {
    let line = std::iter::once("ghostex".to_string())
        .chain(command.args.iter().map(|arg| {
            let plain = !arg.is_empty()
                && arg
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "-_./:=,@+".contains(c));
            if plain {
                arg.clone()
            } else {
                quote_shell_arg(arg)
            }
        }))
        .collect::<Vec<_>>()
        .join(" ");
    match &command.stdin {
        Some(text) => format!("{line}\n\n{text}"),
        None => line,
    }
}

fn shown(command: &Command) -> String {
    let full = command_line(command);
    let count = full.chars().count();
    if count <= CARD_COMMAND_LIMIT {
        return full;
    }
    let kept: String = full.chars().take(CARD_COMMAND_LIMIT).collect();
    format!(
        "{kept}…\n(Cut: {} more characters aren't shown. Deny unless you expected this much.)",
        count - CARD_COMMAND_LIMIT
    )
}

/// The card's short title: what it asks for, as a sentence of its own.
pub(super) fn title(ask: &Ask) -> String {
    let mut letters = ask.asks.chars();
    letters
        .next()
        .map(|first| first.to_uppercase().chain(letters).collect())
        .unwrap_or_default()
}

/// The card's text: the question and what Always allow covers, a blank line, then the command.
pub(super) fn question(ask: &Ask, command: &Command) -> String {
    format!(
        "Allow this agent to {}? {}\n\n{}",
        ask.asks,
        ask.covers,
        shown(command)
    )
}

/// The command a card's question asks about, when `tool_name` says it is one of these cards.
pub(crate) fn command_on_card<'a>(tool_name: Option<&str>, question: &'a str) -> Option<&'a str> {
    (tool_name == Some(CARD.tool_name)).then(|| {
        question
            .split_once("\n\n")
            .map_or(question, |(_, rest)| rest)
    })
}
