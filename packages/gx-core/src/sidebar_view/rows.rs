//! One sidebar row from one daemon session, and one from a browser tab.
//!
//! SEE-ALSO: packages/shared/gxserver-presentation-sidebar-projection.ts (deleted 2026-10-01)
//! (`createGxserverPresentationSidebarSession`) and the deleted sidebar page's `model.ts`
//! (`projectNativeSidebarSession`).

use std::collections::HashMap;

use ghostex_gx_protocol::{LifecycleState, PresentationSession, SessionKind};

use crate::keys::{MachineId, SessionKey};
use crate::presentation_store::PresentationStore;

use super::agents::resolve_agent_icon;
use super::inputs::{CloseAfterDoneInput, DelayedSendInput};
use super::session_text::{session_heading, session_tooltip, TitleInput};
use super::tags::{effective_tag, tag_presentation, TagCatalog, FAVORITE_TAG};
use super::text::{js_trim, parse_iso_ms};
use super::view::{DelayedSendView, SessionMenuFacts, SessionRow, SessionTiming};

const GENERATING_TITLE_LABEL: &str = "Generating title...";

/// The per-row inputs that do not come from the session itself.
pub(crate) struct RowContext<'a> {
    pub(crate) catalog: &'a TagCatalog,
    pub(crate) debugging_mode: bool,
    /// `alwaysShowStateTooltip`, which `projectNativeSidebarSession` sets for every row of a remote
    /// machine's group: a row whose terminal is on another computer says what state it is in even
    /// when a local row would not.
    pub(crate) always_show_state_tooltip: bool,
    /// The Session notes extension is on; while it is off a row carries no note, so neither its
    /// dot nor its tooltip line draws and the note itself stays saved.
    pub(crate) session_notes: bool,
    /// The Session Tags extension is on; while it is off a row's tag other than Favorite is not
    /// shown (no icon, no tooltip label, no checked Tag As row) and stays saved.
    pub(crate) session_tags: bool,
    pub(crate) show_coordinator_links: bool,
    /// What the side chats of each main session wait on (`side_chat_needs`).
    pub(crate) side_chat_needs: &'a HashMap<(String, String), SideChatNeeds>,
    pub(crate) store: &'a PresentationStore,
}

/// The questions and approvals a main session's side chats wait on, shown on its own row.
#[derive(Clone, Copy, Default)]
pub(crate) struct SideChatNeeds {
    pub(crate) questions: u64,
    pub(crate) awaiting_answer: bool,
    pub(crate) approval: bool,
    /// The newest time one of them began to wait or was used.
    pub(crate) since_ms: Option<i64>,
}

/// CDXC:SideChats 2026-11-02 WHY:
/// A side chat is not a row of the session lists, so a question or approval it waits on would go unseen; its main session's row counts them as its own, the way a coordinator's row counts its threads' approvals.
pub(crate) fn side_chat_needs(
    store: &PresentationStore,
    machine: &MachineId,
) -> HashMap<(String, String), SideChatNeeds> {
    let mut needs: HashMap<(String, String), SideChatNeeds> = HashMap::new();
    let Some(loaded) = store.loaded(machine) else {
        return needs;
    };
    for session in loaded.server_sessions() {
        let Some(parent) = session.side_chat_parent_session_id.as_ref() else {
            continue;
        };
        let session = session.quieted();
        if !session.has_question() && !session.awaiting_approval {
            continue;
        }
        let entry = needs
            .entry((session.project_id.clone(), parent.clone()))
            .or_default();
        entry.questions += session.pending_question_count;
        entry.awaiting_answer |= session.awaiting_answer;
        entry.approval |= session.awaiting_approval;
        entry.since_ms = entry
            .since_ms
            .max(attention_entered_ms(&session))
            .max(last_interaction_at(&session).and_then(parse_iso_ms));
    }
    needs
}

fn attention_entered_ms(session: &PresentationSession) -> Option<i64> {
    session
        .attention
        .as_ref()
        .and_then(|attention| attention.entered_at.as_deref())
        .and_then(parse_iso_ms)
}

fn last_interaction_at(session: &PresentationSession) -> Option<&str> {
    session
        .meaningful_activity_at
        .as_deref()
        .or(session.last_active_at.as_deref())
        .or(Some(session.updated_at.as_str()))
}

