//! The code two devices show while one asks the other to let it in, drawn for a terminal: every character in a box of
//! its own, six of them in two groups, as the app and the phone draw it.
//!
//! CDXC:RemotePairing 2026-12-26 DECISION:
//! User: "we should never use these words we should show a code instead people are confused by these words thingy … show the characters of the code nice way pls". Words print only while one of the two runs a Ghostex older than 13.7.0, which has no PIN to compare with, and the line under them says to update it.
//! SEE-ALSO: apps/desktop/src/app/window/native_modal_kit/pairing_code.rs, apps/mobile/app/src/components/security/PairingCode.tsx.

use std::io::IsTerminal;

/// What to compare, as lines of its own: the PIN's boxes, or `words` and why they show. A script reading the output
/// gets the plain `PIN: K7M4QX`.
pub(super) fn code_lines(pin: Option<&str>, words: &str) -> String {
    match pin.map(str::trim).filter(|pin| !pin.is_empty()) {
        Some(pin) if draws_boxes() => boxes(pin),
        Some(pin) => format!("PIN: {pin}"),
        None if words.is_empty() => String::new(),
        None => format!(
            "Words: {words}\n{}",
            ghostex_gx_protocol::plain_ask::OLDER_SHOWS_WORDS
        ),
    }
}

fn draws_boxes() -> bool {
    std::io::stdout().is_terminal() && std::env::var_os("TERM").is_none_or(|term| term != "dumb")
}

fn boxes(pin: &str) -> String {
    let group = if pin.chars().count() > 4 { 3 } else { 4 };
    let row = |label: &str, cell: &dyn Fn(char) -> String| {
        let mut line = format!("{label:<6}");
        for (index, character) in pin.chars().enumerate() {
            if index > 0 {
                line.push_str(if index % group == 0 { "   " } else { " " });
            }
            line.push_str(&cell(character));
        }
        line
    };
    [
        row("", &|_| "┌───┐".to_string()),
        row("PIN:", &|character| format!("│ {character} │")),
        row("", &|_| "└───┘".to_string()),
    ]
    .join("\n")
}
