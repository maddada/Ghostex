//! One setting of the Projects page as a row: its name, the value under it, whose value it is, and
//! the buttons that change it or put the shared one back. Change opens the field in the row itself,
//! where the text stays a draft until one of its Save buttons (or Enter) saves it.
use super::super::super::super::native_modal_kit::*;
use super::super::super::fields::{
    ButtonVariant, FieldStates, Off, PageAction, ROW_PADDING_X, ROW_PADDING_Y, icon,
    settings_button, settings_icon, settings_list_item, settings_text_input, settings_textarea,
    skeleton, tooltip_text, waiting_name, waiting_words,
};
use super::super::super::palette::SettingsPalette;
use super::ProjectsTab;
use super::items::line_with_full;
use gpui::{
    AnyElement, Context, Div, InteractiveElement as _, IntoElement, KeyDownEvent,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    px,
};
use gpui_component::{h_flex, v_flex};
use std::rc::Rc;

/// The gap between a row's state word and its buttons.
const CONTROLS_GAP: f32 = 12.0;

/// Whose value a row shows, said beside its buttons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ValueState {
    /// This project has its own.
    OnlyHere,
    /// The one every project shares.
    Shared,
    /// A file in the project's own folder sets it.
    OwnFile,
    /// The snapshot new cloud boxes start from.
    InUse,
}

impl ValueState {
    fn word(self) -> &'static str {
        match self {
            Self::OnlyHere => "Only here",
            Self::Shared => "Shared",
            Self::OwnFile => "Its own file",
            Self::InUse => "In use",
        }
    }
}

pub(super) struct ValueRow {
    /// Names the row's elements; [`TextEdit`]s use the same key.
    pub(super) key: SharedString,
    pub(super) label: SharedString,
    /// What the setting is for, behind the i.
    pub(super) help: Option<SharedString>,
    /// The line under the name (none when empty), and what it shows on hover when it was cut.
    pub(super) value: String,
    pub(super) full: Option<String>,
    pub(super) state: Option<ValueState>,
    /// Everything right of the state word.
    pub(super) controls: Vec<AnyElement>,
}

/// A row that shows a value.
pub(super) fn value_row(p: &SettingsPalette, row: ValueRow) -> AnyElement {
    let group = row_group(&row.key);
    let title = row_title(p, &row.key, &row.label, row.help.clone(), &group);
    let full = row.full.unwrap_or_else(|| row.value.clone());
    let value = (!row.value.is_empty())
        .then(|| line_with_full(format!("{}-value", row.key), row.value, &full, p.muted));
    let state = row.state.map(|state| state_word(p, state));
    let controls = row_controls(state, row.controls);
    row_frame(p, &row.key, group, title, value, controls)
}

/// [`value_row`] while its answer is still to come. `row` has the likely value and state: skeletons
/// of their size stand in their places. Its controls are drawn as they are given, so one that comes
/// with the answer is given as [`to_come`]. `unnamed` is the row's place in its list when the name
/// comes with the answer too.
pub(super) fn value_row_to_come(
    p: &SettingsPalette,
    row: ValueRow,
    unnamed: Option<usize>,
) -> AnyElement {
    let group = row_group(&row.key);
    let title = match unnamed {
        Some(index) => waiting_name(p, index, 18.9),
        None => row_title(p, &row.key, &row.label, row.help, &group),
    };
    let value = (!row.value.is_empty()).then(|| {
        let likely = div().whitespace_nowrap().child(row.value);
        waiting_words(p, likely, 180.0, 18.2).into_any_element()
    });
    let state = (row.state).map(|state| skeleton(p, state_word(p, state)).flex_shrink_0());
    let controls = row_controls(state, row.controls);
    row_frame(p, &row.key, group, title, value, controls)
}

/// The skeleton of a control that comes with the answer.
pub(super) fn to_come(p: &SettingsPalette, control: impl IntoElement) -> AnyElement {
    skeleton(p, control).flex_shrink_0().into_any_element()
}

