//! The header's ⋯ menu in the page. The desktop's holds the controls the user did not pin
//! (`render/workarea_header/header_pins.rs`); of those a page can answer Work, Popout, which opens
//! the chat in a browser tab of its own, and Customize.

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, deferred, div, px,
};
use gpui_component::ElementExt as _;

use crate::GhostexGpuiApp;
use crate::app::consts::*;
use crate::app::helpers::*;

const MENU_WIDTH: f32 = 200.0;

/// The ⋯ menu: whether it is open and where its button was painted.
#[derive(Default)]
pub(crate) struct WebHeaderMenu {
    open: bool,
    anchor: std::rc::Rc<std::cell::Cell<Option<gpui::Bounds<gpui::Pixels>>>>,
}

impl GhostexGpuiApp {
    pub(crate) fn render_web_header_more_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let anchor = self.header_menu.anchor.clone();
        let work = self.work_button_bounds.clone();
        let open = self.header_menu.open;
        header_icon_button("web-header-more", open)
            .role(gpui::Role::Button)
            .aria_label("More header controls")
            .aria_expanded(open)
            .child(header_icon(TITLEBAR_ICON_DOTS, titlebar_icon_color()))
            .tooltip(|window, cx| titlebar_tooltip("More", window, cx))
            .on_click(cx.listener(|app, _, _, cx| {
                app.header_menu.open = !app.header_menu.open;
                cx.notify();
            }))
            // The Work card hangs from ⋯, as on the desktop.
            .on_prepaint(move |bounds, _, _| {
                anchor.set(Some(bounds));
                work.set(bounds);
            })
            .into_any_element()
    }

    /// The open chat has a Work panel, and Work is not switched off in Customize.
    fn web_offers_work(&self, cx: &gpui::App) -> bool {
        let session = self
            .web_visible_session()
            .filter(|session| !self.web_shows_terminal(session));
        let chat = session.and_then(|session| self.native_chats.get(session));
        let hidden = crate::shared_settings::shared_sidebar_settings_snapshot()
            .object()
            .get(WORK_TITLEBAR_BUTTON_HIDDEN_SETTINGS_KEY)
            == Some(&serde_json::Value::Bool(true));
        !hidden && chat.is_some_and(|(_, view)| view.read(cx).work_panel_available())
    }

    /// Session details makes way while it opens.
    fn toggle_web_work_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = self.web_visible_session().cloned() else {
            return;
        };
        let Some((_, view)) = self.native_chats.get(&session).cloned() else {
            return;
        };
        let key = session.to_sidebar_session_id();
        let details_put_away = !view.read(cx).work_panel_shown_or_closing()
            && self.session_details_choices.is_open(&key);
        if details_put_away {
            self.session_details_choices.set(&key, false);
        }
        let anchor = self.work_button_bounds.get();
        view.update(cx, |view, cx| {
            view.toggle_work_panel_from_header(anchor, details_put_away, window, cx)
        });
    }

    fn web_header_menu_row(
        &self,
        id: &'static str,
        icon: &'static str,
        label: &'static str,
        run: fn(&mut Self, &mut Window, &mut Context<Self>),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let text = titlebar_popup_menu_foreground();
        div()
            .id(id)
            .role(gpui::Role::MenuItem)
            .aria_label(label)
            .h(px(30.0))
            .px(px(10.0))
            .mx(px(4.0))
            .flex()
            .items_center()
            .gap(px(8.0))
            .rounded(px(6.0))
            .text_size(px(12.5))
            .text_color(text)
            .cursor_default()
            .hover(|row| row.bg(titlebar_popup_menu_hover_color()))
            .child(header_icon(icon, text))
            .child(label)
            .on_click(cx.listener(move |app, _, window, cx| {
                app.header_menu.open = false;
                run(app, window, cx);
                cx.notify();
            }))
            .into_any_element()
    }

    pub(crate) fn render_web_header_more_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.header_menu.open {
            return None;
        }
        let trigger = self.header_menu.anchor.get()?;
        let mut rows = Vec::new();
        if self.web_offers_work(cx) {
            rows.push(self.web_header_menu_row(
                "web-header-more-work",
                "titlebar/layout-board-split.svg",
                "Work",
                Self::toggle_web_work_panel,
                cx,
            ));
        }
        if self.web_visible_session().is_some() {
            rows.push(self.web_header_menu_row(
                "web-header-more-popout",
                "titlebar/external-link.svg",
                "Popout",
                |_, _, _| open_page_in_new_tab(),
                cx,
            ));
            rows.push(
                div()
                    .h(px(1.0))
                    .my(px(4.0))
                    .mx(px(8.0))
                    .bg(titlebar_popup_menu_border_color())
                    .into_any_element(),
            );
        }
        rows.push(self.web_header_menu_row(
            "web-header-more-customize",
            "titlebar/adjustments-horizontal.svg",
            "Customize",
            |app, _, cx| app.open_gpui_settings_extensions_page(None, cx),
            cx,
        ));
        Some(
            deferred(
                div()
                    .id("web-header-more-menu")
                    .absolute()
                    .left(trigger.right() - px(MENU_WIDTH))
                    .top(trigger.bottom() + px(5.0))
                    .w(px(MENU_WIDTH))
                    .py(px(4.0))
                    .flex()
                    .flex_col()
                    .rounded(px(10.0))
                    .border_1()
                    .border_color(titlebar_popup_menu_border_color())
                    .bg(titlebar_popup_menu_background())
                    .shadow_lg()
                    .occlude()
                    .on_mouse_down_out(cx.listener(|app, _, window, cx| {
                        // A press on the button itself is its own toggle.
                        let on_trigger = app
                            .header_menu
                            .anchor
                            .get()
                            .is_some_and(|bounds| bounds.contains(&window.mouse_position()));
                        if !on_trigger {
                            app.header_menu.open = false;
                            cx.notify();
                        }
                    }))
                    .children(floating_glass_backdrop(
                        gpui::Corners::all(px(10.0)),
                        titlebar_popup_menu_background(),
                        chrome_uses_light_appearance(),
                    ))
                    .children(rows),
            )
            .with_priority(30)
            .into_any_element(),
        )
    }
}

/// The page's address names the open chat (`web_remember_open_session`). The new tab keeps this
/// page as its opener, which is what hands it the tab's sign-in key.
fn open_page_in_new_tab() {
    let Some(window) = web_sys::window() else {
        return;
    };
    if let Ok(url) = window.location().href() {
        let _ = window.open_with_url_and_target(&url, "_blank");
    }
}
