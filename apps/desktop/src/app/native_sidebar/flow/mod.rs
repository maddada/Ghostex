//! Ghostex Flow's list in the sidebar: lanes with their chats, then Ungrouped. gx-core's
//! `flow_lanes/sidebar.rs` says which rows there are and gx_store/flow_sidebar.rs keeps them up to
//! date; everything else of the sidebar is the one Ghostex Classic draws.
//!
//! - `state.rs`: the rows, the folds in motion and the chats as their rows draw them.
//! - `layout.rs`: where each row sits, folds in motion included.
//! - `list.rs`: the rows on screen.
//! - `lane_row.rs`, `page_row.rs`, `other_rows.rs`: the rows that are not chats.
//! - `header.rs`: New chat, New lane and the Space row.
//! - `agent_row.rs`: the chat with Flow, on top of the list.
//! - `merge_card.rs`: the lanes Flow thinks belong together, in a card under the list.
//! - `filed_notice.rs`: the notice after Flow filed a chat.
//! - `drag.rs`: dragging lanes and chats.
//! - `menus.rs`: the right-click menus.
//! - `actions.rs`: what a click on a lane does.
//! - `new_lane.rs`, `suggestions.rs`: the New lane box.
//! - `space_panel.rs`, `space_panel_view.rs`: what a Space holds, from its tile's menu.

mod actions;
mod agent_row;
mod drag;
mod filed_notice;
mod header;
mod lane_row;
mod layout;
mod list;
mod menus;
mod merge_card;
mod new_lane;
mod other_rows;
mod page_row;
mod space_panel;
mod space_panel_view;
mod state;
mod suggestions;

pub(crate) use agent_row::AgentRow;
pub(super) use drag::{LANE_DRAG, PAGE_DRAG};
pub(super) use lane_row::LANE_NAME;
pub(super) use page_row::{PAGE_ICON, PAGE_INDENT};
pub(crate) use state::{FlowListState, FlowView, lane_row_id, ungrouped_row_id};
