//! Claude Code's one-time "Claude in Chrome" intro, which a Terminal-based Claude started with
//! `--chrome` shows before its input box. The send path closes it with Escape, like Claude's other
//! panels, so the first message reaches Claude.
//!
//! Claude Code 2.1.353 draws it under the launch line, with no input box:
//!
//! ```text
//!   Claude in Chrome
//!   Claude can use Chrome through its extension: open sites, fill forms, take screenshots, …
//!   Requires the Chrome extension. Get started at https://claude.ai/chrome
//!   Claude Code asks before Claude browses, clicks, or types on a site, unless …
//!   For more info, use /chrome or visit https://code.claude.com/docs/en/chrome
//!   enter to continue · esc to close
//! ```
//!
//! CDXC:AgentProviders 2026-12-22 WHY: every Claude chat now starts with `--chrome`
//! (acp/claude_chrome.rs), and Claude shows this intro once per account (it records
//! `hasCompletedClaudeInChromeOnboarding` itself when it shows it). Measured on a test server: a
//! Terminal chat's first message waited behind it with no card, until someone pressed a key in the
//! terminal. The intro asks nothing, and the user asked that Chrome add no question at start, so
//! it is closed rather than shown; Ghostex never writes the flag into the account's `.claude.json`.
//! SEE-ALSO: server/src/session_chat_composer.rs (`not_ready_dismissible`).

use crate::session_chat_options::{normalize_spaces, strip_ansi_sgr};

/// Rows Claude may leave under the footer.
const TRAILING_ROWS: usize = 1;

/// Whether the bottom of this screen is Claude's Claude in Chrome intro.
pub(crate) fn chrome_intro_on_screen(screen_text: &str) -> bool {
    let lines: Vec<String> = screen_text
        .lines()
        .map(|line| normalize_spaces(&strip_ansi_sgr(line)).trim().to_string())
        .filter(|line| !line.is_empty())
        .collect();
    let Some(title) = lines.iter().rposition(|line| line == "Claude in Chrome") else {
        return false;
    };
    let after = &lines[title + 1..];
    let Some(footer) = after.iter().rposition(|line| {
        let line = line.to_ascii_lowercase();
        line.contains("enter to continue") && line.contains("esc to close")
    }) else {
        return false;
    };
    after.len() - footer - 1 <= TRAILING_ROWS
        && after[..footer].iter().any(|line| {
            line.starts_with("Requires the Chrome extension")
                || line.starts_with("Claude can use Chrome through its extension")
        })
        && !after.iter().any(|line| line.starts_with('❯'))
}

#[cfg(test)]
mod tests {
    use super::*;

    const INTRO: &str = "Launching Account-1 (someone@example.com) [session mode]
────────────────────────────────────────────────────────────────
  Claude in Chrome

  Claude can use Chrome through its extension: open sites, fill forms, take screenshots, record GIFs, and read console logs and network requests.

  Requires the Chrome extension. Get started at https://claude.ai/chrome

  Claude Code asks before Claude browses, clicks, or types on a site, unless your permission mode or a rule in /permissions answers for you. Sites you approved in the extension don't carry over.

  For more info, use /chrome or visit https://code.claude.com/docs/en/chrome

  enter to continue · esc to close
";

    #[test]
    fn the_intro_is_read() {
        assert!(chrome_intro_on_screen(INTRO));
    }

    #[test]
    fn the_intro_holds_a_send_that_escape_closes() {
        let readiness = crate::session_chat_composer::detect_session_chat_composer_readiness(
            Some("claude"),
            INTRO,
            None,
        );
        assert!(readiness.is_not_ready(), "{readiness:?}");
        assert!(readiness.should_dismiss(), "{readiness:?}");
    }

    #[test]
    fn a_mention_in_the_conversation_is_not_the_intro() {
        let quoted = "⏺ Claude in Chrome
  Requires the Chrome extension. Get started at https://claude.ai/chrome
  enter to continue · esc to close
──────────────────────────────
❯ 
──────────────────────────────
  ⏵⏵ auto mode on (shift+tab to cycle)
";
        assert!(!chrome_intro_on_screen(quoted));
        assert!(!chrome_intro_on_screen("Claude in Chrome\n❯ hi\n"));
    }
}
