use super::{appearance::ChatAppearance, state::NativeChatView};
use crate::app::helpers::ThrottledAnimationExt as _;
use crate::app::hotkeys::{
    GPUI_DEFAULT_GHOSTEX_HOTKEYS, gpui_configured_hotkey_label, gpui_keystroke_from_shared_hotkey,
    gpui_migrated_hotkey_for_action, gpui_platform_hotkey_for_action,
};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Context, EntityInputHandler as _, Focusable as _, FontWeight,
    InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement, Styled, Window,
    div, px,
};
use gpui_component::tooltip::ManagedTooltipPlacement;
use serde::Deserialize;
use std::{collections::HashSet, sync::LazyLock};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ScrollBottom {
    label: String,
    edge_threshold: f32,
    height: f32,
    font_size: f32,
    padding_x: f32,
    bottom: f32,
    error_tone: ErrorTone,
    question_tone: ErrorTone,
    pill_gap: f32,
    question_flash_ms: u64,
    question_jump_margin: f32,
}

#[derive(Deserialize)]
struct ErrorTone {
    dark: ToneColors,
    light: ToneColors,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ToneColors {
    background: String,
    border: String,
    border_alpha: f32,
    text: String,
}

static SPEC: LazyLock<ScrollBottom> = LazyLock::new(|| {
    serde_json::from_str(include_str!(
        "../../../../../packages/gx-chat-core/visual/scroll-bottom.json"
    ))
    .expect("shared scroll button appearance")
});

pub(super) fn label() -> &'static str {
    &SPEC.label
}

pub(super) fn font_size() -> f32 {
    SPEC.font_size
}

/// How close to the transcript's end, unscaled, still counts as the bottom.
pub(super) fn edge_threshold() -> f32 {
    SPEC.edge_threshold
}

/// How long a jump's highlight stays on the question it landed on.
pub(super) fn question_flash_ms() -> u64 {
    SPEC.question_flash_ms
}

/// How far below the transcript's top a jump puts the question it lands on.
pub(super) fn question_jump_margin() -> f32 {
    SPEC.question_jump_margin
}

/// CDXC:SessionChat 2026-09-29 DECISION:
/// User: "remove the hotkey shown for the scroll to bottom indicator in the gpui app on desktop but show it in the tooltip by itself when i hover on it." The floating pill reads only "Scroll to bottom"; hovering it shows the configured shortcut alone, above the pill so it never covers the composer. The working row's icon pill (chat_pills.rs, 2026-10-15) has no text, so its tooltip names it before the shortcut.
pub(super) const TOOLTIP_PLACEMENT: ManagedTooltipPlacement =
    ManagedTooltipPlacement::Preferred(gpui_component::Placement::Top);

/// The configured shortcut's label, or `None` when the action has no hotkey.
pub(super) fn shortcut_label() -> Option<String> {
    gpui_configured_hotkey_label("scrollChatToBottom").filter(|label| !label.is_empty())
}

#[derive(Clone, Debug, PartialEq, gpui::Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(super) struct ScrollChatToBottom {
    shortcut: String,
}

#[derive(Default)]
struct RegisteredShortcuts {
    settings_rev: Option<u64>,
    shortcuts: HashSet<String>,
}
impl gpui::Global for RegisteredShortcuts {}

fn shortcut() -> Option<String> {
    let action = "scrollChatToBottom";
    let (_, default) = GPUI_DEFAULT_GHOSTEX_HOTKEYS
        .iter()
        .find(|(id, _)| *id == action)?;
    let settings = crate::shared_settings::shared_sidebar_settings_snapshot();
    let key = settings
        .object()
        .get("hotkeys")
        .and_then(|hotkeys| hotkeys.get(action))
        .and_then(serde_json::Value::as_str);
    let key = gpui_migrated_hotkey_for_action(action, key.unwrap_or(default), default);
    gpui_keystroke_from_shared_hotkey(gpui_platform_hotkey_for_action(action, key))
}

pub(super) fn register(cx: &mut App) {
    let rev = crate::shared_settings::shared_sidebar_settings_snapshot().revision();
    if cx
        .try_global::<RegisteredShortcuts>()
        .is_some_and(|reg| reg.settings_rev == Some(rev))
    {
        return;
    }
    if !cx.has_global::<RegisteredShortcuts>() {
        cx.set_global(RegisteredShortcuts::default());
    }
    cx.global_mut::<RegisteredShortcuts>().settings_rev = Some(rev);
    let Some(shortcut) = shortcut() else { return };
    if cx
        .global_mut::<RegisteredShortcuts>()
        .shortcuts
        .insert(shortcut.clone())
    {
        // Bound in the focused field's context too, the way search and zoom are: a binding on
        // `NativeChat` alone loses by depth to any binding of the same chord on the chat box.
        let bindings = ["NativeChat", "NativeChat > Input"].map(|context| {
            crate::app::hotkeys::gpui_runtime_key_binding(
                &shortcut,
                ScrollChatToBottom {
                    shortcut: shortcut.clone(),
                },
                Some(context),
                cx,
            )
        });
        cx.bind_keys(bindings);
    }
}

