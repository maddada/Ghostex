//! Quote pills: words quoted from an answer, held in the chat box as one pill with a hidden link to
//! the message they came from, sent to the agent as a plain `> ` quote, and drawn as the same pill
//! again in the sent message.
//!
//! CDXC:SessionChat 2026-11-28 DECISION:
//! User (Q5375, "Quote cards", then): "Make it qoute pills so i can move them around please in the chat. Double click expand them with > Infront of each line and empty line above and before. Hover shows tooltip. Right click + go to message should be there, should see expand text in menu on right click also. Hold on phone on the pill shows same options". Add to Chat and Reply on selected words, and Reply on a whole answer, put a `[first words](ghostex-quote:…)` pill in the chat box; its destination is the quote as JSON (the words, and the id of the message they came from). Hovering it shows the words, a double click (Expand text) turns it into the plain quote in place, and Go to message jumps to its message and flashes it. The agent always gets the plain quote (`expand_quote_pills`), so nothing changes for agents. A sent message shows each quote it holds as the pill again when its words are found in an earlier message of the loaded chat (`collapse_quotes`), so the link survives a reload and reaches every client without being stored.
//! SEE-ALSO: server/src/session_chat_queue_runtime/send.rs expands the pills on the way to the agent; apps/desktop/src/app/native_chat/composer_references.rs and quote_pills.rs draw and move the desktop pill; apps/mobile/app/src/chat/native/composer/ and transcript/ the phone's; the pill's colours and icon are `quote` in packages/gx-chat-core/visual/reference-visual.json, which apps/mobile/app/src/chat/native/transcript/theme.ts keeps equal.

use ghostex_gx_protocol::ChatRole;
use serde::{Deserialize, Serialize};

use crate::composer::json::OrderedMap;
use crate::composer::reference_menu::ReferenceMenuRow;
use crate::composer::reference_pills::{composer_references, ReferenceKind};
use crate::composer::transcript_menu::markdown_quote;
use crate::ordered;
use crate::state::ChatRow;

/// The destination scheme a quote pill carries; its payload is the quote as JSON.
pub const QUOTE_SCHEME: &str = "ghostex-quote:";

/// How many characters of the quote a pill's label keeps.
const LABEL_CHARACTERS: usize = 24;

/// How much of the quote a pill's hover shows.
const TOOLTIP_MAX_CHARACTERS: usize = 600;
const TOOLTIP_MAX_LINES: usize = 12;

/// Fewer letters than this never count as a match: two or three letters are found everywhere.
const MATCH_MIN_CHARACTERS: usize = 4;

/// One quote: the words and the message they were taken from.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Quote {
    pub text: String,
    /// The id of the transcript row the words came from, when it was known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

impl Quote {
    /// A quote of `text` (line endings made `\n`, blank edges trimmed) from `message`.
    pub fn new(text: &str, message: Option<String>) -> Self {
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        Self {
            text: text.trim_matches('\n').trim_end().to_string(),
            message: message.filter(|id| !id.is_empty()),
        }
    }

    /// The pill's words: the start of the quote on one line, without Markdown's emphasis marks.
    pub fn label(&self) -> String {
        let plain: String = self
            .text
            .chars()
            .filter(|character| !matches!(character, '*' | '`'))
            .collect();
        let words: String = plain
            .split_whitespace()
            .filter(|word| !word.chars().all(|character| character == '#'))
            .collect::<Vec<_>>()
            .join(" ");
        let mut start: String = words.chars().take(LABEL_CHARACTERS).collect();
        if words.chars().count() > LABEL_CHARACTERS {
            start = format!("{}\u{2026}", start.trim_end());
        }
        if start.is_empty() {
            start = "Quote".to_string();
        }
        // A label cannot hold an unescaped bracket or a backslash in a Markdown link.
        start
            .chars()
            .map(|character| match character {
                '[' => '(',
                ']' => ')',
                '\\' => '/',
                other => other,
            })
            .collect()
    }

