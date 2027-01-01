//! Gx Air (beta), "Bots mode" on screen: the same window with a much simpler outside. The bots and
//! projects are on the left, one chat is on the right, and everything inside them is Gx Max's own:
//! the store, the chats with their drafts and scroll place, the chat box, the Inbox, the Live pages,
//! approvals and limits.
//!
//! `switch` (which of the two this window shows, and what Gx Max gets back), `list` (the groups and
//! chats, worked out by `packages/gx-air-core`), `sidebar`, `groups`, `rows` and `faces` (the
//! sidebar), `header` (the chat's name over it), `details` (whose chat the details panel shows),
//! `name_and_face` and `projects` (making a project, and changing one), `first_start` (the window
//! over an empty Gx Air), `header_fade` (a chat passing under its name), `page_beside` (a Live page
//! beside the chat), `search` (the small search window).
//!
//! CDXC:GxAir 2026-12-30 DECISION:
//! User: "for gx air let's just call it "Bots mode" in the ui and call the main mode "Sessions mode"". Everything a user reads says so, also in the older decisions about Gx Air and Gx Max; code, setting keys and file names keep the old names, and a search for "Gx Air" still finds it. GBots, the team of bots, keeps its own name.
//!
//! CDXC:GxAir 2026-12-26 DECISION:
//! User: "it's 1 app with 2 interfaces basically", "i want it quick to switch and i want continuity between the 2", and of the chat, the Inbox and the Live pages "i dont want to reimplemnet chat transcript or the inbox or the live pages at all for now they are super good state". So nothing here draws a chat, the Inbox or a page: Gx Max's panes stay mounted and only the rail, the sidebar and the header around them are swapped.
//!
//! CDXC:GxAir 2026-12-26 DECISION:
//! User: "put it as disabled beta extension". While Gx Air is off in Settings > Extensions nothing of it runs or is drawn.

mod details;
mod faces;
mod first_start;
mod groups;
mod header;
mod header_fade;
mod list;
mod name_and_face;
mod page_beside;
mod projects;
mod rows;
mod search;
mod sidebar;
mod switch;

pub(crate) use first_start::draw_first_start_face;
pub(crate) use switch::{GxAir, SIDEBAR_WIDTH};
