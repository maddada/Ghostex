//! Family f's user actions: the panels, transcript search, the terminal tail, the subagent viewer
//! and Save to Markdown.
//!
//! Panel folds, transcript search, terminal-tail reads and the subagent viewer are pure view
//! state: none of them clears a send error, which is why nothing here touches
//! [`crate::CoreState`].

use ghostex_gx_protocol::snooze::SnoozeFor;
use serde_json::{json, Map, Value};

use crate::action::{ActionKind, UserAction};
use crate::effect::Effect;
use crate::extras::subagent_target::SubagentTarget;
use crate::extras::{panels, save_markdown, search, subagent};
use crate::state::{ChatContext, ChatState};
use crate::wire::ChatRpcMethod;

/// Handles one action family f owns.
///
/// `next_request_id` hands out the core's own monotonic ids; the default [`handle`] passes a
/// counter family a owns, so the same inputs always produce the same ids.
pub fn handle_with_ids(
    state: &mut ChatState,
    action: &UserAction,
    context: &ChatContext,
    mut next_request_id: impl FnMut() -> u64,
) -> Vec<Effect> {
    match action.kind {
        ActionKind::SessionDetailsVisible
        | ActionKind::SessionDetailsRefresh
        | ActionKind::SessionDetailsSection
        | ActionKind::SessionDetailsList
        | ActionKind::SessionDetailsStop
        | ActionKind::SessionDetailsOpen
        | ActionKind::SessionDetailsReloadConnectors
        | ActionKind::StopBackgroundWork => {
            crate::extras::session_details::actions::handle(state, action, context, next_request_id)
        }
        ActionKind::WherePill => {
            crate::extras::where_pill::handle(state, action, &mut next_request_id)
        }
        ActionKind::ToggleBoost
        | ActionKind::SetBoostTab
        | ActionKind::RefreshBoosts
        | ActionKind::SaveAsBoost => {
            crate::extras::boosts::handle(state, action, &mut next_request_id)
        }
        ActionKind::DismissNativeSwitchOffer => {
            if let Some(family) = action.param("family").and_then(Value::as_str) {
                crate::extras::native_switch::handle_dismiss(state, family);
            }
            Vec::new()
        }
        ActionKind::ToggleAgentFleet => {
            state.extras.panels.fleet_open = Some(flag(action, "open"));
            Vec::new()
        }
        ActionKind::ToggleAgentTasks => {
            let collapsed = !flag(action, "open");
            state.extras.panels.tasks_collapsed = collapsed;
            vec![panels::write_tasks_collapsed(collapsed)]
        }
        ActionKind::ToggleAgentTasksCompleted => {
            // `step` is how many "Show more" presses the list has had; 0 is the short form. An
            // older client sends `expanded` instead.
            state.extras.panels.tasks_done_step = action
                .param("step")
                .and_then(Value::as_u64)
                .map_or(u32::from(flag(action, "expanded")), |step| {
                    step.min(u32::MAX as u64) as u32
                });
            Vec::new()
        }
        ActionKind::ToggleBackgroundTasks => {
            state.extras.panels.background_tasks_open = flag(action, "open");
            Vec::new()
        }
        ActionKind::ToggleCoordinatorThreadsMore => {
            let panels = &mut state.extras.panels;
            let step = action.param("step").and_then(Value::as_u64).unwrap_or(0);
            crate::extras::coordinator_threads::set_step(panels, step.min(u32::MAX as u64) as u32);
            crate::extras::coordinator_threads::read_all_threads(
                panels,
                state.session.coordinator_threads.as_deref(),
                next_request_id,
            )
            .into_iter()
            .collect()
        }
        ActionKind::ToggleCoordinatorBoardGroup => {
            crate::extras::coordinator_board::toggle(
                &mut state.extras.panels.board_toggled,
                text(action, "group"),
            );
            Vec::new()
        }
        ActionKind::ShowCoordinatorBoardGroup => {
            crate::extras::coordinator_board::show_group(state, text(action, "group"))
        }
        ActionKind::InsertBoardReference => {
            crate::extras::coordinator_board::insert_reference(&action.params)
        }
        ActionKind::ToggleAutopilot => crate::extras::autopilot::toggle(state, next_request_id()),
        ActionKind::SetAutopilot => crate::extras::autopilot::save(
            state,
            action.params["everywhere"] == true,
            action.params["on"] == true,
            next_request_id(),
        ),
        ActionKind::RunChatExtensionAction => {
            crate::extras::chat_extensions::run(state, action, next_request_id())
        }
        ActionKind::ApplyChatExtensionEffects => {
            crate::extras::chat_extensions::apply_action(state, action, context)
        }
        ActionKind::UndoChatExtension => crate::extras::chat_extensions::undo_action(state, action),
        // A relayed card's "Leave it" names its thread (`autopilot_card::relayed_line`).
        ActionKind::LeaveAutopilotCard if !text(action, "sessionId").is_empty() => {
            crate::extras::autopilot_card::leave_relayed(
                state,
                text(action, "projectId"),
                text(action, "sessionId"),
                text(action, "key"),
                next_request_id(),
            )
        }
        ActionKind::LeaveAutopilotCard => {
            crate::extras::autopilot_card::leave(state, next_request_id())
        }
        ActionKind::SetCoordinatorQualityCollapsed => {
            crate::extras::coordinator_quality::set_collapsed(state, flag(action, "collapsed"))
        }
        ActionKind::SetGbotDeskOpen => {
            crate::extras::gbot_desk::set_open(state, flag(action, "open"))
        }
        ActionKind::SetCollabGuest => crate::extras::collab::set_guest(state, action),
        ActionKind::ResolveCollabMessage => {
            crate::extras::collab::resolve(state, action, next_request_id())
        }
        // A row of the In progress list shows its line of work in the Work panel, the chat staying
        // where it is (`open_questions::show`).
        // A page row in the dock asks how many of the page's questions are answered.
        ActionKind::LoadPageQuestionCounts => crate::extras::work_cards::load_page_counts(
            state,
            text(action, "pageId"),
            next_request_id,
        ),
        // Live page submit lifecycle (Send, Seen/Archive) from floating
        // page window, Catch up embedded page, Files view, web, or phone.
        ActionKind::PageSubmitPending => {
            let page_id = text(action, "pageId").trim().to_ascii_lowercase();
            if page_id.is_empty() {
                return Vec::new();
            }
            let seen_only = flag(action, "seenOnly");
            let at_ms = action.param("atMs").and_then(Value::as_i64);
            let panels = &mut state.extras.panels;
            let was_already_answered = panels
                .pending_page_submits
                .get(&page_id)
                .map(|existing| existing.was_already_answered)
                .unwrap_or_else(|| panels.answered_page_ids.contains(&page_id));
            panels.pending_page_submits.insert(
                page_id.clone(),
                crate::state::PendingPageSubmit {
                    seen_only,
                    in_flight: true,
                    settled: false,
                    at_ms,
                    was_already_answered,
                },
            );
            panels.answered_page_ids.insert(page_id.clone());
            super::inbox_catch_up::pages::sent(state, context, action, &page_id);
            state.core.request_publish();
            state.core.request_render();
            Vec::new()
        }
        ActionKind::PageSubmitSettled => {
            let page_id = text(action, "pageId").trim().to_ascii_lowercase();
            if page_id.is_empty() {
                return Vec::new();
            }
            super::inbox_catch_up::pages::over(state, &page_id, false);
            let panels = &mut state.extras.panels;
            // Some of its questions were left for later: the page waits on the reader again.
            if flag(action, "leftOpen") {
                panels.pending_page_submits.remove(&page_id);
                panels.answered_page_ids.remove(&page_id);
                panels.page_question_counts.remove(&page_id);
                state.core.request_publish();
                state.core.request_render();
                return Vec::new();
            }
            if let Some(entry) = panels.pending_page_submits.get_mut(&page_id) {
                entry.in_flight = false;
                entry.settled = true;
            } else {
                panels.pending_page_submits.insert(
                    page_id.clone(),
                    crate::state::PendingPageSubmit {
                        seen_only: flag(action, "seenOnly"),
                        in_flight: false,
                        settled: true,
                        at_ms: None,
                        was_already_answered: true,
                    },
                );
            }
            panels.answered_page_ids.insert(page_id);
            state.core.request_publish();
            Vec::new()
        }
        ActionKind::PageSubmitFailed => {
            let page_id = text(action, "pageId").trim().to_ascii_lowercase();
            if page_id.is_empty() {
                return Vec::new();
            }
            super::inbox_catch_up::pages::over(state, &page_id, true);
            let panels = &mut state.extras.panels;
            if let Some(entry) = panels.pending_page_submits.remove(&page_id) {
                if !entry.was_already_answered {
                    panels.answered_page_ids.remove(&page_id);
                }
            }
            state.core.request_publish();
            state.core.request_render();
            let error = text(action, "error").trim();
            if error.is_empty() {
                Vec::new()
            } else {
                vec![Effect::Toast {
                    level: "error".to_string(),
                    message: crate::session::error_card::failure_toast_message(
                        "Answers not sent",
                        error,
                    ),
                }]
            }
        }
        ActionKind::InboxAnswer => {
            super::inbox_catch_up::elsewhere::note(state, context, action);
            Vec::new()
        }
        // "Ask for changes" sent from the open page (the window, the Inbox's reader, the web app, the
        // phone): the app that took it says so, and the page is being updated everywhere at once.
        ActionKind::PageChangePending => {
            let id = text(action, "pageId").trim().to_ascii_lowercase();
            if id.is_empty() {
                return Vec::new();
            }
            let title = text(action, "title").trim();
            let update = crate::state::PendingPageUpdate {
                id: id.clone(),
                title: if title.is_empty() { "Live page" } else { title }.to_string(),
                note: text(action, "note").trim().to_string(),
                target_title: String::new(),
                target_state: "sent".to_string(),
                computer_name: None,
                requested_at_ms: action
                    .param("atMs")
                    .and_then(Value::as_i64)
                    .unwrap_or_else(|| context.now_millis()),
                from_page: true,
                in_flight: true,
            };
            state
                .extras
                .panels
                .pending_page_updates
                .insert(id.clone(), update);
            super::inbox_catch_up::pages::sent(state, context, action, &id);
            state.core.request_publish();
            state.core.request_render();
            Vec::new()
        }
        // gxserver has it, and says itself that the page is being updated.
        ActionKind::PageChangeSettled => {
            let id = text(action, "pageId").trim().to_ascii_lowercase();
            super::inbox_catch_up::pages::over(state, &id, false);
            let known = state
                .session
                .resource_index
                .view()
                .page_by_id_ignore_ascii_case(&id)
                .is_some();
            let updates = &mut state.extras.panels.pending_page_updates;
            match updates.get_mut(&id).filter(|update| update.from_page) {
                Some(update) if known => update.in_flight = false,
                Some(_) => {
                    updates.remove(&id);
                }
                None => {}
            }
            state.core.request_publish();
            Vec::new()
        }
        // It could not be sent (or its row was dismissed): the page waits on the user again.
        ActionKind::PageChangeFailed => {
            let id = text(action, "pageId").trim().to_ascii_lowercase();
            super::inbox_catch_up::pages::over(state, &id, true);
            let updates = &mut state.extras.panels.pending_page_updates;
            if updates.get(&id).is_some_and(|update| update.from_page) {
                updates.remove(&id);
            }
            state.core.request_publish();
            state.core.request_render();
            let error = text(action, "error").trim();
            if error.is_empty() {
                return Vec::new();
            }
            vec![Effect::Toast {
                level: "error".to_string(),
                message: crate::session::error_card::failure_toast_message(
                    "Change request not sent",
                    error,
                ),
            }]
        }
        ActionKind::WithdrawPage => {
            let id = text(action, "id")
                .trim()
                .chars()
                .take(64)
                .collect::<String>();
            if id.is_empty() {
                return Vec::new();
            }
            let lower = id.to_ascii_lowercase();
            let title = {
                let raw = text(action, "title").trim();
                if !raw.is_empty() {
                    raw.to_string()
                } else {
                    state
                        .session
                        .resource_index
                        .view()
                        .page_by_id_ignore_ascii_case(&id)
                        .map(|e| e.title.clone())
                        .filter(|t| !t.is_empty())
                        .unwrap_or_else(|| "Live page".to_string())
                }
            };
            let now = context.now_millis();
            let request_id = next_request_id();
            let toast_id = next_request_id();
            let previous = state.extras.panels.pending_page_withdrawals.insert(
                lower.clone(),
                crate::state::PendingPageWithdrawal {
                    id: id.clone(),
                    title,
                    at_ms: now,
                    undo_until_ms: now + WITHDRAW_UNDO_TOAST_MS,
                    undo_token: None,
                    toast_id,
                },
            );
            state.extras.panels.pending_page_updates.remove(&lower);
            state.extras.panels.board_change_requests.insert(
                request_id,
                crate::state::PendingBoardChange::WithdrawPage {
                    id_lower: lower,
                    previous,
                },
            );
            state.core.request_publish();
            state.core.request_render();
            vec![Effect::SendRpc {
                request_id,
                method: ChatRpcMethod::WithdrawVisualPage,
                params: Box::new(json!({ "pageId": id })),
            }]
        }
        ActionKind::UndoWithdrawPage => {
            let id = text(action, "id").trim().to_string();
            if id.is_empty() {
                return Vec::new();
            }
            let lower = id.to_ascii_lowercase();
            let previous = state.extras.panels.pending_page_withdrawals.remove(&lower);
            let undo_token = previous.as_ref().and_then(|p| p.undo_token.clone());
            let request_id = next_request_id();
            state.extras.panels.board_change_requests.insert(
                request_id,
                crate::state::PendingBoardChange::UndoWithdrawPage {
                    id_lower: lower,
                    previous,
                },
            );
            state.core.request_publish();
            state.core.request_render();
            let mut params = json!({ "pageId": id });
            if let Some(token) = undo_token {
                params["undoToken"] = json!(token);
            }
            vec![Effect::SendRpc {
                request_id,
                method: ChatRpcMethod::UndoWithdrawVisualPage,
                params: Box::new(params),
            }]
        }
        ActionKind::TakeBackAnswer | ActionKind::PutAnswerBack => {
            let id = text(action, "id").trim().to_string();
            if id.is_empty() {
                return Vec::new();
            }
            let undo = action.kind == ActionKind::PutAnswerBack;
            let request_id = next_request_id();
            let panels = &mut state.extras.panels;
            panels.taken_back_notice = (!undo).then(|| crate::state::TakenBackNotice {
                id: id.clone(),
                toast_id: request_id,
                until_ms: context.now_millis() + WITHDRAW_UNDO_TOAST_MS,
                done: false,
            });
            panels.board_change_requests.insert(
                request_id,
                crate::state::PendingBoardChange::TakeBack {
                    id: id.clone(),
                    undo,
                },
            );
            state.core.request_publish();
            let params = if undo {
                json!({ "pageId": id, "undo": true })
            } else {
                json!({ "pageId": id })
            };
            vec![Effect::SendRpc {
                request_id,
                method: ChatRpcMethod::TakeBackVisualPageAnswers,
                params: Box::new(params),
            }]
        }
        ActionKind::RequestPageChanges => {
            let id = text(action, "id")
                .trim()
                .chars()
                .take(64)
                .collect::<String>();
            let note = {
                let raw = text(action, "text").trim();
                if !raw.is_empty() {
                    raw.to_string()
                } else {
                    text(action, "note").trim().to_string()
                }
            };
            if id.is_empty() || note.is_empty() {
                return Vec::new();
            }
            let lower = id.to_ascii_lowercase();
            let title = {
                let raw = text(action, "title").trim();
                if !raw.is_empty() {
                    raw.to_string()
                } else {
                    state
                        .session
                        .resource_index
                        .view()
                        .page_by_id_ignore_ascii_case(&id)
                        .map(|e| e.title.clone())
                        .filter(|t| !t.is_empty())
                        .unwrap_or_else(|| "Live page".to_string())
                }
            };
            let target_title = text(action, "targetTitle").trim().to_string();
            let now = context.now_millis();
            let request_id = next_request_id();
            let previous = state.extras.panels.pending_page_updates.insert(
                lower.clone(),
                crate::state::PendingPageUpdate {
                    id: id.clone(),
                    title,
                    note: note.clone(),
                    target_title,
                    target_state: "sent".to_string(),
                    computer_name: None,
                    requested_at_ms: now,
                    from_page: false,
                    in_flight: false,
                },
            );
            state.extras.panels.board_change_requests.insert(
                request_id,
                crate::state::PendingBoardChange::RequestPageChanges {
                    id_lower: lower,
                    previous,
                },
            );
            state.core.request_publish();
            state.core.request_render();
            vec![Effect::SendRpc {
                request_id,
                method: ChatRpcMethod::RequestVisualPageChanges,
                params: Box::new(json!({ "pageId": id, "note": note })),
            }]
        }
        ActionKind::JumpToWorkCard => {
            crate::extras::coordinator_board::focus_row(state, text(action, "key"))
        }
        // The line at the top of the Work panel, rewritten by the user with a click: shown at once
        // (work_source.rs `save_topic`).
        ActionKind::SetWorkTopic => {
            let words = text(action, "text").to_string();
            vec![crate::extras::work_source::save_topic(
                state,
                &words,
                next_request_id(),
            )]
        }
        // The Inbox's Being built list: open it, close it, Drop or Restart a page (being_built.rs).
        ActionKind::BeingBuilt => {
            crate::extras::being_built::handle(state, context, &action.params, &mut next_request_id)
        }
        // The Inbox's Suggestions: every one of them put in the queue.
        ActionKind::InboxStatuses if text(action, "op") == "queueAll" => {
            crate::extras::suggestion_queue::queue_all(
                state,
                context,
                &action.params,
                &mut next_request_id,
            )
        }
        // What a row of the Inbox does, which gxserver runs too (inbox_actions.rs).
        ActionKind::InboxStatuses
        | ActionKind::SnoozeWorkAsk
        | ActionKind::UnsnoozeWorkAsk
        | ActionKind::InboxPings
        | ActionKind::MarkAllInboxRead
        | ActionKind::MarkInboxUnread
        | ActionKind::CoordinatorBoardAnswer
        | ActionKind::AnswerRelayedApproval
        | ActionKind::DismissThreadCard => {
            crate::extras::inbox_actions::press(state, action, context, &mut next_request_id)
        }
        // Only what the document carries changes (inbox_search.rs).
        ActionKind::InboxSearch => {
            state.extras.panels.inbox_search = flag(action, "open");
            Vec::new()
        }
        ActionKind::InboxReview => {
            crate::extras::inbox_review::handle(state, &action.params, next_request_id())
        }
        // Catch up: one status at a time, then each ask (inbox_catch_up.rs).
        ActionKind::InboxCatchUp => {
            crate::extras::inbox_catch_up::handle(state, context, &action.params)
        }
        ActionKind::RunNeedsYouCommand => {
            crate::extras::needs_you_command::handle_run(state, action, next_request_id())
        }
        ActionKind::StopNeedsYouCommand => {
            crate::extras::needs_you_command::handle_stop(state, action, next_request_id())
        }
        ActionKind::OpenConnectStep => {
            crate::extras::connect_card::handle_open(state, action, next_request_id())
        }
        // A dock row's "Show in chat": scrolls to the reply of the turn that asked or changed it,
        // only because the reader pressed it (work_cards/questions.rs `show_in_chat`).
        ActionKind::ShowInChat => {
            if crate::questions::open_questions::jump_to_row(
                state,
                context,
                text(action, "messageId"),
                text(action, "target"),
                None,
            ) {
                Vec::new()
            } else {
                vec![crate::effect::Effect::Toast {
                    level: "info".to_string(),
                    message:
                        "That reply isn't loaded. Scroll up to load older messages, then try again."
                            .to_string(),
                }]
            }
        }
        // The dock hidden (the phone's x; the computer's header collapses it), and shown again
        // (the phone's Work pill, the computer's header, or something new).
        ActionKind::HideWorkDock => {
            let mut keys = crate::extras::work_cards::dock_row_keys(state, context);
            keys.extend(crate::extras::dock_stack::keys(state, context));
            state.extras.panels.work_dock_hidden = Some(keys);
            state.core.request_publish();
            Vec::new()
        }
        ActionKind::ShowWorkDock => {
            state.extras.panels.work_dock_hidden = None;
            state.core.request_publish();
            Vec::new()
        }
        // Reply and Change my answer on a Recent row (recent_menu.rs).
        ActionKind::RecentReply => {
            crate::extras::recent_menu::send(state, context, action, next_request_id())
        }
        // The toast's Undo: everything that press cleared comes back, and gxserver forgets the
        // names it was going to tell the agent, so an undone press is never told.
        ActionKind::UndoMarkAllInboxRead => {
            // An Undo names the press it undoes; one from an older toast, after a newer press
            // replaced the kept undo, does nothing rather than undo the newer press.
            let asked = action.params.get("id").and_then(Value::as_u64);
            if asked.is_some_and(|asked| {
                state
                    .extras
                    .panels
                    .last_mark_all_read
                    .as_ref()
                    .map(|undo| undo.id)
                    != Some(asked)
            }) {
                return Vec::new();
            }
            let Some(undo) = state.extras.panels.last_mark_all_read.take() else {
                return Vec::new();
            };
            let mut effects = Vec::new();
            effects.extend(crate::extras::inbox_review::undo_approve(
                state,
                &undo.approval,
                next_request_id(),
            ));
            effects.extend(crate::extras::inbox_pings::mark_keys_unread(
                state,
                &undo.ping_keys,
                next_request_id(),
            ));
            for (id, name) in &undo.pages {
                effects.extend(crate::questions::later::restore(state, id, Some(name)));
            }
            for id in &undo.status_ids {
                effects.extend(crate::extras::inbox_statuses::mark_note_seen(
                    state,
                    id,
                    false,
                    next_request_id(),
                ));
            }
            for tag in &undo.todo_tags {
                let key = format!("needs-you:{tag}");
                let previous_answer = state.extras.panels.board_answers.remove(&key);
                let previous_version = state.extras.panels.board_answer_versions.remove(&key);
                let request_id = next_request_id();
                state.extras.panels.board_change_requests.insert(
                    request_id,
                    crate::state::PendingBoardChange::ReopenTodo {
                        key,
                        previous_answer,
                        previous_version,
                    },
                );
                effects.push(crate::effect::Effect::SendRpc {
                    request_id,
                    method: crate::wire::ChatRpcMethod::CoordinatorBoard,
                    params: Box::new(json!({
                        "projectId": state.identity.project_id,
                        "sessionId": state.identity.session_id,
                        "op": "restore",
                        "item": tag,
                    })),
                });
            }
            state.core.request_publish();
            effects
        }
        ActionKind::CoordinatorBoardChange => {
            crate::extras::coordinator_board::change(state, &action.params, next_request_id())
                .into_iter()
                .collect()
        }
        ActionKind::CoordinatorBoardMore => {
            crate::extras::coordinator_board::toggle(
                &mut state.extras.panels.board_expanded,
                text(action, "group"),
            );
            Vec::new()
        }
        // gxserver resumes a closed thread first; the host's focus follows its answer.
        ActionKind::OpenCoordinatorThread => {
            let mut effect = crate::extras::coordinator_threads::open_thread(
                &mut state.extras.panels,
                text(action, "serverId"),
                text(action, "projectId"),
                text(action, "sessionId"),
                next_request_id(),
            );
            let visit = crate::extras::inbox_sender::visit_of(action);
            // Opened to be read: gxserver leaves a closed one asleep.
            if let (true, Some(Effect::SendRpc { params, .. })) =
                (visit["read"] == true, effect.as_mut())
            {
                params["read"] = json!(true);
            }
            state.extras.panels.threads_open_visit = visit;
            effect.into_iter().collect()
        }

        ActionKind::OpenSideChat => {
            crate::extras::side_chats::open(text(action, "projectId"), text(action, "sessionId"))
                .into_iter()
                .collect()
        }
        ActionKind::BringBackSideChat | ActionKind::DeleteSideChat => {
            let target = action
                .param("sessionId")
                .and_then(Value::as_str)
                .map(str::to_string);
            let call = if action.kind == ActionKind::BringBackSideChat {
                crate::extras::side_chats::SideChatCall::BringBack(target)
            } else {
                crate::extras::side_chats::SideChatCall::Delete(target)
            };
            vec![crate::extras::side_chats::call(
                &mut state.extras.panels,
                call,
                next_request_id(),
            )]
        }

        ActionKind::AnswerSecretRequest => {
            crate::extras::secret_requests::answer(state, action, next_request_id())
                .into_iter()
                .collect()
        }
        ActionKind::AnswerOwnerAsk => crate::extras::owner_asks::answer(state, action)
            .into_iter()
            .collect(),
        ActionKind::OwnerAskSettled => {
            crate::extras::owner_asks::settled(state, action);
            Vec::new()
        }
        ActionKind::ComposerCard
            if action.param("card").and_then(Value::as_str)
                == Some(crate::extras::chat_extensions::REPLACE_CARD) =>
        {
            crate::extras::chat_extensions::card_action(state, action, context)
        }
        ActionKind::ComposerCard
            if action
                .param("card")
                .and_then(Value::as_str)
                .is_some_and(crate::extras::chat_move::is_card) =>
        {
            crate::extras::chat_move::card_action(state, text(action, "card"), text(action, "do"))
        }
        ActionKind::ComposerCard
            if action
                .param("card")
                .and_then(Value::as_str)
                .is_some_and(crate::menus::chat_switch::is_card) =>
        {
            crate::menus::chat_switch::card_action(state, text(action, "card"), text(action, "do"))
        }
        ActionKind::ComposerCard => {
            crate::extras::composer_cards::act(state, action, next_request_id())
                .into_iter()
                .collect()
        }

        ActionKind::SearchOpen => {
            let query = action.param("query").and_then(Value::as_str);
            let message = action.param("messageId").and_then(Value::as_str);
            search::open_with_query(&mut state.extras.search, query, message);
            Vec::new()
        }
        ActionKind::SearchClose => {
            search::close(&mut state.extras.search);
            Vec::new()
        }
        ActionKind::SearchQuery => {
            search::set_query(&mut state.extras.search, text(action, "query"));
            Vec::new()
        }
        ActionKind::SearchNext => search::navigate(state, 1, context),
        ActionKind::SearchPrevious => search::navigate(state, -1, context),
        ActionKind::SearchFolds => {
            search::set_folds(&mut state.extras.search, &action.params);
            Vec::new()
        }

        ActionKind::TerminalTailHover => {
            if state.session.is_native() {
                return Vec::new();
            }
            let request_id = next_request_id();
            state.extras.terminal_tail.hover_request = Some(request_id);
            vec![read_terminal_tail(request_id)]
        }
        ActionKind::TerminalTailToggle => {
            let tail = &mut state.extras.terminal_tail;
            if tail.notice_open {
                tail.notice_open = false;
                return Vec::new();
            }
            // Re-read on every expand: the whole point is the CURRENT screen, and by the time a
            // user re-opens it they have usually just tried something.
            tail.notice_open = true;
            tail.notice_loading = true;
            tail.notice_error = None;
            let request_id = next_request_id();
            tail.notice_request = Some(request_id);
            vec![read_terminal_tail(request_id)]
        }

        ActionKind::CopyReport => {
            crate::extras::report::request(&mut state.extras.terminal_tail, next_request_id())
        }

        ActionKind::OpenSubagent => {
            let Some(selector) = label(action, "selector") else {
                return Vec::new();
            };
            let target = SubagentTarget {
                name: label(action, "name").unwrap_or_else(|| selector.clone()),
                agent_type: label(action, "agentType"),
                task: label(action, "task"),
                model: label(action, "model"),
                effort: label(action, "effort"),
                selector,
            };
            subagent::open(&mut state.extras.subagent, target, next_request_id())
        }
        ActionKind::SubagentBack => subagent::back(&mut state.extras.subagent, next_request_id()),
        ActionKind::SubagentClose => subagent::close(&mut state.extras.subagent, next_request_id()),
        ActionKind::SubagentRetry => {
            subagent::request(&mut state.extras.subagent, false, next_request_id())
        }
        ActionKind::SubagentLoadEarlier => {
            subagent::request(&mut state.extras.subagent, true, next_request_id())
        }

        ActionKind::MarkdownSaveOpen => save_markdown::open(
            &mut state.extras.save_markdown,
            state.core.title.as_deref().unwrap_or_default(),
            text(action, "markdown"),
            context,
            next_request_id(),
        ),
        ActionKind::MarkdownSaveFolder => {
            save_markdown::set_folder(&mut state.extras.save_markdown, text(action, "value"));
            Vec::new()
        }
        ActionKind::MarkdownSaveName => {
            save_markdown::set_file_name(&mut state.extras.save_markdown, text(action, "value"));
            Vec::new()
        }
        ActionKind::MarkdownSaveCancel => {
            save_markdown::close(&mut state.extras.save_markdown);
            Vec::new()
        }
        ActionKind::MarkdownSaveSubmit => {
            save_markdown::submit(&mut state.extras.save_markdown, next_request_id())
        }

        _ => Vec::new(),
    }
}

