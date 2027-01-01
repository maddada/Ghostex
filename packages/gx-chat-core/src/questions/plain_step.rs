//! A command that waits for the user, as its card shows it: what it does in plain words, what it
//! touches, the agent's note and the command folded under them. gxserver makes the words
//! (`PlainStep`, packages/gx-protocol/src/plain_step.rs, with the user's DECISION); a card without
//! them keeps the agent's title and the command's first lines.
//! SEE-ALSO: apps/desktop/src/app/native_chat/plain_step.rs,
//! apps/mobile/app/src/chat/native/cards/PlainStep.tsx.

use ghostex_gx_protocol::plain_step::{display_lines, PlainStep};
use serde::Deserialize as _;
use serde_json::{json, Value};

use super::approval_text::{inspect, inspect_cut, inspect_prose, plain_visible, ServerCut};

/// The words gxserver sent, when they say anything.
pub fn read(value: &Value) -> Option<PlainStep> {
    PlainStep::deserialize(value)
        .ok()
        .filter(|step| !step.question.is_empty() || !step.note.is_empty())
}

/// The plain words of a relayed or open approval card (`{prompt, notice}`).
pub(crate) fn of_card(card: &Value) -> Option<PlainStep> {
    read(&card["prompt"]["plain"])
}

/// The card's title, or `None` when the agent's own title stays.
pub(crate) fn title(step: &PlainStep) -> Option<String> {
    (!step.question.is_empty()).then(|| plain_visible(&step.question))
}

/// What it asks on one line, for a list: "Delete a folder outside the project? ~/.cache/x".
pub(crate) fn line(step: &PlainStep) -> Option<String> {
    let title = title(step)?;
    Some(
        format!("{title} {}", plain_visible(&step.targets.join(", ")))
            .trim_end()
            .to_string(),
    )
}

/// The block under the title: `null` without words. `folds` says the command belongs in it; a card
/// whose words are only the agent's note draws its command as before, under the note.
pub fn block(step: &PlainStep, command: &str, cuts: &[ServerCut], cut: &str) -> Value {
    let note = (!step.note.trim().is_empty()).then(|| {
        inspect_prose(&format!(
            "The agent's own note: \u{201c}{}\u{201d}",
            step.note
        ))
    });
    let folds = !step.question.is_empty() && !command.trim().is_empty();
    // A command gxserver cut has its own line breaks where its cuts are counted from.
    let lines: Vec<String> = if cuts.is_empty() {
        display_lines(command)
    } else {
        command.split('\n').map(str::to_string).collect()
    };
    let label = match lines.len() {
        1 => "Show the command".to_string(),
        count => format!("Show the command \u{b7} {count} lines"),
    };
    json!({
        "targets": (step.targets.iter()).map(|target| inspect(target, false)).collect::<Vec<_>>(),
        "why": step.why,
        "note": note,
        "folds": folds,
        "open": !step.named,
        // Copy gives this, never the lines drawn.
        "command": if folds { command } else { "" },
        "commandDisplay": folds.then(|| inspect_cut(&lines.join("\n"), false, cuts)),
        "marked": step.marked,
        "showLabel": label,
        "hideLabel": "Hide the command",
        "commandCut": cut,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What is allowed is the exact command: the lines drawn for reading never reach Copy, and a
    /// card that could not name what is touched opens it.
    #[test]
    fn the_exact_command_stays_beside_its_lines() {
        let command = format!(
            "cd /tmp/a && rm -rf \"$DIR\" && echo '{}'",
            "x && y ".repeat(12)
        );
        let step = PlainStep {
            question: "Delete something outside the project?".to_string(),
            ..PlainStep::default()
        };
        let block = block(&step, &command, &[], "");
        assert_eq!(block["command"], command.as_str());
        assert_eq!(block["open"], true);
        let drawn = block["commandDisplay"]["fullText"].as_str().unwrap();
        assert_eq!(drawn.lines().count(), 3);
        assert_eq!(drawn.replace('\n', " "), command);
    }
}