fn row_group(key: &str) -> SharedString {
    format!("projects-row-{key}").into()
}

fn row_frame(
    p: &SettingsPalette,
    key: &str,
    group: SharedString,
    title: Div,
    value: Option<AnyElement>,
    controls: Option<AnyElement>,
) -> AnyElement {
    let wash = switch_row_wash(p.foreground);
    div()
        .id(SharedString::from(format!("{key}-row")))
        .group(group)
        .w_full()
        .hover(move |this| this.bg(hsla(wash)))
        .child(settings_list_item(p, None, None, title, value, controls))
        .into_any_element()
}

/// The state word and the buttons at a row's right.
fn row_controls(state: Option<Div>, buttons: Vec<AnyElement>) -> Option<AnyElement> {
    (state.is_some() || !buttons.is_empty()).then(|| {
        h_flex()
            .flex_wrap()
            .justify_end()
            .items_center()
            .gap_x(px(CONTROLS_GAP))
            .gap_y(px(8.0))
            .children(state)
            .children(buttons)
            .into_any_element()
    })
}

/// "Only here" stands out; the other two are quiet.
fn state_word(p: &SettingsPalette, state: ValueState) -> Div {
    div()
        .flex_shrink_0()
        .whitespace_nowrap()
        .text_size(px(13.0))
        .line_height(px(18.0))
        .text_color(hsla(if state == ValueState::OnlyHere {
            p.foreground
        } else {
            p.muted
        }))
        .child(ghostex_i18n::tr(state.word()))
}

/// A row's name, with its help behind an i that shows while the row is hovered.
fn row_title(
    p: &SettingsPalette,
    key: &str,
    label: &SharedString,
    help: Option<SharedString>,
    group: &SharedString,
) -> Div {
    let group = group.clone();
    h_flex()
        .min_w_0()
        .items_center()
        .gap(px(4.0))
        .child(
            div()
                .min_w_0()
                .child(crate::app::screenshot_mode::masked_string(
                    ghostex_i18n::tr(label).to_string(),
                )),
        )
        .children(help.map(|help| {
            div()
                .id(SharedString::from(format!("{key}-info")))
                .flex_shrink_0()
                .size(px(18.0))
                .flex()
                .items_center()
                .justify_center()
                .opacity(0.0)
                .group_hover(group, |this| this.opacity(1.0))
                .tooltip_stays_on_press()
                .tooltip(tooltip_text(help))
                .child(settings_icon(icon::INFO_CIRCLE, 15.0, p.muted))
        }))
}

/// A row open for editing.
pub(super) struct EditRow {
    pub(super) key: SharedString,
    pub(super) label: SharedString,
    pub(super) help: Option<SharedString>,
    pub(super) fields: Vec<AnyElement>,
    /// What the shared value is, at the footer's left.
    pub(super) note: Option<String>,
    pub(super) cancel: PageAction<ProjectsTab>,
    /// Enter saves with this; Ctrl or Cmd with Enter does where Enter starts a new line.
    pub(super) save: PageAction<ProjectsTab>,
    pub(super) enter_is_a_new_line: bool,
    /// The Save buttons, the usual one last.
    pub(super) buttons: Vec<AnyElement>,
}

