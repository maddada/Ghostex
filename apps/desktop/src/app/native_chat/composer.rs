use super::composer_rows::{
    BUTTON_SIZE, COMPOSER_RADIUS, CONTROLS_GAP, EXPAND_ROOM, EXPAND_SIZE, FIELD_PAD_RIGHT, PAD,
    PAD_TOP, ROW_GAP, SCROLLBAR_EDGE, TEXT_INSET,
};
use super::{
    appearance::{ChatAppearance, ChatFilledButton as _},
    state::NativeChatView,
    transcript::text,
};
use crate::app::native_chat::cursor::ChatCursor as _;
use gpui::StatefulInteractiveElement;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _,
    Window, div, px,
};
use gpui_component::input::Textarea;
use serde_json::{Value, json};

impl NativeChatView {
    pub(crate) fn icon_command(
        &self,
        id: &'static str,
        label: &'static str,
        icon: &'static str,
        command: Value,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        div()
            .id(id)
            .role(gpui::Role::Button)
            .aria_label(label)
            .chat_cursor_pointer()
            .size(px(24.0 * p.scale))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(5.0 * p.scale))
            .hover(|style| style.bg(p.border))
            .tooltip(move |window, cx| {
                crate::app::screenshot_mode::tooltip(label).build(window, cx)
            })
            .child(
                gpui::svg()
                    .path(icon)
                    .size(px(14.0 * p.scale))
                    .text_color(p.primary),
            )
            .on_click(cx.listener(move |this, _, _, cx| this.invoke(command.clone(), cx)))
            .into_any_element()
    }
    pub(crate) fn send(&mut self, queued: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.submit(if queued { "queue" } else { "send" }, window, cx);
    }

    /// `mode` is `send`, `skipUnsend` (a send that doesn't wait out Unsend, `keyboard::skips_unsend`), `sendNow` (the explicit menu override), `queue`, `compact`, or `interrupt` for interrupt and send (a send the core
    /// marks to stop the agent's running turn first).
    ///
    /// CDXC:Drafts 2026-11-25 WHY:
    /// GitHub #754: Enter on a new coordinator's first message sent the guide line plus the typed words under the revision the typed words were already saved at, and gxserver refuses one revision saved with two texts ("Two editors changed the same draft revision"), so the message was not sent. That text goes as the draft's next revision, as the core does for text it rewrites (`composer/send.rs`).
    pub(crate) fn submit(&mut self, mode: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.close_send_popup(cx);
        if self.is_page_box() {
            self.submit_page_box(window, cx);
            return;
        }
        let requested = mode;
        let stash = mode == "stash";
        let skip_unsend = mode == "skipUnsend";
        let send_now = mode == "sendNow"
            || (matches!(mode, "send" | "skipUnsend") && self.compact_prompt_open());
        let (mode, interrupt) = match mode {
            "sendNow" | "skipUnsend" => ("send", false),
            "interrupt" => ("send", true),
            "stash" => ("queue", false),
            mode => (mode, false),
        };
        // One line per send, always kept (send_watch.rs).
        self.log_send(mode, interrupt);
        // The next message waits too while this chat's first one is on its way to another project:
        // sent now, it would start a second move.
        if !self.composer_ready || self.pending_target_move_in_flight {
            // A user who starts typing and presses Enter immediately in a staged new session
            // should not lose their send while the session binds and `composerInit` lands.
            let has_content = !self.draft.trim().is_empty()
                || self.attachments_on_their_way()
                || (self.draft_coordinator_mode && mode == "send");
            if has_content {
                self.held_send = Some(requested.to_owned());
                // Of a chat that did not start, Send tries again: the message goes once it has.
                if let Some(card) = &self.start_failure
                    && let Some(try_again) = card.read(cx).try_again()
                {
                    window.defer(cx, move |window, cx| try_again(window, cx));
                }
                cx.notify();
            }
            return;
        }
        // Pictures whose upload failed go up again, and this send takes them along
        // (composer_attach.rs, issue #618 Q3274 A).
        self.retry_failed_uploads(cx);
        // A pasted picture's stand-in that nothing uploads any more (a draft kept from an earlier
        // run) never goes as words alone (composer_attach.rs).
        if self.refuse_send_for_lost_stand_ins(cx) {
            return;
        }
        // A paste whose clipboard is still being read: the message waits for its tile
        // (composer_attach.rs).
        if self.hold_send_for_attachments(requested, cx) {
            return;
        }
        // A reference to a file on another computer than the session's goes once its copy is
        // there (carry_attachments.rs).
        if self.hold_send_for_carry(requested, cx) {
            return;
        }
        // A picture still being saved goes with the message, even one with no words.
        // A coordinator draft can also start with no extra prompt (sends the coordinator guide line).
        let pictures = self.attachments_on_their_way();
        let starting_coordinator = self.draft_coordinator_mode && mode == "send";
        if self.draft.trim().is_empty() && !pictures && !starting_coordinator {
            return;
        }
        if stash && self.snapshot["queue"]["capabilities"]["canStash"] != true {
            return;
        }
        if mode != "send" && self.snapshot["queue"]["capabilities"]["canQueue"] != true {
            return;
        }
        let blocked = self.snapshot["sendBlockedReason"]
            .as_str()
            .map(str::to_owned);
        if let Some(reason) = blocked {
            self.report_send_blocked(&reason, cx);
            return;
        }
        self.update_suggestion_selection(cx);
        if mode == "send" && self.snapshot["composerCommand"].is_string() {
            self.invoke(json!({"type":"completeComposerCommand"}), cx);
            self.ensure_input(window, cx);
            return;
        }
        // Text that looks like a key waits for a second Send (secret_send_warning.rs); Stash only
        // saves the message paused locally and never sends it to the agent yet.
        if !stash && self.hold_secret_like_send(cx) {
            return;
        }
        // Long chats whose prompt cache expired offer to compact first (compact_prompt.rs, Q4396).
        if !stash && requested != "sendNow" && self.hold_compact_before_send(mode, interrupt, cx) {
            return;
        }
        let next_id = match crate::app::helpers::gpui_random_uuid_string() {
            Ok(id) => id,
            Err(error) => {
                self.error = Some(error);
                cx.notify();
                return;
            }
        };
        // The message's name from here to the agent: every attempt goes under it, the chat core
        // takes an action carrying it once, and gxserver delivers it once (send_watch.rs).
        let send_request_id = match crate::app::helpers::gpui_random_uuid_string() {
            Ok(id) => id,
            Err(error) => {
                self.error = Some(error);
                cx.notify();
                return;
            }
        };
        let pending_target = self.pending_draft_target.clone().filter(|target| {
            target.machine_id != self.config.machine_id
                || target.project_id != self.config.project_id
        });
        let original_draft = self.draft.clone();
        self.close_maximized(cx);
        self.pending_send = true;
        let opening = self
            .coordinator_control
            .as_ref()
            .and_then(|v| v["firstRequest"].as_str())
            .unwrap_or("")
            .trim();
        let skill_only_start =
            starting_coordinator && self.draft.trim().is_empty() && opening.is_empty();
        let outgoing_text = if starting_coordinator {
            self.draft_coordinator_mode = false;
            let guide = ghostex_gx_chat_core::composer::skill_invocation::COORDINATOR_GUIDE_LINE;
            [guide, opening, self.draft.as_str()]
                .into_iter()
                .filter(|s| !s.trim().is_empty())
                .collect::<Vec<_>>()
                .join("\n\n")
        } else {
            self.draft.clone()
        };
        // The coordinator's guide line makes this a new text: the draft's next revision (above).
        let revision = self.draft_revision.max(1) + u64::from(starting_coordinator);
        // `clearArm`: this chat box draws the waiting `/clear` line (clear_armed.rs).
        let mut submission = json!({"type":mode,"text":outgoing_text,"interrupt":interrupt,
            "sendRequestId":send_request_id,"clearArm":true,
            "draftVersion":{"draftId":self.draft_id,"revision":revision}});
        if stash {
            submission["paused"] = json!(true);
        }
        let unsend_ms = if stash || skip_unsend {
            0
        } else {
            super::unsend::wait_ms()
        };
        submission["unsendMs"] = json!(unsend_ms);
        // Whoever has Unsend on is asked about it once, after a few of these (native_sidebar/unsend_card.rs).
        if unsend_ms > 0
            && !send_now
            && let Some(app) = self.config.app.as_ref().and_then(|app| app.upgrade())
        {
            cx.defer(move |cx| {
                app.update(cx, |app, cx| app.note_message_waits_for_unsend(cx));
            });
        }
        if send_now {
            submission["sendNow"] = json!(true);
        }
        self.claim_uploads_for_send(&mut submission, cx);
        self.draft.clear();
        self.draft_id = next_id;
        self.draft_revision = 1;
        self.failed_upload_undo.clear();
        if let Some(input) = &self.input {
            input.update(cx, |input, cx| input.set_value("", window, cx));
        }
        cx.emit(super::state::NativeChatEvent::DraftState(true));
        if !stash && (send_now || interrupt || self.snapshot["sendWillQueue"] != true) {
            self.follow_tail_for_send(mode);
        }
        if let Some(target) = pending_target
            && let Some(app) = self.config.app.as_ref().and_then(|app| app.upgrade())
        {
            let agent_id = self.snapshot["sessionAgentId"]
                .as_str()
                .or_else(|| self.snapshot["optionLabels"]["agentIcon"].as_str())
                .unwrap_or_default()
                .to_string();
            let agent_model = self.snapshot["selectedOptions"]["model"]["value"]
                .as_str()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string);
            let agent_effort = self.snapshot["selectedOptions"]["effort"]["value"]
                .as_str()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string);
            submission["worktree"] = self.pending_worktree_choice(&target);
            self.pending_target_move_in_flight = true;
            // Show the optimistic sent message row at 0 ms before the server move finishes.
            self.watch_send(send_request_id.clone(), submission.clone(), cx);
            self.return_keyboard_to_card(window, cx);
            crate::app::native_sidebar::github_star::note_prompt_sent();
            let view = cx.entity();
            let pending_send = super::state::PendingDraftSend {
                from_machine_id: self.config.machine_id.clone(),
                from_project_id: self.config.project_id.clone(),
                from_session_id: self.config.session_id.clone(),
                from_shell_session_id: self.config.shell_session_id,
                target,
                agent_id,
                agent_model,
                agent_effort,
                starting_coordinator,
                skill_only_start,
                coordinator_control: self.coordinator_control.clone(),
                send_request_id,
                submission,
                original_draft,
            };
            cx.defer(move |cx| {
                app.update(cx, |app, cx| {
                    app.gx_store_commit_pending_draft_send(view, pending_send, cx);
                });
            });
            return;
        }
        if starting_coordinator {
            // Install the reviewed controls before the agent can read its first instructions.
            if self.config.machine_id != crate::app::gx_chat::LOCAL_MACHINE_ID
                && self.config.remote.is_none()
            {
                self.restore_failed_pending_send(&send_request_id, &original_draft, true, cx);
                self.error = Some("Connect to this computer before starting a coordinator.".into());
                return;
            }
            let remote = self.config.remote.clone();
            let params = json!({"projectId":self.config.project_id,"sessionId":self.config.session_id,"forDraft":true,"skillOnlyStart":skill_only_start,"control":self.coordinator_control});
            cx.spawn(async move |chat, cx| {
                let reply = cx
                    .background_executor()
                    .spawn(async move {
                        super::rpc::request(remote, "/api/promoteCoordinator", &params).await
                    })
                    .await;
                let _ = chat.update(cx, |this, cx| match reply {
                    Err(e) => {
                        this.restore_failed_pending_send(
                            &send_request_id,
                            &original_draft,
                            true,
                            cx,
                        );
                        this.error = Some(
                            e["message"]
                                .as_str()
                                .unwrap_or("Could not start the coordinator.")
                                .to_string(),
                        );
                    }
                    Ok(_) => {
                        this.coordinator_control = None;
                        this.invoke(submission.clone(), cx);
                        this.watch_send(send_request_id, submission, cx);
                        crate::app::native_sidebar::github_star::note_prompt_sent();
                    }
                });
            })
            .detach();
            return;
        }
        self.invoke(submission.clone(), cx);
        // A message left the chat box: an open secret card takes the keyboard back (secret_request.rs).
        self.return_keyboard_to_card(window, cx);
        // The sidebar's star request counts sent prompts (native_sidebar/github_star.rs).
        if !stash {
            crate::app::native_sidebar::github_star::note_prompt_sent();
        }
        // The box is empty now: the view watches the message until the core has it.
        self.watch_send(send_request_id, submission, cx);
    }

    /// The pictures still on their way go where the caret is, as a paste that lands writes them
    /// (packages/gx-chat-core/src/composer/attaching.rs); `submission` takes them along.
    pub(super) fn claim_uploads_for_send(
        &mut self,
        submission: &mut Value,
        cx: &mut Context<Self>,
    ) {
        if !self.attachments_on_their_way() {
            return;
        }
        let caret = self
            .input
            .as_ref()
            .map(|input| input.read(cx).selected_range().end)
            .unwrap_or(self.draft.len());
        submission["caret"] = json!(super::byte_offset_to_utf16_clamped(&self.draft, caret));
        self.paste_tiles.claim_all();
        // An upload whose stand-in the user deleted before Enter stays out of the message
        // (composer_attach.rs).
        let dropped: Vec<u64> = self
            .uploading_stand_ins
            .iter()
            .filter(|(_, token)| !self.has_stand_in(*token))
            .map(|(paste, _)| *paste)
            .collect();
        self.dropped_uploads.extend(dropped);
    }

    /// The chat's neutral filled text button (Load earlier turns, Retry, Use / Dismiss, the
    /// terminal picker's actions).
    pub(crate) fn chat_button(
        &self,
        id: String,
        label: String,
        command: Value,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        div()
            .id(id)
            .role(gpui::Role::Button)
            .aria_label(label.clone())
            .chat_cursor_pointer()
            .px(px(8.0 * p.scale))
            .py(px(4.0 * p.scale))
            .rounded(px(6.0 * p.scale))
            .border_1()
            .chat_filled(p.neutral_button_fills(), true)
            .text_color(p.primary)
            .child(label)
            .on_click(cx.listener(move |this, _, _, cx| this.invoke(command.clone(), cx)))
            .into_any_element()
    }

    /// Retry on the "Couldn't reach Ghostex" line: a send or queue that failed goes again from the
    /// chat box it went back to, under its first `sendRequestId` (`operationErrorResend` in the
    /// core's document), and anything else rebuilds the chat's connection.
    fn unreachable_retry(&self, p: &ChatAppearance, cx: &Context<Self>) -> AnyElement {
        let resend = self.snapshot["operationErrorResend"]
            .as_str()
            .map(str::to_string);
        div()
            .id("unreachable-retry")
            .role(gpui::Role::Button)
            .aria_label("Retry")
            .chat_cursor_pointer()
            .px(px(8.0 * p.scale))
            .py(px(4.0 * p.scale))
            .rounded(px(6.0 * p.scale))
            .border_1()
            .chat_filled(p.neutral_button_fills(), true)
            .text_color(p.primary)
            .child("Retry")
            .on_click(
                cx.listener(move |this, _, window, cx| match resend.as_deref() {
                    Some(mode) if !this.draft.trim().is_empty() => this.submit(mode, window, cx),
                    _ => this.invoke(json!({"type":"retry"}), cx),
                }),
            )
            .into_any_element()
    }

    /// The button at a long text's top right that fills the chat with the box.
    fn expand_button(&self, p: &ChatAppearance, cx: &Context<Self>) -> AnyElement {
        const LABEL: &str = "Maximize chat box";
        div()
            .id("maximizeComposer")
            .role(gpui::Role::Button)
            .aria_label(LABEL)
            .chat_cursor_pointer()
            .size(px(EXPAND_SIZE * p.scale))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(6.0 * p.scale))
            .hover(|style| style.bg(p.border))
            .tooltip(|window, cx| {
                crate::app::screenshot_mode::tooltip(LABEL)
                    .keys(hotkey_chord(Some("toggleChatComposerMaximized")))
                    .build(window, cx)
            })
            .child(
                gpui::svg()
                    .path("titlebar/maximize.svg")
                    .size(px(14.0 * p.scale))
                    .text_color(p.muted),
            )
            .on_click(cx.listener(|this, _, window, cx| this.toggle_maximized(window, cx)))
            .into_any_element()
    }

    pub(crate) fn host_button(
        &self,
        action: &'static str,
        icon: &'static str,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        // Dictation being set up: a ring shows how far, and a press opens its dialog.
        let setup = (action == "dictate" && !self.dictating(cx))
            .then(|| super::dictation::setting_up(cx))
            .flatten();
        let label = match action {
            "moreActions" => "More actions",
            "maximizeComposer" if self.maximized_window.is_some() => "Exit maximize",
            "maximizeComposer" => "Maximize chat box",
            "sessionNote" => "Note",
            "filesLinks" => "Files & Links",
            "terminalView" => "Terminal View",
            "dictate" if self.dictating(cx) => "Stop dictating",
            "dictate" if setup.is_some() => "Setting up dictation",
            "dictate" if super::dictation::dictation_unready(cx) => "Dictate isn't ready",
            "dictate" => "Dictate",
            "attachPath" => "Attach images or files",
            "photoOrFile" => "Photo or file",
            _ => action,
        };
        // CDXC:SessionChat 2026-09-18 SEE-ALSO: The session-note presence dot and pressed state come from the core's composer chrome (`packages/gx-chat-core/src/composer/note.rs`), ported from React's `session-chat-composer-actions.tsx` chrome.
        let chrome = &self.snapshot["composerChrome"];
        let pressed = match action {
            "sessionNote" => chrome["notePressed"] == true,
            "filesLinks" => self.snapshot["filesLinks"]["open"] == true,
            "maximizeComposer" => self.maximized_window.is_some(),
            "moreActions" => self.chat_menu_is_open(super::actions::MORE_ACTIONS_TRIGGER),
            "dictate" => self.dictating(cx),
            _ => false,
        };
        let badge = match action {
            "sessionNote" if chrome["notePresence"] == true => Some(String::new()),
            _ => None,
        };
        // Greyed, still pressed: a press says why (the Unavailable card in `dictation.rs`).
        let dimmed = action == "dictate"
            && !pressed
            && setup.is_none()
            && super::dictation::dictation_unready(cx);
        // ••• turns red and says why while the terminal, off the row, reads not ready
        // (CDXC:Experience 2026-11-15 in gx-chat-core composer/row.rs).
        let issue = (action == "moreActions")
            .then(|| self.snapshot["composerRow"]["terminalIssue"].as_str())
            .flatten()
            .map(|reason| format!("Terminal problem: {reason}"));
        let issue_tint = issue
            .as_ref()
            .map(|_| gpui::Hsla::from(gpui::rgb(0xf0a3a3)));
        div()
            .id(action)
            .relative()
            .role(gpui::Role::Button)
            .aria_label(label)
            .chat_cursor_pointer()
            .size(px(BUTTON_SIZE * p.scale))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .map(|this| {
                let mut fills = p.neutral_button_fills();
                if pressed {
                    fills.rest = fills.pressed;
                }
                this.chat_filled(fills, true)
            })
            .child(gpui::svg().path(icon).size(px(16.0 * p.scale)).text_color(
                if let Some(tint) = issue_tint {
                    tint
                } else if pressed {
                    p.control_primary
                } else if dimmed {
                    p.primary.opacity(0.38)
                } else {
                    p.primary
                },
            ))
            .when_some(setup, |this, percent| {
                let p = p.clone();
                this.child(
                    gpui::canvas(
                        |_, _, _| {},
                        move |bounds, _, window, _| {
                            super::dictation::paint_setup_ring(bounds, percent, &p, window)
                        },
                    )
                    .absolute()
                    .inset(px(0.0)),
                )
            })
            .when_some(badge, |this, badge| {
                let dot = badge.is_empty();
                this.child(
                    div()
                        .absolute()
                        .top(px(if dot { 0.0 } else { -1.0 } * p.scale))
                        .right(px(if dot { 0.0 } else { -1.0 } * p.scale))
                        .size(px(if dot { 6.0 } else { 14.0 } * p.scale))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .bg(p.foreground)
                        .text_color(p.background)
                        .text_size(px(11.0 * p.scale))
                        .line_height(px(11.0 * p.scale))
                        .child(badge),
                )
            })
            .tooltip(move |window, cx| {
                if let Some(issue) = issue.clone() {
                    return crate::app::native_sidebar::tooltips::compact_card_tooltip(
                        issue, 280.0, window, cx,
                    );
                }
                if let Some(percent) = setup {
                    return crate::app::native_sidebar::tooltips::compact_card_tooltip(
                        format!("Setting up dictation\n{percent}% \u{b7} click to show"),
                        240.0,
                        window,
                        cx,
                    );
                }
                // The microphone says what will transcribe (dictation.rs).
                if action == "dictate" {
                    let text = super::dictation::dictation_tooltip_text(
                        crate::app::voice_agent::dictate_engine().as_ref(),
                        label == "Stop dictating",
                        &hotkey_chord(Some("toggleDictation")),
                        &super::dictation::dictate_hotkey_mode(),
                    );
                    return crate::app::native_sidebar::tooltips::compact_card_tooltip(
                        text, 240.0, window, cx,
                    );
                }
                let hotkey_id = match action {
                    "sessionNote" => Some("sessionNote"),
                    "maximizeComposer" => Some("toggleChatComposerMaximized"),
                    "dictate" => Some("toggleDictation"),
                    _ => None,
                };
                crate::app::screenshot_mode::tooltip(label)
                    .keys(hotkey_chord(hotkey_id))
                    .build(window, cx)
            })
            .on_click(
                cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                    this.perform_composer_action(action, event.position(), window, cx)
                }),
            )
            // More actions and Dictate open menus lined up with this button's right edge.
            .when_some(
                self.composer_button_bounds.cell(action),
                |this, measured| {
                    this.child(
                        gpui::canvas(move |bounds, _, _| measured.set(bounds), |_, _, _, _| {})
                            .absolute()
                            .inset(px(0.0)),
                    )
                },
            )
            // Resting on the microphone offers Transcribe previous; right-click always opens its menu.
            .when(action == "dictate", |this| {
                let pressed = self.dictate_pressed.clone();
                // The press must not move focus to the chat surface: the chat box keeps its caret
                // where the dictated text will land (dictation.rs). It is also not a pointer that
                // came to rest: the hover menu waits until the pointer has left (`hover_dictation`).
                this.on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(|this, _: &gpui::MouseDownEvent, window, _| {
                        window.prevent_default();
                        this.press_dictation();
                    }),
                )
                .child(
                    gpui::canvas(
                        |_, _, _| {},
                        move |bounds, _, window, _| {
                            // The pointer has left the button: it moved outside it, or it left
                            // the window, which comes without a last movement.
                            let moved = pressed.clone();
                            window.on_mouse_event(move |event: &gpui::MouseMoveEvent, _, _, _| {
                                if moved.get() && !bounds.contains(&event.position) {
                                    moved.set(false);
                                }
                            });
                            window.on_mouse_event(move |_: &gpui::MouseExitEvent, _, _, _| {
                                pressed.set(false);
                            });
                        },
                    )
                    .absolute()
                    .inset(px(0.0)),
                )
                .on_hover(cx.listener(|this, hovered: &bool, window, cx| {
                    this.hover_dictation(*hovered, window, cx);
                }))
                .on_mouse_down(
                    gpui::MouseButton::Right,
                    cx.listener(|this, event: &gpui::MouseDownEvent, window, cx| {
                        this.show_dictation_menu(event.position, window, cx);
                        cx.stop_propagation();
                    }),
                )
            })
            .into_any_element()
    }

    pub(crate) fn render_composer(
        &mut self,
        p: &ChatAppearance,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        self.sync_composer_references(p, cx);
        self.sync_composer_code(p, cx);
        let maximized = self.maximized_window.is_some();
        self.sync_composer_rows(p, window, cx);
        self.settle_queue_rows(p, window, cx);
        let rows = self.composer_rows;
        let metrics = &*super::composer_animation::METRICS;
        let input = self.input.as_ref().unwrap().clone();
        let attachment_previews = self.render_attachment_previews(p, cx);
        // A new coordinator's first message, waiting for Start (first_message_card.rs).
        let first_message_card = self.render_first_message_card(p, cx);
        let stack_top = super::suggestions::StackTop::default();
        let mut footer = self
            .composer_column(p, maximized)
            .relative()
            .flex()
            .flex_col()
            .gap(px(8.0 * s))
            .pt(px(8.0 * s))
            .pb(px(12.0 * s))
            // In a pane too low for all of it the box at the end keeps its place (low_pane.rs).
            .when(!maximized, |this| this.min_h_0().justify_end())
            .when(maximized, |this| this.p_0().max_w_full().h_full().min_h_0());
        // First in the stack, right above whatever else waits on the user (working_card.rs).
        // The card, or the dock's bar that carries its line, sets its lifted spark and track again
        // when it draws (indicator_overlay.rs).
        self.reset_working_lifts();
        self.wake_when_worked_line_ends(cx);
        // Error and issue banners sit above the Inbox dock (and temporarily collapse it to its
        // header bar while shown), ordered consistently: send/operation refusals first, then
        // error/warning/wait terminal notices (usage limits, agent errors, terminal issues).
        // Interactive dialogs, pickers and approvals stay below the dock in `waiting`.
        //
        // CDXC:SessionChat 2026-11-24 DECISION:
        // Error banners stack above the coordinator Inbox dock rather than below it, and collapse
        // the dock to its header bar while shown (still expandable; restores its previous state
        // when the error clears).
        let mut errors: Vec<AnyElement> = Vec::new();
        // A draft saved elsewhere is offered by the Saved draft pill in the box's pill strip
        // (saved_draft_pill.rs), which replaced the notice row here (CDXC:Drafts 2026-11-04).
        // A `composerNotReady` refusal gets its own card instead of the plain error line.
        if let Some(card) = self.render_composer_not_ready(p, cx) {
            errors.push(super::suggestions::stack_member(card, &stack_top).into_any_element());
        } else if let Some(error) = self.snapshot["operationError"].as_str() {
            // An answer only the terminal can take (gxserver's `ANSWER_IN_TERMINAL`) offers the way
            // there; a call Ghostex didn't answer offers Retry. Both sit in the opened card.
            let mut actions = Vec::new();
            if self.snapshot["operationErrorCode"] == "answerInTerminal" {
                actions.push(self.chat_button(
                    "answer-in-terminal".into(),
                    "Open terminal".into(),
                    json!({"type":"switchToTerminal"}),
                    p,
                    cx,
                ));
            }
            if self.snapshot["operationErrorCode"] == "unreachable" {
                actions.push(self.unreachable_retry(p, cx));
            }
            let card = match &self.snapshot["operationErrorCard"] {
                card if card.is_object() => card.clone(),
                _ => ghostex_gx_chat_core::session::error_card::error_card(
                    error,
                    self.snapshot["operationErrorCode"].as_str(),
                ),
            };
            errors.push(
                div()
                    .w_full()
                    .child(self.error_card("chat-operation-error", &card, actions, p, cx))
                    .child(super::suggestions::stack_marker(&stack_top))
                    .into_any_element(),
            );
        }
        // An approval waiting on the agent is a row of the dock instead (gx-chat-core
        // extras/dock_approvals.rs); its card stays out of the stack.
        let approval_in_dock = self.approval_in_dock();
        let notice_is_error =
            ghostex_gx_chat_core::questions::notice_tone::is_error_terminal_notice(
                &self.snapshot["terminalNotice"],
            );
        // A selection made inside a card maps back to its real text there (selection_bar.rs).
        let card_scope = |id: &str, parts: &[&str], snapshot: &Value| {
            let mut scope = serde_json::Map::new();
            scope.insert("id".into(), Value::String(id.into()));
            for part in parts {
                scope.insert((*part).into(), snapshot[*part].clone());
            }
            std::sync::Arc::new(Value::Object(scope))
        };
        let rendered_notice = if approval_in_dock != "notice" {
            self.render_notice(p, window, cx).map(|notice| {
                let scope = card_scope("card:notice", &["terminalNotice"], &self.snapshot);
                self.selection_scope_row(&scope, notice, cx)
            })
        } else {
            None
        };
        // What stacks between the dock/working card and the box.
        let mut waiting: Vec<AnyElement> = Vec::new();
        // CDXC:Inbox 2026-12-31 DECISION:
        // User, of "Updating" under the phone's Inbox: "We should never, ever, ever show something between the inbox area and the chat box. They are always together." The lines and notices that come and go (Branch changed, an account switch that waits, the waiting `/clear`) stand above the Inbox, after the error banners and before the activity line; without an Inbox they stay by the box. The phone: apps/mobile/app/src/chat/native/cards/PassingLines.tsx.
        let mut passing: Vec<AnyElement> = Vec::new();
        // Agent not responding is a warning, with the error banners (composer_cards.rs).
        if let Some(cards) = self.render_composer_cards(true, p, cx) {
            errors.push(super::suggestions::stack_member(cards, &stack_top).into_any_element());
        }
        if let Some(cards) = self.render_composer_cards(false, p, cx) {
            passing.push(cards);
        }
        if let Some(notice) = rendered_notice {
            if notice_is_error {
                errors
                    .push(super::suggestions::stack_member(notice, &stack_top).into_any_element());
            } else {
                waiting.push(notice.into_any_element());
            }
        }
        let has_error_banner = !maximized && !errors.is_empty();
        // A coordinator's dock (work_cards/), built after errors so it knows whether an error
        // banner is shown above it: with a dock the status is a plain line above it
        // (`render_activity_line`, with the user's decision); a chat with no dock keeps its own bar.
        // A question takes the box's and the Inbox's place (below).
        let inbox_shown = !maximized
            && (approval_in_dock == "prompt" || self.snapshot["prompt"]["kind"] != "question");
        self.prepare_secret_requests(inbox_shown, window, cx);
        if maximized || !inbox_shown {
            self.drop_inbox_search(window, cx);
        }
        let dock = if maximized {
            None
        } else {
            self.render_work_dock(p, has_error_banner, window, cx)
        };
        let working_card = if maximized || dock.is_some() {
            None
        } else {
            self.render_working_card(p, cx)
        };
        // The session's computer being offline is a row of the dock (gx-chat-core
        // extras/dock_stack.rs), the one bar above the box.
        let card_above_box = working_card.is_some();
        // The last transcript row's own gap is the space above the card (working_card.rs), when
        // the working card is the top element in the stack. The activity line has no edge of its
        // own, so it keeps the stack's space above it, or scrolled rows would touch its words.
        footer = footer.when(card_above_box && errors.is_empty(), |this| this.pt_0());
        // The working card joins the stack under the dock (below), so it can sit between the dock
        // and the box.
        let mut working_card = working_card;
        if let Some(requests) = self.render_secret_requests(p, cx) {
            waiting.push(requests);
        }
        if let Some(questions) = self.render_async_questions(p, window, cx) {
            waiting.push(questions.into_any_element());
        }
        if let Some(prompt) = (approval_in_dock != "prompt")
            .then(|| self.render_prompt(p, window, cx))
            .flatten()
            .map(|prompt| {
                let scope = card_scope("card:prompt", &["prompt", "questionCard"], &self.snapshot);
                self.selection_scope_row(&scope, prompt, cx)
            })
        {
            if self.snapshot["prompt"]["kind"] == "question" {
                // The question replaces the box and the dock, so the status keeps its own bar.
                let working_card = match working_card {
                    None if dock.is_some() => self.render_working_card(p, cx),
                    card => card,
                };
                waiting.splice(0..0, passing);
                return self
                    .composer_row()
                    .child(
                        footer
                            .children(self.card_run_around("chat-errors", errors, p, cx))
                            .children(working_card)
                            .children(self.card_run_around("chat-cards", waiting, p, cx))
                            .child(prompt),
                    )
                    .into_any_element();
            }
            waiting.push(prompt.into_any_element());
        }
        if let Some(card) = self.render_safety_stop(p, cx) {
            let scope = card_scope("card:safety-stop", &["safetyStop"], &self.snapshot);
            waiting.push(
                self.selection_scope_row(&scope, card, cx)
                    .into_any_element(),
            );
        }
        if let Some(note) = self.render_note(p, window, cx) {
            waiting.push(note.into_any_element());
        }
        if let Some(card) = self.render_catch_up(p, window, cx) {
            waiting.push(card.into_any_element());
        }
        if let Some(card) = self.render_compact_prompt(p, window, cx) {
            waiting.push(card);
        }
        // Error banners sit at the top of the stack, above the coordinator's dock (work_cards/),
        // so the order over the box is: transcript, errors, passing notices, the activity line, dock,
        // interactive cards, then the box. With no dock the working card stands in its place.
        let dock_shown = dock.is_some();
        if dock_shown {
            // A typed `/clear` waiting for the next message (clear_armed.rs).
            passing.extend(self.render_clear_armed(false, p, cx));
            errors.extend(passing);
        } else {
            waiting.splice(0..0, passing);
        }
        let has_errors = !errors.is_empty();
        let extension_slots = self.render_chat_extension_slot_strip(p, window, cx);
        let activity = dock_shown.then(|| self.render_activity_line(p, cx));
        footer = footer
            .children(self.card_run_around("chat-errors", errors, p, cx))
            .children(extension_slots)
            .children(activity)
            .children(dock)
            .children(working_card.take());
        self.sync_files_links_menu(window, cx);
        if maximized && let Some(suggestions) = self.inline_suggestions(window, cx) {
            let height =
                super::suggestions::suggestion_panel_height(&self.snapshot["suggestions"], s);
            waiting.push(
                div()
                    .h(height)
                    .max_h(gpui::relative(0.4))
                    .flex_shrink_0()
                    .child(suggestions)
                    .into_any_element(),
            );
        }
        let model = text(&self.snapshot["optionLabels"], "model");
        let effort = text(&self.snapshot["optionLabels"], "options");
        let measurement = self.composer_measurement(p, window, cx);
        let composer_bounds = self.composer_bounds.clone();
        let chat = cx.weak_entity();
        let watch_suggestions =
            self.suggestion_popup_open() || self.snapshot["suggestions"]["open"] == true;
        let suggestion_anchor = gpui::canvas(
            move |bounds, _, cx| {
                // The card's left and right edges under the top of the panels stacked on it, which
                // prepainted before this canvas.
                let bounds = match stack_top.get() {
                    Some(top) if top < bounds.top() => gpui::Bounds::from_corners(
                        gpui::point(bounds.left(), top),
                        bounds.bottom_right(),
                    ),
                    _ => bounds,
                };
                let before = composer_bounds.replace(bounds);
                // The box's shape is fitted to this width before it is drawn (composer_rows.rs).
                let resized = (before.size.width - bounds.size.width).abs() >= px(0.5);
                if resized || (before != bounds && watch_suggestions) {
                    let chat = chat.clone();
                    cx.defer(move |cx| {
                        let _ = chat.update(cx, |chat, cx| {
                            if watch_suggestions {
                                chat.sync_suggestion_window(cx);
                            }
                            if resized {
                                chat.notify_composer(cx);
                            }
                        });
                    });
                }
            },
            |_, _, _, _| {},
        )
        // Absolute children are placed inside the card's padding box, so auto insets with
        // `size_full` measured a box shifted right by the padding. The popup anchors to the card's
        // painted edges, which sit one border width outside that box.
        .absolute()
        .inset(px(-1.0));
        let editor_line_height = metrics.line_height_px * s;
        // The suggested next message stands in the hint's place, with the Tab key that takes it
        // (CDXC:SessionChat 2026-12-03 in gx-chat-core composer/next_message.rs).
        let next_message = self.snapshot["composerNextMessage"]
            .as_str()
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_owned);
        let input_empty = input.read(cx).value().is_empty();
        let next_message =
            next_message.filter(|_| input_empty && super::keyboard::prompt_suggestions_on());
        let placeholder_line = input_empty
            .then(|| {
                next_message.clone().unwrap_or_else(|| {
                    self.input_placeholder
                        .lines()
                        .next()
                        .unwrap_or_default()
                        .to_owned()
                })
            })
            .filter(|line| !line.is_empty());
        // Everything in the box but its row of controls: the text's left edge is theirs.
        let inset = |item: AnyElement| {
            div()
                .w_full()
                .min_w_0()
                .flex_shrink_0()
                .px(px(TEXT_INSET * s))
                .child(item)
        };
        let above: Vec<AnyElement> = [
            first_message_card,
            attachment_previews,
            self.secret_tiles(None, p, cx),
            self.render_queue(p, cx),
        ]
        .into_iter()
        .flatten()
        .map(|item| inset(item).into_any_element())
        .collect();
        let expand_shown = self.composer_expand_shown();
        let editor = self.with_catch_up_button(
            div()
                .id("composer-editor")
                .relative()
                .role(gpui::Role::Group)
                .aria_label("Message composer")
                .min_w_0()
                .w_full()
                .when(maximized, |this| this.flex_1().h_full().min_h_0())
                // A click into the box is the user choosing it over an open secret card
                // (CDXC:Secrets 2026-11-19 in secret_request.rs); seen before the field's
                // own press focuses it.
                .capture_any_mouse_down(cx.listener(
                    |this, event: &gpui::MouseDownEvent, window, cx| {
                        if event.button == gpui::MouseButton::Left {
                            this.note_composer_press();
                            // A quote pill's press is the pill's: a drag moves it, a
                            // double click expands it (quote_pill_drag.rs).
                            if this.quote_pill_press(event, window, cx) {
                                cx.stop_propagation();
                            }
                        }
                    },
                ))
                .children(self.quote_drag_listeners(cx))
                .children(self.queue_drag_listeners(cx))
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(|this, event: &gpui::MouseDownEvent, _, cx| {
                        this.click_composer_reference(event, cx);
                    }),
                )
                .on_mouse_move(cx.listener(|this, event: &gpui::MouseMoveEvent, _, cx| {
                    this.hover_composer_reference(Some(event.position), cx);
                }))
                .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                    if !hovered {
                        this.hover_composer_reference(None, cx);
                    }
                }))
                .on_mouse_down(
                    gpui::MouseButton::Right,
                    cx.listener(|this, event: &gpui::MouseDownEvent, window, cx| {
                        if this.show_composer_reference_menu(event, window, cx) {
                            cx.stop_propagation();
                        }
                    }),
                )
                // Draw the placeholder as a single-line truncated overlay because
                // gpui-component's TextElement shapes placeholder lines without ellipsis;
                // TextareaState keeps the placeholder string for accessibility with transparent ink.
                .when_some(placeholder_line, |this, line| {
                    let suggested = next_message.is_some();
                    this.child(
                        div()
                            .absolute()
                            .top_0()
                            .left(px(TEXT_INSET * s))
                            .right(px(FIELD_PAD_RIGHT * s))
                            .flex()
                            .items_center()
                            .gap(px(8.0 * s))
                            .text_size(px(14.0 * s))
                            .line_height(px(editor_line_height))
                            .text_color(p.muted.opacity(0.6))
                            .child(div().min_w_0().flex_1().truncate().child(line))
                            .when(suggested, |row| {
                                row.child(super::ask_card::keycap(
                                    "Tab".to_owned(),
                                    false,
                                    false,
                                    p,
                                ))
                            }),
                    )
                })
                .child(
                    Textarea::new(&input)
                        .on_paste(Self::paste_handler(cx.entity().downgrade(), None))
                        // Cut, Copy, Paste, Select All and Save as Boost (boosts.rs).
                        .context_menu(Self::composer_context_menu(cx.entity().downgrade()))
                        .placeholder_color(gpui::transparent_black())
                        // CDXC:SessionChat 2026-09-27 WHY: The chat draws in its own palette (sessionChatTheme can differ from the app theme, and the web page never switches GPUI Kit off its light default), so the kit theme's caret vanished against the composer. Every chat field takes its caret from the chat palette.
                        .caret_color(p.foreground)
                        .appearance(false)
                        .bordered(false)
                        .focus_bordered(false)
                        // The chat box's own scrollbar: React's 5px floating thumb that appears
                        // while the draft scrolls and fades out afterwards
                        // (packages/components/ui/app-scrollbars.ts, session-chat-lexical/input.css).
                        .scrollbar_thickness(px(5.0 * s))
                        .scrollbar_show(gpui_component::scroll::ScrollbarMode::Scrolling)
                        .w_full()
                        .p_0()
                        // The field clips at its own box, so the text's insets are its padding:
                        // a code panel reaches into them (composer_code.rs), and the scroll bar
                        // stays at the field's right edge (`SCROLLBAR_EDGE`).
                        .pl(px(TEXT_INSET * s))
                        .pr(px((FIELD_PAD_RIGHT
                            + if expand_shown { EXPAND_ROOM } else { 0.0 })
                            * s))
                        .text_size(px(14.0 * s))
                        .text_color(p.primary)
                        .line_height(px(editor_line_height))
                        .when(!maximized, |this| {
                            this.max_h(px(rows.max_lines as f32 * editor_line_height))
                        })
                        .when(maximized, |this| this.h_full().flex_1().min_h_0()),
                )
                .child({
                    let painted_focused = self.composer_painted_focused.clone();
                    let composer_focus = gpui::Focusable::focus_handle(input.read(cx), cx);
                    gpui::canvas(
                        |_, _, _| {},
                        move |_, _, window, _| {
                            painted_focused.set(composer_focus.is_focused(window));
                        },
                    )
                    .absolute()
                    .size_0()
                }),
            !maximized,
            p,
            window,
            cx,
        );
        // The button that fills the chat with the box sits by the first line of a long text, in the
        // room the field's padding keeps for it and clear of the scroll bar right of it.
        let expand = expand_shown.then(|| {
            div()
                .absolute()
                .top(px(-2.0 * s))
                .right(px((PAD + TEXT_INSET - SCROLLBAR_EDGE - 2.0) * s))
                .child(self.expand_button(p, cx))
        });
        let options = (!self.collab_guest() && !self.is_page_box()).then(|| match self.in_gx_air {
            // CDXC:GxAir 2026-12-26 DECISION:
            // User: "really simple tho no pills above it", and of the menu behind the plus: "just photo or file for now". So the box has the plus, Dictate and Send, and the plus opens the picker without a menu of one row. The model and More actions are rows of the details panel (session_details/air.rs).
            true => self.host_button("photoOrFile", "titlebar/plus.svg", p, cx),
            false => self.render_option_pills(&model, &effort, p, cx),
        });
        let toolbar = self.render_toolbar(p, window, cx);
        // Quiet lines about the box itself (box_notes.rs), under its text.
        let notes = self
            .render_box_notes(p, cx)
            .map(|notes| inset(notes).into_any_element());
        let content = div()
            .relative()
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .gap(px(metrics.row_gap_px * s))
            .when(maximized, |this| this.flex_1().min_h_0())
            .when(!maximized, |this| this.flex_shrink_0())
            .children(above)
            .map(|this| {
                this.child(
                    div()
                        .relative()
                        .flex()
                        .items_start()
                        // Past the box's padding, so the field's scroll bar is at its edge.
                        .mr(px((SCROLLBAR_EDGE - PAD) * s))
                        .min_w_0()
                        .when(maximized, |this| this.flex_1().min_h_0())
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .when(maximized, |this| this.h_full().min_h_0().flex().flex_col())
                                .child(editor),
                        )
                        .children(expand),
                )
                .children(notes)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .w_full()
                        .min_w_0()
                        .gap(px(ROW_GAP * s))
                        .mt(px((CONTROLS_GAP - metrics.row_gap_px) * s))
                        .children(options)
                        .child(toolbar),
                )
            })
            .child(measurement);
        // The lines and the tray attached to the box, which stay on it.
        let mut attached: Vec<AnyElement> = Vec::new();
        if !maximized && let Some(run_location) = self.render_run_location(p, cx) {
            attached.push(run_location.into_any_element());
        }
        // The worktree tray sits last, right on top of the box it is attached to.
        if !maximized && let Some(tray) = self.render_worktree_tray(p, window, cx) {
            attached.push(tray);
        }
        // Without an Inbox, a typed `/clear` waiting for the next message sits in the same place
        // (clear_armed.rs).
        if !maximized
            && !dock_shown
            && let Some(line) = self.render_clear_armed(true, p, cx)
        {
            attached.push(line);
        }
        // The box's own lead-in on top of the stack's 8px gap.
        let has_waiting = !waiting.is_empty() || !attached.is_empty();
        let lead_in = if has_waiting {
            0.0
        } else if card_above_box {
            super::working_card::WORKING_CARD_GAP - 8.0
        } else if dock_shown || has_errors {
            0.0
        } else {
            8.0
        };
        let has_above_box =
            !maximized && (has_errors || dock_shown || card_above_box || has_waiting);
        let above_top = self.composer_above_top.clone();
        let above_top_offset = if card_above_box && !has_errors {
            0.0
        } else {
            8.0 * s
        };
        let above_box_measure = gpui::canvas(
            move |bounds, _, _| {
                above_top.set(has_above_box.then_some(bounds.top()));
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top(px(above_top_offset))
        .left_0()
        .size_0();
        // The maximized box shares its window with the suggestions, sized to it above.
        footer = if maximized {
            footer.children(waiting)
        } else {
            footer.children(self.card_run_around("chat-cards", waiting, p, cx))
        };
        footer = footer.children(attached).child(above_box_measure);
        // CDXC:SessionChat 2026-09-18 WHY: React's inline composer had a zero-height notification section before its field, contributing one grid gap even while idle. Reserve that same gap here when nothing stacks above the box.
        // The chat's pills ride in a strip along the box's top edge, inside its border
        // (pills_strip.rs); what the box holds under it is unchanged.
        let pills_strip = if maximized
            || self.collab_guest()
            || self.is_page_box()
            || self.in_gx_air
            || self.stack_room.without_pills()
        {
            self.set_where_pill_shows_project(false, cx);
            None
        } else {
            let strip = self.render_pills_strip(p, cx);
            let shows = self.where_pill_project_in_strip();
            self.set_where_pill_shows_project(shows, cx);
            strip
        };
        footer = footer.child(
            div()
                .relative()
                .flex()
                .flex_col()
                .w_full()
                .min_w_0()
                .when(!maximized, |this| this.mt(px(lead_in * s)).flex_shrink_0())
                .child(suggestion_anchor)
                .rounded(px(COMPOSER_RADIUS * s))
                .border_1()
                .border_color(if self.composer_focused {
                    p.foreground.opacity(0.17)
                } else {
                    p.composer_border
                })
                // A sidebar session row held over the box shows where its link goes: the box
                // takes the focus ring (composer_drop.rs), with no split zones over the pane.
                .when(self.composer_drop_hover, |this| {
                    this.border_color(p.ring).shadow(vec![
                        gpui::BoxShadow::new(px(0.0), px(0.0), p.ring.opacity(0.2))
                            .spread_radius(px(3.0 * s)),
                    ])
                })
                // A Live page's box floats at the page's end (page_box.rs).
                .when(self.is_page_box() && !self.composer_drop_hover, |this| {
                    this.shadow(vec![
                        gpui::BoxShadow::new(
                            px(0.0),
                            px(6.0 * s),
                            gpui::black().opacity(if p.light { 0.14 } else { 0.35 }),
                        )
                        .blur_radius(px(18.0 * s)),
                    ])
                })
                .bg(p.composer_background)
                .when(maximized, |this| this.flex_1().min_h_0())
                .children(pills_strip)
                .child(
                    div()
                        .relative()
                        .flex()
                        .flex_col()
                        .w_full()
                        .min_w_0()
                        .px(px(PAD * s))
                        .pt(px(PAD_TOP * s))
                        .pb(px(PAD * s))
                        .when(maximized, |this| this.flex_1().min_h_0())
                        .child(content)
                        // Dictate's pill floats just above the microphone, over the text field
                        // (dictation.rs), drawn last so it is on top.
                        .children(self.render_dictation_pill(p, cx)),
                ),
        );
        if self.status_line_shown() && !self.collab_guest() && !self.is_page_box() {
            footer = footer.child(self.render_context_status(p, cx));
        }
        if !maximized {
            footer = footer.child(self.watch_stack_room(dock_shown, p, cx));
        }
        // Where the window's toasts sit above this chat (window/toast/placement.rs).
        let controls_bounds = self.controls_bounds.clone();
        if maximized {
            controls_bounds.set(None);
        } else {
            footer = footer.child(
                gpui::canvas(
                    move |bounds, _, _| controls_bounds.set(Some(bounds)),
                    |_, _, _, _| {},
                )
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .bottom_0(),
            );
        }
        // A dock or card disclosure started during this composer render (e.g., expanding the
        // Inbox dock locally while an error banner is shown) needs the next animation frame.
        if self.disclosure_motion.borrow().running() {
            window.request_animation_frame();
        }
        self.composer_row()
            .when(maximized, |this| this.h_full().min_h_0())
            .child(footer)
            .into_any_element()
    }

    /// The column the chat box fills, to be centred in its row: its widest width and the margin at
    /// both sides. What belongs to the box but is drawn around it takes the same one
    /// (app/page_change_box.rs), so their edges line up at every window width.
    pub(crate) fn composer_column(&self, p: &ChatAppearance, maximized: bool) -> gpui::Div {
        let s = p.scale;
        div()
            .w_full()
            .px(px(16.0 * s))
            .max_w(px(768.0 * s))
            // CDXC:SessionChat 2026-11-07 DECISION:
            // Chat box matches transcript width (`chatComposerMatchesTranscriptWidth`, desktop only). User: "the input bar itself... is very narrow, it does not get wider with the rest". On, the chat box, its pill strip and the status line under it take the transcript column's width, the Transcript width percentage and the width the rows hold while a panel slides (render.rs), so they shrink on a narrow pane exactly as the rows do. Off keeps the fixed 768px chat box: "all of these things need to be advanced mode and if we don't enable anything then it should remain to look like it does now".
            .when(p.composer_matches_transcript && !maximized, |this| {
                self.with_transcript_width(this, p)
            })
    }

    /// The row the chat box is centred in: as tall as what it holds, or as its pane lets it be.
    fn composer_row(&self) -> gpui::Div {
        div().flex().w_full().justify_center().min_h_0()
    }

    /// The error banners over the Inbox or the cards under it, which scroll in a pane too low for
    /// them (low_pane.rs).
    fn card_run_around(
        &self,
        id: &'static str,
        cards: Vec<AnyElement>,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let run = match id {
            "chat-errors" => &self.error_run,
            _ => &self.card_run,
        };
        let chat = cx.weak_entity();
        run.around(id, cards, 8.0 * p.scale, move |cx| {
            let _ = chat.update(cx, |chat, cx| chat.notify_composer(cx));
        })
    }

    /// The frame the window's toasts sit above: the chat's controls as last laid out.
    pub(crate) fn toast_anchor_bounds(&self) -> Option<gpui::Bounds<gpui::Pixels>> {
        self.controls_bounds.get()
    }
}

/// The action's configured chord for a tooltip's key caps (empty when unbound), so rebinding it in Settings > Hotkeys changes the tooltip too.
pub(super) fn hotkey_chord(hotkey_id: Option<&str>) -> String {
    hotkey_id
        .and_then(crate::app::hotkeys::gpui_configured_hotkey_label)
        .unwrap_or_default()
}
