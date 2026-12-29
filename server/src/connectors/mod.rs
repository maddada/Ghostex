//! Connectors: the apps and tool servers agent sessions can use, set up on Settings >
//! Connectors, each workspace with its own. Split by concern; every submodule is re-exported here.

mod agent;
mod api;
mod claude_logins;
mod claude_slack;
mod cli;
pub(crate) mod codex_mcp;
mod composio;
mod events;
mod executor;
mod executor_api;
mod gate;
mod list_retry;
mod main_computer;
mod map;
mod owner_only;
mod reload;
mod servers;
mod space_apps;
mod store;
mod workspace;

pub(crate) use agent::*;
pub(crate) use api::*;
pub(crate) use claude_logins::{
    add_server_to_claude_login, check_claude_login_connectors, connected_added_servers,
    seen_claude_ai_apps, ADD_SERVER_ENDPOINT as ADD_SERVER_TO_CLAUDE_LOGIN_ENDPOINT,
    CHECK_ENDPOINT as CHECK_CLAUDE_LOGIN_ENDPOINT,
};
pub(crate) use claude_slack::*;
pub(crate) use cli::{
    cancel_connector_cli_sign_in, cancel_machine_gh_login, machine_gh_login,
    project_cli_env_for_acp, project_cli_env_for_acp_resume, set_connector_cli_client,
    sign_in_connector_cli, sign_in_machine_gh, sign_out_connector_cli, with_project_cli_env,
    with_project_cli_env_for_resume, MachineGhLogin,
};
pub(crate) use composio::{serve_oauth_redirect, OAUTH_REDIRECT_PATH};
pub(crate) use events::*;
pub(crate) use executor::{request_setup as request_executor_setup, setup as executor_setup};
pub(crate) use executor_api::*;
pub(crate) use gate::*;
pub(crate) use main_computer::{
    handle_connectors_remote, remember_state as remember_connectors_state, run_settings_action,
    set_connectors_main_computer, start_main_computer_watch, CONNECTORS_REMOTE_ENDPOINT,
    SET_CONNECTORS_MAIN_COMPUTER_ENDPOINT,
};
pub(crate) use map::{read_connectors_map, service_key as connector_service_key};
pub(crate) use owner_only::refused_for_agents as connectors_refused_for_agents;
pub(crate) use reload::{
    connectors_reload_state, handle_reload_session_connectors_http, resume_waiting_reloads,
    start_reload_watch,
};
pub(crate) use servers::{
    add_connector_server, refresh_connector_server, remove_connector_server,
    serve_server_oauth_redirect, sign_in_connector_server,
    OAUTH_REDIRECT_PATH as SERVERS_OAUTH_REDIRECT_PATH,
};
pub(crate) use space_apps::{keep_listed_apps, refused_in_space};
pub(crate) use workspace::{caller_workspace as connectors_caller_workspace, project_workspace};
