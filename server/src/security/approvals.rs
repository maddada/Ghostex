//! The approval request store: create, list pending, approve, deny, expire, and spend an
//! approval on the one call it was made for. Saved in `gxserver/auth/approval-requests.json`, so a
//! request still waiting after a gxserver restart keeps its id, words and expiry.

mod askers;
mod mesh;

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex},
};

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
pub use ghostex_gx_protocol::approval::{expired_message, GONE_MESSAGE};
use ghostex_gx_protocol::approval::{
    ApprovalChoice, ApprovalRequest, ApprovalRequester, ApprovalStatus, MeshChange, SensitiveAction,
};
use ghostex_gx_protocol::pairing::short_pairing_pin;
use ghostex_gx_protocol::plain_step::PlainStep;
use rand::Rng;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::{approver_keys::ApproverKeyError, Principal};

/// How long a request waits for the owner.
pub const PENDING_TTL_MS: u64 = 10 * 60 * 1000;
/// How long a PIN-verified pairing or owner-key request waits (CDXC:Security 2026-12-17, Q1837:
/// tightened from 10 minutes to 3 minutes alongside PINs).
pub const PAIRING_PENDING_TTL_MS: u64 = 3 * 60 * 1000;
/// How long an approval stays spendable once signed.
pub const APPROVED_TTL_MS: u64 = 2 * 60 * 1000;
/// The longest an "act as you" request (`addApproverKey`) waits for the owner, whatever it was
/// stored with.
pub const OWNER_KEY_ASK_TTL_MS: u64 = PAIRING_PENDING_TTL_MS;
/// Decided requests stay readable this long (so the asking agent learns the answer), then go.
pub const DECIDED_RETENTION_MS: u64 = 30 * 60 * 1000;

/// One sensitive call, as the gate sees it: the action, what it is about, and its exact
/// parameters. The summary is written by gxserver from these, never taken from the caller.
#[derive(Clone, Debug)]
pub struct ActionRequest {
    pub action: SensitiveAction,
    pub target: Option<String>,
    /// The call's parameters without [`ghostex_gx_protocol::approval::APPROVAL_ID_PARAM`].
    pub params: Value,
    pub summary: String,
    pub detail: Option<String>,
    /// Any caller's identical pending request is reused, and may be spent by any caller that
    /// could ask for it (see [`ActionRequest::shared`]).
    pub shared: bool,
    /// How long the request waits for the owner, when not [`PENDING_TTL_MS`].
    pub pending_ttl_ms: Option<u64>,
    /// What this request is about for [`ApprovalStore::create`]'s replacing: a newer request with
    /// the same key from the same asker replaces the one still waiting. `None`: the action and
    /// its target (see [`ActionRequest::replace_key`]).
    pub replaces: Option<String>,
    /// The request's nonce when the asker made it ([`ActionRequest::nonce`]); random otherwise.
    pub nonce: Option<String>,
    /// The match PIN as the device that asks shows it.
    pub pin: Option<String>,
    /// What a phone asks to change in the mesh, for the app's card.
    pub mesh_change: Option<MeshChange>,
    /// Until when a paired phone answers this itself ([`ActionRequest::phone_answers_until`]).
    pub phone_answers_until_ms: Option<u64>,
    /// [`ActionRequest::choices`].
    pub choices: Vec<ApprovalChoice>,
    pub approve_label: Option<String>,
    /// [`ActionRequest::resume`].
    pub resume: Option<(&'static str, Value)>,
    /// The pairing key a computer asks to connect with ([`ApprovalRequest::asking_key`]).
    pub asking_key: Option<String>,
    /// [`ApprovalRequest::step`].
    pub step: Option<Box<PlainStep>>,
}

impl ActionRequest {
    pub fn new(action: SensitiveAction, summary: impl Into<String>) -> Self {
        Self {
            action,
            target: None,
            params: Value::Null,
            summary: summary.into(),
            detail: None,
            shared: false,
            pending_ttl_ms: None,
            replaces: None,
            nonce: None,
            pin: None,
            mesh_change: None,
            phone_answers_until_ms: None,
            choices: Vec::new(),
            approve_label: None,
            resume: None,
            asking_key: None,
            step: None,
        }
    }

    /// A step Autopilot held, in plain words.
    pub fn step(mut self, step: PlainStep) -> Self {
        self.step = Some(Box::new(step));
        self
    }

