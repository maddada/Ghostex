//! The transcript's right-click menu, the Add to Chat quote and the Reply popover's draft.
//!
//! Port of `packages/shared/session-chat-presentation/transcript-menu.ts`.
//!
//! CDXC:SessionChat 2026-09-19 SEE-ALSO:
//! GPUI asks for these rows from `apps/desktop/src/app/native_chat/transcript_menu.rs`. Copy
//! stands alone, disabled, on plain transcript with nothing selected, so the menu never opens
//! empty.

use crate::composer::reference_menu::{reference_menu_rows, ReferenceMenuRow};
use crate::ordered;

/// Which selection row this is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TranscriptMenuItemId {
    Copy,
    AddToChat,
    Reply,
    /// Save the selected words as one of the user's Boosts (`extras/boosts.rs`).
    SaveAsBoost,
}

/// One selection row, before its command is attached.
#[derive(Clone, Debug, PartialEq)]
pub struct TranscriptMenuItem {
    pub id: TranscriptMenuItemId,
    pub label: &'static str,
    pub icon_path: &'static str,
    pub disabled: bool,
}

/// The selection rows of the transcript's right-click menu, after any reference rows.
/// `agent_text` is true when the selection is not wholly inside one of the user's own prompts (an
/// agent's reply, tool output, a code block or card); a client that does not say keeps Save as Boost.
pub fn transcript_menu_items(
    selection: &str,
    on_reference: bool,
    question_active: bool,
    agent_text: bool,
) -> Vec<TranscriptMenuItem> {
    let mut items = Vec::new();
    if !on_reference || !selection.is_empty() {
        items.push(TranscriptMenuItem {
            id: TranscriptMenuItemId::Copy,
            label: "Copy",
            icon_path: "titlebar/copy.svg",
            disabled: selection.is_empty(),
        });
    }
    if !selection.is_empty() {
        // CDXC:SessionChat 2026-11-28 DECISION: User, on the right-click menu with arrows on Add
        // to Chat and Reply: "Also swap those 2". Reply comes right after Copy, then Add to Chat.
        items.push(reply_item(question_active));
        items.push(TranscriptMenuItem {
            id: TranscriptMenuItemId::AddToChat,
            label: "Add to Chat",
            icon_path: "titlebar/blockquote.svg",
            disabled: question_active,
        });
        // CDXC:Boosts 2026-12-03 DECISION: User, on the selection bar over words in an agent's
        // reply: "please don't show "save as boost" when i select an agent's text". Save as Boost
        // is offered only for words in the user's own prompts (and the chat box, which has its
        // own row); anything the agent wrote (replies, tool output, code, cards) has none, in the
        // selection bar and the right-click menu alike. Narrows the 2026-11-20 decision (Q4261
        // "A", extras/boosts.rs) that offered it for any selected words.
        if !agent_text {
            items.push(TranscriptMenuItem {
                id: TranscriptMenuItemId::SaveAsBoost,
                label: "Save as Boost",
                icon_path: "titlebar/sparkles.svg",
                disabled: false,
            });
        }
    }
    items
}

/// The Reply row, before Add to Chat and under the same rule.
///
/// CDXC:SessionChat 2026-10-29 DECISION:
/// User: "i need a new optino here called \"Reply\" and when i click on that i should see a popup just like this where i can type a reply [Claude's reply popover: a text field, \"Add to prompt ⏎\" and \"Send reply ⌘⏎\"] and when i reply we need to add the reply to the end of chat box". Reply shows whenever Add to Chat does and is disabled when it is. Its popover's Add to prompt (Option+Enter, Alt+Enter off a Mac) appends the selection quoted as Add to Chat quotes it, then the typed reply under it, to the end of the chat box (`transcript_reply_draft`); Send reply (Enter, as in the chat box; Cmd+Enter or Ctrl+Enter too) does the same and then sends the chat box as Send would. CDXC:SessionChat 2026-11-20 DECISION: the keys were Enter for Add to prompt and Cmd+Enter for Send; the user had Enter send, matching the chat box, with the key hint on Add to prompt only, drawn as the ⌥ and ⏎ glyphs on every platform. Shift+Enter is a new line and Escape or a click outside closes it without changes. Desktop: `apps/desktop/src/app/native_chat/reply_popover.rs`; phone: `apps/mobile/app/src/chat/native/transcript/ReplySheet.tsx`.
fn reply_item(question_active: bool) -> TranscriptMenuItem {
    TranscriptMenuItem {
        id: TranscriptMenuItemId::Reply,
        label: "Reply",
        icon_path: "titlebar/message-circle.svg",
        disabled: question_active,
    }
}

