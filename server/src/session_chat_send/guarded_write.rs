//! The writes of a chat message's text and Return, each made only when a fresh read of the agent's
//! screen shows its input box ready for it and nothing waiting on an answer.

use super::*;

/// What a guarded write needs on screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InputGuard {
    /// The agent's input box, ready, with no prompt waiting on an answer: before the message's text.
    InputBox,
    /// A report may paste only into a positively empty terminal prompt.
    Empty,
    /// The same, with the input box holding this message: before its Return.
    Holds(String),
    /// Require the message alone before clearing a held message or submitting a report.
    HoldsOnly(String),
    /// The input box holds exactly this outgoing message (`OutgoingMessage::is_alone_in`): before
    /// the Return of a message an earlier try left there.
    HoldsOutgoing(Box<OutgoingMessage>),
    /// Checked like `InputBox`; carries the text the write submits, for the clear watcher when the
    /// write is refused (a Return whose text a slow agent may not have drawn yet).
    ReturnFor(String),
}

/// Why a send stopped before typing into a prompt that appeared under it (`PromptWaiting`, code
/// `promptWaiting`): a chat box send is kept as a queued message and a queued row is put back, both
/// sent once the prompt is answered.
pub(crate) const SESSION_CHAT_PROMPT_APPEARED: &str = "The agent asked something in its terminal just as your message was going out, so nothing was typed into it. Your message goes out once that is answered.";

/// What a sender is told when the input box was missing or changed at the write (no prompt).
const INPUT_BOX_CHANGED: &str =
    "The agent's input box changed just as your message was going out, so it was not sent.";

/// What a sender is told when the screen could not be read for an agent that needs it.
const SCREEN_UNREADABLE_HELD: &str =
    "The agent's screen could not be read, so the message was not typed.";

/// Why the guard refused a write.
///
/// CDXC:SessionChat 2026-11-12 WHY: GitHub #555 second review: every refusal but an unreadable
/// screen was told as "a prompt appeared" by its words, so a damaged or gone input box was put back
/// for good, outside the two-minute budget that marks such a row Not sent. Only a prompt waiting on
/// the user (a blocking notice, the agent's own question, a card its hooks raised) is `Prompt`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum GuardRefusal {
    DraftInProgress,
    /// A prompt waits on the user.
    Prompt(String),
    /// The input box is missing, or no longer holds the message.
    InputBox(String),
    /// The screen could not be read, for an agent that needs it read.
    Unreadable,
    /// In a GBot chat on an agent whose input box Ghostex can't read: the agent's own program
    /// doesn't hold the terminal yet (only the shell, or another program, does), or started
    /// moments ago.
    AgentNotInFront(crate::zmx::AgentFront),
}

impl GuardRefusal {
    fn reason(&self) -> &str {
        match self {
            Self::DraftInProgress => {
                "The terminal has unsent text. The message will wait until the input is empty."
            }
            Self::Prompt(reason) | Self::InputBox(reason) => reason,
            Self::Unreadable => "The agent's screen could not be read before typing.",
            Self::AgentNotInFront(crate::zmx::AgentFront::Starting) => {
                "The agent's own program had only just started."
            }
            Self::AgentNotInFront(crate::zmx::AgentFront::OtherProgram) => {
                "Another program held the agent's terminal."
            }
            Self::AgentNotInFront(_) => "The agent's own program wasn't running in its terminal.",
        }
    }
}

/// What a sender is told when the agent's program isn't running in its terminal.
const AGENT_NOT_RUNNING: &str =
    "The agent isn't running in its terminal, so nothing was typed. Your message goes out once it starts.";

/// What a sender is told when another program holds the agent's terminal.
const OTHER_PROGRAM_IN_FRONT: &str = "Another program is running in the agent's terminal, so nothing was typed. Your message goes out once the agent is back in front.";

/// What a sender is told while the agent's program has only just started.
const AGENT_STARTING: &str =
    "The agent is still starting, so nothing was typed yet. Your message goes out in a few seconds.";

