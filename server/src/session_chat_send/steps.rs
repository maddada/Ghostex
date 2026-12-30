use super::*;

/// Why an OMP approval guard (`GuardOmpApprovalRequest`, `GuardOmpApprovalRow`) typed nothing: the
/// dialog no longer showed the request the answer was for.
pub const OMP_APPROVAL_CHANGED: &str =
    "The prompt changed before your answer arrived. Answer the one showing now.";
/// Why an OMP approval guard typed nothing: the screen could not be read at the guard.
pub const OMP_APPROVAL_UNREAD: &str =
    "Ghostex couldn't read OMP's terminal. Answer it in the terminal.";
/// Why Sign in on a terminal sign-in card typed nothing: the sign-in menu was gone.
pub const TERMINAL_SIGN_IN_GONE: &str =
    "The sign-in menu changed before Sign in arrived. Look at the chat again.";
/// Why Sign in on a terminal sign-in card typed nothing: the screen could not be read.
pub const TERMINAL_SIGN_IN_UNREAD: &str =
    "Ghostex couldn't read the agent's terminal. Sign in from Terminal view.";
/// Why a key passed on to an OMP session's screen (`GuardOmpTerminalKey`) typed nothing: the
/// screen showed OMP's tool approval, which is answered in the terminal.
pub const OMP_APPROVAL_TAKES_NO_KEYS: &str =
    "OMP is waiting for tool approval. Answer it in the terminal.";

