use super::{appearance::ChatAppearance, cursor::ChatCursor as _, state::NativeChatView};
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, px, svg,
};
use serde_json::{Value, json};

/// CDXC:SessionChat 2026-10-20 DECISION:
/// User: "please remove the summary mode button from the composer (it's already there under view mode) also please remove the stash prompt button and instead move it under the ... more actions button as the 2nd from the bottom there". Summary mode lives only in More actions > View, Stash prompt is a More actions row (actions.rs, `stash_menu_row`); supersedes the 2026-09-11 decision that put Summary mode on this row.
/// This order is also the order controls fold into More actions. Files and links left this row for More actions on 2026-10-15 (actions.rs, `files_links_row`).
///
/// CDXC:SessionChat 2026-10-20 DECISION:
/// User: "Please make the dictation button always show up here. At the bottom right next to the send button." Dictate is not in this list: `render_toolbar` draws it right before Send and it never folds into More actions. The phone does the same (apps/mobile/app/src/chat/native/composer/menus.ts).
pub(super) const COMPOSER_CONTROLS: [(&str, &str, &str, &str); 4] = [
    ("note", "sessionNote", "Note", "titlebar/note.svg"),
    (
        "attach",
        "attachPath",
        "Attach a file or folder",
        "titlebar/paperclip.svg",
    ),
    (
        "maximize",
        "maximizeComposer",
        "Maximize chat box",
        "titlebar/maximize.svg",
    ),
    (
        "terminal",
        "terminalView",
        "Terminal View",
        "titlebar/terminal-2.svg",
    ),
];

/// The Copy Report pill's width at scale 1 (icon, gap, label and padding), reserved while it shows.
const COPY_REPORT_PILL_WIDTH: f32 = 108.0;
/// Reserved width at scale 1 for the coordinator toolbar's v2 upgrade / backup button.
const UPGRADE_V2_PILL_WIDTH: f32 = 114.0;
const OPEN_V2_PILL_WIDTH: f32 = 76.0;

