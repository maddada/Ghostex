//! Quick Access host glue: `host.rs` runs the gx-core Quick Access model (store, client storage and
//! clock in, effects out), `storage.rs` is the client storage it reads and writes, `commands.rs`
//! performs the Commands rows that have no other owner, and `open_found.rs` opens the pages, Inbox
//! items, GBots, automations and lanes the search found.

pub(crate) mod commands;
pub(crate) mod host;
pub(crate) mod open_found;
pub(crate) mod storage;
