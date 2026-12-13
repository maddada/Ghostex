//! The main computer for connectors: the one computer that holds every connector sign-in. The
//! user's other computers send their agents' connector calls there over the link they already
//! have to it, and Settings > Connectors there shows and changes the main computer's sign-ins.
//!
//! - [`pick`]: which computer is the main one (Settings > Connectors' choice, by default the main
//!   computer of Settings > Sync) and whether it can be reached now.
//! - [`link`]: one call from this gxserver to the main computer's gxserver.
//! - [`forward`]: what this computer sends there: the agent's tool list and calls (the cards stay
//!   here), Settings' Composio rows and the browser's return from a Composio sign-in.
//! - [`peer`]: `/api/connectorsRemote`, what the main computer answers.
//! - [`watch`]: notices a change there (or the main computer going away) and tells this
//!   computer's agents and Settings.
//!
//! CDXC:Connectors 2026-12-11 DECISION:
//! User (Q1097 A, "Route through the main computer"): other computers forward connector calls (tool list, tool call, approval) to the main computer over their existing link, so there is one copy of each sign-in (Composio replaces its refresh token on every renewal, so copying sign-ins was ruled out). A sign-in started on a laptop finishes on the main computer: the sign-in page opens in the laptop's browser and the token lands on the main computer. While the main computer is off or unreachable, hub tools pause clearly: the agent gets a plain error saying the main computer is offline and to try again, and the Connectors page shows it. Which computer is main for connectors is a setting (by default the main computer picked in Settings > Sync, else this computer). Approval cards for a forwarded write still show in the chat that asked, on the computer the user is at.
//!
//! CDXC:Connectors 2026-12-11 WHY:
//! The card and the workspace's Ask/Allow/Never rules stay on the computer whose chat asked, so only the work that needs a sign-in crosses: listing tools, running a Composio tool, and planning, running and resuming an Executor call. A main computer on an older Ghostex answers `/api/connectorsRemote` with "not found" or "can't use", and then this computer keeps using its own connectors, as it did before. Like `/api/gbotsRemote`, only gxserver itself sends it (never the relay), and the main computer answers only a connected computer, and only while it is the main computer for connectors itself, so two computers that picked each other never pass a call back and forth.
//! SEE-ALSO: server/src/connected_computers/scope.rs and relay.rs (the peer endpoint and the relay's refusal), server/src/settings_sync/group_view.rs (the Sync main computer), apps/desktop/src/app/window/settings_modal/tabs/connectors/main_computer.rs (the row on Settings > Connectors).

mod forward;
mod link;
mod peer;
mod pick;
mod watch;

/// Executor setup never follows a main-computer redirect.
pub(super) fn other_main(state: &crate::server::AppState) -> Option<String> {
    let main = pick::main_computer(state);
    (!main.this_computer).then_some(main.name)
}

pub(crate) use forward::{finish_oauth_elsewhere, run_settings_action, source, workspace_tools};
pub(crate) use peer::{handle_connectors_remote, CONNECTORS_REMOTE_ENDPOINT};
pub(crate) use pick::{
    remember_state, set_connectors_main_computer, SET_CONNECTORS_MAIN_COMPUTER_ENDPOINT,
};
pub(crate) use watch::start_main_computer_watch;