/// `presentationLifecycleStateForSidebar`.
pub(crate) fn sidebar_lifecycle_state(state: &LifecycleState) -> &'static str {
    match state {
        LifecycleState::Running => "running",
        LifecycleState::Sleeping => "sleeping",
        LifecycleState::Unknown => "error",
        LifecycleState::Other(value) if value == "missing" => "error",
        LifecycleState::Stopped | LifecycleState::Other(_) => "done",
    }
}

/// `providerSessionStateForGxserverPresentation`.
pub(crate) fn provider_session_state(session: &PresentationSession) -> String {
    let published = session.provider_session_state.as_str();
    if !published.is_empty() {
        return published.to_string();
    }
    match session.lifecycle_state {
        LifecycleState::Running => "exists".to_string(),
        LifecycleState::Sleeping | LifecycleState::Stopped => "missing".to_string(),
        LifecycleState::Other(ref value) if value == "missing" => "missing".to_string(),
        _ => "unknown".to_string(),
    }
}

/// `sessionKind`: an agent row is a terminal row to the sidebar.
pub(crate) fn session_kind(kind: &SessionKind) -> String {
    match kind {
        SessionKind::Agent | SessionKind::Terminal => "terminal".to_string(),
        SessionKind::Other(value) => value.clone(),
    }
}

/// The daemon's delayed send, when it published one; the host's own timer otherwise.
pub(crate) fn delayed_send(
    session: &PresentationSession,
    local: Option<&DelayedSendInput>,
) -> Option<DelayedSendView> {
    // JavaScript truthiness for the two strings (`deadlineAt || remainingLabel || …`): an EMPTY
    // deadline or label does not make the daemon's Delayed Send win over the host's timer. Found by
    // the state-action gate, whose Delayed Send dialog seeds read this.
    let server = session
        .delayed_send_deadline_at
        .as_deref()
        .is_some_and(|deadline| !deadline.is_empty())
        || session
            .delayed_send_remaining_label
            .as_deref()
            .is_some_and(|label| !label.is_empty())
        || session.delayed_send_remaining_ms.is_some()
        || session.send_when_all_project_sessions_stop_active == Some(true)
        || session.send_when_agent_stops_active == Some(true);
    if server {
        return Some(DelayedSendView {
            deadline_at: session.delayed_send_deadline_at.clone(),
            remaining_label: session.delayed_send_remaining_label.clone(),
            remaining_ms: session.delayed_send_remaining_ms,
            send_when_all_project_sessions_stop_active: session
                .send_when_all_project_sessions_stop_active
                == Some(true),
            send_when_agent_stops_active: session.send_when_agent_stops_active == Some(true),
            send_when_specific_agent_finishes: session.send_when_specific_agent_finishes.clone(),
        });
    }
    local.map(|local| DelayedSendView {
        deadline_at: local.deadline_at.clone(),
        remaining_label: local.remaining_label.clone(),
        remaining_ms: local.remaining_ms,
        send_when_all_project_sessions_stop_active: local
            .send_when_all_project_sessions_stop_active,
        send_when_agent_stops_active: local.send_when_agent_stops_active,
        send_when_specific_agent_finishes: None,
    })
}

/// `SessionRow::counts_its_crew` off the store, where a row's project says whether it is muted or
/// Autopilot's.
pub(crate) fn session_counts_its_crew(session: &PresentationSession) -> bool {
    !session_is_worker(session)
        && (session.is_chief
            || session.is_lead
            || session.coordinator_role.as_deref() == Some("coordinator"))
}

/// `SessionRow::has_unseen_finished_turn` off the store.
pub(crate) fn session_has_unseen_finished_turn(session: &PresentationSession) -> bool {
    session.activity.as_str() == "attention" && !attention_needs_input(session)
}

fn attention_needs_input(session: &PresentationSession) -> bool {
    session.attention.as_ref().is_some_and(|attention| {
        attention.kind == Some(ghostex_gx_protocol::presentation::AttentionKind::NeedsInput)
    })
}

/// [`SessionRow::is_worker`] read off the session itself: a coordinator's thread (not a session
/// linked to a lead, not a browser tab). The machine tabs count with it (`machines.rs`).
pub(crate) fn session_is_worker(session: &PresentationSession) -> bool {
    (session.coordinator_project_id.is_some() && session.coordinator_session_id.is_some()
        || session.is_subworker && session.started_by_coordinator)
        && session_kind(&session.kind) != "browser"
}

