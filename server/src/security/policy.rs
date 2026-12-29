//! Which sensitive actions skip the owner's signed approval, and which approvals are remembered
//! once given: the one rule both gates read (`security_gates::gate` for whole routes, and
//! [`SecurityState::require_owner_presence`] for the handlers that ask themselves).

use ghostex_gx_protocol::approval::{ApprovalRequest, SensitiveAction};

use super::{ActionRequest, Principal, SecurityState};

/*
CDXC:Security 2026-11-16 DECISION:
User (W524, "Owner only"): only the Ghostex app on this computer or a paired phone makes pairing codes and approves new devices; agents running as the user must not. The token file is readable by every program of the user (its path is in every session's environment), so once this computer has an owner device (the app's owner key, kept in the OS key store, is enrolled, or a phone paired with its own token), the token file alone no longer:
- gets a pairing code without an Approve on the app or a phone (`ghostex computer-code` asks once, then gets codes for ten minutes, `TOKEN_FILE_CODE_WINDOW_MS`; since 2026-11-17 Q3723 it gets the code at once, CDXC:Security 2026-11-17 DECISION at `pairing_code_gate` in remote_access/http.rs);
- approves a device asking to pair, a terminal's pairing code or another owner key (`/api/approveApprovalRequest` refuses it; it may still deny, which only closes a door);
- adds an owner key without such an Approve (`addApproverKey`).
The app proves itself with its owner session (`/api/openOwnerSession`, signed by the owner key), which it opens for these calls only; every other call it makes, and everything else the token file does, is unchanged. Until this computer has any owner device (a new install, or a server without the app and no phone yet), the token file still keeps the door, or nobody could pair the first phone. A program running as the user that rewrites gxserver's own files can still change all this (the same-user limit). This narrows the 2026-11-10 decision below for the door only.
*/
/*
CDXC:Security 2026-11-16 FIX:
Review B2 of the owner-only door: the two minutes after the first start with this rule let the token file add an owner key even where the app's key was already enrolled or a phone paired, took any key, stayed open after the first one, and opened again when an unreadable `security.json` was moved aside. An upgrade is exactly when gxserver restarts with agent sessions still running. The user kept the window for its intent (the app that started gxserver enrolls without a card), so it now takes a key only while this computer has no owner key and no paired phone, and closes with the first key: the same rule as the first key on a new computer, so it needs no timer of its own. A computer upgraded with a phone but without the app's key asks the phone once. A paired phone in the database marks the computer as owned at every start (`note_owner_device`, server/foreground.rs), so a `security.json` moved aside never reopens it where a phone is paired.
*/
/// Remembered once this computer has an owner device (a paired phone; an owner key counts by
/// itself): from then on the token file alone no longer keeps the door.
pub const OWNER_DEVICE: &str = "ownerDevice";
/*
CDXC:Security 2026-11-16 FIX:
Review round 2 (R2-3): on a computer without the app, the first owner key went in from the token file with no card, so an agent could make itself the only keeper of the door and `ghostex computer-code` would then wait for an app or phone that doesn't exist. The first key now needs a one-time value the app hands gxserver as it starts it: the app writes it to `auth/first-key-handoff` (0600) just before it launches gxserver, gxserver reads and deletes that file first thing at start (server/foreground.rs), keeps only its hash in memory, never puts it in any environment, and spends it on the first key (`take_first_key`). On a computer where the app never starts gxserver, no key can be added without an Approve, so the token file keeps the door until a phone pairs and `ghostex computer-code` works there as before. Where gxserver was started by something else (the CLI, a restart outside the app), the app stays on the token file, which still keeps the door there, until the app next starts gxserver. Known same-user limits (review round 3, R3-1): whoever starts gxserver picks the value. gxserver takes whatever file is there when it starts, so any program running as the user can write that file itself and start gxserver (the gxserver binary, `launchctl kickstart`, a detached process), then add the first key with that value; on a computer without the app and without a phone that makes it the only one who can approve, and the user is locked out until the reset in Help. It could also read the file in the moment between the app writing it and gxserver deleting it. The app deletes a file gxserver didn't take (a failed launch, or a gxserver that was already running), so none is left lying around. Where the token file already kept the door, this adds no power beyond that lockout.
*/
/*
CDXC:Security 2026-11-16 FIX:
Review round 3 (R3-2): the cap of three waiting "act as you" requests could be filled by any token-file holder, so the app's own request was refused here or on a connected computer. Now a request that carries this start's one-time value (this computer's app) is never capped or pushed out; any other new request pushes out the oldest waiting one that isn't the app's (as replaced, so its asker may ask again); and the token file makes at most `OWNER_KEY_REQUESTS_PER_HOUR` new ones an hour. Past that it is refused with plain words, which the asking app shows, and the security log notes it once an hour.
*/
/// New "act as you" requests the token file may make in a 15-minute window
/// (CDXC:Security 2026-12-17, Q1837: tightened from 12/hour to 3/15 min alongside 4-char PINs).
pub const OWNER_KEY_REQUESTS_PER_WINDOW: usize = 3;
/// Window (and post-denial lockout duration) for owner-key requests: 15 minutes.
pub const OWNER_KEY_REQUEST_WINDOW_MS: u64 = 15 * 60 * 1000;
/// Denials within [`OWNER_KEY_REQUEST_WINDOW_MS`] that trigger a 15-minute lockout.
pub const OWNER_KEY_DENIAL_LOCKOUT_THRESHOLD: usize = 3;

