//! What the sidebar has only in Ghostex Flow. The list itself, its rows and its headings are the
//! ones of Ghostex Classic, with a lane where that has a project (gx-core `sidebar_view/lanes.rs`,
//! gx_store/lane_list.rs, native_sidebar/listed.rs).
//!
//! CDXC:Islands 2026-12-24 DECISION: User, of a sidebar for Flow beside Classic's: "why we doing a separate sidebar in this case? they both look 99% alike i don't see the point to copy features 1 by 1 like this can't we reuse the classic sidebar just improve on it", with conditions "for when to show certain ghostex flow or classic layout stuff". So what both have is written once, in Classic's own files, and this folder holds only what a project has no equal of.
//!
//! - `state.rs`: what it keeps between frames.
//! - `lane_header.rs`: what a lane's header has that a project's has not.
//! - `page_row.rs`: a web page's row.
//! - `header.rs`: New chat, the Inbox and the Space row.
//! - `agent_row.rs`: the chat with Flow, on top of the list.
//! - `merge_card.rs`: the lanes Flow thinks belong together, in a card under the list.
//! - `filed_notice.rs`: the notice after Flow filed a chat.
//! - `drag.rs`: dragging lanes and chats.
//! - `menus.rs`: the right-click menus.
//! - `actions.rs`: what a click on a lane does.
//! - `new_lane.rs`, `suggestions.rs`: the box of New lane, a button in the sidebar's top row.
//! - `space_panel.rs`, `space_panel_view.rs`: what a Space holds, from its tile's menu.

mod actions;
mod agent_row;
mod drag;
mod filed_notice;
mod header;
mod lane_header;
mod menus;
mod merge_card;
mod new_lane;
mod page_row;
mod space_panel;
mod space_panel_view;
mod state;
mod suggestions;

pub(crate) use agent_row::AgentRow;
pub(super) use drag::{LANE_DRAG, PAGE_DRAG};
pub(super) use lane_header::LANE_NAME;
pub(crate) use lane_header::lane_header_actions;
pub(super) use menus::new_lane_menu_row;
pub(super) use page_row::{PAGE_ICON, PAGE_INDENT};
pub(crate) use state::{FlowListState, FlowView, lane_row_id, ungrouped_row_id};
