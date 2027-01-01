//! Connected computers: the computers this one's agents can start, message and read sessions on
//! (and that can do the same here), reached over the desktop app's connection to them.

pub(crate) mod agent_trial;
pub(crate) mod checks;
mod coordinator_calls;
mod held_sends;
mod http;
mod link_reply;
mod link_wire;
pub(crate) mod mesh;
mod older_link;
mod own_call;
pub(crate) mod pairs;
mod peer_listener;
pub(crate) mod probe;
pub(crate) mod reachability;
mod registry;
mod relay;
mod relay_watch;
mod saved_computers;
mod scope;
mod thread_scope;
pub(crate) mod user_acted;

pub use held_sends::read_known_computers;
pub(crate) use held_sends::{
    handle_held_sends_http, known_laptop, known_name, note_laptop, start_held_send_delivery,
    HELD_SEND_ENDPOINTS,
};
pub use http::this_computer_name;
pub(crate) use http::{handle_connected_computers_http, CONNECTED_COMPUTER_ENDPOINTS};
pub(crate) use older_link::asks_for_update;
pub(crate) use own_call::own_call;
pub(crate) use peer_listener::set_peer_listener_port;
#[cfg(test)]
pub(crate) use registry::issue_grant;
pub(crate) use registry::{
    app_connected, authorize_peer_token, find, forget_address, has_grant, is_platform,
    is_server_id, issue_server_link_grant, list, owner_issued, register, revoke_grant, unregister,
    ConnectedComputer, Direction, PeerAuthorization, Registration, DEFAULT_REGISTRATION_TTL,
};
pub(crate) use relay::parse_relay_path;
#[cfg(test)]
pub(crate) use relay::relayed_user_header;
pub(crate) use relay::{
    access_off_message, peer_refusal, read_over_link, relay, relay_base_url, relay_in_cooldown,
    RELAY_ROUTE_PREFIX,
};
pub(crate) use scope::{board_action, is_peer_allowed, marked_board_request, BOARD_ENDPOINT};

#[cfg(test)]
pub(crate) mod tests;
