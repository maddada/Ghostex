//! Family f's part of the document: the panels, the working strip, the terminal tail, the subagent
//! viewer, transcript search, the Save to Markdown sheet, the empty state and the loading stage.

use ghostex_gx_protocol::agent_presets::NEON_HUB_ICON;
use ghostex_gx_protocol::Tri;
use serde_json::Value;

use crate::document::{Document, NewSessionWelcome};
use crate::extras::welcome::{
    chat_agent_name, empty_state_copy, is_neon_hub_chat, loading_notice, new_session_welcome_title,
    shows_new_session_welcome, welcome_agent_icon,
};
use crate::extras::{
    chat_pills, coordinator_threads, panels, relayed_approvals, save_markdown, search,
    secret_requests, side_chats, subagent, terminal_tail, working_card, working_strip,
};
use crate::state::{ChatContext, ChatState};

/// Writes family f's keys into `into`.
///
/// `agentFleet`, `agentTasks` and `terminalActivity` are folded by family a and cleared by any
/// frame that can carry them and does not; the strips and panels here are their projections and
/// are never gated on `working`, because subagents outlive the turn that spawned them.
pub fn document(state: &ChatState, context: &ChatContext, into: &mut Document) {
    let board = crate::document::SharedValue::from(crate::extras::coordinator_board::project(
        state, context,
    ));
    document_with_board(state, context, into, board);
}