// ---------------------------------------------------------------------------
// Step builders (upstream chat spec §7.5)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SessionChatSendStep {
    RetryCodexConversation,
    /// Stop this job unless the terminal waits at its shell's prompt (zmx/shell_prompt.rs).
    GuardShellPrompt {
        asked: Instant,
    },
    DriveCodexAsyncQuestion(crate::session_chat_codex_async_answer::AsyncAnswer),
    /// Stop this interrupt job if Escape would open Codex's message-editing pager.
    GuardCodexInterrupt,
    /// Stop this interrupt job if its Escape would be Claude's double-tap rewind.
    GuardClaudeInterrupt,
    /// Stop the play button's Escape when the session took a submit or recorded a prompt after
    /// the click (session_chat_send/queued_prompt_escape.rs).
    GuardQueuedPromptEscape {
        requested_at: Instant,
        agent: Option<String>,
        transcript: Option<QueuedPromptTranscriptMark>,
    },
    /// After the play button's Escape cancels an Antigravity CLI turn, wait for Antigravity to
    /// move its queued message(s) into its input box and submit them with Return
    /// (session_chat_send/queued_prompt_escape.rs).
    SubmitAntigravityPoppedQueue,
    /// Wait for Cursor to show "ctrl+c to stop", and stop this interrupt job if it never does.
    GuardCursorInterrupt,
    /// Answer the "Tell the agent what to do instead" box Cursor opens after an approval's Skip
    /// with `CURSOR_SKIP_REASON`, once it shows (`cursor_decision_skips_outright`).
    SkipCursorInsteadBox,
    /// Stop this interrupt job unless Hermes shows a running turn and an empty input line
    /// (session_chat_hermes_interrupt.rs).
    GuardHermesInterrupt,
    /// Stop this interrupt job unless Copilot shows a running turn (session_chat_copilot_interrupt.rs).
    GuardCopilotInterrupt,
    /// Stop this interrupt job unless Grok shows a running turn (session_chat_grok_interrupt.rs).
    GuardGrokInterrupt,
    /// Recheck the transcript pager and cross-client visibility at the front of the queue.
    CloseUnwatchedCodexTranscriptPager,
    /// Scroll Claude's `/btw` panel end to end and keep its whole answer (session_chat_claude_panel.rs).
    ReadClaudeSideAnswer,
    StopLocalCommandOutput,
    /// Baseline the screen so the command's own output can be read back off it.
    /// `durable_id` is set for a slash command the user sent from chat, which is
    /// archived in `session_chat_local_command.rs`.
    BeginLocalCommandOutput {
        agent: Option<String>,
        command: String,
        durable_id: Option<String>,
    },
    FinishLocalCommandOutput,
    /// Revalidate after reaching the front of the send queue, before any dialog input.
    VerifyTerminalDialog {
        agent: String,
        id: String,
    },
    /// Revalidate that the agent still shows the list or screen the chat is sending keys to
    /// (session_chat_resume_picker.rs). Unlike a dialog, any repaint is fine: every key repaints it.
    VerifyTerminalPicker {
        agent: String,
    },
    /// Read the screen again before the next keys of an answer to Antigravity's ask_question are
    /// written, and stop the job unless its question panel is up at the question they are for,
    /// with no permission panel on screen (`antigravity_question_key_refusal`).
    VerifyAntigravityQuestion(crate::session_chat_send::AntigravityQuestionCheck),
    /// A pick of a row on the chat's card for Antigravity's permission panel: read the screen and
    /// type the row's digit only while the panel is still the one the pick was made on
    /// (`antigravity_row_answer_key`); otherwise stop the job and type nothing.
    GuardAntigravityApprovalRow(crate::session_chat_antigravity_permission::AntigravityRowPick),
    /// The key that answers an approval: read the screen and type it only into the prompt it
    /// was picked for (approval_prompt_guard.rs); otherwise stop the job and type nothing.
    GuardApprovalKey(Box<crate::session_chat_send::ApprovalKey>),
    /// Answer a chat card for OMP's tool approval at the front of the send queue: read the screen
    /// and type the Approve row's keys (`allow`) or Escape only while the dialog shows exactly the
    /// card's request (`omp_card_answer_key`), the keys read from that same screen; otherwise stop
    /// the job and type nothing (`OMP_APPROVAL_CHANGED`, or `OMP_APPROVAL_UNREAD` when the screen
    /// could not be read). The request can change between the card's check and this step: another
    /// client or the terminal answered it, and OMP showed the next call's dialog.
    GuardOmpApprovalRequest {
        tool: String,
        summary: String,
        allow: bool,
    },
    /// The same guard for a pick of one of OMP's own rows on the chat's screen card: type the
    /// row's keys, read from the screen at this step, only while the dialog is still the one the
    /// pick was made on (`omp_row_answer_key`); otherwise stop the job and type nothing.
    GuardOmpApprovalRow(crate::session_chat_omp_blocking::OmpRowPick),
    /// A key the chat passes on to an OMP session's screen (`terminalKey`): read the screen and
    /// type it only while that screen takes passed-on keys (`screen_takes_picker_keys`) and shows
    /// no tool approval (`omp_shows_tool_approval`), typed draft included; otherwise stop the job
    /// and type nothing (`OMP_APPROVAL_TAKES_NO_KEYS` for an approval). An approval can come up
    /// between the key's admission and this step.
    GuardOmpTerminalKey(String),
    /// Sign in on a terminal chat's sign-in card: read the screen and write Enter only while it
    /// still ends on the agent's sign-in menu with its first row selected
    /// (`terminal_sign_in_menu_showing`); otherwise stop the job and type nothing.
    GuardTerminalSignIn {
        agent: String,
    },
    /// Move any existing agent-TUI composer draft into Saved Prompts before
    /// chat takes ownership of the input line. The prompt-editor handshake
    /// answers only after the CLI has durably stashed and cleared that draft.
    PreserveTerminalDraft {
        state_dir: PathBuf,
        prompt_editor_input: String,
        /// A view transfer may replace its own copy, but must keep newer terminal typing.
        replacement: Option<String>,
        /// The agent whose input box is read off the screen first: when it reads empty there is
        /// nothing to save, and the prompt-editor handshake is skipped. `None` always runs it.
        skip_when_empty: Option<String>,
    },
    /// One `zmx send` stdin burst.
    Write(String),
    /// One `zmx send` stdin burst logged under its OWN diagnostic-input source
    /// instead of the job's. Out-of-band writers (the title jobs) fold a whole
    /// sequence — draft kill → command text → settle → Enter → draft restore —
    /// into a SINGLE job so no other job can land between its writes, and this
    /// keeps every one of those writes attributed the way its own dispatch used
    /// to attribute it (`auto-title-command`, `manual-title-submit`, …).
    WriteFrom {
        source: String,
        payload: String,
    },
    /// One write made only when a fresh read of the screen passes `guard` (guarded_write.rs): a
    /// chat message's text and its Return, so neither lands in a prompt that appeared under it.
    GuardedWrite {
        agent: Option<String>,
        guard: InputGuard,
        payload: String,
    },
    /// Writes nothing. A job that carries it is run again, `tries_left` more times, once a prompt
    /// that refused one of its guarded writes has closed (guarded_write.rs).
    RetryAfterPrompt {
        tries_left: u8,
    },
    SleepMs(u64),
    /// See CDXC:SessionChat in session_chat_codex_question_align.rs.
    AlignCodexQuestion {
        question: usize,
        row: Option<usize>,
    },
    /// See CDXC:SessionChat in session_chat_question_row_align.rs.
    AlignQuestionRow(crate::session_chat_question_row_align::QuestionRowTarget),
    /// See CDXC:SessionChat in session_chat_claude_question_prep.rs.
    PrepareClaudeQuestion(crate::session_chat_claude_question_prep::ClaudeQuestionPrep),
    /// Close these questions' Claude selector with Escape, or stop the job when it stays open
    /// (`cancel_claude_question` in session_chat_claude_question_answer.rs).
    CancelClaudeQuestion(Vec<crate::session_chat::SessionChatQuestion>),
    /// Make Empryo's window show this session's own tab, or stop the job (session_chat_empryo_tabs.rs).
    SelectEmpryoTab {
        wait_ms: u64,
    },
    /// Read the text in the agent's input box (Empryo, ZCode), without touching it, into the job's
    /// draft sink.
    ReadInputBoxDraft {
        agent: String,
    },
    /// Bring Claude Code's queued messages back into its empty input box with Up, read them off
    /// the transcript into the job's draft sink, and empty the box again (claude_queue_pull.rs).
    PullClaudeQueue {
        transcript: PathBuf,
    },
    /// Delete the queued message `text` from Grok Build's queue panel, answering it in the job's
    /// draft sink when it was there (grok_queue_pull.rs).
    PullGrokQueue {
        text: String,
    },
    /// Stop the job when Empryo's input box holds text other than `replacement`.
    GuardEmpryoDraft {
        replacement: String,
    },
    /// Read the agent's input box after the submit key; see session_chat_send_submit.rs.
    VerifySubmitted {
        agent: String,
        text: String,
        /// The submit key the send wrote, pressed again when the box still holds the message.
        submit: String,
    },
    /// Close a positively identified Claude Code panel whose Escape is safe (Settings, or
    /// an offer listed in session_chat_claude_popups.rs), or Codex's side conversation with
    /// Ctrl+C, then require its real composer to appear before any later input-line write can run.
    DismissClaudePanel {
        agent: Option<String>,
        timeout_ms: u64,
    },
    /// Close Claude Code's self-drafted feedback card with Escape, one press per capture that
    /// still shows it (session_chat_claude_feedback_card.rs).
    DismissClaudeFeedbackCard,
    /*
    CDXC:SessionChat 2026-08-26:
    Hold the sequence until the agent CLI's input box is on screen. This runs
    BEFORE the clear burst, which is the whole point: the burst is Ctrl+U/Ctrl+K
    keystrokes, and a CLI showing a trust dialog or an auth menu answers those
    with whatever those keys mean to IT. Nothing is written until the composer
    is proved, and a proof that never arrives aborts the sequence, so no Enter
    can follow.

    Fail-open on `Unknown` is deliberate and matches VerifyPasteLanded: an
    unreadable screen, or an agent with no measured signature, must never be
    what stops a message.
    */
    WaitForComposer {
        agent: Option<String>,
        settle_ms: u64,
        timeout_ms: u64,
    },
    StopClaudeBackground {
        background: crate::accounts::claude_background::BackgroundSession,
        home_dir: PathBuf,
    },
    InterruptAgentForAccountSwitch {
        home_dir: PathBuf,
        timeout_ms: u64,
    },
    /// Type a start command at the shell prompt, submit it, and make sure it ran
    /// (session_chat_send/launch_command.rs).
    RunShellCommand {
        command: String,
        home_dir: PathBuf,
        timeout_ms: u64,
    },
    /// Keep the restart sequence exclusive until the selected login is running and ready.
    WaitForAccountReady {
        agent: String,
        expected_identity: Option<String>,
        home_dir: PathBuf,
        previous_process_id: Option<i64>,
        timeout_ms: u64,
        /// The session's folders are remembered as trusted, so the folder trust prompt the new
        /// login asks is accepted while waiting (accounts/restart_verification.rs).
        accept_remembered_trust: bool,
    },
    ClearComposer {
        agent: String,
    },
    /// CDXC:SessionFork 2026-09-24 WHY:
    /// A startup rename can wait behind a prompt or manual rename in the input queue. Recheck persisted ownership before pasting and submitting. A failed send can leave its exact rename staged, so that retry completes only the owned command's Enter without clearing or repasting; different input remains untouched.
    GuardForkRename {
        agent: String,
        title: String,
        state_db_file: PathBuf,
        server_id: String,
        first_user_message: Option<String>,
        rename_requested_at: Option<String>,
        expected_composer: Option<String>,
    },
    /// Hold the sequence until the session's screen proves `text` reached the
    /// agent's composer (CDXC:Clipboard). Settles `settle_ms`,
    /// then polls captures until the deadline `timeout_ms` sets. Failing this
    /// step aborts the sequence, so the Enter that follows it can never
    /// submit a composer the body never reached.
    VerifyPasteLanded {
        text: String,
        settle_ms: u64,
        timeout_ms: u64,
    },
    /// After the clear-and-retype attempt's paste check: clear the input box and type the
    /// message once when the first, late paste landed as well (session_chat_send/single_paste.rs).
    KeepSinglePaste {
        agent: String,
        text: String,
    },
    /// Lets this job's verified clear, paste check and submit check keep waiting while the agent
    /// is in the middle of a turn (session_chat_send/busy_input_wait.rs). Writes nothing.
    WaitOutBusyAgent(AgentMidTurnProbe),
    /// The message this job sends, so a Claude input box that already holds it is submitted
    /// instead of cleared and typed again (session_chat_send/message_in_box.rs). First in the job,
    /// before its `ClearComposer`.
    OutgoingMessage(Box<OutgoingMessage>),
    /// Submit the `OutgoingMessage` already in the input box, and type nothing.
    SubmitMessageInBox,
    /*
    CDXC:SessionChat 2026-09-02:
    Hand the input line to the agent rewind driver for its whole terminal
    dialog. The driver is adaptive (it reads the screen and decides the next
    keystroke from what it sees), so it cannot be expressed as a fixed step
    list, but it MUST still own the pty the way a fixed list does: a queued
    prompt landing between two Up presses would be typed into the dialog. So it
    runs as one step of one job here, and reports through the job registry in
    session_chat_rewind.rs rather than through this enum, which stays plain
    data.
    */
    DriveSessionChatRewind {
        job_id: u64,
    },
    /// Hand the input line to the Codex model picker driver
    /// (session_chat_codex_picker.rs) for the whole `/model` flow, for the same
    /// reasons DriveSessionChatRewind lists: adaptive, and it must own the pty.
    DriveCodexModelPicker {
        job_id: u64,
    },
    DriveClaudeModelPicker {
        job_id: u64,
    },
    DriveProviderModelPicker {
        job_id: u64,
    },
}

