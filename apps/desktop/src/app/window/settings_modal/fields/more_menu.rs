//! The ⋯ button of a Settings row and the menu under it, for what a row's own buttons don't offer:
//! rare or dangerous actions. One menu is open on a page at a time.
use super::super::super::native_modal_kit::*;
use super::super::palette::SettingsPalette;
use super::{Off, SizedButtonVariant, settings_menu_panel, settings_square_button};
use crate::app::window::menu_press::{closed_by_this_press, note_menu_closed};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Context, FocusHandle, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
    anchored, deferred, div, px,
};
use gpui_component::v_flex;
use std::rc::Rc;

/// A page with ⋯ menus: it keeps which one is open.
pub(crate) trait HasMoreMenu: 'static + Sized {
    fn open_more_menu(&mut self) -> &mut Option<OpenMenu>;
}

/// The open menu, by the key it was drawn with. It holds the keyboard while it is open, so Escape
/// closes it and not the Settings window.
pub(crate) struct OpenMenu {
    key: String,
    focus: FocusHandle,
    /// What had the keyboard before.
    before: Option<FocusHandle>,
}

impl OpenMenu {
    fn open(key: String, window: &mut Window, cx: &mut App) -> Self {
        let before = window.focused(cx);
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        Self { key, focus, before }
    }

    /// Gives the keyboard back, unless something else took it meanwhile.
    fn close(self, window: &mut Window, cx: &mut App) {
        if self.focus.is_focused(window)
            && let Some(before) = self.before
        {
            before.focus(window, cx);
        }
    }
}

type Action<V> = Rc<dyn Fn(&mut V, &mut Window, &mut Context<V>)>;

/// One row of a menu; a row without an action is a quiet note (a helper's version).
pub(crate) struct MenuRow<V> {
    label: String,
    note: Option<String>,
    destructive: bool,
    action: Option<Action<V>>,
    separator_before: bool,
    /// It has an action, which waits ([`Self::off`]).
    waits: bool,
}

impl<V> MenuRow<V> {
    pub(crate) fn action(
        label: impl Into<String>,
        action: impl Fn(&mut V, &mut Context<V>) + 'static,
    ) -> Self {
        Self::action_in(label, move |page, _, cx| action(page, cx))
    }

    /// [`Self::action`] for one that needs the window: it opens a form with a text box.
    pub(crate) fn action_in(
        label: impl Into<String>,
        action: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
    ) -> Self {
        Self {
            label: label.into(),
            note: None,
            destructive: false,
            action: Some(Rc::new(action)),
            separator_before: false,
            waits: false,
        }
    }

    pub(crate) fn note(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            note: None,
            destructive: false,
            action: None,
            separator_before: false,
            waits: false,
        }
    }

    pub(crate) fn detail(mut self, note: impl Into<String>) -> Self {
        self.note = Some(note.into());
        self
    }

    pub(crate) fn destructive(mut self) -> Self {
        self.destructive = true;
        self
    }

    /// Draws a line above the row, starting a new group.
    pub(crate) fn group(mut self) -> Self {
        self.separator_before = true;
        self
    }

    /// Greys the row out and takes its action away.
    pub(crate) fn enabled(self, enabled: bool) -> Self {
        self.off(!enabled)
    }

    /// [`Self::enabled`] for a row that may wait: it is greyed only when that takes long.
    pub(crate) fn off(mut self, off: impl Into<Off>) -> Self {
        let off = off.into();
        if off.locked() {
            self.action = None;
        }
        self.waits = off.waits();
        self
    }
}

/// Which menu to draw. `page` and `key` name it: `page` is the same for all menus of a page, and
/// `key` tells them apart.
pub(crate) struct MoreMenu<'a> {
    pub(crate) page: &'static str,
    pub(crate) key: &'a str,
    pub(crate) tooltip: SharedString,
    /// The button's side: 32 beside the buttons of a row, less in a tight header.
    pub(crate) size: f32,
}