/// Text as a Markdown blockquote, one `>` per line, with bare `>` for blank lines.
pub fn markdown_quote(text: &str) -> String {
    normalize_line_endings(text)
        .split('\n')
        .map(|line| {
            if line.is_empty() {
                ">".to_string()
            } else {
                format!("> {line}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// `/\r\n?/g` to `\n`: a lone carriage return is a line break too.
fn normalize_line_endings(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut characters = text.chars().peekable();
    while let Some(character) = characters.next() {
        if character == '\r' {
            if characters.peek() == Some(&'\n') {
                characters.next();
            }
            out.push('\n');
        } else {
            out.push(character);
        }
    }
    out
}

/// The selection quoted, then a blank line before the caret: what a quote pill expands to in
/// the chat box, and what Add to Chat appended before quote pills (`quote_pills.rs`).
///
/// CDXC:SessionChat 2026-09-22 DECISION:
/// User: Add to Chat adds one more newline between the quoted message and my text so Markdown renders correctly. This supersedes the 2026-09-07 single-newline decision (`sessionChatTranscriptQuote` in `transcript-menu.ts` carries the same one). Since 2026-11-28 Add to Chat and Reply add a quote pill instead (CDXC:SessionChat 2026-11-28 in quote_pills.rs), which expands to this.
pub fn transcript_quote(selection: &str) -> String {
    format!("{}\n\n", markdown_quote(selection))
}

/// The composer after appending `text` to `current`: a blank line separates it from earlier text,
/// reusing whatever line breaks the draft already ends with.
pub fn append_draft_text(current: &str, text: &str) -> String {
    let separator = if current.is_empty() || current.ends_with("\n\n") {
        ""
    } else if current.ends_with('\n') {
        "\n"
    } else {
        "\n\n"
    };
    format!("{current}{separator}{text}")
}

/// The chat box after a Reply: `current` with the selection's quote (`quote`, the Reply row's
/// `quote`, which is Add to Chat's text) and the typed reply under it appended at its end, the way
/// Add to Chat appends. An empty reply adds the quote alone, exactly as Add to Chat does.
pub fn transcript_reply_draft(current: &str, quote: &str, reply: &str) -> String {
    append_draft_text(current, &format!("{quote}{}", reply.trim()))
}

/// GPUI's whole transcript menu: the reference rows for `href`, then the selection rows with their
/// commands (`agent_text` as in [`transcript_menu_items`]).
pub fn transcript_menu_rows(
    href: Option<&str>,
    selection: &str,
    question_active: bool,
    quote_pills: bool,
    agent_text: bool,
) -> Vec<ReferenceMenuRow> {
    // `input.href ? … : []` treats an empty string as no href, the way a falsy value does.
    let references = match href {
        Some(href) if !href.is_empty() => reference_menu_rows(href),
        _ => Vec::new(),
    };
    let items = transcript_menu_items(
        selection,
        !references.is_empty(),
        question_active,
        agent_text,
    );
    let mut rows = references;
    for item in items {
        rows.push(ReferenceMenuRow {
            command: match item.id {
                TranscriptMenuItemId::Copy => {
                    ordered! { "text": selection, "type": "copyText" }
                }
                // Both put the selection in the chat box as a quote pill when gxserver expands
                // them (`quote_pills.rs`); the chat links it to the message it came from as it
                // lands there.
                TranscriptMenuItemId::AddToChat => ordered! {
                    "text": crate::composer::quote_pills::quote_draft_text(selection, None, quote_pills),
                    "type": "appendToDraft",
                },
                TranscriptMenuItemId::Reply => ordered! {
                    "quote": crate::composer::quote_pills::quote_draft_text(selection, None, quote_pills),
                    "type": "replyToSelection",
                },
                TranscriptMenuItemId::SaveAsBoost => ordered! {
                    "text": selection,
                    "type": "saveAsBoost",
                },
            },
            icon_path: item.icon_path.to_string(),
            label: item.label.to_string(),
            disabled: Some(item.disabled),
        });
    }
    rows
}