impl SessionChatSendStep {
    /// The bytes this step writes as they are, guarded or not.
    pub fn written_payload(&self) -> Option<&str> {
        match self {
            Self::Write(payload)
            | Self::WriteFrom { payload, .. }
            | Self::GuardedWrite { payload, .. } => Some(payload),
            _ => None,
        }
    }
}

/// The screen-watch window for a payload: a floor that covers small pastes,
/// plus time proportional to the byte count, capped so a wedged TUI cannot
/// hold the per-session queue.
pub fn session_chat_verify_timeout_ms(text_bytes: usize) -> u64 {
    // ConPTY delivers console input records incrementally: a measured 3.3KB
    // Codex paste stayed blank for 3.8s before its chip appeared. Keep polling
    // for positive evidence, with a Windows ingestion budget of 2ms per byte.
    let ingestion_ms = if cfg!(windows) {
        (text_bytes as u64).saturating_mul(2)
    } else {
        text_bytes as u64 / SESSION_CHAT_VERIFY_BYTES_PER_MS
    };
    let scaled = SESSION_CHAT_VERIFY_SETTLE_MS.saturating_add(ingestion_ms);
    scaled
        .max(SESSION_CHAT_VERIFY_MIN_TIMEOUT_MS)
        .min(SESSION_CHAT_VERIFY_MAX_TIMEOUT_MS)
}

