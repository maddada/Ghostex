//! Dropdowns drawn inside the main window instead of in a pop-up window of their own: the
//! header's menus (Start, ⋯, Commit, Open, Help, Updates, Extensions), the Browser's ⋯ and page
//! size menus, every context menu opened through `GpuiContextMenu` (app/context_menu.rs), and the
//! popover panels (Notifications, Resources, Jobs, Share, Remote Sites, an account's usage and a
//! session's Links list).
//!
//! CDXC:ContextMenus 2026-12-17 DECISION:
//! User, on the "Windowless web views on by default?" page (Q1774, "inside-when-windowless"): "if windowless is working well then we can stop showing context menu and other stuff in separate window like we do now to avoid the cef content appearing above them"; then (Q1819, "merge-and-panels") the popover panels too. With Windowless web views on (cef/windowless_pages.rs), and always in Ghostex Flow, every page draws in GPUI's paint order, so a dropdown drawn in the window shows over pages like over anything else; with it off, dropdowns keep their windows, which stay above the pages' native views. The same `GpuiTitlebarPopupWindow` view draws either way, so every row's action reaches the same handlers. A panel that measures itself (Jobs, Share, usage, Links) sets its place here instead of resizing a window: resizing would resize the main window.
//! SEE-ALSO: titlebar/popup_lifecycle.rs (where a dropdown opens and closes), window/titlebar_panels.rs (the view), window/popup_frame.rs (`fit_popup_window_to_content`), render/root.rs (where it draws).

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnimationExt as _, AnyElement, Bounds, Entity, FocusHandle, InteractiveElement as _,
    IntoElement as _, MouseDownEvent, ParentElement as _, Pixels, Size, Styled as _, Window,
    deferred, div, px,
};

use crate::app::consts::*;
use crate::app::core::*;
use crate::app::helpers::chrome_palette::*;
use crate::app::helpers::titlebar::chrome_colors::*;
use crate::app::window::titlebar_panels::*;
use crate::prelude::*;

/// Deferred draw priority for in-window titlebar popups (above toasts at 24, below main hub card at 30).
pub(crate) const IN_WINDOW_POPUP_PRIORITY: usize = 25;

/// Deferred draw priority for dropdown menus opened inside an in-window titlebar popup (e.g.
/// the usage popover's Computers dropdown), so they paint above the popup's own deferred layer.
pub(crate) const IN_WINDOW_POPUP_MENU_PRIORITY: usize = IN_WINDOW_POPUP_PRIORITY + 1;

/// A dropdown drawn inside the main window (`GhostexGpuiApp::titlebar_popup_in_window`).
pub(crate) struct InWindowTitlebarPopup {
    view: Entity<GpuiTitlebarPopupWindow>,
    kind: GpuiTitlebarPopupKind,
    /// Where it draws, in the window's coordinates.
    pub(crate) bounds: Bounds<Pixels>,
    /// The dropdown's own focus, which holds the keyboard while it is open.
    focus: FocusHandle,
    /// What had the keyboard before the dropdown took it, given back when it closes.
    previous_focus: Option<FocusHandle>,
    /// False while a panel that measures itself has not shown yet: nothing of it draws.
    revealed: bool,
}

impl InWindowTitlebarPopup {
    /// Gives the keyboard back to what had it before, unless the press that closed the dropdown
    /// moved it somewhere else (a text field, a page).
    fn release_focus(self, window: &mut Window, cx: &mut gpui::App) {
        let dropdown_has_it =
            self.focus.contains_focused(window, cx) || window.focused(cx).is_none();
        if dropdown_has_it && let Some(previous) = self.previous_focus {
            previous.focus(window, cx);
        }
    }
}

/// Whether dropdowns draw inside the main window: only with Windowless web views on, where pages
/// draw under them (CDXC:ContextMenus 2026-12-17 above).
pub(crate) fn titlebar_menus_draw_in_window() -> bool {
    crate::cef::windowless_pages()
}

