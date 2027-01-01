//! The session facts the wire carries: what the agent is, what it is doing, and the side state
//! that rides along with every frame.
//!
//! Owned by family a. Other families read it and must not write it.
//!
//! The absent-versus-null rules are the whole point of this struct, and they differ per field.
//! `packages/gx-protocol/src/chat.rs` documents them on the wire; the field docs below say what
//! this side does with each one, matching `foldSessionChatState` in
//! `apps/desktop/sidebar/session-chat-runtime/fold.ts` and `applyAuthoritative` in
//! `packages/shared/session-chat-controller/controller.ts`.

use ghostex_gx_protocol::{ChatStatus, Tri, TurnLifecycle};
use serde_json::Value;

/// Everything the session is, as folded from reads and frames.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionState {
    /// What the host opened this chat with, kept until the boot read answers and the controller
    /// can be built from it.
    pub boot_config: Option<crate::event::StartConfig>,
    /// The boot read in flight, so a late answer to a retired one is dropped.
    pub boot_read_request: Option<u64>,
    /// The window limit already sent via an overlapped `Effect::Subscribe` in `start()`, so
    /// `boot_read()` skips a duplicate subscribe unless a retained snapshot expanded `limit`.
    pub boot_subscribed_limit: Option<u32>,
    /// The small cache the sidebar and the chat share, which is what a session switch restores its
    /// account, context usage and status line from.
    pub presentation: crate::session::presentation::PresentationCache,
    /// The transcript status the server reported, before the local working derivation.
    pub server_status: ChatStatus,
    /// The failure copy, or `None`. Set only by a read or a frame that says `error`.
    pub error: Option<String>,
    /// The live turn's lifecycle; last one wins.
    pub lifecycle: Option<TurnLifecycle>,
    /// The blocking question or approval. Cleared by any frame that can carry it and does not.
    pub prompt: Option<Value>,
    /// The async questions the user has already retired. Absent means unchanged.
    pub retired_async_question_ids: Vec<String>,
    /// The question forms and pages the user put off "For later", as gxserver keeps them (form or
    /// page ids, `crate::questions::later`). Absent means unchanged.
    pub later_question_ids: crate::state::Stamped<Vec<String>>,
    /// The modes this session's agent cannot use, as gxserver keeps them. Absent means unchanged.
    pub unavailable_modes: Vec<ghostex_gx_protocol::UnavailableMode>,
    /// The Mode menu's "Claude in Chrome" switch, as gxserver keeps it. Absent means unchanged.
    pub claude_chrome: ghostex_gx_protocol::ClaudeChromeSwitch,
    /// A connectors reload waiting for the reply to end, as gxserver keeps it
    /// (`extras/composer_cards.rs` draws its card). Absent means unchanged.
    pub connectors_reload: ghostex_gx_protocol::ConnectorsReload,
    /// True while this session runs through a Non-CLI (ACP) host, false for a Terminal-based chat,
    /// `None` until something said which (the sidebar's row, a frame or a read). Only what needs a
    /// chat *known* to be Terminal-based reads the field; everything else asks [`Self::is_native`].
    /// Absent on the wire means unchanged.
    pub non_cli_mode: Option<bool>,
    /// True when this computer's gxserver turns quote pills into plain quotes for the agent
    /// (`composer/quote_pills.rs`); only then does the chat put pills in the chat box. False until
    /// a frame says so, which an older gxserver never does.
    pub quote_pills: bool,
    /// True when this computer's gxserver honours `paused: true` on `queueSessionChatPrompt`
    /// (Stash, Q3826) and keeps a queued row's pictures on `removeSessionChatQueuedPrompt` with
    /// `edit: true`. False until a frame says so, which an older gxserver never does.
    pub queue_paused: bool,
    /// True while a Terminal -> Native switch is queued until the active reply finishes (`Q4771`).
    pub switch_to_native_queued: bool,
    /// What that queued switch waits on, as gxserver words it (`"reply"`, `"background"`,
    /// `"answer"`); `None` when unknown. Set together with `switch_to_native_queued`.
    pub switch_to_native_wait: Option<String>,
    /// True when this session's gxserver supports Terminal -> Native switching (`Q4772`).
    pub native_mode_switch_capable: bool,
    /// Skip permissions still checks delete commands on the chat's computer (`deletesChecked`).
    pub deletes_checked: Option<bool>,
    /// Whether this computer's `agentSessionMode` already enables Native for this session's agent.
    pub native_default_for_agent: Option<bool>,
    /// Whether the user dismissed the "Switch to Native" strip chip for this session's agent.
    pub native_switch_dismissed: Option<bool>,
    /// Whether this session's agent opens in Chat by default on this computer.
    pub preferred_chat_first: Option<bool>,
    /// True when this session is a coordinator worker thread (`Q4772`); `None` until a read says.
    pub is_coordinator_thread: Option<bool>,
    /// A read's (or a saved copy's) agent fields were applied, so a missing `available_agents`
    /// says "not a draft" instead of "not known yet".
    pub agent_fields_known: bool,
    /// The question forms and pages the user removed without answering, as gxserver keeps them
    /// (`crate::questions::later`). Absent means unchanged.
    pub removed_question_ids: crate::state::Stamped<Vec<String>>,
    /// The pages their agent retired (`ghostex page retire`), as gxserver keeps them: their cards
    /// read Replaced (`transcript::document`). Absent means unchanged.
    pub retired_page_ids: Vec<String>,
    /// The pages the reader starred in this chat, as gxserver keeps them
    /// (`questions::later::starred_page_ids` adds this client's changes and follows each star to
    /// the newest version of its file).
    pub starred_page_ids: Vec<String>,
    /// The pages that wait only to be looked at which the reader opened, as gxserver keeps them
    /// (`questions::later::opened_page_ids` adds this client's opens): they keep their dock row
    /// but leave the unseen counts.
    pub opened_page_ids: Vec<String>,
    /// The Inbox's pings the reader marked read (dock row keys, gxserver's `readPingKeys`):
    /// they keep their row and lose only their unread look (`extras::inbox_pings`).
    pub read_ping_keys: Vec<String>,
    /// The forms and pages back from a snooze that ended (ids, gxserver's `remindedQuestionIds`):
    /// their Inbox rows are reminders, drawn with a clock (`extras::work_cards::reminder_of`).
    pub reminded_question_ids: Vec<String>,
    /// When each snoozed form or page comes back (epoch ms, by id), as gxserver keeps it: the
    /// dock's Snoozed row (`extras::work_cards::dock`).
    pub later_question_until: std::collections::BTreeMap<String, i64>,
    /// The session's resource index as gxserver keeps it (`crate::questions::resource_index`):
    /// every form, page and chart of the whole conversation, which the Resources pill and list add
    /// to what the loaded rows hold. Absent means unchanged.
    pub resource_index: crate::state::Stamped<crate::questions::resource_index::ResourceIndex>,
    /// Questions older than this stamp no longer count. Absent means unchanged, `null` means none.
    pub async_questions_since: Option<i64>,
    /// When this session was forked from another (epoch ms): questions asked before then belong to
    /// the parent. Absent means unchanged, `null` means it is no fork.
    pub forked_at: Option<i64>,
    /// When gxserver restarted the agent after its Native host died mid-turn, epoch ms, oldest
    /// first (`agentRestartedAt`); `transcript/agent_restarts.rs` marks each cut-off turn.
    pub agent_restarted_at: Vec<i64>,
    /// How this chat's secret requests ended (`secretLines`, `transcript/secret_lines.rs`), oldest
    /// first; `None` from a gxserver that does not send them, whose chats keep the closed cards.
    pub secret_lines: Option<Vec<ghostex_gx_protocol::SecretLine>>,
    /// What this chat's threads sent to its Inbox (`inboxDeliveries`,
    /// `transcript/inbox_deliveries.rs`), oldest first.
    pub inbox_deliveries: std::sync::Arc<Vec<ghostex_gx_protocol::InboxDelivery>>,
    /// The transcript family, for example `claude` or `codex`.
    pub agent: Option<String>,
    pub agent_session_id: Option<String>,
    /// The session's own launch agent id, carried by reads alone.
    pub session_agent_id: Option<String>,
    /// A draft session's agent choices, carried by reads alone; an omission promotes the draft.
    pub available_agents: Option<Value>,
    /// The agents a started chat can go on with in the same chat (`menus/chat_switch.rs`), reads
    /// alone.
    pub chat_agents: Option<Value>,
    /// The chat can't go to another project or computer (`extras/chat_move.rs`), reads alone.
    pub chat_stays: bool,
    /// The same-family accounts a prompted session can resume under, reads alone.
    pub switchable_agents: Option<Value>,
    /// The session runs on its own login (its command sets the profile or runs a wrapper), so it
    /// offers no account. Reads alone, and only a read that says so changes it.
    pub uses_own_login: bool,
    /// The icons of the agents turned on in Settings › Agents, carried by reads alone; `None`
    /// until a read says (an older daemon), which shows every provider's model menu tab.
    pub enabled_agent_icons: Option<Vec<String>>,
    /// Model and effort read off the agent's screen. Absent means unchanged; merged by evidence.
    pub selected_options: Option<Value>,
    /// How many times `setSelectedOptions` was handed a NEW object, which is the identity family
    /// e1's detection effect depends on. Equal values with different identities still count.
    pub selected_options_generation: u64,
    /// The blocking or failed terminal state. Cleared on omission.
    pub terminal_notice: Option<Value>,
    /// gxserver's `agentGone`: the agent left its terminal with no notice saying so.
    pub agent_gone: bool,
    /// Live on-screen progress such as compaction. Cleared on omission.
    pub terminal_activity: Option<Value>,
    /// Subagents on the agent's screen. Cleared on omission, never gated on `working`.
    pub agent_fleet: Option<Value>,
    /// The agent's task list. Cleared on omission, never gated on `working`.
    pub agent_tasks: Option<Value>,
    /// Claude's Workflow runs, the workflow cards' source. Cleared on omission.
    pub workflows: Option<Value>,
    /// Commands Ghostex typed into the agent itself. Unchanged on omission, never cleared.
    pub app_commands: Vec<Value>,
    /// The prompt the agent handed back after an Escape. Unchanged on omission.
    pub returned_prompt: Option<Value>,
    /// The new chat a safety check card opened (`questions::model_switch::open_new_chat`).
    pub opened_chat: Option<Value>,
    /// A coordinator's threads (`{ threads }`); present only for a coordinator.
    /// Unchanged on omission.
    pub coordinator_threads: crate::state::Stamped<Option<crate::document::SharedValue>>,
    /// The thread list exactly as the socket last carried it: the base a `coordinatorThreadsPatch`
    /// applies to (`session/thread_patch.rs`). Reads never touch it, so it matches what gxserver
    /// remembers sending this socket even when a read set `coordinator_threads` meanwhile. Shared
    /// with the frame it came in (`document::SharedValue`), so it is no copy of its own.
    pub coordinator_threads_wire: Option<crate::document::SharedValue>,
    /// True after a `coordinatorThreadsPatch` failed to apply and we already emitted
    /// `Effect::Reconnect` + `resubscribe` to request a fresh snapshot, so remaining buffered
    /// patched `sessionChatState` frames already in flight on the socket are ignored instead of
    /// triggering a reconnect/resubscribe storm. Cleared when a `Snapshot`/`Replaced` frame or a
    /// full `coordinatorThreads` frame arrives.
    pub coordinator_threads_resync_in_flight: bool,
    /// This session's side chats (`[{ projectId, sessionId, title, ... }]`); unchanged on omission.
    pub side_chats: Option<Value>,
    /// For a side chat, its main session (`{ sessionId, title }`); unchanged on omission.
    pub side_chat_of: Option<Value>,
    /// The session's secret requests (`extras::secret_requests`); unchanged on omission.
    pub secret_requests: Option<Value>,
    /// Which waits are snoozed, on any chat (`extras::row_snooze`); unchanged on omission, `None`
    /// with a gxserver from before it.
    pub snoozed_waits: Option<Value>,
    /// What only the user may allow (`extras::owner_asks`); unchanged on omission.
    pub owner_asks: Option<Value>,
    pub can_attach_secret: bool,
    /// The session's Needs you to-dos (`extras::needs_you`); unchanged on omission.
    pub needs_you: Option<Value>,
    /// The branch this chat last ran on and the folder's now, while they differ
    /// (`extras::composer_cards`); unchanged on omission.
    pub branch_change: Option<Value>,
    /// The session's own work items (`extras::work_source`); unchanged on omission. Stamped, so
    /// the kept parts built from it check it in one compare.
    pub session_work: crate::state::Stamped<Option<Value>>,
    /// For a coordinator's thread: the approvals its coordinator's chat answered for it
    /// (`extras::relayed_approvals::audit_lines`); unchanged on omission.
    pub relayed_answers: Option<Value>,
    /// Autopilot, as gxserver says (`{ on, covered }`, server/src/autopilot/mod.rs): its pill
    /// (`extras::autopilot`). Unchanged on omission.
    pub autopilot: Option<Value>,
    /// Ghostex Collab, as gxserver says (`extras::collab`). Unchanged on omission.
    pub collab: crate::state::Stamped<Option<Value>>,
    /// Set on a Ghostex Collab guest's page (`{ viewerId, name }`, `setCollabGuest`).
    pub collab_guest: crate::state::Stamped<Option<Value>>,
    /// How the messages this session sent other agents and left waiting ended, by send id.
    /// Unchanged on omission.
    pub agent_message_deliveries: Option<Value>,
    /// Latched once gxserver has read this session's screen; an omission never unsets it.
    pub screen_probed: bool,
    /// The session's Cloud Box is paused or stopped: its host refused a read with
    /// `cloudBoxAsleep` (`session/cloud_box.rs`). A sent message wakes it.
    pub cloud_box_asleep: bool,
    /// The computer the session runs on and what this computer holds for it
    /// (`session/computer.rs`).
    pub computer: crate::session::computer::ComputerState,
    /// Where the transcript's `#123` links go: the project's GitHub issues address, from its
    /// `origin` (`Event::ProjectOriginChanged`, `transcript/issue_links.rs`).
    pub issue_link_base: Option<String>,
    /// Live work as the chat channel itself reports it.
    pub server_working: bool,
    /// The session activity gxserver presents, which is what the sidebar spinner reads.
    pub session_activity_working: bool,
    /// The host's own live-work signal, merged with the server's.
    ///
    /// It was `options.working` in `controller.ts`, which only a Storybook story ever passed: the
    /// product's own caller (`native-host.ts`) left it out, so it was inert there and has no
    /// writer here on purpose. Kept because it is the seam a host WOULD push a live-work signal
    /// through, and the five readers that merge it are the shipped rule.
    pub external_working: bool,
    /// The local Stop suppression: the user pressed Escape and the spinner is held down.
    pub interrupted: bool,
    /// When the current working run began, so a previous turn's terminal lifecycle cannot settle
    /// the new one instantly.
    pub working_started_at_ms: Option<f64>,
    /// The account switch gxserver reports. Three-state on the wire.
    pub account_switch: Tri<Value>,
    /// Ghostex's automatic retry after an API connection or server error. Three-state on the wire.
    pub api_retry: Tri<Value>,
    /// A switch to another account waiting for the task to finish (`menus/busy_switch.rs`).
    /// Three-state on the wire.
    pub account_switch_queued: Tri<Value>,
    /// A model selection waiting on the agent. Three-state on the wire.
    pub pending_model_selection: Tri<Value>,
    /// A new coordinator's first message waiting for Start (`composer/first_message.rs`).
    /// Three-state on the wire.
    pub first_message: Tri<Value>,
    /// Ghostex's own prompt queue. `None` means no frame has carried a `queue` field yet, which is
    /// the "daemon does not support it" state and hides every queue control; an empty list means
    /// supported and empty.
    pub queue_prompts: crate::state::Stamped<Option<Vec<Value>>>,
    /// Un-patched authoritative queue rows from the latest server snapshot/frame or settled RPC.
    pub server_queue_prompts: Option<Vec<Value>>,
    /// Highest server queue version observed so older snapshots cannot resurrect deleted prompts.
    pub server_queue_version: Option<u64>,
    /// Highest server `(epoch, inbox_version)` observed so out-of-order frames cannot resurrect
    /// answered, dismissed, snoozed, or seen Inbox items.
    pub server_inbox_epoch: i64,
    pub server_inbox_version: Option<u64>,
    /// Monotonic counter bumped whenever authoritative server queue state updates.
    pub queue_revision: u64,
    /// The latest synced composer draft. Unchanged on omission; a clear is an explicit empty
    /// `content`.
    pub synced_draft: Option<crate::document::SharedValue>,
    /// Bumped on every assignment of `synced_draft`, which is every `setSyncedDraft` with a
    /// merged (and therefore new) object: the identity the `useEffect` on `syncedDraft` re-runs
    /// on.
    pub synced_draft_revision: u64,
    /// The revision the delivered-draft receipts were last handed to the host for.
    pub deliveries_recorded_revision: u64,
}

