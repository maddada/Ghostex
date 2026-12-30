//! The Settings skins of the shadcn primitives the fields build on: the switch
//! (`.ghostex-settings-shadcn [data-slot='switch']`), buttons in the Settings type scale (filled,
//! never white: CDXC:AppModal 2026-10-14 on `neutral_button_fills`), and `ToggleField`.
use super::super::super::native_modal_kit::*;
use super::super::palette::SettingsPalette;
use super::row::{PageAction, RowSpec, reset_key, setting_row, settings_icon, tooltip_text};
use super::{Off, SettingsPage};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, ElementId, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use gpui_component::h_flex;
use serde_json::json;
use std::rc::Rc;

/// CDXC:Settings 2026-09-09 DECISION:
/// User: never show On or Off text beside a toggle in Settings; the switch itself is the state. A view that cannot be turned off shows a locked-on switch instead of an "Always on" caption.
/// The Settings switch: a 32x20 track with a 6px radius and a 1px edge, a 16px thumb with a 4px
/// radius, drawn by the app-wide [`draw_switch`]. Off: the raised-hover track with a hairline
/// edge and [`settings_switch_off`]'s thumb at the left.
pub(crate) fn settings_switch(p: &SettingsPalette, checked: bool, disabled: bool) -> AnyElement {
    draw_switch(
        SwitchShape {
            edge: 1.0,
            ..SwitchShape::REGULAR
        },
        settings_switch_off(p),
        p.light,
        checked,
        disabled,
    )
    .into_any_element()
}

/// The off look of the Settings switches: the raised-hover track, a hairline edge, and a muted
/// thumb (dark, so an off switch stays quiet next to the light on track) or surface thumb (light).
pub(crate) fn settings_switch_off(p: &SettingsPalette) -> SwitchOff {
    SwitchOff {
        track: p.raised_hover,
        edge: Some(p.hairline),
        thumb: if !p.light {
            p.muted
        } else if p.glass {
            p.modal.solid_surface
        } else {
            p.surface
        },
    }
}

/// A clickable switch plus the press that flips it, so the row that holds it can flip it from a
/// click anywhere on the row.
///
/// CDXC:SwitchRows 2026-11-06 DECISION:
/// User: "allow clicking in the center of any toggle bar or on it's title to toggle it (not just the toggle button itself)". `switch_control` and `small_switch_control` return this instead of a bare element, and the shared row builders (`setting_row`, `toggle_field_with`) take it as their control: a row built around a switch toggles from the title, the description and the empty middle, with a pointer cursor and a hover wash (`SwitchRowExt` in the modal kit). The switch stops the click it handled, so pressing the switch itself toggles once.
pub(crate) struct SwitchControl {
    id: ElementId,
    label: SharedString,
    checked: bool,
    disabled_reason: Option<SharedString>,
    /// The drawn switch (`settings_switch`, `settings_small_switch`).
    visual: AnyElement,
    /// `None` while the switch is disabled: the row then shows no pointer and no hover.
    press: Option<BoundPress>,
}

impl SwitchControl {
    /// A switch named `label` for screen readers; `disabled_reason` shows on hover while it is
    /// disabled (`press` is `None`).
    pub(crate) fn new(
        id: ElementId,
        label: SharedString,
        checked: bool,
        disabled_reason: Option<SharedString>,
        visual: AnyElement,
        press: Option<BoundPress>,
    ) -> Self {
        Self {
            id,
            label,
            checked,
            disabled_reason: disabled_reason.filter(|_| press.is_none()),
            visual,
            press,
        }
    }

    /// The press that flips the switch, when it can be flipped.
    pub(crate) fn press(&self) -> Option<BoundPress> {
        self.press.clone()
    }

