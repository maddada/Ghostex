pub(super) const KEEP_LABEL: &str = "Keep";

/// How long a saved secret's file is kept: `(value, menu label, the card's note, the saved
/// card's line)`, the default first.
///
/// CDXC:Secrets 2026-12-05 DECISION:
/// User: "lets please make it not save for 24h by default. let the user pick, but by default make it save without expiry but user can pick to save for 1 week or 1 month if they want from dropdown in the card". The open card has a Keep menu whose pick is sent as `answer.keep` with Save. The menu shows only when gxserver says it keeps the file for the time picked (`keepChoice` on the row); an older gxserver keeps today's 24 hour note and no menu.
/// SEE-ALSO: server/src/secret_requests/store.rs (`SecretKeep`, the sweep), apps/desktop/src/app/native_chat/secret_request.rs, apps/mobile/app/src/chat/native/cards/SecretRequestCard.tsx.
///
/// CDXC:Secrets 2027-01-02 DECISION:
/// User (Q4424): Add 1 hour, 1 day and 3 days before 1 week and 1 month. No expiry stays selected by default.
/// A server that refuses a shorter time must leave the card open with the same choice. Never retry with a longer time.
pub(super) const KEEP_CHOICES: [(&str, &str, &str, &str); 6] = [
    (
        "always",
        "No expiry",
        "Kept out of the chat. Saved to a private file only this agent's commands can read, with no expiry.",
        "Saved privately, no expiry",
    ),
    (
        "hour",
        "1 hour",
        "Kept out of the chat. Saved to a private file only this agent's commands can read, deleted after 1 hour.",
        "Saved privately for 1 hour",
    ),
    (
        "day",
        "1 day",
        "Kept out of the chat. Saved to a private file only this agent's commands can read, deleted after 1 day.",
        "Saved privately for 1 day",
    ),
    (
        "threeDays",
        "3 days",
        "Kept out of the chat. Saved to a private file only this agent's commands can read, deleted after 3 days.",
        "Saved privately for 3 days",
    ),
    (
        "week",
        "1 week",
        "Kept out of the chat. Saved to a private file only this agent's commands can read, deleted after 1 week.",
        "Saved privately for 1 week",
    ),
    (
        "month",
        "1 month",
        "Kept out of the chat. Saved to a private file only this agent's commands can read, deleted after 1 month.",
        "Saved privately for 1 month",
    ),
];

pub(super) fn keep_choice(
    value: &str,
) -> Option<&'static (&'static str, &'static str, &'static str, &'static str)> {
    KEEP_CHOICES.iter().find(|choice| choice.0 == value)
}

pub const UNSUPPORTED_KEEP: &str =
    "Secret not saved. Update Ghostex on the computer to use this expiry.";

/// Older servers report their list of allowed values as a bad request.
pub fn keep_rejected(message: &str) -> bool {
    message.contains("answer.keep must be")
}
