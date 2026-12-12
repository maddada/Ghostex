//! The right-click menu of a link: Open link in default browser and Copy link address.
//!
//! CDXC:ContextMenus 2026-12-12 DECISION:
//! User: "make sure we have ability to open externally everywhere for all links with the right click this is important" (after a Discord request for "the open in external browser option" in a Live page's link menu). Every link the user can right-click offers "Open link in default browser" for http(s) and mailto links: web pages (cef/shell/browser_handlers.rs), the terminal, Markdown in Files, the bot feed, Settings, the sidebar, Issues and the board. They all build those rows here, with the shared context menu, so the label and the opener stay one. The chat transcript's links keep the core's own menu, which already has Open in External Browser (gx-chat-core composer/reference_menu.rs).

use gpui::{App, ClipboardItem, Modifiers, Pixels, Point, Window};

use crate::app::context_menu::GpuiContextMenu;

pub(crate) const OPEN_LINK_IN_DEFAULT_BROWSER: &str = "Open link in default browser";
pub(crate) const COPY_LINK_ADDRESS: &str = "Copy link address";

/// Whether `url` is a link the system's browser or mail app opens (http, https or mailto).
pub(crate) fn link_opens_in_default_browser(url: &str) -> bool {
    crate::app::helpers::gpui_link_is_web_or_email(url.trim())
}

/// Hands a web or email link to the system's default browser or mail app.
pub(crate) fn open_link_in_default_browser(url: &str) -> bool {
    let url = url.trim();
    if crate::app::helpers::gpui_terminal_link_is_web_url(url) {
        return crate::app::helpers::gpui_open_external_http_url(url).is_ok();
    }
    link_opens_in_default_browser(url)
        && crate::app::helpers::gpui_spawn_os_open(std::ffi::OsStr::new(url)).is_ok()
}

/// `menu` with the link's rows added: Open link in default browser and Copy link address. A link
/// that is not web or email adds nothing.
pub(crate) fn with_link_rows(menu: GpuiContextMenu, url: &str) -> GpuiContextMenu {
    let url = url.trim().to_string();
    if !link_opens_in_default_browser(&url) {
        return menu;
    }
    let open = url.clone();
    menu.menu_with_callback(OPEN_LINK_IN_DEFAULT_BROWSER, false, move |_, _| {
        open_link_in_default_browser(&open);
    })
    .menu_with_callback(COPY_LINK_ADDRESS, false, move |_, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string(url.clone()));
    })
}

/// Opens the link menu at `position`; returns whether it opened (a link that is not web or email
/// has none).
pub(crate) fn show_link_menu(
    url: &str,
    position: Point<Pixels>,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    if !link_opens_in_default_browser(url) {
        return false;
    }
    // A view drawn in a window of its own (Settings, a popped-out tab) reaches the app the menu
    // draws through, as the modal kit's path links do (path_links.rs). Deferred: a right press
    // handled inside the app's own update (Files' editor events) must not read the app there.
    let url = url.to_string();
    let source = window.window_handle();
    cx.defer(move |cx| {
        let Some(app) = crate::app::workspace_windows::active_workspace_window(cx)
            .and_then(|(_, app)| app.upgrade())
        else {
            return;
        };
        let _ = source.update(cx, |_, window, cx| {
            with_link_rows(GpuiContextMenu::new(), &url).show_for_app(app, position, window, cx);
        });
    });
    true
}

/// The right press of a link in gpui-component's text (`TextView::on_link_secondary_click`).
pub(crate) fn text_view_link_menu()
-> impl Fn(&str, Modifiers, &mut Window, &mut App) + Send + Sync + 'static {
    |url, _, window, cx| {
        let position = window.mouse_position();
        show_link_menu(url, position, window, cx);
    }
}

/// `.link_menu(url)`: a right press on the element opens the link menu for `url` (nothing for a
/// link that is not web or email, or no link).
pub(crate) trait LinkMenuExt: gpui::InteractiveElement + Sized {
    fn link_menu(self, url: Option<String>) -> Self {
        let Some(url) = url.filter(|url| link_opens_in_default_browser(url)) else {
            return self;
        };
        self.on_mouse_down(
            gpui::MouseButton::Right,
            move |event: &gpui::MouseDownEvent, window, cx| {
                if show_link_menu(&url, event.position, window, cx) {
                    cx.stop_propagation();
                }
            },
        )
    }
}

impl<E: gpui::InteractiveElement> LinkMenuExt for E {}