    /// The card's plain Approve says `approve`, and beside it stands one more way to say yes.
    pub fn choice(mut self, approve: &str, id: &str, label: &str) -> Self {
        self.approve_label = Some(approve.to_string());
        self.choices.push(ApprovalChoice {
            id: id.to_string(),
            label: label.to_string(),
        });
        self
    }

    /// Kept with the request from the start, as [`ApprovalStore::attach`] does later.
    pub fn resume(mut self, kind: &'static str, data: Value) -> Self {
        self.resume = Some((kind, data));
        self
    }

    /// A phone's ask to change the mesh.
    pub fn mesh_change(mut self, change: MeshChange) -> Self {
        self.params = serde_json::to_value(&change).unwrap_or_default();
        self.mesh_change = Some(change);
        self
    }

    /// A paired phone that is connecting two computers answers this one itself until `until_ms`:
    /// a hint for the desktop's card, never part of what is approved or by whom.
    pub fn phone_answers_until(mut self, until_ms: Option<u64>) -> Self {
        self.phone_answers_until_ms = until_ms;
        self
    }

    /// Sets the match PIN, as the device that asks shows it.
    pub fn pin(mut self, pin: impl Into<String>) -> Self {
        self.pin = Some(pin.into());
        self
    }

    /// [`ApprovalRequest::pin`]: what an app that knows four characters shows.
    pub fn short_pin(&self) -> Option<String> {
        self.pin
            .as_deref()
            .map(|pin| short_pairing_pin(pin).to_string())
    }

    /// [`ApprovalRequest::full_pin`]: only when the device that asks shows all of it.
    pub fn full_pin(&self) -> Option<String> {
        self.pin.clone().filter(|pin| short_pairing_pin(pin) != pin)
    }

    /// The request gets `nonce` (random, made by the asker), which words on its card come from.
    pub fn nonce(mut self, nonce: impl Into<String>) -> Self {
        self.nonce = Some(nonce.into());
        self
    }

    /// A newer request with the same `key` from the same asker replaces the one still waiting
    /// (a phone asking to pair again with the same device key, whatever its new words).
    pub fn replaces(mut self, key: impl Into<String>) -> Self {
        self.replaces = Some(key.into());
        self
    }

    /// The key a newer request replaces an older one by: [`ActionRequest::replaces`], else the
    /// action and its target. A Collab guest's message is never replaced: each one is its own
    /// question.
    pub fn replace_key(&self) -> Option<String> {
        if let Some(key) = &self.replaces {
            return Some(format!("{}:{key}", self.action.as_str()));
        }
        (self.action != SensitiveAction::CollabApproveGuestMessage).then(|| {
            format!(
                "{}:{}",
                self.action.as_str(),
                self.target.as_deref().unwrap_or("")
            )
        })
    }

    /*
    CDXC:Security 2026-11-08 WHY:
    User, on 11.1.0: "Man i see 1 million pin requests on my windows machine saying let the agents on x and x reach each other. Please don't do this! You spammed my machine with those, have like 50 open." A request about a thing rather than about the caller (letting another computer in) is one question however many callers ask it: the app's owner session and its token file, this app's renewal and the other computer's, all reuse the one that is waiting, so the owner answers once.
    */
    /// One request for this change whoever asks: an identical pending request from any caller is
    /// reused, and the approval may be spent by any caller that can ask for it.
    pub fn shared(mut self) -> Self {
        self.shared = true;
        self
    }

    /// Waits `ttl_ms` for the owner instead of [`PENDING_TTL_MS`].
    pub fn pending_ttl(mut self, ttl_ms: u64) -> Self {
        self.pending_ttl_ms = Some(ttl_ms);
        self
    }

    pub fn target(mut self, target: impl Into<String>) -> Self {
        self.target = Some(target.into());
        self
    }

    pub fn params(mut self, params: Value) -> Self {
        self.params = strip_approval_id(params);
        self
    }

    pub fn detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    pub fn params_digest(&self) -> String {
        params_digest(&self.params)
    }
}

/// Why the store refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ApprovalError {
    NotFound,
    NotPending(ApprovalStatus),
    /// Lapsed unanswered (or unused once approved); the words say what to do now.
    Expired(String),
    /// A newer request from the same asker for the same thing replaced it: approve that one.
    Replaced(String),
    Key(ApproverKeyError),
    /// The approval exists but was made for a different action, target or parameters.
    Mismatch,
    /// The approval is still waiting for the owner.
    StillPending,
    Denied,
    BadPayload(String),
    /// The caller is the one that asked: a request never approves itself.
    OwnRequest,
}

