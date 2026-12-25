//! Who made the HTTP request being served, kept for the length of the request so `Actor::current`
//! can name it from any handler.

use std::future::Future;

use axum::http::HeaderMap;

use super::types::Actor;
use crate::auth::{bearer_token, hash_device_api_token, is_expected_gxserver_auth_token};

/// The session the `ghostex` CLI says it runs in (`GHOSTEX_SESSION_ID` and friends). Nothing
/// proves it until sessions have their own tokens, so the log shows it as "says session …".
pub const CALLER_SESSION_HEADER: &str = "x-ghostex-caller-session";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Caller {
    SharedToken {
        claimed_session: Option<String>,
    },
    PairedDevice {
        token_hash: String,
    },
    ConnectedComputer {
        server_id: String,
        name: String,
    },
    CollabGuest {
        share_id: String,
    },
    /// A session's own token or the desktop's owner session (crate::security, GitHub #495).
    Principal(crate::security::Principal),
    /// No token this gxserver knows (the request is refused, or it is an open route).
    Unknown,
}

tokio::task_local! {
    static CALLER: Caller;
    /// The signed approval the approvals gate spent on this request, if any: an entry the
    /// handler records for it carries it and reads as approved.
    static APPROVAL: std::cell::RefCell<Option<super::ApprovalRef>>;
}

/// Runs `future` with `caller` as the request's caller.
pub(crate) async fn with_caller<F: Future>(caller: Caller, future: F) -> F::Output {
    CALLER
        .scope(
            caller,
            APPROVAL.scope(std::cell::RefCell::new(None), future),
        )
        .await
}

/// The request's caller and the approval spent on it, for a task the request starts: a spawned
/// task does not inherit them, so it runs inside [`within`] with what this returned.
pub(crate) fn current() -> Option<(Caller, Option<super::ApprovalRef>)> {
    let caller = CALLER.try_with(Clone::clone).ok()?;
    Some((caller, request_approval()))
}

/// Runs `future` with the caller and approval [`current`] took from the request that started it;
/// `None` runs it as it is.
pub(crate) async fn within<F: Future>(
    scope: Option<(Caller, Option<super::ApprovalRef>)>,
    future: F,
) -> F::Output {
    match scope {
        Some((caller, approval)) => {
            CALLER
                .scope(
                    caller,
                    APPROVAL.scope(std::cell::RefCell::new(approval), future),
                )
                .await
        }
        None => future.await,
    }
}

/// [`within`] for work that runs on this thread from start to end.
pub(crate) fn within_sync<T>(
    scope: Option<(Caller, Option<super::ApprovalRef>)>,
    work: impl FnOnce() -> T,
) -> T {
    match scope {
        Some((caller, approval)) => CALLER.sync_scope(caller, || {
            APPROVAL.sync_scope(std::cell::RefCell::new(approval), work)
        }),
        None => work(),
    }
}

/// The approvals gate spent `approval` on the request being served (security_gates.rs).
pub(crate) fn note_approval(approval: super::ApprovalRef) {
    let _ = APPROVAL.try_with(|slot| *slot.borrow_mut() = Some(approval));
}

/// The approval spent on the request being served, if any.
pub(super) fn request_approval() -> Option<super::ApprovalRef> {
    APPROVAL
        .try_with(|slot| slot.borrow().clone())
        .ok()
        .flatten()
}

impl Caller {
    /// Classifies the request's bearer token the same way the auth gate does.
    pub(crate) fn from_headers(
        headers: &HeaderMap,
        auth_token: &str,
        device_tokens: &crate::auth::DeviceApiTokens,
        session_tokens: &crate::security::SessionTokens,
    ) -> Self {
        let Some(token) = bearer_token(headers) else {
            return Self::Unknown;
        };
        if is_expected_gxserver_auth_token(token, auth_token) {
            if let Some(owner_header) = headers
                .get(crate::connected_computers::pairs::OWNER_SESSION_HEADER)
                .and_then(|value| value.to_str().ok())
                .map(str::trim)
                .filter(|value| !value.is_empty())
            {
                if let Some(principal) = session_tokens.resolve(owner_header).or_else(|| {
                    session_tokens.resolve_door(owner_header, crate::security::now_ms())
                }) {
                    return Self::Principal(principal);
                }
            }
            let claimed_session = headers
                .get(CALLER_SESSION_HEADER)
                .and_then(|value| value.to_str().ok())
                .map(str::trim)
                .filter(|value| !value.is_empty() && value.len() <= 200)
                .map(str::to_string);
            return Self::SharedToken { claimed_session };
        }
        // A door session names the owner too (review M2 in security/policy.rs).
        if let Some(principal) = session_tokens
            .resolve(token)
            .or_else(|| session_tokens.resolve_door(token, crate::security::now_ms()))
        {
            return Self::Principal(principal);
        }
        if device_tokens.accepts(token) {
            return Self::PairedDevice {
                token_hash: hash_device_api_token(token),
            };
        }
        if let Some(crate::connected_computers::PeerAuthorization::Allowed { server_id, name }) =
            crate::connected_computers::authorize_peer_token(token)
        {
            return Self::ConnectedComputer { server_id, name };
        }
        if let Some(share) = crate::collab_shim::registry::authorize_token(token) {
            return Self::CollabGuest {
                share_id: share.share_id,
            };
        }
        Self::Unknown
    }
}

/// Whether the request being served came with the token file and named a session it runs in (the
/// CLI inside a Ghostex session pane that does not use its own session token). `false` outside a
/// request.
pub(crate) fn token_file_names_session() -> bool {
    claimed_session().is_some()
}

/// The session a request that came with the token file says it runs in.
pub(crate) fn claimed_session() -> Option<String> {
    CALLER
        .try_with(|caller| match caller {
            Caller::SharedToken { claimed_session } => claimed_session.clone(),
            _ => None,
        })
        .ok()
        .flatten()
}

pub(super) fn current_actor() -> Actor {
    let Ok(caller) = CALLER.try_with(Clone::clone) else {
        return Actor::Ghostex;
    };
    actor_of_caller(&caller)
}

/// Who `caller` is in the log, for an entry written outside the request that classified it (a
/// WebSocket's later frames).
pub(crate) fn actor_of_caller(caller: &Caller) -> Actor {
    match caller.clone() {
        Caller::SharedToken { claimed_session } => Actor::SharedToken { claimed_session },
        Caller::PairedDevice { token_hash } => paired_device_actor(&token_hash),
        Caller::ConnectedComputer { server_id, name } => {
            Actor::ConnectedComputer { server_id, name }
        }
        Caller::CollabGuest { share_id } => Actor::CollabGuest { name: share_id },
        Caller::Principal(principal) => Actor::from(&principal),
        Caller::Unknown => Actor::Ghostex,
    }
}

/// The paired phone a device token belongs to, by the hash stored with its row.
fn paired_device_actor(token_hash: &str) -> Actor {
    let paths = crate::paths::get_gxserver_paths(None);
    let device = crate::storage::open_gxserver_database(&paths)
        .ok()
        .and_then(|db| {
            crate::remote_access::repository::RemotePairingRepository::new(&db)
                .list_devices()
                .ok()
        })
        .and_then(|devices| {
            devices
                .into_iter()
                .find(|device| device.api_token_hash.as_deref() == Some(token_hash))
        });
    match device {
        Some(device) => Actor::PairedDevice {
            id: Some(device.id),
            name: device.name,
        },
        None => Actor::PairedDevice {
            id: None,
            name: "a paired phone".to_string(),
        },
    }
}
