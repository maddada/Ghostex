//! Slack for a workspace's Claude chats, through Claude Code itself: each Claude account signs in
//! to Slack's own server as Claude's Slack app, once per workspace and computer, and a chat gets
//! only its own workspace's Slack. Works with any Claude sign-in, a one-year token included,
//! because Claude talks to Slack and not to claude.ai.
//!
//! - `store.rs`: which accounts are signed in, and the server as Claude knows it.
//! - `sign_in.rs`: `claude mcp login`, run for the user.
//! - `api.rs`: what Settings > Connectors reads and does.
//! - `launch.rs`: what a starting chat gets.
//!
//! CDXC:Connectors 2026-12-28 DECISION:
//! User, on the page "Slack without losing Claude's connectors" (Q3273): "Try it, then build it into Ghostex", which said "Connect Slack in Ghostex adds it for each Claude account and opens the sign-ins. This replaces your choice of 11 December, where Ghostex only explains how to connect Slack", with the note: "we need this slack connector thing to be also integrated into workspaces cuz i have 1 workspace for personal slack … and 1 for company slack".
//!
//! CDXC:Connectors 2026-12-28 WHY:
//! Slack lets in only apps from its Marketplace or a company's own, so the hub can't sign in to it. Claude Code may, as Slack's plugin for Claude Code does. Only Claude Code uses that app here: Ghostex never signs in as it, and never reads the sign-in. The plugin itself isn't used because it gives every chat on an account the same Slack.
//! SEE-ALSO: connectors/servers/catalog.rs (Slack's entry), connectors/cli/launch.rs (hands the chat its workspace), apps/desktop/src/app/window/settings_modal/tabs/connectors/claude_slack.rs (the page).

mod api;
mod launch;
mod sign_in;
mod store;

pub(crate) use api::{
    cancel_claude_slack_sign_in, claude_slack_status, finish_claude_slack_sign_in,
    sign_in_claude_slack, sign_out_claude_slack,
};
pub(crate) use launch::{claude_slack_args, workspace_mark, CLAUDE_SLACK_ENV};
pub(super) use store::signed_in;
