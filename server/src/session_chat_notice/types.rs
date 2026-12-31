use super::*;

// ---------------------------------------------------------------------------
// Wire contract (mirror of packages/shared/session-chat-agent-state.ts SessionChatTerminalNotice)
// ---------------------------------------------------------------------------

/// The agent cannot talk to its provider until the user signs in again.
pub const SESSION_CHAT_NOTICE_LOGIN_EXPIRED: &str = "loginExpired";
/// The title of the `loginExpired` notice for a Claude login whose organization disabled
/// subscription access or whose plan lapsed: the account itself is unusable, so the fix is another account. A session on
/// a saved account names it instead (session_chat_account_sign_in.rs).
pub const CLAUDE_ACCOUNT_DISABLED_TITLE: &str = "This account can't use Claude";
/// That notice's detail, which stays the same whatever the title names, so it is what marks the
/// notice (`account_disabled`).
pub const CLAUDE_ACCOUNT_DISABLED_DETAIL: &str = "Its plan or organization no longer allows Claude Code. Ghostex moves this chat to another account when you send, or switch now.";
/// A workspace/directory trust dialog is blocking the composer.
pub const SESSION_CHAT_NOTICE_TRUST_PROMPT: &str = "trustPrompt";
/// A sibling blocking dialog about settings/permissions.
pub const SESSION_CHAT_NOTICE_PERMISSIONS_WARNING: &str = "permissionsWarning";
/// Usage/rate/credit limit reported on screen.
pub const SESSION_CHAT_NOTICE_USAGE_LIMIT: &str = "usageLimit";
/// Network/server failure reported on screen.
pub const SESSION_CHAT_NOTICE_STREAM_ERROR: &str = "streamError";
/// A blocking update dialog.
pub const SESSION_CHAT_NOTICE_UPDATE_PROMPT: &str = "updatePrompt";
/// The agent process appears to have exited back to a shell.
pub const SESSION_CHAT_NOTICE_AGENT_EXITED: &str = "agentExited";
/// The agent reported an error; this alone does not establish that it exited.
pub const SESSION_CHAT_NOTICE_AGENT_ERROR: &str = "agentError";
/// Something the agent reported beside its reply that needs no answer and is no failure of the
/// reply (a Native Codex chat's MCP server that did not start, a hook that stopped it, a command
/// Auto-review denied). No recovery or queue rule reads this kind.
pub const SESSION_CHAT_NOTICE_AGENT_NOTE: &str = "agentNote";
/// Input accepted but held client-side until the running turn ends.
pub const SESSION_CHAT_NOTICE_QUEUED_INPUT: &str = "queuedInput";
/*
The send watchdog could not prove a message reached the agent. ONE kind covers
every watchdog verdict about a lost send — including the affirmative one built
by `session_chat_delivery_mismatch_notice` — because the kind is what carries
this state's rules: it blocks the prompt queue, it is exempt from clean-screen
retirement (it describes a past event, not anything painted right now), and
clients already render it. Splitting the affirmative case into a second kind
would silently opt it out of all three.
*/
pub const SESSION_CHAT_NOTICE_DELIVERY_FAILED: &str = "deliveryFailed";
/// The id of the Fix it action on a delivery card the send recovery gave up on.
pub const SESSION_CHAT_NOTICE_ACTION_FIX_SEND: &str = "fixSend";
/*
CDXC:AgentScreenDetection 2026-08-28:
The agent's API refused to answer the last message (Claude Code's safeguards
refusal row). Detected from the session TRANSCRIPT, not the screen — the
follower spots the recorded refusal row, which is authoritative where a screen
capture is a guess. A separate kind from `deliveryFailed` on purpose: the
message DID reach the agent and the composer works fine, so this must not
block the prompt queue — but like `deliveryFailed` it describes a past event,
so a clean screen must not retire it.
*/
pub const SESSION_CHAT_NOTICE_API_REFUSAL: &str = "apiRefusal";
/// A Codex decision surface has replaced the ordinary composer. The concrete
/// title/detail come from the source-derived screen classifier.
pub const SESSION_CHAT_NOTICE_CLAUDE_INPUT_BLOCKED: &str = "claudeInputBlocked";
pub const SESSION_CHAT_NOTICE_CODEX_INPUT_BLOCKED: &str = "codexInputBlocked";
/// A Cursor model/effort picker owns terminal input while retaining the normal
/// composer frame around its filter field.
pub const SESSION_CHAT_NOTICE_CURSOR_INPUT_BLOCKED: &str = "cursorInputBlocked";
/// A Grok Build card, picker, modal, authentication flow, or special editor
/// owns terminal input instead of the ordinary composer.
pub const SESSION_CHAT_NOTICE_GROK_INPUT_BLOCKED: &str = "grokInputBlocked";
/// A Hermes prompt_toolkit state, Ink overlay, setup, or authentication flow
/// owns terminal input instead of the ordinary composer.
pub const SESSION_CHAT_NOTICE_HERMES_INPUT_BLOCKED: &str = "hermesInputBlocked";
/// An OMP approval, prompt, selector, authentication flow, focused panel, or
/// modal owns terminal input instead of the ordinary composer.
pub const SESSION_CHAT_NOTICE_OMP_INPUT_BLOCKED: &str = "ompInputBlocked";
/// A Pi focused selector, prompt, authentication flow, or modal has replaced
/// its ordinary prompt editor.
pub const SESSION_CHAT_NOTICE_PI_INPUT_BLOCKED: &str = "piInputBlocked";
/// An Empryo panel (`/router`, `/models`, `/settings`, the Ctrl+K palette, …) has the
/// keyboard instead of its input box.
pub const SESSION_CHAT_NOTICE_EMPRYO_INPUT_BLOCKED: &str = "empryoInputBlocked";
/// Empryo has no model it can use or lost an account's sign-in; informational, since the row
/// that says so stays on screen after it is fixed.
pub const SESSION_CHAT_NOTICE_EMPRYO_SIGN_IN: &str = "empryoSignIn";
/// Claude Code's tool permission prompt ("Do you want to proceed?" over
/// Yes/No rows), read off the screen: answerable the same way the resume
/// picker is, and the only card for it when the hook-derived approval card
/// never arrived or was retired early.
pub use crate::session_chat_resume_prompt::SESSION_CHAT_PERMISSION_PROMPT_KIND as SESSION_CHAT_NOTICE_PERMISSION_PROMPT;
/// Claude Code's resume-usage picker: an on-screen chooser the chat surface can
/// ANSWER, not just point at. Its rows ride the notice as `choices`.
pub use crate::session_chat_resume_prompt::SESSION_CHAT_RESUME_PROMPT_KIND as SESSION_CHAT_NOTICE_RESUME_PROMPT;
/// Claude Code's safeguards "Session paused" chooser (switch to the fallback
/// model vs edit the prompt): answerable the same way the resume picker is.
pub use crate::session_chat_resume_prompt::SESSION_CHAT_SESSION_PAUSED_PROMPT_KIND as SESSION_CHAT_NOTICE_SESSION_PAUSED_PROMPT;
/// Claude Code's model/effort switch confirmation ("Switch model?" / "Change
/// effort level?"): answerable the same way the resume picker is.
pub use crate::session_chat_resume_prompt::SESSION_CHAT_SWITCH_CONFIRM_PROMPT_KIND as SESSION_CHAT_NOTICE_SWITCH_CONFIRM_PROMPT;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionChatTerminalNoticeSeverity {
    Error,
    Warning,
    Info,
}

