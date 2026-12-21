//! Settings > Chat Box and Settings > Chat Transcript: each page's rows beside a preview of what
//! they change (CDXC:Settings 2026-12-10 in chat_box.rs).
pub(super) mod chat_box;
mod motion;
mod page;
mod preview;
pub(super) mod transcript;

pub(crate) use motion::ChatLookMotion;
