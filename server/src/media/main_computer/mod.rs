//! Main-computer routing for Media Gen: one computer holds every API key, default model choice,
//! spending ledger, and the unified Media Gen gallery. Secondary computers forward Media Gen
//! setup, generation, and gallery reads there over their existing connected-computer link so
//! users configure Media Gen once and see all generations from every computer in one gallery.
//!
//! Mirrors `server/src/connectors/main_computer/`.

pub(crate) mod forward;
pub(crate) mod link;
pub(crate) mod peer;
pub(crate) mod pick;

pub(crate) use peer::{handle_media_remote, MEDIA_REMOTE_ENDPOINT, READ_SHAPE_OP};
pub(crate) use pick::{remember_state, SET_MEDIA_MAIN_COMPUTER_ENDPOINT};