/*
The clear discipline EVERY server-side writer of the agent composer shares:
the measured burst (the 2N-1 law, sized for the text about to be written) as
its OWN write, followed by the settle that keeps it out of the next write's
stdin chunk. Chunk separation is not cosmetic — a burst that coalesces with
the following frame is inserted as literal text (see
SESSION_CHAT_CLEAR_INPUT_SETTLE_MS above) — so the pair is built here once
rather than restated by each writer. `source` attributes the burst to an
out-of-band writer's own diagnostic-input source (the title jobs); `None`
leaves it on the job's.
*/
pub fn build_agent_tui_clear_input_steps(
    source: Option<&str>,
    text: &str,
) -> Vec<SessionChatSendStep> {
    let payload = build_agent_tui_clear_input_for_text(text);
    vec![
        match source {
            Some(source) => SessionChatSendStep::WriteFrom {
                source: source.to_string(),
                payload,
            },
            None => SessionChatSendStep::Write(payload),
        },
        SessionChatSendStep::SleepMs(SESSION_CHAT_CLEAR_INPUT_SETTLE_MS),
    ]
}

pub fn build_session_chat_clear_input_steps(
    agent: Option<&str>,
    text: &str,
) -> Vec<SessionChatSendStep> {
    if let Some(agent) = crate::agents::identity::normalize_agent_id(agent)
        .filter(|agent| input_replace::supports_verified_composer_clear(agent))
    {
        vec![SessionChatSendStep::ClearComposer { agent }]
    } else {
        guard_clear_burst(agent, build_agent_tui_clear_input_steps(None, text))
    }
}