/// Compares two hashes without stopping at the first difference.
fn same_bytes(left: &[u8], right: &[u8]) -> bool {
    left.len() == right.len()
        && left
            .iter()
            .zip(right)
            .fold(0_u8, |differ, (a, b)| differ | (a ^ b))
            == 0
}

/// The file the app writes its one-time value to just before it starts gxserver (in `auth/`).
pub const FIRST_KEY_HANDOFF_FILE: &str = "first-key-handoff";

/// How long one Approve lets the token file get pairing codes (`ghostex computer-code`'s idle limit).
pub const TOKEN_FILE_CODE_WINDOW_MS: u64 = 10 * 60 * 1000;

/// The data an owner-key request keeps (`ApprovalStore::attach`): the key and its scope
/// (`doorOnly`), so gxserver lets the key in the moment the owner approves.
pub const OWNER_KEY_RESUME: &str = "ownerKey";

/// A computer this computer's terminal let in while only its own app owned it
/// (CDXC:Security 2026-11-17 DECISIONs at `terminal_may_approve`). Kept in memory: after a
/// restart that computer asks again through a new join.
#[derive(Clone, Debug)]
pub struct TerminalJoin {
    /// Its pairing request.
    pub id: String,
    /// The name it gave itself.
    pub name: String,
    pub at_ms: u64,
    /// SHA-256 of its one-time handover secret, until it is spent.
    secret_hash: Option<Vec<u8>>,
    /// The secret was handed out (once, with its finished pairing).
    secret_given: bool,
    /// Its ask to manage this computer, once proven through its SSH login.
    handover_request: Option<String>,
}