/// Leaf view for the floating ↓ "Scroll to bottom" button so showing or hiding it on scroll start
/// does not notify `NativeChatView` or invalidate `TranscriptHost`.
pub(crate) struct JumpDownHost {
    chat: gpui::WeakEntity<NativeChatView>,
}

impl JumpDownHost {
    pub(super) fn new(chat: gpui::WeakEntity<NativeChatView>) -> Self {
        Self { chat }
    }
}

impl gpui::Render for JumpDownHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        match self.chat.upgrade() {
            Some(chat) => chat.update(cx, |chat, cx| {
                let glass = crate::app::helpers::window_glass_active_in(window);
                let hosted = glass && crate::app::window::frosted_host::frosted_hosting_active();
                let p = ChatAppearance::current_with_glass(
                    &chat.snapshot,
                    crate::app::helpers::window_glass_active_for(chat.main_window),
                );
                let (jump_down, _) = chat.render_jump_down(&p, hosted, cx);
                jump_down.unwrap_or_else(|| div().into_any_element())
            }),
            None => div().into_any_element(),
        }
    }
}

impl NativeChatView {
    /// Renders the isolated ↓ jump-down button view.
    pub(super) fn render_jump_down_host(&self) -> AnyElement {
        gpui::AnyView::from(self.jump_down_host.clone()).into_any_element()
    }

    /// Notifies only `JumpDownHost` when `scroll_bottom_drawn` flips in overlay mode without
    /// active row motion, avoiding a full `NativeChatView` / `TranscriptHost` invalidation right
    /// as scrolling begins.
    pub(super) fn notify_scroll_bottom_changed(&self, cx: &mut Context<Self>) {
        if self.composer_overlay_active && self.row_motion.is_empty() {
            gpui::App::notify(cx, self.jump_down_host.entity_id());
        } else {
            cx.notify();
        }
    }

    /// Keep a focused question form field at its screen position while transcript rows stream.
    /// The form inputs are the text fields inside the transcript; the session note and docked
    /// question fields live beside the composer and do not move with this list.
    ///
    /// CDXC:SessionChat 2026-11-02 DECISION: User: "while focus is inside a transcript element (a questions form's fields, a note field, an inline page question), streaming content must not move that element on screen; when focus leaves, normal following resumes." Tail following pins the bottom and slides a focused form under its caret as new rows arrive, so focus pauses following at the current list position. Leaving the field resumes following when the list was following at focus; a reader who was scrolled up, or who scrolled while typing, keeps their position until they return to the bottom.
    pub(super) fn sync_transcript_focus_anchor(&mut self, window: &Window, cx: &App) {
        let focused = self
            .form_inputs
            .values()
            .any(|field| field.input.read(cx).focus_handle(cx).is_focused(window));
        if focused {
            let following = self.list.is_following_tail();
            // A reader already scrolled up is still in GPUI's Tail mode, which can re-engage when a
            // layout reaches the end. Focus holds Normal mode either way.
            if self.transcript_focus_follow.get().is_none() {
                self.transcript_focus_follow.set(Some(following));
                self.list.set_follow_mode(gpui::FollowMode::Normal);
            } else if following {
                self.list.set_follow_mode(gpui::FollowMode::Normal);
            }
        } else if let Some(resume) = self.transcript_focus_follow.take() {
            self.transcript_focus_field_top.set(None);
            // A disclosure that is still moving owns the handoff back to Tail mode.
            if self.disclosure_motion.borrow().follow_paused {
                return;
            }
            // An answer clicked meanwhile keeps the list still (answer_anchor.rs).
            if self.answer_hold_takes_focus_resume(resume) {
                return;
            }
            let top = self.list.logical_scroll_top();
            self.list.set_follow_mode(gpui::FollowMode::Tail);
            if !resume {
                self.list.scroll_to(top);
            }
        }
    }