/// What a send's error says about the agent's terminal: only the shell (`ShellOnly`) or another
/// program (`OtherProgram`) held it, so the GBot chat hands the message back to the user and the
/// queued row says why rather than that its input box is hidden. `None` for every other error,
/// a program still starting included (the queue tries again).
pub(crate) fn refused_not_in_front(
    error: &crate::domain::DomainStateError,
) -> Option<crate::zmx::AgentFront> {
    if error.message.contains(AGENT_NOT_RUNNING) {
        Some(crate::zmx::AgentFront::ShellOnly)
    } else if error.message.contains(OTHER_PROGRAM_IN_FRONT) {
        Some(crate::zmx::AgentFront::OtherProgram)
    } else {
        None
    }
}

/// How often a session's "only the shell" refusal is logged while its message keeps retrying.
const NOT_IN_FRONT_LOG_EVERY: std::time::Duration = std::time::Duration::from_secs(60);

/// Whether this session's "only the shell" refusal is due in the log: the first one, then once
/// a minute. A message waiting on an agent that never started retries every few seconds, and
/// each retry logged the same line (PR #918: 39 lines in four minutes).
fn not_in_front_log_due(project_id: &str, session_id: &str) -> bool {
    static LOGGED: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();
    let Ok(mut logged) = LOGGED.get_or_init(Mutex::default).lock() else {
        return true;
    };
    let now = Instant::now();
    logged.retain(|_, at| now.duration_since(*at) < NOT_IN_FRONT_LOG_EVERY);
    let key = format!("{project_id}:{session_id}");
    if logged.contains_key(&key) {
        return false;
    }
    logged.insert(key, now);
    true
}

/// For a GBot chat, the command the session runs its agent with, as stored when it started (the
/// row's own command for a custom agent), else the agent's default command. `None` for any other
/// chat.
fn gbot_chat_agent_command(
    project_id: &str,
    session_id: &str,
    agent: &str,
) -> Option<Option<String>> {
    let db =
        crate::storage::open_gxserver_database(&crate::paths::get_gxserver_paths(None)).ok()?;
    let (gbot, stored): (bool, Option<String>) = db
        .query_row(
            "SELECT json_extract(runtimeSettingsJson, ?3) IS NOT NULL, COALESCE(NULLIF(TRIM(json_extract(runtimeSettingsJson, '$.agentCommand')), ''), NULLIF(TRIM(json_extract(launchSettingsJson, '$.agentLaunchPlan.command')), ''), NULLIF(TRIM(json_extract(launchSettingsJson, '$.agentCommand')), '')) FROM sessions WHERE projectId = ?1 AND sessionId = ?2",
            rusqlite::params![project_id, session_id, format!("$.{}", crate::gbots::CHAT_KEY)],
            |row| Ok((row.get::<_, bool>(0)?, row.get(1)?)),
        )
        .ok()?;
    gbot.then(|| stored.or_else(|| crate::agents::default_agent_command(agent).map(str::to_string)))
}

/// In a GBot chat on an agent whose input box Ghostex can't read, what holds its terminal when it
/// is not the agent's own program, settled (CDXC:SessionChat 2026-11-30 in
/// zmx/foreground_job.rs). A read that fails refuses as "only the shell"; the queue tries again.
/// Other chats type as they always have. Windows can't read it, so GBots there run only on agents
/// with a reader (gbots/session.rs `bot_agent_rows_from_projects`).
fn gbot_agent_not_in_front(
    project_id: &str,
    session_id: &str,
    agent: Option<&str>,
    zmx_name: &str,
) -> Option<crate::zmx::AgentFront> {
    let agent = agent?;
    if crate::session_chat_composer::has_session_chat_composer_signature(Some(agent)) {
        return None;
    }
    #[cfg(unix)]
    {
        let command = gbot_chat_agent_command(project_id, session_id, agent)?;
        let Some(command) = command else {
            return Some(crate::zmx::AgentFront::ShellOnly);
        };
        match crate::zmx::zmx_session_agent_front(zmx_name, &command) {
            Some(crate::zmx::AgentFront::Ready) => None,
            Some(front) => Some(front),
            None => Some(crate::zmx::AgentFront::ShellOnly),
        }
    }
    #[cfg(not(unix))]
    {
        let _ = (project_id, session_id, zmx_name);
        None
    }
}

/// What a sender is told when the agent's terminal could not be reached at all.
const TERMINAL_UNREACHABLE: &str = "The agent's terminal could not be reached, so nothing was typed. Open Terminal view to check it.";

/// Whether a send's error is the guard refusing to type into a prompt that appeared under it.
pub(crate) fn refused_for_prompt(error: &crate::domain::DomainStateError) -> bool {
    error.code == SESSION_CHAT_PROMPT_WAITING_CODE
}

