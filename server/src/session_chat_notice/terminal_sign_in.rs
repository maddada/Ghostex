//! Sign in on a terminal chat's sign-in card: Enter on the agent's own sign-in menu, whose first
//! row opens the browser sign-in on the computer. The menu is matched strictly, row by row, with
//! nothing live below it, when the card is made and again right before the Enter is written.

use super::*;

/// The card's Sign in: a `restartAgent` answer by this id, which only the person's own devices
/// press (session_chat_send/answer_http.rs), never voice.
pub const SESSION_CHAT_NOTICE_ACTION_SIGN_IN_TERMINAL: &str = "signInTerminal";

/// Whether `screen_text` ends on `agent`'s sign-in menu with its first row (the browser sign-in)
/// selected. Only Antigravity's menu is known well enough to answer from the chat; Codex's sign-in
/// card keeps Terminal view only.
pub fn terminal_sign_in_menu_showing(agent: SessionChatOptionAgent, screen_text: &str) -> bool {
    match agent {
        SessionChatOptionAgent::Antigravity => antigravity_sign_in_menu_showing(screen_text),
        _ => false,
    }
}

/// Whether Codex's input box is live below its signed-out banner on this screen: Codex is still
/// taking messages, so the banner is not offered as a sign-in.
pub fn codex_input_box_below_signed_out_banner(screen_text: &str) -> bool {
    let screen = NoticeScreen::new(screen_text);
    ["Your access token could not be refreshed", "Login expired"]
        .iter()
        .any(|needle| screen.has_codex_composer_after(needle))
}

/// Antigravity's sign-in menu, as a signed-out `agy` draws it (agy 1.5.13):
///
/// ```text
/// Welcome to the Antigravity CLI. You are currently not signed in.
///
/// Select login method:
///
/// > 1. Google OAuth
///   2. Use a Google Cloud project
///
/// ↑/↓ Navigate · enter Select
/// ```
///
/// Every row must be there in this order, Google OAuth selected, and nothing but blank rows and
/// the key hint below the last row: no input box, no other dialog, no command output.
fn antigravity_sign_in_menu_showing(screen_text: &str) -> bool {
    let lines: Vec<String> = strip_ansi_sgr(screen_text)
        .lines()
        .map(|line| normalize_spaces(line.trim()))
        .collect();
    let Some(last) = lines.iter().rposition(|line| !line.is_empty()) else {
        return false;
    };
    let mut end = last;
    if lines[end].contains("Navigate") && lines[end].contains("Select") {
        end = match lines[..end].iter().rposition(|line| !line.is_empty()) {
            Some(row) => row,
            None => return false,
        };
    }
    // The second row, unselected, is the last thing drawn.
    if lines[end] != "2. Use a Google Cloud project" {
        return false;
    }
    let Some(first) = lines[..end].iter().rposition(|line| !line.is_empty()) else {
        return false;
    };
    let selected_first = ['>', '❯', '›']
        .iter()
        .any(|marker| lines[first].strip_prefix(*marker).map(str::trim) == Some("1. Google OAuth"));
    if !selected_first {
        return false;
    }
    let Some(heading) = lines[..first].iter().rposition(|line| !line.is_empty()) else {
        return false;
    };
    if lines[heading] != "Select login method:" {
        return false;
    }
    // The welcome line, which a narrow terminal wraps onto two rows.
    let mut above: Vec<&str> = lines[..heading]
        .iter()
        .rev()
        .filter(|line| !line.is_empty())
        .take(2)
        .map(String::as_str)
        .collect();
    above.reverse();
    above.join(" ").contains("You are currently not signed in")
}