impl std::fmt::Display for ApprovalError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotFound => f.write_str(GONE_MESSAGE),
            Self::NotPending(status) => {
                write!(
                    f,
                    "This request was already answered ({}).",
                    status.as_str()
                )
            }
            Self::Expired(message) => f.write_str(message),
            Self::Replaced(_) => f.write_str(
                "A newer request for the same thing replaced this one. Approve that one instead.",
            ),
            Self::Key(error) => error.fmt(f),
            Self::Mismatch => f.write_str("This approval was given for a different change."),
            Self::StillPending => f.write_str("This request is still waiting for your approval."),
            Self::Denied => f.write_str("This request was denied."),
            Self::BadPayload(message) => f.write_str(message),
            Self::OwnRequest => {
                f.write_str("A request can't be approved by the one that asked for it.")
            }
        }
    }
}

/*
CDXC:Security 2026-11-10 WHY:
Gregg's report (gregg-approval-bug): waiting requests lived only in gxserver's memory, so after any restart, or once a newer request for the same thing was made, the card on the computer or phone held an id gxserver no longer had. Approve answered 404, the app said "already answered or ran out of time", and the fresh request sat unseen. The user (task 1 of 3): waiting requests are stored and come back after a restart with the same id, words and expiry; the same asker asking for the same thing gets the open request back; an id that was replaced points at the one that replaced it, and one that truly expired says so plainly. The pairing and Collab parts that finish an approved request keep what they need with it (`resume`), so approving a card shown before a restart still pairs the phone or sends the guest's message.
*/
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredRequest {
    request: ApprovalRequest,
    /// Who asked; only they (or the owner's devices) may read the request back.
    requester: Principal,
    /// [`ActionRequest::shared`]: any caller that can ask may read and spend it.
    #[serde(default)]
    shared: bool,
    /// [`ActionRequest::replace_key`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    replace_key: Option<String>,
    /// What the part of gxserver that asked keeps to finish the request once approved
    /// ([`ApprovalStore::attach`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    resume: Option<Resume>,
    /// Why it was withdrawn before anyone answered ([`ApprovalStore::withdraw_by`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ended: Option<String>,
    /// The user was alerted about it ([`ApprovalStore::note_announced`]).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    announced: bool,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Resume {
    kind: String,
    data: Value,
}

/// `gxserver/auth/approval-requests.json`.
#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SavedRequests {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    requests: Vec<StoredRequest>,
}

/// The file the requests are saved in, beside `security.json`.
pub const APPROVAL_REQUESTS_FILE_NAME: &str = "approval-requests.json";

/// What [`ApprovalStore::create`] did.
pub struct Created {
    pub request: ApprovalRequest,
    /// `false`: the asker's identical request was still waiting and is given back.
    pub is_new: bool,
    /// The asker joined one that others wait for ([`ApprovalRequest::also_asked_by`]).
    pub joined: bool,
    /// The asker's older requests for the same thing this one replaced (now `expired`).
    pub replaced: Vec<ApprovalRequest>,
}

impl StoredRequest {
    fn open_to(&self, caller: &Principal) -> bool {
        caller.is_owner_device()
            || self.requester == *caller
            || (self.shared && caller.has(super::Capability::RequestSensitiveAction))
    }
}

/// Saved on every change when it has a file ([`ApprovalStore::load`]); tests keep it in memory.
#[derive(Clone, Default)]
pub struct ApprovalStore {
    requests: Arc<Mutex<HashMap<String, StoredRequest>>>,
    path: Option<Arc<PathBuf>>,
    /// Requests that lapsed and are not announced yet ([`ApprovalStore::expire`]).
    lapsed: Arc<Mutex<Vec<ApprovalRequest>>>,
}

impl ApprovalStore {
    /// The requests saved at `path`, lapsed ones marked expired. A file that can't be read is
    /// moved aside and the store starts empty: the askers ask again, as before requests were saved.
    pub fn load(path: PathBuf, now_ms: u64) -> Self {
        let saved = match std::fs::read_to_string(&path) {
            Ok(text) => serde_json::from_str::<SavedRequests>(&text).unwrap_or_else(|error| {
                let aside = path.with_extension(format!("json.unreadable-{now_ms}"));
                let _ = std::fs::rename(&path, &aside);
                eprintln!(
                    "[security] {} couldn't be read ({error}); moved to {}",
                    path.display(),
                    aside.display()
                );
                SavedRequests::default()
            }),
            Err(_) => SavedRequests::default(),
        };
        let store = Self {
            requests: Arc::new(Mutex::new(
                saved
                    .requests
                    .into_iter()
                    // A restart cancels both Executor setup actions. Never trust an older daemon's
                    // plain decision or a restored copy of a spent approval.
                    .filter(|stored| !stored.request.action.is_executor_setup())
                    .map(|stored| (stored.request.id.clone(), stored))
                    .collect(),
            )),
            path: Some(Arc::new(path)),
            lapsed: Arc::default(),
        };
        {
            let mut requests = store.lock();
            store.sweep_and_save(&mut requests, now_ms);
            store.save(&requests);
        }
        store
    }

