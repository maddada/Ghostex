//! What Gx Air's sidebar shows, from the same project and chat rows Gx Max's sidebar draws.
//!
//! `list` builds it, `search` finds in it. It reads no clock and no files: the app passes the rows and the time, and
//! `AirList::next_change_ms` says when the answer changes with the clock alone.

mod list;
mod search;

pub use list::{
    ARCHIVE_AFTER_DAYS, AirChat, AirDot, AirGroup, AirList, AirProject, AirSource, GBOTS_GROUP,
    OTHER_GROUP, PROJECTS_GROUP, SESSIONS_SHOWN, build, group_of_space,
};
pub use search::{AirFound, AirPage, AirSearch};
