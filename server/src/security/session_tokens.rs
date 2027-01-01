//! Per-session capability tokens (`gxs_`) and the desktop's owner sessions (`gxo_`).

use std::{
    collections::HashMap,
    sync::{Arc, RwLock},
};

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use rand::Rng;
use sha2::{Digest, Sha256};

use super::{persist::PersistedSessionToken, Principal, SessionRole};

/// Prefix of a session's own token.
pub const SESSION_TOKEN_PREFIX: &str = "gxs_";
/// Prefix of the desktop app's in-memory owner session.
pub const OWNER_TOKEN_PREFIX: &str = "gxo_";
pub use ghostex_agent_tools::session_token::{
    FILE_ENV as SESSION_TOKEN_FILE_ENV, IN_FILE as SESSION_TOKEN_IN_FILE,
    VALUE_ENV as SESSION_TOKEN_ENV,
};

/// One session's token.
#[derive(Clone)]
pub struct SessionToken {
    pub token: String,
    /// The file its processes read it from (`session_token_files.rs`), once it has one.
    pub(super) file: Option<String>,
    /// `PersistedSessionToken::channel_secret_from_token`.
    pub(crate) channel_secret_from_token: bool,
}

#[derive(Default)]
struct Tokens {
    /// SHA-256 of every live token → who it stands for (lookups never compare raw tokens).
    by_hash: HashMap<String, Principal>,
    /// `<project id>:<session id>` → the token its running processes hold.
    session_token: HashMap<String, SessionToken>,
    /// Owner session hashes, oldest first, with their device.
    owner_sessions: Vec<(String, String)>,
    /// Door sessions (review M2 in security/policy.rs): hash, device, lapses at (ms). Never in
    /// `by_hash`, so only [`SessionTokens::resolve_door`] knows them.
    door_sessions: Vec<(String, String, u64)>,
}

/// Owner sessions kept per device; opening another drops the oldest (an app restart opens one).
pub const OWNER_SESSIONS_PER_DEVICE: usize = 4;

/*
CDXC:Security 2026-12-26 WHY (replaces 2026-11-08, which kept one token until the session ended):
A session gets a new token, and its earlier one ends, only when its terminal is really started again: inside the per-session start gate, after nothing of it was found running (zmx/launch.rs `run_zmx_start_command`). A start that finds it running, or can't tell, issues the same token again, because zmx daemons outlive gxserver restarts and the running agent holds that token. The token is therefore kept in memory and in the 0600 `auth/security.json`. Since 2026-12-29 a session reads it from a file of its own whose path stays the same (session_token_files.rs), so what outlived the restart finds the present one there; a script of a session an older gxserver started, which holds the token itself, finds it in `security.json` (ghostex_cli/rpc.rs `present_session_token`). That file is as readable to a same-user program as the token file was, the documented limit of #495; what a session token adds over the token file is the session's identity and its revocation, not secrecy from other programs of the user.
*/
#[derive(Clone, Default)]
pub struct SessionTokens {
    inner: Arc<RwLock<Tokens>>,
}

impl SessionTokens {
    /// The token of session `session_id`: the one it already has, with its role brought up to
    /// date, or a new one. `true` when it is new.
    pub fn issue_session(
        &self,
        project_id: &str,
        session_id: &str,
        role: SessionRole,
    ) -> (String, bool) {
        let principal = Principal::Session {
            project_id: project_id.to_string(),
            session_id: session_id.to_string(),
            role: role.stored(),
        };
        let key = session_key(project_id, session_id);
        let mut tokens = self.write();
        if let Some(held) = tokens.session_token.get(&key).cloned() {
            tokens.by_hash.insert(hash_token(&held.token), principal);
            return (held.token, false);
        }
        let token = mint(SESSION_TOKEN_PREFIX);
        tokens.by_hash.insert(hash_token(&token), principal);
        tokens.session_token.insert(
            key,
            SessionToken {
                token: token.clone(),
                file: None,
                channel_secret_from_token: true,
            },
        );
        (token, true)
    }

    /// A new token for the session, revoking its earlier one.
    pub fn mint_session(&self, project_id: &str, session_id: &str, role: SessionRole) -> String {
        let token = mint(SESSION_TOKEN_PREFIX);
        let held = SessionToken {
            token: token.clone(),
            file: self
                .held(project_id, session_id)
                .and_then(|earlier| earlier.file),
            channel_secret_from_token: true,
        };
        self.replace_session(project_id, session_id, role, held);
        token
    }

    /// Makes `held` the session's only token; it may be the one the session has already.
    pub(super) fn replace_session(
        &self,
        project_id: &str,
        session_id: &str,
        role: SessionRole,
        held: SessionToken,
    ) {
        let hash = hash_token(&held.token);
        let mut tokens = self.write();
        let earlier = tokens
            .session_token
            .insert(session_key(project_id, session_id), held);
        if let Some(earlier) = earlier {
            tokens.by_hash.remove(&hash_token(&earlier.token));
        }
        tokens.by_hash.insert(
            hash,
            Principal::Session {
                project_id: project_id.to_string(),
                session_id: session_id.to_string(),
                role: role.stored(),
            },
        );
    }

