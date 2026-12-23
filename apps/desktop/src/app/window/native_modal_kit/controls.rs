use super::*;
use gpui::Focusable as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    Animation, AnimationExt as _, AnyElement, App, Bounds, ClickEvent, Context, Div, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Rgba, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled as _, Transformation, Window, div, px, radians,
};
use gpui_component::input::{Input, InputState, Textarea, TextareaState};
use gpui_component::{Sizable as _, Size as ComponentSize, h_flex, v_flex};
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

/// Dialog title (`UI_TEXT_TITLE`, line-height 1.3) and description (`UI_TEXT_BODY` muted, line-height
/// 1.55), 6px apart.
pub(crate) fn modal_header(
    p: &ModalPalette,
    title: impl Into<SharedString>,
    description: Option<impl Into<SharedString>>,
) -> AnyElement {
    v_flex()
        .w_full()
        .gap(px(6.0))
        .child(
            div()
                .text_size(px(super::UI_TEXT_TITLE))
                .line_height(px(19.5))
                .child(tr_text(title)),
        )
        .children(description.map(|description| {
            div()
                .text_size(px(super::UI_TEXT_BODY))
                .line_height(px(20.15))
                .text_color(hsla(p.muted))
                .child(crate::app::screenshot_mode::masked_string(
                    tr_text(description).to_string(),
                ))
        }))
        .into_any_element()
}

/// `[data-slot='field-label']` and the export dialog's section titles: 12px/500 muted.
pub(crate) fn modal_section_title(p: &ModalPalette, text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(12.0))
        .line_height(px(17.14))
        .font_weight(FontWeight::MEDIUM)
        .text_color(hsla(p.muted))
        .child(tr_text(text))
}

/// 12px muted helper copy with the 1.45 line height the modals use for hints.
pub(crate) fn modal_hint(p: &ModalPalette, text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(12.0))
        .line_height(px(17.4))
        .text_color(hsla(p.muted))
        .child(crate::app::screenshot_mode::masked_string(
            tr_text(text).to_string(),
        ))
}

/// `.export-transcript-error` and friends: 12px destructive copy, line-height 1.5.
pub(crate) fn modal_error(p: &ModalPalette, text: impl Into<SharedString>) -> AnyElement {
    div()
        .text_size(px(12.0))
        .line_height(px(18.0))
        .text_color(hsla(p.destructive))
        // An error carries a server's reason, which can name a path, a host or a key.
        .child(crate::app::screenshot_mode::masked_string(
            tr_text(text).to_string(),
        ))
        .into_any_element()
}

/// A section panel (`--gx-modal-panel`, hairline border, the panel corner), contents supplied by the
/// caller: the one boxed look inside a dialog.
pub(crate) fn modal_panel(p: &ModalPalette) -> Div {
    v_flex()
        .w_full()
        .rounded(px(MODAL_RADIUS_SECTION))
        .border_1()
        .border_color(hsla(p.hairline))
        .bg(hsla(p.panel))
        .overflow_hidden()
}

/// A raised box (`--gx-modal-raised`, the small corner) for a path or a command inside a panel.
///
/// CDXC:DesignSystem 2026-12-09 DECISION: User picked "Borders: one look for picked, filled and
/// boxed?" on the UI consistency page ("Panels in dialogs: some bordered, some boxed twice, most flat
/// → one panel"): only `modal_panel` draws a box's outline; a box inside it is a fill with no border,
/// so nothing reads as boxed twice.
pub(crate) fn modal_raised_box(p: &ModalPalette) -> Div {
    div().rounded(px(MODAL_RADIUS_CONTROL)).bg(hsla(p.raised))
}

/// The row inside a panel list: 9px 12px padding, label 13px/500 and 12px muted description, control on the right.
pub(crate) fn modal_panel_row(
    p: &ModalPalette,
    label: impl Into<SharedString>,
    description: Option<impl Into<SharedString>>,
    control: AnyElement,
    divider: bool,
) -> Div {
    h_flex()
        .w_full()
        .items_center()
        .justify_between()
        .gap(px(16.0))
        .px(px(12.0))
        .py(px(9.0))
        .when(divider, |this| {
            this.border_t_1().border_color(hsla(p.hairline))
        })
        .child(
            v_flex()
                .min_w_0()
                .gap(px(2.0))
                .child(
                    div()
                        .text_size(px(13.0))
                        .line_height(px(18.57))
                        .font_weight(FontWeight::MEDIUM)
                        .child(tr_text(label)),
                )
                .children(description.map(|description| {
                    div()
                        .text_size(px(12.0))
                        .line_height(px(17.14))
                        .text_color(hsla(p.muted))
                        .child(crate::app::screenshot_mode::masked_string(
                            tr_text(description).to_string(),
                        ))
                })),
        )
        .child(control)
}

