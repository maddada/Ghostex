//! Islands (beta, macOS): the work area as lanes, each a long strip of live chats, terminals and
//! web pages beside each other, in place of today's window. Two buttons at the top of the rail switch between them
//! (app/sidebar_rail/window_modes.rs); they show once Islands is turned on in Settings.
//!
//! `packages/islands-core` knows where islands and lanes are and how they move. Here: `switch` (which
//! of the two this window shows), `saved` (the lanes in the window's saved layout), `open` (what
//! opening or closing a session does), `chats`, `terminals` and `pages` (the live ones), `body`,
//! `terminal_pane` and `page_pane` (what an island shows of them), `flow` (the sidebar's lanes, which these
//! are: the window only knows what of each is open and where), `lanes` (making, naming and deleting them),
//! `lone_pages` (the pages the sidebar has a row for),
//! `stage` with `driver`, `pointer`, `element`, `bar`, `menu` and `overview` (what is on screen),
//! `picture` and `bar_picture` (how a chat and its bar are drawn while they move or are small),
//! `popouts` (the chats and terminals in windows of their own), `project` (whose files and changes its views show), `doorstep` (typing into a chat that is not drawn yet), `inbox` (the Inbox in the strip's place), `keys`, and `control` (tests).
//!
//! CDXC:Islands 2026-12-23 DECISION:
//! The user calls today's window "Ghostex Classic" and this one "Ghostex Flow", so that is what people read: Classic and Flow (beta) on the rail's buttons, Ghostex Flow in Settings, the guide and `TERMS.md`. In code it stays Islands (`islandsEnabled` is saved in people's settings); an island is one panel of it.
//!
//! CDXC:Islands 2026-12-23 DECISION:
//! User: "i want you to go ahead and build the gpui islands into a button on the sidebar of ghostex but keep the current ui we have as another button in the sidebar so they live side by side for a bit while i work on the new beta infinite ui that you showed me". So Islands changes nothing in today's window, which keeps its panes, tabs and views while Islands is on screen and comes back as it was left; what only today's window can show goes there first (`leave_islands_for_todays_window`).
//!
//! CDXC:Islands 2026-12-23 DECISION:
//! User: "the concept of folders/git branches doesn't matter. we don't need to display it in the ui". An island shows its chat's title, agent and state, never a folder, path or branch. A project is a lane from the start (gx-core's `flow_lanes`), but only by its name, and nothing in Flow says that it is one.
//!
//! CDXC:Islands 2026-12-23 WHY:
//! The strip is an entity of its own beside the app's, so only it repaints while islands move. The app calls into it; it never calls the app back, but emits `StageChanged`, and `islands_reconcile` then brings the chats, the keyboard, the sidebar and the saved layout in line with what the strip shows. One direction each way keeps the two from borrowing each other.

mod bar;
#[cfg(target_os = "macos")]
mod bar_picture;
mod body;
mod card;
mod chats;
mod comeback;
// Never in a published app: the freeze detector's feature is what sets a local start's build apart
// from a release's (freeze_detector/heartbeat.rs).
#[cfg(all(
    target_os = "macos",
    any(debug_assertions, feature = "freeze-detector")
))]
pub(crate) mod control;
mod doorstep;
mod driver;
mod element;
mod flow;
mod inbox;
mod keys;
mod lanes;
mod lone_pages;
mod menu;
mod open;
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
#[cfg_attr(not(target_os = "macos"), path = "picture_live.rs")]
mod picture;
mod pointer;
mod popouts;
mod project;
mod saved;
mod stage;
mod switch;
mod tabs;
mod terminal_pane;
mod terminals;
mod view_pane;
mod views;

pub(crate) use lone_pages::LonePage;
pub(crate) use page_history::ISLAND_PAGE_PANE;
pub(crate) use switch::Islands;