    /// An owner session for the desktop app on `device_id`, after it proved the owner key.
    pub fn mint_owner(&self, device_id: &str) -> String {
        let token = mint(OWNER_TOKEN_PREFIX);
        let hash = hash_token(&token);
        let mut tokens = self.write();
        tokens.by_hash.insert(
            hash.clone(),
            Principal::Owner {
                device_id: device_id.to_string(),
            },
        );
        tokens.owner_sessions.push((hash, device_id.to_string()));
        let mut kept = tokens
            .owner_sessions
            .iter()
            .filter(|(_, device)| device == device_id)
            .count();
        while kept > OWNER_SESSIONS_PER_DEVICE {
            let Some(index) = tokens
                .owner_sessions
                .iter()
                .position(|(_, device)| device == device_id)
            else {
                break;
            };
            let (old, _) = tokens.owner_sessions.remove(index);
            tokens.by_hash.remove(&old);
            kept -= 1;
        }
        token
    }

    /// A door session for the desktop app on `device_id` (pairing codes, approvals and paired
    /// devices only), lapsing at `until_ms`. Like owner sessions, the newest few per device stay.
    pub fn mint_door(&self, device_id: &str, until_ms: u64, now_ms: u64) -> String {
        let token = mint(OWNER_TOKEN_PREFIX);
        let mut tokens = self.write();
        tokens.door_sessions.retain(|(_, _, until)| *until > now_ms);
        tokens
            .door_sessions
            .push((hash_token(&token), device_id.to_string(), until_ms));
        while tokens
            .door_sessions
            .iter()
            .filter(|(_, device, _)| device == device_id)
            .count()
            > OWNER_SESSIONS_PER_DEVICE
        {
            let Some(index) = tokens
                .door_sessions
                .iter()
                .position(|(_, device, _)| device == device_id)
            else {
                break;
            };
            tokens.door_sessions.remove(index);
        }
        token
    }

    /// The owner behind door session `token`, while it hasn't lapsed. Only the door's routes ask
    /// (`security::DOOR_SESSION_ENDPOINTS`).
    pub fn resolve_door(&self, token: &str, now_ms: u64) -> Option<Principal> {
        if !token.starts_with(OWNER_TOKEN_PREFIX) {
            return None;
        }
        let hash = hash_token(token);
        self.inner
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .door_sessions
            .iter()
            .find(|(known, _, until)| *known == hash && *until > now_ms)
            .map(|(_, device_id, _)| Principal::Owner {
                device_id: device_id.clone(),
            })
    }

    /// Ends every door session of device `device_id` (an owner key retired here); how many.
    pub fn drop_door_sessions_of(&self, device_id: &str) -> usize {
        let mut tokens = self.write();
        let before = tokens.door_sessions.len();
        tokens
            .door_sessions
            .retain(|(_, device, _)| device != device_id);
        before - tokens.door_sessions.len()
    }

    /// The door sessions to save (hashes only).
    pub fn door_snapshot(&self) -> Vec<super::persist::PersistedDoorSession> {
        self.inner
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .door_sessions
            .iter()
            .map(
                |(hash, device_id, until_ms)| super::persist::PersistedDoorSession {
                    hash: hash.clone(),
                    device_id: device_id.clone(),
                    until_ms: *until_ms,
                },
            )
            .collect()
    }

    /// Puts back the door sessions saved before a restart.
    pub fn restore_door(&self, saved: Vec<super::persist::PersistedDoorSession>) {
        self.write().door_sessions.extend(
            saved
                .into_iter()
                .map(|entry| (entry.hash, entry.device_id, entry.until_ms)),
        );
    }

    /// The owner sessions to save (hashes only).
    pub fn owner_snapshot(&self) -> Vec<super::persist::PersistedOwnerSession> {
        self.inner
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .owner_sessions
            .iter()
            .map(|(hash, device_id)| super::persist::PersistedOwnerSession {
                hash: hash.clone(),
                device_id: device_id.clone(),
            })
            .collect()
    }

    /*
    CDXC:Security 2026-11-17 FIX:
    Second review of the m7-arch unlock (finding 2): every new owner session is a door session (CDXC:Security 2026-11-17 in security/owner.rs), yet full owner sessions saved before the update were put back at start and kept every capability and the door for good, one obtained through the old relay included. The user: "Drop saved full owner_sessions on load (restore_owner), so pre-update full sessions die." Nothing is put back; the next save writes the list empty. An app holding one gets 401 and opens a door session, as for any other lapsed session.
    */
    /// Full owner sessions saved before a restart are dropped, never put back (above). Returns how
    /// many were dropped.
    pub fn restore_owner(&self, saved: Vec<super::persist::PersistedOwnerSession>) -> usize {
        saved.len()
    }

