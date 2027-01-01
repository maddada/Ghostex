//! `ghostex theme`: agents and you restyle Ghostex through the look settings, with a history that
//! Undo and redo walk and a "Theme changed" card in the chat of the agent that changed it.

pub(crate) mod art;
mod community;
mod community_fetch;
mod community_rules;
mod community_submit;
mod endpoint;
mod gallery;
mod journal;
mod look;
mod readability;

pub(crate) use endpoint::{handle_theme_http, THEME_ENDPOINT, THEME_SUBMIT_ENDPOINT};
pub(crate) use look::current as current_setting;
