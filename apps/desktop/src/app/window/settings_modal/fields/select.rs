//! `SelectField` / `SettingsSelect`: a 32px trigger on the raised tone (12rem in list rows) whose
//! popup opens with the selected row laid over the trigger, as Base UI's select does, in the
//! `.settings-select-content` skin (the `#161616` popup, 32px rows, `#2c2c2c` selected row).
//! Built on the app modal kit's `ModalSelect` state; the popup draws above the page with
//! `deferred(anchored())`.
use super::super::super::native_modal_kit::*;
use super::super::catalog::SettingOption;
use super::super::palette::{SETTINGS_FONT, SettingsPalette};
use super::row::{CONTROL_HEIGHT, PageAction, RowSpec, setting_row, settings_icon, tooltip_text};
use super::steady::Off;
use super::{FieldStates, SettingsPage};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnchoredPositionMode, AnyElement, App, Context, FocusHandle, InteractiveElement as _,
    IntoElement, KeyDownEvent, MouseDownEvent, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, anchored, deferred, div, point, px,
};
use gpui_component::v_flex;
use std::rc::Rc;

/// Row height inside the popup (`min-height: 2rem`).
const POPUP_ROW_HEIGHT: f32 = 32.0;

/// What a dropdown or a segmented control offers. The labels are Ghostex's own words and are
/// translated where they are drawn, unless they are [`Options::said`].
#[derive(Clone, Copy)]
pub(crate) struct Options<'a> {
    pub(super) list: &'a [SettingOption],
    said: bool,
}

impl<'a> Options<'a> {
    /// Options with names among them (a project, a microphone, an account): every label stays as
    /// it is given, so words of ours come translated.
    pub(crate) fn said(list: &'a [SettingOption]) -> Self {
        Self { list, said: true }
    }

    /// The label of `option` as its list shows it.
    pub(super) fn shown(&self, option: &SettingOption) -> SharedString {
        match self.said {
            true => option.label.clone().into(),
            false => tr_text(option.label.clone()),
        }
    }
}

impl<'a, T: AsRef<[SettingOption]> + ?Sized> From<&'a T> for Options<'a> {
    fn from(list: &'a T) -> Self {
        Self {
            list: list.as_ref(),
            said: false,
        }
    }
}

pub(crate) struct SelectState {
    pub(crate) select: ModalSelect,
    pub(crate) focus: FocusHandle,
}

impl FieldStates {
    pub(crate) fn select_state(&mut self, id: &SharedString, cx: &mut App) -> &mut SelectState {
        self.selects
            .entry(id.clone())
            .or_insert_with(|| SelectState {
                select: ModalSelect::new(),
                focus: cx.focus_handle().tab_stop(true),
            })
    }
}

/// Selects only need local widget state. Private editors never touch the Settings store.
pub(crate) trait SelectOwner: Sized + 'static {
    fn select_fields(&mut self) -> &mut FieldStates;
}
impl<V: SettingsPage> SelectOwner for V {
    fn select_fields(&mut self) -> &mut FieldStates {
        self.field_states()
    }
}

fn toggle_select<V: SelectOwner>(
    page: &mut V,
    id: &SharedString,
    selected: Option<usize>,
    window: &mut Window,
    cx: &mut Context<V>,
) {
    let states = page.select_fields();
    if states.open_select.as_ref().is_some_and(|open| open != id) {
        states.close_select();
    }
    let state = states.select_state(id, cx);
    state.select.toggle(selected);
    let open = state.select.open;
    state.focus.focus(window, cx);
    states.open_select = open.then(|| id.clone());
    cx.notify();
}

fn close_select<V: SelectOwner>(page: &mut V, cx: &mut Context<V>) {
    page.select_fields().close_select();
    cx.notify();
}

/// CDXC:DesignSystem 2026-09-09 DECISION:
/// User: select rows carry no check mark. The selected row is marked by a different background instead, so the popup can match the trigger width exactly.
/// The trigger and, while open, its popup. `on_change` runs with the chosen option's value.
#[allow(clippy::too_many_arguments)]
pub(crate) fn settings_select<'a, V: SelectOwner>(
    page: &mut V,
    p: &SettingsPalette,
    id: impl Into<SharedString>,
    options: impl Into<Options<'a>>,
    value: &str,
    width: Option<f32>,
    disabled: impl Into<Off>,
    disabled_reason: Option<SharedString>,
    on_change: impl Fn(&mut V, String, &mut Window, &mut Context<V>) + Clone + 'static,
    window: &mut Window,
    cx: &mut Context<V>,
) -> AnyElement {
    settings_select_with_unavailable(
        page,
        p,
        id,
        options,
        &[],
        value,
        width,
        disabled,
        disabled_reason,
        on_change,
        window,
        cx,
    )
}

