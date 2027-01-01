//! Who may do what on this gxserver (GitHub #495, the 11.0.1 security release).
//!
//! - [`Principal`] is the caller behind a token, settled once at the auth gate; [`Capability`]
//!   is what it may do; [`route_access`] is what each route needs.
//! - [`SecurityState::require_owner_presence`] is the gate for every [`SensitiveAction`]: the
//!   call becomes an [`ApprovalRequest`] until the owner approves it with a signature from a
//!   biometric- or PIN-locked approver key ([`ApproverKeys`]), and the approval is spent on that
//!   one change.
//! - [`SessionTokens`] are the per-session `gxs_` tokens and the desktop's `gxo_` owner sessions.
//! - [`SecurityEvent`] is the stream the audit log and the approval UIs subscribe to.
//!
//! The contract other threads build on (pairing, Collab, the audit log) is written out in
//! `ai/security-tokens-and-approvals.md`; the wire types and the signed payload are in
//! `ghostex_gx_protocol::approval`.

mod approvals;
mod approver_keys;
mod capability;
mod events;
mod owner;
pub mod persist;
mod policy;
mod presence;
mod session_token_files;
mod session_tokens;

pub(crate) use approvals::random_b64;
pub use approvals::{
    expired_message, params_digest, ActionRequest, ApprovalError, ApprovalStore, Created,
    APPROVED_TTL_MS, GONE_MESSAGE, PAIRING_PENDING_TTL_MS, PENDING_TTL_MS,
};
pub use approver_keys::{
    approver_key_id, key_id_of, verify_approval_signature, ApproverKeyError, ApproverKeys,
};
pub use capability::{route_access, Capability, Principal, RouteAccess, SessionRole};
pub use events::SecurityEvent;
pub use ghostex_gx_protocol::approval::{ApprovalRequest, SensitiveAction};
pub use owner::{KeyRenamed, OwnerChallenges, OwnerError, OWNER_CHALLENGE_TTL_MS};
pub use policy::{
    opens_door, DOOR_SESSION_ENDPOINTS, DOOR_SESSION_TTL_MS, EASY_CONNECT_ENABLE,
    FIRST_KEY_HANDOFF_FILE, OWNER_KEY_RESUME, TOKEN_FILE_CODE_WINDOW_MS,
};
pub use presence::{requester_for, PresenceGrant, PresenceOutcome};
pub use session_tokens::{
    SessionTokens, OWNER_TOKEN_PREFIX, SESSION_TOKEN_ENV, SESSION_TOKEN_FILE_ENV,
    SESSION_TOKEN_IN_FILE, SESSION_TOKEN_PREFIX,
};

use std::{path::PathBuf, sync::Arc};

use ghostex_gx_protocol::approval::{ApprovalRequester, ApproverKey};
use tokio::sync::broadcast;

/// Pending requests, oldest first (owner's devices).
pub const APPROVALS_LIST_ENDPOINT: &str = "/api/listApprovalRequests";
/// One request, for its requester (to learn the answer) or the owner's devices.
pub const APPROVALS_READ_ENDPOINT: &str = "/api/readApprovalRequest";
/// Approve with `{ id, keyId, signature }` (owner's devices).
pub const APPROVALS_APPROVE_ENDPOINT: &str = "/api/approveApprovalRequest";
/// Deny with `{ id }` (owner's devices).
pub const APPROVALS_DENY_ENDPOINT: &str = "/api/denyApprovalRequest";
/// The registered approver keys (owner's devices).
pub const APPROVER_KEYS_LIST_ENDPOINT: &str = "/api/listApproverKeys";
/// Add an approver key `{ key }` (owner's devices); the first one directly, every later one
/// through an approved `addApproverKey`.
pub const APPROVER_KEYS_ENROLL_ENDPOINT: &str = "/api/enrollApproverKey";
/// Remove an approver key with `{ keyId }` (owner's devices).
pub const APPROVER_KEYS_REMOVE_ENDPOINT: &str = "/api/removeApproverKey";
/// Enroll the desktop's owner key `{ key }`: the first one from any local caller (trust on
/// first use), the same one again is a no-op, another one through an approved `addApproverKey`.
pub const OWNER_KEY_ENROLL_ENDPOINT: &str = "/api/enrollOwnerKey";
/// A one-time challenge for the owner key (any local caller).
pub const OWNER_CHALLENGE_ENDPOINT: &str = "/api/ownerChallenge";
/// `{ keyId, challenge, signature }` → `{ token, deviceId }`: the desktop's owner session.
pub const OWNER_SESSION_ENDPOINT: &str = "/api/openOwnerSession";
/// `{ id, keyId, signature }`: an enrolled owner key approves one waiting request for a new owner
/// key by signature (CDXC:Security 2026-11-17 in packages/gx-protocol/src/approval.rs).
pub const APPROVE_WITH_OWNER_KEY_ENDPOINT: &str = "/api/approveWithOwnerKey";
/// Whether an owner key and approver keys are enrolled, and who the caller is (any caller).
pub const SECURITY_STATUS_ENDPOINT: &str = "/api/securityStatus";
/// A computer the terminal let in proves its ask to manage this one through its SSH login
/// (`ghostex computer-code --prove-handover`; CDXC:Security 2026-11-17 DECISION at
/// `terminal_may_approve` in policy.rs).
pub const PROVE_OWNER_HANDOVER_ENDPOINT: &str = "/api/proveOwnerHandover";