/*
CDXC:Security 2026-11-16 FIX:
Review M2 of the owner-only door: the session the app opens for the door was a full owner session (every capability, secrets included, no end), while the card that lets it in says it shows codes and approves devices. The app now asks for a door session (`scope: "door"` on `/api/openOwnerSession`): it is never in the owner session table, so no route, socket or relay but the door's own (`DOOR_SESSION_ENDPOINTS`) knows it, and it lapses after `DOOR_SESSION_TTL_MS` (the app opens a new one, no card: the key is enrolled). A key enrolled with `scope: "door"` (this app's keys, and a key let in through its card) opens only door sessions. An app from before this (11.2.2 and earlier keep their owner session for every call) enrolls without a scope and opens a full session as before; its card says that it acts as you for everything here.
*/
/// How long a door session works before the app opens another.
pub const DOOR_SESSION_TTL_MS: u64 = 12 * 60 * 60 * 1000;
/// The only routes a door session opens (review M2 above): pairing codes, approvals and paired
/// devices, the signed ask that has another computer connect back here, and Settings > Connectors'
/// owner-only Executor and rule changes (`OWNER_ONLY` in
/// `server/src/connectors/owner_only.rs`).
///
/// CDXC:Connectors 2026-12-08 FIX:
/// Every owner session opened by the desktop app is a door session (`open_owner_session` in
/// `server/src/security/owner.rs`), which `route_http` resolves only for routes listed here. The
/// 2026-11-27 owner-only check on Connectors (`OWNER_ONLY` in `route_http/connectors.rs`) and
/// `is_door_call` in the desktop app sent the app's door session on these five routes without
/// listing them here, so gxserver answered 401 and refused every desktop user.
pub const DOOR_SESSION_ENDPOINTS: &[&str] = &[
    "/api/remotePairingCode",
    "/api/pairedDevices",
    "/api/removePairedDevice",
    "/api/signComputerConnectBack",
    "/api/signManagerEnroll",
    // The owner has this computer connect to another (CDXC:RemotePairing 2026-12-17 in
    // remote_access/connect_back.rs).
    crate::remote_access::connect_back::OWNER_CONNECT_BACK_ENDPOINT,
    // The owner's same-click Approve of a server link's way back (remote_access/server_link_back.rs).
    crate::remote_access::server_link_back::APPROVE_SERVER_LINK_BACK_ENDPOINT,
    // The desktop answers "Allow screen control?" and installs/removes the virtual microphone
    // driver with its owner door session (is_door_call), never via a LocalAgent token file.
    crate::remote_screen::REMOTE_SCREEN_APPROVE_ENDPOINT,
    crate::remote_screen::mic::REMOTE_SCREEN_MIC_INSTALL_ENDPOINT,
    crate::remote_screen::mic::REMOTE_SCREEN_MIC_RELOAD_ENDPOINT,
    crate::remote_screen::mic::REMOTE_SCREEN_MIC_UNINSTALL_ENDPOINT,
    // Settings > Connectors: Executor CLI install/sign-in/sign-out/cleanup, connector rules and
    // adding a remote MCP server (`OWNER_ONLY` in server/src/server/route_http/connectors.rs).
    "/api/executorSetup",
    "/api/installExecutorCli",
    "/api/signInExecutorCli",
    "/api/signOutExecutorCli",
    "/api/removeOldExecutor",
    "/api/setConnectorRule",
    "/api/setConnectorAppRule",
    "/api/setConnectorsMainComputer",
    "/api/addConnectorServer",
    "/api/addServerToClaudeLogin",
    "/api/signInClaudeSlack",
    "/api/finishClaudeSlackSignIn",
    "/api/cancelClaudeSlackSignIn",
    "/api/signOutClaudeSlack",
    // Removing a connection or a sign-in (connectors/owner_only.rs).
    "/api/removeConnectorServer",
    "/api/disconnectComposioApp",
    "/api/signOutComposio",
    "/api/signOutConnectorCli",
    // GBot Settings: another computer, computer use and an approval level above ask are yours
    // alone (CDXC:GBots 2026-12-11 at `Asker::of` in server/src/gbots/endpoint.rs).
    crate::gbots::GBOTS_ENDPOINT,
    // Settings > Projects: Enable leads for this project (agents/lead_links/project_switch.rs).
    crate::agents::lead_links::PROJECT_LEADS_ENDPOINT,
    // A page's copy online and Send to Claude, the user's own click only (`makes_owner_clicks` below).
    crate::sharing::SHARING_ENDPOINT,
    crate::visual_pages::SEND_PAGE_TO_CLAUDE_ENDPOINT,
    // Settings > Cloud Boxes: a higher daily limit (`makes_owner_clicks` below).
    "/api/cloudBoxes",
    // Connecting an app outside Ghostex, and all that opens its door: yours alone
    // (outside_apps/http.rs).
    crate::outside_apps::OUTSIDE_APPS_ENDPOINT,
    super::APPROVALS_LIST_ENDPOINT,
    super::APPROVALS_READ_ENDPOINT,
    super::APPROVALS_APPROVE_ENDPOINT,
    super::APPROVALS_DENY_ENDPOINT,
    super::SECURITY_STATUS_ENDPOINT,
];

/// Whether `action` lets someone in or makes an owner: approved only by the door's keepers.
pub fn opens_door(action: &SensitiveAction) -> bool {
    matches!(
        action,
        SensitiveAction::PairingApproveDevice
            | SensitiveAction::PairingShowCode
            | SensitiveAction::AddApproverKey
    )
}

