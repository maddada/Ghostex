//! The two MCP servers of Ghostex's own that run inside a chat: the connector tools
//! (`connectors.rs`) and Ghostex's commands as tools (`tools.rs`), and the relay that starts one of
//! the user's own connectors only when a chat uses it (`relay.rs`). Chats start them as `ghostex
//! connectors mcp` and `ghostex tools mcp`, which turn into `ghostex-mcp` (main.rs), the small
//! program here, and run the same code themselves where it is missing.
//!
//! CDXC:Connectors 2026-12-28 WHY:
//! One small process per chat, not one shared helper and not an HTTP address the agent connects to: the process carries its own chat's session token, so chats can't mix, nothing shared can crash, and it outlives a gxserver restart in our own code. An agent that connects to gxserver itself follows its own rules there. Measured with Claude Code 2.1.358 (2026-12-28): it reconnects after a minute without gxserver, but after seven minutes its connector tools were gone for the rest of the chat, and with `HTTP_PROXY` set it never reached the loopback address. The process costs about 0.35 MB on Linux; it was the whole gxserver program before (`ghostex connectors mcp`), and each copy of that kept about 10 MB, mostly its relocated tables, for itself: 75 copies held 800 MB on one PC.
//! SEE-ALSO: `become_agent_tools` in server/src/ghostex_cli/launchers.rs, server/src/connectors/agent/launch.rs and server/src/ghostex_tools/launch.rs (who starts them).

pub mod catalog;
pub mod claude_daemon;
pub mod connectors;
pub mod link;
pub mod relay;
mod relay_lists;
mod relay_program;
pub mod session_token;
pub mod stdio;
pub mod tools;
#[cfg(windows)]
pub mod windows_job;

#[cfg(test)]
ghostex_paths::isolate_test_process!("ghostex-agent-tools");