pub const SECURITY_ENDPOINTS: &[&str] = &[
    APPROVALS_LIST_ENDPOINT,
    APPROVALS_READ_ENDPOINT,
    APPROVALS_APPROVE_ENDPOINT,
    APPROVALS_DENY_ENDPOINT,
    APPROVER_KEYS_LIST_ENDPOINT,
    APPROVER_KEYS_ENROLL_ENDPOINT,
    APPROVER_KEYS_REMOVE_ENDPOINT,
    OWNER_KEY_ENROLL_ENDPOINT,
    OWNER_CHALLENGE_ENDPOINT,
    OWNER_SESSION_ENDPOINT,
    APPROVE_WITH_OWNER_KEY_ENDPOINT,
    SECURITY_STATUS_ENDPOINT,
    PROVE_OWNER_HANDOVER_ENDPOINT,
];

/// Everything security-related one gxserver holds; cheap to clone (shared inside).
#[derive(Clone)]
pub struct SecurityState {
    /// This gxserver's id; part of every signed payload, so an approval for one computer can't
    /// be replayed on another.
    pub server_id: Arc<str>,
    pub approvals: ApprovalStore,
    pub approver_keys: ApproverKeys,
    /// The desktop app's owner keys (normally one per computer).
    pub owner_keys: ApproverKeys,
    pub owner_challenges: OwnerChallenges,
    pub session_tokens: SessionTokens,
    /// `None` in tests that need no disk.
    token_files: Option<session_token_files::SessionTokenFiles>,
    /// Connected computers the owner approved before option B (server id → when, ms): nothing
    /// reads them now; kept so `security.json` round-trips for an older gxserver started on it.
    approved_computers: Arc<std::sync::Mutex<std::collections::BTreeMap<String, u64>>>,
    /// Approvals remembered for good (`policy::remember_key`), key → when (ms).
    remembered: Arc<std::sync::Mutex<std::collections::BTreeMap<String, u64>>>,
    /// `gxserver/auth/security.json`; `None` in tests that need no disk.
    persist_path: Option<Arc<PathBuf>>,
    save_lock: Arc<std::sync::Mutex<()>>,
    events: broadcast::Sender<SecurityEvent>,
    /// When the token file made its "act as you" requests in the rate window.
    owner_key_requests: Arc<std::sync::Mutex<Vec<u64>>>,
    /// Recent owner-key request denials (CDXC:Security 2026-12-17, Q1837: 3 denials lock out 15m).
    owner_key_denials: Arc<std::sync::Mutex<Vec<u64>>>,
    /// Until when (ms) new owner-key requests are locked out after repeated denials.
    owner_key_locked_until: Arc<std::sync::Mutex<u64>>,
    /// The app's own "act as you" requests (they carried this start's value), never pushed out.
    app_owner_key_requests: Arc<std::sync::Mutex<std::collections::HashSet<String>>>,
    /// SHA-256 of the one-time value the app handed over at start (review round 2, R2-3 in `policy.rs`).
    first_key_secret_hash: Arc<std::sync::Mutex<Option<Vec<u8>>>>,
    /// Owner keys that open door sessions only (review M2 in `policy.rs`).
    door_only_keys: Arc<std::sync::Mutex<std::collections::BTreeSet<String>>>,
    /// Owner keys that signed `/api/approveWithOwnerKey` here: they sign nothing here again
    /// (CDXC:Security 2026-11-17 in `owner.rs`).
    retired_owner_keys: Arc<std::sync::Mutex<std::collections::BTreeSet<String>>>,
    /// Owner keys this computer's own app enrolled: never retired (`owner.rs`).
    app_owner_keys: Arc<std::sync::Mutex<std::collections::BTreeSet<String>>>,
    /// Door-only owner keys enrolled headlessly via a paired computer's `managerProof`
    /// (`key_id -> paired_device_id`), retired if that paired computer is removed.
    trusted_manager_keys: Arc<std::sync::Mutex<std::collections::BTreeMap<String, String>>>,
    /// Until when (ms) a pairing code shown to the token file (a terminal's `ghostex
    /// computer-code`) counts as just shown (`policy.rs`).
    token_file_code_until: Arc<std::sync::Mutex<u64>>,
    /// The computers this computer's terminal let in while only its own app owned it
    /// (CDXC:Security 2026-11-17 at `terminal_may_approve` in `policy.rs`).
    terminal_joins: Arc<std::sync::Mutex<Vec<policy::TerminalJoin>>>,
}