impl SecurityState {
    /// Whether this computer has an owner device: an enrolled owner key, or a phone paired with
    /// its own token (now or before).
    pub fn has_owner_device(&self) -> bool {
        !self.owner_keys.list().is_empty() || self.is_remembered(OWNER_DEVICE)
    }

    /// Whether owner key `key_id` opens door sessions only (review M2 above).
    pub fn is_door_only_key(&self, key_id: &str) -> bool {
        self.door_only_keys
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .contains(key_id)
    }

    /// Owner key `key_id` opens door sessions only from now on.
    pub fn mark_door_only_key(&self, key_id: &str) {
        let added = self
            .door_only_keys
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(key_id.to_string());
        if added {
            let _ = self.save();
        }
    }

    /// A phone paired with its own token is here: remembered for good.
    pub fn note_owner_device(&self, now_ms: u64) {
        if !self.is_remembered(OWNER_DEVICE) {
            self.remember(OWNER_DEVICE, now_ms);
        }
    }

    /// Who makes pairing codes and approves new devices and owners: the app's owner session and
    /// paired phones, and the token file only while this computer has no owner device.
    pub fn keeps_door(&self, caller: &Principal) -> bool {
        match caller {
            Principal::Owner { .. } | Principal::Device { .. } => true,
            Principal::LocalAgent => !self.has_owner_device(),
            _ => false,
        }
    }

    /// Whether `caller` can only be the owner clicking: the app's owner session or a paired phone,
    /// and the token file only while this computer has neither, from outside a Ghostex pane.
    pub fn makes_owner_clicks(&self, caller: &Principal) -> bool {
        self.keeps_door(caller) && caller.is_users_own_caller()
    }