/// [`SessionRow::needs_user_only`]: an approval (its own or a side chat's), or a red dot that
/// alerts the user (`blocked_alerts`, `stuck_alerts`).
pub(crate) fn needs_user_only(session: &PresentationSession, side_chat_approval: bool) -> bool {
    session.awaiting_approval
        || side_chat_approval
        || crate::alert_rule::blocked_alerts(session)
        || crate::alert_rule::stuck_alerts(session)
}

/// A daemon session as a sidebar row.
/// The row draws the red failed dot ([`SessionRow::has_failed`]), read off the session itself: a
/// failed model change or send, blocked, a program error it has not been seen past, or stuck. The
/// machine tabs count with it (`machines.rs`), so a tab agrees with the rows it stands for.
pub(crate) fn session_failed(session: &PresentationSession) -> bool {
    session.model_selection_failure.is_some()
        || session.send_failure.is_some()
        || session.blocked_since.is_some()
        || session.stuck_since.is_some()
        || (session.activity.as_str() == "attention"
            && session
                .program_status
                .as_ref()
                .is_some_and(|status| status.governs && status.state == "error"))
}

/// The title of the chat that opened this terminal, while that chat is still listed.
fn opened_by_title(
    session: &PresentationSession,
    machine: &MachineId,
    store: &PresentationStore,
) -> Option<String> {
    let opener = store.loaded(machine)?.server_session(
        session.opened_by_project_id.as_deref()?,
        session.opened_by_session_id.as_deref()?,
    )?;
    let title = js_trim(opener.display_title.as_deref().unwrap_or(&opener.title));
    (!title.is_empty()).then(|| title.to_string())
}