/// The app-wide toggle: 32x20 track with a 2px inset and 6px radius, 16px thumb with 4px radius.
/// It only draws; the clickable row that holds it carries `.role(Role::Switch)`,
/// `.aria_toggled(a11y_toggled(..))` and `.aria_label(<the row's visible label>)`, so a screen
/// reader names it by that label and never by the row's element id.
pub(crate) fn modal_switch(p: &ModalPalette, checked: bool, disabled: bool) -> AnyElement {
    draw_switch(
        SwitchShape::REGULAR,
        SwitchOff {
            track: p.switch_off,
            edge: None,
            thumb: p.background,
        },
        p.light,
        checked,
        disabled,
    )
    .into_any_element()
}

/// A switch's size: the track, its edge (`edge` px, transparent when on or edgeless), and the
/// thumb with how far it travels to the right when on.
#[derive(Clone, Copy)]
pub(crate) struct SwitchShape {
    pub(crate) width: f32,
    pub(crate) height: f32,
    pub(crate) edge: f32,
    pub(crate) thumb: f32,
    pub(crate) travel: f32,
}

impl SwitchShape {
    /// The 32x20 switch with a 16px thumb.
    pub(crate) const REGULAR: Self = Self {
        width: 32.0,
        height: 20.0,
        edge: 2.0,
        thumb: 16.0,
        travel: 12.0,
    };
    /// The 24x16 switch with a 12px thumb (shadcn `size='sm'`).
    pub(crate) const SMALL: Self = Self {
        width: 24.0,
        height: 16.0,
        edge: 1.0,
        thumb: 12.0,
        travel: 8.0,
    };

    pub(crate) fn scaled(self, scale: f32) -> Self {
        Self {
            width: self.width * scale,
            height: self.height * scale,
            edge: self.edge * scale,
            thumb: self.thumb * scale,
            travel: self.travel * scale,
        }
    }
}

/// How a surface draws its switch when off: a quiet track (with an optional hairline edge) and
/// its thumb at the left. On is the same everywhere ([`switch_on_track`], [`switch_on_thumb`]).
#[derive(Clone, Copy)]
pub(crate) struct SwitchOff {
    pub(crate) track: Rgba,
    pub(crate) edge: Option<Rgba>,
    pub(crate) thumb: Rgba,
}

/// Every switch in the app draws through here (the modal kit's, Settings' regular and small ones,
/// Automate's, the chat's account menu), so on, off and disabled read the same everywhere.
///
/// CDXC:Switches 2026-11-11 DECISION:
/// User, of Settings > Extensions under dark glass: "it's super hard to tell which are disabled and which enabled <- fix this now pls as part of 11.4.0". An on switch is now a solid track in the app's `--primary`, the colour of a checked checkbox, the slider range and the dark main button (#e5e5e5 in dark looks with the dark `--primary-foreground` thumb at the right; in light looks `--primary` lifted to a mid grey, #5c5c5c, with a white thumb, since the user does not want a black or near-black fill on glass). Off stays each surface's quiet empty track with its thumb at the left. A disabled switch (one that cannot be changed) is dimmed and its thumb is a hollow ring with no shadow, so it never reads as an ordinary off switch. Size, travel and the clickable row are unchanged. Supersedes the 2026-11-08 decision that drew an on switch as a mid-tone foreground track under a white thumb, which read too close to off.
pub(crate) fn draw_switch(
    shape: SwitchShape,
    off: SwitchOff,
    light: bool,
    checked: bool,
    disabled: bool,
) -> Div {
    let (track, edge, thumb) = if checked {
        (switch_on_track(light), None, switch_on_thumb(light))
    } else {
        (off.track, off.edge, off.thumb)
    };
    let ring = (shape.thumb / 8.0).max(1.0).round();
    div()
        .flex_shrink_0()
        .w(px(shape.width))
        .h(px(shape.height))
        .rounded(px(6.0))
        .border(px(shape.edge))
        .border_color(edge.map_or_else(transparent, hsla))
        .bg(hsla(track))
        .when(disabled, |this| this.opacity(0.5))
        .flex()
        .items_center()
        .child(
            div()
                .size(px(shape.thumb))
                .ml(px(if checked { shape.travel } else { 0.0 }))
                .rounded(px(4.0))
                .map(|this| {
                    if disabled {
                        this.border(px(ring)).border_color(hsla(thumb))
                    } else {
                        this.bg(hsla(thumb)).shadow_sm()
                    }
                }),
        )
}

/// The track of an on switch: bright neutral `#e5e5e5` in dark looks and mid neutral `#5c5c5c`
/// (`#262626` lifted 25% toward white) in light looks, never accent-coloured.
pub(crate) fn switch_on_track(light: bool) -> Rgba {
    if light {
        css_mix(gpui::rgb(0x262626), 0.75, gpui::rgb(0xffffff))
    } else {
        gpui::rgb(0xe5e5e5)
    }
}

