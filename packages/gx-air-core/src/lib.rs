//! What Gx Air's sidebar shows, from the same project and chat rows Gx Max's sidebar draws.
//!
//! `list` builds it, `search` finds in it. It reads no clock and no files: the app passes the rows and the time, and
//! `AirList::next_change_ms` says when the answer changes with the clock alone.

mod list;
mod search;

pub use list::{
    ARCHIVE_AFTER_DAYS, AirChat, AirDot, AirList, AirProject, AirSource, SESSIONS_SHOWN, build,
};
pub use search::{AirFound, AirPage, AirSearch};
