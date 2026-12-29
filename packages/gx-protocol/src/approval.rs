//! Signed approvals for sensitive actions: the wire contract the desktop app, the phone and
//! gxserver share.
//!
//! An agent (or any caller) can only *ask* for a sensitive action. gxserver answers the call
//! with an `approvalRequired` error carrying an [`ApprovalRequest`]; the request shows on the
//! computer and the phone; a device that holds an approver key signs
//! [`approval_signing_payload`] after Touch ID / Windows Hello / polkit / the phone's biometric
//! prompt and posts it to `/api/approveApprovalRequest`; the caller then repeats its call with
//! [`APPROVAL_ID_PARAM`] set to the request's id. The approval is single-use and bound to the
//! exact action, target and parameters, so it cannot be spent on a different change.
//!
//! Full design: `ai/security-tokens-and-approvals.md`.

use serde::{Deserialize, Serialize};

/// The `error` code of a call that needs the owner's signed approval first.
pub const APPROVAL_REQUIRED_ERROR: &str = "approvalRequired";
/// The `error` code of a call whose approval request the owner denied.
pub const APPROVAL_DENIED_ERROR: &str = "approvalDenied";
/// The body key a caller repeats its call with once its request was approved.
pub const APPROVAL_ID_PARAM: &str = "approvalId";
/// First line of every signed approval payload; bump the version to change the format.
pub const APPROVAL_SIGNING_DOMAIN: &str = "ghostex-approval-v1";

open_string_enum! {
    /// Every action that needs the owner's signed approval (GitHub #495, decisions of
    /// 2026-11-08). Turning something off, stopping a share, removing a viewer and revoking a
    /// device are never in this list: making Ghostex more closed is always allowed.
    SensitiveAction {
        // Collab
        /// Turn Ghostex Collab on.
        CollabEnable => "collabEnable",
        /// Share a chat through a Collab link.
        CollabShareChat => "collabShareChat",
        /// Change a share's mode, code or expiry (Send mode has its own action).
        CollabChangeShare => "collabChangeShare",
        /// Turn on Send mode for a share (a guest types into the agent without approval).
        CollabEnableSendMode => "collabEnableSendMode",
        /// Approve a guest's message in a share set to Ask me.
        CollabApproveGuestMessage => "collabApproveGuestMessage",
        /// Change the Collab relay.
        CollabChangeRelay => "collabChangeRelay",
        // Pairing
        /// Make a pairing QR / code on the desktop's Show QR sheet.
        PairingShowCode => "pairingShowCode",
        /// Approve a Pending device after the three words matched.
        PairingApproveDevice => "pairingApproveDevice",
        // Easy Connect
        /// Turn Easy Connect on.
        EasyConnectEnable => "easyConnectEnable",
        /// Add to or widen Easy Connect's allow-list.
        EasyConnectAllowList => "easyConnectAllowList",
        /// Open or change Easy Connect's forwarded ports.
        EasyConnectPorts => "easyConnectPorts",
        /// Change Easy Connect's relay.
        EasyConnectRelay => "easyConnectRelay",
        // Connected computers
        /// Register a connected computer.
        ComputerRegister => "computerRegister",
        /// Issue (or renew) a grant that lets another computer's agents reach this one.
        ComputerGrant => "computerGrant",
        /// Widen what a connected computer may do here.
        ComputerChangeAccess => "computerChangeAccess",
        // Autopilot
        /// Let Autopilot answer approval prompts (or widen what it may answer).
        AutopilotAnswerApprovals => "autopilotAnswerApprovals",
        /// Lift or raise Autopilot's hard limits.
        AutopilotLiftLimits => "autopilotLiftLimits",
        /// Let an agent do one step Autopilot held, once (server/src/autopilot/held.rs). gxserver
        /// makes the request itself, and lets the step through the moment it is approved.
        AutopilotHeldStep => "autopilotHeldStep",
        // Apps outside Ghostex
        /// Hand one message of a connected app to a chat that acts without asking
        /// (server/src/outside_apps/send.rs). gxserver makes the request and sends the message
        /// itself once it is approved.
        OutsideAppMessage => "outsideAppMessage",
        // GBots
        /// Turn GBots on.
        GbotsEnable => "gbotsEnable",
        /// Add a bot.
        GbotsAddBot => "gbotsAddBot",
        /// Turn on a GBot's API, or give it a new key (the target is the GBot's id): an app or
        /// script holding the key can message it.
        GbotsApiKey => "gbotsApiKey",
        /// Let a GBot run its chats on another computer or a Cloud Box, in a new folder there, or
        /// use the screen and apps (the target is the GBot's id).
        GbotsSetComputer => "gbotsSetComputer",
        /// One per-user installation on the named connectors computer.
        InstallExecutor => "installExecutor",
        /// Route this hub's workspaces to its local Executor, keeping hosted credentials.
        UseLocalExecutor => "useLocalExecutor",
        // Settings
        /// Change a setting marked security-relaxing (the target is the setting key).
        SettingsWeakenSecurity => "settingsWeakenSecurity",
        // Prompts. These three never ask since the user's "let agents manage other sessions like
        // before" (11.1.2); gxserver still names them in Chief's security log entries.
        /// Answer an approval prompt of a session that is not the caller's own thread.
        AnswerOtherSessionPrompt => "answerOtherSessionPrompt",
        /// Type raw terminal input (text, Enter, a key) into a session that is not the caller's
        /// own, its threads included; a coordinator interrupting its own thread doesn't ask.
        TypeIntoOtherSession => "typeIntoOtherSession",
        /// Stop what a session that is neither the caller's own nor one of its threads is doing
        /// (`interrupt-session-chat`).
        InterruptOtherSession => "interruptOtherSession",
        // Approvers
        /// Add another approver key (a second desktop or a phone) after the first one.
        AddApproverKey => "addApproverKey",
        // Extensions
        /// Download and install an extension component that opens a way into this computer
        /// (the target is the component's name, such as `collab`). Updating an installed one,
        /// turning it off and uninstalling it never ask.
        InstallExtensionComponent => "installExtensionComponent",
        /// Another computer (through its relay) or an agent deleting files on this computer
        /// through Storage, or installing its disk scanner here (the target is `storage`). Your
        /// own devices never ask: the Storage page confirms its own deletes.
        StorageFromAnotherComputer => "storageFromAnotherComputer",
        // Other projects (#495 follow-up). `reachOtherProject` (11.1.1 and 11.1.2: an agent's
        // first message to, or new session in, another project) is retired: agents reach any
        // project freely, and an old audit entry naming it reads as `Other`.
        /// A create call that starts an agent with approvals off (`acceptAllMode: "enabled"`)
        /// when the owner's own setting for it doesn't. Asks every time.
        ForceFullAccess => "forceFullAccess",
        // Cloud Boxes
        /// Start a box, or change what boxes get, when that puts the owner's agent logins or a
        /// project's secret files onto a box (`/api/cloudBoxes` `create`, `setAgentLogin` with
        /// `allowed: true`, `projectSettings` with `settings`).
        CloudBoxShareLogins => "cloudBoxShareLogins",
        /// Run a project's heavy commands on the user's cloud boxes (`ghostex cloud run`, the
        /// first time in a project; the target is the repository's folder).
        UseCloudBoxes => "useCloudBoxes",
        /// Raise the daily limit of the boxes agents' commands run on (`ghostex cloud limit`).
        /// gxserver makes this change itself the moment it is approved.
        RaiseCloudLimit => "raiseCloudLimit",
        // What agents change for the user (server/src/agent_controls/)
        /// Change which agent, model and effort new threads use, or what they do when one runs low.
        ChangeThreadModels => "changeThreadModels",
        /// Turn a feature or an installed extension on.
        TurnOnFeature => "turnOnFeature",
        /// Wake a computer that sleeps.
        WakeComputer => "wakeComputer",
        // Teams
        /// Connect a workspace to a team backend with a token made elsewhere
        /// (`ghostex team deploy`'s last step), by anyone but the owner's devices; the target is
        /// the backend's address. Joining, invites and the team's keys are the owner's alone.
        TeamSyncConnect => "teamSyncConnect",
        // The mesh
        /// A paired phone asking to change the mesh ([`MeshChange`]). Never approved with
        /// `/api/approveApprovalRequest`: the app signs the change itself and hands it in with the
        /// request's id (server/src/connected_computers/mesh/requests.rs).
        MeshChange => "meshChange",
    }
}