impl SessionState {
    /// Whether this chat is known to run as a Native chat.
    pub fn is_native(&self) -> bool {
        self.non_cli_mode == Some(true)
    }
}

impl Default for SessionState {
    fn default() -> Self {
        Self {
            boot_config: None,
            presentation: Default::default(),
            boot_read_request: None,
            boot_subscribed_limit: None,
            server_status: ChatStatus::Loading,
            error: None,
            lifecycle: None,
            prompt: None,
            retired_async_question_ids: Vec::new(),
            later_question_ids: Default::default(),
            unavailable_modes: Vec::new(),
            claude_chrome: Default::default(),
            connectors_reload: Default::default(),
            non_cli_mode: None,
            quote_pills: false,
            queue_paused: false,
            switch_to_native_queued: false,
            switch_to_native_wait: None,
            native_mode_switch_capable: false,
            deletes_checked: None,
            native_default_for_agent: None,
            native_switch_dismissed: None,
            preferred_chat_first: None,
            is_coordinator_thread: None,
            agent_fields_known: false,
            removed_question_ids: Default::default(),
            retired_page_ids: Vec::new(),
            starred_page_ids: Vec::new(),
            opened_page_ids: Vec::new(),
            read_ping_keys: Vec::new(),
            reminded_question_ids: Vec::new(),
            later_question_until: Default::default(),
            resource_index: Default::default(),
            async_questions_since: None,
            forked_at: None,
            agent_restarted_at: Vec::new(),
            secret_lines: None,
            inbox_deliveries: Default::default(),
            agent: None,
            agent_session_id: None,
            session_agent_id: None,
            available_agents: None,
            chat_agents: None,
            chat_stays: false,
            switchable_agents: None,
            uses_own_login: false,
            enabled_agent_icons: None,
            selected_options: None,
            selected_options_generation: 0,
            terminal_notice: None,
            agent_gone: false,
            terminal_activity: None,
            agent_fleet: None,
            agent_tasks: None,
            workflows: None,
            app_commands: Vec::new(),
            returned_prompt: None,
            opened_chat: None,
            coordinator_threads: Default::default(),
            coordinator_threads_wire: None,
            coordinator_threads_resync_in_flight: false,
            side_chats: None,
            side_chat_of: None,
            secret_requests: None,
            snoozed_waits: None,
            owner_asks: None,
            can_attach_secret: false,
            needs_you: None,
            branch_change: None,
            session_work: Default::default(),
            relayed_answers: None,
            autopilot: None,
            collab: Default::default(),
            collab_guest: Default::default(),
            agent_message_deliveries: None,
            screen_probed: false,
            cloud_box_asleep: false,
            computer: Default::default(),
            issue_link_base: None,
            server_working: false,
            session_activity_working: false,
            external_working: false,
            interrupted: false,
            working_started_at_ms: None,
            account_switch: Tri::Absent,
            api_retry: Tri::Absent,
            account_switch_queued: Tri::Absent,
            pending_model_selection: Tri::Absent,
            first_message: Tri::Absent,
            queue_prompts: Default::default(),
            server_queue_prompts: None,
            server_queue_version: None,
            server_inbox_epoch: 0,
            server_inbox_version: None,
            queue_revision: 0,
            synced_draft: None,
            synced_draft_revision: 0,
            deliveries_recorded_revision: 0,
        }
    }
}

/// Who this chat is, fixed for the life of the core.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SessionIdentity {
    /// This client's opaque id, echoed back as a draft's `originClientId`. The host supplies it,
    /// because the core generates no random values.
    pub client_id: String,
    pub project_id: String,
    pub session_id: String,
    /// `<projectId>:<sessionId>`, with a `remote-<machineId>:` prefix off the local machine.
    ///
    /// The storage key for every per-session record, and the identity a stored option state is
    /// scoped by. The host builds it (it is the one that knows the machine), and it arrives with
    /// the boot read rather than being rebuilt here.
    pub session_key: String,
}