    /// What hovering the pill shows: the quoted words, cut when they are long.
    pub fn tooltip(&self) -> String {
        let mut lines: Vec<&str> = self.text.lines().collect();
        let cut_lines = lines.len() > TOOLTIP_MAX_LINES;
        lines.truncate(TOOLTIP_MAX_LINES);
        let joined = lines.join("\n");
        let characters: Vec<char> = joined.chars().collect();
        if characters.len() > TOOLTIP_MAX_CHARACTERS {
            let cut: String = characters[..TOOLTIP_MAX_CHARACTERS - 1].iter().collect();
            return format!("{}\u{2026}", cut.trim_end());
        }
        if cut_lines {
            return format!("{joined}\n\u{2026}");
        }
        joined
    }

    /// The `[label](ghostex-quote:…)` the chat box shows as a pill.
    pub fn reference(&self) -> String {
        let payload = serde_json::to_string(self).unwrap_or_default();
        format!(
            "[{}]({QUOTE_SCHEME}{})",
            self.label(),
            percent_encode(&payload)
        )
    }

    /// The quote a pill's destination carries.
    pub fn from_href(href: &str) -> Option<Self> {
        let payload = href.trim().strip_prefix(QUOTE_SCHEME)?;
        let quote: Self = serde_json::from_str(&percent_decode(payload)?).ok()?;
        (!quote.text.trim().is_empty()).then_some(quote)
    }

    /// The plain quote the agent reads: every line after `> ` (a bare `>` for a blank line).
    pub fn block(&self) -> String {
        markdown_quote(&self.text)
    }
}

/// Whether a link destination is a quote pill.
pub fn is_quote_href(href: &str) -> bool {
    href.trim().starts_with(QUOTE_SCHEME)
}

/// What Add to Chat and Reply put in the chat box for `selection`: its pill, then a space for the
/// words that follow it, when this computer's gxserver expands pills (`pills`,
/// `SessionState::quote_pills`); otherwise the plain quote they put there before pills.
///
/// CDXC:SessionChat 2026-11-28 WHY:
/// The chat core reaches phones over the air and the desktop opens chats on other computers, so a new chat often talks to an older gxserver, which would type the pill's raw link into the agent. gxserver says it expands pills with `quotePills` on its chat frames; until one does, Reply and Add to Chat keep the plain "> " quote.
pub fn quote_draft_text(selection: &str, message: Option<String>, pills: bool) -> String {
    if pills {
        format!("{} ", Quote::new(selection, message).reference())
    } else {
        crate::composer::transcript_menu::transcript_quote(selection)
    }
}

/// The text the agent receives: every quote pill replaced by its plain quote, with an empty line
/// above and below it (none at the very start or end).
pub fn expand_quote_pills(text: &str) -> String {
    let references: Vec<_> = composer_references(text)
        .into_iter()
        .filter(|reference| reference.kind == ReferenceKind::Quote)
        .collect();
    if references.is_empty() {
        return text.to_string();
    }
    let offsets = utf16_byte_offsets(text);
    let mut out = String::with_capacity(text.len() * 2);
    let mut cursor = 0;
    for reference in references {
        let (Some(start), Some(end)) = (offsets(reference.start), offsets(reference.end)) else {
            continue;
        };
        let Some(quote) = Quote::from_href(&reference.path) else {
            continue;
        };
        out.push_str(&text[cursor..start]);
        let kept = out.trim_end_matches([' ', '\t', '\n']).len();
        out.truncate(kept);
        if !out.is_empty() {
            out.push_str("\n\n");
        }
        out.push_str(&quote.block());
        out.push_str("\n\n");
        let rest = text[end..].trim_start_matches([' ', '\t', '\n']);
        cursor = text.len() - rest.len();
    }
    out.push_str(&text[cursor..]);
    out.trim_end().to_string()
}