pub(super) fn edit_row(
    p: &SettingsPalette,
    row: EditRow,
    cx: &mut Context<ProjectsTab>,
) -> AnyElement {
    let group = SharedString::from(format!("projects-row-{}", row.key));
    let title = row_title(p, &row.key, &row.label, row.help, &group);
    let cancel_button = {
        let cancel = row.cancel.clone();
        settings_button(
            p,
            SharedString::from(format!("{}-cancel", row.key)),
            "Cancel",
            None,
            ButtonVariant::Outline,
            false,
            None,
            move |tab: &mut ProjectsTab, window, cx| cancel(tab, window, cx),
            cx,
        )
    };
    let note = row
        .note
        .map(|note| line_with_full(format!("{}-note", row.key), note.clone(), &note, p.muted));
    let (cancel, save, new_line) = (row.cancel, row.save, row.enter_is_a_new_line);
    v_flex()
        .id(SharedString::from(format!("{}-edit", row.key)))
        .group(group)
        .w_full()
        .px(px(ROW_PADDING_X))
        .py(px(ROW_PADDING_Y + 4.0))
        .gap(px(10.0))
        .on_key_down(cx.listener(
            move |tab: &mut ProjectsTab, event: &KeyDownEvent, window, cx| {
                let keystroke = &event.keystroke;
                match keystroke.key.as_str() {
                    "escape" => cancel(tab, window, cx),
                    "enter" if !new_line || keystroke.modifiers.secondary(cx) => {
                        save(tab, window, cx)
                    }
                    _ => return,
                }
                cx.stop_propagation();
                cx.notify();
            },
        ))
        .child(
            div()
                .text_size(px(14.0))
                .line_height(px(18.9))
                .text_color(hsla(p.foreground))
                .child(title),
        )
        .children(row.fields)
        .child(
            h_flex()
                .w_full()
                .flex_wrap()
                .items_center()
                .justify_end()
                .gap(px(8.0))
                .child(
                    div()
                        .flex_1()
                        .flex_basis(px(120.0))
                        .min_w_0()
                        .text_size(px(13.0))
                        .line_height(px(18.0))
                        .children(note),
                )
                .child(cancel_button)
                .children(row.buttons),
        )
        .into_any_element()
}

/// The text of a row open for editing, until it is saved or cancelled.
#[derive(Default)]
pub(super) struct TextEdit {
    pub(super) text: String,
    /// What the field held when it opened.
    seeded: String,
    /// Puts the caret in the field on its first draw.
    focus: bool,
}

/// The field a row opens.
pub(super) enum TextKind {
    /// Several lines; Enter starts a new one.
    Lines,
    /// One line, `width` wide or as wide as the row.
    Line { width: Option<f32>, secret: bool },
}

pub(super) struct TextSpec<'a> {
    pub(super) kind: TextKind,
    pub(super) placeholder: &'a str,
    /// Turns what is typed into what the setting takes, as it is typed.
    pub(super) normalize: Option<fn(&str) -> String>,
}

fn field_id(key: &str) -> SharedString {
    format!("projects-edit-{key}").into()
}

impl ProjectsTab {
    /// Opens the row `key` with `seed` in its field.
    pub(super) fn open_text(&mut self, key: &str, seed: String, cx: &mut Context<Self>) {
        self.forget_field(key);
        self.text_edits.insert(
            key.to_string(),
            TextEdit {
                text: seed.clone(),
                seeded: seed,
                focus: true,
            },
        );
        cx.notify();
    }

    pub(super) fn close_text(&mut self, key: &str, cx: &mut Context<Self>) {
        self.text_edits.remove(key);
        self.forget_field(key);
        cx.notify();
    }

    /// The trimmed text of the row `key`, while it is open.
    pub(super) fn typed(&self, key: &str) -> Option<String> {
        Some(self.text_edits.get(key)?.text.trim().to_string())
    }

    /// A text typed into an open row and not saved yet.
    pub(super) fn holds_typed_text(&self) -> bool {
        self.text_edits
            .values()
            .any(|edit| edit.text.trim() != edit.seeded.trim())
    }

    fn forget_field(&mut self, key: &str) {
        let id = field_id(key);
        self.fields.texts.remove(&id);
        self.fields.textareas.remove(&id);
        self.masked.remove(&id);
    }

    fn typed_into(
        &mut self,
        key: &str,
        typed: String,
        normalize: Option<fn(&str) -> String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let next = normalize
            .map(|normalize| normalize(&typed))
            .unwrap_or_else(|| typed.clone());
        if next != typed
            && let Some(state) = self.fields.texts.get(&field_id(key))
        {
            let (input, next) = (state.input.clone(), next.clone());
            input.update(cx, |input, cx| input.set_value(next, window, cx));
        }
        if let Some(edit) = self.text_edits.get_mut(key) {
            edit.text = next;
        }
        cx.notify();
    }