fn busy_wait_phrase(busy_coordinator: bool, busy_threads: usize) -> String {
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
    pub(super) attach: std::rc::Rc<std::cell::Cell<gpui::Bounds<gpui::Pixels>>>,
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
            "attachPath" => Some(self.attach.clone()),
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

/// The Linux Attach button's trigger id, so a second press closes its Files/Folders menu.
const ATTACH_PATH_TRIGGER: &str = "chat-attach-path";

impl NativeChatView {
    pub(super) fn composer_control_overflowed(&self, id: &str) -> bool {
        self.snapshot["composerOverflow"]["overflowed"]
            .as_array()
            .is_some_and(|ids| ids.iter().any(|value| value.as_str() == Some(id)))
            || self.composer_control_folded(id)
    }

    /// A control Settings > Experience keeps in More actions instead of the row (gx-chat-core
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
            "attachPath"
                if cfg!(target_os = "linux")
                    && self.chat_menu_toggled_shut(ATTACH_PATH_TRIGGER, cx) => {}
            "attachPath" if cfg!(target_os = "linux") => {
                self.menu_side = Some(super::option_menu::MenuSide::Right);
                let trigger = button_trigger(self.composer_button_bounds.attach.get(), position);
                self.show_chat_menu(vec![
                    json!({"label":"Images or files…","iconPath":"titlebar/photo.svg","command":{"type":"host","action":"pickAttachments","requestId":"native-chat-attachments","selection":"files"}}),
                    json!({"label":"Folders…","iconPath":"titlebar/folder.svg","command":{"type":"host","action":"pickAttachments","requestId":"native-chat-attachments","selection":"folders"}}),
                ], trigger, 200.0, window, cx)
            }
            "attachPath" => self.host(
                "pickAttachments",
                json!({"requestId":"native-chat-attachments"}),
                cx,
            ),
            "stashPrompt" => self.stash_prompt_or_open_saved(cx),
            "sessionNote" => self.invoke(json!({"type":"toggleNote"}), cx),
            "filesLinks" => self.invoke(json!({"type":"filesLinks"}), cx),
            _ => self.host(action, json!({}), cx),
        }
    }

    /// Non-interactive visual mirror of the collapsed toolbar (`...` + Send) positioned in its
    /// exact collapsed slot, faded in as the box settles shut and faded out as it lifts open.
    pub(super) fn render_compact_toolbar_overlay(
        &self,
        opacity: f32,
        p: &ChatAppearance,
    ) -> AnyElement {
        let s = p.scale;
        let metrics = &*super::composer_animation::METRICS;
        let mut row = div()
            .absolute()
            .top(px(metrics.collapsed_padding_block_px * s))
            .right(px(16.0 * s))
            .h(px(
                super::composer_animation::COLLAPSED_ROW_MIN_HEIGHT_PX * s
            ))
            .flex()
            .items_center()
            .gap(px(6.0 * s))
            .opacity(opacity);
        if !self.collab_guest() {
            let issue_tint = self.snapshot["composerRow"]["terminalIssue"]
                .as_str()
                .map(|_| gpui::Hsla::from(gpui::rgb(0xf0a3a3)));
            let pressed = self.chat_menu_is_open(super::actions::MORE_ACTIONS_TRIGGER);
            let mut dots = div()
                .size(px(28.0 * s))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full();
            if pressed {
                dots = dots.bg(p.border);
            }
            dots = dots.child(
                gpui::svg()
                    .path("titlebar/dots.svg")
                    .size(px(16.0 * s))
                    .text_color(if let Some(tint) = issue_tint {
                        tint
                    } else if pressed {
                        p.control_primary
                    } else {
                        p.primary
                    }),
            );
            row = row.child(dots);
        }
        row.child(self.render_send_control_visual(p))
            .into_any_element()
    }

    fn coordinator_v2_toolbar_width(&self) -> f32 {
        let v2 = &self.snapshot["coordinatorV2"];
        if v2["eligible"] == true {
            UPGRADE_V2_PILL_WIDTH + 6.0
        } else if v2["convertedTo"].is_object() {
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
        if !v2.is_object() {
            return None;
        }
        let s = p.scale;
        if v2["eligible"] == true {
            let queued = v2["queued"] == true;
            let idle = v2["idle"] == true;
            let busy_coordinator = v2["busyCoordinator"] == true;
            let busy_threads = v2["busyThreadCount"].as_u64().unwrap_or(0) as usize;
            let (icon, label, tooltip_text) = if queued {
                let waiting_on = if busy_coordinator || busy_threads > 0 {
                    busy_wait_phrase(busy_coordinator, busy_threads)
                } else {
                    "active work".to_string()
                };
                (
                    "titlebar/clock.svg",
                    "Queued for v2",
                    format!(
                        "Waiting for {waiting_on} to finish, then upgrading to v2 automatically (moves open work without v1 instructions). Click to cancel."
                    ),
                )
            } else if !idle {
                let waiting_on = busy_wait_phrase(busy_coordinator, busy_threads);
                (
                    "titlebar/coordinator-crown-points.svg",
                    "Upgrade to v2",
                    format!(
                        "Busy ({waiting_on}). Click to queue Upgrade to v2 so it moves open work automatically when everything goes idle."
                    ),
                )
            } else {
                (
                    "titlebar/coordinator-crown-points.svg",
                    "Upgrade to v2",
                    "Start a v2 coordinator, move open work over (never v1 instructions or playbook), and keep this v1 open as a silenced backup told to forward new work.".to_string(),
                )
            };
            return Some(
                div()
                    .id("chat-coordinator-upgrade-v2")
                    .role(gpui::Role::Button)
                    .aria_label(label)
                    .flex()
                    .items_center()
                    .flex_shrink_0()
                    .h(px(28.0 * s))
                    .gap(px(5.0 * s))
                    .px(px(9.0 * s))
                    .rounded_full()
                    .border(px(s))
                    .border_color(p.foreground.opacity(if queued { 0.24 } else { 0.14 }))
                    .bg(p.foreground.opacity(if queued { 0.08 } else { 0.03 }))
                    .text_size(px(12.0 * s))
                    .line_height(px(16.0 * s))
                    .font_weight(FontWeight::MEDIUM)
                    .whitespace_nowrap()
                    .text_color(p.foreground)
                    .chat_cursor_pointer()
                    .hover(|style| style.bg(p.foreground.opacity(0.1)))
                    .tooltip(move |window, cx| {
                        crate::app::native_sidebar::tooltips::compact_card_tooltip(
                            tooltip_text.clone(),
                            280.0,
                            window,
                            cx,
                        )
                    })
                    .child(
                        svg()
                            .path(icon)
                            .size(px(12.5 * s))
                            .flex_shrink_0()
                            .text_color(p.foreground.opacity(0.88)),
                    )
                    .child(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.host("convertCoordinatorToV2", json!({ "cancel": queued }), cx);
                    }))
                    .into_any_element(),
            );
        }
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

    pub(super) fn render_toolbar(&self, p: &ChatAppearance, cx: &Context<Self>) -> AnyElement {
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
                .child(self.render_send_control(p, cx))
                .into_any_element();
        }
        let mut toolbar = div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap(px(6.0 * p.scale));
        if !self.composer_animation.shown_collapsed()
            && let Some(v2_button) = self.render_coordinator_v2_toolbar_button(p, cx)
        {
            toolbar = toolbar.child(v2_button);
        }
        toolbar = toolbar.child(self.host_button("moreActions", "titlebar/dots.svg", p, cx));
        for (id, action, _, icon) in COMPOSER_CONTROLS {
            if self.composer_animation.shown_collapsed()
                || self.composer_control_overflowed(id)
                || !self.composer_control_available(id)
            {
                continue;
            }
            let icon = match id {
                "maximize" if self.maximized_window.is_some() => "titlebar/minimize.svg",
                _ => icon,
            };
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
        if !self.composer_animation.shown_collapsed() && self.composer_control_available("dictate")
        {
            let icon = if self.dictating(cx) {
                "titlebar/player-stop.svg"
            } else {
                "titlebar/microphone.svg"
            };
            toolbar = toolbar.child(self.host_button("dictate", icon, p, cx));
        }
        toolbar
            .child(self.render_send_control(p, cx))
            .into_any_element()
    }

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
        // A control the host cannot serve is never drawn, so it must not claim room either.
        let controls: Vec<Value> = COMPOSER_CONTROLS
            .iter()
            .filter(|(id, _, _, _)| {
                self.composer_control_available(id) && !self.composer_control_folded(id)
            })
            .map(|(id, _, _, _)| json!({"id":id,"width":28.0*scale}))
            .collect();
        // More actions, each drawn control, Dictate (never folded) and Send, with the gaps between them.
        let buttons = 1 + controls.len() + usize::from(self.composer_control_available("dictate"));
        let report_pill =
            if self.copy_report_pill_shown() && !self.composer_control_folded("terminal") {
                COPY_REPORT_PILL_WIDTH + 6.0
            } else {
                0.0
            };
        let v2_pill = self.coordinator_v2_toolbar_width();
        let actions_width = (buttons as f32 * (28.0 + 6.0) + 24.0 + report_pill + v2_pill) * scale;
        let chat = cx.weak_entity();
        gpui::canvas(
            move |bounds, window, cx| {
                let measurements = json!({
                    "available":bounds.size.width.as_f32(), "options":options_width,
                    "actions":actions_width, "footerGap":8.0*scale, "actionGap":6.0*scale,
                    "clearance":16.0*scale, "hasOverflowOptions":has_overflow_options,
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