    /// Paints nothing; placed after the transcript list so its paint reads where the focused form
    /// field was just painted. Normal mode keeps the anchored row still, but rows can still move
    /// the field: OpenCode regroups the finished turn into a summary row when the next one starts,
    /// and that row keeps changing above the form while the turn streams. So the field's own top is
    /// held: a frame that painted it elsewhere scrolls the list back by the difference. A wheel
    /// scroll re-records it (`follow_tail_if_wheel_reaches_end`), and so does the reveal that
    /// scrolls a growing box into view (`form_input_reveal_sync`).
    pub(super) fn focused_field_hold_sync(&self) -> AnyElement {
        let list = self.list.clone();
        let held = self.transcript_focus_field_top.clone();
        let stalled = self.transcript_focus_field_stalled.clone();
        let inputs: Vec<_> = self
            .form_inputs
            .values()
            .map(|entry| entry.input.clone())
            .collect();
        gpui::canvas(
            |_, _, _| {},
            move |_, _, window, cx| {
                let Some(top) = inputs.iter().find_map(|input| {
                    let state = input.read(cx);
                    state
                        .focus_handle(cx)
                        .is_focused(window)
                        .then(|| state.input_bounds().top())
                }) else {
                    held.set(None);
                    stalled.set(None);
                    return;
                };
                match held.get() {
                    Some(want) if (top - want).abs() > px(0.5) => {
                        let scroll_y = list.scroll_px_offset_for_scrollbar().y;
                        if stalled.get().is_some_and(|(prev_top, prev_y)| {
                            (prev_top - top).abs() <= px(0.5)
                                && (prev_y - scroll_y).abs() <= px(0.5)
                        }) {
                            return;
                        }
                        stalled.set(Some((top, scroll_y)));
                        list.scroll_by(top - want);
                        window.request_animation_frame();
                    }
                    Some(_) => {
                        stalled.set(None);
                    }
                    None => {
                        held.set(Some(top));
                        stalled.set(None);
                    }
                }
            },
        )
        .absolute()
        .size_0()
        .into_any_element()
    }

    pub(super) fn jump_to_bottom(&mut self, cx: &mut Context<Self>) {
        self.release_answer_hold();
        self.clear_message_hover();
        self.list.set_follow_mode(gpui::FollowMode::Tail);
        cx.notify();
    }

    pub(super) fn scroll_bottom_action(
        &mut self,
        action: &ScrollChatToBottom,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if shortcut().as_deref() != Some(action.shortcut.as_str()) {
            cx.propagate();
            return;
        }
        for input in self
            .input
            .iter()
            .chain(self.answer_input.iter().map(|(_, input)| input))
            .chain(self.async_answer_input.iter().map(|(_, input)| input))
        {
            if input.read(cx).focus_handle(cx).is_focused(window)
                && input.update(cx, |input, cx| {
                    input.marked_text_range(window, cx).is_some()
                })
            {
                cx.propagate();
                return;
            }
        }
        if self.composer_held_key.as_deref() != Some("scroll-to-bottom") {
            self.composer_held_key = Some("scroll-to-bottom".into());
            self.jump_to_bottom(cx);
        }
        cx.stop_propagation();
        window.prevent_default();
    }

    /// The toast that takes the pill's place: "Press Escape again to interrupt" while a first Escape
    /// waits, then the red "Agent was interrupted" (`interrupt` in
    /// `packages/gx-chat-core/src/composer/send.rs`).
    ///
    /// CDXC:SessionChat 2026-10-18 DECISION:
    /// User (2026-10-01): the Escape toast and the scroll-to-bottom pill must be centred on each other, in "exact same style", with the Escape one hiding the scroll one while it shows; the red "Agent was interrupted" one takes the same spot and look. The toasts take that slot and shape (in-window and in the frosted window), visual only: no click, hover, focus or tooltip. User (2026-10-15): the scroll-to-bottom pill left that slot for an icon pill on the working row (chat_pills.rs), so the toasts keep the floating slot on their own. User (2026-10-17, the working card): that pill rides on the working card. User (2026-10-18): the card sits in its own row right above the composer, outside the transcript, so the toasts keep the slot at the transcript's bottom edge, just above the card (supersedes the 2026-10-17 lift over a card pinned inside the transcript).
    pub(super) fn pill_toast(&self) -> Option<PillToast> {
        let toast = &self.snapshot["interruptToast"];
        Some(PillToast {
            text: toast["text"].as_str()?.to_string(),
            error: toast["tone"] == "error",
        })
    }

    /// A downward wheel that lands within the pill's edge threshold of the end has reached the
    /// bottom: the transcript follows its tail again. Called from the transcript's capture-phase
    /// wheel listener, before the list applies the same event, which keeps following on a downward
    /// scroll.
    pub(super) fn follow_tail_if_wheel_reaches_end(&self, event: &gpui::ScrollEvent, scale: f32) {
        // gpui's list turns wheel lines into 20px each (`ListElement::paint`).
        let delta = event.delta.pixel_delta(px(20.0)).y;
        // Two fingers laid down, or a swipe sideways along Flow's strip, move no list: a hold they
        // let go never handed the following back, and the rest of the turn ran on below the fold.
        if delta == px(0.0) {
            return;
        }
        // The reader moved the list on purpose: hold the focused field where it lands, and keep
        // the position they chose when the field loses focus.
        self.transcript_focus_field_top.set(None);
        if self.transcript_focus_follow.get().is_some() {
            self.transcript_focus_follow.set(Some(false));
        }
        self.release_answer_hold();
        if self.list.is_following_tail() || self.disclosure_motion.borrow().follow_paused {
            return;
        }
        if delta < px(0.0)
            && transcript_distance_to_end(&self.list, &self.spliced_height) + delta
                <= px(SPEC.edge_threshold * scale)
        {
            self.list.set_follow_mode(gpui::FollowMode::Tail);
        }
    }

