//! A Settings page's ⋯ menus: a square ⋯ button and, while open, its popup of actions (Accounts'
//! page menu and each account's, an agent's own page under Settings > Agents).
use super::super::super::native_modal_kit::*;
use super::super::palette::SettingsPalette;
use super::{SizedButtonVariant, settings_menu_panel, settings_square_button};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, anchored, deferred, div,
    px,
};
use gpui_component::v_flex;
use std::cell::RefCell;
use std::rc::Rc;

type Action<V> = Rc<dyn Fn(&mut V, &mut Window, &mut Context<V>)>;

thread_local! {
    /// Closes the menu drawn open last; it answers whether that one still was.
    static CLOSE_OPEN: RefCell<Option<Rc<dyn Fn(&mut App) -> bool>>> = const { RefCell::new(None) };
}

/// Closes an open ⋯ menu, so Escape closes the menu and not the Settings window (the menu holds no
/// focus of its own).
pub(crate) fn close_open_more_menu(cx: &mut App) -> bool {
    CLOSE_OPEN.take().is_some_and(|close| close(cx))
}

/// A page with ⋯ menus: it remembers which one is open, by its key.
pub(crate) trait OwnsMoreMenus: Sized + 'static {
    /// Names this page's menus apart from another page's.
    const MORE_MENUS: &'static str;
    fn open_more_menu(&mut self) -> &mut Option<String>;
}

/// One row of a menu; a row without an action is a quiet note (a helper's version).
pub(crate) struct MenuRow<V> {
    label: String,
    note: Option<String>,
    destructive: bool,
    action: Option<Action<V>>,
    separator_before: bool,
}

impl<V: OwnsMoreMenus> MenuRow<V> {
    pub(crate) fn action(
        label: impl Into<String>,
        action: impl Fn(&mut V, &mut Context<V>) + 'static,
    ) -> Self {
        Self::window_action(label, move |page, _window, cx| action(page, cx))
    }
    /// [`Self::action`] for one that needs the window (it opens a form and focuses it).
    pub(crate) fn window_action(
        label: impl Into<String>,
        action: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
    ) -> Self {
        Self {
            label: label.into(),
            note: None,
            destructive: false,
            action: Some(Rc::new(action)),
            separator_before: false,
        }
    }
    pub(crate) fn note(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            note: None,
            destructive: false,
            action: None,
            separator_before: false,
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
    pub(crate) fn enabled(mut self, enabled: bool) -> Self {
        if !enabled {
            self.action = None;
        }
        self
    }
}

/// A ⋯ button that opens `rows` under it; `key` tells the page's menus apart.
pub(crate) fn render_more_menu<V: OwnsMoreMenus>(
    page: &mut V,
    p: &SettingsPalette,
    key: &str,
    tooltip: &str,
    rows: Vec<MenuRow<V>>,
    cx: &mut Context<V>,
) -> AnyElement {
    let open = page.open_more_menu().as_deref() == Some(key);
    if open {
        let page = cx.weak_entity();
        CLOSE_OPEN.set(Some(Rc::new(move |cx| {
            page.update(cx, |page, cx| {
                cx.notify();
                page.open_more_menu().take().is_some()
            })
            .unwrap_or(false)
        })));
    }
    let toggle_key = key.to_string();
    let button = settings_square_button(
        p,
        SharedString::from(format!("{}-menu-{key}", V::MORE_MENUS)),
        "modals/settings/dots.svg",
        Some(p.muted),
        SizedButtonVariant::Outline,
        26.0,
        Some(tooltip.to_string().into()),
        false,
        None,
        move |page: &mut V, _window, cx| {
            let next = if page.open_more_menu().as_deref() == Some(toggle_key.as_str())
                || crate::app::window::menu_press::closed_by_this_press(&format!(
                    "{}-menu:{toggle_key}",
                    V::MORE_MENUS
                )) {
                None
            } else {
                Some(toggle_key.clone())
            };
            *page.open_more_menu() = next;
            cx.notify();
        },
        cx,
    );
    let popup = open.then(|| {
        let items = rows.into_iter().enumerate().map(|(index, row)| {
            let enabled = row.action.is_some();
            let action = row.action.clone();
            let quiet = row.note.is_none() && !enabled && !row.destructive;
            div()
                .w_full()
                .when(row.separator_before && index > 0, |this| {
                    this.mt(px(4.0))
                        .pt(px(4.0))
                        .border_t_1()
                        .border_color(hsla(p.hairline))
                })
                .child(
                    v_flex()
                        .id(SharedString::from(format!(
                            "{}-menu-{key}-{index}",
                            V::MORE_MENUS
                        )))
                        .w_full()
                        .px(px(8.0))
                        .py(px(if quiet { 4.0 } else { 6.0 }))
                        .rounded(px(6.0))
                        .text_size(px(if quiet { 11.5 } else { 13.0 }))
                        .text_color(hsla(if row.destructive {
                            p.destructive
                        } else if quiet {
                            p.muted
                        } else {
                            p.foreground
                        }))
                        .when(!enabled && !quiet, |this| this.opacity(0.5))
                        .when_some(action, |this, action| {
                            this.cursor_pointer()
                                .hover(move |this| this.bg(hsla(p.popup_hover)))
                                .on_click(cx.listener(
                                    move |page, _: &gpui::ClickEvent, window, cx| {
                                        *page.open_more_menu() = None;
                                        action(page, window, cx);
                                        cx.notify();
                                    },
                                ))
                        })
                        .child(row.label)
                        .children(row.note.map(|note| {
                            div()
                                .text_size(px(11.5))
                                .text_color(hsla(p.muted))
                                .child(note)
                        })),
                )
        });
        div().absolute().top_full().right_0().child(
            deferred(
                anchored()
                    .anchor(gpui::Anchor::TopRight)
                    .snap_to_window_with_margin(px(8.0))
                    .child(
                        settings_menu_panel(p, v_flex())
                            .id(SharedString::from(format!(
                                "{}-menu-{key}-popup",
                                V::MORE_MENUS
                            )))
                            .occlude()
                            .mt(px(4.0))
                            .w(px(260.0))
                            .p(px(4.0))
                            .on_mouse_down_out(cx.listener(
                                |page, _: &gpui::MouseDownEvent, _window, cx| {
                                    if let Some(key) = page.open_more_menu().take() {
                                        crate::app::window::menu_press::note_menu_closed(format!(
                                            "{}-menu:{key}",
                                            V::MORE_MENUS
                                        ));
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