/// A select's change handler, shared by the trigger's keys and every popup row.
type SelectChange<V> = Rc<dyn Fn(&mut V, String, &mut Window, &mut Context<V>)>;

#[allow(clippy::too_many_arguments)]
pub(crate) fn settings_select_in_dialog<'a, V: SelectOwner>(
    page: &mut V,
    p: &SettingsPalette,
    id: impl Into<SharedString>,
    options: impl Into<Options<'a>>,
    value: &str,
    width: Option<f32>,
    disabled: impl Into<Off>,
    disabled_reason: Option<SharedString>,
    on_change: impl Fn(&mut V, String, &mut Window, &mut Context<V>) + Clone + 'static,
    window: &mut Window,
    cx: &mut Context<V>,
) -> AnyElement {
    settings_select_shared(
        page,
        p,
        id.into(),
        options.into(),
        None,
        &[],
        None,
        value,
        width,
        disabled.into(),
        disabled_reason,
        3,
        None,
        Rc::new(on_change),
        window,
        cx,
    )
}

/// [`settings_select`] where each option may carry a muted description line beneath its label.
/// Used for Settings > Agents > Permission mode so each approval mode explains what it does.
#[allow(clippy::too_many_arguments)]
pub(crate) fn settings_select_described<V: SelectOwner>(
    page: &mut V,
    p: &SettingsPalette,
    id: impl Into<SharedString>,
    options: &[(SettingOption, Option<String>)],
    value: &str,
    width: Option<f32>,
    disabled: impl Into<Off>,
    disabled_reason: Option<SharedString>,
    // Words the closed dropdown shows in grey instead of the picked option's: what applies while
    // the option itself says "Same for every agent".
    quiet: Option<SharedString>,
    on_change: impl Fn(&mut V, String, &mut Window, &mut Context<V>) + Clone + 'static,
    window: &mut Window,
    cx: &mut Context<V>,
) -> AnyElement {
    let plain: Vec<SettingOption> = options.iter().map(|(opt, _)| opt.clone()).collect();
    let descriptions: Vec<Option<String>> = options.iter().map(|(_, desc)| desc.clone()).collect();
    settings_select_shared(
        page,
        p,
        id.into(),
        (&plain).into(),
        Some(&descriptions),
        &[],
        None,
        value,
        width,
        disabled.into(),
        disabled_reason,
        1,
        quiet,
        Rc::new(on_change),
        window,
        cx,
    )
}

/// [`settings_select`] with options that show, dimmed, but cannot be picked (`unavailable` holds
/// their values): an editor app that is not installed, for example.
///
/// CDXC:Release 2026-10-22 WHY: the body lives in `settings_select_shared`, generic over the page only; generic over the change handler too it was copied into the release binary once per call site (11 copies plus 12 inlined into `select_field`, about 0.29 MB).
#[allow(clippy::too_many_arguments)]
pub(crate) fn settings_select_with_unavailable<'a, V: SelectOwner>(
    page: &mut V,
    p: &SettingsPalette,
    id: impl Into<SharedString>,
    options: impl Into<Options<'a>>,
    unavailable: &[String],
    value: &str,
    width: Option<f32>,
    disabled: impl Into<Off>,
    disabled_reason: Option<SharedString>,
    on_change: impl Fn(&mut V, String, &mut Window, &mut Context<V>) + Clone + 'static,
    window: &mut Window,
    cx: &mut Context<V>,
) -> AnyElement {
    settings_select_shared(
        page,
        p,
        id.into(),
        options.into(),
        None,
        unavailable,
        None,
        value,
        width,
        disabled.into(),
        disabled_reason,
        1,
        None,
        Rc::new(on_change),
        window,
        cx,
    )
}

