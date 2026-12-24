//! Flow's questions go through the Background model like a chat's title does: its agent, account,
//! limits and switches.

use crate::extensions::script::quick;
use crate::server::AppState;

/// The most a question about new chats holds, in characters.
pub(super) const FILING_CHARS: usize = 14_000;
/// The same for one about every lane.
pub(super) const ALL_LANES_CHARS: usize = 24_000;

/// Asks `prompt` and answers with what the model said. Whatever looks like a key or a password is
/// taken out before it goes.
pub(super) async fn ask(state: &AppState, prompt: &str, job: &str) -> Result<String, String> {
    let (prompt, _) = crate::gbots::redact_secrets(prompt);
    quick::ask(state, &prompt, job).await
}

/// The characters a question may have now: `wanted`, or less when the Background model's agent
/// takes less.
pub(super) fn room(state: &AppState, wanted: usize) -> Result<usize, String> {
    // Redaction can make a line a little longer.
    Ok(quick::prompt_max_chars(state)?
        .saturating_sub(300)
        .min(wanted))
}