/// The error code a `PromptWaiting` send failure is answered with.
pub(crate) const SESSION_CHAT_PROMPT_WAITING_CODE: &str = "promptWaiting";

/// The agents whose input box the send reads back (the paste check's `composer_agent`).
pub(crate) fn send_reads_input_box(agent: Option<&str>) -> Option<String> {
    crate::agents::identity::normalize_agent_id(agent).filter(|agent| {
        matches!(
            agent.as_str(),
            "claude" | "openclaude" | "codex" | "grok" | "empryo"
        )
    })
}

/// Whether `screen` (`None` when it could not be read whole) allows the write `guard` covers, or
/// why not.
///
/// CDXC:SessionChat 2026-11-12 WHY: GitHub #555: the queue checks that nothing waits on the user
/// before it starts a row, and the send checked the input box before the paste and the paste before
/// the Return. An approval that appeared after the last of those reads took the Return as its
/// answer (Claude Code's permission dialog highlights Yes), and one that appeared before the paste
/// took the text, where a lone digit picks an option. That hit the user's own queued rows as much
/// as agents' messages. The text and the Return are now each written only after a read of the same
/// screen shows the input box ready (`detect_session_chat_composer_readiness`, which every agent's
/// dialog, panel and blocking notice vetoes) and, for the Return, still holding the message; the
/// read and the write share one daemon connection (`send_after_screen_check`). A refused write
/// leaves the message waiting: the queue holds it while the prompt is answered, and its next try
/// clears the input box before typing it again. An unreadable screen keeps the paste check's rule:
/// the agents whose input box the send reads need it on screen, the others are written to.
pub(crate) fn guarded_write_refusal(
    agent: Option<&str>,
    guard: &InputGuard,
    screen: Option<&str>,
) -> Result<(), GuardRefusal> {
    let reads_box = send_reads_input_box(agent);
    // CDXC:SessionChat 2026-11-12 WHY: GitHub #555 review: refusing every write on a screen that
    // could not be read whole held Claude's messages forever on Windows, whose styled read is cut
    // at 256 KB, and named a gone daemon as "the agent asked something". An unreadable screen is
    // written to, as the input-box wait already allows it, except for the agents whose sends need
    // positive evidence of the input box (Grok, Codex, ZCode, Empryo), which wait for a readable
    // one under their own reason. A cut styled read is read again as plain text first
    // (`send_after_screen_check`), and an unreachable daemon is a terminal error.
    let Some(screen) = screen else {
        return if crate::session_chat_composer::SessionChatComposerReadiness::default()
            .blocks_message_for(agent)
        {
            Err(GuardRefusal::Unreadable)
        } else {
            Ok(())
        };
    };
    let plain = crate::session_chat_options::strip_ansi_sgr(screen);
    // The input-box wait reads Codex from its styled capture and every other agent from plain text.
    let shown = if reads_box.as_deref() == Some("codex") {
        screen
    } else {
        plain.as_str()
    };
    let notice = crate::session_chat_notice::classify_session_chat_terminal_notice(agent, shown);
    let readiness = crate::session_chat_composer::detect_session_chat_composer_readiness(
        agent,
        shown,
        notice.as_ref(),
    );
    if readiness.blocks_message_for(agent) {
        let reason = readiness
            .reason
            .clone()
            .unwrap_or_else(|| "The agent's input box is not on screen.".to_string());
        let prompt = readiness.waits_on_question()
            || notice
                .as_ref()
                .is_some_and(|notice| notice.blocks_input() || notice.is_answerable());
        return Err(if prompt {
            GuardRefusal::Prompt(reason)
        } else {
            GuardRefusal::InputBox(reason)
        });
    }
    if matches!(guard, InputGuard::Empty) {
        let input = reads_box.as_deref().and_then(|agent| {
            crate::session_chat_composer::session_chat_composer_input(agent, screen)
        });
        if !input.is_some_and(|input| input.is_empty() && !input.text_unreadable()) {
            return Err(GuardRefusal::DraftInProgress);
        }
    }
    if let InputGuard::HoldsOnly(text) = guard {
        if !box_holds_only(reads_box.as_deref(), screen, text) {
            return Err(GuardRefusal::InputBox(
                "The input box holds more than the held message.".to_string(),
            ));
        }
    }
    if let InputGuard::HoldsOutgoing(message) = guard {
        if !reads_box
            .as_deref()
            .is_some_and(|agent| message.is_alone_in(agent, screen))
        {
            return Err(GuardRefusal::InputBox(
                "The input box no longer holds exactly the message.".to_string(),
            ));
        }
    }
    if let InputGuard::Holds(text) = guard {
        let needles = session_chat_paste_needles(text);
        if !needles.is_empty() {
            let shown = match reads_box.as_deref() {
                Some(agent) => session_chat_input_box_text(agent, screen),
                None => screen.to_string(),
            };
            if !paste_shown_in(reads_box.as_deref(), &shown, text, &needles) {
                return Err(GuardRefusal::InputBox(
                    "The input box no longer shows the message.".to_string(),
                ));
            }
        }
    }
    Ok(())
}