/// The clear burst's write as a guarded write for an agent (GitHub #555 review: its Ctrl+U and
/// Ctrl+K went into an approval that was up); a shell keeps its plain write.
pub(crate) fn guard_clear_burst(
    agent: Option<&str>,
    steps: Vec<SessionChatSendStep>,
) -> Vec<SessionChatSendStep> {
    let Some(agent) = agent else {
        return steps;
    };
    steps
        .into_iter()
        .map(|step| match step {
            SessionChatSendStep::Write(payload)
            | SessionChatSendStep::WriteFrom { payload, .. } => SessionChatSendStep::GuardedWrite {
                agent: Some(agent.to_string()),
                guard: InputGuard::InputBox,
                payload,
            },
            step => step,
        })
        .collect()
}

/// composer wait → verified agent-specific clear → image pastes back-to-back →
/// (300ms settle when text follows images) → paste body → screen-verified wait
/// → SEPARATE Enter. Every paste and the Enter are guarded writes (guarded_write.rs).
pub fn build_session_chat_message_steps(
    agent: Option<&str>,
    text: &str,
    image_paths: &[String],
    dismiss_claude_panel: bool,
) -> Vec<SessionChatSendStep> {
    message_steps(agent, text, image_paths, dismiss_claude_panel, false)
}

/// CDXC:Drafts 2026-12-21 WHY:
/// Grok receives a helper's report through the same terminal as the user's keystrokes. The usual clear sent Ctrl+C over an unsent line (#1997). Leave that line alone and check again at the paste and Return, including on queue retries.
pub(crate) fn grok_report_steps(text: &str) -> Vec<SessionChatSendStep> {
    message_steps(Some("grok"), text, &[], false, true)
}

fn message_steps(
    agent: Option<&str>,
    text: &str,
    image_paths: &[String],
    dismiss_claude_panel: bool,
    preserve_input: bool,
) -> Vec<SessionChatSendStep> {
    let empryo = crate::agents::identity::normalize_agent_id(agent).as_deref() == Some("empryo");
    let mut steps = Vec::new();
    if dismiss_claude_panel {
        steps.push(SessionChatSendStep::DismissClaudePanel {
            agent: agent.map(str::to_string),
            timeout_ms: SESSION_CHAT_COMPOSER_WAIT_TIMEOUT_MS,
        });
    }
    steps.push(SessionChatSendStep::WaitForComposer {
        agent: agent.map(str::to_string),
        settle_ms: SESSION_CHAT_COMPOSER_WAIT_SETTLE_MS,
        timeout_ms: SESSION_CHAT_COMPOSER_WAIT_TIMEOUT_MS,
    });
    if empryo {
        steps.push(SessionChatSendStep::SelectEmpryoTab {
            wait_ms: crate::session_chat_empryo_tabs::EMPRYO_SEND_TAB_WAIT_MS,
        });
    }
    if !preserve_input {
        steps.extend(build_session_chat_clear_input_steps(agent, text));
    }
    let guarded = |guard: InputGuard, payload: String| SessionChatSendStep::GuardedWrite {
        agent: agent.map(str::to_string),
        guard,
        payload,
    };
    for path in image_paths {
        steps.push(guarded(
            InputGuard::InputBox,
            build_session_chat_image_paste_bytes(path),
        ));
    }
    if !text.trim().is_empty() {
        if !image_paths.is_empty() {
            steps.push(SessionChatSendStep::SleepMs(
                SESSION_CHAT_IMAGE_ATTACHMENT_SETTLE_MS,
            ));
        }
        steps.push(guarded(
            if preserve_input {
                InputGuard::Empty
            } else {
                InputGuard::InputBox
            },
            if empryo {
                build_empryo_input_bytes(text)
            } else {
                build_session_chat_paste_bytes(text)
            },
        ));
    }
    let mut verify = session_chat_verify_step(text);
    if crate::session_chat_options::is_session_chat_option_command_text(agent, text) {
        // Short option commands can be checked immediately; Enter still requires visible paste evidence.
        if let Some(SessionChatSendStep::VerifyPasteLanded { settle_ms, .. }) = &mut verify {
            *settle_ms = 0;
        }
    }
    steps.push(
        verify
            // Nothing on screen could confirm this payload, so the Enter keeps
            // the original blind settle. That is only an images-only send,
            // whose payload is one short path — the size that never lost a
            // message.
            .unwrap_or(SessionChatSendStep::SleepMs(SESSION_CHAT_SUBMIT_DELAY_MS)),
    );
    /*
    CDXC:SessionChat 2026-10-07 WHY:
    Every Empryo message is submitted with Alt+Q and every slash command with Enter (the Empryo build coordinator's call; Sven delegated it to the cleanest Empryo experience). This supersedes 2026-10-06's "Enter when idle, Alt+Q when busy": Empryo 3.9.1-beta no longer marks a running turn on its prompt glyph, and its own submit sends an Alt+Q message at once while idle, queues it as its own turn while one runs (Enter would steer that turn), and skips the "Enter again" gate of a repo map still building; slash commands run directly either way, and Enter keeps them clear of the queue. Multi-line text is typed with Shift+Enter between lines rather than pasted (CDXC:SessionChat 2026-10-06 in input_bytes.rs).
    */
    // Empryo's own slash check: a trimmed `/` start runs as a command with either key.
    let submit = if empryo && !text.trim().starts_with('/') {
        SESSION_CHAT_EMPRYO_SUBMIT
    } else {
        SESSION_CHAT_SUBMIT
    };
    steps.push(guarded(
        if text.trim().is_empty() {
            InputGuard::InputBox
        } else if preserve_input {
            InputGuard::HoldsOnly(text.to_string())
        } else {
            InputGuard::Holds(text.to_string())
        },
        submit.to_string(),
    ));
    if let Some(agent) = crate::agents::identity::normalize_agent_id(agent)
        .filter(|agent| crate::session_chat_send_submit::verifies_submission(agent))
        .filter(|_| !text.trim().is_empty())
    {
        steps.push(SessionChatSendStep::VerifySubmitted {
            agent,
            text: text.to_string(),
            submit: submit.to_string(),
        });
    }
    steps
}