    /// The switch for a row that toggles from a click anywhere on it, and that row's toggle. The
    /// row stands for the switch in the accessibility tree (CDXC:SwitchRows 2026-11-19 on
    /// `RowToggle`), so an enabled switch draws without its own node; a disabled one keeps it.
    pub(crate) fn into_row_parts(self) -> (AnyElement, Option<RowToggle>) {
        let toggle = self.press.clone().map(|press| RowToggle {
            press,
            switch: Some(RowSwitchA11y {
                label: self.label.clone(),
                checked: self.checked,
                accessibility_id: Some(self.id.to_string().into()),
            }),
        });
        let element = self.build(toggle.is_none());
        (element, toggle)
    }

    fn build(self, own_node: bool) -> AnyElement {
        let Self {
            id,
            label,
            checked,
            disabled_reason,
            visual,
            press,
        } = self;
        div()
            .id(id.clone())
            .when(own_node, |this| {
                this.role(gpui::Role::Switch)
                    .aria_toggled(a11y_toggled(checked))
                    .accessibility_id(id.to_string())
                    .aria_label(label)
            })
            .flex_shrink_0()
            .when_some(press, |this, press| {
                this.cursor_pointer().on_bound_press(stopping_press(press))
            })
            .when_some(disabled_reason, |this, reason| {
                this.tooltip(tooltip_text(reason))
            })
            .child(visual)
            .into_any_element()
    }
}

impl IntoElement for SwitchControl {
    type Element = AnyElement;

    fn into_element(self) -> AnyElement {
        self.build(true)
    }
}

/// What a `setting_row` shows in its control lane: any element, or a switch whose press the row
/// reuses for a click anywhere on it.
pub(crate) struct RowControl {
    pub(crate) element: AnyElement,
    pub(crate) toggle: Option<RowToggle>,
}

impl From<AnyElement> for RowControl {
    fn from(element: AnyElement) -> Self {
        Self {
            element,
            toggle: None,
        }
    }
}

impl From<SwitchControl> for RowControl {
    fn from(switch: SwitchControl) -> Self {
        let (element, toggle) = switch.into_row_parts();
        Self { element, toggle }
    }
}

/// Makes `row` (the element a switch's row builder returned) toggle from a click anywhere on it.
/// Pass the toggle `SwitchControl::into_row_parts` gave, so the row is the switch for the
/// keyboard and screen readers too.
pub(crate) fn toggle_from_row(
    p: &SettingsPalette,
    id: impl Into<ElementId>,
    row: AnyElement,
    toggle: Option<RowToggle>,
) -> AnyElement {
    let wash = switch_row_wash(p.foreground);
    div()
        .id(id.into())
        .w_full()
        .when_some(toggle, |this, toggle| {
            this.switch_row_press(wash, false, toggle)
        })
        .child(row)
        .into_any_element()
}

/// A clickable Settings switch, named for the accessibility tree by `label`: its row's visible
/// title, never its element id (screen readers read the id when a switch has no label).
#[allow(clippy::too_many_arguments)]
pub(crate) fn switch_control<V: 'static>(
    p: &SettingsPalette,
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    checked: bool,
    disabled: impl Into<Off>,
    disabled_reason: Option<SharedString>,
    on_change: impl Fn(&mut V, bool, &mut Window, &mut Context<V>) + 'static,
    cx: &mut Context<V>,
) -> SwitchControl {
    let off = disabled.into();
    let press = (!off.dimmed()).then(|| {
        off.press(bind_press(cx, move |this: &mut V, window, cx| {
            on_change(this, !checked, window, cx);
        }))
    });
    SwitchControl::new(
        id.into(),
        label.into(),
        checked,
        disabled_reason,
        settings_switch(p, checked, off.dimmed()),
        press,
    )
}

