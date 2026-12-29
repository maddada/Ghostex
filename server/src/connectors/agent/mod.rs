//! Connectors as agents use them: the `ghostex connectors mcp` server every Claude and Codex
//! session loads asks gxserver for its workspace's connector tools and runs each call here, where
//! a call that would change something waits for Ghostex's card. Split by concern; the route
//! functions are re-exported.

mod api;
mod calls;
mod cards;
mod launch;
mod long_answer;
mod managed;
mod own_connectors;
mod revision;
mod rules;
mod rules_by_app;
mod server_calls;
mod session;
mod sign_in_row;
mod titles;
mod when_used;
mod whole_app;

pub(crate) use api::*;
pub(crate) use cards::answer_from_chat as answer_connector_card_from_chat;
pub(crate) use cards::button_allows as card_button_allows;
pub(crate) use cards::has_waiting_card;
pub(crate) use cards::waiting_card as waiting_connector_card;
pub(crate) use cards::waiting_cards_generation as waiting_connector_cards_generation;
// A coordinator's chat relays a thread's card (coordinators/relay.rs).
pub(crate) use cards::{
    card_labels as connector_card_labels, connector_card_outcome, deny_position, is_connector_card,
    label_of as connector_card_label_of, time_left as connector_card_time_left,
    Answer as ConnectorCardAnswer,
};
// Ghostex's own tools ask with the same card (crate::ghostex_tools).
pub(crate) use cards::{
    ask as ask_with_card, cancel_call as cancel_card_of_call, CardLook, CARD_TIMEOUT,
};
#[cfg(test)]
pub(crate) use cards::{
    hold_waiting_card as hold_waiting_connector_card,
    release_waiting_card as release_waiting_connector_card,
};
pub(crate) use launch::{
    acp_connector_mcp_servers, cli_connector_tool_args, full_gbot_terminal,
    native_connector_tool_args, opencode_connector_config_content, with_connector_tools,
    CODEX_GBOT_CONNECTOR_APPROVAL, CONNECTORS_MCP_SERVER_NAME,
};
#[cfg(test)]
pub(crate) use long_answer::save_for_test as save_long_answer_for_test;
pub(crate) use long_answer::{
    remove_project_answers as remove_project_connector_answers,
    remove_session_answers as remove_session_connector_answers,
    session_dir_if_present as connector_answers_dir_if_present, CONNECTOR_ANSWERS_DIR,
    INLINE_LIMIT_CHARS as CONNECTOR_INLINE_LIMIT_CHARS, MAX_FILE_MIB as CONNECTOR_ANSWER_MAX_MIB,
};
pub(crate) use revision::{bump_tools_revision, tools_revision};
pub(crate) use rules::forget_with_prefix as forget_rules_with_prefix;
// The Session details panel lists the apps of the workspace a session's agent gets.
pub(crate) use session::bind_caller as bind_connector_agent_caller;
pub(crate) use session::resolve_cached as resolve_connector_session;
pub(super) use session::AgentSession;
pub(super) use sign_in_row::finish_signed_in as finish_signed_in_rows;
pub(crate) use when_used::{
    connectors_a_program_provides, run_relay as run_connector_relay, when_used_args,
    with_connectors_when_used, EVERY_CHAT_SETTING as CONNECTORS_WITH_EVERY_CHAT_SETTING,
};
// What a call's tools are, from the provider that has them.
pub(super) use whole_app::{asks_on_its_own, AppRef, ToolFacts};