pub(crate) fn session_row(
    key: SessionKey,
    session: &PresentationSession,
    close_after_done: Option<&CloseAfterDoneInput>,
    local_delayed_send: Option<&DelayedSendInput>,
    context: &RowContext<'_>,
) -> SessionRow {
    // Its dots: what is snoozed in the Inbox draws none (`wait_snoozed` keeps the fact).
    let session = &*session.quieted();
    let side_chats = context
        .side_chat_needs
        .get(&(key.project_id.clone(), key.session_id.clone()))
        .copied()
        .unwrap_or_default();
    let lifecycle_state = sidebar_lifecycle_state(&session.lifecycle_state);
    let provider = provider_session_state(session);
    let is_live = provider == "exists";
    let agent_icon = resolve_agent_icon(session.agent_icon.as_deref().or_else(|| {
        session
            .agent_name
            .as_deref()
            .or(session.agent_id.as_deref())
            .and_then(ghostex_gx_protocol::agent_presets::name_as_agent_icon)
    }));
    // `createGpuiRemotePresentationSessionRoutingId` puts the machine in front for a remote row;
    // a local row is `<project>:<session>` as it always was.
    let routing_id = match key.machine.remote_id() {
        None => format!("{}:{}", key.project_id, key.session_id),
        Some(machine_id) => format!("{machine_id}:{}:{}", key.project_id, key.session_id),
    };
    // A remote machine publishes both only for a terminal row; the local daemon's rows always can.
    let is_terminal = session_kind(&session.kind) == "terminal";
    let remote_capable = key.machine.is_local() || is_terminal;
    let delayed = delayed_send(session, local_delayed_send);
    let session_note = session
        .session_note
        .as_deref()
        .filter(|_| context.session_notes)
        .filter(|note| !js_trim(note).is_empty())
        .map(str::to_string);
    let effective = effective_tag(session.session_tag.as_deref(), session.is_favorite)
        .filter(|tag| context.session_tags || tag == FAVORITE_TAG);
    let alias = session.title.clone();
    let primary_title = Some(
        session
            .primary_title
            .clone()
            .unwrap_or_else(|| session.title.clone()),
    );
    let title_input = TitleInput {
        agent_icon,
        alias: &alias,
        display_title: session.display_title.as_deref(),
        display_title_tooltip: session.display_title_tooltip.as_deref(),
        is_browser: session_kind(&session.kind) == "browser",
        is_primary_title_terminal_title: session.is_primary_title_terminal_title,
        primary_title: primary_title.as_deref(),
        terminal_title: session.terminal_title.as_deref(),
        detail: session.subtitle.as_deref(),
        session_note: session_note.as_deref(),
        pending_question_count: session.pending_question_count + side_chats.questions,
        awaiting_answer: session.awaiting_answer || side_chats.awaiting_answer,
        awaiting_approval: session.awaiting_approval || side_chats.approval,
        activity: session.activity.as_str(),
        delayed_send_remaining_label: delayed
            .as_ref()
            .and_then(|delayed| delayed.remaining_label.as_deref()),
        close_after_done,
        effective_tag: effective.as_deref(),
        is_live: Some(is_live),
        is_running: Some(is_live),
        // A released Native chat's tooltip reads like any idle chat's (CDXC:SessionSleep 2026-11-27 in selectors.rs).
        is_sleeping: Some(lifecycle_state == "sleeping" && !session.non_cli_mode),
        lifecycle_state: Some(if lifecycle_state == "sleeping" && session.non_cli_mode {
            "running"
        } else {
            lifecycle_state
        }),
        native_pane_state: None,
        provider_session_state: Some(provider.as_str()),
        session_persistence_provider: session
            .session_persistence_provider
            .as_ref()
            .map(|provider| provider.as_str()),
        session_persistence_name: Some(session.zmx_name.as_str()),
        session_routing_id: Some(routing_id.as_str()),
        session_number: None,
        agent_session_id: session.agent_session_id.as_deref(),
    };
    let heading = session_heading(&title_input, false);
    let tooltip = session_tooltip(
        &title_input,
        context.catalog,
        context.debugging_mode,
        context.always_show_state_tooltip,
    );
    // The red dot says something went wrong; hovering the row says what. A blocked session
    // (out of usage on every account, an error recovery could not get past) is one of them
    // (CDXC:Notifications 2026-11-08 in alert_rule.rs).
    let failure = session
        .model_selection_failure
        .as_deref()
        .or(session.send_failure.as_deref())
        .or(session
            .blocked_since
            .as_ref()
            .and(session.blocked_reason.as_deref())
            .or(session
                .blocked_since
                .as_ref()
                .map(|_| "Blocked: it needs you to carry on.")));
    let tooltip = match failure {
        Some(reason) if tooltip.is_empty() => reason.to_string(),
        Some(reason) => format!("{reason}\n\n{tooltip}"),
        None => tooltip,
    };
    let program_status = session
        .program_status
        .as_ref()
        .filter(|status| status.governs);
    // The tooltip's first line is the session's title (drawn as its heading); the program's line
    // goes right under it.
    let tooltip = match program_status.and_then(super::program_status::program_status_hover_line) {
        Some(line) if tooltip.is_empty() => line,
        Some(line) => match tooltip.split_once('\n') {
            Some((heading, rest)) => format!("{heading}\n{line}\n{rest}"),
            None => format!("{tooltip}\n{line}"),
        },
        None => tooltip,
    };
    let opened_by_chief = session
        .gbots_chat
        .as_ref()
        .is_some_and(|chat| chat.opened_by == "chief");
    // An agent's terminal names the chat that opened it, on the card's last line, and a GBot's
    // chat says when Ghostex AI opened it.
    let opener = opened_by_title(session, &key.machine, context.store)
        .or_else(|| opened_by_chief.then(|| super::chief::CHIEF_TITLE.to_string()));
    let tooltip = match opener {
        Some(title) => format!("{tooltip}\nOpened by {title}"),
        None => tooltip,
    };
    let program_status_failed = program_status.is_some_and(|status| status.state == "error")
        && session.activity.as_str() == "attention";
    // A stuck session says why its dot is red, right under its heading. gxserver decides it: a
    // working session with no output, or a thread idle although its background job waits.
    let stuck = session.stuck_since.is_some();
    let tooltip = if stuck {
        let line = "Not moving: no progress for a while. It may be stuck.";
        match tooltip.split_once('\n') {
            Some((heading, rest)) => format!("{heading}\n{line}\n{rest}"),
            None if tooltip.is_empty() => line.to_string(),
            None => format!("{tooltip}\n{line}"),
        }
    } else {
        tooltip
    };
    let last_interaction_at = last_interaction_at(session).map(str::to_string);

    let session_kind = session_kind(&session.kind);
    // CDXC:SessionLinks 2026-12-22 DECISION: With Links off, a coordinator row carries
    // no linked information. Copy and cleanup read work, not links. The checkout branch
    // belongs to the folder, and the unfiltered session stays in the presentation store.
    let is_coordinator = session.coordinator_role.as_deref() == Some("coordinator");
    let show_links = !is_coordinator || context.show_coordinator_links;
    let branch = session
        .work
        .as_ref()
        .and_then(|work| work.branch.clone())
        .filter(|branch| !branch.trim().is_empty())
        .or_else(|| {
            session
                .git_status
                .as_ref()
                .and_then(|status| status.branch.clone())
        })
        .filter(|branch| !branch.trim().is_empty());
    SessionRow {
        // `combined-session:<project>:<session>` locally, `remote:<machine>:session:<project>:
        // <session>` on a remote machine: the two id spaces must not collide in one list.
        sidebar_session_id: key.to_sidebar_session_id(),
        // `kind === 'browser' || sessionKind === 'browser'` everywhere in the TypeScript; a
        // daemon row of that kind is a browser row wherever the sidebar asks.
        is_browser: session_kind == "browser",
        browser_is_active: false,
        browser_is_visible: false,
        alias,
        display_title: if session.is_generating_first_prompt_title {
            GENERATING_TITLE_LABEL.to_string()
        } else {
            heading
        },
        title_tooltip: tooltip,
        activity: session.activity.as_str().to_string(),
        attention_needs_input: attention_needs_input(session),
        finished_turn_held: false,
        has_background_work: session.background_work_detected_at.is_some(),
        // One red dot says something went wrong and needs the user, whichever it was.
        model_selection_failed: failure.is_some(),
        program_status_failed,
        pending_question_count: session.pending_question_count + side_chats.questions,
        awaiting_answer: session.awaiting_answer || side_chats.awaiting_answer,
        awaiting_approval: session.awaiting_approval || side_chats.approval,
        wait_snoozed: session.wait_snoozed,
        stuck,
        needs_user_only: needs_user_only(session, side_chats.approval),
        quota_resets_at: session.quota_resets_at.clone(),
        quota_wait_state: session.quota_wait_state.clone(),
        attention_kind: session
            .attention
            .as_ref()
            .and_then(|attention| attention.kind.clone()),
        attention_handover_needs_you: session
            .attention
            .as_ref()
            .is_some_and(|attention| attention.handover_needs_you),
        agent_icon: agent_icon.map(str::to_string),
        session_kind: Some(session_kind),
        is_plain_terminal: matches!(session.kind, SessionKind::Terminal) && agent_icon.is_none(),
        lifecycle_state: lifecycle_state.to_string(),
        is_native_chat: session.non_cli_mode,
        is_pinned: session.is_pinned || session.is_chief,
        is_chief: session.is_chief,
        is_earlier_chief: session.chief_earlier,
        is_autopilot_supervisor: false,
        muted: false,
        named_by_computer: false,
        is_gbots_chat: session.gbots_chat.is_some(),
        opened_by_chief,
        // A computer that names no opener predates the others: the user opened it.
        gbots_opened_by_user: session
            .gbots_chat
            .as_ref()
            .is_some_and(|chat| matches!(chat.opened_by.as_str(), "" | "user")),
        gbots_main: session.gbots_chat.as_ref().is_some_and(|chat| chat.main),
        gbots_last_message: session
            .gbots_chat
            .as_ref()
            .and_then(|chat| chat.last_message.as_ref())
            .filter(|last| !last.text.is_empty())
            .map(|last| (last.text.clone(), last.at)),
        sidebar_order: session
            .sidebar_order
            .filter(|order| order.is_finite())
            .map(|order| order.round() as i64),
        is_parked: session.is_parked,
        is_draft: session.is_draft,
        is_favorite: session.is_favorite,
        session_tag: session.session_tag.clone(),
        tag_presentation: tag_presentation(effective.as_deref(), context.catalog),
        effective_tag: effective,
        timing: SessionTiming {
            created_ms: parse_iso_ms(&session.created_at),
            sidebar_order_at_ms: session.sidebar_order_at.as_deref().and_then(parse_iso_ms),
            created_at: Some(session.created_at.clone()),
            last_interaction_ms: last_interaction_at.as_deref().and_then(parse_iso_ms),
            waiting_since_ms: attention_entered_ms(session).max(side_chats.since_ms),
            working_started_ms: session.working_started_at.as_deref().and_then(parse_iso_ms),
            snoozed_until_ms: session.snoozed_until.as_deref().and_then(parse_iso_ms),
            quota_resets_at_ms: session.quota_resets_at.as_deref().and_then(parse_iso_ms),
        },
        last_interaction_at,
        last_user_message_at: session.last_user_message_at.clone(),
        session_note,
        favicon_data_url: None,
        has_composer_draft: session.has_composer_draft,
        queued_prompt_count: session
            .queued_user_prompt_count
            .or(session.queued_prompt_count)
            .filter(|count| *count > 0),
        queued_prompt_failed_count: session
            .queued_prompt_failed_count
            .filter(|count| *count > 0),
        delayed_send: delayed,
        close_after_done: close_after_done.cloned(),
        is_generating_first_prompt_title: session.is_generating_first_prompt_title,
        rename_failed_title: session.rename_failed_title.clone(),
        rename_failed_at: session.rename_failed_at.clone(),
        work_in_progress: context
            .store
            .row_work(&key)
            .filter(|work| !work.is_done(lifecycle_state)),
        menu_facts: SessionMenuFacts {
            is_side_chat: session.side_chat_parent_session_id.is_some(),
            agent_name: session
                .agent_name
                .clone()
                .or_else(|| session.agent_id.clone()),
            agent_session_id: session.agent_session_id.clone(),
            session_persistence_provider: session
                .session_persistence_provider
                .as_ref()
                .map(|provider| provider.as_str().to_string()),
            // `sessionPersistenceName` is the zmx or wmx session name, which the projection
            // carries even when it is empty; Copy Details tests it for truthiness.
            session_persistence_name: Some(session.zmx_name.clone()),
            session_routing_id: Some(routing_id),
            raw_display_title: session.display_title.clone(),
            primary_title,
            terminal_title: session.terminal_title.clone(),
            detail: session.subtitle.clone(),
            first_user_message: None,
            branch,
            can_schedule_delayed_send: remote_capable,
            can_toggle_close_after_done: remote_capable,
        },
        is_coordinator,
        is_main_coordinator: session.is_main_coordinator
            && session.coordinator_role.as_deref() == Some("coordinator"),
        is_computers_main: context
            .store
            .loaded(&key.machine)
            .and_then(|loaded| loaded.server_session(&key.project_id, &key.session_id))
            .is_some_and(|own| {
                own.is_main_coordinator && own.coordinator_role.as_deref() == Some("coordinator")
            }),
        last_message: session
            .last_message
            .as_ref()
            .filter(|last| !last.text.is_empty())
            .map(|last| (last.text.clone(), last.at)),
        started_by_coordinator: session.started_by_coordinator,
        coordinator_parent: resolve_coordinator_parent(context.store, &key, session),
        is_lead: session.is_lead,
        lead_linked: session.coordinator_session_id.is_none()
            && session.lead_project_id.is_some()
            && session.lead_session_id.is_some()
            && !(session.is_subworker && session.started_by_coordinator),
        is_subworker: session.is_subworker,
        thread_state: session.coordinator_thread_state.clone(),
        coordinator_remote_threads: session
            .coordinator_remote_threads
            .clone()
            .unwrap_or_default(),
        computer_name: None,
        machine_name: None,
        machine_short_name: None,
        thread_project: None,
        is_out_of_reach: None,
        ghostex_ai_elsewhere: Vec::new(),
        worktree: None,
        agentbox: session
            .agentbox
            .as_ref()
            .map(|agentbox| crate::agentbox::SessionAgentbox {
                provider: agentbox.provider.clone(),
                box_name: agentbox.box_name.clone(),
                provider_label: agentbox.provider_label.clone(),
            }),
        claude_cloud: session.claude_cloud.clone(),
        cloud_box: session
            .cloud_box
            .as_ref()
            .map(crate::cloud_boxes::SessionCloudBoxBadge::from_presentation),
        work: session
            .work
            .as_ref()
            .filter(|_| show_links)
            .map(super::work::SessionWork::from_presentation),
        links: session
            .links
            .as_ref()
            .filter(|_| show_links)
            .map(super::links::SessionLinks::from_presentation)
            .filter(|links| !links.is_empty()),
        forked_from_session_id: session
            .forked_from_session_id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(str::to_string),
        key: Some(key),
    }
}