impl SecurityState {
    /// An empty state that is never saved (tests).
    pub fn new(server_id: &str) -> Self {
        Self {
            server_id: Arc::from(server_id),
            approvals: ApprovalStore::default(),
            approver_keys: ApproverKeys::default(),
            owner_keys: ApproverKeys::default(),
            owner_challenges: OwnerChallenges::default(),
            session_tokens: SessionTokens::default(),
            token_files: None,
            approved_computers: Arc::default(),
            remembered: Arc::default(),
            persist_path: None,
            save_lock: Arc::default(),
            events: broadcast::channel(256).0,
            token_file_code_until: Arc::default(),
            terminal_joins: Arc::default(),
            door_only_keys: Arc::default(),
            retired_owner_keys: Arc::default(),
            app_owner_keys: Arc::default(),
            trusted_manager_keys: Arc::default(),
            first_key_secret_hash: Arc::default(),
            owner_key_requests: Arc::default(),
            owner_key_denials: Arc::default(),
            owner_key_locked_until: Arc::default(),
            app_owner_key_requests: Arc::default(),
        }
    }

    /// The state saved in `auth_dir`, saved there again on every change.
    pub fn load(auth_dir: &std::path::Path, server_id: &str) -> std::io::Result<Self> {
        let path = persist::security_file(auth_dir);
        let saved = persist::load(&path)?;
        let mut state = Self::new(server_id);
        state.owner_keys.restore(saved.owner_keys);
        state.approver_keys.restore(saved.approver_keys);
        state.session_tokens.restore(saved.session_tokens);
        let files = session_token_files::SessionTokenFiles::new(auth_dir);
        let snapshot = state.session_tokens.snapshot();
        let recovered = files.bring_up_to_date(
            &snapshot
                .iter()
                .map(|entry| (entry.token.clone(), entry.file.clone()))
                .collect::<Vec<_>>(),
        );
        for (token, file) in &recovered {
            if let Some(entry) = snapshot.iter().find(|entry| &entry.token == token) {
                state
                    .session_tokens
                    .file_or(&entry.project_id, &entry.session_id, || file.clone());
            }
        }
        state.token_files = Some(files);
        let dropped = state.session_tokens.restore_owner(saved.owner_sessions);
        if dropped > 0 {
            eprintln!("[gxserver] dropped {dropped} saved full owner session(s): only door sessions are kept");
        }
        state.session_tokens.restore_door(saved.door_sessions);
        *state
            .door_only_keys
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) =
            saved.door_only_keys.into_iter().collect();
        *state
            .retired_owner_keys
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) =
            saved.retired_owner_keys.into_iter().collect();
        *state
            .app_owner_keys
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) =
            saved.app_owner_keys.into_iter().collect();
        *state
            .trusted_manager_keys
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = saved.trusted_manager_keys;
        *state
            .approved_computers
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = saved.approved_computers;
        *state
            .remembered
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = saved.remembered_approvals;
        state.approvals = ApprovalStore::load(
            auth_dir.join(approvals::APPROVAL_REQUESTS_FILE_NAME),
            now_ms(),
        );
        state.persist_path = Some(Arc::new(path));
        if !recovered.is_empty() {
            let _ = state.save();
        }
        Ok(state)
    }

    /// A request for `action` from `caller`: the one it already has waiting, or a new one, which
    /// replaces its older ones for the same thing. Tells the cards (`approvalRequestsChanged`):
    /// the new request, and each replaced one as expired with `replacedBy`.
    pub fn open_request(
        &self,
        caller: &Principal,
        requested_by: ApprovalRequester,
        action: &ActionRequest,
        now_ms: u64,
    ) -> approvals::Created {
        let created = self.approvals.create(caller, requested_by, action, now_ms);
        for request in &created.replaced {
            self.publish(SecurityEvent::ApprovalExpired {
                request: request.clone(),
            });
        }
        if created.is_new {
            self.publish(SecurityEvent::ApprovalRequested {
                request: created.request.clone(),
            });
        }
        if created.joined {
            self.publish(SecurityEvent::ApprovalAskersChanged {
                request: created.request.clone(),
            });
        }
        created
    }

    /// Ends the waiting request `id` for all who asked; false when it no longer waits.
    pub fn withdraw(&self, id: &str, why: &str, now_ms: u64) -> bool {
        let withdrawn = self.approvals.withdraw(id, why, now_ms);
        let ended = withdrawn.is_some();
        if let Some(request) = withdrawn {
            self.publish(SecurityEvent::ApprovalWithdrawn {
                request,
                why: why.to_string(),
            });
        }
        ended
    }

    /// [`Self::withdraw`], also when `id` was approved and that approval isn't spent yet.
    pub fn withdraw_unspent(&self, id: &str, why: &str, now_ms: u64) {
        if let Some(request) = self.approvals.withdraw_unspent(id, why, now_ms) {
            self.publish(SecurityEvent::ApprovalWithdrawn {
                request,
                why: why.to_string(),
            });
        }
    }

    /// The chat no longer waits for `id`, or for any request it shares with others
    /// ([`approvals::ApprovalStore::drop_asker`]).
    pub fn drop_asker(
        &self,
        id: Option<&str>,
        project_id: &str,
        session_id: &str,
        why: &str,
        now_ms: u64,
    ) {
        let dropped = self
            .approvals
            .drop_asker(id, project_id, session_id, why, now_ms);
        for request in dropped.left {
            self.publish(SecurityEvent::ApprovalAskersChanged { request });
        }
        for request in dropped.ended {
            self.publish(SecurityEvent::ApprovalWithdrawn {
                request,
                why: why.to_string(),
            });
        }
    }

    /// Writes the keys and session token hashes to disk (no-op without a path).
    pub fn save(&self) -> std::io::Result<()> {
        let Some(path) = &self.persist_path else {
            return Ok(());
        };
        let _guard = self
            .save_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        persist::save(
            path,
            &persist::PersistedSecurity {
                version: 1,
                owner_keys: self.owner_keys.list(),
                approver_keys: self.approver_keys.list(),
                session_tokens: self.session_tokens.snapshot(),
                owner_sessions: self.session_tokens.owner_snapshot(),
                approved_computers: self
                    .approved_computers
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .clone(),
                remembered_approvals: self
                    .remembered
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .clone(),
                door_only_keys: self
                    .door_only_keys
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .iter()
                    .cloned()
                    .collect(),
                door_sessions: self.session_tokens.door_snapshot(),
                retired_owner_keys: self
                    .retired_owner_keys
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .iter()
                    .cloned()
                    .collect(),
                app_owner_keys: self
                    .app_owner_keys
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .iter()
                    .cloned()
                    .collect(),
                trusted_manager_keys: self
                    .trusted_manager_keys
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .clone(),
            },
        )
    }

    /// Whether the owner approved `key` once already (`policy::remember_key`).
    pub fn is_remembered(&self, key: &str) -> bool {
        self.remembered
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .contains_key(key)
    }

    /// Keeps `key` approved for good, across restarts.
    pub fn remember(&self, key: &str, now_ms: u64) {
        self.remembered
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(key.to_string(), now_ms);
        let _ = self.save();
    }

    /// Every security event from now on. A slow subscriber loses the oldest events
    /// (`RecvError::Lagged`), never blocks gxserver.
    pub fn subscribe(&self) -> broadcast::Receiver<SecurityEvent> {
        self.events.subscribe()
    }

    pub fn publish(&self, event: SecurityEvent) {
        let _ = self.events.send(event);
    }

    /// A handler calls this after it ran a sensitive action (or an always-allowed change the
    /// log should show, such as turning Easy Connect off).
    pub fn record_performed(
        &self,
        action: SensitiveAction,
        target: Option<String>,
        caller: &Principal,
        ok: bool,
    ) {
        self.publish(SecurityEvent::SensitiveActionPerformed {
            action,
            target,
            caller: caller.clone(),
            ok,
        });
    }

    /// Marks lapsed requests expired and publishes them; run from a periodic sweep.
    pub fn expire_lapsed(&self, now_ms: u64) {
        for request in self.approvals.expire(now_ms) {
            self.publish(SecurityEvent::ApprovalExpired { request });
        }
    }

    /// The token for a session that is starting: the one it already holds, or a new one. Its file
    /// ([`Self::session_token_file`]) holds it from then on. `api_chat` is a GBot API chat.
    pub fn issue_session_token(
        &self,
        project_id: &str,
        session_id: &str,
        role: SessionRole,
        api_chat: bool,
    ) -> std::io::Result<String> {
        let earlier = self.session_tokens.held(project_id, session_id);
        let new = earlier.is_none();
        self.session_tokens
            .issue_session(project_id, session_id, role);
        let token = self.keep_session_token(project_id, session_id, role, api_chat, earlier)?;
        if new {
            self.publish(SecurityEvent::SessionTokenMinted {
                principal: Principal::Session {
                    project_id: project_id.to_string(),
                    session_id: session_id.to_string(),
                    role,
                },
            });
        }
        Ok(token)
    }

    /// A new token for a session whose terminal starts again with nothing of it running; its
    /// earlier one ends. Its waiting requests stay: they belong to the session, not the token.
    pub fn renew_session_token(
        &self,
        project_id: &str,
        session_id: &str,
        role: SessionRole,
        api_chat: bool,
    ) -> std::io::Result<String> {
        let earlier = self.session_tokens.held(project_id, session_id);
        if earlier.is_none() {
            return self.issue_session_token(project_id, session_id, role, api_chat);
        }
        self.session_tokens
            .mint_session(project_id, session_id, role);
        self.keep_session_token(project_id, session_id, role, api_chat, earlier)
    }

    /// Saves the token the session was just given and then writes its file: after a crash in
    /// between, the next start of gxserver writes it. When either fails, the session has `earlier`
    /// again (or no token), as if nothing had happened: unsaved, the new one would be lost with
    /// gxserver while the session runs on. That one is given back while its file still holds it.
    fn keep_session_token(
        &self,
        project_id: &str,
        session_id: &str,
        role: SessionRole,
        api_chat: bool,
        earlier: Option<session_tokens::SessionToken>,
    ) -> std::io::Result<String> {
        let tokens = &self.session_tokens;
        let files = self.token_files.as_ref();
        let file = files.and_then(|_| {
            tokens.file_or(project_id, session_id, || {
                session_token_files::SessionTokenFiles::new_file(api_chat)
            })
        });
        let token = tokens
            .held(project_id, session_id)
            .map(|held| held.token)
            .unwrap_or_default();
        let kept = self.save().and_then(|()| match files.zip(file.as_ref()) {
            Some((files, file)) => files.write(file, &token),
            None => Ok(()),
        });
        let Err(error) = kept else {
            return Ok(token);
        };
        let in_its_file = match earlier {
            Some(earlier) => {
                let token = earlier.token.clone();
                let has_file = files.is_none() || earlier.file.is_some();
                tokens.replace_session(project_id, session_id, role, earlier);
                has_file.then_some(token)
            }
            None => {
                tokens.revoke_session(project_id, session_id);
                None
            }
        };
        let _ = self.save();
        in_its_file.ok_or(error)
    }

    /// The file session `session_id` reads its token from, while it has one.
    pub fn session_token_file(&self, project_id: &str, session_id: &str) -> Option<PathBuf> {
        let file = self.session_tokens.held(project_id, session_id)?.file?;
        Some(self.token_files.as_ref()?.path(&file))
    }

    /// Revokes a session's token when the session ends, and removes its file.
    pub fn revoke_session_token(&self, project_id: &str, session_id: &str) {
        let file = self
            .session_tokens
            .held(project_id, session_id)
            .and_then(|held| held.file);
        let removed = self.session_tokens.revoke_session(project_id, session_id);
        if let (Some(files), Some(file)) = (&self.token_files, file) {
            files.remove(&file);
        }
        if removed.is_empty() {
            return;
        }
        let _ = self.save();
        let now = now_ms();
        for principal in removed {
            // Its requests still waiting go with it (CDXC:Security 2026-11-10 in
            // server/security_http.rs `note_request_event`).
            for request in self
                .approvals
                .withdraw_by(&principal, WITHDRAWN_SESSION_CLOSED, now)
            {
                self.publish(SecurityEvent::ApprovalWithdrawn {
                    request,
                    why: WITHDRAWN_SESSION_CLOSED.to_string(),
                });
            }
            if let Principal::Session {
                project_id,
                session_id,
                ..
            } = &principal
            {
                self.drop_asker(None, project_id, session_id, WITHDRAWN_SESSION_CLOSED, now);
            }
            self.publish(SecurityEvent::SessionTokenRevoked { principal });
        }
    }

    /// Adds an approver key: the first one directly (it is the owner's call, checked by the
    /// route), later ones only after the route spent an `addApproverKey` approval.
    pub fn add_approver_key(
        &self,
        mut key: ApproverKey,
        now_ms: u64,
    ) -> Result<ApproverKey, OwnerError> {
        key.added_at_ms = now_ms;
        let key = self.approver_keys.insert(key).map_err(OwnerError::Key)?;
        self.save()
            .map_err(|error| OwnerError::Save(error.to_string()))?;
        self.publish(SecurityEvent::ApproverKeyAdded { key: key.clone() });
        Ok(key)
    }
}