/// Unified in-window overlay coordinate registry (`W748 P4` safe slice).
/// Tracks the active in-window overlay bounds per GPUI window without re-entering `GhostexGpuiApp`
/// during render, serving as the single authority for `in_window_place`, `drawn_in_main_window`,
/// and `titlebar_popup_viewport_height`.
#[derive(Default)]
struct OverlayLayerCoordinator {
    active_places: std::collections::HashMap<gpui::WindowId, Size<Pixels>>,
}

impl OverlayLayerCoordinator {
    fn set_place(&mut self, id: gpui::WindowId, size: Option<Size<Pixels>>) {
        match size {
            Some(size) => {
                self.active_places.insert(id, size);
            }
            None => {
                self.active_places.remove(&id);
            }
        }
    }

    fn clear_place(&mut self, id: gpui::WindowId) {
        self.active_places.remove(&id);
    }

    fn place_for(&self, id: gpui::WindowId) -> Option<Size<Pixels>> {
        self.active_places.get(&id).copied()
    }

    fn is_drawn_in_main_window(&self, id: gpui::WindowId) -> bool {
        self.active_places.contains_key(&id)
    }
}

thread_local! {
    /// Per-window in-window overlay registry, updated as each window's root draws
    /// (`render_in_window_titlebar_popup`) and cleared immediately on close/drop.
    ///
    /// CDXC:ContextMenus 2026-12-17 WHY: A panel asks where it draws while it draws, and a panel
    /// opening in a window of its own first draws while the app is still opening it ("cannot
    /// update GhostexGpuiApp while it is already being updated", CDXC:SessionLinks 2026-11-11 in
    /// native_sidebar/links_list.rs), so it cannot read the app to find out.
    static OVERLAY_COORDINATOR: std::cell::RefCell<OverlayLayerCoordinator> = Default::default();
}

/// The size of the dropdown drawn inside `window`, when a dropdown's content is drawing there
/// rather than in a window of its own. A panel then never resizes or removes `window`: it is the
/// main window.
pub(crate) fn in_window_place(window: &Window) -> Option<Size<Pixels>> {
    let id = gpui::Window::window_handle(window).window_id();
    OVERLAY_COORDINATOR.with(|coord| coord.borrow().place_for(id))
}

/// Whether a dropdown's content is drawing inside the main window (`in_window_place`).
pub(crate) fn drawn_in_main_window(window: &Window) -> bool {
    let id = gpui::Window::window_handle(window).window_id();
    OVERLAY_COORDINATOR.with(|coord| coord.borrow().is_drawn_in_main_window(id))
}

/// The height a dropdown's content draws in: its own window's, or its place's inside the main
/// window. Evaluates the fallback viewport size outside the thread-local borrow.
pub(crate) fn titlebar_popup_viewport_height(window: &Window) -> Pixels {
    in_window_place(window).map_or_else(|| window.viewport_size().height, |size| size.height)
}

