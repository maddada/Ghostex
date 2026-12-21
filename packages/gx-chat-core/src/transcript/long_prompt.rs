//! A long prompt's first lines: what its bubble shows until the reader asks for the rest.
//!
//! CDXC:SessionChat 2026-10-09 DECISION: User: "make really long user messages like this not show in full after like x lines we just hide the rest to avoid this issue (add show more button there if needed)", after a 41,000-character pasted log slowed the whole app while it scrolled. A prompt longer than 20 lines or 2,000 characters shows its first 12 lines (at most 1,200 characters) and a Show more / Show less toggle under them; the hidden part is not laid out until it is shown.
//! CDXC:SessionChat 2026-10-09 SEE-ALSO: the toggle is drawn by `apps/desktop/src/app/native_chat/transcript.rs` (the user bubble, with `thinking.rs`'s `show_more_toggle`) and the phone's `apps/mobile/app/src/chat/native/transcript/MessageRow.tsx` `UserMessage`.

/// A prompt longer than this many lines is collapsed.
const COLLAPSE_LINES: usize = 20;
/// A prompt longer than this many characters is collapsed.
const COLLAPSE_CHARS: usize = 2_000;
/// How many lines a collapsed prompt shows.
const PREVIEW_LINES: usize = 12;
/// How many characters a collapsed prompt shows at most.
const PREVIEW_CHARS: usize = 1_200;

/// The start of `body` a collapsed bubble shows, or `None` when the prompt is short enough to
/// show whole. A line the character budget runs out in is cut at a word and ends with an
/// ellipsis, and a code fence the cut leaves open is closed so the rest does not render as code.
pub fn collapsed_prompt(body: &str) -> Option<String> {
    let body = body.trim_matches('\n');
    if body.lines().count() <= COLLAPSE_LINES && body.chars().count() <= COLLAPSE_CHARS {
        return None;
    }
    Some(preview(body, PREVIEW_LINES, PREVIEW_CHARS))
}

/// How many lines a message between agents shows as a bubble before Show more
/// (`extras::agent_message_bubbles`, the user's pick of five lines).
const AGENT_MESSAGE_LINES: usize = 5;
/// How many characters those lines hold at most: about five lines of a bubble's width.
const AGENT_MESSAGE_CHARS: usize = 360;

/// The start of a message between agents its bubble shows until Show more, or `None` when it
/// is short enough to show whole.
pub fn collapsed_agent_message(body: &str) -> Option<String> {
    let body = body.trim_matches('\n');
    if body.lines().count() <= AGENT_MESSAGE_LINES && body.chars().count() <= AGENT_MESSAGE_CHARS {
        return None;
    }
    Some(preview(body, AGENT_MESSAGE_LINES, AGENT_MESSAGE_CHARS))
}

/// The first `max_lines` lines of `body`, at most `max_chars` characters.
fn preview(body: &str, max_lines: usize, max_chars: usize) -> String {
    let mut lines: Vec<String> = Vec::new();
    let mut budget = max_chars;
    for line in body.lines().take(max_lines) {
        let length = line.chars().count();
        if length <= budget {
            lines.push(line.to_string());
            budget = budget.saturating_sub(length + 1);
            continue;
        }
        let cut: String = line.chars().take(budget).collect();
        let cut = match cut.rfind(char::is_whitespace) {
            Some(space) if space > cut.len() / 2 => &cut[..space],
            _ => cut.as_str(),
        };
        lines.push(format!("{}\u{2026}", cut.trim_end()));
        break;
    }
    let fences = lines
        .iter()
        .filter(|line| {
            let line = line.trim_start();
            line.starts_with("```") || line.starts_with("~~~")
        })
        .count();
    if fences % 2 == 1 {
        lines.push("```".to_string());
    }
    lines.join("\n")
}