open_string_enum! {
    /// The changes a phone may ask for in the mesh.
    MeshChangeKind {
        /// Agent access of a computer in it, on or off.
        Access => "access",
        /// Take a computer out of it.
        Remove => "remove",
        /// Let one of the user's computers in.
        Add => "add",
        /// "Fall back to Easy Connect" for all of them, on or off. It is about no computer, so
        /// `server_id` and `name` are the asked computer's own.
        Easy => "easy",
        /// Let the asking phone itself use all of the computers. It is about no computer either.
        Phone => "phone",
    }
}

/// The one change a phone asks for, as gxserver wrote it down from the mesh the phone saw. The
/// app shows it, checks it against the records it holds and signs only this.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MeshChange {
    /// The paired phone's name on this computer.
    pub phone: String,
    pub change: MeshChangeKind,
    /// The computer it is about, by its Ghostex server id and name.
    pub server_id: String,
    pub name: String,
    /// Its place in the mesh; none for one to add.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub member: Option<String>,
    /// Agent access after the change; none for a removal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on: Option<bool>,
    /// What "Fall back to Easy Connect" becomes for all of them with a computer to add, when the
    /// phone turned it there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub easy: Option<bool>,
    /// The device key of the phone to let in ([`MeshChangeKind::Phone`]): the app reads what it
    /// signs from the card that phone signed with it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phone_key: Option<String>,
    /// How far the PIN of that phone's ask is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check: Option<PhoneCheck>,
    /// The mesh, and the version of it the phone saw (hex). Any change since ends the request.
    pub mesh: String,
    pub version: String,
}

/// The values the phone and one app pass each other for the PIN of a [`MeshChangeKind::Phone`]
/// (CDXC:RemotePairing 2026-12-26 at [`crate::pairing::phone_ask_commit_input`]), in this order.
/// gxserver only passes them on: neither side takes a PIN from it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PhoneCheck {
    /// The hash the phone sent with its ask.
    pub commit: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_random: Option<String>,
    /// The computer of the app that gave it, for the phone to name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phone_random: Option<String>,
}

/// Who an action in [`STILL_ASKS`] asks for: anyone, or only an agent (your own click is the
/// approval for your own action).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AsksWhen {
    /// Whoever asks: someone new is asking to come in.
    Always,
    /// Only when an agent's session token asks.
    AgentAsks,
}