/// Whether the input box on `screen` holds `text` and nothing else.
///
/// CDXC:SessionChat 2026-11-12 WHY: GitHub #555 second review: the clear watcher took any box that
/// showed the message for the held message, so text the user typed right after a refused Return
/// was erased with it. For an agent whose box Ghostex reads, the box must hold exactly the message
/// (or only the agent's collapsed paste placeholder for it); for one whose box it cannot read on
/// its own, the message's own words must be on screen, and no `[paste` text counts for them.
fn box_holds_only(reads_box: Option<&str>, screen: &str, text: &str) -> bool {
    let want = normalize_session_chat_screen_text(text);
    match reads_box {
        Some(agent) => {
            let shown = session_chat_input_box_text(agent, screen);
            let typed = normalize_session_chat_screen_text(&shown);
            // A box that scrolled shows only the message's end (GitHub #643).
            typed == want || input_box_shows_scrolled_message(&shown, text) || {
                let lower = typed.to_lowercase();
                lower.starts_with("[paste")
                    && lower.ends_with(']')
                    && lower.matches('[').count() == 1
                    && (text.contains('\n') || text.chars().count() > 200)
            }
        }
        None => {
            let shown = session_chat_needle_text(screen);
            let needles = session_chat_paste_needles(text);
            !needles.is_empty() && needles.iter().all(|needle| shown.contains(needle.as_str()))
        }
    }
}

/// When an approval or question card last arrived by hook, per session.
fn prompt_card_arrivals() -> &'static Mutex<HashMap<String, Instant>> {
    static ARRIVALS: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();
    ARRIVALS.get_or_init(Mutex::default)
}

/// How long an arrival is kept: far longer than any send's own run.
const PROMPT_CARD_ARRIVAL_KEEP: Duration = Duration::from_secs(15 * 60);

/// Notes that the session's hooks just stored `stored` as its card, when it is an approval or a
/// question (`ingest_agent_hook_event`).
///
/// CDXC:SessionChat 2026-11-12 WHY: GitHub #555: a screen read cannot see an approval the agent
/// has decided to show but not yet drawn, and a Return written then is still taken as its answer
/// (reproduced with a stand-in agent whose dialog and the Return landed in the same millisecond).
/// Claude Code and the other hook agents run their PermissionRequest hook, which waits for
/// gxserver to store the card, before they show the dialog, so a card that arrived since a send
/// began refuses its guarded writes even while the screen still shows the input box.
pub(crate) fn note_session_chat_prompt_card(
    project_id: &str,
    session_id: &str,
    stored: Option<&str>,
) {
    let prompt = stored.and_then(crate::session_chat_interactive::parse_stored_session_chat_prompt);
    if !matches!(
        prompt,
        Some(
            crate::session_chat_interactive::SessionChatInteractivePrompt::Approval { .. }
                | crate::session_chat_interactive::SessionChatInteractivePrompt::Question { .. }
        )
    ) {
        return;
    }
    if let Ok(mut arrivals) = prompt_card_arrivals().lock() {
        let now = Instant::now();
        arrivals.retain(|_, at| now.duration_since(*at) < PROMPT_CARD_ARRIVAL_KEEP);
        arrivals.insert(format!("{project_id}:{session_id}"), now);
    }
}

/// Whether an approval or question card arrived by hook at or after `since`.
pub(super) fn prompt_card_arrived_since(
    project_id: &str,
    session_id: &str,
    since: Instant,
) -> bool {
    prompt_card_arrivals().lock().is_ok_and(|arrivals| {
        arrivals
            .get(&format!("{project_id}:{session_id}"))
            .is_some_and(|at| *at >= since)
    })
}