    pub fn resolve(&self, token: &str) -> Option<Principal> {
        if !ghostex_agent_tools::session_token::is_token(token)
            && !token.starts_with(OWNER_TOKEN_PREFIX)
        {
            return None;
        }
        self.inner
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .by_hash
            .get(&hash_token(token))
            .cloned()
    }

    /// Whether `token` is an open owner session (`gxo_`) of the desktop.
    pub fn is_owner_session(&self, token: &str) -> bool {
        token.starts_with(OWNER_TOKEN_PREFIX)
            && matches!(self.resolve(token), Some(Principal::Owner { .. }))
    }

    /// Whether `token` is a live session's own token (`gxs_`).
    pub fn is_session_token(&self, token: &str) -> bool {
        ghostex_agent_tools::session_token::is_token(token)
            && matches!(self.resolve(token), Some(Principal::Session { .. }))
    }

    /// Revokes the session's token; returns the principal it removed.
    pub fn revoke_session(&self, project_id: &str, session_id: &str) -> Vec<Principal> {
        let mut tokens = self.write();
        let Some(held) = tokens
            .session_token
            .remove(&session_key(project_id, session_id))
        else {
            return Vec::new();
        };
        tokens
            .by_hash
            .remove(&hash_token(&held.token))
            .into_iter()
            .collect()
    }

    pub fn revoke_token(&self, token: &str) -> Option<Principal> {
        let mut tokens = self.write();
        let principal = tokens.by_hash.remove(&hash_token(token))?;
        if let Principal::Session {
            project_id,
            session_id,
            ..
        } = &principal
        {
            tokens
                .session_token
                .remove(&session_key(project_id, session_id));
        }
        Some(principal)
    }

    /// The session tokens to save (owner sessions are never written).
    pub fn snapshot(&self) -> Vec<PersistedSessionToken> {
        let tokens = self
            .inner
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut saved: Vec<_> = tokens
            .session_token
            .iter()
            .filter_map(
                |(_, held)| match tokens.by_hash.get(&hash_token(&held.token)) {
                    Some(Principal::Session {
                        project_id,
                        session_id,
                        role,
                    }) => Some(PersistedSessionToken {
                        token: held.token.clone(),
                        project_id: project_id.clone(),
                        session_id: session_id.clone(),
                        role: *role,
                        file: held.file.clone(),
                        channel_secret_from_token: held.channel_secret_from_token,
                    }),
                    _ => None,
                },
            )
            .collect();
        saved.sort_by(|a, b| a.session_id.cmp(&b.session_id));
        saved
    }

    /// Puts back the session tokens saved before a restart.
    pub fn restore(&self, saved: Vec<PersistedSessionToken>) {
        let mut tokens = self.write();
        for entry in saved {
            if !ghostex_agent_tools::session_token::is_token(&entry.token) {
                continue;
            }
            tokens.by_hash.insert(
                hash_token(&entry.token),
                Principal::Session {
                    project_id: entry.project_id.clone(),
                    session_id: entry.session_id.clone(),
                    role: entry.role.stored(),
                },
            );
            tokens.session_token.insert(
                session_key(&entry.project_id, &entry.session_id),
                SessionToken {
                    token: entry.token,
                    file: entry.file,
                    channel_secret_from_token: entry.channel_secret_from_token,
                },
            );
        }
    }

    /// The token session `session_id` holds now, if it holds one.
    pub fn held(&self, project_id: &str, session_id: &str) -> Option<SessionToken> {
        self.inner
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .session_token
            .get(&session_key(project_id, session_id))
            .cloned()
    }

    /// The file session `session_id` reads its token from, named with `name` when it has none yet;
    /// `None` when the session holds no token.
    pub(super) fn file_or(
        &self,
        project_id: &str,
        session_id: &str,
        name: impl FnOnce() -> String,
    ) -> Option<String> {
        let mut tokens = self.write();
        let held = tokens
            .session_token
            .get_mut(&session_key(project_id, session_id))?;
        Some(held.file.get_or_insert_with(name).clone())
    }

    /// The `(project id, session id)` of every session that holds a token.
    pub fn sessions(&self) -> Vec<(String, String)> {
        self.snapshot()
            .into_iter()
            .map(|entry| (entry.project_id, entry.session_id))
            .collect()
    }

    fn write(&self) -> std::sync::RwLockWriteGuard<'_, Tokens> {
        self.inner
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

fn session_key(project_id: &str, session_id: &str) -> String {
    format!("{project_id}:{session_id}")
}

fn mint(prefix: &str) -> String {
    let mut random = [0_u8; 32];
    rand::rng().fill_bytes(&mut random);
    format!("{prefix}{}", URL_SAFE_NO_PAD.encode(random))
}

fn hash_token(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}
