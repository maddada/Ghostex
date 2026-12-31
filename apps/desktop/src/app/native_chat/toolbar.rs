use super::composer_rows::{BUTTON_GAP, BUTTON_SIZE, ROW_GAP};
use super::{appearance::ChatAppearance, cursor::ChatCursor as _, state::NativeChatView};
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use serde_json::{Value, json};

/// CDXC:SessionChat 2026-10-20 DECISION:
/// User: "please remove the summary mode button from the composer (it's already there under view mode) also please remove the stash prompt button and instead move it under the ... more actions button as the 2nd from the bottom there". Summary mode lives only in More actions > View, Stash prompt is a More actions row (actions.rs, `stash_menu_row`); supersedes the 2026-09-11 decision that put Summary mode on this row.
///
/// CDXC:SessionChat 2026-12-22 DECISION:
/// User, on the pictures of the built chat box: "let's remove + button, show ... instead, terminal button needs to be closer to the send button also we need to order these buttons on the right: ... | terminal | voice | send button". The row is ••• (with Note after it while there is one), Terminal View, Dictate and Send, all round; attaching is the first row under ••• (actions.rs, `attach_row`) and has no button of its own. Supersedes the paperclip button. The phone's NativeComposer.tsx matches.
/// This order is also the order controls fold into More actions. Files and links left this row for More actions on 2026-10-15 (actions.rs, `files_links_row`). On the phone, attaching left the rows under ••• for a tile above them on 2026-12-26 (gx-core sidebar_menu/layout.rs, `phone_chat_more`).
///
/// CDXC:SessionChat 2026-12-31 DECISION:
/// User: "I think we need to move the maximize button that appears in mobile and desktop chat box to be to the left of the 3 dots button". From four lines of text it stands directly left of •••, or where ••• would be in a box without one, looking like its neighbours; in the maximized box Minimize stands on the same spot of the screen (maximized.rs), so a second click undoes the first. The row is lined up at its right, so nothing right of the button moves when it comes or goes, and its width always counts (`composer_maximize_has_place`). In a narrow box Note folds first, then Terminal View, then the model's name is cut; ••• and Send never give way. Supersedes the text's top right corner of 2026-12-22.
///
/// CDXC:SessionChat 2026-10-20 DECISION:
/// User: "Please make the dictation button always show up here. At the bottom right next to the send button." Dictate is not in this list: `render_toolbar` draws it right before Send and it never folds into More actions. The phone does the same (apps/mobile/app/src/chat/native/composer/menus.ts).
pub(super) const COMPOSER_CONTROLS: [(&str, &str, &str, &str); 2] = [
    ("note", "sessionNote", "Note", "titlebar/note.svg"),
    (
        "terminal",
        "terminalView",
        "Terminal View",
        "titlebar/terminal-2.svg",
    ),
];

/// The Copy Report pill's width at scale 1 (icon, gap, label and padding), reserved while it shows.
const COPY_REPORT_PILL_WIDTH: f32 = 108.0;
/// Reserved width at scale 1 for a converted v1 coordinator's "Open v2" button. The offer to move
/// to v2 is the strip's chip (coordinator_v2_chip.rs).
const OPEN_V2_PILL_WIDTH: f32 = 76.0;

pub(super) fn busy_wait_phrase(busy_coordinator: bool, busy_threads: usize) -> String {
    match (busy_coordinator, busy_threads) {
        (true, 0) => "this coordinator".to_string(),
        (false, 1) => "1 active helper".to_string(),
        (false, n) => format!("{n} active helpers"),
        (true, 1) => "this coordinator and 1 active helper".to_string(),
        (true, n) => format!("this coordinator and {n} active helpers"),
    }
}

/// Where the composer buttons that open a menu were last painted: each menu lines up with its
/// button's right edge (`MenuSide::Right`).
#[derive(Default)]
pub(super) struct ComposerButtonBounds {
    pub(super) more_actions: std::rc::Rc<std::cell::Cell<gpui::Bounds<gpui::Pixels>>>,
    pub(super) send: std::rc::Rc<std::cell::Cell<gpui::Bounds<gpui::Pixels>>>,
    pub(super) dictate: std::rc::Rc<std::cell::Cell<gpui::Bounds<gpui::Pixels>>>,
}

impl ComposerButtonBounds {
    pub(super) fn cell(
        &self,
        action: &str,
    ) -> Option<std::rc::Rc<std::cell::Cell<gpui::Bounds<gpui::Pixels>>>> {
        match action {
            "moreActions" => Some(self.more_actions.clone()),
            "dictate" => Some(self.dictate.clone()),
            _ => None,
        }
    }
}

