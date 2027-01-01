//! What an approval asks that Autopilot must not do on its own; asked.rs says how it is told.

mod asked;
mod connector;
mod git;
mod github;
mod plain;
mod scripts;
mod staged;
mod words;

pub(crate) use asked::names_person_step;
pub(super) use asked::{asked, outside, Limit, Limits, POSTS};
pub(crate) use plain::plain_prompt;
pub(in crate::server) use plain::{plain_step, Request};
pub(in crate::server) use scripts::BSD_SED;