/*
CDXC:Security 2026-11-10 DECISION:
User (Q2140 = B, then Q2173 for Settings > Agent Permissions' "What always asks you"): only what lets someone new in asks for an Approve. This list is the rule: gxserver's `SecurityState::skips_approval` (server/src/security/policy.rs) asks for exactly these actions and nothing else, and Settings > Permissions shows each line as written here, so the page can't drift from the code. Add or remove an action here and both follow.
*/
/// Every action that still asks for an Approve under option B, with when it asks and the line
/// Settings > Agent Permissions shows for it.
pub const STILL_ASKS: &[(SensitiveAction, AsksWhen, &str)] = &[
    (
        SensitiveAction::UseLocalExecutor,
        AsksWhen::Always,
        "A request to use this computer’s local Executor for all workspaces",
    ),
    (
        SensitiveAction::InstallExecutor,
        AsksWhen::Always,
        "A request to install Executor for your account on this computer",
    ),
    (
        SensitiveAction::PairingApproveDevice,
        AsksWhen::Always,
        "A phone or computer asking to pair with this computer",
    ),
    (
        SensitiveAction::CollabApproveGuestMessage,
        AsksWhen::Always,
        "A Collab guest's message, when the share is set to Ask me",
    ),
    (
        SensitiveAction::EasyConnectEnable,
        AsksWhen::AgentAsks,
        "An agent turning on Easy Connect (the first time only)",
    ),
    (
        SensitiveAction::EasyConnectAllowList,
        AsksWhen::AgentAsks,
        "An agent letting another device connect through Easy Connect",
    ),
    (
        SensitiveAction::CollabShareChat,
        AsksWhen::AgentAsks,
        "An agent sharing a chat through Collab, or showing a share's link again",
    ),
    (
        SensitiveAction::CollabEnableSendMode,
        AsksWhen::AgentAsks,
        "An agent letting a share's guests send messages without your approval",
    ),
    /*
    CDXC:Storage 2026-12-16 DECISION:
    User, on Storage removing folders on another computer ("Yes, to that computer's Trash", then Q1694 "Delete for real, safe items only"): a removal or a scanner install that reaches this computer through another computer's relay needs the owner's signed approval; your own devices' Storage page confirms its own deletes and never asks. This adds one line to the 2026-11-10 list of what still asks.
    */
    (
        SensitiveAction::StorageFromAnotherComputer,
        AsksWhen::AgentAsks,
        "Another computer or an agent deleting files here through Storage, or installing its disk scanner",
    ),
    /*
    CDXC:AgentControls 2026-12-24 DECISION:
    User (Q2477): picked "Which model new threads use" ("asks first"), "Turn features and extensions on or off" ("turning on asks first") and "Reconnect or wake a computer" ("waking asks first") from the Live page of what agents may control. These three lines add to the 2026-11-10 list of what still asks.
    */
    (
        SensitiveAction::ChangeThreadModels,
        AsksWhen::AgentAsks,
        "An agent changing which model new threads use",
    ),
    (
        SensitiveAction::TurnOnFeature,
        AsksWhen::AgentAsks,
        "An agent turning on a feature or an extension",
    ),
    (
        SensitiveAction::WakeComputer,
        AsksWhen::AgentAsks,
        "An agent waking one of your computers",
    ),
    /*
    CDXC:RemotePairing 2026-12-25 DECISION:
    User, on what a phone may do with the mesh: "The phone asks, a computer approves". The phone's request waits until Approve is pressed in Ghostex on one of the user's computers, whose app signs the change; the phone never gets the power itself. This line adds to the 2026-11-10 list of what still asks.
    */
    (
        SensitiveAction::MeshChange,
        AsksWhen::Always,
        "A phone asking to change your computers or a computer’s Agent access",
    ),
    /*
    CDXC:CloudBoxes 2026-12-25 DECISION:
    User, on which projects an agent may run on the cloud boxes: "ask per project". This line adds to the 2026-11-10 list of what still asks.
    */
    (
        SensitiveAction::UseCloudBoxes,
        AsksWhen::AgentAsks,
        "An agent running a project's commands on your cloud boxes (once for each project)",
    ),
    /*
    CDXC:CloudBoxes 2026-12-25 DECISION:
    User, on the daily limit of those boxes: "Make it 20 by default and allow agent to show me a ping to change it if needed if i accept it raises". A terminal gets the card too: an agent types there as well.
    */
    (
        SensitiveAction::RaiseCloudLimit,
        AsksWhen::AgentAsks,
        "An agent or a terminal asking to raise the daily limit of your cloud boxes, or to start one past it or without a known price",
    ),
    /*
    CDXC:OutsideApps 2026-12-30 DECISION:
    User, on the Live page about letting other apps in: "address": tunnel and own, "who": everyone, with the page's rule that a message to a chat that skips permissions waits for their yes. This line adds to the 2026-11-10 list of what still asks.
    */
    (
        SensitiveAction::OutsideAppMessage,
        AsksWhen::Always,
        "An app you connected writing in a chat that acts without asking you",
    ),
];

/// The line under the list: what doesn't ask.
pub const STILL_ASKS_CLOSING: &str = "Your own clicks never ask.";