/// The thumb of an on switch over [`switch_on_track`]: `#171717` in dark looks, white in light.
pub(crate) fn switch_on_thumb(light: bool) -> Rgba {
    if light {
        gpui::rgb(0xffffff)
    } else {
        gpui::rgb(0x171717)
    }
}

/// The faint wash a switch row shows while the pointer is over it: the foreground at 4%, so it is
/// a light veil on a dark surface and a dark one on a light surface, never a solid fill.
pub(crate) fn switch_row_wash(foreground: Rgba) -> Rgba {
    ui_hover_wash(foreground)
}

/// Makes a row that holds a switch toggle from a click anywhere on it, not only on the switch.
///
/// CDXC:SwitchRows 2026-11-06 DECISION:
/// User: "allow clicking in the center of any toggle bar or on it's title to toggle it (not just the toggle button itself)". Every row of the app that pairs a title with a switch is built through this one helper (`modal_panel_row` callers, onboarding's `switch_row`, Settings' `toggle_field_with`/`setting_toggle_row`): the whole row is the click target, it shows a pointer cursor and a hover wash, and a disabled row does neither. The switch's own `switch_control` and a row's other controls (reset asterisk, text field, dropdown, button) call `App::stop_propagation` when pressed, so a click on them never reaches the row and a click on the switch itself toggles once, not twice.
pub(crate) trait SwitchRowExt:
    gpui::StatefulInteractiveElement + gpui::Styled + Sized
{
    fn switch_row_press(self, wash: Rgba, disabled: bool, press: impl Into<RowToggle>) -> Self {
        let ring = rgba_of(wash, (wash.a * 8.0).min(0.35));
        self.switch_row_press_with(wash, ring, disabled, press)
    }

    /// [`SwitchRowExt::switch_row_press`] with the row's own hover fill (a card's raised hover)
    /// and the colour of its keyboard focus ring. Set no other `hover` on the row.
    fn switch_row_press_with(
        self,
        wash: Rgba,
        ring: Rgba,
        disabled: bool,
        press: impl Into<RowToggle>,
    ) -> Self {
        if disabled {
            return self;
        }
        let RowToggle { press, switch } = press.into();
        let row = self
            .cursor_pointer()
            .hover(move |this| this.bg(hsla(wash)))
            .on_bound_press(press);
        let Some(switch) = switch else {
            return row;
        };
        let row = row
            .role(gpui::Role::Switch)
            .aria_toggled(a11y_toggled(switch.checked))
            .aria_label(switch.label);
        let row = match switch.accessibility_id {
            Some(id) => row.accessibility_id(id),
            None => row,
        };
        row.focusable()
            .tab_stop(true)
            .focus_visible(move |this| this.bg(hsla(wash)).shadow(super::ui_focus_ring_inset(ring)))
            .on_key_down(|event: &gpui::KeyDownEvent, _window, cx| {
                if matches!(event.keystroke.key.as_str(), "enter" | "space")
                    && !event.keystroke.modifiers.modified()
                {
                    // GPUI clicks a focused element on the key's release; keep Space out of
                    // Settings' type-to-search.
                    cx.stop_propagation();
                }
            })
    }
}

/// What a switch row's click runs, and, for a row that stands for its switch, what the switch
/// says to a screen reader.
///
/// CDXC:SwitchRows 2026-11-19 DECISION:
/// User: "allow me to click on the card to toggle something on and off in settings (for example on extension card to toggle it on and off)". A Settings row or card built around one switch is the switch: besides the click anywhere on it (2026-11-06 above), it is a keyboard stop that Space or Enter toggles, with a focus ring, and the accessibility tree has the row itself as the switch (its title, its on/off state, the switch's accessibility id) instead of a small switch inside a row. The switch inside then draws without its own node so it is not announced twice. A plain `BoundPress` (the other modals' switch rows) keeps the click and hover only.
pub(crate) struct RowToggle {
    pub(crate) press: BoundPress,
    pub(crate) switch: Option<RowSwitchA11y>,
}

/// The switch a row stands for, in the accessibility tree.
#[derive(Clone)]
pub(crate) struct RowSwitchA11y {
    pub(crate) label: SharedString,
    pub(crate) checked: bool,
    pub(crate) accessibility_id: Option<SharedString>,
}

impl From<BoundPress> for RowToggle {
    fn from(press: BoundPress) -> Self {
        Self {
            press,
            switch: None,
        }
    }
}

impl<E: gpui::StatefulInteractiveElement + gpui::Styled> SwitchRowExt for E {}