const PROMPT_CARD_ARRIVED: &str =
    "The agent's hooks reported an approval or a question while the message was going out.";
const APPROVAL_CARD_OPEN: &str =
    "The agent is waiting for your approval, so nothing was typed into its terminal.";

/// Whether the session currently holds a live hook-stored approval card in SQLite (covering
/// approvals that were already open before this send began, not only ones arriving mid-send,
/// GitHub #1535).
fn session_has_live_approval_card(project_id: &str, session_id: &str) -> bool {
    if crate::session_chat_start_failure::agent_gone_confirmed(project_id, session_id) {
        return false;
    }
    let Ok(db) = crate::storage::open_gxserver_database(&crate::paths::get_gxserver_paths(None))
    else {
        return false;
    };
    let Ok((lifecycle, runtime_json)): Result<(String, String), _> = db.query_row(
        "SELECT lifecycleState, runtimeSettingsJson FROM sessions WHERE projectId = ?1 AND sessionId = ?2",
        rusqlite::params![project_id, session_id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    ) else {
        return false;
    };
    let runtime = serde_json::from_str::<serde_json::Value>(&runtime_json)
        .unwrap_or_else(|_| serde_json::json!({}));
    let session = serde_json::json!({
        "lifecycleState": lifecycle,
        "runtimeSettings": runtime,
    });
    let now = chrono::Utc::now().to_rfc3339();
    crate::session_approval::session_holds_approval_card(&session, &now)
}

/// Writes `payload` for a chat send only when a fresh read of the screen passes `guard` and no
/// approval or question card arrived by hook since `since` (the send's start) or stands open in
/// the session; a refusal is `ComposerNotReady` with `SESSION_CHAT_PROMPT_APPEARED`, and nothing
/// is written.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn write_session_chat_payload_guarded(
    project_id: &str,
    session_id: &str,
    zmx_name: &str,
    source: &str,
    agent: Option<&str>,
    guard: &InputGuard,
    payload: &str,
    since: Instant,
) -> Result<(), SessionChatSendError> {
    #[cfg(test)]
    if let Some(screen) = test_terminal::capture(zmx_name) {
        let verdict = guarded_write_refusal(agent, guard, screen.as_deref()).and_then(|()| {
            if prompt_card_arrived_since(project_id, session_id, since) {
                Err(GuardRefusal::Prompt(PROMPT_CARD_ARRIVED.to_string()))
            } else {
                Ok(())
            }
        });
        if let Err(refusal) = verdict {
            return Err(refused(project_id, session_id, &refusal, screen.as_deref()));
        }
        if payload.is_empty() {
            return Ok(());
        }
        return write_session_chat_payload(project_id, session_id, zmx_name, source, payload)
            .await
            .map_err(|message| SessionChatSendError::new(SessionChatSendFailure::Write, message));
    }
    let vt = send_reads_input_box(agent).is_some();
    let (name, bytes, check_agent, check_guard) = (
        zmx_name.to_string(),
        payload.to_string(),
        agent.map(str::to_string),
        guard.clone(),
    );
    let (project, session) = (project_id.to_string(), session_id.to_string());
    let sent = tokio::task::spawn_blocking(move || {
        let mut refusal = None;
        let sent = crate::zmx::send_after_screen_check(&name, vt, &bytes, |screen| {
            // The hook check runs after the screen read, right before the write.
            let verdict = guarded_write_refusal(check_agent.as_deref(), &check_guard, screen)
                .and_then(|()| {
                    if prompt_card_arrived_since(&project, &session, since) {
                        Err(GuardRefusal::Prompt(PROMPT_CARD_ARRIVED.to_string()))
                    } else if session_has_live_approval_card(&project, &session) {
                        Err(GuardRefusal::Prompt(APPROVAL_CARD_OPEN.to_string()))
                    } else if let Some(front) =
                        gbot_agent_not_in_front(&project, &session, check_agent.as_deref(), &name)
                    {
                        Err(GuardRefusal::AgentNotInFront(front))
                    } else {
                        Ok(())
                    }
                });
            verdict.map_err(|kind| {
                let reason = kind.reason().to_string();
                refusal = Some((kind, screen.map(str::to_string)));
                reason
            })
        });
        (sent, refusal)
    })
    .await;
    match sent {
        Ok((Ok(crate::zmx::ZmxCheckedSend::Sent), _)) => {
            // Only what was written goes in the input log (GitHub #555 review); a check-only
            // write writes nothing.
            if !payload.is_empty() {
                crate::zmx::log_temporary_zmx_input_write(
                    project_id,
                    session_id,
                    zmx_name,
                    "sessionChatQueueWrite",
                    source,
                    payload,
                );
            }
            note_session_chat_submit(project_id, session_id, payload);
            Ok(())
        }
        Ok((Ok(crate::zmx::ZmxCheckedSend::Refused(reason)), refusal)) => {
            let (kind, screen) = refusal.unwrap_or((GuardRefusal::InputBox(reason), None));
            let screen = match guard {
                InputGuard::Empty | InputGuard::HoldsOnly(_) | InputGuard::HoldsOutgoing(_) => None,
                _ => screen.as_deref(),
            };
            Err(refused(project_id, session_id, &kind, screen))
        }
        Ok((Ok(crate::zmx::ZmxCheckedSend::Unreachable(error)), _)) => {
            eprintln!(
                "[gxserver] chat input for {project_id}/{session_id} found no terminal ({error})"
            );
            Err(SessionChatSendError::new(
                SessionChatSendFailure::Write,
                TERMINAL_UNREACHABLE.to_string(),
            ))
        }
        Ok((Ok(crate::zmx::ZmxCheckedSend::NotTaken(error)), _)) => {
            eprintln!("[gxserver] chat input for {project_id}/{session_id} refused ({error})");
            Err(SessionChatSendError::new(
                SessionChatSendFailure::Write,
                TERMINAL_REFUSED.to_string(),
            ))
        }
        Ok((Err(error), _)) => Err(SessionChatSendError::new(
            SessionChatSendFailure::Write,
            error,
        )),
        Err(error) => {
            eprintln!("[gxserver] chat input task for {project_id}/{session_id} failed: {error}");
            Err(SessionChatSendError::new(
                SessionChatSendFailure::Write,
                TERMINAL_REFUSED.to_string(),
            ))
        }
    }
}