    /// The field of the open row `key`.
    pub(super) fn text_field(
        &mut self,
        p: &SettingsPalette,
        key: &str,
        spec: TextSpec,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = field_id(key);
        let (text, focus) = self
            .text_edits
            .get_mut(key)
            .map(|edit| (edit.text.clone(), std::mem::take(&mut edit.focus)))
            .unwrap_or_default();
        let owner = key.to_string();
        let normalize = spec.normalize;
        let on_change =
            move |tab: &mut Self, typed: String, window: &mut Window, cx: &mut Context<Self>| {
                tab.typed_into(&owner, typed, normalize, window, cx);
            };
        let placeholder = Some(spec.placeholder);
        match spec.kind {
            TextKind::Lines => {
                let state = FieldStates::textarea_state(
                    self,
                    &id,
                    &text,
                    placeholder,
                    (2, 20),
                    on_change,
                    window,
                    cx,
                );
                if focus {
                    state.update(cx, |input, cx| {
                        input.focus(window, cx);
                        let end = input.value().len();
                        input.set_selected_range(end..end, cx);
                    });
                }
                settings_textarea(p, &state, 64.0, 20, false, false, window, cx)
            }
            TextKind::Line { width, secret } => {
                let state =
                    FieldStates::text_state(self, &id, &text, placeholder, on_change, window, cx);
                if secret {
                    super::super::accounts::widgets::sync_masked(
                        &mut self.masked,
                        &id,
                        &state,
                        true,
                        window,
                        cx,
                    );
                }
                if focus {
                    state.update(cx, |input, cx| {
                        input.focus(window, cx);
                        let end = input.value().len();
                        input.set_selected_range(end..end, cx);
                    });
                }
                div()
                    .w_full()
                    .flex()
                    .child(settings_text_input(p, &state, width, secret, window, cx))
                    .into_any_element()
            }
        }
    }
}

/// The button that opens a row: "Change", or what there is to add ("Add command").
pub(super) fn row_button(
    p: &SettingsPalette,
    id: String,
    label: &'static str,
    disabled: impl Into<Off>,
    on_press: impl Fn(&mut ProjectsTab, &mut Window, &mut Context<ProjectsTab>) + 'static,
    cx: &mut Context<ProjectsTab>,
) -> AnyElement {
    settings_button(
        p,
        SharedString::from(id),
        label,
        None,
        ButtonVariant::Outline,
        disabled,
        None,
        on_press,
        cx,
    )
}

/// A Save button in an open row's footer; `primary` for the usual one.
pub(super) fn save_button(
    p: &SettingsPalette,
    id: String,
    label: impl Into<SharedString>,
    primary: bool,
    disabled: impl Into<Off>,
    save: PageAction<ProjectsTab>,
    cx: &mut Context<ProjectsTab>,
) -> AnyElement {
    settings_button(
        p,
        SharedString::from(id),
        label,
        None,
        if primary {
            ButtonVariant::Primary
        } else {
            ButtonVariant::Outline
        },
        disabled,
        None,
        move |tab: &mut ProjectsTab, window, cx| save(tab, window, cx),
        cx,
    )
}

/// `action` as the handler [`EditRow`] and [`save_button`] share.
pub(super) fn page_action(
    action: impl Fn(&mut ProjectsTab, &mut Window, &mut Context<ProjectsTab>) + 'static,
) -> PageAction<ProjectsTab> {
    Rc::new(action)
}

/// The first line of a value of several, with " …" when there is more under it.
pub(super) fn first_line(value: &str) -> String {
    let mut lines = value.trim().lines().map(str::trim);
    let first = lines.next().unwrap_or_default();
    if lines.any(|line| !line.is_empty()) {
        format!("{first} …")
    } else {
        first.to_string()
    }
}