/// A rotating loader icon for busy primary buttons.
pub(crate) fn modal_spinner(color: Rgba) -> AnyElement {
    modal_icon(ICON_LOADER, 15.0, color)
        .with_animation(
            "native-modal-spinner",
            Animation::new(Duration::from_millis(900))
                .repeat()
                .with_max_fps(crate::app::helpers::INDICATOR_MAX_FPS),
            |svg, delta| {
                svg.with_transformation(Transformation::rotate(radians(
                    delta * std::f32::consts::TAU,
                )))
            },
        )
        .into_any_element()
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ModalButtonTone {
    Neutral,
    Primary,
    Danger,
}

/// A footer pill button (`.gx-app-modal-action-button`): 32px tall, 8px radius, the neutral fill
/// by default, the primary fill for the primary tone, the destructive fill for the danger tone
/// (CDXC:AppModal 2026-10-14 on [`neutral_button_fills`]), half opacity when disabled.
///
/// CDXC:Release 2026-10-22 WHY: the body lives in the non-generic `modal_action_button_bound`; generic over the click handler it was copied into the release binary once per call site (52 copies, about 0.18 MB).
pub(crate) fn modal_action_button<V: 'static>(
    p: &ModalPalette,
    id: &'static str,
    label: impl Into<SharedString>,
    leading: Option<AnyElement>,
    tone: ModalButtonTone,
    disabled: bool,
    on_click: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
    cx: &mut Context<V>,
) -> AnyElement {
    modal_action_button_bound(
        p,
        id,
        tr_text(label),
        leading,
        tone,
        disabled,
        bind_press(cx, on_click),
        None,
        false,
    )
}

/// [`modal_action_button`] that is a keyboard stop: it takes focus through `focus` and shows the
/// focus ring whenever it has focus (not only after a key press, so a keyboard-only user sees
/// where they are as soon as the dialog opens). With `keys_press`, GPUI presses it on Enter or
/// Space while it is focused; without, Enter and Space do nothing on it and only a click (or an
/// accessibility press) runs `on_click` (an approval's Approve, CDXC:AppModal 2026-12-06 in
/// window/notice_modal.rs). The caller decides how focus moves between its buttons. With
/// `natural_width` it keeps its label's width (at least
/// [`MODAL_FOOTER_NATURAL_BUTTON_MIN_WIDTH`]) instead of sharing the row equally, to leave room
/// for something else on the footer row.
#[allow(clippy::too_many_arguments)]
pub(crate) fn modal_focusable_action_button<V: 'static>(
    p: &ModalPalette,
    id: &'static str,
    label: impl Into<SharedString>,
    tone: ModalButtonTone,
    focus: &gpui::FocusHandle,
    keys_press: bool,
    natural_width: bool,
    on_click: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
    cx: &mut Context<V>,
) -> AnyElement {
    modal_action_button_bound(
        p,
        id,
        tr_text(label),
        None,
        tone,
        false,
        bind_press(cx, on_click),
        Some((focus.clone(), keys_press)),
        natural_width,
    )
}

/// The narrowest a natural-width footer button gets ([`modal_focusable_action_button`] with
/// `natural_width`), so Deny and Approve still read as a pair of real buttons.
pub(crate) const MODAL_FOOTER_NATURAL_BUTTON_MIN_WIDTH: f32 = 112.0;

