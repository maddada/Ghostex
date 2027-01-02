//! Built-in tunnel sharing for Live pages and localhost ports (`server/src/sharing/`).

mod answer_box;
mod blocklist;
mod claude_page;
pub(crate) mod config;
pub(crate) mod http;
pub(crate) mod links;
pub(crate) mod manager;
mod notice;
mod online;
mod port_program;
mod provider;
mod proxy;
mod restore;

pub(crate) use http::{handle_sharing_http, SHARING_ENDPOINT, SHARING_ENDPOINTS};
pub(crate) use links::shared_pages;
pub(crate) use manager::ShareManager;
pub(crate) use provider::{OpenTunnelProvider, TunnelProvider};