/// A ⋯ button that opens `rows` under it.
pub(crate) fn settings_more_menu<V: HasMoreMenu>(
    page: &mut V,
    p: &SettingsPalette,
    menu: MoreMenu,
    rows: Vec<MenuRow<V>>,
    cx: &mut Context<V>,
) -> AnyElement {
    let open = (page.open_more_menu().as_ref())
        .filter(|open| open.key == menu.key)
        .map(|open| open.focus.clone());
    let id = format!("{}-menu-{}", menu.page, menu.key);
    let press_key: SharedString = format!("{}-menu:{}", menu.page, menu.key).into();
    let toggle_key = menu.key.to_string();
    let toggle_press = press_key.clone();
    let button = settings_square_button(
        p,
        SharedString::from(id.clone()),
        "modals/settings/dots.svg",
        Some(p.muted),
        SizedButtonVariant::Outline,
        menu.size,
        Some(tr_text(menu.tooltip)),
        false,
        None,
        move |page: &mut V, window, cx| {
            let open = page.open_more_menu().take();
            let same = open.as_ref().is_some_and(|open| open.key == toggle_key);
            if let Some(open) = open {
                open.close(window, cx);
            }
            if !same && !closed_by_this_press(&toggle_press) {
                *page.open_more_menu() = Some(OpenMenu::open(toggle_key.clone(), window, cx));
            }
            cx.notify();
        },
        cx,
    );
    let popup = open.map(|focus| {
        let items: Vec<AnyElement> = (rows.into_iter().enumerate())
            .map(|(index, row)| menu_row(p, format!("{id}-{index}"), index > 0, row, cx))
            .collect();
        div().absolute().top_full().right_0().child(
            deferred(
                anchored()
                    .anchor(gpui::Anchor::TopRight)
                    .snap_to_window_with_margin(px(8.0))
                    .child(
                        settings_menu_panel(p, v_flex())
                            .id(SharedString::from(format!("{id}-popup")))
                            .role(gpui::Role::Menu)
                            .track_focus(&focus)
                            .occlude()
                            .mt(px(4.0))
                            .w(px(260.0))
                            .p(px(4.0))
                            .on_key_down(cx.listener(
                                |page, event: &gpui::KeyDownEvent, window, cx| {
                                    // No key reaches the window, which would close or search.
                                    cx.stop_propagation();
                                    if event.keystroke.key == "escape"
                                        && let Some(open) = page.open_more_menu().take()
                                    {
                                        open.close(window, cx);
                                        cx.notify();
                                    }
                                },
                            ))
                            .on_mouse_down_out(cx.listener(
                                move |page, _: &gpui::MouseDownEvent, window, cx| {
                                    if let Some(open) = page.open_more_menu().take() {
                                        note_menu_closed(press_key.clone());
                                        open.close(window, cx);
                                    }
                                    cx.notify();
                                },
                            ))
                            .children(items),
                    ),
            )
            .with_priority(1),
        )
    });
    div()
        .relative()
        .flex_shrink_0()
        .child(button)
        .children(popup)
        .into_any_element()
}

fn menu_row<V: HasMoreMenu>(
    p: &SettingsPalette,
    id: String,
    may_separate: bool,
    row: MenuRow<V>,
    cx: &mut Context<V>,
) -> AnyElement {
    let hover = p.popup_hover;
    let enabled = row.action.is_some();
    let quiet = row.note.is_none() && !enabled && !row.destructive;
    let color = if row.destructive {
        p.destructive
    } else if quiet {
        p.muted
    } else {
        p.foreground
    };
    let label = tr_text(row.label);
    let item = v_flex()
        .id(SharedString::from(id))
        .role(gpui::Role::MenuItem)
        .aria_label(label.clone())
        .w_full()
        .px(px(8.0))
        .py(px(if quiet { 4.0 } else { 6.0 }))
        .rounded(px(6.0))
        .text_size(px(if quiet { 11.5 } else { 13.0 }))
        .text_color(hsla(color))
        .when(!enabled && !quiet && !row.waits, |this| this.opacity(0.5))
        .when_some(row.action, |this, action| {
            this.cursor_pointer()
                .hover(move |this| this.bg(hsla(hover)))
                .on_click(cx.listener(move |page, _: &gpui::ClickEvent, window, cx| {
                    if let Some(open) = page.open_more_menu().take() {
                        open.close(window, cx);
                    }
                    action(page, window, cx);
                    cx.notify();
                }))
        })
        .child(label)
        .children(row.note.map(|note| {
            div()
                .text_size(px(11.5))
                .text_color(hsla(p.muted))
                .child(tr_text(note))
        }));
    div()
        .w_full()
        .when(row.separator_before && may_separate, |this| {
            this.mt(px(4.0))
                .pt(px(4.0))
                .border_t_1()
                .border_color(hsla(p.hairline))
        })
        .child(item)
        .into_any_element()
}