/// When `action` asks for an Approve ([`STILL_ASKS`]); `None` when it never asks.
pub fn asks_when(action: &SensitiveAction) -> Option<AsksWhen> {
    STILL_ASKS
        .iter()
        .find(|(listed, ..)| listed == action)
        .map(|(_, when, _)| *when)
}

open_string_enum! {
    /// Where an [`ApprovalRequest`] stands.
    ApprovalStatus {
        /// Waiting for the owner.
        Pending => "pending",
        /// Signed by an approver key; the caller may repeat its call once.
        Approved => "approved",
        /// The owner said no.
        Denied => "denied",
        /// Nobody answered in time, or an approval went unused in time.
        Expired => "expired",
        /// The approval was spent on the call it was made for.
        Consumed => "consumed",
    }
}

open_string_enum! {
    /// The signature scheme of an approver key. Both are what the platforms' hardware-backed
    /// keys produce: P-256 from the Secure Enclave (macOS, iOS) and Android Keystore, RSA from
    /// Windows Hello's `KeyCredentialManager`.
    ApproverKeyAlgorithm {
        /// ECDSA over P-256 with SHA-256; public key is the 65-byte uncompressed point (X9.63),
        /// signature is ASN.1 DER.
        EcdsaP256Sha256 => "ecdsaP256Sha256",
        /// RSASSA-PKCS1-v1_5 with SHA-256, 2048 bits or more; public key is PKCS#1
        /// `RSAPublicKey` DER.
        RsaPkcs1Sha256 => "rsaPkcs1Sha256",
    }
}

open_string_enum! {
    /// What unlocks an approver key on its device, shown next to the key in Settings.
    ApproverPresence {
        TouchId => "touchId",
        MacPassword => "macPassword",
        WindowsHello => "windowsHello",
        WindowsPassword => "windowsPassword",
        Polkit => "polkit",
        FaceId => "faceId",
        Biometric => "biometric",
        DevicePin => "devicePin",
        /// Nothing: a test copy's key kept in a file (`GHOSTEX_OWNER_KEYS_STORE=file`,
        /// packages/owner-keys/src/store.rs). gxserver takes such a key only when it was started
        /// with that variable and its own absolute GHOSTEX_HOME (a test server).
        NoPrompt => "none",
    }
}

/// Who asked for an approval, as the approval card shows it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalRequester {
    /// `owner`, `device`, `session`, `localAgent`, `peer`, `extension`.
    pub kind: String,
    /// The session's title, the device's or computer's name; written by gxserver.
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_id: Option<String>,
    /// When one that joined a waiting request asked for it ([`ApprovalRequest::also_asked_by`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asked_at_ms: Option<u64>,
}

impl ApprovalRequester {
    /// The chat that asked, as `(project id, session id)`.
    pub fn chat(&self) -> Option<(&str, &str)> {
        Some((self.project_id.as_deref()?, self.session_id.as_deref()?))
    }
}

/// The target of a [`SensitiveAction::RaiseCloudLimit`] that is about one box without a known price.
/// Any other is about the limit.
pub const CLOUD_BOX_WITHOUT_PRICE: &str = "boxWithoutPrice";

/// One more way to say yes on a card, beside plain Approve.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalChoice {
    /// What [`ApproveApprovalParams::choice`] names.
    pub id: String,
    /// Its button.
    pub label: String,
}

impl ApprovalRequest {
    /// The match PIN its card shows, as the device that asks shows it.
    pub fn shown_pin(&self) -> Option<&str> {
        self.full_pin.as_deref().or(self.pin.as_deref())
    }

    /// The words of the yes it got (or is getting), where its card has more than one.
    pub fn decided_label(&self) -> Option<&str> {
        match &self.decided_choice {
            Some(id) => (self.choices.iter())
                .find(|choice| &choice.id == id)
                .map(|choice| choice.label.as_str()),
            None => self.approve_label.as_deref(),
        }
    }

    /// Everyone who waits for its answer, the first one first.
    pub fn askers(&self) -> impl Iterator<Item = &ApprovalRequester> {
        std::iter::once(&self.requested_by).chain(&self.also_asked_by)
    }

    /// The names they asked under, as in "Checkout tests, Photo import".
    pub fn asker_names(&self) -> String {
        let names: Vec<&str> = self
            .askers()
            .map(|asker| asker.label.trim())
            .filter(|name| !name.is_empty())
            .collect();
        names.join(", ")
    }

    /// Whether the chat `session_id` is one of [`ApprovalRequest::askers`].
    pub fn is_asked_by(&self, project_id: &str, session_id: &str) -> bool {
        self.askers()
            .any(|asker| asker.chat() == Some((project_id, session_id)))
    }
}

