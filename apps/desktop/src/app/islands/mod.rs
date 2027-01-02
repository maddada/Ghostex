//! Islands: the work area as one long strip for each project, of live chats, terminals and
//! web pages beside each other, in place of today's window. Two icons of the rail, Classic and Flow,
//! switch between them (`RAIL_FLOW_ITEM` in gx-core sidebar_rail.rs) while Islands is on in Settings.
//! Who starts in it, and the systems it is ready on: packages/settings-catalog/src/flow.rs.
//!
//! `packages/islands-core` knows where islands and lanes are and how they move. Here: `switch` (which
//! of the two this window shows), `saved` (the lanes in the window's saved layout), `open` (what
//! opening or closing a session does), `chats`, `terminals` and `pages` (the live ones), `body`,
//! `terminal_pane` and `page_pane` (what an island shows of them), `from_sidebar` (a session dragged there from the sidebar), `empty_project` (a strip with nothing open), `flow` (the sidebar's projects, which the
//! strips are: the window only knows what of each is open and where), `lanes` (what happens to whole strips),
//! `stage` with `driver`, `pointer`, `element`, `bar`, `bar_buttons`, `bar_signs`, `menu` and `overview` (what is on screen),
//! `picture`, `bar_picture` and `picture_files` (how a chat and its bar are drawn while they move or are small, and the overview's pictures on the disk),
//! `popouts` (the chats and terminals in windows of their own), `project` (whose files and changes its views show), `view_pages` with `code_runtimes` (the web pages of its views, and VS Code's servers), `finishing` (chats that left the strip and are kept out of sight), `doorstep` (typing into a chat that is not drawn yet), `workspace` (a swipe to a project of another workspace), `inbox` (the Inbox in the strip's place), `keys`, and `control` (tests).
//!
//! CDXC:Islands 2026-12-23 DECISION:
//! The user calls today's window "Ghostex Classic" and this one "Ghostex Flow", so that is what people read: Classic and Flow on the rail's buttons (Flow (beta) until 2026-12-27), Ghostex Flow in Settings, the guide and `TERMS.md`. In code it stays Islands (`islandsEnabled` is saved in people's settings); an island is one panel of it.
//!
//! CDXC:Islands 2026-12-23 DECISION:
//! User: "i want you to go ahead and build the gpui islands into a button on the sidebar of ghostex but keep the current ui we have as another button in the sidebar so they live side by side for a bit while i work on the new beta infinite ui that you showed me". So Islands changes nothing in today's window, which keeps its panes, tabs and views while Islands is on screen and comes back as it was left. Since 2026-12-25 nothing in Islands sends the user there: they were worried (2026-12-25) "how we'll lose some features of ghostex due to it like the files thing, vs code, terminal and some others too", so every view opens in the strip, or in its place (full_page.rs).
//!
//! CDXC:Islands 2026-12-26 DECISION:
//! User: "I removed the requirement for no git or folders for flow for now." So a chat's island shows its project, folder, branch and worktree as Classic does (`NativeChatConfig::in_flow`). It replaces the 2026-12-23 decision that kept them out of Flow.
//!
//! CDXC:Islands 2026-12-23 WHY:
//! The strip is an entity of its own beside the app's, so only it repaints while islands move. The app calls into it; it never calls the app back (but for the header's controls in its bar and menu, `bar_buttons`, which only reads the app), and emits `StageChanged`, and `islands_reconcile` then brings the chats, the keyboard, the sidebar and the saved layout in line with what the strip shows. One direction each way keeps the two from borrowing each other.

pub(crate) mod back_forward;
mod bar;
mod bar_buttons;
#[cfg(target_os = "macos")]
mod bar_picture;
mod bar_signs;
mod body;
#[cfg(any(target_os = "windows", target_os = "linux"))]
mod caption;
mod card;
mod chats;
#[cfg(any(target_os = "windows", target_os = "linux"))]
mod close_window;
mod code_runtimes;
mod comeback;
// Never in a published app: the freeze detector's feature is what sets a local start's build apart
// from a release's (freeze_detector/heartbeat.rs).
#[cfg(all(unix, any(debug_assertions, feature = "freeze-detector")))]
pub(crate) mod control;
mod doorstep;
mod driver;
mod element;
mod empty_project;
mod finishing;
mod flow;
mod from_sidebar;
mod full_page;
mod inbox;
mod keys;
mod lanes;
mod menu;
pub(crate) mod middle;
mod middle_click;
mod new_chat;
mod new_pane_menu;
pub(crate) use new_pane_menu::{set_view_pinned_in_settings, view_pinned};
mod open;
mod open_rows;
mod overview;
mod page_bar;
mod page_cover;
mod page_find;
mod page_history;
mod page_lanes;
mod page_links;
mod page_media;
mod page_menu;
mod page_notice;
mod page_pane;
mod page_sign_ins;
mod page_sleep;
mod page_swipe;
mod pages;
mod picked;
#[cfg_attr(not(target_os = "macos"), path = "picture_live.rs")]
mod picture;
#[cfg(not(target_os = "macos"))]
mod picture_files;
mod pointer;
mod popouts;
mod project;
mod saved;
mod stage;
pub(crate) mod start;
mod start_failed;
mod switch;
mod tabs;
mod terminal_computer;
mod terminal_pane;
mod terminals;
mod typed_early;
mod view_menu;
mod view_pages;
mod view_pane;
mod views;
pub(crate) mod words;
mod workspace;

pub(crate) use chats::workspace_key;
pub(crate) use keys::{
    key_goes_where_a_swipe_stops, overview_chord_label, overview_key_over_the_strip,
};
pub(crate) use page_history::ISLAND_PAGE_PANE;
pub(crate) use switch::Islands;