/// What a draft is about, for its title in the sidebar and the header: the text with its quote
/// pills taken out, or the pills' labels when they are all there is.
pub fn without_quote_pills(text: &str) -> String {
    let references: Vec<_> = composer_references(text)
        .into_iter()
        .filter(|reference| reference.kind == ReferenceKind::Quote)
        .collect();
    if references.is_empty() {
        return text.to_string();
    }
    let offsets = utf16_byte_offsets(text);
    let mut out = String::with_capacity(text.len());
    let mut labels = Vec::new();
    let mut cursor = 0;
    for reference in references {
        let (Some(start), Some(end)) = (offsets(reference.start), offsets(reference.end)) else {
            continue;
        };
        out.push_str(&text[cursor..start]);
        if let Some(quote) = Quote::from_href(&reference.path) {
            labels.push(quote.label());
        }
        cursor = end;
    }
    out.push_str(&text[cursor..]);
    if out.trim().is_empty() {
        labels.join(" ")
    } else {
        out
    }
}

/// The chat box after a double click (or Expand text) on the pill at UTF-16 `start..end`: the
/// pill turned into its plain quote in place, an empty line above and below it, and the caret at
/// the start of the line after it.
pub fn expand_quote_in_draft(draft: &str, start: usize, end: usize) -> Option<(String, usize)> {
    let offsets = utf16_byte_offsets(draft);
    let (start, end) = (offsets(start)?, offsets(end)?);
    let source = draft.get(start..end)?;
    let href = source.split_once("](")?.1.strip_suffix(')')?;
    let quote = Quote::from_href(href)?;
    let before = draft[..start].trim_end_matches([' ', '\t']);
    let after = draft[end..].trim_start_matches([' ', '\t']);
    let mut next = String::with_capacity(draft.len() + quote.text.len() * 2);
    next.push_str(before);
    if !before.is_empty() {
        next.push_str(if before.ends_with("\n\n") {
            ""
        } else if before.ends_with('\n') {
            "\n"
        } else {
            "\n\n"
        });
    }
    next.push_str(&quote.block());
    next.push_str("\n\n");
    let caret = next.encode_utf16().count();
    next.push_str(after.trim_start_matches('\n'));
    Some((next, caret))
}

/// The draft with the pill at UTF-16 `from` (its `start..end`) moved to UTF-16 offset `to`, and
/// the caret just after it. A drop inside the pill itself, or next to it, changes nothing.
pub fn move_quote_in_draft(
    draft: &str,
    start: usize,
    end: usize,
    to: usize,
) -> Option<(String, usize)> {
    if to >= start && to <= end {
        return None;
    }
    let offsets = utf16_byte_offsets(draft);
    let (start_byte, end_byte, to_byte) = (offsets(start)?, offsets(end)?, offsets(to)?);
    let pill = draft.get(start_byte..end_byte)?.to_string();
    // The pill takes the space after it along, so the words it leaves keep one space between them.
    let taken_end = if draft[end_byte..].starts_with(' ') {
        end_byte + 1
    } else {
        end_byte
    };
    let mut rest = String::with_capacity(draft.len());
    rest.push_str(&draft[..start_byte]);
    rest.push_str(&draft[taken_end..]);
    let to_byte = if to_byte > start_byte {
        to_byte - (taken_end - start_byte)
    } else {
        to_byte
    };
    let before = &rest[..to_byte];
    let after = &rest[to_byte..];
    let lead = if before.is_empty() || before.ends_with([' ', '\n', '\t']) {
        ""
    } else {
        " "
    };
    let trail = if after.starts_with([' ', '\n', '\t']) {
        ""
    } else {
        " "
    };
    let mut next = String::with_capacity(draft.len() + 2);
    next.push_str(before);
    next.push_str(lead);
    next.push_str(&pill);
    next.push_str(trail);
    let caret = next.encode_utf16().count();
    next.push_str(after);
    Some((next, caret))
}