    /// Writes every request (no-op without a file). Called with the lock held, so writes never
    /// interleave.
    fn save(&self, requests: &HashMap<String, StoredRequest>) {
        let Some(path) = &self.path else {
            return;
        };
        let mut saved = SavedRequests {
            version: 1,
            requests: requests
                .values()
                .filter(|stored| !stored.request.action.is_executor_setup())
                .cloned()
                .collect(),
        };
        saved
            .requests
            .sort_by_key(|stored| stored.request.created_at_ms);
        let written = serde_json::to_vec_pretty(&saved)
            .map_err(std::io::Error::other)
            .and_then(|bytes| super::persist::write_file_private(path, &bytes));
        if let Err(error) = written {
            eprintln!("[security] approval requests not saved: {error}");
        }
    }

    /// A new pending request, or the identical one this caller already has pending; a new one
    /// replaces the caller's older requests for the same thing ([`ActionRequest::replace_key`]).
    pub fn create(
        &self,
        requester: &Principal,
        requested_by: ApprovalRequester,
        action: &ActionRequest,
        now_ms: u64,
    ) -> Created {
        let digest = action.params_digest();
        let replace_key = action.replace_key();
        let mut requests = self.lock();
        self.sweep_and_save(&mut requests, now_ms);
        let same_asker = |stored: &StoredRequest| {
            stored.request.status == ApprovalStatus::Pending
                && (stored.requester == *requester || (action.shared && stored.shared))
        };
        if let Some(existing) = requests.values_mut().find(|stored| {
            same_asker(stored)
                && stored.request.action == action.action
                && stored.request.target == action.target
                && stored.request.params_digest == digest
        }) {
            let joined = askers::join(existing, requested_by, now_ms);
            let request = existing.request.clone();
            if joined {
                self.save(&requests);
            }
            return Created {
                request,
                is_new: false,
                joined,
                replaced: Vec::new(),
            };
        }
        let request = ApprovalRequest {
            id: format!("apr_{}", random_b64(12)),
            action: action.action.clone(),
            target: action.target.clone(),
            summary: action.summary.clone(),
            detail: action.detail.clone(),
            params_digest: digest,
            nonce: action.nonce.clone().unwrap_or_else(|| random_b64(32)),
            requested_by,
            also_asked_by: Vec::new(),
            created_at_ms: now_ms,
            expires_at_ms: now_ms + action.pending_ttl_ms.unwrap_or(PENDING_TTL_MS),
            status: ApprovalStatus::Pending,
            decided_at_ms: None,
            decided_by: None,
            replaced_by: None,
            decided_by_kind: None,
            decided_understanding: Vec::new(),
            pin: action.short_pin(),
            full_pin: action.full_pin(),
            mesh_change: action.mesh_change.clone(),
            phone_answers_until_ms: action.phone_answers_until_ms,
            choices: action.choices.clone(),
            approve_label: action.approve_label.clone(),
            decided_choice: None,
            not_needed: false,
            asking_key: action.asking_key.clone(),
            step: action.step.clone(),
        };
        let mut replaced = Vec::new();
        if replace_key.is_some() {
            for stored in requests.values_mut() {
                if same_asker(stored) && stored.replace_key == replace_key {
                    stored.request.status = ApprovalStatus::Expired;
                    stored.request.decided_at_ms = Some(now_ms);
                    stored.request.replaced_by = Some(request.id.clone());
                    stored.resume = None;
                    replaced.push(stored.request.clone());
                }
            }
        }
        requests.insert(
            request.id.clone(),
            StoredRequest {
                request: request.clone(),
                requester: requester.clone(),
                shared: action.shared,
                replace_key,
                resume: action.resume.as_ref().map(|(kind, data)| Resume {
                    kind: kind.to_string(),
                    data: data.clone(),
                }),
                ended: None,
                announced: false,
            },
        );
        self.save(&requests);
        Created {
            request,
            is_new: true,
            joined: false,
            replaced,
        }
    }