// ---------------------------------------------------------------------------
// Paste verification (CDXC:Clipboard)
// ---------------------------------------------------------------------------

/// Longest needle taken from one line of the message. Long enough that a hit
/// is evidence, short enough to survive a composer that re-wraps and truncates.
const SESSION_CHAT_VERIFY_NEEDLE_CHARS: usize = 40;

/// Everything a composer is free to change about text it was handed: the frame
/// it draws around the input line, its continuation indent, and the row breaks
/// it inserts — which land mid-word for long tokens. Dropping whitespace and
/// box drawing from BOTH sides is what makes a needle survive re-wrapping.
///
/// The comparison is deliberately lossy in the safe direction: a false match
/// only degrades this step to the old blind-Enter behaviour, while a false
/// miss would abort a message the agent did receive.
pub(crate) fn normalize_session_chat_screen_text(text: &str) -> String {
    text.chars()
        .filter(|character| {
            !character.is_whitespace()
                && !matches!(character, '\u{2500}'..='\u{259f}')
                && !character.is_control()
        })
        .collect()
}

/// The form a needle and the screen text it is looked for in are both compared in: letters and
/// digits only.
///
/// CDXC:SessionChat 2026-11-26 WHY:
/// GitHub #711: on Windows a Terminal-based chat's em dashes, arrows and curly quotes reach the
/// agent's input box changed (a plain "-", "?", straight quotes), so a message with one in its
/// first 40 characters never matched its needle: the send said "The terminal did not accept the
/// pasted message", typed it again, restarted the agent, and gave up, although the box held it.
/// Punctuation and symbols say no more about which message is on screen than spaces do; this is the
/// rule the chat and the delivery check match a sent message by (gx-chat-core
/// `session/text.rs` `comparable_letters`). A message with no letter or digit at all has no
/// needle, so its paste is not checked, like an images-only send. Every needle comparison folds the
/// screen through here; checks that the box holds the message and nothing else keep their exact
/// comparison, so a clear never takes someone's typing for the message.
pub(crate) fn session_chat_needle_text(text: &str) -> String {
    ghostex_gx_chat_core::session::text::comparable_letters(text)
}

/// Fragments of the message to look for on screen, in `session_chat_needle_text` form. Both ends
/// are sampled because a long composer shows only part of what it holds — the head while it is
/// still being filled, the tail once it scrolled.
pub(crate) fn session_chat_paste_needles(text: &str) -> Vec<String> {
    let mut needles: Vec<String> = Vec::new();
    let lines: Vec<&str> = text
        .split(['\r', '\n'])
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    for line in [lines.first(), lines.last()].into_iter().flatten() {
        let normalized: String = session_chat_needle_text(line)
            .chars()
            .take(SESSION_CHAT_VERIFY_NEEDLE_CHARS)
            .collect();
        if !normalized.is_empty() && !needles.contains(&normalized) {
            needles.push(normalized);
        }
    }
    needles
}

/// The last characters of the message, in `session_chat_needle_text` form: what an input box that
/// scrolled down to its cursor still shows after its start went above the box's top row.
pub(crate) fn session_chat_paste_tail_needle(text: &str) -> Option<String> {
    let normalized: Vec<char> = session_chat_needle_text(text).chars().collect();
    let start = normalized
        .len()
        .saturating_sub(SESSION_CHAT_VERIFY_NEEDLE_CHARS);
    let tail: String = normalized[start..].iter().collect();
    (!tail.is_empty()).then_some(tail)
}