/// The button's painted bounds, or a point at `position` before its first paint.
pub(super) fn button_trigger(
    bounds: gpui::Bounds<gpui::Pixels>,
    position: gpui::Point<gpui::Pixels>,
) -> gpui::Bounds<gpui::Pixels> {
    if bounds.size.width > px(0.0) {
        bounds
    } else {
        gpui::Bounds::new(position, gpui::size(px(0.0), px(0.0)))
    }
}

/// The Attach shortcut's menu, so a second press closes it.
const ATTACH_PATH_TRIGGER: &str = "chat-attach-path";

impl NativeChatView {
    pub(super) fn composer_control_overflowed(&self, id: &str) -> bool {
        self.snapshot["composerOverflow"]["overflowed"]
            .as_array()
            .is_some_and(|ids| ids.iter().any(|value| value.as_str() == Some(id)))
            || self.composer_control_folded(id)
    }

    /// A control Settings > Chat Box keeps in More actions instead of the row (gx-chat-core
    /// `composer/row.rs`).
    pub(super) fn composer_control_folded(&self, id: &str) -> bool {
        self.snapshot["composerRow"]["folded"]
            .as_array()
            .is_some_and(|ids| ids.iter().any(|value| value.as_str() == Some(id)))
    }

    /// React rendered each of these controls only when the host handed it the handler
    /// (`onSessionNote`, `onStash`, `onAttach`, the Terminal View switch); the core projects
    /// the same answer under `composerActions` so a control that cannot do anything is not drawn.
    pub(super) fn composer_control_available(&self, id: &str) -> bool {
        // Dictation is the platform's own (`dictation.rs`), so the core does not gate it.
        if id == "dictate" {
            return super::dictation::dictation_drawn();
        }
        let actions = &self.snapshot["composerActions"];
        actions.is_null() || actions[id] != false
    }

    /// Stash prompt: stashes the draft, or opens the saved prompts when the chat box is empty.
    /// The More actions row, the Stash Prompt hotkey and the toolbar all end here.
    pub(crate) fn stash_prompt_or_open_saved(&mut self, cx: &mut Context<Self>) {
        if self.draft.trim().is_empty() {
            self.host("stashedPrompts", json!({}), cx);
        } else {
            self.invoke(json!({"type":"stash","text":self.draft,"draftVersion":{"draftId":self.draft_id,"revision":self.draft_revision}}),cx);
        }
    }

    /// What attaching offers when there is more than one thing to pick; empty when it goes straight
    /// to the system's picker.
    pub(super) fn attach_rows(&self) -> Vec<Value> {
        let secret = self.can_attach_secret();
        if !cfg!(target_os = "linux") && !secret {
            return Vec::new();
        }
        let mut rows = if cfg!(target_os = "linux") {
            vec![
                json!({"label":"Images or files…","iconPath":"titlebar/photo.svg","command":{"type":"host","action":"pickAttachments","requestId":"native-chat-attachments","selection":"files"}}),
                json!({"label":"Folders…","iconPath":"titlebar/folder.svg","command":{"type":"host","action":"pickAttachments","requestId":"native-chat-attachments","selection":"folders"}}),
            ]
        } else {
            vec![
                json!({"label":"Images or files…","iconPath":"titlebar/photo.svg","command":{"type":"host","action":"pickAttachments","requestId":"native-chat-attachments"}}),
            ]
        };
        if secret {
            rows.push(json!({"label":"Secret","iconPath":"titlebar/lock.svg","command":{"type":"answerSecretRequest","requestId":"composer-secret","open":true}}));
        }
        rows
    }