    /// Keeps `data` with request `id` for the part of gxserver that asked (`kind`), so it can
    /// finish the request once approved, after a restart too ([`ApprovalStore::resumable`]).
    pub fn attach(&self, id: &str, kind: &str, data: Value) {
        let mut requests = self.lock();
        if let Some(stored) = requests.get_mut(id) {
            stored.resume = Some(Resume {
                kind: kind.to_string(),
                data,
            });
            self.save(&requests);
        }
    }

    /// The data of `kind` kept with request `id` ([`ApprovalStore::attach`]) while it waits or is
    /// approved and not yet spent.
    pub fn resume_of(&self, id: &str, kind: &str) -> Option<Value> {
        let requests = self.lock();
        let stored = requests.get(id)?;
        if !matches!(
            stored.request.status,
            ApprovalStatus::Pending | ApprovalStatus::Approved
        ) {
            return None;
        }
        stored
            .resume
            .as_ref()
            .filter(|resume| resume.kind == kind)
            .map(|resume| resume.data.clone())
    }

    /// Marks approved request `id` spent by gxserver itself, which made the change it allows the
    /// moment it was approved: nobody spends it later, and it never reads as approved-but-lapsed.
    pub fn spend_approved(&self, id: &str) -> Option<ApprovalRequest> {
        let mut requests = self.lock();
        let stored = requests.get_mut(id)?;
        if stored.request.status != ApprovalStatus::Approved {
            return None;
        }
        stored.request.status = ApprovalStatus::Consumed;
        stored.resume = None;
        let spent = stored.request.clone();
        self.save(&requests);
        Some(spent)
    }

    /// The requests still waiting or approved (not yet spent) that keep data of `kind`, with it.
    pub fn resumable(&self, kind: &str, now_ms: u64) -> Vec<(ApprovalRequest, Value)> {
        let mut requests = self.lock();
        self.sweep_and_save(&mut requests, now_ms);
        requests
            .values()
            .filter(|stored| {
                matches!(
                    stored.request.status,
                    ApprovalStatus::Pending | ApprovalStatus::Approved
                )
            })
            .filter_map(|stored| {
                let resume = stored
                    .resume
                    .as_ref()
                    .filter(|resume| resume.kind == kind)?;
                Some((stored.request.clone(), resume.data.clone()))
            })
            .collect()
    }

    /// The newest request that replaced `request` (following a chain of replacements), for
    /// `caller`; `None` when it wasn't replaced.
    pub fn replacement(
        &self,
        request: &ApprovalRequest,
        caller: &Principal,
        now_ms: u64,
    ) -> Option<ApprovalRequest> {
        let mut next = request.replaced_by.clone()?;
        // A chain is short; the bound only guards against a loop in an edited file.
        for _ in 0..32 {
            let found = self.read(&next, caller, now_ms)?;
            match found.replaced_by.clone() {
                Some(newer) => next = newer,
                None => return Some(found),
            }
        }
        None
    }

    /// Every pending request, oldest first.
    pub fn list_pending(&self, now_ms: u64) -> Vec<ApprovalRequest> {
        let mut requests = self.lock();
        self.sweep_and_save(&mut requests, now_ms);
        let mut pending: Vec<_> = requests
            .values()
            .filter(|stored| stored.request.status == ApprovalStatus::Pending)
            .map(|stored| stored.request.clone())
            .collect();
        pending.sort_by_key(|request| request.created_at_ms);
        pending
    }

    /// The request, for its requester or the owner's devices only.
    pub fn read(&self, id: &str, caller: &Principal, now_ms: u64) -> Option<ApprovalRequest> {
        let mut requests = self.lock();
        self.sweep_and_save(&mut requests, now_ms);
        requests
            .get(id)
            .filter(|stored| stored.open_to(caller))
            .map(|stored| stored.request.clone())
    }

    /// Approves request `id` on a click of `by` (one of your devices, checked by the route): no
    /// signature (CDXC:Security 2026-11-10 in security/policy.rs). A request never approves itself.
    pub fn approve_plain(
        &self,
        id: &str,
        by: &Principal,
        now_ms: u64,
    ) -> Result<ApprovalRequest, ApprovalError> {
        self.approve_plain_as(id, by, now_ms, false)
    }

