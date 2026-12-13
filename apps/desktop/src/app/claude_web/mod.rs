//! Claude, Grok, Codex Web and Hermes Web: built-in browser views opened from the sidebar rail in place of
//! the sessions column. Each uses a browser profile specific to that view or account.
mod accounts;
mod codex;
mod column;
mod grok;
mod header;
mod header_buttons;
mod hermes;
mod place;
mod takeover;
mod view;

pub(crate) use accounts::*;
pub(crate) use codex::*;
pub(crate) use grok::*;
pub(crate) use header::*;
pub(crate) use place::*;
pub(crate) use takeover::*;
pub(crate) use view::*;
