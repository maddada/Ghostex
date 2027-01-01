//! Ghostex's own tools for agents in Native chats: the `ghostex` MCP server a Native host starts
//! with its agent (`ghostex tools mcp`, server/agent-tools/src/tools.rs). A tool is a `ghostex`
//! command under the same words, and one tool, `ghostex`, takes every other command. gxserver turns
//! each call into its command line and decides from that alone whether it runs, asks the user with a
//! card, or is refused; the MCP server then runs exactly that command. Split by concern.
//!
//! CDXC:AgentSandbox 2026-12-19 DECISION:
//! User (Q1997 "Everything as tools", Q1998 "Named tools, plus one for the rest", Q1999): agents in Native chats get Ghostex's commands as tools, the common ones under their own names and one `ghostex` tool for the rest; Terminal-based chats keep the `ghostex` command. Publishing a page, asking the user, keeping the chat's own to-dos and work items, and reading run without a question; messaging or starting another agent, and any command quiet.rs doesn't list, shows a card first, except in a chat set to Skip permissions.
//! CDXC:AgentSandbox 2026-12-19 WHY:
//! The decision is gxserver's and is made on the finished command line, never on a tool's name or in the MCP process, so a named tool and the same command through `ghostex` can't be treated differently. The session comes from the caller's own `gxs_` token, as for the connector tools.
//! SEE-ALSO: server/src/connectors/agent/ (the card and the other tool server), server/src/agent_folder_trust/codex_ghostex_rule.rs (Codex in a terminal).

mod api;
mod argv;
mod card;
mod decide;
mod launch;
mod quiet;
mod rules;
mod scope;
pub mod screenshot;

pub(crate) use api::{call_ghostex_tool, cancel_ghostex_tool_call, ghostex_tool_rules};
pub(crate) use card::command_on_card;
use ghostex_agent_tools::catalog;
pub use ghostex_agent_tools::catalog::{tool_list_for, MCP_SERVER_NAME, SERVER_ABOUT};
pub(crate) use launch::{
    acp_ghostex_mcp_server, acp_ghostex_mcp_servers_bundled, antigravity_tools_note,
    ensure_antigravity_acp_cli_sandbox_read_allow, is_bundled_ghostex_mcp_permission,
    native_tool_args, note_for_this_chat,
};