/// CDXC:SessionChat 2026-11-16 WHY:
/// GitHub #643: a single-line message that wraps to more rows than Claude Code's input box shows
/// (758 CJK characters at 24 x 200: eight rows in a box of six) was pasted whole, but the box
/// showed only its last six rows, so the needles (each line's first 40 characters) were never on
/// screen and every paste counted as failed: retyped, the idle agent restarted, then "Still not
/// sent". The box's height follows the terminal's (3 rows at 16, 4 at 20, 6 at 24 in Claude Code
/// 2.1.325; the 8-row message fit whole from 30), so a fixed size cannot be assumed. A paste counts
/// as shown when every character the box shows is the end of the message, at least a needle long,
/// and the rows the box shows cannot hold the whole message. A paste that lost its end or arrived
/// garbled in what the box shows still fails, and a box short enough to show the whole message
/// still has to.
///
/// `box_text` is an input box's rows, one line each (`session_chat_input_box_text`).
pub(crate) fn input_box_shows_scrolled_message(box_text: &str, text: &str) -> bool {
    use unicode_width::UnicodeWidthStr;
    // Compared as the needles are (`session_chat_needle_text`, #711).
    let shown = session_chat_needle_text(box_text);
    let message = session_chat_needle_text(text);
    if shown.chars().count() < SESSION_CHAT_VERIFY_NEEDLE_CHARS
        || shown.len() >= message.len()
        || !message.ends_with(&shown)
    {
        return false;
    }
    let rows = box_text.lines().count();
    let row_width = box_text
        .lines()
        .map(|row| row.trim().width())
        .max()
        .unwrap_or(0);
    if rows == 0 || row_width == 0 {
        return false;
    }
    // The fewest rows the message needs at that width; word wrapping only adds rows.
    let needed: usize = text
        .lines()
        .map(|line| line.trim_end().width().div_ceil(row_width).max(1))
        .sum();
    needed > rows
}

/// The verify step for a message body, or `None` when no capture could ever
/// recognise this payload: an images-only send (the composer renders an
/// attachment chip, never the pasted path) or a body with no characters that
/// survive normalization.
pub(super) fn session_chat_verify_step(text: &str) -> Option<SessionChatSendStep> {
    if text.trim().is_empty() || session_chat_paste_needles(text).is_empty() {
        return None;
    }
    Some(SessionChatSendStep::VerifyPasteLanded {
        text: text.to_string(),
        settle_ms: SESSION_CHAT_VERIFY_SETTLE_MS,
        timeout_ms: session_chat_verify_timeout_ms(text.len()),
    })
}

/// What a capture said about the pasted body.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SessionChatPasteVerification {
    /// The body (or its collapsed placeholder) is on screen.
    Landed,
    /// The screen was readable for the whole window and never showed it.
    Absent,
    /// Every capture failed or was truncated: the screen proves nothing.
    Unreadable,
    /// The send was superseded or cancelled while waiting.
    Cancelled,
}

/*
Raw key injection: one write, verbatim. No clear burst (there is no input line
to own), no bracketed paste (the bytes ARE keystrokes — framing them would
make the TUI read them as text) and no trailing Enter (the key IS the
submission). Unknown names return None so the handler can reject them instead
of writing something arbitrary.
*/
/// CDXC:SessionChat 2026-09-28 WHY:
/// The Escape that ends a running turn, shared by Stop (`interruptSessionChat`) and the queued prompt's play button (`sendKey` `escape`), with the agent's guard in front: Claude's drops a second Escape inside its rewind window, and Codex's first clears a selection, a search or a scrolled-up view in its fullscreen transcript, each of which takes one Escape before the turn does. The play button wrote a bare Escape, so while the user had scrolled Codex's view it only returned to the bottom and the queued prompt kept waiting.
pub(crate) fn session_chat_interrupt_escape_steps(agent: Option<&str>) -> Vec<SessionChatSendStep> {
    let mut steps = Vec::new();
    match agent {
        Some("codex") => steps.push(SessionChatSendStep::GuardCodexInterrupt),
        Some("claude") => steps.push(SessionChatSendStep::GuardClaudeInterrupt),
        // CDXC:SessionChat 2026-10-07 WHY: Cursor CLI stops a running turn on Ctrl+C ("ctrl+c to stop") and ignores Escape while it works, so chat Stop answered "interrupted" while the turn kept running. Ctrl+C stops the turn only once Cursor shows it is processing (about 5 s after a send on Windows); before that it only arms "Press Ctrl+C again to exit", so the guard waits for that state and sends nothing if it never comes.
        Some("cursor" | "cursor-agent") => {
            steps.push(SessionChatSendStep::GuardCursorInterrupt);
            steps.push(SessionChatSendStep::Write("\u{3}".to_string()));
            return steps;
        }
        // Copilot's Escape only backgrounds a running shell (session_chat_copilot_interrupt.rs).
        Some("copilot") => {
            steps.push(SessionChatSendStep::GuardCopilotInterrupt);
            steps.push(SessionChatSendStep::Write("\u{3}".to_string()));
            return steps;
        }
        // Grok cancels a turn on Ctrl+C and ignores Escape (session_chat_grok_interrupt.rs).
        Some("grok") => {
            steps.push(SessionChatSendStep::GuardGrokInterrupt);
            steps.push(SessionChatSendStep::Write("\u{3}".to_string()));
            return steps;
        }
        // Hermes cancels a turn on Ctrl+C, never on Escape (session_chat_hermes_interrupt.rs).
        Some("hermes") => {
            steps.push(SessionChatSendStep::GuardHermesInterrupt);
            steps.push(SessionChatSendStep::Write("\u{3}".to_string()));
            return steps;
        }
        _ => {}
    }
    steps.push(SessionChatSendStep::Write(
        SESSION_CHAT_INTERRUPT.to_string(),
    ));
    steps
}