impl GhostexGpuiApp {
    /// Opens `content` as a dropdown drawn inside `window` at `popup_bounds` (screen coordinates,
    /// as its own window would take them). False when it opens a window instead: a dropdown of
    /// another window, one a dialog would hide, or windowed pages it can't be drawn over.
    pub(crate) fn open_titlebar_popup_in_window(
        &mut self,
        kind: GpuiTitlebarPopupKind,
        content: &GpuiTitlebarPopupContent,
        popup_bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let main_window = gpui::Window::window_handle(window);
        if !(titlebar_menus_draw_in_window() || self.islands_on())
            || self.main_window_handle != Some(main_window)
            || self.dialog_covers_dropdown(kind, popup_bounds, window, cx)
        {
            return false;
        }
        let previous_focus = window.focused(cx);
        // Focuses a menu or the usage panel in this window, so its keys and rows' actions start
        // there.
        let view = GpuiTitlebarPopupWindow::new(
            cx.entity().downgrade(),
            main_window,
            kind,
            content.clone(),
            self.titlebar_menu_picks(kind),
            window,
            cx,
        );
        let focus = view.read(cx).focus_handle();
        // Other panels take the keyboard on their root, so Escape closes them and typing does not
        // reach the terminal or chat under them.
        if !matches!(
            content,
            GpuiTitlebarPopupContent::Menu(_) | GpuiTitlebarPopupContent::AccountUsage(_)
        ) {
            focus.focus(window, cx);
        }
        let origin = window.bounds().origin;
        self.titlebar_popup_in_window = Some(InWindowTitlebarPopup {
            view,
            kind,
            bounds: Bounds::new(popup_bounds.origin - origin, popup_bounds.size),
            focus,
            previous_focus,
            // The Links list fits itself too, from its first draw (`fit_session_links_popup`); in
            // its own window it shows at once and moves, here it shows once placed.
            revealed: !kind.fits_itself_before_showing()
                && kind != GpuiTitlebarPopupKind::SessionLinks,
        });
        true
    }

    /// Whether an open dialog lies over a `kind` dropdown at `popup_bounds` (in `window`'s screen coordinates).
    ///
    /// CDXC:ContextMenus 2026-12-17 WHY: Dialogs are still windows of their own above the main window, which stays clickable beside them, so a dropdown drawn inside it opened under the dialog: with Add Project or How Ghostex works open, the bell seemed to do nothing. Such a dropdown opens in its own window, which stacks above the dialog, as it does with Windowless web views off. Goes away once the dialogs draw inside the window too.
    fn dialog_covers_dropdown(
        &self,
        kind: GpuiTitlebarPopupKind,
        popup_bounds: Bounds<Pixels>,
        window: &Window,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        use crate::app::window::visual_page_modal::frame::shared_frame;
        // One drawn in this window covers all of it.
        if self.in_window_modal.is_some() {
            return true;
        }
        let main = shared_frame(window);
        let mut place = Bounds::new(
            popup_bounds.origin - window.bounds().origin + main.origin,
            popup_bounds.size,
        );
        // A panel that measures itself grows up or down from here as its content changes, so a
        // dialog anywhere above or below it counts.
        if kind.fits_itself_before_showing() || kind == GpuiTitlebarPopupKind::SessionLinks {
            place.origin.y = main.origin.y;
            place.size.height = main.size.height;
        }
        let mut dialogs = crate::app::window::popup_frame::dialog_windows(cx);
        // An extension's modal opens without being attached to the main window.
        dialogs.extend(self.app_modal_window.map(gpui::AnyWindowHandle::from));
        dialogs.into_iter().any(|dialog| {
            !self
                .hidden_visual_pages
                .iter()
                .any(|page| page.is_window(dialog))
                && dialog
                    .update(cx, |_, dialog, _| shared_frame(dialog).intersects(&place))
                    .unwrap_or(false)
        })
    }

    /// The dropdown drawn inside the window now, to update what it shows.
    pub(crate) fn in_window_popup_view(&self) -> Option<Entity<GpuiTitlebarPopupWindow>> {
        self.titlebar_popup_in_window
            .as_ref()
            .map(|popup| popup.view.clone())
    }

    /// Whether the dropdown drawn inside the window is the one a close names: the view `view`, or
    /// any `kind` dropdown when the close names no view (a panel closing itself).
    pub(crate) fn in_window_popup_is(
        &self,
        view: Option<gpui::EntityId>,
        kind: GpuiTitlebarPopupKind,
    ) -> bool {
        self.titlebar_popup_in_window
            .as_ref()
            .is_some_and(|popup| match view {
                Some(view) => popup.view.entity_id() == view,
                None => popup.kind == kind,
            })
    }

