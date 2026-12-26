//! What the sidebar has only in Ghostex Flow: the New pane row (`new_pane_row.rs`), and the panel of
//! what a Space holds, from its tile's menu (`space_panel.rs`, `space_panel_view.rs`).
//!
//! CDXC:Islands 2026-12-25 DECISION: User (Q135): "just revert the sidebar in flow mode to work exactly like the one in classic mode". So both windows have the one sidebar of Ghostex Classic, with its projects, rows, menus and dragging, and a click opens a chat in the strip of its project (since 2026-12-26 in the place of the chat used last there, app/row_open.rs). The lanes Flow listed in its place are gone, with their headers, their menus, the New lane box and the merges Flow suggested. Supersedes the 2026-12-24 decision here, which kept the lanes in Classic's look.

mod new_pane_row;
mod space_panel;
mod space_panel_view;
mod state;

pub(crate) use state::FlowListState;