/// Logs what the refused write saw and answers its error: `PromptWaiting` for a prompt, an
/// ordinary missing input box otherwise.
fn refused(
    project_id: &str,
    session_id: &str,
    refusal: &GuardRefusal,
    screen: Option<&str>,
) -> SessionChatSendError {
    // A draft is normal input. Keep its screen out of the refusal log.
    if !matches!(refusal, GuardRefusal::DraftInProgress)
        && (!matches!(refusal, GuardRefusal::AgentNotInFront(_))
            || not_in_front_log_due(project_id, session_id))
    {
        crate::session_chat_send_diagnostics::record_send_recovery_from_worker(
            match refusal {
                GuardRefusal::Prompt(_) => "sessionChatSendHeldForPrompt",
                GuardRefusal::DraftInProgress
                | GuardRefusal::InputBox(_)
                | GuardRefusal::Unreadable
                | GuardRefusal::AgentNotInFront(_) => "sessionChatSendGuardRefused",
            },
            project_id,
            session_id,
            refusal.reason(),
            &screen
                .map(crate::session_chat_composer::composer_terminal_preview_tail)
                .unwrap_or_default(),
        );
    }
    match refusal {
        GuardRefusal::DraftInProgress => SessionChatSendError::new(
            SessionChatSendFailure::DraftInProgress,
            refusal.reason().to_string(),
        ),
        GuardRefusal::Prompt(_) => SessionChatSendError::new(
            SessionChatSendFailure::PromptWaiting,
            SESSION_CHAT_PROMPT_APPEARED.to_string(),
        ),
        GuardRefusal::InputBox(_) => SessionChatSendError::new(
            SessionChatSendFailure::ComposerNotReady,
            INPUT_BOX_CHANGED.to_string(),
        ),
        GuardRefusal::Unreadable => SessionChatSendError::new(
            SessionChatSendFailure::ComposerNotReady,
            SCREEN_UNREADABLE_HELD.to_string(),
        ),
        GuardRefusal::AgentNotInFront(front) => SessionChatSendError::new(
            SessionChatSendFailure::ComposerNotReady,
            match front {
                crate::zmx::AgentFront::Starting => AGENT_STARTING,
                crate::zmx::AgentFront::OtherProgram => OTHER_PROGRAM_IN_FRONT,
                _ => AGENT_NOT_RUNNING,
            }
            .to_string(),
        ),
    }
}