/// Handles one action family f owns, with ids drawn from the core's one allocator.
///
/// The counter is taken out of [`crate::CoreState`] for the call and written back afterwards,
/// which is how a `&mut ChatState` and an id source live in the same expression. It is the same
/// counter every other family draws from, so [`crate::Event::RpcSettled`] routes by id alone with
/// no chance of two families claiming the same one.
pub fn handle(state: &mut ChatState, action: &UserAction, context: &ChatContext) -> Vec<Effect> {
    let mut next = state.core.next_request_id;
    let effects = handle_with_ids(state, action, context, || {
        next += 1;
        next
    });
    state.core.next_request_id = next;
    effects
}

/// `POST /api/readSessionTerminalTail`.
pub(crate) fn read_terminal_tail(request_id: u64) -> Effect {
    Effect::SendRpc {
        request_id,
        method: ChatRpcMethod::ReadSessionTerminalTail,
        params: Box::new(json!({})),
    }
}

/// Snoozes work ask or to-do `key` (`item`, `ask`) for `length`: out of the dock and the counts
/// at once, until gxserver's `snoozedUntil` agrees (server/src/coordinators/work.rs `snooze`).
/// A card's Snooze and the Pings header's Snooze all both send it (extras/inbox_pings.rs).
pub(crate) fn snooze_work_ask(
    state: &mut ChatState,
    context: &ChatContext,
    key: &str,
    item: &str,
    ask: &str,
    length: SnoozeFor,
    request_id: u64,
) -> Option<Effect> {
    if key.is_empty() {
        return None;
    }
    let now_ms = context.now_millis();
    let until = match length.ends_at(now_ms) {
        Ok(until) => until,
        Err(message) => return Some(snooze_refused(message)),
    };
    if state
        .extras
        .panels
        .work_snoozed
        .get(key)
        .is_some_and(|entry| entry.in_flight && entry.until_ms.is_some())
    {
        return None;
    }
    let (version, server_until) = crate::extras::work_cards::ask_snooze_meta(state, key);
    let previous = state.extras.panels.work_snoozed.insert(
        key.to_string(),
        crate::state::WorkSnoozeEntry {
            op_id: request_id,
            until_ms: Some(until),
            version,
            replaced_server_until: server_until,
            in_flight: true,
        },
    );
    state.extras.panels.board_change_requests.insert(
        request_id,
        crate::state::PendingBoardChange::SnoozeWorkAsk {
            key: key.to_string(),
            previous,
        },
    );
    state.core.request_publish();
    let mut params = Map::from_iter([
        ("projectId".to_string(), json!(state.identity.project_id)),
        ("sessionId".to_string(), json!(state.identity.session_id)),
        ("op".to_string(), json!("snooze")),
        ("item".to_string(), json!(item)),
        ("ask".to_string(), json!(ask)),
    ]);
    length.write(&mut params, now_ms);
    Some(Effect::SendRpc {
        request_id,
        method: ChatRpcMethod::CoordinatorBoard,
        params: Box::new(Value::Object(params)),
    })
}

