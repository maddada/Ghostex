//! Menu dropdowns drawn inside the main window instead of in a pop-up window of their own: the
//! header's menus (Start, ⋯, Commit, Open, Help, Updates, Extensions), the Browser's ⋯ and page
//! size menus, and every context menu opened through `GpuiContextMenu` (app/context_menu.rs).
//!
//! CDXC:ContextMenus 2026-12-17 DECISION:
//! User, on the "Windowless web views on by default?" page (Q1774, "inside-when-windowless"): "if windowless is working well then we can stop showing context menu and other stuff in separate window like we do now to avoid the cef content appearing above them". With Windowless web views on (cef/windowless_pages.rs) every page draws in GPUI's paint order, so a menu drawn in the window shows over pages like over anything else; with it off, menus keep their windows, which stay above the pages' native views. The same `GpuiTitlebarPopupWindow` view draws either way, so every row's action reaches the same handlers. This step moves the menus; the popover panels (Notifications, Resources, Jobs, Share, account usage, session links) still open windows of their own.
//! SEE-ALSO: titlebar/popup_lifecycle.rs (where a dropdown opens and closes), window/titlebar_panels.rs (the view), render/root.rs (where it draws).

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Bounds, Entity, FocusHandle, InteractiveElement as _, IntoElement as _,
    MouseDownEvent, ParentElement as _, Pixels, Styled as _, Window, deferred, div, px,
};

use crate::app::helpers::*;
use crate::app::window::*;
use crate::*;

/// A menu dropdown drawn inside the main window (`GhostexGpuiApp::titlebar_popup_in_window`).
pub(crate) struct InWindowTitlebarPopup {
    view: Entity<GpuiTitlebarPopupWindow>,
    /// Where it draws, in the window's coordinates.
    pub(crate) bounds: Bounds<Pixels>,
    /// The menu's own focus, which takes the keyboard while it is open.
    menu_focus: FocusHandle,
    /// What had the keyboard before the menu took it, given back when it closes.
    previous_focus: Option<FocusHandle>,
}

impl InWindowTitlebarPopup {
    /// Gives the keyboard back to what had it before, unless the press that closed the menu moved
    /// it somewhere else (a text field, a page).
    fn release_focus(self, window: &mut Window, cx: &mut gpui::App) {
        let menu_has_it =
            self.menu_focus.contains_focused(window, cx) || window.focused(cx).is_none();
        if menu_has_it && let Some(previous) = self.previous_focus {
            previous.focus(window, cx);
        }
    }
}

/// Whether menu dropdowns draw inside the main window: only with Windowless web views on, where
/// pages draw under them (CDXC:ContextMenus 2026-12-17 above).
pub(crate) fn titlebar_menus_draw_in_window() -> bool {
    crate::cef::windowless_pages()
}

impl GhostexGpuiApp {
    /// Opens `content` as a dropdown drawn inside `window` at `popup_bounds` (screen coordinates,
    /// as its own window would take them). False when it opens a window instead: a popover panel,
    /// a dropdown of another window, or Windowless web views off.
    pub(crate) fn open_titlebar_popup_in_window(
        &mut self,
        kind: GpuiTitlebarPopupKind,
        content: &GpuiTitlebarPopupContent,
        popup_bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let GpuiTitlebarPopupContent::Menu(menu) = content else {
            return false;
        };
        let main_window = gpui::Window::window_handle(window);
        if !titlebar_menus_draw_in_window() || self.main_window_handle != Some(main_window) {
            return false;
        }
        let previous_focus = window.focused(cx);
        let menu_focus = menu.focus_handle(cx);
        // Focuses the menu in this window, so its keys and rows' actions start there.
        let view = GpuiTitlebarPopupWindow::new(
            cx.entity().downgrade(),
            main_window,
            kind,
            content.clone(),
            window,
            cx,
        );
        let origin = window.bounds().origin;
        self.titlebar_popup_in_window = Some(InWindowTitlebarPopup {
            view,
            bounds: Bounds::new(popup_bounds.origin - origin, popup_bounds.size),
            menu_focus,
            previous_focus,
        });
        true
    }

    /// Whether `view` is the dropdown drawn inside the window now.
    pub(crate) fn titlebar_popup_in_window_is(&self, view: Option<gpui::EntityId>) -> bool {
        self.titlebar_popup_in_window
            .as_ref()
            .is_some_and(|popup| Some(popup.view.entity_id()) == view)
    }

    /// Whether a dropdown drawn inside the window has the keyboard: its keys are the menu's, so
    /// the root's terminal text fallback leaves them alone (render/root.rs).
    pub(crate) fn in_window_menu_has_keyboard(&self, window: &Window, cx: &gpui::App) -> bool {
        self.titlebar_popup_in_window
            .as_ref()
            .is_some_and(|popup| popup.menu_focus.contains_focused(window, cx))
    }