/// Which watcher, per session, owns clearing a refused message, and whether it carries a retry; a
/// newer one replaces it.
fn clear_watchers() -> &'static Mutex<HashMap<String, (u64, bool)>> {
    static WATCHERS: OnceLock<Mutex<HashMap<String, (u64, bool)>>> = OnceLock::new();
    WATCHERS.get_or_init(Mutex::default)
}

/// Ends the session's watcher: a new message send clears the input box itself before it types. A
/// watcher that still has a job to run again keeps going.
pub(crate) fn end_refused_message_watch(project_id: &str, session_id: &str) {
    if let Ok(mut watchers) = clear_watchers().lock() {
        let key = format!("{project_id}:{session_id}");
        if watchers.get(&key).is_some_and(|(_, retry)| !retry) {
            watchers.remove(&key);
        }
    }
}

/// The steps a `RetryAfterPrompt` job runs again: the same job with one try fewer, or `None` when
/// it has none left.
pub(crate) fn retry_after_prompt_steps(
    steps: &[SessionChatSendStep],
) -> Option<Vec<SessionChatSendStep>> {
    let tries = steps.iter().find_map(|step| match step {
        SessionChatSendStep::RetryAfterPrompt { tries_left } => Some(*tries_left),
        _ => None,
    })?;
    (tries > 0).then(|| {
        steps
            .iter()
            .map(|step| match step {
                SessionChatSendStep::RetryAfterPrompt { tries_left } => {
                    SessionChatSendStep::RetryAfterPrompt {
                        tries_left: tries_left - 1,
                    }
                }
                step => step.clone(),
            })
            .collect()
    })
}

/// How long a watcher waits for the prompt to close before leaving the message to the next try.
const CLEAR_WATCH_MAX: Duration = Duration::from_secs(30 * 60);
const CLEAR_WATCH_POLL: Duration = Duration::from_millis(300);