/// A Custom… end that passed before it was sent (or is too far off): nothing is snoozed.
pub(crate) fn snooze_refused(message: &str) -> Effect {
    Effect::Toast {
        level: "error".to_string(),
        message: crate::session::error_card::failure_toast_message("Not snoozed", message),
    }
}

/// `unsnoozeWorkAsk {key, item, ask}`: a snoozed work ask is back now.
pub(crate) fn unsnooze_work_ask(
    state: &mut ChatState,
    action: &UserAction,
    request_id: u64,
) -> Option<Effect> {
    let key = text(action, "key").to_string();
    let waking = (state.extras.panels.work_snoozed.get(&key))
        .is_some_and(|entry| entry.in_flight && entry.until_ms.is_none());
    if key.is_empty() || waking {
        return None;
    }
    let (version, server_until) = crate::extras::work_cards::ask_snooze_meta(state, &key);
    let previous = state.extras.panels.work_snoozed.insert(
        key.clone(),
        crate::state::WorkSnoozeEntry {
            op_id: request_id,
            until_ms: None,
            version,
            replaced_server_until: server_until,
            in_flight: true,
        },
    );
    state.extras.panels.board_change_requests.insert(
        request_id,
        crate::state::PendingBoardChange::UnsnoozeWorkAsk { key, previous },
    );
    state.core.request_publish();
    Some(Effect::SendRpc {
        request_id,
        method: ChatRpcMethod::CoordinatorBoard,
        params: Box::new(json!({
            "projectId": state.identity.project_id,
            "sessionId": state.identity.session_id,
            "op": "unsnooze",
            "item": text(action, "item"),
            "ask": text(action, "ask"),
        })),
    })
}