    /// Before rows arrive (the core's splice, a message just sent, the status row): a reader within
    /// the pill's edge threshold of the end follows them, as the phone's list does. Nothing moves a
    /// reader a hold keeps in place (a clicked answer, a focused form field, a disclosure in motion,
    /// a long reply stopped at its top) or one dragging the scrollbar.
    ///
    /// CDXC:SessionChat 2026-11-14 WHY:
    /// GitHub issue #615: on the desktop, new messages often landed below the fold while the reader was at the end. gpui's list stops following on any scroll up, even a fraction of a pixel of trackpad momentum, and starts again only when a layout leaves the viewport within 1px of the end; a reader a few pixels short of it never followed again until they pressed the down pill. The phone follows whenever new content arrives while the reader is within the edge threshold (`autoscrollToTopThreshold` in Transcript.tsx). The desktop now asks the same question at the same moments, with the same threshold, and hides the pill within it (`transcript_left_bottom`), so "at the end" and "following" are one thing again.
    pub(super) fn follow_tail_if_near_end(&self) {
        if self.list.is_following_tail() || self.list.is_scrollbar_dragging() {
            return;
        }
        let held = self.answer_hold_active()
            || self.transcript_focus_follow.get().is_some()
            || self.disclosure_motion.borrow().follow_paused
            || self.reply_hold_placed();
        if held {
            return;
        }
        let scale = ChatAppearance::current(&self.snapshot).scale;
        if transcript_distance_to_end(&self.list, &self.spliced_height)
            <= px(SPEC.edge_threshold * scale)
        {
            self.list.set_follow_mode(gpui::FollowMode::Tail);
        }
    }