/// After a refused Return: once the prompt has closed and the input box still holds `text`, clears
/// it through the send queue, behind a check-only guarded write.
///
/// CDXC:SessionChat 2026-11-12 WHY: GitHub #555 review: a refused Return left the whole message
/// typed in the agent's input box until the next try. A switch to Chat view took it as a draft,
/// and a user who answered the approval in the terminal could press Return on it, after which the
/// queue sent it a second time. The box is emptied as soon as two looks 300 ms apart show the input
/// box ready again (no prompt, which also gives a hook-announced dialog time to be drawn) and still
/// holding the message; the queued row types it afresh once the prompt is answered.
///
/// CDXC:SessionChat 2026-11-12 WHY: GitHub #555 second review: `/api/sendSessionMessage` queues its
/// job without waiting for it, so an automation prompt, a worktree first prompt, the Claude
/// diff-panel hide or an agent's /rename that a prompt refused stayed typed but unsent, with no
/// error anyone saw. Such a job carries `RetryAfterPrompt`: once the prompt has closed the watcher
/// clears its leftover as above and runs the job again (three times at most), unless the input box
/// now holds text that is not the job's, which a retry's clear would erase.
pub(crate) fn clear_refused_message_when_prompt_closes(
    project_id: &str,
    session_id: &str,
    zmx_name: &str,
    agent: Option<&str>,
    text: Option<&str>,
    retry: Option<(String, Vec<SessionChatSendStep>)>,
) {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let token = NEXT.fetch_add(1, Ordering::SeqCst);
    let key = format!("{project_id}:{session_id}");
    if let Ok(mut watchers) = clear_watchers().lock() {
        watchers.insert(key.clone(), (token, retry.is_some()));
    }
    let owns = move |key: &str| {
        clear_watchers()
            .lock()
            .is_ok_and(|watchers| watchers.get(key).is_some_and(|(owner, _)| *owner == token))
    };
    let (project_id, session_id, zmx_name) = (
        project_id.to_string(),
        session_id.to_string(),
        zmx_name.to_string(),
    );
    let (agent, text) = (agent.map(str::to_string), text.map(str::to_string));
    tokio::spawn(async move {
        let deadline = Instant::now() + CLEAR_WATCH_MAX;
        let holds = text.clone().map(InputGuard::HoldsOnly);
        let reads_box = send_reads_input_box(agent.as_deref());
        let mut ready_looks = 0;
        let mut retried = false;
        while Instant::now() < deadline && owns(&key) {
            tokio::time::sleep(CLEAR_WATCH_POLL).await;
            let screen = if send_reads_input_box(agent.as_deref()).is_some() {
                capture_session_terminal_text_vt(&zmx_name).await
            } else {
                capture_session_terminal_text(&zmx_name).await
            };
            let Some(screen) = screen else {
                ready_looks = 0;
                continue;
            };
            if guarded_write_refusal(agent.as_deref(), &InputGuard::InputBox, Some(&screen))
                .is_err()
            {
                ready_looks = 0;
                continue;
            }
            let holds_only = holds.as_ref().is_some_and(|holds| {
                guarded_write_refusal(agent.as_deref(), holds, Some(&screen)).is_ok()
            });
            // Whatever else the box holds is someone's typing, which neither a clear nor a retry
            // (whose own clear empties the box) may erase.
            let other_text = !holds_only
                && match reads_box.as_deref() {
                    Some(reader) => !normalize_session_chat_screen_text(
                        &session_chat_input_box_text(reader, &screen),
                    )
                    .is_empty(),
                    None => text.as_deref().is_some_and(|text| {
                        guarded_write_refusal(
                            agent.as_deref(),
                            &InputGuard::Holds(text.to_string()),
                            Some(&screen),
                        )
                        .is_ok()
                    }),
                };
            if other_text {
                if retry.is_some() {
                    crate::session_chat_send_diagnostics::record_send_recovery_from_worker(
                        "sessionChatSendNotRetried",
                        &project_id,
                        &session_id,
                        "The prompt closed, but the input box now holds other text, so the message was not typed again.",
                        &[],
                    );
                }
                break;
            }
            ready_looks += 1;
            if ready_looks < 2 {
                continue;
            }
            if let (true, Some(holds), Some(text)) = (holds_only, holds.as_ref(), text.as_deref()) {
                let mut steps = vec![SessionChatSendStep::GuardedWrite {
                    agent: agent.clone(),
                    guard: holds.clone(),
                    payload: String::new(),
                }];
                steps.extend(build_session_chat_clear_input_steps(agent.as_deref(), text));
                let cleared = execute_session_chat_send(
                    &project_id,
                    &session_id,
                    &zmx_name,
                    "session-chat-clear-held-message",
                    steps,
                )
                .await;
                crate::session_chat_send_diagnostics::record_send_recovery_from_worker(
                    "sessionChatSendClearedHeldMessage",
                    &project_id,
                    &session_id,
                    match &cleared {
                        Ok(()) => "The prompt closed; the held message was cleared from the input box until it is sent again.",
                        Err(_) => "The prompt closed; clearing the held message from the input box did not go through, the next try clears it.",
                    },
                    &[],
                );
                if cleared.is_err() {
                    break;
                }
            }
            if let Some((source, steps)) = retry.as_ref() {
                retried = true;
                let sent = execute_session_chat_send(
                    &project_id,
                    &session_id,
                    &zmx_name,
                    source,
                    steps.clone(),
                )
                .await;
                crate::session_chat_send_diagnostics::record_send_recovery_from_worker(
                    "sessionChatSendRetriedAfterPrompt",
                    &project_id,
                    &session_id,
                    match &sent {
                        Ok(()) => "The prompt closed; the message was typed again and sent.",
                        Err(error) if error.prompt_waiting() => "The prompt closed; the message was typed again, and another prompt held it.",
                        Err(_) => "The prompt closed; typing the message again did not go through.",
                    },
                    &[],
                );
            }
            break;
        }
        if retry.is_some() && !retried && Instant::now() >= deadline {
            crate::session_chat_send_diagnostics::record_send_recovery_from_worker(
                "sessionChatSendNotRetried",
                &project_id,
                &session_id,
                "The prompt stayed open for thirty minutes, so the message was not typed again.",
                &[],
            );
        }
        if let Ok(mut watchers) = clear_watchers().lock() {
            if watchers.get(&key).is_some_and(|(owner, _)| *owner == token) {
                watchers.remove(&key);
            }
        }
    });
}