/// The shadcn button variants Settings uses.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ButtonVariant {
    /// `variant='outline'`: the neutral fill.
    Outline,
    /// `variant='default'`: the same neutral fill (Settings has no white buttons).
    Default,
    /// `variant='ghost'`: borderless and unfilled at rest, for icon-only buttons; a labelled
    /// ghost button draws as `Outline`.
    Ghost,
    /// Neutral filled primary button across Settings and dialogs, one step brighter than the
    /// neutral fill with medium text and 10px corners.
    Primary,
    /// `variant='destructive'` on a Settings page: the destructive colour on the neutral fill.
    Destructive,
    /// `variant='destructive'` in a dialog portaled out of Settings: the same as `Destructive`
    /// since Danger buttons lost their tint (`destructive_button_fills`).
    DestructiveDialog,
    /// `variant='secondary'`: the neutral fill.
    Secondary,
}

/// The shadcn button sizes Settings uses (Settings keeps 14px text at every size).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ButtonSize {
    /// `size='default'`: 32px, 12px sides, 6px icon gap.
    Default,
    /// `size='sm'`: 28px, 12px sides, 4px icon gap.
    Sm,
    /// `size='xs'`: 24px, 10px sides, 4px icon gap, 14/18.67 text.
    Xs,
}

impl ButtonSize {
    fn metrics(self) -> (f32, f32, f32, f32) {
        // (height, side padding, icon gap, line height)
        match self {
            ButtonSize::Default => (32.0, 12.0, 6.0, 20.0),
            ButtonSize::Sm => (28.0, 12.0, 4.0, 20.0),
            ButtonSize::Xs => (24.0, 10.0, 4.0, 18.67),
        }
    }
}

/// The label colour of a button variant.
fn button_text(p: &SettingsPalette, variant: ButtonVariant) -> gpui::Rgba {
    match variant {
        ButtonVariant::Primary => p.modal.primary_button_text(),
        ButtonVariant::Destructive | ButtonVariant::DestructiveDialog => p.destructive,
        _ => p.foreground,
    }
}

fn button_colors(p: &SettingsPalette, variant: ButtonVariant) -> ButtonFills {
    match variant {
        ButtonVariant::Outline | ButtonVariant::Default | ButtonVariant::Secondary => {
            neutral_button_fills(p.light)
        }
        ButtonVariant::Ghost => {
            let hover = if p.light {
                gpui::rgb(0xf1f1f1)
            } else {
                css_fade(gpui::rgb(0x262626), 0.5)
            };
            ButtonFills {
                rest: modal_rgba(0x000000, 0.0),
                hover,
                pressed: hover,
            }
        }
        // Shared neutral primary button across all modals and Settings dialogs.
        ButtonVariant::Primary => p.modal.primary_button_fills(),
        ButtonVariant::Destructive | ButtonVariant::DestructiveDialog => {
            destructive_button_fills(p.light)
        }
    }
}

/// A 32px Settings button: 12px sides, 14px/400 label, optional 16px leading icon, half opacity
/// while disabled (with the `DisabledSettingControlTooltip` reason on hover).
#[allow(clippy::too_many_arguments)]
pub(crate) fn settings_button<V: 'static>(
    p: &SettingsPalette,
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    leading_icon: Option<&'static str>,
    variant: ButtonVariant,
    disabled: impl Into<Off>,
    disabled_reason: Option<SharedString>,
    on_click: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
    cx: &mut Context<V>,
) -> AnyElement {
    settings_button_bound(
        p,
        id.into(),
        label.into(),
        leading_icon,
        variant,
        ButtonSize::Default,
        disabled.into(),
        disabled_reason,
        bind_press(cx, on_click),
    )
}

/// `settings_button` at a shadcn size (`sm` 28px, `xs` 24px; `data-icon='inline-start'` trims
/// the leading side by 2px).
///
/// A button with a text label is always filled (CDXC:AppModal 2026-10-14 on
/// `neutral_button_fills`): `Ghost` renders as `Outline` here and in the Agents Hub's
/// `hub_button`.
///
/// CDXC:Release 2026-10-22 WHY: the body lives in the non-generic `settings_button_bound`; generic over the click handler it was copied into the release binary once per call site (90 copies, about 0.43 MB, plus 18 inlined into `settings_button`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn settings_button_sized<V: 'static>(
    p: &SettingsPalette,
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    leading_icon: Option<&'static str>,
    variant: ButtonVariant,
    size: ButtonSize,
    disabled: impl Into<Off>,
    disabled_reason: Option<SharedString>,
    on_click: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
    cx: &mut Context<V>,
) -> AnyElement {
    settings_button_bound(
        p,
        id.into(),
        label.into(),
        leading_icon,
        variant,
        size,
        disabled.into(),
        disabled_reason,
        bind_press(cx, on_click),
    )
}