impl SessionChatTerminalNoticeSeverity {
    fn as_str(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warning => "warning",
            Self::Info => "info",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionChatTerminalNoticeSource {
    /// Classified from the session's terminal screen.
    Screen,
    /// Raised by the send-delivery watchdog.
    Watchdog,
}

impl SessionChatTerminalNoticeSource {
    fn as_str(self) -> &'static str {
        match self {
            Self::Screen => "screen",
            Self::Watchdog => "watchdog",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionChatTerminalNoticeActionKind {
    /// Client-side: show the session's terminal instead of the chat.
    SwitchToTerminal,
    /// Verbatim bytes, delivered through the existing approval-answer path.
    SendKeys,
    RecoverCodexConversation,
    /// Server-side: remember the session's folders as trusted, then accept
    /// the prompt on screen (session_chat_trust_memory.rs).
    TrustAndRemember,
    /// Server-side: sleep and wake a session whose agent exited to the shell
    /// (session_chat_agent_restart.rs).
    RestartAgent,
    /// Client-side: open the action's `url` in the browser. A client from before this kind
    /// leaves the button out, so a notice that has one also says where the link is.
    OpenLink,
}

impl SessionChatTerminalNoticeActionKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::SwitchToTerminal => "switchToTerminal",
            Self::SendKeys => "sendKeys",
            Self::RecoverCodexConversation => "recoverCodexConversation",
            Self::TrustAndRemember => "trustAndRemember",
            Self::RestartAgent => "restartAgent",
            Self::OpenLink => "openLink",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionChatTerminalNoticeAction {
    pub id: String,
    pub label: String,
    pub kind: SessionChatTerminalNoticeActionKind,
    /// Raw bytes for `SendKeys`, sent as `send`; the page an `OpenLink` action opens, sent as
    /// `url`; the saved account a `RestartAgent` sign-in signs in to, sent as `accountId`; never
    /// set for `SwitchToTerminal`.
    pub send: Option<String>,
}

impl SessionChatTerminalNoticeAction {
    pub fn switch_to_terminal(label: &str) -> Self {
        Self {
            id: "switchToTerminal".to_string(),
            label: label.to_string(),
            kind: SessionChatTerminalNoticeActionKind::SwitchToTerminal,
            send: None,
        }
    }

    /// Try again on the card of an agent that could not start or stopped for good: starts it again
    /// (`retryStart`, session_chat_agent_restart.rs).
    pub fn try_again() -> Self {
        Self {
            id: super::SESSION_CHAT_NOTICE_ACTION_RETRY_START.to_string(),
            label: "Try again".to_string(),
            kind: SessionChatTerminalNoticeActionKind::RestartAgent,
            send: None,
        }
    }

    pub fn send_keys(id: &str, label: &str, send: &str) -> Self {
        Self {
            id: id.to_string(),
            label: label.to_string(),
            kind: SessionChatTerminalNoticeActionKind::SendKeys,
            send: Some(send.to_string()),
        }
    }

    /// Fix it: the send recovery gxserver already tried on its own (session_chat_queue_runtime/send_heal.rs),
    /// run again because the user asked. It rides the `restartAgent` answer every client already sends.
    pub fn fix_send() -> Self {
        Self {
            id: SESSION_CHAT_NOTICE_ACTION_FIX_SEND.to_string(),
            label: "Fix it".to_string(),
            kind: SessionChatTerminalNoticeActionKind::RestartAgent,
            send: None,
        }
    }

    /// Retry: the failed message goes back to the queue with nothing else changed.
    pub fn retry_send() -> Self {
        Self {
            id: crate::session_chat_send_failure::ACTION_RETRY.to_string(),
            label: "Retry".to_string(),
            kind: SessionChatTerminalNoticeActionKind::RestartAgent,
            send: None,
        }
    }

    /// Start fresh: the agent starts on a new conversation in this session, for a failed message
    /// whose agent is gone and has no conversation to resume.
    pub fn start_fresh_send() -> Self {
        Self {
            id: crate::session_chat_send_failure::ACTION_START_FRESH.to_string(),
            label: "Start fresh".to_string(),
            kind: SessionChatTerminalNoticeActionKind::RestartAgent,
            send: None,
        }
    }

    /// CDXC:SessionChat 2026-12-28 DECISION:
    /// User (Q3355, "Add the two small extras too"): put a one-click Rewind button directly on the
    /// `inputRejected` error card. Rides the `restartAgent` answer lane so desktop, web, and every
    /// installed phone (including 11.2.1+) render and send it without a new app build; kept
    /// click-only in `gx-chat-core` so Cmd+Enter never rewinds by accident.
    /// SEE-ALSO: packages/gx-chat-core/src/questions/terminal_prompts.rs (`terminal_notice_action_shortcut_eligible`), server/src/session_chat_rewind.rs (`rewind_last_message_for_input_rejected`).
    pub fn rewind_last_message() -> Self {
        Self {
            id: super::SESSION_CHAT_NOTICE_ACTION_REWIND_LAST_MESSAGE.to_string(),
            label: "Rewind last message".to_string(),
            kind: SessionChatTerminalNoticeActionKind::RestartAgent,
            send: None,
        }
    }

    /// Compact a full chat and go on (server/src/accounts/refused_request.rs `compact_now`). Rides
    /// the `restartAgent` answer lane every installed client already sends.
    pub fn compact_full_chat(label: &str) -> Self {
        Self {
            id: super::SESSION_CHAT_NOTICE_ACTION_COMPACT_FULL_CHAT.to_string(),
            label: label.to_string(),
            kind: SessionChatTerminalNoticeActionKind::RestartAgent,
            send: None,
        }
    }

    /// A button that opens `url` in the browser.
    pub fn open_link(id: &str, label: &str, url: &str) -> Self {
        Self {
            id: id.to_string(),
            label: label.to_string(),
            kind: SessionChatTerminalNoticeActionKind::OpenLink,
            send: Some(url.to_string()),
        }
    }

    pub fn trust_and_remember() -> Self {
        Self {
            id: "trustAndRemember".to_string(),
            label: "Trust and Remember".to_string(),
            kind: SessionChatTerminalNoticeActionKind::TrustAndRemember,
            send: None,
        }
    }

    fn to_value(&self) -> Value {
        let mut map = Map::new();
        map.insert("id".to_string(), json!(self.id));
        map.insert("label".to_string(), json!(self.label));
        map.insert("kind".to_string(), json!(self.kind.as_str()));
        if self.id == crate::accounts::removed_account::ACTION_USE_OWN_LOGIN {
            map.insert("primary".to_string(), json!(true));
        }
        if let Some(send) = self.send.as_deref() {
            let key = match self.kind {
                SessionChatTerminalNoticeActionKind::OpenLink => "url",
                // The saved account a sign-in card's Sign in again signs in to
                // (session_chat_account_sign_in.rs), for a device that signs it in elsewhere.
                SessionChatTerminalNoticeActionKind::RestartAgent => "accountId",
                _ => "send",
            };
            map.insert(key.to_string(), json!(send));
        }
        Value::Object(map)
    }
}

/*
CDXC:SessionChat 2026-08-21:
Rows of an on-screen picker the chat surface can answer from here. A notice
that carries them is not just "go look at your terminal": the client renders
the same option rows the AskUserQuestion card uses and sends the pick back
through answerSessionChatPrompt's `terminalChoice` lane, which re-reads the
live screen and walks the highlight onto that row.

`selected` is where the TUI highlight sits AT DETECTION TIME. It is shown as
the TUI's own default, never used to compute keystrokes — the highlight can
move (the user arrows around in the terminal) between a detection and an
answer, so the answer path always re-derives it from a fresh capture.
*/
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionChatTerminalNoticeChoice {
    /// 0-based row index, which is what an answer addresses.
    pub index: usize,
    pub label: String,
    pub selected: bool,
}

impl SessionChatTerminalNoticeChoice {
    fn to_value(&self) -> Value {
        json!({
            "index": self.index,
            "label": self.label,
            "selected": self.selected,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionChatTerminalNotice {
    /// Open set: clients must render an unknown kind generically.
    pub kind: String,
    pub severity: SessionChatTerminalNoticeSeverity,
    pub title: String,
    pub detail: Option<String>,
    /// The terminal's own line the card is about ("● Login expired · Please run /login"), drawn behind the card's Details toggle (`details`), never in `detail`.
    /// CDXC:SessionChat 2026-11-03 DECISION: User (Q1136): raw terminal output goes only behind a Details toggle on the card or in Terminal view, never in the card's sentences.
    /// SEE-ALSO: apps/desktop/src/app/native_chat/tone_card.rs (`details_toggle`), apps/mobile/app/src/chat/native/cards/DetailsToggle.tsx.
    pub details: Option<String>,
    /// SGR-stripped last visible lines, for the card's collapsible evidence.
    pub screen_tail: Option<String>,
    /// The few lines that say why, behind the card's Details toggle (`errorLines`): what a failed start printed, without the shell prompt it left.
    pub error_lines: Option<String>,
    /// The command an approval card asks to run, drawn under its title while the card is folded (`approvalCommand`, read by the chat core's `collapsedDetail`).
    pub approval_command: Option<String>,
    /// Where gxserver wrote lines of its own into `approval_command` (a count of what it left out,
    /// a note that the start is not on the screen), sent as `approvalCommandCuts` so the chat draws
    /// them as gxserver's (session_chat_approval_cut.rs). Old clients ignore the field.
    pub approval_command_cuts: Vec<crate::session_chat_approval_cut::CharCut>,
    /// What a Claude Code permission prompt asks (`permissionRequest`), which the chat core turns into the approval card's title, command and warning.
    pub permission_request: Option<crate::session_chat_claude_permission::ClaudePermissionRequest>,
    /// The whole plan Claude's "Ready to code?" asks to approve, as Markdown from its plan file (`plan`); the screen shows only a scrolled window of it (session_chat_claude_plan.rs).
    pub plan: Option<String>,
    /// When Claude Code blocks this prompt by itself because nobody answered (`autoBlockAt`, RFC3339): read off its countdown, which is no part of the prompt's identity (`split_claude_auto_block`).
    pub auto_block_at: Option<String>,
    pub source: SessionChatTerminalNoticeSource,
    /// RFC3339 millis; also the client's dismissal key.
    pub detected_at: String,
    pub actions: Vec<SessionChatTerminalNoticeAction>,
    /// Answerable picker rows, in screen order. Empty for every notice that
    /// only describes a state.
    pub choices: Vec<SessionChatTerminalNoticeChoice>,
    pub dialog: Option<crate::session_chat_terminal_dialog::TerminalDialog>,
    pub conversation_lock: Option<crate::session_chat_codex_lock::ConversationLock>,
    /// A trust prompt on a remembered folder: the detection funnel answers it
    /// itself and clients never see it (session_chat_trust_memory.rs).
    pub auto_trust: bool,
    /// A usage-limit notice while account recovery waits with every account full: what the card says about it (accounts/limit_wait.rs). Attached by `resolve_session_chat_terminal_notice`, never classified from the screen.
    pub account_wait: Option<Value>,
    /// A non-account-switched usage-limit notice (for example Antigravity CLI): quota-blocked or
    /// waiting-for-reset state plus parsed `resetsAt` (`accounts/quota_wait.rs`). Additive so older
    /// phones ignore it and still render the plain usage-limit notice cleanly.
    pub quota_wait: Option<Value>,
    /// The early warning before an account runs out (`usageWarning`, accounts/usage_warning.rs):
    /// the facts the chat core builds its dropdown from (`blocked`, `coordinator`). Never
    /// classified from the screen.
    pub usage_warning: Option<Value>,
    /// A checkbox the card draws above its buttons (`checkbox`: `label`, `checked`, `hint` for its
    /// (i) tooltip, and the `answer` a click sends), for a card Ghostex makes itself; never
    /// classified from the screen (CDXC:AgentProviders 2026-11-14 in server/src/carry_on_compaction.rs).
    pub checkbox: Option<Value>,
    /// Several such checkboxes (`checkboxes`), for clients whose chat core draws them, with the
    /// card's words for them (`checkboxesDetail`, the detail without what the rows already show);
    /// `checkbox` and `detail` stay for older clients (CDXC:Coordinators 2026-11-16 in
    /// server/src/coordinators/stopped_by_restart.rs, Q68).
    pub checkboxes: Option<Value>,
    pub checkboxes_detail: Option<String>,
    /// The card's own actions already close it (a "Not now" that gxserver answers), so clients
    /// leave out their own Dismiss (`ownsDismiss`); older clients ignore it and keep both.
    pub owns_dismiss: bool,
    /// The card of an agent that did not start: a chat with no replies yet may go on with another
    /// one (`offersOtherAgent`; the chat core adds the button, questions/other_agent.rs).
    pub offers_other_agent: bool,
    /// The failed queue row this card stands for (session_chat_send_failure.rs).
    pub send_failure_prompt_id: Option<String>,
    /// The agent's own sign-in this card offers or waits on (`signIn`: `agent`, `state`
    /// `signedOut`/`waiting`/`didntFinish`, `computerName`, and the page's `url` while waiting),
    /// from session_chat_agent_sign_in.rs. The chat core words and draws it for the device; older
    /// clients ignore it and show `title`, `detail` and `actions`, which name the computer.
    pub sign_in: Option<Value>,
    /// The service refused the request itself (refused_request.rs), so sending it again can't work.
    /// Never sent to a client.
    pub(crate) refused: Option<super::RefusedRequest>,
    /// Server-side delivery policy for this particular detected state.
    blocks_input: bool,
    /// The identity of the exact request an OMP approval's rows answer (`omp_request_identity` in
    /// session_chat_omp_blocking.rs): part of what makes two readings the same notice, never sent
    /// to a client.
    request_identity: Option<String>,
    /// `detected_at` is when the agent itself recorded this, not when Ghostex first saw it, so a
    /// later one in the same words is another notice (`with_recorded_at`). Never sent to a client.
    recorded: bool,
    /// Informational removed-account card shown on a healthy running chat whose live agent still
    /// works (`accounts/removed_account.rs`). Never blocks sends, queue delivery, or coordinators;
    /// cleared when an actual agent login/start failure decorates the notice. Never sent on wire.
    pub(crate) passive_account_removed: bool,
    /// Set on a removed-account card whose conversation was kept apart (`accounts/removed_account.rs`),
    /// which carries no actions on a Native chat. Never sent on wire.
    pub(crate) removed_account_stays: crate::accounts::apart::Stays,
}

impl SessionChatTerminalNotice {
    pub fn new(
        kind: &str,
        severity: SessionChatTerminalNoticeSeverity,
        source: SessionChatTerminalNoticeSource,
        title: impl Into<String>,
    ) -> Self {
        Self {
            kind: kind.to_string(),
            severity,
            title: title.into(),
            detail: None,
            details: None,
            screen_tail: None,
            error_lines: None,
            approval_command: None,
            approval_command_cuts: Vec::new(),
            permission_request: None,
            plan: None,
            auto_block_at: None,
            source,
            detected_at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            actions: Vec::new(),
            choices: Vec::new(),
            dialog: None,
            conversation_lock: None,
            auto_trust: false,
            account_wait: None,
            quota_wait: None,
            usage_warning: None,
            checkbox: None,
            checkboxes: None,
            checkboxes_detail: None,
            owns_dismiss: false,
            offers_other_agent: false,
            send_failure_prompt_id: None,
            sign_in: None,
            refused: None,
            blocks_input: session_chat_notice_kind_blocks_input(kind),
            request_identity: None,
            recorded: false,
            passive_account_removed: false,
            removed_account_stays: Default::default(),
        }
    }

    /// Dates the notice by the agent's own record of it instead of by when it was seen.
    pub fn with_recorded_at(mut self, at: String) -> Self {
        self.detected_at = at;
        self.recorded = true;
        self
    }

    /// Whether `detected_at` is the agent's own record of when it happened.
    pub fn is_recorded(&self) -> bool {
        self.recorded
    }

    pub(crate) fn with_refused(mut self, refused: Option<super::RefusedRequest>) -> Self {
        self.refused = refused;
        self
    }

    /// Whether the agent refuses to go on because its conversation is full.
    pub(crate) fn chat_full(&self) -> bool {
        self.refused.is_some_and(super::RefusedRequest::chat_full)
    }

    pub fn with_detail(mut self, detail: impl Into<String>) -> Self {
        let detail = detail.into();
        self.detail = (!detail.trim().is_empty()).then_some(detail);
        self
    }

    pub fn with_details(mut self, details: Option<String>) -> Self {
        self.details = details.filter(|details| !details.trim().is_empty());
        self
    }

    pub fn with_screen_tail(mut self, screen_tail: Option<String>) -> Self {
        self.screen_tail = screen_tail.filter(|tail| !tail.trim().is_empty());
        self
    }

    pub fn with_error_lines(mut self, error_lines: Option<String>) -> Self {
        self.error_lines = error_lines.filter(|lines| !lines.trim().is_empty());
        self
    }

    pub fn with_approval_command(mut self, command: Option<String>) -> Self {
        self.approval_command = command.filter(|command| !command.trim().is_empty());
        self.approval_command_cuts.clear();
        self
    }

    /// [`Self::with_approval_command`] for a command read off a panel, with the lines gxserver
    /// wrote into it.
    pub(crate) fn with_approval_command_text(
        mut self,
        command: Option<crate::session_chat_approval_cut::ApprovalCommandText>,
    ) -> Self {
        let command = command.filter(|command| !command.text.trim().is_empty());
        self.approval_command_cuts = command
            .as_ref()
            .map(|command| command.cuts.clone())
            .unwrap_or_default();
        self.approval_command = command.map(|command| command.text);
        self
    }

    /// Whether what the card shows as the command is not all of it as the agent asked: gxserver
    /// cut its middle, could not see its start, or saw more than one place it could start
    /// (`approval_command_cuts`), or a Claude panel's command is longer than the card carries.
    pub fn approval_text_was_cut(&self) -> bool {
        !self.approval_command_cuts.is_empty()
            || self.permission_request.as_ref().is_some_and(|request| {
                request.content_hidden_lines > 0 || request.content_cut_at.is_some()
            })
    }

    pub fn with_permission_request(
        mut self,
        request: Option<crate::session_chat_claude_permission::ClaudePermissionRequest>,
    ) -> Self {
        self.permission_request = request;
        self
    }

    /// The deadline `seconds` from now, when Claude's countdown showed one.
    pub fn with_auto_block_in(mut self, seconds: Option<u64>) -> Self {
        self.auto_block_at = seconds.map(|seconds| {
            (chrono::Utc::now() + chrono::Duration::seconds(seconds as i64))
                .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
        });
        self
    }

    pub fn with_other_agent(mut self) -> Self {
        self.offers_other_agent = true;
        self
    }

    pub fn with_actions(mut self, actions: Vec<SessionChatTerminalNoticeAction>) -> Self {
        self.actions = actions;
        self
    }

    pub fn with_choices(mut self, choices: Vec<SessionChatTerminalNoticeChoice>) -> Self {
        self.choices = choices;
        self
    }

    pub(crate) fn with_input_blocking(mut self, blocks_input: bool) -> Self {
        self.blocks_input = blocks_input;
        self
    }

    /// Binds the notice to the exact request its rows answer (`request_identity`).
    pub(crate) fn with_request_identity(mut self, identity: String) -> Self {
        self.request_identity = Some(identity);
        self
    }

    /// The identity of the exact request this notice's rows answer, when it was read with one.
    pub(crate) fn request_identity(&self) -> Option<&str> {
        self.request_identity.as_deref()
    }

    /// CDXC:SessionChat 2026-10-11 WHY: the chat cannot read these screens row by row (other agents' pickers and dialogs, and Codex's own screens its dialog reader does not know), so while one owns the input the chat passes keys through to the terminal and shows the screen region (`screenTail`) live; see the DECISION in session_chat_resume_picker.rs.
    /// OMP's tool approval is marked so too, which hides a hook card's Allow and Deny beside it in
    /// every chat core, but its keys are refused (`is_omp_tool_approval`).
    ///
    /// CDXC:SessionChat 2026-11-29 WHY: A Hermes approval read from its gateway (hermes_gateway.rs `enrich_notice`) is one the chat can read: it names its command and answers with its own buttons. Passed through, it drew only the terminal's keys over the screen, so neither the command nor Allow showed on the desktop, the web or the phone. A notice with an approval command and actions is a card of its own.
    pub fn passes_keys_through(&self) -> bool {
        self.dialog.is_none()
            && self.choices.is_empty()
            && self.conversation_lock.is_none()
            && !(self.approval_command.is_some() && !self.actions.is_empty())
            && matches!(
                self.kind.as_str(),
                SESSION_CHAT_NOTICE_CODEX_INPUT_BLOCKED
                    | SESSION_CHAT_NOTICE_CURSOR_INPUT_BLOCKED
                    | SESSION_CHAT_NOTICE_GROK_INPUT_BLOCKED
                    | SESSION_CHAT_NOTICE_HERMES_INPUT_BLOCKED
                    | SESSION_CHAT_NOTICE_OMP_INPUT_BLOCKED
                    | SESSION_CHAT_NOTICE_PI_INPUT_BLOCKED
                    | SESSION_CHAT_NOTICE_EMPRYO_INPUT_BLOCKED
            )
    }

    /// True when this notice offers rows the chat surface can answer itself.
    pub fn is_answerable(&self) -> bool {
        !self.choices.is_empty() || self.dialog.is_some()
    }

    /// A permission prompt the chat cannot answer: the screen does not show for sure what it asks
    /// (an ambiguous Antigravity panel), so its card has no rows and only Terminal view.
    pub fn is_answered_in_terminal(&self) -> bool {
        self.kind == SESSION_CHAT_NOTICE_PERMISSION_PROMPT && !self.is_answerable()
    }

    /// True when two detections say the SAME thing. `detectedAt` and the raw
    /// screen tail are ignored on purpose: a re-detect every probe must not
    /// emit a frame (and must not churn the long-poll fingerprint) while the
    /// screen keeps showing the same state.
    pub fn same_notice(&self, other: Option<&SessionChatTerminalNotice>) -> bool {
        other.is_some_and(|other| {
            self.kind == other.kind
                && self.severity == other.severity
                && self.title == other.title
                && self.detail == other.detail
                && self.details == other.details
                && self.error_lines == other.error_lines
                && self.approval_command == other.approval_command
                && self.approval_command_cuts == other.approval_command_cuts
                && self.permission_request == other.permission_request
                && self.plan == other.plan
                && self.source == other.source
                && self.blocks_input == other.blocks_input
                && self.passive_account_removed == other.passive_account_removed
                && self.removed_account_stays == other.removed_account_stays
                && self.actions == other.actions
                && self.dialog == other.dialog
                && self.conversation_lock == other.conversation_lock
                && self.auto_trust == other.auto_trust
                // The exact request, which the words can show alike for two requests
                // (CDXC:SessionChat 2026-11-26 in session_chat_omp_blocking.rs).
                && self.request_identity == other.request_identity
                && (!self.recorded || self.detected_at == other.detected_at)
                // Labels only: the highlight moves whenever the user arrows
                // around in the terminal, and re-minting `detectedAt` for that
                // would resurrect a card they just dismissed.
                && choice_labels(&self.choices) == choice_labels(&other.choices)
        })
    }

    /// The same publication: `same_notice` (the same classification), plus what a client needs a
    /// new frame for. A moved highlight on the screen a pass-through card shows is news though it
    /// is still the same instance; a permission prompt the detector gave a new `detectedAt` is a
    /// new request though it reads the same.
    pub fn same_frame(&self, other: Option<&SessionChatTerminalNotice>) -> bool {
        self.same_notice(other)
            && other.is_some_and(|other| {
                self.account_wait == other.account_wait
                    && self.quota_wait == other.quota_wait
                    && self.usage_warning == other.usage_warning
                    && self.checkbox == other.checkbox
                    && self.checkboxes == other.checkboxes
                    && self.checkboxes_detail == other.checkboxes_detail
                    && self.owns_dismiss == other.owns_dismiss
                    && self.offers_other_agent == other.offers_other_agent
                    && self.sign_in == other.sign_in
                    && self.same_permission_request(other)
            })
            && (!self.passes_keys_through()
                || other.is_some_and(|other| self.screen_tail == other.screen_tail))
    }

    /*
    CDXC:SessionStatus 2026-11-22 WHY:
    The detector gives a permission prompt a new `detectedAt` once a whole capture saw the previous
    one gone (session_chat_options/detector.rs), and the client closes an approval card by that key
    alone (`is_notice_dismissed` in packages/gx-chat-core/src/questions/notice_state.rs). Each
    observer compares against what it published itself, so when another read (the post-answer
    probe) saw the clear screen and the follower did not, the follower's next read of a
    same-looking request compared equal by its words, no frame went out, and the client kept the
    closed card's key: the next approval stayed hidden. Classification (`same_notice`, which
    decides whether a reading inherits the key) still ignores the key.
    */
    fn same_permission_request(&self, other: &SessionChatTerminalNotice) -> bool {
        !self.is_permission_request() || self.detected_at == other.detected_at
    }

    /// A permission prompt read off the screen: the agent's own (`permissionPrompt`), or OMP's
    /// approval that the chat leaves to the terminal because its dialog does not show what it asks
    /// (CDXC:SessionChat 2026-11-25 in session_chat_omp_blocking.rs), which is a request of its own
    /// in every rule a permission prompt has.
    pub fn is_permission_request(&self) -> bool {
        self.kind == SESSION_CHAT_NOTICE_PERMISSION_PROMPT || self.is_omp_tool_approval()
    }

    /// OMP's tool approval that the chat leaves to the terminal (`OMP_TOOL_APPROVAL_TITLE`), read
    /// off the screen or derived from a stored bash hook card answered in the terminal
    /// (`with_omp_hook_terminal_notice`).
    /// Its card passes no keys (CDXC:SessionChat 2026-11-26 above `answer_terminal_key` in
    /// session_chat_resume_picker.rs), though it is marked `passthrough` like the other screens
    /// whose keys the chat passes on.
    pub fn is_omp_tool_approval(&self) -> bool {
        self.kind == SESSION_CHAT_NOTICE_OMP_INPUT_BLOCKED
            && self.title == crate::session_chat_omp_blocking::OMP_TOOL_APPROVAL_TITLE
    }

    /*
    CDXC:AgentScreenDetection 2026-08-19:
    A notice is an INSTANCE, not a sample. The screen keeps saying the same
    thing for as long as the state lasts, so every probe re-classifies it — but
    the client keys its local dismissal on `kind` + `detectedAt`, and the state
    frames are emitted by two independent publishers (the follower's probe and
    the hook-driven prompt-state path). Minting a fresh timestamp per
    classification therefore both resurrected dismissed cards within seconds and
    made the two publishers flip-flop between timestamps for one unchanged
    state. Whenever a new classification says the same thing as the one it
    replaces, it inherits that instance's `detectedAt`; a genuinely new state
    gets its own.
    */
    pub fn carry_forward_detected_at(&mut self, previous: Option<&SessionChatTerminalNotice>) {
        if self.same_notice(previous) {
            if let Some(previous) = previous {
                self.detected_at = previous.detected_at.clone();
                // The countdown's deadline as first read: a later read of the same prompt lands a
                // second either way, and must not make the frame news.
                if self.auto_block_at.is_some() && previous.auto_block_at.is_some() {
                    self.auto_block_at = previous.auto_block_at.clone();
                }
            }
        }
    }

    /// CDXC:AgentScreenDetection 2026-09-05 DECISION:
    /// User: Claude and Codex quota and login-error banners, and Claude's generic error banner, must show clear errors without blocking a usable composer.
    /// Actual dialogs and exited agents still block; leave Claude's automatic-continue wait-screen policy unchanged.
    /// This extends the earlier Claude quota-warning decision; automatic delivery separately holds on unresolved quota, authentication, and agent-error evidence so it cannot consume queued prompts in failed attempts.
    pub fn blocks_input(&self) -> bool {
        self.blocks_input
    }

    /// A permission prompt that holds the agent's input and that Ghostex is not answering itself:
    /// an approval only the user can grant, the same test a coordinator thread's screen wait makes
    /// (`ThreadScreenWait::from_screen` in coordinators/state.rs). OMP's approval that the chat
    /// leaves to the terminal is one too.
    pub fn is_screen_approval(&self) -> bool {
        !self.auto_trust
            && ((self.kind == SESSION_CHAT_NOTICE_PERMISSION_PROMPT
                // A safety check stopped Claude in a terminal: the user asked for the red dot on
                // it too (CDXC:SessionChat 2026-12-24 DECISION in model_switch_question.rs).
                || self.kind == SESSION_CHAT_NOTICE_SESSION_PAUSED_PROMPT)
                && self.blocks_input
                || self.kind == SESSION_CHAT_NOTICE_OMP_INPUT_BLOCKED
                    && self.is_permission_request())
    }

    /// An approval on the screen, Codex's included, which reads as `codexInputBlocked` like every
    /// other Codex dialog: what the session's approval marker follows (session_approval.rs).
    pub fn shows_approval(&self) -> bool {
        self.is_screen_approval()
            || !self.auto_trust
                && self.blocks_input
                && self.kind == SESSION_CHAT_NOTICE_CODEX_INPUT_BLOCKED
                && (self.title == crate::session_chat_codex_blocking::CODEX_APPROVAL_TITLE
                    || crate::session_chat_codex_dialog::codex_approval_heading(&self.title)
                        .is_some())
    }

    /// The session's login can never answer again (its organization disabled Claude
    /// subscription access); only another account fixes it. See `accounts/disabled.rs`.
    pub fn account_disabled(&self) -> bool {
        self.kind == SESSION_CHAT_NOTICE_LOGIN_EXPIRED
            && self.detail.as_deref() == Some(CLAUDE_ACCOUNT_DISABLED_DETAIL)
    }

    /// Claude's usage-limit chooser ("What do you want to do?", "You've hit your limit" with its
    /// rows): a live prompt of the CLI now running, which a resumed transcript never repaints.
    pub fn usage_limit_chooser(&self) -> bool {
        self.kind == SESSION_CHAT_NOTICE_USAGE_LIMIT && self.is_answerable()
    }

    pub fn blocks_queued_delivery(&self) -> bool {
        if self.passive_account_removed {
            return false;
        }
        self.blocks_input()
            || matches!(
                self.kind.as_str(),
                SESSION_CHAT_NOTICE_USAGE_LIMIT
                    | SESSION_CHAT_NOTICE_LOGIN_EXPIRED
                    | SESSION_CHAT_NOTICE_AGENT_ERROR
                    | SESSION_CHAT_NOTICE_INPUT_REJECTED
            )
    }

    /// Stable identity for the long-poll fingerprint: kind plus the human text.
    /// Never includes `detectedAt` or the screen tail.
    pub fn identity(&self) -> String {
        let mut identity = format!(
            "{}\u{1f}{}\u{1f}{}",
            self.kind,
            self.title,
            self.dialog
                .as_ref()
                .map(|dialog| dialog.id.as_str())
                .unwrap_or_else(|| self.detail.as_deref().unwrap_or_default())
        );
        if let Some(details) = self.details.as_deref() {
            identity.push('\u{1f}');
            identity.push_str(details);
        }
        if let Some(lock) = &self.conversation_lock {
            identity.push('\u{1f}');
            identity.push_str(&json!(lock).to_string());
        }
        if self.passes_keys_through() {
            identity.push('\u{1f}');
            identity.push_str(self.screen_tail.as_deref().unwrap_or_default());
        }
        // Two prompts with the same rows and no warning differ only in what they ask.
        if let Some(request) = self.permission_request.as_ref() {
            identity.push('\u{1f}');
            identity.push_str(&request.to_value().to_string());
        }
        // Two OMP approvals whose words read alike differ in their exact request.
        if let Some(request) = self.request_identity.as_deref() {
            identity.push('\u{1f}');
            identity.push_str(request);
        }
        // The dialog id is the plain panel's hash, which a side answer read whole does not change.
        if let Some(side_question) = self
            .dialog
            .as_ref()
            .and_then(|dialog| dialog.side_question.as_ref())
        {
            identity.push('\u{1f}');
            identity.push_str(&crate::session_chat_claude_panel::side_answer_fingerprint(
                side_question,
            ));
        }
        identity
    }

    pub fn to_value(&self) -> Value {
        let mut map = Map::new();
        map.insert("kind".to_string(), json!(self.kind));
        if let Some(lock) = &self.conversation_lock {
            map.insert("conversationLock".to_string(), json!(lock));
        }
        map.insert("severity".to_string(), json!(self.severity.as_str()));
        if let Some(dialog) = self.dialog.as_ref() {
            map.insert("dialog".to_string(), json!(dialog));
        }
        map.insert("title".to_string(), json!(self.title));
        if let Some(detail) = self.detail.as_deref() {
            map.insert("detail".to_string(), json!(detail));
        }
        if let Some(details) = self.details.as_deref() {
            map.insert("details".to_string(), json!(details));
        }
        if let Some(screen_tail) = self.screen_tail.as_deref() {
            map.insert("screenTail".to_string(), json!(screen_tail));
        }
        if let Some(error_lines) = self.error_lines.as_deref() {
            map.insert("errorLines".to_string(), json!(error_lines));
        }
        if let Some(command) = self.approval_command.as_deref() {
            map.insert("approvalCommand".to_string(), json!(command));
            if !self.approval_command_cuts.is_empty() {
                map.insert(
                    "approvalCommandCuts".to_string(),
                    json!(self
                        .approval_command_cuts
                        .iter()
                        .map(|cut| json!({ "at": cut.at, "omittedChars": cut.omitted }))
                        .collect::<Vec<_>>()),
                );
            }
        }
        if let Some(request) = self.permission_request.as_ref() {
            map.insert("permissionRequest".to_string(), request.to_value());
        }
        if let Some(plan) = self.plan.as_deref() {
            map.insert("plan".to_string(), json!(plan));
        }
        if let Some(at) = self.auto_block_at.as_deref() {
            map.insert("autoBlockAt".to_string(), json!(at));
        }
        if self.passes_keys_through() {
            map.insert("passthrough".to_string(), json!(true));
        }
        map.insert("source".to_string(), json!(self.source.as_str()));
        map.insert("detectedAt".to_string(), json!(self.detected_at));
        if let Some(wait) = self.account_wait.as_ref() {
            map.insert("accountWait".to_string(), wait.clone());
        }
        if let Some(wait) = self.quota_wait.as_ref() {
            map.insert("quotaWait".to_string(), wait.clone());
        }
        if let Some(warning) = self.usage_warning.as_ref() {
            map.insert("usageWarning".to_string(), warning.clone());
        }
        if let Some(checkbox) = self.checkbox.as_ref() {
            map.insert("checkbox".to_string(), checkbox.clone());
        }
        if let Some(checkboxes) = self.checkboxes.as_ref() {
            map.insert("checkboxes".to_string(), checkboxes.clone());
        }
        if let Some(detail) = self.checkboxes_detail.as_ref() {
            map.insert("checkboxesDetail".to_string(), json!(detail));
        }
        if self.owns_dismiss {
            map.insert("ownsDismiss".to_string(), json!(true));
        }
        if self.offers_other_agent {
            map.insert("offersOtherAgent".to_string(), json!(true));
        }
        if let Some(prompt_id) = self.send_failure_prompt_id.as_deref() {
            map.insert("sendFailure".to_string(), json!({ "promptId": prompt_id }));
        }
        if let Some(sign_in) = self.sign_in.as_ref() {
            map.insert("signIn".to_string(), sign_in.clone());
        }
        if !self.choices.is_empty() {
            map.insert(
                "choices".to_string(),
                Value::Array(
                    self.choices
                        .iter()
                        .map(SessionChatTerminalNoticeChoice::to_value)
                        .collect(),
                ),
            );
        }
        if !self.actions.is_empty() {
            map.insert(
                "actions".to_string(),
                Value::Array(
                    self.actions
                        .iter()
                        .map(SessionChatTerminalNoticeAction::to_value)
                        .collect(),
                ),
            );
        }
        Value::Object(map)
    }
}

fn choice_labels(choices: &[SessionChatTerminalNoticeChoice]) -> Vec<&str> {
    choices.iter().map(|choice| choice.label.as_str()).collect()
}

/// Change test for a notice that can also disappear. Both absent ⇒ unchanged;
/// present→absent ⇒ changed, because clients treat an omitted field on a state
/// frame as "cleared".
pub fn same_session_chat_terminal_notice(
    current: Option<&SessionChatTerminalNotice>,
    published: Option<&SessionChatTerminalNotice>,
) -> bool {
    match current {
        Some(current) => current.same_frame(published),
        None => published.is_none(),
    }
}