    /// Keeps the one-time value the app handed over as it started gxserver (`FIRST_KEY_HANDOFF_FILE`).
    pub fn set_first_key_secret(&self, secret: &str) {
        use sha2::{Digest, Sha256};
        *self
            .first_key_secret_hash
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) =
            Some(Sha256::digest(secret.trim().as_bytes()).to_vec());
    }

    /*
    CDXC:Security 2026-12-11 FIX:
    GitHub #1571: a phone paired before this computer's app enrolled its key, then its app was uninstalled. The remembered `ownerDevice` kept the first key shut although no phone was left, so the app's key waited for an Approve on a phone that was gone, and nobody could approve anything here again without the manual reset in Help. The first key now goes by what is here now: no owner key and no paired phone (`phones_paired`, the loaded device tokens). `ownerDevice` still stays remembered, so the token file alone keeps no door back; only the app with this start's one-time value gets in.
    */
    /// Whether the token file may add an owner key without a card now (review round 2, R2-3
    /// below): only while this computer has no owner key and no paired phone (`phones_paired`),
    /// and only with the one-time value the app handed gxserver as it started it, which this spends.
    pub fn take_first_key(&self, presented: Option<&str>, phones_paired: bool) -> bool {
        use sha2::{Digest, Sha256};
        if phones_paired || !self.owner_keys.list().is_empty() {
            return false;
        }
        let Some(presented) = presented.map(str::trim).filter(|value| !value.is_empty()) else {
            return false;
        };
        let mut stored = self
            .first_key_secret_hash
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let matches = stored
            .as_deref()
            .is_some_and(|hash| same_bytes(hash, &Sha256::digest(presented.as_bytes())));
        if matches {
            *stored = None;
        }
        matches
    }

    /// Whether `presented` is the one-time value the app handed over at this start, without
    /// spending it (review round 3, R3-2: the app's own "act as you" request is never capped or
    /// pushed out).
    pub fn is_first_key_secret(&self, presented: Option<&str>) -> bool {
        use sha2::{Digest, Sha256};
        let Some(presented) = presented.map(str::trim).filter(|value| !value.is_empty()) else {
            return false;
        };
        self.first_key_secret_hash
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_deref()
            .is_some_and(|hash| same_bytes(hash, &Sha256::digest(presented.as_bytes())))
    }

    /// Notes a new "act as you" request from the token file; `false` when locked out or when the
    /// 15-minute cap ([`OWNER_KEY_REQUESTS_PER_WINDOW`]) is reached, so it isn't made.
    pub fn note_owner_key_request(&self, now_ms: u64) -> bool {
        if now_ms < self.window(&self.owner_key_locked_until) {
            return false;
        }
        let mut recent = self
            .owner_key_requests
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        recent.retain(|at| at + OWNER_KEY_REQUEST_WINDOW_MS > now_ms);
        if recent.len() >= OWNER_KEY_REQUESTS_PER_WINDOW {
            return false;
        }
        recent.push(now_ms);
        true
    }

    /// Notes an owner-key request denial; 3 denials within 15 minutes trigger a 15-minute lockout
    /// (CDXC:Security 2026-12-17, Q1837).
    pub fn note_owner_key_denial(&self, now_ms: u64) {
        let mut denials = self
            .owner_key_denials
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        denials.retain(|at| at + OWNER_KEY_REQUEST_WINDOW_MS > now_ms);
        denials.push(now_ms);
        if denials.len() >= OWNER_KEY_DENIAL_LOCKOUT_THRESHOLD {
            self.set_window(
                &self.owner_key_locked_until,
                now_ms + OWNER_KEY_REQUEST_WINDOW_MS,
            );
            denials.clear();
        }
    }

    /// The app's own "act as you" request here (it carried this start's value): never pushed out.
    pub fn note_app_owner_key_request(&self, id: &str) {
        self.app_owner_key_requests
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(id.to_string());
    }

    /// Whether request `id` is the app's own (see [`SecurityState::note_app_owner_key_request`]).
    pub fn is_app_owner_key_request(&self, id: &str) -> bool {
        self.app_owner_key_requests
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .contains(id)
    }

    /// The token file was just shown a pairing code (a terminal's `ghostex computer-code`).
    pub fn open_token_file_code_window(&self, now_ms: u64) {
        self.set_window(
            &self.token_file_code_until,
            now_ms + TOKEN_FILE_CODE_WINDOW_MS,
        );
    }

    /// Whether the token file was shown a pairing code within [`TOKEN_FILE_CODE_WINDOW_MS`].
    pub fn token_file_code_shown_lately(&self, now_ms: u64) -> bool {
        now_ms < self.window(&self.token_file_code_until)
    }

    /// Whether this computer's own app is its only owner: owner keys there are all ones its own
    /// app enrolled with the one-time value it hands gxserver (`appOwnerKeys`), and no phone ever
    /// paired with its own token.
    pub fn only_own_app_owns(&self) -> bool {
        let keys = self.listed_owner_keys();
        !keys.is_empty()
            && !self.is_remembered(OWNER_DEVICE)
            && keys.iter().all(|key| self.is_app_owner_key(&key.key_id))
    }

    /*
    CDXC:Security 2026-11-17 DECISION:
    User (Q-4B, on a headless computer whose only owner is its own Ghostex app, which they never look at): "that app hands ownership to the first computer that joins it through ghostex computer-code (after the user's Approve of the join, with the matching words). Keep it as tight as possible: only the first join through computer-code, only while that computer has no other owner besides its own app, never through an agent, logged in the security log in plain words, and the new owner is told." The token file (the user's terminal; an agent in a Ghostex session holds a session token instead, which never gets a code or approves) may approve here only while (1) this computer's own app is its only owner (`only_own_app_owns`), and only (a) a computer (never a phone) joining with a code a terminal was shown in the last ten minutes, then (b) within ten minutes of that join, that same computer's app asking to manage this one (its door-only owner key), which gxserver lets in at the click (CDXC:Security 2026-11-17 at `enroll_owner_key_on_approval`). Once (b) is in, this computer has another owner and (1) no longer holds, so the terminal approves nothing again. A program that reads the token file itself (not through a Ghostex session) is the user's terminal here, as everywhere the token file decides (W524).
    */
    /*
    CDXC:Security 2026-11-17 DECISION:
    Review of 8abb0a8db (any program holding the token file, an agent too, could get a code, pair a computer of its own and approve it, which wrote that computer's SSH key: a shell here). The user: Q1 "Tunnel only", Q2 "Build it", Q3 "allow multiple even without restart", and the coordinator: the handover to owner must not reopen the hole. So (a) may happen any number of times, but a computer the token file let in while this computer has an owner gets the Easy Connect tunnel only, never an SSH key line (`pairing_status` in remote_access/pair_device.rs): it signs in with the user's own SSH login, and an agent's made-up computer reaches sshd and nothing more. (b) is approved only for the ask a joined computer proves: its app reaches here through its SSH login and runs `computer-code --prove-handover` in it, which hands gxserver that join's one-time secret (given only to that computer, in its signed `/api/pairingStatus`) and the id of its own ask; gxserver traces the process that called (`remote_access/ssh_login_trace.rs`) to a root-owned SSH server within three steps, which no process an agent starts can claim without a real SSH login. Only that proven ask, door-only and made after the join, is approvable here, and it is the one request the token file may approve though the token file asked it (`approve_plain`'s `own_ok`): the joined app reaches gxserver with this computer's token file. A same-user program that already holds an SSH login here (the user's key in `authorized_keys` and a private key it can read) passes too; that is the same-user limit. Supersedes "only the first join" above.
    */
    /// Whether the token file may approve `request` here: CDXC:Security 2026-11-17 DECISIONs above.
    pub fn terminal_may_approve(
        &self,
        caller: &Principal,
        request: &ApprovalRequest,
        now_ms: u64,
    ) -> bool {
        if !matches!(caller, Principal::LocalAgent) || !self.only_own_app_owns() {
            return false;
        }
        match request.action {
            // A computer joining (gxserver writes "Let a <system> computer that calls itself …";
            // a phone's starts "Pair "), with a code a terminal was just shown.
            SensitiveAction::PairingApproveDevice => {
                request.summary.trim().starts_with("Let a ")
                    && self.token_file_code_shown_lately(now_ms)
            }
            // The ask a computer the terminal let in proved through its SSH login, within ten
            // minutes of that join (`prove_terminal_handover`).
            SensitiveAction::AddApproverKey => self.is_proven_handover(&request.id, now_ms),
            _ => false,
        }
    }

    /// The terminal let computer `name` in (pairing request `id`): it may ask to manage this
    /// computer within [`TOKEN_FILE_CODE_WINDOW_MS`].
    pub fn note_terminal_join(&self, id: &str, name: &str, now_ms: u64) {
        let mut joins = self.lock_terminal_joins();
        joins.retain(|join| now_ms < join.at_ms + TOKEN_FILE_CODE_WINDOW_MS && join.id != id);
        joins.push(TerminalJoin {
            id: id.to_string(),
            name: name.to_string(),
            at_ms: now_ms,
            secret_hash: None,
            secret_given: false,
            handover_request: None,
        });
    }

    /// The one-time secret for the computer the terminal let in with pairing request `id`, made
    /// the first time its pairing finishes and never again: `None` for any other pairing.
    pub fn terminal_join_secret(&self, id: &str, now_ms: u64) -> Option<String> {
        use sha2::{Digest, Sha256};
        let mut joins = self.lock_terminal_joins();
        let join = joins.iter_mut().find(|join| {
            join.id == id && !join.secret_given && now_ms < join.at_ms + TOKEN_FILE_CODE_WINDOW_MS
        })?;
        let secret = super::random_b64(32);
        join.secret_hash = Some(Sha256::digest(secret.as_bytes()).to_vec());
        join.secret_given = true;
        Some(secret)
    }

    /// Ties ask `request` to the join whose one-time `secret` it carries, spending the secret:
    /// called only once the caller is traced to an SSH login (`/api/proveOwnerHandover`). The
    /// ask must be a waiting door-only owner key made after that join. Answers the joined
    /// computer's name, or why not.
    pub fn prove_terminal_handover(
        &self,
        secret: &str,
        request: &ApprovalRequest,
        now_ms: u64,
    ) -> Result<String, &'static str> {
        use ghostex_gx_protocol::approval::ApprovalStatus;
        use sha2::{Digest, Sha256};
        if !self.only_own_app_owns() {
            return Err("This computer already has an owner besides its own app.");
        }
        let presented = Sha256::digest(secret.trim().as_bytes());
        let mut joins = self.lock_terminal_joins();
        let join = joins
            .iter_mut()
            .find(|join| {
                now_ms < join.at_ms + TOKEN_FILE_CODE_WINDOW_MS
                    && join.handover_request.is_none()
                    && join
                        .secret_hash
                        .as_deref()
                        .is_some_and(|hash| same_bytes(hash, &presented))
            })
            .ok_or("That secret isn't one this computer gave, or it was used or expired.")?;
        if request.action != SensitiveAction::AddApproverKey
            || request.status != ApprovalStatus::Pending
            || request.created_at_ms < join.at_ms
        {
            return Err(
                "That ask isn't a waiting ask to manage this computer made after the join.",
            );
        }
        let door_only = self
            .approvals
            .resume_of(&request.id, OWNER_KEY_RESUME)
            .is_some_and(|saved| saved["doorOnly"].as_bool() == Some(true));
        if !door_only {
            return Err("Only an ask to show the code and approve devices can be proven.");
        }
        join.secret_hash = None;
        join.handover_request = Some(request.id.clone());
        Ok(join.name.clone())
    }

    /// Whether `request_id` is an ask proven by a computer the terminal let in, in its ten minutes.
    pub fn is_proven_handover(&self, request_id: &str, now_ms: u64) -> bool {
        self.lock_terminal_joins().iter().any(|join| {
            now_ms < join.at_ms + TOKEN_FILE_CODE_WINDOW_MS
                && join.handover_request.as_deref() == Some(request_id)
        })
    }

    /// The proven asks waiting for this terminal (`securityStatus`), oldest join first.
    pub fn proven_handovers(&self, now_ms: u64) -> Vec<(String, String)> {
        self.lock_terminal_joins()
            .iter()
            .filter(|join| now_ms < join.at_ms + TOKEN_FILE_CODE_WINDOW_MS)
            .filter_map(|join| {
                join.handover_request
                    .clone()
                    .map(|request| (request, join.name.clone()))
            })
            .collect()
    }

    /// The name of the computer whose proven ask is `request_id`.
    pub fn handover_name(&self, request_id: &str) -> Option<String> {
        self.lock_terminal_joins()
            .iter()
            .find(|join| join.handover_request.as_deref() == Some(request_id))
            .map(|join| join.name.clone())
    }

    /// Whether the terminal let the computer of pairing request `id` in, in its ten minutes.
    pub fn is_terminal_join(&self, id: &str, now_ms: u64) -> bool {
        self.lock_terminal_joins()
            .iter()
            .any(|join| join.id == id && now_ms < join.at_ms + TOKEN_FILE_CODE_WINDOW_MS)
    }

    /// The handover is done: this computer has another owner, so the terminal approves nothing
    /// more and no join may ask again.
    pub fn clear_terminal_joins(&self) {
        self.lock_terminal_joins().clear();
    }

    fn lock_terminal_joins(&self) -> std::sync::MutexGuard<'_, Vec<TerminalJoin>> {
        self.terminal_joins
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn window(&self, until: &std::sync::Mutex<u64>) -> u64 {
        *until
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn set_window(&self, until: &std::sync::Mutex<u64>, to: u64) {
        *until
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = to;
    }
}