/// One request for the owner's approval.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalRequest {
    pub id: String,
    pub action: SensitiveAction,
    /// The chat, device, computer or setting key the action is about.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    /// One line written by gxserver from the action and its parameters, never by the caller.
    pub summary: String,
    /// Optional second line (for example the new value of a setting), also written by gxserver.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// Lowercase hex SHA-256 of the canonical JSON of the call's parameters.
    pub params_digest: String,
    /// 32 random bytes, base64url without padding.
    pub nonce: String,
    pub requested_by: ApprovalRequester,
    /// Who else asked for the same while it waited: one answer is for all of them. Older apps
    /// ignore it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub also_asked_by: Vec<ApprovalRequester>,
    pub created_at_ms: u64,
    /// While pending: when the request lapses. Once approved: when the approval lapses unused.
    pub expires_at_ms: u64,
    pub status: ApprovalStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided_at_ms: Option<u64>,
    /// The approver key that signed it (approved), or the device that denied it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided_by: Option<String>,
    /// The newer request that replaced this one (the same asker asking for the same thing again);
    /// this one is then `expired`. A card holding this id moves to that one. Older gxservers
    /// never send it, and older apps ignore it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replaced_by: Option<String>,
    /// What kind of caller decided it (`owner`, `device`, `localAgent`, …), beside `decided_by`
    /// (a device id for the owner's own devices). gxserver from 11.11 only; older apps ignore it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided_by_kind: Option<String>,
    /// What the app that approved said its card shows in its own words ([`UNDERSTANDS_SERVER_LINK`]).
    /// An app that sent nothing showed gxserver's older wording.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub decided_understanding: Vec<String>,
    /// The match PIN's first four characters: all of it for an app from 13.7.0 until the PIN of
    /// six, which takes no other length. Optional on the wire so older phones (11.2.1+) ignore it
    /// cleanly and sign the same payload. Read [`ApprovalRequest::shown_pin`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pin: Option<String>,
    /// The whole match PIN, when the device that asks shows six characters. Older apps ignore it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub full_pin: Option<String>,
    /// The change a phone asks for in the mesh ([`SensitiveAction::MeshChange`]). Older apps
    /// ignore it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mesh_change: Option<MeshChange>,
    /// Until when a paired phone that is connecting two computers answers this itself
    /// (CDXC:RemotePairing 2026-12-25 in server/src/remote_access/pairing_code.rs): the desktop
    /// holds its card back until then. It says nothing about who may approve. Older apps ignore it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phone_answers_until_ms: Option<u64>,
    /// More ways to say yes than plain Approve, which always grants the least. Older apps ignore
    /// them and show Approve alone.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<ApprovalChoice>,
    /// What plain Approve's button says beside `choices`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approve_label: Option<String>,
    /// The id of the one of `choices` the owner took; `None` for plain Approve.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided_choice: Option<String>,
    /// It ended because what it asks for was allowed another way meanwhile: a command that waits
    /// for it goes on.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub not_needed: bool,
    /// The id of the pairing key a computer or phone asks with, so the app knows that computer
    /// again when it connects back, and that phone when it asks for the other computers. Older
    /// apps ignore it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asking_key: Option<String>,
}

/// An app that words a server link's ask as one ("Let B link its agents with A?") says so when it
/// approves (`understands` on [`ApproveApprovalParams`]); gxserver lets a server link in only then
/// (review of GitHub #674: an older app words it as a plain connection).
pub const UNDERSTANDS_SERVER_LINK: &str = "serverLink";

/// What a client hears for an id gxserver doesn't have (never had, or decided over 30 minutes ago).
pub const GONE_MESSAGE: &str = "This request expired.";

/// The words for a request that lapsed unanswered: plainly expired, and who can ask again
/// (gxserver's answer to Approve, and the desktop's card).
pub fn expired_message(request: &ApprovalRequest) -> String {
    let again = match request.action {
        SensitiveAction::PairingApproveDevice if request.summary.starts_with("Pair ") => {
            "Ask again from the phone."
        }
        SensitiveAction::PairingApproveDevice => "Ask again from the other computer.",
        SensitiveAction::CollabApproveGuestMessage => "The guest can send it again.",
        SensitiveAction::MeshChange => "Ask again from the phone.",
        SensitiveAction::OutsideAppMessage => "The app can send it again.",
        _ => "The agent can ask again.",
    };
    format!("This request expired. {again}")
}

/// An approver key as Settings > Permissions lists it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApproverKey {
    /// Lowercase hex of the first 16 bytes of SHA-256 over the public key bytes.
    pub key_id: String,
    pub device_id: String,
    pub label: String,
    /// `macos`, `windows`, `linux`, `ios`, `android`.
    pub platform: String,
    pub algorithm: ApproverKeyAlgorithm,
    /// The public key bytes (see [`ApproverKeyAlgorithm`]), base64 standard with padding.
    pub public_key: String,
    pub presence: ApproverPresence,
    pub added_at_ms: u64,
}

/// `/api/readApprovalRequest`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadApprovalParams {
    pub id: String,
}

/// `/api/approveApprovalRequest`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApproveApprovalParams {
    pub id: String,
    /// Sent by apps from before plain approvals (and to a gxserver that doesn't say
    /// `plainApprovals`); a gxserver that says it accepts the approval without them.
    #[serde(default)]
    pub key_id: String,
    /// The signature over [`approval_signing_payload`], base64 standard with padding.
    #[serde(default)]
    pub signature: String,
    /// What the approving app's card words in its own way ([`UNDERSTANDS_SERVER_LINK`]). Older
    /// gxservers ignore it; older apps don't send it.
    #[serde(default)]
    pub understands: Vec<String>,
    /// The one of the request's [`ApprovalRequest::choices`] the owner took.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub choice: Option<String>,
}

/// `/api/denyApprovalRequest`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DenyApprovalParams {
    pub id: String,
}

/// Why [`approval_signing_payload`] refused to build a payload.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SigningPayloadError {
    pub field: &'static str,
}

impl std::fmt::Display for SigningPayloadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "approval field {} is empty or contains a line break",
            self.field
        )
    }
}

impl std::error::Error for SigningPayloadError {}