    /// Whether a dropdown drawn inside the window has the keyboard: its keys are its own, so the
    /// root's terminal text fallback leaves them alone (render/root.rs).
    pub(crate) fn in_window_popup_has_keyboard(&self, window: &Window, cx: &gpui::App) -> bool {
        self.titlebar_popup_in_window
            .as_ref()
            .is_some_and(|popup| popup.focus.contains_focused(window, cx))
    }

    /// Whether `position` (window coordinates) is on the dropdown drawn inside the window.
    pub(crate) fn in_window_popup_contains(&self, position: gpui::Point<Pixels>) -> bool {
        self.titlebar_popup_in_window
            .as_ref()
            .is_some_and(|popup| popup.bounds.contains(&position))
    }

    /// Forgets the dropdown drawn inside the window and gives the keyboard back.
    pub(crate) fn close_titlebar_popup_in_window(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if let Some(popup) = self.titlebar_popup_in_window.take() {
            let id = gpui::Window::window_handle(window).window_id();
            OVERLAY_COORDINATOR.with(|coord| coord.borrow_mut().clear_place(id));
            popup.release_focus(window, cx);
            cx.notify();
        }
    }

    /// `close_titlebar_popup_in_window` from where the main window is not at hand: the keyboard
    /// goes back once the current update has ended.
    pub(crate) fn drop_titlebar_popup_in_window(&mut self, cx: &mut gpui::Context<Self>) {
        let Some(popup) = self.titlebar_popup_in_window.take() else {
            return;
        };
        if let Some(main_window) = self.main_window_handle {
            let id = main_window.window_id();
            OVERLAY_COORDINATOR.with(|coord| coord.borrow_mut().clear_place(id));
            cx.defer(move |cx| {
                let _ = main_window.update(cx, |_, window, cx| popup.release_focus(window, cx));
            });
        }
        cx.notify();
    }

    /// Shows a `kind` panel drawn inside the window once it has measured itself. False when it is
    /// not drawn here.
    pub(crate) fn reveal_titlebar_popup_in_window(
        &mut self,
        kind: GpuiTitlebarPopupKind,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let Some(popup) = self
            .titlebar_popup_in_window
            .as_mut()
            .filter(|popup| popup.kind == kind)
        else {
            return false;
        };
        if !popup.revealed {
            popup.revealed = true;
            cx.notify();
        }
        true
    }

    /// Moves a `kind` panel drawn inside the window to `frame` (window coordinates), as its own
    /// window would move. False when it is not drawn here.
    pub(crate) fn place_titlebar_popup_in_window(
        &mut self,
        kind: GpuiTitlebarPopupKind,
        frame: Bounds<Pixels>,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let Some(popup) = self
            .titlebar_popup_in_window
            .as_mut()
            .filter(|popup| popup.kind == kind)
        else {
            return false;
        };
        if popup.bounds != frame {
            popup.bounds = frame;
            cx.notify();
        }
        true
    }

