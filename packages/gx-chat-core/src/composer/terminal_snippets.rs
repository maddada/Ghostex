//! Terminal output added to the chat: the pill a terminal selection becomes in the chat box, and
//! the block the agent receives in its place.
//!
//! CDXC:SessionChat 2026-11-29 DECISION:
//! User (Q5362): "Send terminal output to the chat". Text selected in a terminal and added with the terminal's right-click Add to Chat joins the chat box as a pill that holds the text ("A pill that holds the text"), labelled `Terminal, 18 lines`, after whatever is there, as a Changes view review comment does (`review_comments.rs`). Hovering it shows the text; on send it becomes the text in a fenced block under `Terminal output:`. The sent message keeps the block, so every phone shows it as a code block.
//! SEE-ALSO: apps/desktop/src/app/terminal_sync/terminal_add_to_chat.rs puts the selection in the chat box; server/src/session_chat_queue_runtime/send.rs expands the pills on the way to the agent (`expand_held_pills`); the pill's colours and icon are `terminal` in packages/gx-chat-core/visual/reference-visual.json.

use serde::{Deserialize, Serialize};

/// The destination scheme a terminal pill carries; its payload is the snippet as JSON.
pub const TERMINAL_SNIPPET_SCHEME: &str = "ghostex-terminal:";

/// How many lines of the text hovering the pill shows.
const TOOLTIP_LINES: usize = 20;

/// Text selected in a terminal.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalSnippet {
    pub text: String,
}

impl TerminalSnippet {
    /// The selection with the blank lines around it and the spaces closing each line removed, or
    /// `None` when nothing but blanks was selected.
    pub fn from_selection(selection: &str) -> Option<Self> {
        let lines: Vec<&str> = selection
            .lines()
            .map(str::trim_end)
            .skip_while(|line| line.is_empty())
            .collect();
        let end = lines.iter().rposition(|line| !line.is_empty())? + 1;
        Some(Self {
            text: lines[..end].join("\n"),
        })
    }

    fn line_count(&self) -> usize {
        self.text.lines().count().max(1)
    }

    /// The block the agent reads: the text fenced, with a fence longer than any backtick run in it.
    pub fn block(&self) -> String {
        let fence_len = self
            .text
            .split(|ch| ch != '`')
            .map(str::len)
            .max()
            .unwrap_or(0)
            .max(2)
            + 1;
        let fence = "`".repeat(fence_len);
        format!("Terminal output:\n{fence}\n{}\n{fence}\n", self.text)
    }

    /// The pill's words: `Terminal, 18 lines`.
    pub fn label(&self) -> String {
        match self.line_count() {
            1 => "Terminal, 1 line".to_string(),
            count => format!("Terminal, {count} lines"),
        }
    }

    /// What hovering the pill shows: the text, cut after its first lines.
    pub fn tooltip(&self) -> String {
        let count = self.line_count();
        let shown: Vec<&str> = self.text.lines().take(TOOLTIP_LINES).collect();
        let mut tooltip = shown.join("\n");
        if count > TOOLTIP_LINES {
            let more = count - TOOLTIP_LINES;
            tooltip.push_str(&format!(
                "\n\u{2026} {more} more line{}",
                if more == 1 { "" } else { "s" }
            ));
        }
        tooltip
    }

    /// The `[label](ghostex-terminal:…)` the chat box shows as a pill.
    pub fn reference(&self) -> String {
        let payload = serde_json::to_string(self).unwrap_or_default();
        format!(
            "[{}]({TERMINAL_SNIPPET_SCHEME}{})",
            self.label(),
            crate::composer::review_comments::percent_encode(&payload)
        )
    }

    /// The snippet a pill's destination carries.
    pub fn from_href(href: &str) -> Option<Self> {
        let payload = href.trim().strip_prefix(TERMINAL_SNIPPET_SCHEME)?;
        serde_json::from_str(&crate::composer::review_comments::percent_decode(payload)?).ok()
    }
}

/// Whether a link destination is a terminal snippet.
pub fn is_terminal_snippet_href(href: &str) -> bool {
    href.trim().starts_with(TERMINAL_SNIPPET_SCHEME)
}
