//! The question Ghostex asks about banked limit resets that are about to expire, and what its
//! answer does.
//!
//! CDXC:AgentProviders 2026-12-24 DECISION:
//! User: "i loove that u told me bout this lets make sure we have this integrated in ghostex at a higher level". On the design page (Q2501 to Q2505) they picked: Ghostex itself writes one question in Ghostex AI's Inbox, 3 days before the resets expire; a yes uses each reset when that account's limit runs out, or 5 minutes before it expires; with Auto-redeem on it asks about work only. Of Plan work: "no no let's please make it a chat where we have a prepared prompt like the one i shared, but let user change it as he likes", so that answer puts a prepared prompt in Ghostex AI's chat box and sends nothing.
//! The question takes the place of the bell's red row for those resets, with one reminder 24 hours before. Without a Ghostex AI chat the bell's row stays as it was. Only the user's own answer spends a reset or lets one expire: an agent's never does.
//! SEE-ALSO: ../reset_watch.rs (the 5-minute pass that runs this and claims), ../../session_needs_you/api.rs (`route_board_answer`, which brings the answer here), packages/gx-chat-core/src/composer/draft_sync.rs (`PREPARED_DRAFT_CLIENT_ID`).

mod answer;
mod pass;
mod peers;
mod plan;
mod record;
mod words;

pub(crate) use answer::{is_question, note_answered, note_restored};
pub(super) use pass::{note_used, run, still_agreed, without_refused, Verdicts};
pub(crate) use peers::{read_endpoint_value, READ_ENDPOINT};
pub(super) use peers::{read_peers, PeerAsk};
pub(super) use record::reset_key;
pub(super) use words::post_used;