/// [`settings_select`] whose open list ends with a quiet line that can't be picked (`footer`):
/// Settings › Dictation's machine picker says "Only connected machines shown" there.
#[allow(clippy::too_many_arguments)]
pub(crate) fn settings_select_with_footer<'a, V: SelectOwner>(
    page: &mut V,
    p: &SettingsPalette,
    id: impl Into<SharedString>,
    options: impl Into<Options<'a>>,
    footer: SharedString,
    value: &str,
    width: Option<f32>,
    on_change: impl Fn(&mut V, String, &mut Window, &mut Context<V>) + Clone + 'static,
    window: &mut Window,
    cx: &mut Context<V>,
) -> AnyElement {
    settings_select_shared(
        page,
        p,
        id.into(),
        options.into(),
        None,
        &[],
        Some(footer),
        value,
        width,
        Off::No,
        None,
        1,
        None,
        Rc::new(on_change),
        window,
        cx,
    )
}

#[allow(clippy::too_many_arguments)]
fn settings_select_shared<V: SelectOwner>(
    page: &mut V,
    p: &SettingsPalette,
    id: SharedString,
    options: Options<'_>,
    descriptions: Option<&[Option<String>]>,
    unavailable: &[String],
    footer: Option<SharedString>,
    value: &str,
    width: Option<f32>,
    off: Off,
    disabled_reason: Option<SharedString>,
    popup_priority: usize,
    quiet: Option<SharedString>,
    on_change: SelectChange<V>,
    window: &mut Window,
    cx: &mut Context<V>,
) -> AnyElement {
    let unavailable: Vec<String> = unavailable.to_vec();
    let selected = options.list.iter().position(|option| option.value == value);
    let disabled = off.dimmed();
    if !off.waits() && page.select_fields().pending_open_select.as_ref() == Some(&id) {
        page.select_fields().pending_open_select = None;
        toggle_select(page, &id, selected, window, cx);
    }
    let label = selected
        .map(|index| &options.list[index].label)
        .map(|label| match options.said {
            true => label.clone(),
            false => ghostex_i18n::tr(label).to_string(),
        })
        .unwrap_or_else(|| value.to_string());
    let is_quiet = quiet.is_some();
    let label = quiet.map_or(label, |quiet| ghostex_i18n::tr(&quiet).to_string());
    let (open, focus, trigger_bounds, highlight) = {
        let state = page.select_fields().select_state(&id, cx);
        (
            state.select.open,
            state.focus.clone(),
            state.select.trigger_bounds.clone(),
            state.select.highlight,
        )
    };
    let focused = focus.is_focused(window);
    let p = *p;
    let key_id = id.clone();
    let key_options: Vec<String> = options
        .list
        .iter()
        .map(|option| option.value.clone())
        .collect();
    let key_labels: Vec<String> = options
        .list
        .iter()
        .map(|option| {
            // A hotkey's icons come before its words (the Spaces swipe keys), or are all it has.
            let label = options.shown(option);
            let words = label.trim_start_matches(|character: char| {
                ghostex_settings_catalog::key_icons::is_key_icon(character)
                    || character.is_whitespace()
            });
            if words.is_empty() {
                ghostex_settings_catalog::key_icons::key_words(&label).to_lowercase()
            } else {
                words.to_lowercase()
            }
        })
        .collect();
    let key_change = on_change.clone();
    let key_unavailable = unavailable.clone();
    let trigger = div()
        .id(SharedString::from(format!("{id}-trigger")))
        .role(gpui::Role::ComboBox)
        .accessibility_id(format!("{id}-trigger"))
        .aria_value(label.clone())
        .aria_expanded(open)
        .track_focus(&focus)
        .flex_shrink_0()
        .when_some(width, |this, width| this.w(px(width)))
        .when(width.is_none(), |this| this.w_full())
        .max_w_full()
        .min_w_0()
        .h(px(CONTROL_HEIGHT))
        .px(px(12.0))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(6.0))
        .rounded(px(MODAL_RADIUS_CONTROL))
        .border_1()
        .border_color(hsla(if focused || open { p.muted } else { p.hairline }))
        .bg(hsla(p.raised))
        .text_size(px(14.0))
        .line_height(px(20.0))
        .text_color(hsla(if is_quiet { p.muted } else { p.foreground }))
        .when(disabled, |this| this.opacity(0.5))
        .when_some(disabled_reason.filter(|_| disabled), |this, reason| {
            this.tooltip(tooltip_text(reason))
        })
        .when(!disabled, |this| {
            this.cursor_pointer()
                .hover(move |this| this.bg(hsla(p.raised_hover)))
        })
        .when(off.waits(), |this| {
            // Also not the row behind it.
            this.on_click(|_, _, app| app.stop_propagation())
        })
        .when(!off.locked(), |this| {
            let click_id = id.clone();
            this.on_press(cx, move |page, window, cx| {
                toggle_select(page, &click_id, selected, window, cx);
            })
            .on_key_down(cx.listener(
                move |page, event: &KeyDownEvent, window, cx| {
                    let key = event.keystroke.key.as_str();
                    let count = key_options.len();
                    let state = page.select_fields().select_state(&key_id, cx);
                    if !state.select.open {
                        if matches!(key, "enter" | "space" | "down" | "up") {
                            cx.stop_propagation();
                            toggle_select(page, &key_id, selected, window, cx);
                        }
                        return;
                    }
                    cx.stop_propagation();
                    // Typeahead: jump to the next option starting with the typed letter.
                    if let Some(typed) = event
                        .keystroke
                        .key_char
                        .as_deref()
                        .filter(|typed| typed.chars().count() == 1 && !typed.trim().is_empty())
                    {
                        let typed = typed.to_lowercase();
                        let start = state.select.highlight.map(|index| index + 1).unwrap_or(0);
                        if let Some(index) = (0..count)
                            .map(|offset| (start + offset) % count.max(1))
                            .find(|index| key_labels[*index].starts_with(&typed))
                        {
                            state.select.highlight = Some(index);
                        }
                        cx.notify();
                        return;
                    }
                    let key = if key == "space" { "enter" } else { key };
                    match state.select.handle_key(key, count) {
                        ModalSelectKey::Choose(index) => {
                            page.select_fields().open_select = None;
                            if let Some(value) = key_options
                                .get(index)
                                .filter(|value| !key_unavailable.contains(value))
                                .cloned()
                            {
                                key_change(page, value, window, cx);
                            }
                        }
                        ModalSelectKey::Consumed => {
                            if !page.select_fields().select_state(&key_id, cx).select.open {
                                page.select_fields().open_select = None;
                            }
                        }
                        ModalSelectKey::Ignored => {}
                    }
                    cx.notify();
                },
            ))
        })
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(label),
        )
        .child(settings_icon(super::SELECT_CHEVRON, 16.0, p.muted).flex_shrink_0());
    let wrapper = div()
        .flex_shrink_0()
        .when_some(width, |this, width| this.w(px(width)))
        .when(width.is_none(), |this| this.w_full())
        .max_w_full()
        .min_w_0()
        .on_children_prepainted(capture_child_bounds(trigger_bounds.clone(), 0))
        .child(trigger);
    if !open || off.waits() {
        return wrapper.into_any_element();
    }
    let Some(bounds) = trigger_bounds.get() else {
        return wrapper.into_any_element();
    };
    let has_descriptions = descriptions.is_some_and(|list| {
        list.iter()
            .any(|desc| desc.as_deref().is_some_and(|s| !s.is_empty()))
    });
    let rows = options.list.iter().enumerate().map(|(index, option)| {
        let is_selected = selected == Some(index);
        let highlighted = highlight == Some(index);
        let pickable = !unavailable.contains(&option.value);
        let value = option.value.clone();
        let on_change = on_change.clone();
        let description = descriptions
            .and_then(|list| list.get(index))
            .and_then(|desc| desc.clone())
            .filter(|desc| !desc.is_empty());
        let label_el = if let Some(desc) = description {
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(px(2.0))
                .child(
                    div()
                        .w_full()
                        .text_size(px(13.5))
                        .line_height(px(18.0))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .child(options.shown(option)),
                )
                .child(
                    div()
                        .w_full()
                        .text_size(px(11.5))
                        .line_height(px(15.5))
                        .text_color(hsla(p.muted))
                        .child(tr_text(desc)),
                )
                .into_any_element()
        } else {
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(options.shown(option))
                .into_any_element()
        };
        div()
            .id((SharedString::from(format!("{id}-option")), index))
            .role(gpui::Role::ListBoxOption)
            .aria_label(options.shown(option))
            .aria_selected(is_selected)
            .w_full()
            .flex_shrink_0()
            .min_h(px(POPUP_ROW_HEIGHT))
            .px(px(if has_descriptions { 10.0 } else { 8.0 }))
            .py(px(if has_descriptions { 7.0 } else { 6.0 }))
            .flex()
            .items_center()
            .rounded(px(6.0))
            .text_size(px(14.0))
            .line_height(px(20.0))
            .cursor_default()
            .text_color(hsla(if is_selected {
                p.popup_selected_foreground
            } else {
                p.foreground
            }))
            .when(is_selected, |this| this.bg(hsla(p.popup_selected)))
            .when(!is_selected && highlighted, |this| {
                this.bg(hsla(p.popup_hover))
            })
            .when(!is_selected && pickable, |this| {
                this.hover(move |this| this.bg(hsla(p.popup_hover)))
            })
            .when(!pickable, |this| this.opacity(0.45))
            .when(pickable, |this| {
                this.on_press(cx, move |page, window, cx| {
                    close_select(page, cx);
                    on_change(page, value.clone(), window, cx);
                })
            })
            .child(label_el)
    });
    let popup_width = if has_descriptions {
        bounds.size.width.max(px(292.0))
    } else {
        bounds.size.width
    };
    let (popup_x, top) = if has_descriptions {
        let right_aligned = bounds.origin.x + bounds.size.width - popup_width;
        (
            right_aligned.max(px(8.0)),
            bounds.origin.y + bounds.size.height + px(4.0),
        )
    } else {
        // Base UI lays the selected row over the trigger: the row's text sits on the trigger's text.
        let selected_offset = selected.unwrap_or(0) as f32 * POPUP_ROW_HEIGHT;
        (
            bounds.origin.x,
            bounds.origin.y - px(7.0) - px(selected_offset),
        )
    };
    let max_height = (window.viewport_size().height - px(16.0)).max(px(0.0));
    let list = v_flex()
        .id(SharedString::from(format!("{id}-popup-list")))
        .w_full()
        .max_h(max_height - px(2.0))
        .overflow_y_scroll()
        .p(px(6.0));
    let popup = super::settings_menu_panel(&p, div())
        .id(SharedString::from(format!("{id}-popup")))
        .occlude()
        .w(popup_width)
        .max_h(max_height)
        .font_family(SETTINGS_FONT)
        .on_mouse_down_out(
            cx.listener(move |page, event: &MouseDownEvent, _window, cx| {
                if bounds.contains(&event.position) {
                    return;
                }
                close_select(page, cx);
            }),
        )
        .child(list.children(rows).when_some(footer, |this, footer| {
            this.child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .px(px(8.0))
                    .pt(px(6.0))
                    .pb(px(4.0))
                    .text_size(px(12.0))
                    .line_height(px(16.0))
                    .text_color(hsla(p.muted))
                    .child(footer),
            )
        }));
    wrapper
        .child(
            deferred(
                anchored()
                    .position_mode(AnchoredPositionMode::Window)
                    .position(point(popup_x, top.max(px(8.0))))
                    .snap_to_window_with_margin(px(8.0))
                    .child(popup),
            )
            .with_priority(popup_priority),
        )
        .into_any_element()
}

/// `SelectField`: a setting row with a select; `width` is the row's trigger width (`None` for
/// the standard 12rem).
#[allow(clippy::too_many_arguments)]
pub(crate) fn select_field<'a, V: SettingsPage>(
    page: &mut V,
    p: &SettingsPalette,
    id: impl Into<SharedString>,
    spec: RowSpec,
    on_reset: Option<PageAction<V>>,
    options: impl Into<Options<'a>>,
    value: &str,
    width: Option<f32>,
    on_change: impl Fn(&mut V, String, &mut Window, &mut Context<V>) + Clone + 'static,
    window: &mut Window,
    cx: &mut Context<V>,
) -> AnyElement {
    let id = id.into();
    let disabled = spec.disabled_reason.is_some();
    let control = settings_select(
        page,
        p,
        id.clone(),
        options,
        value,
        Some(width.unwrap_or(super::row::SELECT_WIDTH)),
        disabled,
        spec.disabled_reason.clone(),
        on_change,
        window,
        cx,
    );
    setting_row(p, id, spec, on_reset.filter(|_| !disabled), control, cx)
}