/// The exact bytes an approver key signs to approve `request` on the gxserver `server_id`.
///
/// One field per line, UTF-8, `\n` line ends, no trailing newline:
///
/// ```text
/// ghostex-approval-v1
/// <server id>
/// <approval id>
/// <nonce>
/// <action>
/// <target, or empty>
/// <params digest>
/// <expiresAtMs while pending, decimal>
/// approve
/// ```
///
/// Line-based on purpose: no JSON canonicalization for the phone's TypeScript and the
/// desktop's Rust to disagree on. A field with a line break is refused, so no field can forge
/// another line.
pub fn approval_signing_payload(
    server_id: &str,
    request: &ApprovalRequest,
) -> Result<Vec<u8>, SigningPayloadError> {
    let target = request.target.as_deref().unwrap_or("");
    let expires = request.expires_at_ms.to_string();
    let fields: [(&'static str, &str, bool); 7] = [
        ("serverId", server_id, true),
        ("id", &request.id, true),
        ("nonce", &request.nonce, true),
        ("action", request.action.as_str(), true),
        ("target", target, false),
        ("paramsDigest", &request.params_digest, true),
        ("expiresAtMs", &expires, true),
    ];
    let mut payload = String::from(APPROVAL_SIGNING_DOMAIN);
    for (field, value, required) in fields {
        if value.contains(['\n', '\r']) || (required && value.is_empty()) {
            return Err(SigningPayloadError { field });
        }
        payload.push('\n');
        payload.push_str(value);
    }
    payload.push_str("\napprove");
    Ok(payload.into_bytes())
}

impl SensitiveAction {
    /// Both actions require a live, single-use card signed after device authentication.
    pub fn is_executor_setup(&self) -> bool {
        matches!(self, Self::InstallExecutor | Self::UseLocalExecutor)
    }

    /// gxserver makes the change itself at the owner's click, so an approval of it is never handed
    /// to the asker to spend, and only the app or a paired phone gives it.
    pub fn is_made_on_approval(&self) -> bool {
        matches!(
            self,
            Self::RaiseCloudLimit
                | Self::UseCloudBoxes
                | Self::AutopilotHeldStep
                | Self::OutsideAppMessage
        )
    }
}

/// CDXC:Connectors 2026-12-13 DECISION:
/// The user wants to ask from chat and approve one installation on the trusted device. Sign the card text too, in a separate domain so a pre-update client's ordinary approval can never authorize the install.
/// SEE-ALSO: phone src/security/approvalPayload.ts.
pub fn executor_setup_payload(
    server_id: &str,
    request: &ApprovalRequest,
) -> Result<Vec<u8>, SigningPayloadError> {
    if !request.action.is_executor_setup() || request.target.as_deref() != Some(server_id) {
        return Err(SigningPayloadError { field: "target" });
    }
    // A signed installation must never authorize changing where tool calls go.
    let mut payload = match request.action {
        SensitiveAction::InstallExecutor => b"ghostex-executor-install-v1\n".to_vec(),
        SensitiveAction::UseLocalExecutor => b"ghostex-executor-local-v1\n".to_vec(),
        _ => return Err(SigningPayloadError { field: "action" }),
    };
    payload.extend(approval_signing_payload(server_id, request)?);
    for line in [
        request.summary.as_str(),
        request.detail.as_deref().unwrap_or_default(),
    ] {
        if line.is_empty() || line.contains(['\n', '\r']) {
            return Err(SigningPayloadError { field: "card" });
        }
        payload.push(b'\n');
        payload.extend_from_slice(line.as_bytes());
    }
    Ok(payload)
}

/// First line of the payload the desktop's owner key signs to open an owner session.
pub const OWNER_SESSION_SIGNING_DOMAIN: &str = "ghostex-owner-session-v1";

/// `/api/ownerChallenge` → a one-time challenge the owner key signs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OwnerChallenge {
    pub challenge: String,
    pub expires_at_ms: u64,
}

/// `/api/openOwnerSession`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenOwnerSessionParams {
    pub key_id: String,
    pub challenge: String,
    /// The signature over [`owner_session_signing_payload`], base64 standard with padding.
    pub signature: String,
    /// [`OWNER_SCOPE_DOOR`]: a session for pairing codes and approvals only, that lapses
    /// ([`OpenOwnerSessionResult::expires_at_ms`]). Absent (older apps): a full owner session,
    /// unless the key may open door sessions only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    /// The computer's name now, as its app calls it ("Macbook 16 (Ghostex app)"): the key's
    /// label is kept current with it once the signature checks out, so "approve it in Ghostex on
    /// …" names the computer as it is called today. Older apps don't send it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// `scope` on `/api/enrollOwnerKey` and `/api/openOwnerSession`: pairing codes, approvals and
/// paired devices only (the owner-only door, CDXC:Security 2026-11-16 in
/// server/src/security/policy.rs). A key enrolled with it opens only such sessions.
pub const OWNER_SCOPE_DOOR: &str = "door";

/// First line of what [`owner_key_words`] hashes (legacy pre-PIN apps).
pub const OWNER_KEY_WORDS_DOMAIN: &str = "ghostex-owner-key-words-v1";
/// First line of what [`owner_key_pin`] hashes (CDXC:Security 2026-12-17, Q1837).
pub const OWNER_KEY_PIN_DOMAIN: &str = "ghostex-owner-key-pin-v1";