    /// Paints nothing; placed after the list so its prepaint reads the layout this frame just made,
    /// and redraws the jump-down button (or chat when needed) when the state drawn before that
    /// layout no longer matches it. That layout measured the rows replaced since the one before,
    /// so the height they were missing is let go here (`SplicedHeight`).
    pub(super) fn scroll_bottom_sync(&self, cx: &Context<Self>) -> AnyElement {
        let list = self.list.clone();
        let spliced = self.spliced_height.clone();
        let drawn = self.scroll_bottom_drawn.clone();
        let at_top = self.transcript_at_top.clone();
        let app = self.config.app.clone();
        let notify_target = if self.composer_overlay_active && self.row_motion.is_empty() {
            self.jump_down_host.entity_id()
        } else {
            cx.entity_id()
        };
        let away = self.status_out_of_sight.clone();
        let scale = ChatAppearance::current(&self.snapshot).scale;
        gpui::canvas(
            move |_, _, cx| {
                spliced.laid_out();
                let left = transcript_left_bottom(&list, &spliced, scale);
                let now_away = transcript_distance_to_end(&list, &spliced)
                    > super::status_row::status_height(scale);
                let ring = away.replace(now_away) != now_away;
                if drawn.replace(left) != left || ring {
                    cx.notify(notify_target);
                }
                let top = list.logical_scroll_top();
                let now_top = top.item_ix == 0 && top.offset_in_item <= px(0.0);
                if at_top.replace(now_top) != now_top
                    && let Some(app) = app.as_ref().and_then(|app| app.upgrade())
                {
                    cx.defer(move |cx| {
                        let _ = app.update(cx, |_, cx| cx.notify());
                    });
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_0()
        .into_any_element()
    }

    /// What still floats over the transcript's bottom edge: the Escape and "Agent was interrupted"
    /// toasts, and the saved copy's "Loading" pill (saved_copy_line.rs). "Scroll to bottom" and "Previous question" are buttons of their own
    /// (`render_jump_down`, chat_pills.rs).
    pub(super) fn scroll_bottom_button(&self, cx: &Context<Self>) -> AnyElement {
        let glass = crate::app::helpers::window_glass_active_for(self.main_window);
        let hosted = glass && crate::app::window::frosted_host::frosted_hosting_active();
        // Drawn in the pane over the transcript, the pill keeps the chat box's solid colours: the
        // glass's see-through washes would let the rows read through it. Over an art theme it
        // shows the blurred artwork under that colour (helpers/floating_glass.rs).
        let p = ChatAppearance::current_with_glass(&self.snapshot, hosted);
        let toast = self.pill_toast();
        let shown = toast.is_some();
        if hosted {
            let label = toast.map_or_else(String::new, |toast| toast.text);
            return pill_row(&p)
                .child(self.scroll_bottom_window_placeholder(shown, label, &p, cx))
                .into_any_element();
        }
        // The saved copy's "Loading" pill has the same place while no toast needs it.
        let Some(toast) = toast else {
            return self
                .render_saved_copy_pill(&p, cx)
                .unwrap_or_else(|| div().into_any_element());
        };
        let row = pill_row(&p);
        // The pill wears the composer's own chrome: the same opaque card fill, the 1px outline and
        // the inset top highlight session-chat-composer-focus.css gives both of them.
        let outline = if p.light {
            gpui::black().opacity(0.08)
        } else {
            gpui::white().opacity(0.05)
        };
        let highlight = gpui::white().opacity(if p.light { 0.0 } else { 0.03 });
        let (fill, border, text) = match toast.error {
            true => error_tone(p.light),
            false => (p.composer_background, outline, p.primary),
        };
        let backdrop = (!toast.error)
            .then(|| {
                crate::app::helpers::floating_glass_backdrop(
                    gpui::Corners::all(px(SPEC.height * p.scale / 2.0)),
                    fill,
                    p.light,
                )
            })
            .flatten();
        let fill = if backdrop.is_some() {
            gpui::transparent_black()
        } else {
            fill
        };
        row.child(
            pill_shape(div(), p.scale)
                .id("chat-interrupt-toast")
                .role(gpui::Role::Status)
                .aria_label(toast.text.clone())
                .relative()
                .children(backdrop)
                .border_color(border)
                .bg(fill)
                .text_color(text)
                .when(!toast.error, |pill| pill.child(pill_highlight(highlight)))
                .child(toast.text),
        )
        .into_any_element()
    }

    /// The ↓ "Scroll to bottom" button, while the reader is away from the bottom: a round button
    /// floating over the transcript's bottom edge at the right, right above the Inbox dock (or the
    /// chat box when there is no dock), its right edge on theirs. The second value says whether it
    /// is drawn in the pane over the rows, so the pane must not lift the rows' indicators above it
    /// (render.rs); under window glass it is drawn in a blurred window of its own instead.
    ///
    /// CDXC:SessionChat 2026-11-26 DECISION:
    /// User: "pls move the scroll to bottom button, place it on the right side above the inbox as a button pointing down so it doesn't keep pushing my other pills when it appears, which is annoying. make sure it has same bg style as the header of the inbox pls and should have outline like pills do". The ↓ leaves the chat box's pill strip for good and always floats here, so it coming and going never moves a pill. Its face is the open Inbox header's (the chat box's fill under the pills bar's tint, `STRIP_TINT`) and its edge the pills' 1px outline. Supersedes the 2026-10-17 ↓ at the leftmost of the pills (chat_pills.rs) and the lone pill that stepped aside for the strip. The phone does the same (`LoneScrollBottom` in WorkingCard.tsx).
    pub(super) fn render_jump_down(
        &self,
        p: &ChatAppearance,
        glass: bool,
        cx: &mut Context<Self>,
    ) -> (Option<AnyElement>, bool) {
        let overlay = super::frosted_overlay_window::FrostedOverlay::JumpDown;
        let shown = self.list.item_count() > 0 && self.scroll_bottom_drawn.get();
        let s = p.scale;
        let button = if glass {
            let shown = shown && !self.frosted_overlay_covered(overlay, cx);
            let report = self.frosted_overlay_reporter(overlay, shown, cx);
            if !shown {
                // Still painted, so its window closes when the button hides.
                return (
                    Some(div().absolute().size_0().child(report).into_any_element()),
                    false,
                );
            }
            div()
                .relative()
                .size(px(JUMP_DOWN_SIZE * s))
                .child(report)
                .into_any_element()
        } else if shown {
            // In the pane the button keeps the chat box's solid colours, as the pill does
            // (`scroll_bottom_button`).
            let solid = ChatAppearance::current(&self.snapshot);
            let button = self.jump_down_button(&solid, cx);
            let ring = self.lifted_jump_ring(&solid, cx);
            div()
                .relative()
                .child(button)
                .children(ring)
                .into_any_element()
        } else {
            self.indicator_overlay
                .set(super::indicator_overlay::JUMP_RING, None);
            return (None, false);
        };
        let row = self.floating_row(p, |column| column.justify_end().child(button));
        (Some(row.into_any_element()), !glass)
    }

    /// The place of the ↓ button and of the saved copy's pill: the chat box's column (composer.rs
    /// footer), so the button's right edge is the dock's, at the toasts' height over the
    /// transcript's bottom edge, so with the stack's own gap it sits just above the dock or the box.
    pub(super) fn floating_row(
        &self,
        p: &ChatAppearance,
        fill: impl FnOnce(gpui::Div) -> gpui::Div,
    ) -> gpui::Div {
        let s = p.scale;
        let column = div()
            .w_full()
            .max_w(px(768.0 * s))
            .px(px(16.0 * s))
            .when(p.composer_matches_transcript, |column| {
                self.with_transcript_width(column, p)
            });
        let column = self.on_its_way_with_the_card(column).flex();
        div()
            .absolute()
            .bottom(px(SPEC.bottom * s))
            .left_0()
            .right_0()
            .flex()
            .justify_center()
            .child(fill(column))
    }

    /// The turning ring round the ↓ button while the agent works and its status at the chat's end
    /// is scrolled out of sight (status_row.rs has the user's words). The pane draws it over the
    /// button when it can, so its frames wake nothing else.
    fn lifted_jump_ring(&self, p: &ChatAppearance, cx: &Context<Self>) -> Option<AnyElement> {
        let overlay = &self.indicator_overlay;
        if !self.status_ring_shown() {
            overlay.set(super::indicator_overlay::JUMP_RING, None);
            return None;
        }
        let still = cx.reduce_motion();
        if still || !self.indicators_lifted(cx.entity_id()) {
            overlay.set(super::indicator_overlay::JUMP_RING, None);
            return Some(jump_ring(p, still));
        }
        let (place, look) = (self.jump_ring.clone(), p.clone());
        overlay.set(
            super::indicator_overlay::JUMP_RING,
            Some(std::rc::Rc::new(move || {
                place.draw(jump_ring(&look, false))
            })),
        );
        Some(self.jump_ring.recorder())
    }

    fn jump_down_button(&self, p: &ChatAppearance, cx: &Context<Self>) -> AnyElement {
        use super::cursor::ChatCursor as _;
        let label = label().to_string();
        let tooltip = label.clone();
        let shortcut = shortcut_label().unwrap_or_default();
        jump_down_face(div().id("chat-scroll-bottom"), p)
            .tab_index(0)
            .role(gpui::Role::Button)
            .aria_label(label)
            .chat_cursor_pointer()
            .focus_visible(|style| style.border_color(p.ring))
            .block_mouse_except_scroll()
            .tooltip(move |window, cx| {
                crate::app::screenshot_mode::tooltip(tooltip.clone())
                    .keys(shortcut.clone())
                    .build(window, cx)
            })
            .on_click(cx.listener(|chat, _, _, cx| {
                cx.stop_propagation();
                chat.jump_to_bottom(cx)
            }))
            .into_any_element()
    }
}

/// The ↓ button's diameter, unscaled: the pills' 16px glyph with room around it.
pub(super) const JUMP_DOWN_SIZE: f32 = 28.0;

/// The ring itself, over the button's edge: a turning arc, or a whole quiet ring with Reduce Motion.
pub(super) fn jump_ring(p: &ChatAppearance, still: bool) -> AnyElement {
    let s = p.scale;
    let ring = div()
        .absolute()
        .top_0()
        .left_0()
        .size(px(JUMP_DOWN_SIZE * s));
    if still {
        return ring
            .rounded_full()
            .border(px(2.0 * s))
            .border_color(p.muted)
            .into_any_element();
    }
    ring.child(
        gpui::svg()
            .path("chat-working/ring")
            .size_full()
            .text_color(p.primary)
            .with_throttled_animation(
                "chat-jump-ring",
                std::time::Duration::from_millis(1600),
                |glyph, progress| {
                    glyph.with_transformation(gpui::Transformation::rotate(gpui::percentage(
                        progress,
                    )))
                },
            )
            .keep_phase(),
    )
    .into_any_element()
}

/// The ↓ button's look, in the pane and in its glass window: the shared floating face, the pills'
/// hover (chat_pills.rs) and the down arrow.
pub(super) fn jump_down_face(
    button: gpui::Stateful<gpui::Div>,
    p: &ChatAppearance,
) -> gpui::Stateful<gpui::Div> {
    let s = p.scale;
    let button = button
        .group("chat-jump-down")
        .flex_shrink_0()
        .size(px(JUMP_DOWN_SIZE * s));
    floating_face(button, p, Some("chat-jump-down")).child(super::chat_pills::pill_glyph(
        "titlebar/arrow-down.svg",
        p.primary,
        s,
    ))
}

/// The face of what floats over the transcript's bottom edge (the ↓ button, the saved copy's pill):
/// the open Inbox header's (the chat box's fill under the pills bar's tint, work_cards/header.rs
/// `work_dock_header`) and the pills' 1px outline. The tint is its own layer so it shows over the
/// glass's see-through wash too; it grows stronger while `hover_group` is hovered.
pub(super) fn floating_face(
    piece: gpui::Stateful<gpui::Div>,
    p: &ChatAppearance,
    hover_group: Option<&'static str>,
) -> gpui::Stateful<gpui::Div> {
    let s = p.scale;
    let tint = p.foreground.opacity(super::pills_strip::STRIP_TINT);
    let hover = p.foreground.opacity(super::pills_strip::STRIP_TINT + 0.06);
    piece
        .relative()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .overflow_hidden()
        .border(px(s))
        .border_color(p.foreground.opacity(0.1))
        .map(|piece| {
            // Over an art theme the button shows the blurred artwork under the chat box's colour
            // (helpers/floating_glass.rs); its frosted window has its own blur instead.
            match (!p.window_glass)
                .then(|| {
                    crate::app::helpers::floating_glass_backdrop(
                        gpui::Corners::all(px(JUMP_DOWN_SIZE * s / 2.0)),
                        p.composer_background,
                        p.light,
                    )
                })
                .flatten()
            {
                Some(backdrop) => piece.bg(gpui::transparent_black()).child(backdrop),
                None => piece.bg(p.composer_background),
            }
        })
        .child(
            div()
                .absolute()
                .inset_0()
                .rounded_full()
                .bg(tint)
                .when_some(hover_group, |tint, group| {
                    tint.group_hover(group, move |style| style.bg(hover))
                }),
        )
}

/// The centred row the toasts sit in, at the transcript's bottom edge, just above the
/// composer's stack.
fn pill_row(p: &ChatAppearance) -> gpui::Div {
    div()
        .absolute()
        .bottom(px(SPEC.bottom * p.scale))
        .w_full()
        .flex()
        .justify_center()
        .gap(px(SPEC.pill_gap * p.scale))
}

/// How far the viewport's bottom is above the transcript's end, as of the list's last layout,
/// counting the rows replaced since then at the height they had (`SplicedHeight`).
pub(super) fn transcript_distance_to_end(
    list: &gpui::ListState,
    spliced: &SplicedHeight,
) -> gpui::Pixels {
    list_distance_to_end(list) + spliced.0.get()
}

/// The list's own answer: rows it has not laid out since they were replaced count 0px in it.
fn list_distance_to_end(list: &gpui::ListState) -> gpui::Pixels {
    list.max_offset_for_scrollbar().y + list.scroll_px_offset_for_scrollbar().y
}

/// The height that rows replaced since the list's last layout took out from below the reader.
///
/// CDXC:SessionChat 2026-11-26 WHY:
/// GitHub issue #781: a reader scrolled up in a long chat (coordinator threads most of all) was thrown to the bottom while the agent kept working. gpui's list counts a replaced row as 0px until a layout measures it, and the core's splices are a prefix and suffix diff, so a finished turn regrouping into its summary, or a step rewriting the rows under it, takes their whole height out of the list at once. The chat asks whether the reader is at the end again before the list lays out (the next frame's rows, the status row, a message just sent: `follow_tail_if_near_end`), and that read the end as up to several hundred pixels nearer than it was, even below the viewport: reproduced in the web build at 200px from the end, read as -71px, after which following turned on and the list jumped to the end. Each splice of the transcript list goes through [`SplicedHeight::splice`], which keeps the height it took out from below the reader; every reader of the distance adds it back until the list's next layout measures the new rows (`scroll_bottom_sync`). Rows above the reader leave the distance unchanged, so they add nothing; nothing else changes about when the chat follows, so #615 (following a reader within the edge threshold) holds.
#[derive(Clone, Default)]
pub(super) struct SplicedHeight(std::rc::Rc<std::cell::Cell<gpui::Pixels>>);

impl SplicedHeight {
    /// Applies `splice` to `list` (the list's own splice and any re-anchoring after it) and keeps
    /// what it took off the distance to the end.
    pub(super) fn splice(&self, list: &gpui::ListState, splice: impl FnOnce()) {
        let before = list_distance_to_end(list);
        splice();
        let lost = before - list_distance_to_end(list);
        if lost > px(0.0) {
            self.0.set(self.0.get() + lost);
        }
    }

    /// The list laid out: what it measures again is its own.
    fn laid_out(&self) {
        self.0.set(px(0.0));
    }
}

/// The reader has left the bottom of the transcript: the "Scroll to bottom" pill shows, and new
/// rows arrive below the fold. Within the edge threshold the reader is at the end: the next rows
/// to arrive are followed (`follow_tail_if_near_end`).
///
/// CDXC:SessionChat 2026-10-04 WHY:
/// User (Windows): "we're not auto scrolling down to the bottom automatically even when i don't see the scroll to bottom [button]". The pill used to hide within the 10px edge threshold while gpui's list resumes following only within 1px of the end, so a reader a few pixels short of it saw neither the pill nor following. This is now the one definition: the pill hides exactly while the list follows or will at its next layout, `scroll_bottom_sync` redraws it from the layout just made (the render decides it from the previous one), and the edge threshold only widens what counts as reaching the end on a downward wheel (`follow_tail_if_wheel_reaches_end`). Only a scroll up stops following. The 1px half of this is superseded by the 2026-11-14 WHY on `follow_tail_if_near_end`: the pill again hides within the edge threshold, and the list now follows from there too.
pub(super) fn transcript_left_bottom(
    list: &gpui::ListState,
    spliced: &SplicedHeight,
    scale: f32,
) -> bool {
    !list.is_following_tail()
        && transcript_distance_to_end(list, spliced) > px(SPEC.edge_threshold * scale)
}

/// What the pill's slot shows instead of "Scroll to bottom".
pub(super) struct PillToast {
    pub(super) text: String,
    /// The red "Agent was interrupted" tone.
    pub(super) error: bool,
}

/// The pill's shape, shared by "Scroll to bottom", "Previous question" and the toasts that take
/// their place.
pub(super) fn pill_shape(pill: gpui::Div, scale: f32) -> gpui::Div {
    pill.relative()
        .overflow_hidden()
        .flex()
        .items_center()
        .justify_center()
        .h(px(SPEC.height * scale))
        .px(px(SPEC.padding_x * scale))
        .rounded_full()
        .border_1()
        .text_size(px(SPEC.font_size * scale))
        .font_weight(FontWeight::MEDIUM)
        .whitespace_nowrap()
}

/// Visual only, and inside the pill's own frame: the `inset 0 1px` highlight.
fn pill_highlight(highlight: gpui::Hsla) -> gpui::Div {
    div()
        .absolute()
        .top_0()
        .left_0()
        .right_0()
        .h(px(1.0))
        .bg(highlight)
}

/// The red tone's fill, border and text (`errorTone` in `scroll-bottom.json`).
pub(super) fn error_tone(light: bool) -> (gpui::Hsla, gpui::Hsla, gpui::Hsla) {
    tone_colors(&SPEC.error_tone, light)
}

/// The Previous question pill's fill, border and text (`questionTone` in `scroll-bottom.json`).
pub(super) fn question_tone(light: bool) -> (gpui::Hsla, gpui::Hsla, gpui::Hsla) {
    tone_colors(&SPEC.question_tone, light)
}

fn tone_colors(tone: &ErrorTone, light: bool) -> (gpui::Hsla, gpui::Hsla, gpui::Hsla) {
    let tone = if light { &tone.light } else { &tone.dark };
    let hex = |value: &str| -> gpui::Hsla {
        gpui::rgb(u32::from_str_radix(value.trim_start_matches('#'), 16).unwrap_or(0)).into()
    };
    (
        hex(&tone.background),
        hex(&tone.border).opacity(tone.border_alpha),
        hex(&tone.text),
    )
}

impl NativeChatView {
    /// The toasts' frosted window.
    ///
    /// CDXC:SessionChat 2026-11-29 DECISION:
    /// On the floating-windows survey (2026-11-29) the user picked "blurred art" (Q228), "picture" (Q229) and "inside" (Q230), after: "in terms of transparency im fine if we jus show the art blurred in the bg of those modals/tooltips instead of showing them as separte windows". The toasts' pill and the ↓ button are drawn in the pane on every platform, in the chat box's solid colours, over the theme's blurred artwork when one shows (helpers/floating_glass.rs); their frosted windows are no longer opened (`frosted_hosting_active`). Supersedes the 2026-09-23 decision that put the pill over a real blur of what is behind it.
    ///
    /// CDXC:SessionChat 2026-09-23 WHY:
    /// GPUI cannot blur behind an element inside a window, only behind a whole window, so the pill is drawn in a small blurred child window of its own (frosted_overlay_window.rs). This placeholder lays out an invisible pill of the same size where the in-window one would be and hands its bounds to that window. The pill stays down while something else sits over the pane (an app modal such as a floating page, a chat popup window, the account-switch card, the subagent viewer), or while it would stick out of the pane, because a window of its own would float above all of them.
    fn scroll_bottom_window_placeholder(
        &self,
        shown: bool,
        label: String,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        let overlay = super::frosted_overlay_window::FrostedOverlay::ScrollBottom;
        let shown = shown && !self.frosted_overlay_covered(overlay, cx);
        let report = self.frosted_overlay_reporter(overlay, shown, cx);
        if !shown {
            return div().absolute().size_0().child(report).into_any_element();
        }
        placeholder_pill(label, p).child(report).into_any_element()
    }
}

/// An invisible pill the size of the visible one, which a floating control's window is placed on.
pub(super) fn placeholder_pill(label: String, p: &ChatAppearance) -> gpui::Div {
    div()
        .relative()
        .flex()
        .items_center()
        .h(px(SPEC.height * p.scale))
        .px(px(SPEC.padding_x * p.scale))
        .border_1()
        .border_color(gpui::transparent_black())
        .text_color(gpui::transparent_black())
        .text_size(px(SPEC.font_size * p.scale))
        .font_weight(FontWeight::MEDIUM)
        .whitespace_nowrap()
        .child(label)
}