/// [`document`] with the coordinator's board already projected (`coordinator_board::project_kept`).
pub fn document_with_board(
    state: &ChatState,
    context: &ChatContext,
    into: &mut Document,
    board: crate::document::SharedValue,
) {
    let extras = &state.extras;
    into.terminal_activity = tri(state.session.terminal_activity.clone());
    into.agent_fleet = tri(crate::extras::agent_fleet::shown_agent_fleet(state));
    into.agent_tasks = tri(state.session.agent_tasks.clone());
    into.native_switch = crate::extras::native_switch::project(state);

    let (fleet_strip, tasks_panel, _) = panels::project(state, context);
    let threads_panel = coordinator_threads::project(
        state.session.coordinator_threads.as_deref(),
        extras.panels.threads_step,
        extras.panels.threads_all.as_ref().map(|(_, rows)| rows),
        &state.transcript_view.session_directory,
    );

    let working = crate::session::working::presents_working(state);
    into.working_strip = working_strip::working_strip(state, context, working);
    // Background tasks are the Background pill's menu, not a card on the working strip.
    let background = into
        .working_strip
        .presentation
        .as_mut()
        .and_then(Value::as_object_mut)
        .and_then(|presentation| presentation.remove("backgroundTasks"))
        .unwrap_or(Value::Null);
    if !background.is_null() {
        into.working_strip.presentation = None;
    }
    // The Session details panel on screen lists the tasks, so the Tasks pill steps aside.
    let tasks_in_session_details =
        crate::extras::session_details::settle::enabled(state) && extras.session_details.visible;
    into.chat_pills = chat_pills::chat_pills(
        &into.open_questions,
        &threads_panel,
        &tasks_panel,
        &fleet_strip,
        &background,
        tasks_in_session_details,
    );
    // The Board pill leads the core's pills, ahead of Resources (the renderers' ? pill sits
    // before it).
    //
    // CDXC:Coordinators 2026-11-06 DECISION:
    // User, of the strip reading "Resources 605 · Board · Workers · Stashed": "i asked u to swap the
    // placement of board and resources pills here, pls do it". Order: ?, Board, Resources, Workers.
    // This is the one place the order is set, so the desktop, the web build and the phone follow.
    // CDXC:Coordinators 2026-11-10 DECISION:
    // User, of a coordinator chat showing the same state six times (a card and an In progress row
    // under the reply, a status line above the box, the Work pill and the panel): "This is a mess
    // man. we need something more cohesive. wtf is this?", then "Maybe we don't actually need the
    // In progress card inside the chat transcript since we have it in the work sidebar. let's have
    // it as a pill instead." The Work pill is the one place for the counts, in words while the row
    // has room ("Work · 4 need you · 7 in progress", `pill`); above the box only the cards he must
    // act on (`work_cards::dock`); under a reply one quiet line.
    if let Some(pill) = crate::extras::coordinator_board::pill(&board) {
        into.chat_pills.insert(0, pill);
        // Blocked, before the Board pill (just after the renderers' ? pill), while anything is
        // blocked.
        if let Some(blocked) = crate::extras::coordinator_board::blocked_pill(&board) {
            into.chat_pills.insert(0, blocked);
        }
    }
    into.coordinator_board = Tri::Value(board);
    // Autopilot's switch, after the coordinator's pills (a session's own while Autopilot is on).
    into.chat_pills
        .extend(crate::extras::autopilot::pill(state));
    // The phone's Share pill (the desktop has the header's Share button).
    into.chat_pills.extend(crate::extras::collab::pill(state));
    // The Extensions pill: script extensions' chat box actions (`chat_extensions.rs`).
    into.chat_pills
        .extend(crate::extras::chat_extensions::pill(state));
    into.chat_extension_slots = crate::extras::chat_extensions::slots(state);
    into.chat_extension_busy = crate::extras::chat_extensions::busy(state);
    into.chat_extension_undo = crate::extras::chat_extensions::undo(state, context);
    let side_chats_panel = side_chats::project(state.session.side_chats.as_ref());
    if let Some(pill) = side_chats::pill(&side_chats_panel) {
        into.chat_pills.insert(0, pill);
    }
    // The Needs you pill leads the panel pills while a thread's relayed card waits on the user.
    let approvals = relayed_approvals::project(state, context);
    if let Some(pill) = relayed_approvals::pill(&approvals) {
        into.chat_pills.insert(0, pill);
    }
    // The Low effort warning comes first of all, right after the renderers' History pill
    // (coordinator_quality.rs has the user's words).
    into.chat_pills
        .splice(0..0, crate::extras::coordinator_quality::pill(state));
    into.relayed_approvals = Tri::Value(approvals);
    into.chat_pills.extend(chat_pills::stashed_pill(
        state.composer.chrome.stashed_prompt_count(),
    ));
    let unconfirmed = crate::extras::saved_copy::unconfirmed(state);
    if unconfirmed {
        into.chat_pills
            .retain(|pill| crate::extras::saved_copy::true_from_a_copy(&pill.id));
    }
    // The device's default view level can arrive before this chat's own pick does (the boot read),
    // so the chip waits for it instead of naming the default.
    into.view_chips = if state.core.controller_started {
        chat_pills::view_chips(crate::transcript::view_level::view_level(
            &state.transcript_view,
        ))
    } else {
        Vec::new()
    };
    into.view_chips
        .extend(crate::transcript::quiet_view::view_chip(state));
    into.working_card = working_card::working_card(state, &into.working_strip, &into.chat_pills);
    into.agent_fleet_strip = Tri::Value(fleet_strip);
    into.agent_tasks_panel = Tri::Value(tasks_panel);
    into.coordinator_threads_panel = Tri::Value(threads_panel);
    into.side_chats_panel = Tri::Value(side_chats_panel);
    into.can_attach_secret = Tri::Value(state.session.can_attach_secret);
    into.secret_requests = Tri::Value(secret_requests::project(state));
    into.composer_cards = Tri::Value(crate::extras::composer_cards::project(state, context));
    into.coordinator_control = Tri::Value(Value::Bool(coordinator_threads::is_coordinator(
        state.session.coordinator_threads.as_deref(),
    )));
    into.coordinator_v2 = Tri::Value(
        state
            .session
            .coordinator_threads
            .as_deref()
            .filter(|_| !unconfirmed)
            .and_then(|threads| threads.get("v2Upgrade"))
            .filter(|value| value.is_object())
            .cloned()
            .unwrap_or(Value::Null),
    );
    into.collab = Tri::Value(crate::extras::collab::project(state));
    // The approval waiting on the agent is a dock row, so its card steps aside; answered ones
    // settle in the dock too (`dock_approvals`).
    into.approval_in_dock = crate::extras::dock_approvals::in_dock(state);
    into.inbox_reply_in_chat = state.core.inbox_reply_in_chat;
    into.agent_message_bubbles = crate::extras::agent_message_bubbles::is_worker_thread(
        &state.transcript_view.session_directory,
        &state.identity.project_id,
        &state.identity.session_id,
    );
    into.side_chat_of = Tri::Value(side_chats::bar(
        state.session.side_chat_of.as_ref(),
        &state.identity.project_id,
        &state.transcript_view.session_directory,
    ));
    into.background_tasks_panel = Tri::Value(background);
    into.terminal_tail = if state.session.is_native() {
        crate::document::TerminalTail::default()
    } else {
        terminal_tail::project(&extras.terminal_tail)
    };
    into.subagent = Tri::Value(subagent::project(state));
    into.transcript_search = Tri::Value(search::project(&extras.search));
    into.save_markdown = Tri::Value(save_markdown::project(&extras.save_markdown));
    // The menus family projected the context meter first (`document::assemble`).
    let meter = match &into.context_meter {
        Tri::Value(meter) => Some(meter),
        _ => None,
    };
    into.session_details =
        crate::extras::session_details::document::document(state, context, meter);
    into.where_pill = crate::extras::where_pill::document(state);

    // The copy comes from the view, not the agent status, as React picked it.
    let view_kind = into.view.kind.as_str();
    into.empty_state = empty_state_copy(
        if view_kind == "ready" {
            "empty"
        } else {
            view_kind
        },
        state.session.agent.as_deref(),
    );
    /*
    The new-session welcome, projected for the native chat the same way React rendered it: a
    `starting` or `empty` transcript greets the user with the agent mark and headline instead of
    falling through to the `emptyState` loading copy.
    */
    // A sleeping Cloud Box's session is not a new one: with nothing cached it says why the
    // conversation is not shown, instead of greeting (`session/cloud_box.rs`).
    let box_asleep = state.session.cloud_box_asleep;
    if box_asleep {
        into.empty_state = crate::session::cloud_box::asleep_empty_state();
    }
    // The one-time Boosts callout shows only in a chat with no messages sent yet; once the first
    // message is sent it steps away without marking the hint dismissed forever.
    let no_messages_yet = !box_asleep
        && shows_new_session_welcome(view_kind)
        && state.messages.list.is_empty()
        && state.messages.composed.is_empty()
        && state.pending.sends.is_empty()
        && state.composer.submitting.is_none()
        && state.composer.waiting.is_empty()
        && !state.messages.has_more
        && state
            .session
            .queue_prompts
            .as_deref()
            .is_none_or(<[_]>::is_empty);
    into.boosts = crate::extras::boosts::document(state, no_messages_yet);
    let show_welcome = !box_asleep
        && (shows_new_session_welcome(view_kind)
            || (view_kind == "loading" && state.session.available_agents.is_some()));
    into.new_session_welcome = show_welcome.then(|| {
        let agent_name = chat_agent_name(state, state.session.agent.as_deref());
        NewSessionWelcome {
            // CDXC:Coordinators 2026-09-30 WHY: a new coordinator's first screen says what it is for; the generic "What should we build with Claude?" hides that this agent hands the work to threads.
            title: if coordinator_threads::is_chief(state.session.coordinator_threads.as_deref()) {
                // Ask Ghostex AI draws its own card (chief_welcome.rs); this title is only what an
                // older renderer without that card shows, and `show_title` hides it there.
                "Ask Ghostex AI about Ghostex or any of your agents.".to_string()
            } else if coordinator_threads::is_coordinator(
                state.session.coordinator_threads.as_deref(),
            ) {
                "What should this coordinator work on?".to_string()
            } else {
                new_session_welcome_title(agent_name.as_deref())
            },
            icon: welcome_agent_icon(
                state.session.agent.as_deref(),
                is_neon_hub_chat(state).then_some(NEON_HUB_ICON),
            ),
            // The welcome drops its headline once a notice or question card takes the space below
            // it; both cards are family c's, so the flag reads their published state. Ask Ghostex
            // AI's card replaces the headline and the tips, which follow this flag.
            show_title: !bottom_card_visible(into)
                && !coordinator_threads::is_chief(state.session.coordinator_threads.as_deref()),
            agent_name,
        }
    });
    // Ask Ghostex AI's welcome card (chief_welcome.rs), while its chat shows the welcome.
    into.chief_welcome = show_welcome
        .then(|| state.session.coordinator_threads.as_deref())
        .flatten()
        .filter(|threads| coordinator_threads::is_chief(Some(threads)))
        .map(|threads| {
            crate::extras::chief_welcome::build(threads.get("chiefWelcome").unwrap_or(&Value::Null))
        });
    // A GBot chat's desk (gbot_desk.rs).
    into.gbot_desk = crate::extras::gbot_desk::build(state);
    into.loading_stage =
        (view_kind == "loading" && !show_welcome).then(|| extras.loading_stage.clone());
    // CDXC:SessionChat 2026-10-08 in `session/constants.rs`: while Ghostex's service is not
    // answering, the hold draws the skeleton rows and says nothing; the core is retrying.
    let unreachable = state.messages.unreachable_since_ms.is_some();
    into.transcript_skeleton = into.loading_stage.is_some() && unreachable;
    into.loading_notice = into
        .loading_stage
        .as_deref()
        .filter(|_| !unreachable)
        .and_then(loading_notice);
    into.saved_copy = into
        .loading_stage
        .is_none()
        .then(|| crate::extras::saved_copy::notice(state, context))
        .flatten();
}

/// A notice or a question card is on screen, which is what the welcome gives its headline up for.
fn bottom_card_visible(document: &Document) -> bool {
    document.notice_visible || document.question_card.visible
}

/// `undefined` versus `null`: an absent value is a key the producer left out.
fn tri(value: Option<Value>) -> Tri<Value> {
    match value {
        Some(value) => Tri::Value(value),
        None => Tri::Null,
    }
}