/// Resolves the row's nesting parent (`coordinator_parent`).
///
/// When a worker is optimistically hidden (closing right now) while its parent coordinator stays
/// visible, a subworker folded under that worker immediately resolves its parent to the visible
/// coordinator so it never flashes to the top level of the sidebar during the round trip before
/// gxserver's atomic `move_subworker` delta arrives. gxserver moves it only to the worker's own
/// coordinator, never to one that stands in for it.
fn resolve_coordinator_parent(
    store: &PresentationStore,
    key: &SessionKey,
    session: &PresentationSession,
) -> Option<SessionKey> {
    if let (Some(project_id), Some(session_id)) = (
        session.coordinator_project_id.as_deref(),
        session.coordinator_session_id.as_deref(),
    ) {
        return Some(SessionKey {
            machine: key.machine.clone(),
            project_id: project_id.to_string(),
            session_id: session_id.to_string(),
        });
    }
    // A lead link (or subworker link) nests the session under its lead/opener the same way
    // (CDXC:LeadLinks 2026-11-20 in server/src/agents/lead_links/mod.rs).
    let (project_id, session_id) = (
        session.lead_project_id.as_deref()?,
        session.lead_session_id.as_deref()?,
    );
    let lead = SessionKey {
        machine: key.machine.clone(),
        project_id: project_id.to_string(),
        session_id: session_id.to_string(),
    };
    if session.is_subworker {
        if let Some(entry) = store.machine(&key.machine) {
            if entry.is_session_hidden(&lead.project_id, &lead.session_id) {
                if let Some(opener_row) = entry
                    .loaded()
                    .and_then(|loaded| loaded.server_session(&lead.project_id, &lead.session_id))
                    .filter(|opener| !opener.coordinator_stands_in)
                {
                    if let (Some(cp), Some(cs)) = (
                        opener_row.coordinator_project_id.as_deref(),
                        opener_row.coordinator_session_id.as_deref(),
                    ) {
                        if !entry.is_session_hidden(cp, cs)
                            && entry
                                .loaded()
                                .and_then(|loaded| loaded.server_session(cp, cs))
                                .is_some_and(|coord| {
                                    coord.lifecycle_state != LifecycleState::Stopped
                                })
                        {
                            return Some(SessionKey {
                                machine: key.machine.clone(),
                                project_id: cp.to_string(),
                                session_id: cs.to_string(),
                            });
                        }
                    }
                }
            }
        }
    }
    Some(lead)
}