/// The id of the message `text` was most likely taken from: `hint` when that message holds the
/// words, else the newest reply before `before` that does, else the newest message of the user's
/// (a reply is where quoted words start; a prompt that holds them may only be quoting it).
pub fn quote_source(
    messages: &[ChatRow],
    text: &str,
    hint: Option<&str>,
    before: Option<&str>,
) -> Option<String> {
    let wanted = match_words(text);
    if wanted.chars().count() < MATCH_MIN_CHARACTERS {
        return None;
    }
    let holds_as = |row: &ChatRow, role: &ChatRole| {
        row.role == *role && match_words(&message_words(row)).contains(&wanted)
    };
    let holds =
        |row: &ChatRow| holds_as(row, &ChatRole::Assistant) || holds_as(row, &ChatRole::User);
    if let Some(row) = hint.and_then(|hint| messages.iter().find(|row| row.id == hint)) {
        if holds(row) {
            return Some(row.id.clone());
        }
    }
    let end = before
        .and_then(|id| messages.iter().position(|row| row.id == id))
        .unwrap_or(messages.len());
    let earlier = &messages[..end];
    [ChatRole::Assistant, ChatRole::User]
        .into_iter()
        .find_map(|role| earlier.iter().rev().find(|row| holds_as(row, &role)))
        .map(|row| row.id.clone())
}

/// `text` with every quote pill that has no message yet linked to the one its words came from.
pub fn link_quote_sources(text: &str, messages: &[ChatRow], hint: Option<&str>) -> String {
    let references: Vec<_> = composer_references(text)
        .into_iter()
        .filter(|reference| reference.kind == ReferenceKind::Quote)
        .collect();
    if references.is_empty() {
        return text.to_string();
    }
    let offsets = utf16_byte_offsets(text);
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0;
    for reference in references {
        let (Some(start), Some(end)) = (offsets(reference.start), offsets(reference.end)) else {
            continue;
        };
        let Some(mut quote) = Quote::from_href(&reference.path) else {
            continue;
        };
        if quote.message.is_some() {
            continue;
        }
        quote.message = quote_source(messages, &quote.text, hint, None);
        if quote.message.is_none() {
            continue;
        }
        out.push_str(&text[cursor..start]);
        out.push_str(&quote.reference());
        cursor = end;
    }
    out.push_str(&text[cursor..]);
    out
}

/// What [`collapse_quotes`] found in a sent message.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CollapsedQuotes {
    pub markdown: String,
    /// The message has a quote whose words no loaded message holds (yet): it is drawn plain, and
    /// looked for again once the chat holds more messages.
    pub unlinked: bool,
}

/// A sent message (`id`) with every quote whose words an earlier message holds turned back into its
/// pill, for the transcript; the quotes `expanded` names (by their words) stay plain, as Expand
/// text on the sent pill asked. Copying the message still gives the plain quotes.
pub fn collapse_quotes(
    markdown: &str,
    id: &str,
    messages: &[ChatRow],
    expanded: &[String],
) -> CollapsedQuotes {
    if !markdown.contains('>') {
        return CollapsedQuotes {
            markdown: markdown.to_string(),
            unlinked: false,
        };
    }
    let lines: Vec<&str> = markdown.split('\n').collect();
    let mut out: Vec<String> = Vec::with_capacity(lines.len());
    let mut unlinked = false;
    let mut fence: Option<String> = None;
    let mut index = 0;
    while index < lines.len() {
        let line = lines[index];
        let trimmed = line.trim_start();
        if let Some(open) = &fence {
            if trimmed.starts_with(open.as_str()) {
                fence = None;
            }
            out.push(line.to_string());
            index += 1;
            continue;
        }
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            fence = Some(trimmed.chars().take(3).collect());
            out.push(line.to_string());
            index += 1;
            continue;
        }
        let starts_paragraph = out.last().is_none_or(|last| last.trim().is_empty());
        if !(starts_paragraph && line.starts_with('>')) {
            out.push(line.to_string());
            index += 1;
            continue;
        }
        let run = lines[index..]
            .iter()
            .take_while(|line| line.starts_with('>'))
            .count();
        let ends_paragraph = lines
            .get(index + run)
            .is_none_or(|next| next.trim().is_empty());
        let words = unquoted(&lines[index..index + run]);
        let source = (ends_paragraph && !expanded.contains(&words))
            .then(|| quote_source(messages, &words, None, Some(id)))
            .flatten();
        match source {
            Some(message) => out.push(Quote::new(&words, Some(message)).reference()),
            None => {
                unlinked |= ends_paragraph && !expanded.contains(&words);
                out.extend(
                    lines[index..index + run]
                        .iter()
                        .map(|line| line.to_string()),
                );
            }
        }
        index += run;
    }
    CollapsedQuotes {
        markdown: out.join("\n"),
        unlinked,
    }
}