#[allow(clippy::too_many_arguments)]
fn modal_action_button_bound(
    p: &ModalPalette,
    id: &'static str,
    label: SharedString,
    leading: Option<AnyElement>,
    tone: ModalButtonTone,
    disabled: bool,
    on_click: BoundPress,
    focus: Option<(gpui::FocusHandle, bool)>,
    natural_width: bool,
) -> AnyElement {
    let p = *p;
    let (fills, text) = match tone {
        ModalButtonTone::Neutral => (neutral_button_fills(p.light), p.foreground),
        ModalButtonTone::Primary => (p.primary_button_fills(), p.primary_button_text()),
        ModalButtonTone::Danger => (destructive_button_fills(p.light), p.destructive),
    };
    h_flex()
        .id(id)
        .role(gpui::Role::Button)
        .aria_label(label.clone())
        .accessibility_id(id)
        .map(|this| {
            if natural_width {
                this.flex_none()
                    .min_w(px(MODAL_FOOTER_NATURAL_BUTTON_MIN_WIDTH))
            } else {
                this.flex_1().flex_basis(px(0.0)).min_w_0()
            }
        })
        .h(px(MODAL_FOOTER_BUTTON_HEIGHT))
        .px(px(12.0))
        .gap(px(6.0))
        .items_center()
        .justify_center()
        .rounded(px(MODAL_RADIUS_CONTROL))
        .border_1()
        .border_color(transparent())
        .bg(hsla(fills.rest))
        .text_size(px(14.0))
        .line_height(px(20.0))
        .text_color(hsla(text))
        .whitespace_nowrap()
        .when(disabled, |this| this.opacity(0.5).cursor_default())
        .when(!disabled, |this| {
            let this = this
                .cursor_pointer()
                .hover(move |this| this.bg(hsla(fills.hover)))
                .active(move |this| this.bg(hsla(fills.pressed)));
            if focus.as_ref().is_some_and(|(_, keys_press)| !keys_press) {
                // GPUI turns Enter or Space on a focused element into a keyboard click; this
                // button answers only a pointer click or an accessibility press.
                let click = Rc::clone(&on_click);
                this.on_click(move |event: &ClickEvent, window, app| {
                    if !event.is_keyboard() {
                        click(window, app);
                    }
                })
                .on_a11y_action(gpui::AccessibleAction::Click, move |_, window, app| {
                    on_click(window, app)
                })
            } else {
                this.on_bound_press(on_click)
            }
        })
        .when_some(focus.filter(|_| !disabled), |this, (focus, _)| {
            // CDXC:DesignSystem 2026-12-09 DECISION: User picked "Focus rings" on the UI consistency
            // page: a focused button wears the one ring (3 px of the ring colour at 20% plus a border
            // in it), inside the edge because the neutral fill is see-through. It shows only after
            // keyboard use (`focus_visible`), so the Deny a dialog focuses when it opens is not
            // outlined, which is what made it look like the primary button.
            let ring = p.focus_border;
            this.track_focus(&focus).focus_visible(move |this| {
                this.border_color(hsla(ring))
                    .shadow(super::ui_focus_ring_inset(ring))
            })
        })
        .children(leading)
        .child(label)
        .into_any_element()
}

/// `.gx-app-modal-footer`: equal-width buttons filling the modal width, 8px apart.
pub(crate) fn modal_footer(buttons: Vec<AnyElement>) -> AnyElement {
    h_flex()
        .w_full()
        .gap(px(8.0))
        .children(buttons)
        .into_any_element()
}

/// A 32px ghost icon button (shadcn `variant='ghost' size='icon'` inside the modal skin).
pub(crate) fn modal_icon_button<V: 'static>(
    p: &ModalPalette,
    id: &'static str,
    icon_path: &'static str,
    icon_size: f32,
    on_click: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
    cx: &mut Context<V>,
) -> Stateful<Div> {
    let accent = p.accent;
    div()
        .id(id)
        .role(gpui::Role::Button)
        .aria_label(id)
        .accessibility_id(id)
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .size(px(32.0))
        .rounded(px(MODAL_RADIUS_CONTROL))
        .cursor_pointer()
        .hover(move |this| this.bg(hsla(accent)))
        .on_press(cx, move |this, window, cx| {
            on_click(this, window, cx);
        })
        .child(modal_icon(icon_path, icon_size, p.foreground))
}

/// The accessibility tree's on/off state for a switch, checkbox or pressed segment.
///
/// CDXC:Accessibility 2026-09-30 WHY: GPUI leaves an element without a role out of the accessibility tree, so every clickable native modal control carries a role and a label; without them VoiceOver cannot name it and a background accessibility press (cua-driver) lands on the window instead of the control. Tab strips and the Settings rail use `Role::Button` with `aria_selected`, not `Role::Tab`: a Tab node without a TabList parent left the whole window's macOS accessibility tree empty (verified live in Settings and Commands).
pub(crate) fn a11y_toggled(on: bool) -> gpui::Toggled {
    if on {
        gpui::Toggled::True
    } else {
        gpui::Toggled::False
    }
}

/// A view's click handler already bound to that view, so the element code that attaches it is
/// not generic over the view or the handler.
pub(crate) type BoundPress = Rc<dyn Fn(&mut Window, &mut App)>;

/// Binds `handler` to the view `cx` belongs to (what `cx.listener` does for one click).
pub(crate) fn bind_press<V: 'static>(
    cx: &Context<V>,
    handler: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
) -> BoundPress {
    bind_press_rc(cx, Rc::new(handler))
}

/// [`bind_press`] for a handler that is already shared.
#[inline(never)]
pub(crate) fn bind_press_rc<V: 'static>(
    cx: &Context<V>,
    handler: Rc<dyn Fn(&mut V, &mut Window, &mut Context<V>)>,
) -> BoundPress {
    let view = cx.weak_entity();
    Rc::new(move |window, app| {
        let _ = view.update(app, |this, cx| handler(this, window, cx));
    })
}