#[cfg(test)]
mod agent_icon_tests {
    use super::*;
    use crate::sidebar_view::tags::TagCatalog;

    fn icon(agent: serde_json::Value) -> Option<String> {
        let mut session = serde_json::json!({
            "sessionId": "S1", "projectId": "P1", "groupId": "P1:active", "kind": "agent",
            "surface": "workspace", "zmxName": "S90-P1-S1", "title": "Migration",
            "activity": "idle", "lifecycleState": "running"
        });
        for (key, value) in agent.as_object().unwrap() {
            session[key] = value.clone();
        }
        let session: PresentationSession = serde_json::from_value(session).unwrap();
        let catalog = TagCatalog::default();
        let context = RowContext {
            catalog: &catalog,
            debugging_mode: false,
            always_show_state_tooltip: false,
            session_notes: false,
            session_tags: true,
            show_coordinator_links: false,
            side_chat_needs: &Default::default(),
            store: &Default::default(),
        };
        let key = SessionKey::local("P1", "S1");
        session_row(key, &session, None, None, &context).agent_icon
    }

    #[test]
    fn an_agent_only_named_neon_is_not_neon_hub() {
        for named in ["Neon", "neon"] {
            assert_eq!(icon(serde_json::json!({ "agentName": named })), None);
        }
        for agent in [
            serde_json::json!({ "agentIcon": "neon" }),
            serde_json::json!({ "agentName": "Neon Hub" }),
            serde_json::json!({ "agentId": "neon-hub" }),
        ] {
            assert_eq!(icon(agent.clone()).as_deref(), Some("neon"), "{agent}");
        }
    }
}