/// The words of `> ` quote lines.
fn unquoted(lines: &[&str]) -> String {
    lines
        .iter()
        .map(|line| {
            let rest = line.strip_prefix('>').unwrap_or(line);
            rest.strip_prefix(' ').unwrap_or(rest)
        })
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string()
}

/// A message's words as the chat shows them, for finding a quote in it.
fn message_words(row: &ChatRow) -> String {
    let prose = crate::transcript::prose::prose_markdown(&row.blocks);
    crate::transcript::message_numbers::link_labels(&prose)
}

/// Words for matching: lowercase letters and digits, every run of anything else one space. A
/// selection is the drawn text, which has none of the Markdown marks (`**`, backticks, list
/// markers, link destinations) the message's source has.
fn match_words(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut gap = false;
    for character in text.chars() {
        if character.is_alphanumeric() {
            if gap && !out.is_empty() {
                out.push(' ');
            }
            gap = false;
            out.extend(character.to_lowercase());
        } else {
            gap = true;
        }
    }
    out
}

/// Maps a UTF-16 offset in `text` to its byte offset.
fn utf16_byte_offsets(text: &str) -> impl Fn(usize) -> Option<usize> + '_ {
    move |target| {
        let mut units = 0;
        for (byte, character) in text.char_indices() {
            if units == target {
                return Some(byte);
            }
            units += character.len_utf16();
        }
        (units == target).then_some(text.len())
    }
}

/// Every byte outside `A-Za-z0-9-_.~` as `%XX`, so the payload never ends a Markdown link.
fn percent_encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len() * 3);
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn percent_decode(value: &str) -> Option<String> {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let hex = value.get(index + 1..index + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            index += 3;
        } else {
            out.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// The host command a chat box quote pill's Expand text runs; it carries the pill's `start` and
/// `end` (UTF-16) as the host adds them, and the host expands it with [`expand_quote_in_draft`].
pub const COMPOSER_EXPAND_COMMAND: &str = "expandComposerQuote";

/// Go to message: the link click on the pill, which jumps to the message its words came from.
fn go_to_row(href: &str) -> ReferenceMenuRow {
    ReferenceMenuRow {
        command: ordered! { "href": href, "type": "openMarkdownLink" },
        disabled: None,
        icon_path: "titlebar/corner-down-right.svg".to_string(),
        label: "Go to message".to_string(),
    }
}

fn expand_row(command: OrderedMap) -> ReferenceMenuRow {
    ReferenceMenuRow {
        command,
        disabled: None,
        icon_path: "titlebar/arrows-diagonal.svg".to_string(),
        label: "Expand text".to_string(),
    }
}

/// A sent message's quote pill menu: Go to message, then Expand text, which shows the plain quote
/// in the message for as long as the chat is open.
pub fn sent_pill_menu_rows(href: &str) -> Vec<ReferenceMenuRow> {
    vec![
        go_to_row(href),
        expand_row(ordered! { "href": href, "type": "expandSentQuote" }),
    ]
}

/// A chat box quote pill's menu: Go to message, then Expand text, which turns the pill into its
/// plain quote in the chat box (the host adds the pill's `start` and `end`).
pub fn composer_pill_menu_rows(href: &str) -> Vec<ReferenceMenuRow> {
    vec![
        go_to_row(href),
        expand_row(ordered! { "href": href, "type": COMPOSER_EXPAND_COMMAND }),
    ]
}