pub fn build_session_chat_key_steps(key: &str) -> Option<Vec<SessionChatSendStep>> {
    if key == "enter" {
        return Some(vec![
            SessionChatSendStep::SleepMs(250),
            SessionChatSendStep::Write("\r".to_string()),
        ]);
    }
    let payload = match key {
        // The chat's play button on a prompt the agent queued: one Escape ends the running turn so the agent takes it now.
        "escape" => SESSION_CHAT_INTERRUPT,
        "shift-tab" => SESSION_CHAT_SHIFT_TAB,
        "shift-up" => SESSION_CHAT_SHIFT_UP,
        "shift-down" => SESSION_CHAT_SHIFT_DOWN,
        _ => return None,
    };
    Some(vec![SessionChatSendStep::Write(payload.to_string())])
}

/*
CDXC:SessionChat 2026-08-22:
Answering an on-screen picker (Claude Code's resume-usage chooser today): type
the chosen row's NUMBER, and nothing else.

This used to walk the highlight with arrow keys and confirm with Enter, which
always answered row 1. Measured on a zmx pty: `ESC [ B` written into that picker
does not move the highlight at all, so every walk was a no-op and the trailing
Enter committed whatever was already highlighted. The digit both selects and
commits — no Enter, no settle, nothing to pace. Same behaviour, same fix, and
same reason as Claude's AskUserQuestion selector above.

One verbatim write: no clear burst and no bracketed paste, because this is a
keystroke for a dialog that owns the input line, not text for a composer.

CDXC:AgentScreenDetection 2026-09-04 DECISION:
The permission prompt is the one picker whose keys are an arrow walk plus
Enter instead of a digit (user: "Enter for Yes and down arrow then Enter for
No"); `SessionChatTerminalPicker::answer_key` derives the walk from the
highlight in the answer-time capture, and this still writes it verbatim.
*/
pub fn build_terminal_picker_answer_steps(answer_key: &str) -> Vec<SessionChatSendStep> {
    vec![SessionChatSendStep::Write(answer_key.to_string())]
}

/// Keystroke groups written 1000ms apart; raw groups go verbatim, text groups
/// through the paste sanitizer.
pub fn build_ask_answer_steps(groups: &[AskAnswerKeyGroup]) -> Vec<SessionChatSendStep> {
    let mut steps = Vec::new();
    for (index, group) in groups.iter().enumerate() {
        // An alignment step returns only once the screen shows the row it
        // wanted, so the key after it needs no settle time of its own.
        let after_alignment = index > 0
            && matches!(
                groups[index - 1],
                AskAnswerKeyGroup::AlignCodexQuestion { .. }
                    | AskAnswerKeyGroup::AlignQuestionRow(_)
                    | AskAnswerKeyGroup::PrepareClaudeQuestion(_)
            );
        if index > 0 && !after_alignment {
            steps.push(SessionChatSendStep::SleepMs(SESSION_CHAT_QUESTION_STEP_MS));
        }
        steps.push(match group {
            AskAnswerKeyGroup::Raw(raw) => SessionChatSendStep::Write(raw.clone()),
            AskAnswerKeyGroup::Text(text) => {
                SessionChatSendStep::Write(build_session_chat_paste_bytes(text))
            }
            AskAnswerKeyGroup::AlignCodexQuestion { question, row } => {
                SessionChatSendStep::AlignCodexQuestion {
                    question: *question,
                    row: *row,
                }
            }
            AskAnswerKeyGroup::AlignQuestionRow(target) => {
                SessionChatSendStep::AlignQuestionRow(target.clone())
            }
            AskAnswerKeyGroup::PrepareClaudeQuestion(prep) => {
                SessionChatSendStep::PrepareClaudeQuestion(prep.clone())
            }
        });
    }
    steps
}