    /// Gives the panel drawn inside the window `height`, keeping its top, as `Window::resize`
    /// does for one in its own window.
    pub(crate) fn set_titlebar_popup_in_window_height(
        &mut self,
        height: f32,
        cx: &mut gpui::Context<Self>,
    ) {
        if let Some(popup) = self.titlebar_popup_in_window.as_mut()
            && (popup.bounds.size.height.as_f32() - height).abs() > 0.5
        {
            popup.bounds.size.height = px(height);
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
        let picks = self
            .titlebar_popup_menu
            .as_ref()
            .map(|state| self.titlebar_menu_picks(state.kind))
            .unwrap_or_default();
        let most = match self.titlebar_popup_menu.as_ref().map(|state| state.kind) {
            Some(GpuiTitlebarPopupKind::Git) => TITLEBAR_POPUP_GIT_MENU_MAX_HEIGHT,
            _ => TITLEBAR_POPUP_MENU_MAX_HEIGHT,
        };
        let capped = px(content_height.min(most));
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
                popup.bounds.size.height = height;
            }
            view.update(cx, |view, cx| view.replace_menu(menu, picks, window, cx));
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
            popup.replace_menu(menu, picks, popup_window, cx);
        });
    }

    /// The dropdown drawn inside the window, over everything but toasts. A press outside it closes
    /// it, except on its trigger, whose own click closes it. A panel fades in as it opens, once it
    /// has measured itself when it does (CDXC:AppModal 2026-11-13 in popup_frame.rs).
    pub(crate) fn render_in_window_titlebar_popup(
        &self,
        window: &Window,
        cx: &mut gpui::Context<Self>,
    ) -> Option<AnyElement> {
        let id = gpui::Window::window_handle(window).window_id();
        let place = self
            .titlebar_popup_in_window
            .as_ref()
            .map(|popup| popup.bounds.size);
        OVERLAY_COORDINATOR.with(|coord| coord.borrow_mut().set_place(id, place));
        let popup = self.titlebar_popup_in_window.as_ref()?;
        let bounds = popup.bounds;
        let trigger = self
            .titlebar_popup_menu
            .as_ref()
            .map(|state| state.trigger_bounds);
        let radius = px(POPUP_MENU_RADIUS);
        let fill = titlebar_popup_menu_background();
        // Over an art theme the blurred artwork under the dropdown's colour; else the solid
        // colour, so a thinner frosted fill never lets what is under it show through
        // (helpers/floating_glass.rs). A panel still measuring itself shows none of it.
        let backdrop = popup.revealed.then(|| {
            crate::app::helpers::floating_glass_backdrop(
                gpui::Corners::all(radius),
                fill,
                chrome_uses_light_appearance(),
            )
        });
        let piece = div()
            .id("ghostex-titlebar-popup-in-window")
            .absolute()
            .left(bounds.left())
            .top(bounds.top())
            .w(bounds.size.width)
            .h(bounds.size.height)
            .occlude()
            // A held panel draws nothing until it has measured itself.
            .when(!popup.revealed, |piece| piece.opacity(0.0))
            .rounded(radius)
            .when(
                popup.revealed && backdrop.as_ref().is_some_and(Option::is_none),
                |piece| piece.bg(fill),
            )
            .children(backdrop.flatten())
            .child(crate::app::element::page_cover())
            .child(div().absolute().inset_0().child(popup.view.clone()))
            .on_mouse_down_out(cx.listener(move |app, event: &MouseDownEvent, window, cx| {
                if trigger.is_some_and(|trigger| trigger.contains(&event.position)) {
                    return;
                }
                app.close_gpui_titlebar_popup(None, window, cx);
            }));
        let fade = (popup.kind.is_panel() && popup.revealed)
            .then(|| crate::app::window::popup_frame::popup_open_animation(cx.reduce_motion()))
            .flatten();
        let piece = match fade {
            Some(animation) => piece
                .with_animation(
                    // Per view, so a panel opened in another's place fades in too.
                    gpui::ElementId::NamedInteger(
                        "in-window-panel-fade".into(),
                        popup.view.entity_id().as_u64(),
                    ),
                    animation,
                    |piece, delta| piece.opacity(delta),
                )
                .into_any_element(),
            None => piece.into_any_element(),
        };
        Some(
            deferred(piece)
                .with_priority(IN_WINDOW_POPUP_PRIORITY)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlay_coordinator_tracks_and_clears_in_window_places() {
        let mut coord = OverlayLayerCoordinator::default();
        let window_id = gpui::WindowId::from(42u64);
        assert!(!coord.is_drawn_in_main_window(window_id));
        assert_eq!(coord.place_for(window_id), None);

        let overlay_size = gpui::size(px(320.0), px(240.0));
        coord.set_place(window_id, Some(overlay_size));
        assert!(coord.is_drawn_in_main_window(window_id));
        assert_eq!(coord.place_for(window_id), Some(overlay_size));

        coord.clear_place(window_id);
        assert!(!coord.is_drawn_in_main_window(window_id));
        assert_eq!(coord.place_for(window_id), None);
    }
}