    /// [`ApprovalStore::approve_plain`], where `own_ok` lets the caller that asked approve it: only
    /// for an ask a joined computer proved through its SSH login, which reached gxserver with the
    /// same token file the terminal approves with (CDXC:Security 2026-11-17 DECISION at
    /// `terminal_may_approve` in security/policy.rs).
    pub fn approve_plain_as(
        &self,
        id: &str,
        by: &Principal,
        now_ms: u64,
        own_ok: bool,
    ) -> Result<ApprovalRequest, ApprovalError> {
        self.approve_plain_understanding(id, by, now_ms, own_ok, &[], None)
    }

    /// [`ApprovalStore::approve_plain_as`], noting what the approving app's card worded in its own
    /// way (`understands`, GitHub #674's review) and which of the card's choices was taken.
    pub fn approve_plain_understanding(
        &self,
        id: &str,
        by: &Principal,
        now_ms: u64,
        own_ok: bool,
        understands: &[String],
        choice: Option<&str>,
    ) -> Result<ApprovalRequest, ApprovalError> {
        self.decide(id, by, now_ms, own_ok, understands, choice, None)
    }

    /// Only the live card whose signature the server verified may be approved this way.
    pub(crate) fn approve_executor(
        &self,
        verified: &ApprovalRequest,
        by: &Principal,
        now_ms: u64,
    ) -> Result<ApprovalRequest, ApprovalError> {
        self.decide(&verified.id, by, now_ms, false, &[], None, Some(verified))
    }

    #[allow(clippy::too_many_arguments)]
    fn decide(
        &self,
        id: &str,
        by: &Principal,
        now_ms: u64,
        own_ok: bool,
        understands: &[String],
        choice: Option<&str>,
        verified: Option<&ApprovalRequest>,
    ) -> Result<ApprovalRequest, ApprovalError> {
        let mut requests = self.lock();
        self.sweep_and_save(&mut requests, now_ms);
        let stored = requests.get_mut(id).ok_or(ApprovalError::NotFound)?;
        match &stored.request.status {
            ApprovalStatus::Pending => {}
            ApprovalStatus::Expired => return Err(lapsed(stored)),
            other => return Err(ApprovalError::NotPending(other.clone())),
        }
        if stored.request.action == SensitiveAction::MeshChange {
            return Err(ApprovalError::BadPayload(mesh::SIGNED_ONLY.to_string()));
        }
        if stored.request.action.is_executor_setup() {
            if verified != Some(&stored.request)
                || !matches!(by, Principal::Owner { .. } | Principal::Device { .. })
            {
                return Err(ApprovalError::Mismatch);
            }
        } else if verified.is_some() {
            return Err(ApprovalError::Mismatch);
        }
        if stored.requester == *by && !own_ok {
            return Err(ApprovalError::OwnRequest);
        }
        if let Some(choice) = choice {
            if !stored.request.choices.iter().any(|one| one.id == choice) {
                return Err(ApprovalError::BadPayload(
                    "This request doesn't offer that choice.".to_string(),
                ));
            }
            stored.request.decided_choice = Some(choice.to_string());
        }
        stored.request.status = ApprovalStatus::Approved;
        stored.request.decided_at_ms = Some(now_ms);
        stored.request.decided_by = Some(match by {
            Principal::Owner { device_id } | Principal::Device { device_id } => device_id.clone(),
            other => other.kind().to_string(),
        });
        stored.request.decided_by_kind = Some(by.kind().to_string());
        stored.request.decided_understanding = understands
            .iter()
            .filter(|word| word.len() <= 40)
            .take(8)
            .cloned()
            .collect();
        let spend_by = now_ms + APPROVED_TTL_MS;
        stored.request.expires_at_ms = if verified.is_some() {
            stored.request.expires_at_ms.min(spend_by)
        } else {
            spend_by
        };
        let approved = stored.request.clone();
        self.save(&requests);
        Ok(approved)
    }

    /// Withdraw just this caller's installation, including an unspent grant.
    pub(crate) fn cancel_executor(
        &self,
        id: &str,
        caller: &Principal,
        now_ms: u64,
    ) -> Result<ApprovalRequest, ApprovalError> {
        {
            let requests = self.lock();
            let stored = requests.get(id).ok_or(ApprovalError::NotFound)?;
            if !stored.request.action.is_executor_setup() || &stored.requester != caller {
                return Err(ApprovalError::Mismatch);
            }
        }
        self.deny(id, caller, now_ms)
    }