/*
CDXC:Security 2026-11-10 DECISION:
User (Q2140 = B, after the comparison page): "thinking of removing all these dumb blocks because they're adding friction and a lot of bugs. app was way simpler before. i dont know why we want to ban agents from doing everything with ghostex but after testing it this seems like it's the wrong direction", and on the answer: "add a toggle to require touch id/pin etc for access but disabled by default, add it to security". So the door stays and nothing else asks:
- Only what lets someone new in asks, with one plain Approve / Deny card (no Touch ID, no signature, `/api/approveApprovalRequest` with just `{ id }`): pairing a phone or a computer (the three words stay), and each Collab guest message in Approve mode, whoever asks; and, when an agent's session token asks, turning Easy Connect on (once, remembered), adding a device to its allow-list, a new Collab share or its link again, and Send mode for a share. Your own click in Ghostex (the owner session, the token file, a paired phone) is the approval for your own action, so it never shows a card. Answering a secret request stays yours alone (`Capability::OwnerSecrets`).
- Only you approve: the owner session, the token file (the desktop app, the web build, the CLI in your terminal) and paired phones (`Capability::DecideApprovals`); an agent's session token can't, and a request never approves itself.
- Everything else just works for you, your devices and your agents: connecting computers, settings, GBots, Autopilot, Cloud Boxes, teams, full access, extensions, and steering other sessions.
- Approve with: One click / Touch ID or password (`approvalsRequirePresence`, Settings > Security, off by default) is a check the approving device makes itself before it sends the same plain approval; gxserver only keeps the switch for every device that approves for this computer (`/api/securityStatus`).
- Older apps keep working: a signed approval counts as a plain one, approver and owner keys enroll without asking, and gxserver says `plainApprovals` so newer apps stop signing.
This supersedes the per-action answers of earlier the same day (Q2098 to Q2110) and the 8 Nov rules.
*/
/*
CDXC:Chief 2026-11-08 DECISION:
    User (Q1749, Q1750): Chief gets "a head role granted once" with no Touch ID: it reads every session and types into, interrupts and messages any session freely, and answers other agents' approval prompts without asking ("prompts free"). "We already don't allow agents to manage stuff related to collab/access/pairing/security, agents should just point to the settings for these", so every other sensitive action still asks, for Chief exactly as for any agent. `SecurityState::skips_approval` (security/policy.rs) is the one place that says which approvals a caller skips.
*/
/*
CDXC:Security 2026-11-08 DECISION:
    User, after 11.1.2: "please let agents manage other sessions like before. no need to limit this." Answering another session's permission prompt, typing into it and interrupting it ask nobody again, as before 11.1.x: agents here, the token file, and agents on a connected computer within what its grant allows. Chief's are still written to the security log as `allowed` (`security_gates::record_allowed`).
*/
impl SecurityState {
    /// Whether `caller` may do `action` without a card (see the decision above).
    pub fn skips_approval(&self, caller: &Principal, action: &ActionRequest) -> bool {
        use ghostex_gx_protocol::approval::{asks_when, AsksWhen};
        // A pairing code for the token file, and another owner key: only the door's keepers
        // (CDXC:Security 2026-11-16 below).
        if matches!(
            action.action,
            SensitiveAction::PairingShowCode | SensitiveAction::AddApproverKey
        ) {
            return self.keeps_door(caller);
        }
        let you = caller.is_owner_device();
        // The list Settings > Security shows is the rule (`approval::STILL_ASKS`).
        match asks_when(&action.action) {
            // Someone new asks to come in: always a card.
            Some(AsksWhen::Always) => false,
            // Turning Easy Connect on asks an agent once, then is remembered.
            Some(AsksWhen::AgentAsks) if action.action == SensitiveAction::EasyConnectEnable => {
                you || self.is_remembered(EASY_CONNECT_ENABLE)
            }
            // What an agent changes only after the user's tap (CDXC:AgentControls 2026-12-24 in
            // agent_controls/mod.rs): one in a Ghostex pane that reads the token file is an agent.
            Some(AsksWhen::AgentAsks)
                if matches!(
                    action.action,
                    SensitiveAction::ChangeThreadModels
                        | SensitiveAction::TurnOnFeature
                        | SensitiveAction::WakeComputer
                        | SensitiveAction::UseCloudBoxes
                ) =>
            {
                caller.is_users_own_caller()
            }
            // The others gxserver makes itself. Only a click in the app or on a paired phone: the
            // token file is also what an agent's shell can read (CDXC:CloudBoxes 2026-12-25 in cloud_boxes/runs/limits.rs).
            Some(AsksWhen::AgentAsks) if action.action.is_made_on_approval() => {
                self.makes_owner_clicks(caller)
            }
            // Lets someone new in when an agent does it; your own click is the approval.
            Some(AsksWhen::AgentAsks) => you,
            None => true,
        }
    }

    /// Keeps an approval that is asked once and remembered (turning Easy Connect on, when an agent asks).
    pub fn remember_approved(&self, request: &ApprovalRequest, now_ms: u64) {
        if let Some(key) = remember_key(request) {
            self.remember(key, now_ms);
        }
    }
}

/// The remembered approval for turning Easy Connect on.
pub const EASY_CONNECT_ENABLE: &str = "easyConnectEnable";

fn remember_key(request: &ApprovalRequest) -> Option<&'static str> {
    (request.action == SensitiveAction::EasyConnectEnable).then_some(EASY_CONNECT_ENABLE)
}