/// `on_click` for a native modal control that also answers an accessibility press (VoiceOver,
/// cua-driver) by running the same handler.
///
/// CDXC:Accessibility 2026-10-01 WHY: GPUI answers a press on a node with no press listener by synthesising a mouse click at the node's last bounds, which lands on whatever is there now: nothing when the control is scrolled out of its list, the wrong row after a re-layout. The handler is called directly instead.
///
/// CDXC:Release 2026-10-22 WHY: `on_press` only binds the handler and hands it to the non-generic `on_bound_press`. With the body generic over the handler, the release binary carried one full copy per call site (485 copies, about 0.88 MB with their closures and drop glue).
pub(crate) trait PressExt: gpui::StatefulInteractiveElement + Sized {
    fn on_press<V: 'static>(
        self,
        cx: &Context<V>,
        handler: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
    ) -> Self {
        self.on_bound_press(bind_press(cx, handler))
    }

    /// [`PressExt::on_press`] with a handler bound by [`bind_press`].
    #[inline(never)]
    fn on_bound_press(self, press: BoundPress) -> Self {
        let click = Rc::clone(&press);
        self.on_click(move |_: &ClickEvent, window, app| click(window, app))
            .on_a11y_action(gpui::AccessibleAction::Click, move |_, window, app| {
                press(window, app)
            })
    }
}

impl<E: gpui::StatefulInteractiveElement> PressExt for E {}

/// `press` that also stops the click reaching the elements behind it: a control inside a switch
/// row (the switch itself, the reset asterisk, a button) runs its own handler and never the row's
/// toggle, so it cannot flip the switch twice or flip it by accident. See [`SwitchRowExt`].
pub(crate) fn stopping_press(press: BoundPress) -> BoundPress {
    Rc::new(move |window, app| {
        app.stop_propagation();
        press(window, app)
    })
}

/// Wraps a control that sits inside a switch row (a colour swatch, a button, a field) so a click on
/// it never reaches the row's toggle. See [`SwitchRowExt`].
pub(crate) fn click_shield(child: impl IntoElement) -> AnyElement {
    div()
        .id("click-shield")
        .on_click(|_, _, app| app.stop_propagation())
        .child(child)
        .into_any_element()
}

/// Captures one child's bounds from a prepaint pass, for anchoring popovers.
pub(crate) fn capture_child_bounds(
    cell: Rc<Cell<Option<Bounds<Pixels>>>>,
    index: usize,
) -> impl Fn(Vec<Bounds<Pixels>>, &mut Window, &mut App) + 'static {
    move |bounds, _window, _cx| cell.set(bounds.get(index).copied())
}

/// Whether a select list of `list_height` opens above its trigger.
///
/// CDXC:AppModal 2026-09-28 WHY:
/// Base UI flips a select popup above its trigger when it does not fit below and there is more room above (the commit review's footer agent select sits on the window's bottom edge). Snapping the list back into the window instead drew it over the trigger.
pub(crate) fn select_menu_opens_upward(
    trigger: Bounds<Pixels>,
    list_height: Pixels,
    window: &Window,
) -> bool {
    let viewport = window.viewport_size().height;
    let below = viewport - (trigger.origin.y + trigger.size.height + px(4.0)) - px(8.0);
    let above = trigger.origin.y - px(4.0) - px(8.0);
    list_height > below && above > below
}

/// The shadcn input skin the modals use: raised background, hairline border
/// (the muted text colour when focused, no ring: CDXC:DesignSystem 2026-12-11 on `ui_focus_ring`), 8px radius, 32px tall, 14px text. Wraps a
/// gpui-component `Input`, whose window root must be a gpui-component `Root`.
pub(crate) fn modal_text_input(
    p: &ModalPalette,
    state: &gpui::Entity<InputState>,
    disabled: bool,
    window: &Window,
    cx: &App,
) -> AnyElement {
    modal_text_input_with(p, state, disabled, false, None, window, cx)
}

/// [`modal_text_input`] whose pastes are offered to `paste` first (pasted images).
pub(crate) fn modal_text_input_with_paste(
    p: &ModalPalette,
    state: &gpui::Entity<InputState>,
    paste: ModalPasteHandler,
    window: &Window,
    cx: &App,
) -> AnyElement {
    modal_text_input_with(p, state, false, false, Some(paste), window, cx)
}

/// [`modal_text_input`] whose border turns to the error colour while `wrong`: what was typed was
/// refused.
pub(crate) fn modal_text_input_marked(
    p: &ModalPalette,
    state: &gpui::Entity<InputState>,
    disabled: bool,
    wrong: bool,
    window: &Window,
    cx: &App,
) -> AnyElement {
    modal_text_input_with(p, state, disabled, wrong, None, window, cx)
}