static INSTALLED: std::sync::OnceLock<SecurityState> = std::sync::OnceLock::new();

/// Makes `state` the one session launches read their tokens from (gxserver start; the first
/// call wins). Session launch code runs deep in the zmx and wmx providers, where `AppState`
/// isn't passed, like the Collab share and connected-computer registries.
pub fn install(state: &SecurityState) {
    let _ = INSTALLED.set(state.clone());
}

/// The file with the token of a session starting now, exported as [`SESSION_TOKEN_FILE_ENV`];
/// `Ok(None)` before [`install`] (tests) or when `SecurityState` has no disk store, and `Err` when
/// the key file or `security.json` can't be written (so the session refuses to start without a key
/// of its own). `coordinator_environment` is the session's coordinator variables
/// (`coordinators::coordinator_launch_environment`), which give its role. `nothing_runs` is what
/// `run_zmx_start_command` found: only then does the session get a new token. `api_chat` is a GBot
/// API chat (session_token_files.rs).
pub fn session_token_file_for_launch(
    project_id: &str,
    session_id: &str,
    coordinator_environment: &[(&'static str, String)],
    nothing_runs: bool,
    api_chat: bool,
) -> std::io::Result<Option<PathBuf>> {
    let Some(state) = INSTALLED.get() else {
        return Ok(None);
    };
    let role = coordinator_environment
        .iter()
        .find(|(key, _)| *key == crate::coordinators::COORDINATOR_ROLE_ENV)
        .map(|(_, value)| match value.as_str() {
            "coordinator" => SessionRole::Coordinator,
            "thread" => SessionRole::Thread,
            _ => SessionRole::Agent,
        })
        .unwrap_or(SessionRole::Agent);
    if nothing_runs {
        state.renew_session_token(project_id, session_id, role, api_chat)?;
    } else {
        state.issue_session_token(project_id, session_id, role, api_chat)?;
    }
    Ok(state.session_token_file(project_id, session_id))
}

/// The token session `session_id` holds now, for its Native host's channel secret, which is made
/// from it.
pub(crate) fn token_of_session(project_id: &str, session_id: &str) -> Option<String> {
    Some(
        INSTALLED
            .get()?
            .session_tokens
            .held(project_id, session_id)?
            .token,
    )
}

/// Revokes the tokens of sessions that no longer exist (`live` holds every session's
/// `(project id, session id)`); catches deletions that don't go through `/api/removeSession`,
/// such as a project removed with its sessions.
pub fn revoke_tokens_of_deleted_sessions(
    state: &SecurityState,
    live: &std::collections::HashSet<(String, String)>,
) {
    for (project_id, session_id) in state.session_tokens.sessions() {
        if !live.contains(&(project_id.clone(), session_id.clone())) {
            state.revoke_session_token(&project_id, &session_id);
        }
    }
}

/// Why a session's waiting requests are withdrawn when it ends.
pub const WITHDRAWN_SESSION_CLOSED: &str = "the session that asked was closed";

/// Milliseconds since the Unix epoch, the clock every approval timestamp uses.
pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or(0)
}
