pub(super) fn tagged_text<'a>(text: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = text.find(&open)? + open.len();
    let rest = &text[start..];
    let end = rest.find(&close)?;
    Some(rest[..end].trim())
}

/*
Agent transcripts frequently encode injected instructions as user-role records.
This picker is specifically a history of prompts a person sent, so reject those
provider envelopes at ingestion rather than making every UI hide them later.
*/
const INJECTED_PROVIDER_TAG_NAMES: &[&str] = &[
    "INSTRUCTIONS",
    "agent-message",
    "app-context",
    "bash-input",
    "bash-stderr",
    "bash-stdout",
    "collaboration_mode",
    "command-args",
    "command-message",
    "command-name",
    "cross-session-message",
    "environment_context",
    "fork-boilerplate",
    "ghostex-page-withdrawn",
    "ghostex-system",
    "ide_opened_file",
    "local-command-caveat",
    "local-command-stderr",
    "local-command-stdout",
    "mcp-polling-update",
    "mcp-resource-update",
    "rules",
    "system-reminder",
    "task-notification",
    "teammate-message",
    "turn_aborted",
    "user-memory-input",
    "user-prompt-submit-hook",
    "user_info",
    "user_instructions",
];

fn leading_tag_name(text: &str) -> Option<&str> {
    let rest = text.strip_prefix('<')?;
    let end = rest
        .find(|ch: char| ch.is_whitespace() || ch == '>')
        .unwrap_or(rest.len());
    let name = &rest[..end];
    (!name.is_empty()
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_'))
    .then_some(name)
}

fn starts_with_injected_provider_envelope(text: &str) -> bool {
    leading_tag_name(text).is_some_and(|tag| INJECTED_PROVIDER_TAG_NAMES.contains(&tag))
        || text.starts_with("<channel source=")
        || text.starts_with("<permissions instructions>")
}

/*
Headless helper runs and harness scaffolding turns land in the same transcripts
as real conversations: Ghostex spawns an agent to write a session title or a
commit message, and agent harnesses inject their own continuation turns. Every
one of those replays the same instruction block, so the picker fills up with
rows that read identically. Reject them by their opening line for the same
reason as the tag envelopes above.
*/
const INJECTED_PROMPT_PREFIXES: &[&str] = &[
    "# AGENTS.md instructions",
    "[Image extracted from tool result above]",
    "[Request interrupted",
    "Briefly inform the user about the task result and perform any follow-up actions",
    "Caveat: The messages below",
    "Continue the conversation using Cursor SDK capabilities only.",
    "Cursor SDK tool boundary:",
    "The beginning of the above subagent result is already visible to the user.",
    "The user interrupted the previous turn:",
    "Write a Git commit message for the staged changes.",
    "Write a concise session title that summarizes the user's text.",
    "You write concise git commit messages.",
];

/// The words of a user-role record that the user sees as a prompt: none for what Ghostex wrote to
/// the agent by itself, and only the user's part of a message that holds both, the chat's own rule
/// (`transcript/internal_wake.rs` in gx-chat-core). A prompt with nothing of Ghostex's in it keeps
/// its exact text, which its star is saved by (`favorites.rs`).
pub(super) fn visible_user_prompt(text: &str) -> Option<String> {
    use ghostex_gx_chat_core::session::appended_notes::without_added_notes;
    use ghostex_gx_chat_core::transcript::{
        ghostex_words::{marked_as_the_users, Words},
        internal_wake::read,
    };
    match read(text) {
        Words::Hidden => None,
        Words::Mixed(kept) => prompt_text(&kept),
        // The user quoted one of Ghostex's texts: theirs, without the mark that says so.
        Words::Shown if marked_as_the_users(text) => prompt_text(&without_added_notes(text)),
        Words::Shown => prompt_text(text),
    }
}

/// Whether a user-role record starts a turn, whoever wrote it: the reply after one of Ghostex's own
/// messages answers that message, not the user's prompt before it.
pub(super) fn starts_a_turn(text: &str) -> bool {
    prompt_text(text).is_some()
}

fn prompt_text(text: &str) -> Option<String> {
    let trimmed = text.trim_matches(|ch: char| ch.is_whitespace() || ch.is_control());
    if trimmed.is_empty()
        || starts_with_injected_provider_envelope(trimmed)
        || INJECTED_PROMPT_PREFIXES
            .iter()
            .any(|prefix| trimmed.starts_with(prefix))
    {
        return None;
    }
    if let Some(clean) =
        unwrap_page_change_prompt(trimmed).or_else(|| unwrap_page_card_prompt(trimmed))
    {
        return (!clean.is_empty()).then_some(clean);
    }
    if let Some(first_token) = trimmed.split_whitespace().next() {
        let is_slash_command = first_token.starts_with('/')
            && first_token
                .chars()
                .skip(1)
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_')
            && !trimmed.contains('\n');
        if is_slash_command {
            return None;
        }
    }
    Some(trimmed.to_string())
}

fn unwrap_page_change_prompt(text: &str) -> Option<String> {
    const OPEN: &str = "<ghostex-page-change";
    const CLOSE: &str = "</ghostex-page-change>";
    let rest = text.strip_prefix(OPEN)?;
    let head_end = rest.find('>')?;
    let body = rest[head_end + 1..].strip_suffix(CLOSE)?.trim();
    let title = page_title(&rest[..head_end]);
    let note = if body.starts_with('{') {
        let mut stream = serde_json::Deserializer::from_str(body).into_iter::<serde_json::Value>();
        stream
            .next()
            .and_then(Result::ok)
            .and_then(|v| {
                v.get("change")
                    .or_else(|| v.get("note"))
                    .and_then(serde_json::Value::as_str)
                    .map(|s| s.trim().to_string())
            })
            .unwrap_or_default()
    } else {
        body.lines()
            .filter(|line| {
                let l = line.trim();
                !l.starts_with("Publish the new version with:")
                    && !l.starts_with("Keep the picks above where the new page asks")
            })
            .collect::<Vec<_>>()
            .join("\n")
            .trim()
            .to_string()
    };
    let label = match title.as_deref() {
        Some(t) if t != "Live page" => format!("Changes to \u{201c}{t}\u{201d}"),
        _ => "Changes to a Live page".to_string(),
    };
    Some(if note.is_empty() {
        label
    } else {
        format!("{note} \u{b7} {label}")
    })
}

/// The `title` attribute of a Live page message's opening tag.
fn page_title(head: &str) -> Option<String> {
    let after = &head[head.find("title=\"")? + 7..];
    let title = after[..after.find('"')?]
        .replace("&quot;", "\"")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&");
    Some(title.trim().to_string()).filter(|title| !title.is_empty())
}

/// Cards of a Live page sent on their own (`<ghostex-page-card>`, written by
/// server/src/visual_pages/cards.rs) as the words they sent: their picks and notes, then the page.
/// New cards and changed ones that went together are an envelope each.
fn unwrap_page_card_prompt(text: &str) -> Option<String> {
    const CLOSE: &str = "</ghostex-page-card>";
    let mut rest = text;
    let mut sent: Vec<String> = Vec::new();
    while rest.starts_with("<ghostex-page-card") {
        let (words, after) = unwrap_one_page_card(rest)?;
        sent.push(words);
        rest = after[after.find(CLOSE)? + CLOSE.len()..].trim_start();
    }
    (!sent.is_empty()).then(|| sent.join("\n"))
}

/// The first envelope's words, and the text after its answers (which may hold the closing tag's own
/// words, so it is looked for only behind them).
fn unwrap_one_page_card(text: &str) -> Option<(String, &str)> {
    let rest = text.strip_prefix("<ghostex-page-card")?;
    let head_end = rest.find('>')?;
    let head = &rest[..head_end];
    let title = page_title(head);
    let body = rest[head_end + 1..].trim_start();
    let mut stream = serde_json::Deserializer::from_str(body).into_iter::<serde_json::Value>();
    let sent = stream.next()?.ok()?;
    let after = &body[stream.byte_offset()..];
    // Only a changed card is wrapped in `was` and `now`; a question may be called "now".
    let answers = if head.contains(" change=\"true\"") {
        sent.get("now")?
    } else {
        &sent
    }
    .as_object()?;
    let words = answers
        .iter()
        .filter_map(|(key, value)| {
            let value = match value {
                serde_json::Value::String(text) => text.trim().to_string(),
                serde_json::Value::Array(items) => items
                    .iter()
                    .filter_map(serde_json::Value::as_str)
                    .collect::<Vec<_>>()
                    .join(", "),
                other => other.to_string(),
            };
            (!value.is_empty() && value != "skipped").then(|| match key.strip_suffix(" (note)") {
                Some(_) => value,
                None => format!("{key}: {value}"),
            })
        })
        .collect::<Vec<_>>()
        .join(" \u{b7} ");
    let page = title.map_or("a Live page".to_string(), |title| {
        format!("\u{201c}{title}\u{201d}")
    });
    let how = if head.contains(" asks=\"live-page\"") {
        "Asked from"
    } else {
        "Sent on its own from"
    };
    Some((format!("{words} \u{b7} {how} {page}"), after))
}

#[cfg(test)]
mod tests {
    use super::{starts_a_turn, visible_user_prompt};
    use ghostex_gx_chat_core::session::appended_notes::with_system_notes;
    use ghostex_gx_chat_core::transcript::ghostex_words::{mark_note, SentBy};

    #[test]
    fn only_the_users_part_of_a_message_ghostex_sent_is_a_prompt() {
        let guide = "Read and adhere to this skill: run `ghostex coordinator guide` and follow what it prints for the whole session.";
        assert_eq!(visible_user_prompt(guide), None);
        assert!(starts_a_turn(guide));
        assert_eq!(
            visible_user_prompt(&format!("{guide}\n\nClean up the release notes.")).as_deref(),
            Some("Clean up the release notes.")
        );
        let quoted = format!("What does this mean?\n\n{guide}");
        assert_eq!(visible_user_prompt(&quoted), Some(quoted.clone()));
        let carry_on = "Ghostex closed while you were working. Carry on where you left off, or say you're finished.";
        let mark = mark_note(carry_on, SentBy::User).expect("a mark");
        assert_eq!(
            visible_user_prompt(&with_system_notes(carry_on, &[&mark])).as_deref(),
            Some(carry_on)
        );
    }

    #[test]
    fn visible_user_prompt_unwraps_page_change_and_drops_withdrawn() {
        let change = "<ghostex-page-change page=\"0123456789abcdef0123456789abcdef\" title=\"Pricing &amp; Plans\">\n{\n  \"change\": \"Add annual tier\"\n}\nPublish the new version with: ghostex show <file.html> --replaces 0123456789abcdef0123456789abcdef\n</ghostex-page-change>";
        assert_eq!(
            visible_user_prompt(change).as_deref(),
            Some("Add annual tier \u{b7} Changes to \u{201c}Pricing & Plans\u{201d}")
        );
        let withdrawn = "<ghostex-page-withdrawn page=\"0123456789abcdef0123456789abcdef\" title=\"Old\">\nThe user withdrew this page.\n</ghostex-page-withdrawn>";
        assert_eq!(visible_user_prompt(withdrawn), None);
    }
}