fn modal_text_input_with(
    p: &ModalPalette,
    state: &gpui::Entity<InputState>,
    disabled: bool,
    wrong: bool,
    paste: Option<ModalPasteHandler>,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let focused = state.read(cx).focus_handle(cx).is_focused(window);
    let border = if wrong {
        p.destructive
    } else if focused {
        p.muted
    } else {
        p.hairline
    };
    div()
        .w_full()
        .min_w_0()
        .h(px(MODAL_CONTROL_HEIGHT))
        .px(px(12.0))
        .flex()
        .items_center()
        .rounded(px(MODAL_RADIUS_CONTROL))
        .border_1()
        .border_color(hsla(border))
        .bg(hsla(p.raised))
        .when(disabled, |this| this.opacity(0.5))
        .child(
            div().flex_1().min_w_0().child(
                Input::new(state)
                    .with_size(ComponentSize::Small)
                    .appearance(false)
                    .bordered(false)
                    .focus_bordered(false)
                    .disabled(disabled)
                    .when_some(paste, |this, paste| {
                        this.on_paste(move |clipboard, window, cx| paste(clipboard, window, cx))
                    })
                    .w_full()
                    .px(px(0.0))
                    .py(px(0.0))
                    .text_size(px(14.0))
                    .text_color(hsla(p.foreground)),
            ),
        )
        .into_any_element()
}

/// The shadcn textarea skin: the input skin with 12px vertical padding.
/// `min_height` is the React `min-height`; `None` makes the editor fill the
/// remaining column height (the fixed-frame editors).
pub(crate) fn modal_text_area(
    p: &ModalPalette,
    state: &gpui::Entity<TextareaState>,
    min_height: Option<f32>,
    disabled: bool,
    window: &Window,
    cx: &App,
) -> AnyElement {
    modal_text_area_with_paste(p, state, min_height, disabled, None, window, cx)
}

/// The field's paste hook (`Input::on_paste`, `Textarea::on_paste`): `true` takes the paste, `false` lets the field
/// insert the clipboard's text.
pub(crate) type ModalPasteHandler =
    Rc<dyn Fn(&gpui::ClipboardItem, &mut Window, &mut App) -> bool + 'static>;

/// [`modal_text_area`] whose pastes are offered to `paste` first (pasted images).
pub(crate) fn modal_text_area_with_paste(
    p: &ModalPalette,
    state: &gpui::Entity<TextareaState>,
    min_height: Option<f32>,
    disabled: bool,
    paste: Option<ModalPasteHandler>,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let focused = state.read(cx).focus_handle(cx).is_focused(window);
    div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .when_some(min_height, |this, min_height| this.min_h(px(min_height)))
        .when(min_height.is_none(), |this| this.flex_1().min_h_0())
        .px(px(12.0))
        .py(px(12.0))
        .rounded(px(MODAL_RADIUS_CONTROL))
        .border_1()
        .border_color(hsla(if focused { p.muted } else { p.hairline }))
        .bg(hsla(p.raised))
        .when(disabled, |this| this.opacity(0.5))
        .child(
            div()
                .w_full()
                .min_w_0()
                .when(min_height.is_none(), |this| this.flex_1().min_h_0())
                .child(
                    Textarea::new(state)
                        .with_size(ComponentSize::Small)
                        .appearance(false)
                        .bordered(false)
                        .focus_bordered(false)
                        .disabled(disabled)
                        .when_some(paste, |this, paste| {
                            this.on_paste(move |clipboard, window, cx| paste(clipboard, window, cx))
                        })
                        .w_full()
                        .when(min_height.is_none(), |this| this.h_full())
                        .px(px(0.0))
                        .py(px(0.0))
                        .text_size(px(14.0))
                        .text_color(hsla(p.foreground)),
                ),
        )
        .into_any_element()
}

/// A pairing's 4-character PIN, drawn as four crisp monospace tiles side by side (W593,
/// user choice 2026-12-17: 4-character uppercase alphanumeric PIN instead of word codes).
/// Broadcast mode masks each tile with a dot, matching [`pairing_words`].
pub(crate) fn pairing_pin(p: &ModalPalette, pin: &str, compact: bool) -> AnyElement {
    let hidden = crate::app::screenshot_mode::screenshot_mode_on();
    let (width, height, size, line, gap) = if compact {
        (44.0, 42.0, 20.0, 24.0, 8.0)
    } else {
        (64.0, 64.0, 28.0, 34.0, 10.0)
    };
    let chars: Vec<String> = pin
        .trim()
        .chars()
        .map(|ch| {
            if hidden {
                "•".to_string()
            } else {
                ch.to_string()
            }
        })
        .collect();
    h_flex()
        .w_full()
        .justify_center()
        .gap(px(gap))
        .children(chars.into_iter().map(|ch| {
            div()
                .w(px(width))
                .h(px(height))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(MODAL_RADIUS_CONTROL))
                .border_1()
                .border_color(hsla(p.hairline))
                .bg(hsla(p.raised))
                .font_family(MODAL_MONO_FONT)
                .text_size(px(size))
                .line_height(px(line))
                .font_weight(FontWeight::BOLD)
                .text_color(hsla(p.foreground))
                .child(ch)
        }))
        .into_any_element()
}