    /// Forgets the dropdown drawn inside the window and gives the keyboard back.
    pub(crate) fn close_titlebar_popup_in_window(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if let Some(popup) = self.titlebar_popup_in_window.take() {
            popup.release_focus(window, cx);
            cx.notify();
        }
    }

    /// Rebuilds the open menu dropdown's rows for `content_height` (capped as when it opened,
    /// and above the window's bottom when `keep_above_window_bottom`), wherever it draws: in its
    /// own window, which is resized, or inside this one. `build` gets the menu's inner width, its
    /// inner height and whether its rows scroll.
    pub(crate) fn rebuild_open_titlebar_menu(
        &mut self,
        content_height: f32,
        keep_above_window_bottom: bool,
        build: impl FnOnce(&Self, PopupMenu, f32, f32, bool) -> PopupMenu,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let capped = px(content_height.min(TITLEBAR_POPUP_MENU_MAX_HEIGHT));
        let fit = |height: Pixels, top: Pixels, bottom_limit: Pixels| {
            if keep_above_window_bottom {
                height.min((bottom_limit - top).max(px(TITLEBAR_POPUP_MENU_ROW_HEIGHT)))
            } else {
                height
            }
        };
        let inner = |width: Pixels, height: Pixels| {
            (
                (width.as_f32() - TITLEBAR_POPUP_MENU_BORDER_CHROME).max(0.0),
                (height.as_f32() - TITLEBAR_POPUP_MENU_BORDER_CHROME).max(0.0),
                content_height > height.as_f32(),
            )
        };
        if let Some(popup) = self.titlebar_popup_in_window.as_ref() {
            let bounds = popup.bounds;
            let view = popup.view.clone();
            let bottom_limit = window.viewport_size().height - px(8.0);
            let height = fit(capped, bounds.top(), bottom_limit);
            let (width, max_height, scrollable) = inner(bounds.size.width, height);
            let menu = PopupMenu::build(window, cx, |menu, _, _| {
                build(self, menu, width, max_height, scrollable)
            });
            if let Some(popup) = self.titlebar_popup_in_window.as_mut() {
                popup.menu_focus = menu.focus_handle(cx);
                popup.bounds.size.height = height;
            }
            view.update(cx, |view, cx| view.replace_menu(menu, window, cx));
            cx.notify();
            return;
        }
        let Some(popup) = self.titlebar_popup_window else {
            return;
        };
        let bottom_limit = window.bounds().bottom() - px(8.0);
        let _ = popup.update(cx, |popup, popup_window, cx| {
            let bounds = popup_window.bounds();
            let height = fit(capped, bounds.top(), bottom_limit);
            let (width, max_height, scrollable) = inner(bounds.size.width, height);
            let menu = PopupMenu::build(popup_window, cx, |menu, _, _| {
                build(self, menu, width, max_height, scrollable)
            });
            popup_window.resize(gpui::size(bounds.size.width, height));
            popup.replace_menu(menu, popup_window, cx);
        });
    }

    /// The dropdown drawn inside the window, over everything but toasts. A press outside it closes
    /// it, except on its trigger, whose own click closes it.
    pub(crate) fn render_in_window_titlebar_popup(
        &self,
        cx: &mut gpui::Context<Self>,
    ) -> Option<AnyElement> {
        let popup = self.titlebar_popup_in_window.as_ref()?;
        let bounds = popup.bounds;
        let trigger = self
            .titlebar_popup_menu
            .as_ref()
            .map(|state| state.trigger_bounds);
        let radius = px(POPUP_MENU_RADIUS);
        let fill = titlebar_popup_menu_background();
        // Over an art theme the blurred artwork under the menu's colour; else the solid colour, so
        // a thinner frosted fill never lets what is under it show through (helpers/floating_glass.rs).
        let backdrop = crate::app::helpers::floating_glass_backdrop(
            gpui::Corners::all(radius),
            fill,
            chrome_uses_light_appearance(),
        );
        Some(
            deferred(
                div()
                    .id("ghostex-titlebar-popup-in-window")
                    .absolute()
                    .left(bounds.left())
                    .top(bounds.top())
                    .w(bounds.size.width)
                    .h(bounds.size.height)
                    .occlude()
                    .rounded(radius)
                    .when(backdrop.is_none(), |piece| piece.bg(fill))
                    .children(backdrop)
                    .child(crate::app::element::page_cover())
                    .child(div().absolute().inset_0().child(popup.view.clone()))
                    .on_mouse_down_out(cx.listener(
                        move |app, event: &MouseDownEvent, window, cx| {
                            if trigger.is_some_and(|trigger| trigger.contains(&event.position)) {
                                return;
                            }
                            app.close_gpui_titlebar_popup(None, window, cx);
                        },
                    )),
            )
            .with_priority(25)
            .into_any_element(),
        )
    }
}
