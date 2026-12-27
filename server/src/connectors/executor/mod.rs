//! Executor through the user's own Executor CLI (an open-source tool hub): Ghostex finds the
//! computer's `executor`, shows and changes its one sign-in (`executor login`, `whoami`,
//! `logout`), runs Executor's installer when there is none, and gives agents Executor's tools
//! through one `executor mcp` relay. Apps and their accounts are managed in Executor itself.

pub(super) mod agent;
mod cli;
mod legacy;
mod local;
mod paths;
mod relay;
mod request;
pub(crate) use request::request_setup;
mod service;
mod setup;
mod signin;
pub(crate) use setup::setup;
mod status;
mod tool_list;

pub(crate) use legacy::remove as remove_old_executor;
pub(crate) use relay::stop as stop_relay;
pub(crate) use signin::{cancel_sign_in, sign_in, sign_out, use_this_computer};
pub(crate) use status::{install, set_changed_listener, status, stop_retries};
pub(crate) use tool_list::known_apps as known_executor_apps;
