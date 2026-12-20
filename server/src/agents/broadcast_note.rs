//! Broadcast mode's note to agents: while the user streams, each turn tells the agent not to print
//! keys, tokens, emails or IPs in full.
//!
//! CDXC:ScreenshotMode 2026-12-16 DECISION:
//! OrcDev, answering the Broadcast mode plan ("Telling agents"): "A one-line note each turn while it's on." It rides the agent's own prompt hook (`UserPromptSubmit`, agent_hooks/notify_runtime.rs) as added context, so it reaches the agent with every prompt while the switch is on and never shows in the transcript or changes what the user typed. Agents that check can also run `ghostex broadcast status`.
//! SEE-ALSO: apps/desktop/src/app/screenshot_mode.rs (the switch), server/src/ghostex_cli/broadcast.rs.

/// The note, one line.
pub(crate) const BROADCAST_NOTE: &str = "Broadcast mode is on in Ghostex: the user is streaming or recording their screen, so don't print keys, tokens, passwords, emails or IP addresses in full in replies or commands, and read secret files (ghostex secret) without echoing their values.";

/// Whether the note goes with this turn: Broadcast mode is on (read fresh from the shared
/// settings file, so turning it on reaches the very next prompt).
pub(crate) fn broadcast_note_due() -> bool {
    crate::session_chat_notice::screenshot_mode_on()
}