#[allow(clippy::too_many_arguments)]
fn settings_button_bound(
    p: &SettingsPalette,
    id: ElementId,
    label: SharedString,
    leading_icon: Option<&'static str>,
    variant: ButtonVariant,
    size: ButtonSize,
    off: Off,
    disabled_reason: Option<SharedString>,
    on_click: BoundPress,
) -> AnyElement {
    let (disabled, on_click) = (off.dimmed(), off.press(on_click));
    let label = tr_text(label);
    let disabled_reason = tr_text_opt(disabled_reason);
    let variant = match variant {
        ButtonVariant::Ghost => ButtonVariant::Outline,
        other => other,
    };
    let fills = button_colors(p, variant);
    let primary = variant == ButtonVariant::Primary;
    let text = button_text(p, variant);
    let (height, side, gap, line_height) = size.metrics();
    h_flex()
        .id(id)
        .role(gpui::Role::Button)
        .aria_label(label.clone())
        .flex_shrink_0()
        .max_w_full()
        .h(px(height))
        .px(px(side))
        // `has-data-[icon=inline-start]`: `pl-2.5` at the default size, `pl-2` at sm and xs.
        .when(leading_icon.is_some(), |this| {
            this.pl(px(if size == ButtonSize::Default {
                10.0
            } else {
                8.0
            }))
        })
        .gap(px(gap))
        .items_center()
        .justify_center()
        .rounded(px(MODAL_RADIUS_CONTROL))
        .when(primary, |this| this.font_weight(gpui::FontWeight::MEDIUM))
        .border_1()
        .border_color(transparent())
        .bg(hsla(fills.rest))
        .text_size(px(14.0))
        .line_height(px(line_height))
        .text_color(hsla(text))
        .whitespace_nowrap()
        .when(disabled, |this| this.opacity(0.5))
        .when_some(
            disabled_reason
                .filter(|_| disabled)
                .and_then(|reason| button_tooltip(&label, &reason, "")),
            |this, tip| this.tooltip(tip),
        )
        .when(!disabled, |this| {
            this.cursor_pointer()
                .hover(move |this| this.bg(hsla(fills.hover)))
                .active(move |this| this.bg(hsla(fills.pressed)))
                .on_bound_press(on_click)
        })
        .children(leading_icon.map(|icon| settings_icon(icon, 16.0, text).flex_shrink_0()))
        .child(
            div()
                .min_w_0()
                .overflow_hidden()
                .text_ellipsis()
                .child(label),
        )
        .into_any_element()
}

/// A square icon button (`size='icon'` 32px, `icon-sm` 28px, `icon-xs` 24px) in any variant.
///
/// CDXC:Release 2026-10-22 WHY: the body lives in the non-generic `settings_icon_button_bound`; generic over the click handler it was copied into the release binary once per call site (19 copies, about 60 KB).
#[allow(clippy::too_many_arguments)]
pub(crate) fn settings_icon_button<V: 'static>(
    p: &SettingsPalette,
    id: impl Into<ElementId>,
    icon: &'static str,
    icon_size: f32,
    size: f32,
    variant: ButtonVariant,
    tooltip: Option<SharedString>,
    disabled: impl Into<Off>,
    on_click: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
    cx: &mut Context<V>,
) -> AnyElement {
    settings_icon_button_bound(
        p,
        id.into(),
        icon,
        icon_size,
        size,
        variant,
        tooltip,
        disabled.into(),
        bind_press(cx, on_click),
    )
}