/// What an "act as you" request's PIN comes from: the request's own `nonce` and the
/// key's `keyId`. Hash with SHA-256 and pass the digest to [`owner_key_pin`].
pub fn owner_key_pin_input(request_nonce: &str, key_id: &str) -> Vec<u8> {
    format!("{OWNER_KEY_PIN_DOMAIN}\n{request_nonce}\n{key_id}").into_bytes()
}

/// The PIN of an "act as you" request, from the SHA-256 digest of
/// [`owner_key_pin_input`].
pub fn owner_key_pin(digest: &[u8]) -> String {
    crate::pairing::pairing_match_pin(digest)
}

/// First line of the payload a trusted paired computer signs with its pairing device key to enroll
/// its own door-only manager key headlessly on a computer it is already paired with
/// (CDXC:Security 2026-12-17 DECISION, W593 Q1836).
pub const MANAGER_ENROLL_SIGNING_DOMAIN: &str = "ghostex-manager-enroll-v1";

/// The exact bytes a paired computer signs with its pairing device key to enroll `new_key_id` for
/// door-only sessions on gxserver `server_id`:
/// `ghostex-manager-enroll-v1\n<server id>\n<new key id>\n<timestampMs>\ndoor`.
pub fn manager_enroll_signing_payload(
    server_id: &str,
    new_key_id: &str,
    timestamp_ms: u64,
) -> Result<Vec<u8>, SigningPayloadError> {
    let ts = timestamp_ms.to_string();
    let fields: [(&'static str, &str); 3] = [
        ("serverId", server_id),
        ("newKeyId", new_key_id),
        ("timestampMs", &ts),
    ];
    let mut payload = String::from(MANAGER_ENROLL_SIGNING_DOMAIN);
    for (field, value) in fields {
        if value.is_empty() || value.contains(['\n', '\r']) {
            return Err(SigningPayloadError { field });
        }
        payload.push('\n');
        payload.push_str(value);
    }
    payload.push('\n');
    payload.push_str(OWNER_SCOPE_DOOR);
    Ok(payload.into_bytes())
}

/// What the "act as you" card's words come from: the request's own `nonce` (random, made
/// by gxserver for that request) and the key's `keyId`. Hash it with SHA-256 and pass the digest
/// to [`owner_key_words`]. The card and the app that asked (which gets the request back) both
/// show the words; nobody can choose a key whose words match another request's (review round 2,
/// R2-2 in server/src/server/security_http.rs).
pub fn owner_key_words_input(request_nonce: &str, key_id: &str) -> Vec<u8> {
    format!("{OWNER_KEY_WORDS_DOMAIN}\n{request_nonce}\n{key_id}").into_bytes()
}

/// How many words an "act as you" request shows (review round 3, R3-3: four, so guessing a
/// match by making and denying requests takes about 2^32 tries, past the hourly cap).
pub const OWNER_KEY_WORD_COUNT: usize = 4;

/// The four words of an "act as you" request, from the SHA-256 digest of
/// [`owner_key_words_input`].
pub fn owner_key_words(digest: &[u8]) -> String {
    digest
        .iter()
        .take(OWNER_KEY_WORD_COUNT)
        .map(|byte| crate::pairing::PAIRING_WORDS[usize::from(*byte)])
        .collect::<Vec<_>>()
        .join(" ")
}

/// `/api/openOwnerSession` → the owner session token, held only in the desktop app's memory.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenOwnerSessionResult {
    pub token: String,
    pub device_id: String,
    /// When a door session lapses (ms since the epoch); absent for a full owner session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at_ms: Option<u64>,
}

/// `/api/enrollOwnerKey` and `/api/enrollApproverKey`: the public key to add. gxserver
/// recomputes `keyId` and sets `addedAtMs`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnrollKeyParams {
    pub key: ApproverKey,
}

/// The exact bytes the owner key signs to open an owner session on gxserver `server_id`:
/// `ghostex-owner-session-v1\n<server id>\n<challenge>\n<key id>`.
pub fn owner_session_signing_payload(
    server_id: &str,
    challenge: &str,
    key_id: &str,
) -> Result<Vec<u8>, SigningPayloadError> {
    let fields: [(&'static str, &str); 3] = [
        ("serverId", server_id),
        ("challenge", challenge),
        ("keyId", key_id),
    ];
    let mut payload = String::from(OWNER_SESSION_SIGNING_DOMAIN);
    for (field, value) in fields {
        if value.is_empty() || value.contains(['\n', '\r']) {
            return Err(SigningPayloadError { field });
        }
        payload.push('\n');
        payload.push_str(value);
    }
    Ok(payload.into_bytes())
}

/*
CDXC:Security 2026-11-17 FIX:
User (after the review of the m7-arch unlock: "add a gxserver op where the old shared key's signature approves exactly one pending request"): computers connected before 16 Nov list only this app's old shared owner key as their owner, and the app's per-computer key there waits for an Approve nobody can give. A door session opened with the old key, relayed by whatever answered on a connection, worked on any computer that lists that key. Instead the old key now signs one approval: this server id, this request's id and gxserver-made nonce, and the new key it lets in, door-only. Relayed elsewhere, such a signature can only let this app's own new key in, for door sessions, and nothing else (`/api/approveWithOwnerKey`, server/src/server/security_http.rs).
*/
/// First line of what an owner key signs to approve one "act as you" request for a new owner key.
pub const OWNER_KEY_APPROVAL_SIGNING_DOMAIN: &str = "ghostex-owner-key-approval-v1";

/// `/api/approveWithOwnerKey`: an owner key enrolled there approves one waiting `addApproverKey`
/// request (a new owner key) with its signature over [`owner_key_approval_signing_payload`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApproveWithOwnerKeyParams {
    /// The waiting request.
    pub id: String,
    /// The owner key that signs (already enrolled there).
    pub key_id: String,
    /// Base64 standard with padding.
    pub signature: String,
    /// The new owner key exactly as its request sent it (`/api/enrollOwnerKey`'s `key`):
    /// gxserver checks it is the one the request asks for, door-only, and enrolls it in the same
    /// step, so a lost answer leaves nothing half done.
    pub key: ApproverKey,
}