/// Draws the pairing verification code: 4-character PIN tiles when present, falling back to the
/// legacy three-word boxes only for older gxservers or un-updated 11.2.1 phones.
pub(crate) fn pairing_code_boxes(
    p: &ModalPalette,
    pin: Option<&str>,
    words: &[String],
    compact: bool,
) -> AnyElement {
    if let Some(pin) = pin.map(str::trim).filter(|pin| !pin.is_empty()) {
        return pairing_pin(p, pin, compact);
    }
    pairing_words(p, words, compact)
}

/// A pairing's three words, side by side in raised boxes, kept as fallback for older gxservers and
/// un-updated 11.2.1 phones. `compact` is the Settings row's smaller size.
///
/// CDXC:ScreenshotMode 2026-12-16 WHY: the plan's inventory lists the three pairing words among
/// what leaks on a stream, and OrcDev's answer for seeing a hidden value is "Turn Broadcast mode
/// off. No hover or click reveal.", so while it is on each box shows dots; to compare the words,
/// the user turns Broadcast mode off.
pub(crate) fn pairing_words(p: &ModalPalette, words: &[String], compact: bool) -> AnyElement {
    let hidden = crate::app::screenshot_mode::screenshot_mode_on();
    let (height, size, line) = if compact {
        (40.0, 17.0, 22.0)
    } else {
        (64.0, 24.0, 30.0)
    };
    h_flex()
        .w_full()
        .gap(px(8.0))
        .children(words.iter().map(|word| {
            div()
                .flex_1()
                .flex_basis(px(0.0))
                .min_w_0()
                .h(px(height))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(MODAL_RADIUS_CONTROL))
                .border_1()
                .border_color(hsla(p.hairline))
                .bg(hsla(p.raised))
                .text_size(px(size))
                .line_height(px(line))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(hsla(p.foreground))
                .overflow_hidden()
                .child(if hidden {
                    "•••••".to_string()
                } else {
                    word.clone()
                })
        }))
        .into_any_element()
}

/// The one line under the PIN (or legacy words) wherever it shows.
pub(crate) fn pairing_check_sentence(phone: bool, has_pin: bool) -> String {
    if has_pin {
        if phone {
            "Approve only if your phone shows the same PIN.".to_string()
        } else {
            "Approve only if that computer shows the same PIN.".to_string()
        }
    } else {
        pairing_words_sentence(phone)
    }
}

/// The one line under the words wherever they show (CDXC:Security 2026-11-17 DECISION in
/// packages/gx-protocol/src/plain_ask.rs: "Approve only if m7-arch shows the same words.").
pub(crate) fn pairing_words_sentence(phone: bool) -> String {
    if phone {
        "Approve only if your phone shows the same words.".to_string()
    } else {
        "Approve only if that computer shows the same words.".to_string()
    }
}

/// The answer beside Approve wherever the words show: Deny, as on every other approval (the
/// approval cards page: "Approve and Deny, nothing else").
pub(crate) fn pairing_deny_label(_phone: bool) -> &'static str {
    "Deny"
}

/// What this computer is called in a question asked on it: "this Mac", "this PC", "this computer".
pub(crate) fn this_computer_place() -> &'static str {
    if cfg!(target_os = "macos") {
        "this Mac"
    } else if cfg!(target_os = "windows") {
        "this PC"
    } else {
        "this computer"
    }
}

/// The question for a phone or computer that asks to pair here: "Add iPhone 17 to this Mac?",
/// "Let m7-arch connect to this Mac?".
pub(crate) fn pairing_question_named(phone: bool, name: &str) -> String {
    let place = this_computer_place();
    // A device's name is the owner's ("Jordan's iPhone"): Broadcast mode leaves it out
    // (CDXC:ScreenshotMode 2026-12-16 in app/screenshot_mode.rs).
    let name = if crate::app::screenshot_mode::screenshot_mode_on() {
        if phone { "this phone" } else { "this computer" }
    } else {
        name
    };
    if phone {
        format!("Add {name} to {place}?")
    } else {
        format!("Let {name} connect to {place}?")
    }
}

/// "Is this your phone?" / "Is this your computer?".
pub(crate) fn pairing_question(phone: bool) -> &'static str {
    if phone {
        "Is this your phone?"
    } else {
        "Is this your computer?"
    }
}

/// The line under Approve when it asks for Touch ID, Windows Hello or the password first.
pub(crate) fn approve_presence_hint() -> &'static str {
    if cfg!(target_os = "windows") {
        "Approve asks for Windows Hello first."
    } else if cfg!(target_os = "macos") {
        "Approve asks for Touch ID or your password first."
    } else {
        "Approve asks for your password first."
    }
}