    pub(super) fn perform_composer_action(
        &mut self,
        action: &str,
        position: gpui::Point<gpui::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            "moreActions" => self.show_actions(position, window, cx),
            "maximizeComposer" => self.toggle_maximized(window, cx),
            "dictate" => self.toggle_dictation(window, cx),
            "transcribePreviousDictation" => self.transcribe_previous_dictation(window, cx),
            "dictationHistory" => self.open_dictation_history(cx),
            "attachPath" => {
                let rows = self.attach_rows();
                if rows.is_empty() {
                    self.host(
                        "pickAttachments",
                        json!({"requestId":"native-chat-attachments"}),
                        cx,
                    );
                } else if !self.chat_menu_toggled_shut(ATTACH_PATH_TRIGGER, cx) {
                    self.menu_side = Some(super::option_menu::MenuSide::Right);
                    let trigger =
                        button_trigger(self.composer_button_bounds.more_actions.get(), position);
                    self.show_chat_menu(rows, trigger, 200.0, window, cx)
                }
            }
            "photoOrFile" => self.host(
                "pickAttachments",
                json!({"requestId":"native-chat-attachments","selection":"files"}),
                cx,
            ),
            "stashPrompt" => self.stash_prompt_or_open_saved(cx),
            "sessionNote" => self.invoke(json!({"type":"toggleNote"}), cx),
            "filesLinks" => self.invoke(json!({"type":"filesLinks"}), cx),
            "controlPanel" => self.open_control_panel(cx),
            _ => self.host(action, json!({}), cx),
        }
    }

    fn coordinator_v2_toolbar_width(&self) -> f32 {
        let v2 = &self.snapshot["coordinatorV2"];
        if v2["eligible"] != true && v2["convertedTo"].is_object() {
            OPEN_V2_PILL_WIDTH + 6.0
        } else {
            0.0
        }
    }

    fn render_coordinator_v2_toolbar_button(
        &self,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let v2 = &self.snapshot["coordinatorV2"];
        if !v2.is_object() || v2["eligible"] == true {
            return None;
        }
        let s = p.scale;
        let target = v2["convertedTo"].as_object()?;
        let target_pid = target.get("projectId")?.as_str()?.trim().to_string();
        let target_sid = target.get("sessionId")?.as_str()?.trim().to_string();
        if target_pid.is_empty() || target_sid.is_empty() {
            return None;
        }
        Some(
            div()
                .id("chat-coordinator-open-v2")
                .role(gpui::Role::Button)
                .aria_label("Open v2 coordinator")
                .flex()
                .items_center()
                .flex_shrink_0()
                .h(px(28.0 * s))
                .px(px(9.0 * s))
                .rounded_full()
                .border(px(s))
                .border_color(p.foreground.opacity(0.14))
                .bg(p.foreground.opacity(0.03))
                .text_size(px(12.0 * s))
                .line_height(px(16.0 * s))
                .font_weight(FontWeight::MEDIUM)
                .whitespace_nowrap()
                .text_color(p.foreground)
                .chat_cursor_pointer()
                .hover(|style| style.bg(p.foreground.opacity(0.1)))
                .tooltip(|window, cx| {
                    crate::app::native_sidebar::tooltips::compact_card_tooltip(
                        "Open your new v2 coordinator. Open items left on this v1 backup stay silenced.".to_string(),
                        260.0,
                        window,
                        cx,
                    )
                })
                .child("Open v2")
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.host(
                        "openAgentSession",
                        json!({
                            "projectId": target_pid,
                            "sessionId": target_sid,
                        }),
                        cx,
                    );
                }))
                .into_any_element(),
        )
    }

    pub(super) fn render_toolbar(
        &self,
        p: &ChatAppearance,
        window: &gpui::Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        if self.is_page_box() {
            return self.page_box_toolbar(p, window, cx);
        }
        // A Ghostex Collab guest's chat box: how their message is handled, and Send. Nothing the
        // owner's chat box does to the agent, its model or this computer.
        if self.collab_guest() {
            return div()
                .flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .justify_between()
                .gap(px(8.0 * p.scale))
                .child(
                    div()
                        .min_w_0()
                        .text_size(px(12.0 * p.scale))
                        .text_color(p.muted)
                        .truncate()
                        .children(self.collab_guest_note()),
                )
                .child(self.render_send_control(p, window, cx))
                .into_any_element();
        }
        let mut toolbar = div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap(px(BUTTON_GAP * p.scale));
        let maximize = if self.maximized_window.is_some() {
            Some(self.host_button("maximizeComposer", "titlebar/minimize.svg", p, cx))
        } else if self.composer_expand_shown() {
            Some(self.host_button("maximizeComposer", "titlebar/maximize.svg", p, cx))
        } else {
            None
        };
        if self.in_gx_air {
            return self.finish_toolbar(toolbar.children(maximize), p, window, cx);
        }
        if let Some(v2_button) = self.render_coordinator_v2_toolbar_button(p, cx) {
            toolbar = toolbar.child(v2_button);
            // The one thing left of the button's place, which it would push away.
            if maximize.is_none() && self.composer_maximize_has_place() {
                toolbar = toolbar.child(div().flex_shrink_0().size(px(BUTTON_SIZE * p.scale)));
            }
        }
        toolbar = toolbar.children(maximize).child(self.host_button(
            "moreActions",
            "titlebar/dots.svg",
            p,
            cx,
        ));
        for (id, action, _, icon) in COMPOSER_CONTROLS {
            if self.composer_control_overflowed(id) || !self.composer_control_available(id) {
                continue;
            }
            // CDXC:SessionChat 2026-10-25 DECISION: User: Copy Report shows "when the chat composer shows red", i.e. while the Terminal View glyph reads not ready, so its pill sits right before that glyph. The phone's NativeComposer.tsx matches.
            if id == "terminal" && self.copy_report_pill_shown() {
                toolbar = toolbar.child(self.render_copy_report_pill(p, cx));
            }
            // The Terminal View control also carries the agent CLI's readiness tint and screen preview.
            toolbar = toolbar.child(if id == "terminal" {
                self.render_terminal_view_button(p, cx)
            } else {
                self.host_button(action, icon, p, cx)
            });
        }
        self.finish_toolbar(toolbar, p, window, cx)
    }

    /// The row's end, which every box has: Dictate and Send.
    fn finish_toolbar(
        &self,
        mut toolbar: gpui::Div,
        p: &ChatAppearance,
        window: &gpui::Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        if self.composer_control_available("dictate") {
            let icon = if self.dictating(cx) {
                "titlebar/player-stop.svg"
            } else {
                "titlebar/microphone.svg"
            };
            toolbar = toolbar.child(self.host_button("dictate", icon, p, cx));
        }
        toolbar
            .child(self.render_send_control(p, window, cx))
            .into_any_element()
    }

    /// The controls the row can fold, in order, and the buttons' whole width with all of them on.
    fn composer_toolbar_parts(&self, p: &ChatAppearance) -> (Vec<&'static str>, f32) {
        // A control the host cannot serve is never drawn, so it must not claim room either.
        let controls: Vec<&'static str> = COMPOSER_CONTROLS
            .iter()
            .map(|(id, ..)| *id)
            .filter(|id| self.composer_control_available(id) && !self.composer_control_folded(id))
            .collect();
        // More actions and Send, the place of Maximize or Minimize, each drawn control and Dictate, with the gaps between them.
        let buttons = 2
            + usize::from(self.composer_maximize_has_place())
            + controls.len()
            + usize::from(self.composer_control_available("dictate"));
        let report_pill = if self.copy_report_pill_shown() && controls.contains(&"terminal") {
            COPY_REPORT_PILL_WIDTH + BUTTON_GAP
        } else {
            0.0
        };
        let width = buttons as f32 * (BUTTON_SIZE + BUTTON_GAP) - BUTTON_GAP
            + report_pill
            + self.coordinator_v2_toolbar_width();
        (controls, width * p.scale)
    }

    /// What a control takes off the row when it folds: Copy Report goes with Terminal View.
    fn composer_control_width(&self, id: &str) -> f32 {
        if id == "terminal" && self.copy_report_pill_shown() {
            BUTTON_SIZE + BUTTON_GAP + COPY_REPORT_PILL_WIDTH
        } else {
            BUTTON_SIZE
        }
    }

    /// Reports the box's width to the chat core, which says which controls fit it. Placed over the
    /// box's whole inner width.
    pub(super) fn composer_measurement(
        &self,
        p: &ChatAppearance,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let options_width = self.option_pills_width(p, window);
        let scale = p.scale;
        // With the merged model picker there is no options pill to move into More actions.
        let has_overflow_options = (self.snapshot["optionLabels"]["showOptions"] == true
            && !self.snapshot["modelMenu"].is_object())
            || self.snapshot["contextMeter"].is_object();
        let (controls, actions_width) = self.composer_toolbar_parts(p);
        let controls: Vec<Value> = controls
            .iter()
            .map(|id| json!({"id":id,"width":self.composer_control_width(id)*scale}))
            .collect();
        let chat = cx.weak_entity();
        gpui::canvas(
            move |bounds, window, cx| {
                let measurements = json!({
                    "available":bounds.size.width.as_f32(), "options":options_width,
                    "actions":actions_width, "footerGap":ROW_GAP*scale, "actionGap":BUTTON_GAP*scale,
                    "clearance":16.0*scale,
                    "hasOverflowOptions":has_overflow_options,
                    "controls":controls.clone(),
                });
                let chat = chat.clone();
                window.defer(cx, move |_, cx| {
                    let _ = chat.update(cx, |chat, cx| {
                        if chat.composer_measurements.as_ref() == Some(&measurements) {
                            return;
                        }
                        // CDXC:SessionChat 2026-10-10 WHY: while a panel slides the composer's width changes every frame, and each measurement the core hears makes it rebuild the whole thread's document, which in a very long thread made the slide stutter. The fit below is applied every frame; the core hears the width the slide settles at (the settling frame refreshes every view).
                        let sliding = crate::terminal_element::grid_resize_held();
                        if !sliding {
                            chat.composer_measurements = Some(measurements.clone());
                        }
                        // Geometry is available before the session is. Apply the fit rules
                        // immediately, including while the controller is still booting.
                        if let Ok(measured) = serde_json::from_value(measurements.clone()) {
                            let fit = json!(
                                ghostex_gx_chat_core::composer::layout::fit_composer_controls(
                                    &measured,
                                )
                            );
                            if chat.snapshot["composerOverflow"] != fit {
                                std::sync::Arc::make_mut(&mut chat.snapshot)["composerOverflow"] =
                                    fit;
                                cx.notify();
                            }
                        }
                        if chat.composer_ready && !sliding {
                            chat.invoke(
                                json!({"type":"measureComposer","measurements":measurements}),
                                cx,
                            );
                        }
                    });
                });
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full()
        .into_any_element()
    }
}