#[allow(clippy::too_many_arguments)]
fn settings_icon_button_bound(
    p: &SettingsPalette,
    id: ElementId,
    icon: &'static str,
    icon_size: f32,
    size: f32,
    variant: ButtonVariant,
    tooltip: Option<SharedString>,
    off: Off,
    on_click: BoundPress,
) -> AnyElement {
    let (disabled, on_click) = (off.dimmed(), off.press(on_click));
    let fills = button_colors(p, variant);
    let color = button_text(p, variant);
    div()
        .id(id.clone())
        .role(gpui::Role::Button)
        .aria_label(tooltip.clone().unwrap_or_else(|| id.to_string().into()))
        .flex_shrink_0()
        .size(px(size))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(MODAL_RADIUS_CONTROL))
        .border_1()
        .border_color(transparent())
        .bg(hsla(fills.rest))
        .when(disabled, |this| this.opacity(0.5))
        .when_some(tooltip, |this, tooltip| this.tooltip(tooltip_text(tooltip)))
        .when(!disabled, |this| {
            this.cursor_pointer()
                .hover(move |this| this.bg(hsla(fills.hover)))
                .active(move |this| this.bg(hsla(fills.pressed)))
                .on_bound_press(on_click)
        })
        .child(settings_icon(icon, icon_size, color))
        .into_any_element()
}

/// `ToggleField`: a row with the Settings switch; `key` saves straight away.
pub(crate) fn toggle_field<V: SettingsPage>(
    page: &V,
    p: &SettingsPalette,
    key: &'static str,
    spec: RowSpec,
    checked: bool,
    cx: &mut Context<V>,
) -> AnyElement {
    let _ = page;
    toggle_field_with(
        p,
        key,
        spec,
        checked,
        Some(reset_key::<V>(key)),
        move |page: &mut V, next, _window, cx| {
            let store = page.settings_store().clone();
            store.update(cx, |store, cx| store.update_setting(key, json!(next), cx));
        },
        cx,
    )
}

/// `ToggleField` with a caller-owned change (an inverted key, a side effect after saving).
pub(crate) fn toggle_field_with<V: SettingsPage>(
    p: &SettingsPalette,
    id: impl Into<SharedString>,
    spec: RowSpec,
    checked: bool,
    on_reset: Option<PageAction<V>>,
    on_change: impl Fn(&mut V, bool, &mut Window, &mut Context<V>) + 'static,
    cx: &mut Context<V>,
) -> AnyElement {
    let id = id.into();
    let control = switch_control(
        p,
        SharedString::from(format!("{id}-switch")),
        spec.label.clone(),
        checked,
        false,
        None,
        on_change,
        cx,
    );
    setting_row(p, id, spec, on_reset, control, cx)
}

/// `ActionButtonPairField`: a row of neutral filled buttons on the right.
pub(crate) fn action_buttons_field<V: SettingsPage>(
    p: &SettingsPalette,
    id: &'static str,
    spec: RowSpec,
    actions: Vec<(&'static str, PageAction<V>)>,
    cx: &mut Context<V>,
) -> AnyElement {
    let buttons: Vec<AnyElement> = actions
        .into_iter()
        .enumerate()
        .map(|(index, (label, action))| {
            let action = Rc::clone(&action);
            settings_button(
                p,
                SharedString::from(format!("{id}-action-{index}")),
                label,
                None,
                ButtonVariant::Outline,
                false,
                None,
                move |page: &mut V, window, cx| action(page, window, cx),
                cx,
            )
        })
        .collect();
    let control = h_flex()
        .flex_wrap()
        .justify_end()
        .gap(px(8.0))
        .children(buttons)
        .into_any_element();
    setting_row(p, id, spec, None, control, cx)
}

/// A muted icon (the Ghostty notice's info icon, list icons).
pub(crate) fn muted_icon(p: &SettingsPalette, path: &'static str, size: f32) -> AnyElement {
    settings_icon(path, size, p.muted)
        .flex_shrink_0()
        .into_any_element()
}