/// `command.<name> === true`, which is how every one of these folds is sent.
pub(super) fn flag(action: &UserAction, name: &str) -> bool {
    action.param(name) == Some(&Value::Bool(true))
}

/// `command.<name> ?? ''`.
pub(super) fn text<'a>(action: &'a UserAction, name: &str) -> &'a str {
    action
        .param(name)
        .and_then(Value::as_str)
        .unwrap_or_default()
}

/// `label`: a non-blank string, kept untrimmed the way the viewer's own reader does.
fn label(action: &UserAction, name: &str) -> Option<String> {
    let value = action.param(name)?.as_str()?;
    (!crate::extras::agent_tasks::js_trim(value).is_empty()).then(|| value.to_string())
}

/// How long a Seen, Dismiss or Clear Inbox press can be undone: the renderers show its toast
/// for the time that is left (work_cards/dock.rs `undoToast`).
pub(crate) const UNDO_TOAST_MS: i64 = 8_000;

/// The same, or longer when Unsend is set to longer.
pub(crate) fn quiet_undo_ms(context: &ChatContext) -> i64 {
    UNDO_TOAST_MS.max(context.undo_ms.unwrap_or_default() as i64)
}

/// Offers the Undo of a press that took the statuses `status_ids` off the list, in place of the one
/// before.
pub(super) fn offer_undo(
    state: &mut ChatState,
    context: &ChatContext,
    id: u64,
    label: String,
    status_ids: Vec<String>,
) {
    state.extras.panels.last_mark_all_read = Some(crate::state::MarkAllReadUndo {
        id,
        pages: Vec::new(),
        todo_tags: Vec::new(),
        status_ids,
        ping_keys: Vec::new(),
        approval: String::new(),
        label,
        expires_at_ms: context.now_millis() + quiet_undo_ms(context),
    });
    state.core.request_publish();
}
/// How long a user-initiated "Withdraw page" can be undone before the agent is told.
pub(crate) const WITHDRAW_UNDO_TOAST_MS: i64 = 10_000;

/// "Approved 3", or plain "Approved" for one.
pub(crate) fn approved_label(count: usize) -> String {
    if count == 1 {
        "Approved".to_string()
    } else {
        format!("Approved {count}")
    }
}