    /// Denying needs no signature: saying no only closes a door.
    pub fn deny(
        &self,
        id: &str,
        by: &Principal,
        now_ms: u64,
    ) -> Result<ApprovalRequest, ApprovalError> {
        let mut requests = self.lock();
        self.sweep_and_save(&mut requests, now_ms);
        let stored = requests.get_mut(id).ok_or(ApprovalError::NotFound)?;
        match &stored.request.status {
            ApprovalStatus::Pending | ApprovalStatus::Approved => {}
            ApprovalStatus::Expired => return Err(lapsed(stored)),
            other => return Err(ApprovalError::NotPending(other.clone())),
        }
        stored.request.status = ApprovalStatus::Denied;
        stored.request.decided_at_ms = Some(now_ms);
        stored.request.decided_by = Some(match by {
            Principal::Owner { device_id } | Principal::Device { device_id } => device_id.clone(),
            other => other.kind().to_string(),
        });
        stored.resume = None;
        let denied = stored.request.clone();
        self.save(&requests);
        Ok(denied)
    }

    /// Spends approval `id` on `action` for `caller`, who must be the one that asked (or one of
    /// the owner's devices). Single use: a second call with the same id fails.
    pub fn consume(
        &self,
        id: &str,
        caller: &Principal,
        action: &ActionRequest,
        now_ms: u64,
    ) -> Result<ApprovalRequest, ApprovalError> {
        let mut requests = self.lock();
        self.sweep_and_save(&mut requests, now_ms);
        let stored = requests
            .get_mut(id)
            .filter(|stored| stored.open_to(caller))
            .ok_or(ApprovalError::NotFound)?;
        if stored.request.action.is_executor_setup() && &stored.requester != caller {
            return Err(ApprovalError::Mismatch);
        }
        let lapsed_error = lapsed(stored);
        let request = &mut stored.request;
        if request.action != action.action
            || request.target != action.target
            || request.params_digest != action.params_digest()
        {
            return Err(ApprovalError::Mismatch);
        }
        match &request.status {
            ApprovalStatus::Approved => {}
            ApprovalStatus::Pending => return Err(ApprovalError::StillPending),
            ApprovalStatus::Denied => return Err(ApprovalError::Denied),
            ApprovalStatus::Expired => return Err(lapsed_error),
            other => return Err(ApprovalError::NotPending(other.clone())),
        }
        request.status = ApprovalStatus::Consumed;
        let consumed = request.clone();
        stored.resume = None;
        self.save(&requests);
        Ok(consumed)
    }