/// The exact bytes an owner key signs to approve request `request_id` (its `nonce`) on gxserver
/// `server_id`, which lets in `new_key_id` for door sessions only:
/// `ghostex-owner-key-approval-v1\n<server id>\n<request id>\n<nonce>\n<new key id>\ndoor\napprove`.
pub fn owner_key_approval_signing_payload(
    server_id: &str,
    request_id: &str,
    nonce: &str,
    new_key_id: &str,
) -> Result<Vec<u8>, SigningPayloadError> {
    let fields: [(&'static str, &str); 4] = [
        ("serverId", server_id),
        ("id", request_id),
        ("nonce", nonce),
        ("newKeyId", new_key_id),
    ];
    let mut payload = String::from(OWNER_KEY_APPROVAL_SIGNING_DOMAIN);
    for (field, value) in fields {
        if value.is_empty() || value.contains(['\n', '\r']) {
            return Err(SigningPayloadError { field });
        }
        payload.push('\n');
        payload.push_str(value);
    }
    payload.push('\n');
    payload.push_str(OWNER_SCOPE_DOOR);
    payload.push_str("\napprove");
    Ok(payload.into_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_executor_request(action: SensitiveAction) -> ApprovalRequest {
        let (id, summary, detail) = match action {
            SensitiveAction::InstallExecutor => (
                "apr_exec_install_1",
                "Install Executor on Workbox (S42)?",
                "Run https://executor.sh/docs/install.sh once as your user for all workspaces. Choose Local or hosted separately.",
            ),
            SensitiveAction::UseLocalExecutor => (
                "apr_exec_local_1",
                "Use local Executor on Workbox (S42)?",
                "All workspaces will use local apps at 127.0.0.1:4312. Startup may download dependencies. Keep hosted sign-in and tool rules.",
            ),
            _ => unreachable!(),
        };
        ApprovalRequest {
            id: id.to_string(),
            action,
            target: Some("S42".to_string()),
            summary: summary.to_string(),
            detail: Some(detail.to_string()),
            pin: None,
            full_pin: None,
            params_digest: "0123456789abcdef".to_string(),
            nonce: "nonce-abc".to_string(),
            requested_by: ApprovalRequester {
                kind: "session".to_string(),
                label: "Agent chat".to_string(),
                project_id: Some("P1".to_string()),
                session_id: Some("G1".to_string()),
                device_id: None,
                asked_at_ms: None,
            },
            also_asked_by: Vec::new(),
            created_at_ms: 1_700_000_000_000,
            expires_at_ms: 1_700_000_600_000,
            status: ApprovalStatus::Pending,
            decided_at_ms: None,
            decided_by: None,
            replaced_by: None,
            decided_by_kind: None,
            decided_understanding: Vec::new(),
            mesh_change: None,
            not_needed: false,
            choices: Vec::new(),
            approve_label: None,
            decided_choice: None,
            phone_answers_until_ms: None,
            asking_key: None,
        }
    }

    /// Pinned identically in `apps/mobile/app/src/security/approvalPayload.test.ts`.
    #[test]
    fn executor_setup_payload_is_line_based_and_stable() {
        let install = sample_executor_request(SensitiveAction::InstallExecutor);
        assert_eq!(
            String::from_utf8(executor_setup_payload("S42", &install).unwrap()).unwrap(),
            [
                "ghostex-executor-install-v1",
                "ghostex-approval-v1",
                "S42",
                "apr_exec_install_1",
                "nonce-abc",
                "installExecutor",
                "S42",
                "0123456789abcdef",
                "1700000600000",
                "approve",
                "Install Executor on Workbox (S42)?",
                "Run https://executor.sh/docs/install.sh once as your user for all workspaces. Choose Local or hosted separately.",
            ]
            .join("\n")
        );

        let local = sample_executor_request(SensitiveAction::UseLocalExecutor);
        assert_eq!(
            String::from_utf8(executor_setup_payload("S42", &local).unwrap()).unwrap(),
            [
                "ghostex-executor-local-v1",
                "ghostex-approval-v1",
                "S42",
                "apr_exec_local_1",
                "nonce-abc",
                "useLocalExecutor",
                "S42",
                "0123456789abcdef",
                "1700000600000",
                "approve",
                "Use local Executor on Workbox (S42)?",
                "All workspaces will use local apps at 127.0.0.1:4312. Startup may download dependencies. Keep hosted sign-in and tool rules.",
            ]
            .join("\n")
        );

        assert!(executor_setup_payload("S99", &install).is_err());
        let mut missing_detail = install.clone();
        missing_detail.detail = None;
        assert!(executor_setup_payload("S42", &missing_detail).is_err());
    }
}