    /// Marks lapsed requests expired and returns them (for [`super::SecurityEvent::ApprovalExpired`]).
    pub fn expire(&self, now_ms: u64) -> Vec<ApprovalRequest> {
        let mut requests = self.lock();
        self.sweep_and_save(&mut requests, now_ms);
        drop(requests);
        std::mem::take(
            &mut *self
                .lapsed
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()),
        )
    }

    /// Sweeps: the newly expired wait for [`ApprovalStore::expire`] to be announced (a request that
    /// lapsed while a read or a list swept used to go unannounced, so its card and the security log
    /// never heard), and the file is written when anything changed.
    fn sweep_and_save(&self, requests: &mut HashMap<String, StoredRequest>, now_ms: u64) {
        let (expired, changed) = sweep(requests, now_ms);
        if !expired.is_empty() {
            self.lapsed
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .extend(expired);
        }
        if changed {
            self.save(requests);
        }
    }

    /// Retires request `id` if it still waits, as replaced by `newer` (its card closes; whoever
    /// asked reads `replacedBy` and may ask again). Returns it, now `expired`.
    pub fn push_out(&self, id: &str, newer: &str, now_ms: u64) -> Option<ApprovalRequest> {
        let mut requests = self.lock();
        let stored = requests.get_mut(id)?;
        if stored.request.status != ApprovalStatus::Pending {
            return None;
        }
        stored.request.status = ApprovalStatus::Expired;
        stored.request.decided_at_ms = Some(now_ms);
        stored.request.replaced_by = Some(newer.to_string());
        stored.resume = None;
        let pushed = stored.request.clone();
        self.save(&requests);
        Some(pushed)
    }

    /// Withdraws `requester`'s requests still waiting, because what asked went away (`why`, as
    /// in "the session that asked was closed"); returns them, now `expired`.
    pub fn withdraw_by(
        &self,
        requester: &Principal,
        why: &str,
        now_ms: u64,
    ) -> Vec<ApprovalRequest> {
        let mut requests = self.lock();
        let mut withdrawn = Vec::new();
        for stored in requests.values_mut() {
            // Others may wait for the same answer ([`ApprovalStore::drop_asker`]).
            if stored.request.action.is_made_on_approval() {
                continue;
            }
            if stored.requester == *requester && stored.request.status == ApprovalStatus::Pending {
                stored.request.status = ApprovalStatus::Expired;
                stored.request.decided_at_ms = Some(now_ms);
                stored.ended = Some(why.to_string());
                stored.resume = None;
                withdrawn.push(stored.request.clone());
            }
        }
        if !withdrawn.is_empty() {
            self.save(&requests);
        }
        withdrawn
    }

    /// Withdraws pending requests matching `action` and `target` (for example after an owner key
    /// was enrolled headlessly so its older manual approval card cannot linger).
    pub fn withdraw_for_target(
        &self,
        action: SensitiveAction,
        target: &str,
        why: &str,
        now_ms: u64,
    ) -> Vec<ApprovalRequest> {
        let mut requests = self.lock();
        let mut withdrawn = Vec::new();
        for stored in requests.values_mut() {
            if stored.request.status == ApprovalStatus::Pending
                && stored.request.action == action
                && stored.request.target.as_deref() == Some(target)
            {
                stored.request.status = ApprovalStatus::Expired;
                stored.request.decided_at_ms = Some(now_ms);
                stored.ended = Some(why.to_string());
                stored.resume = None;
                withdrawn.push(stored.request.clone());
            }
        }
        if !withdrawn.is_empty() {
            self.save(&requests);
        }
        withdrawn
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, StoredRequest>> {
        self.requests
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// Why a request that is `expired` can't be used: replaced by a newer one, withdrawn, or lapsed.
fn lapsed(stored: &StoredRequest) -> ApprovalError {
    match (&stored.request.replaced_by, &stored.ended) {
        (Some(newer), _) => ApprovalError::Replaced(newer.clone()),
        (None, Some(why)) => ApprovalError::Expired(format!("This request was withdrawn: {why}.")),
        (None, None) => ApprovalError::Expired(expired_message(&stored.request)),
    }
}

/// Marks lapsed requests expired and drops decided ones past their retention: the newly expired,
/// and whether anything changed (so the file is written only then).
fn sweep(
    requests: &mut HashMap<String, StoredRequest>,
    now_ms: u64,
) -> (Vec<ApprovalRequest>, bool) {
    let mut expired = Vec::new();
    for stored in requests.values_mut() {
        let request = &mut stored.request;
        let live = matches!(
            request.status,
            ApprovalStatus::Pending | ApprovalStatus::Approved
        );
        // An owner-key ask stored with a day's wait (17 Nov builds) lapses after the usual wait.
        if request.status == ApprovalStatus::Pending
            && request.action == SensitiveAction::AddApproverKey
        {
            request.expires_at_ms = request
                .expires_at_ms
                .min(request.created_at_ms.saturating_add(OWNER_KEY_ASK_TTL_MS));
        }
        if live && now_ms >= request.expires_at_ms {
            request.status = ApprovalStatus::Expired;
            request.decided_at_ms = Some(now_ms);
            stored.resume = None;
            expired.push(request.clone());
        }
    }
    let before = requests.len();
    requests.retain(|_, stored| {
        let request = &stored.request;
        let decided_at = request.decided_at_ms.unwrap_or(request.expires_at_ms);
        matches!(
            request.status,
            ApprovalStatus::Pending | ApprovalStatus::Approved
        ) || now_ms < decided_at + DECIDED_RETENTION_MS
    });
    let changed = !expired.is_empty() || requests.len() != before;
    (expired, changed)
}

/// Lowercase hex SHA-256 of `params` as canonical JSON (object keys sorted at every level).
pub fn params_digest(params: &Value) -> String {
    let mut canonical = String::new();
    write_canonical(params, &mut canonical);
    hex::encode(Sha256::digest(canonical.as_bytes()))
}

fn write_canonical(value: &Value, out: &mut String) {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<_> = map.keys().collect();
            keys.sort();
            out.push('{');
            for (index, key) in keys.into_iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                out.push_str(&Value::String(key.clone()).to_string());
                out.push(':');
                write_canonical(&map[key], out);
            }
            out.push('}');
        }
        Value::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_canonical(item, out);
            }
            out.push(']');
        }
        other => out.push_str(&other.to_string()),
    }
}

fn strip_approval_id(mut params: Value) -> Value {
    if let Value::Object(map) = &mut params {
        map.remove(ghostex_gx_protocol::approval::APPROVAL_ID_PARAM);
    }
    params
}

pub(crate) fn random_b64(bytes: usize) -> String {
    let mut random = vec![0_u8; bytes];
    rand::rng().fill_bytes(&mut random);
    URL_SAFE_NO_PAD.encode(random)
}
