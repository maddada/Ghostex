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

/// A click on a link that leaves Ghostex: a Slack link goes to the Slack app when it can
/// (slack_links.rs), any other opens as [`open_link_in_browser`] says.
pub(crate) fn open_link(url: &str, computer: Option<String>, cx: &mut App) {
    if !crate::app::slack_links::open_clicked(url, None, cx) {
        open_link_in_browser(url, computer, cx);
    }
}

/// Opens a link outside Ghostex, in the browser. `computer` is the other computer (its machine id)
/// whose project or session it was written on: its own localhost is not this one's
/// (open_link_outside.rs).
fn open_link_in_browser(url: &str, computer: Option<String>, cx: &mut App) {
    let Some(computer) = computer_of_localhost(url, computer) else {
        open_link_in_default_browser(url);
        return;
    };
    let url = url.to_string();
    with_app(cx, move |app, cx| {
        app.open_link_outside(&url, Some(&computer), cx)
    });
}

/// Another computer's localhost is copied as this computer's browser reaches it
/// (helpers/remote/outside_address.rs).
fn copy_link_address(url: &str, computer: Option<String>, cx: &mut App) {
    let url = url.to_string();
    let Some(computer) = computer_of_localhost(&url, computer) else {
        cx.write_to_clipboard(ClipboardItem::new_string(url));
        return;
    };
    with_app(cx, move |app, cx| {
        app.copy_page_address(url, Some(&computer), cx)
    });
}

/// The other computer `url` names with its localhost.
fn computer_of_localhost(url: &str, computer: Option<String>) -> Option<String> {
    computer
        .filter(|_| crate::app::helpers::remote::browser_sites::gpui_remote_link_is_loopback(url))
}

fn with_app(
    cx: &mut App,
    then: impl FnOnce(&mut crate::GhostexGpuiApp, &mut gpui::Context<crate::GhostexGpuiApp>) + 'static,
) {
    // Deferred: a click handled inside the app's own update must not update the app there.
    cx.defer(move |cx| {
        let app = crate::app::workspace_windows::active_workspace_window(cx)
            .and_then(|(_, app)| app.upgrade());
        if let Some(app) = app {
            app.update(cx, then);
        }
    });
}

/// `menu` with the link's rows added: Open in Slack for a Slack link the app can take, Open link in
/// default browser and Copy link address. A link that is not web or email adds nothing. `computer`
/// as in [`open_link_in_browser`].
pub(crate) fn with_link_rows(
    menu: GpuiContextMenu,
    url: &str,
    computer: Option<String>,
) -> GpuiContextMenu {
    let url = url.trim().to_string();
    if !link_opens_in_default_browser(&url) {
        return menu;
    }
    let menu = if crate::app::slack_links::offers(&url) {
        let (open, computer) = (url.clone(), computer.clone());
        let label = crate::app::slack_links::open_in_slack_row();
        menu.menu_with_callback(label, false, move |_, cx| {
            crate::app::slack_links::ask_again(&open);
            open_link(&open, computer.clone(), cx);
        })
    } else {
        menu
    };
    let (open, on) = (url.clone(), computer.clone());
    menu.menu_with_callback(OPEN_LINK_IN_DEFAULT_BROWSER, false, move |_, cx| {
        open_link_in_browser(&open, on.clone(), cx);
    })
    .menu_with_callback(COPY_LINK_ADDRESS, false, move |_, cx| {
        copy_link_address(&url, computer.clone(), cx);
    })
}

/// Opens the link menu at `position`; returns whether it opened (a link that is not web or email
/// has none). `computer` as in [`open_link`].
pub(crate) fn show_link_menu(
    url: &str,
    computer: Option<String>,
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
            with_link_rows(GpuiContextMenu::new(), &url, computer)
                .show_for_app(app, position, window, cx);
        });
    });
    true
}

/// The right press of a link in gpui-component's text (`TextView::on_link_secondary_click`).
/// `computer` as in [`open_link`].
pub(crate) fn text_view_link_menu(
    computer: Option<String>,
) -> impl Fn(&str, Modifiers, &mut Window, &mut App) + Send + Sync + 'static {
    move |url, _, window, cx| {
        let position = window.mouse_position();
        show_link_menu(url, computer.clone(), position, window, cx);
    }
}

/// `.link_menu(url)`: a right press on the element opens the link menu for `url` (nothing for a
/// link that is not web or email, or no link).
pub(crate) trait LinkMenuExt: gpui::InteractiveElement + Sized {
    fn link_menu(self, url: Option<String>) -> Self {
        self.link_menu_on(url, None)
    }

    /// [`Self::link_menu`] for a link of another computer, as in [`open_link`].
    fn link_menu_on(self, url: Option<String>, computer: Option<String>) -> Self {
        let Some(url) = url.filter(|url| link_opens_in_default_browser(url)) else {
            return self;
        };
        self.on_mouse_down(
            gpui::MouseButton::Right,
            move |event: &gpui::MouseDownEvent, window, cx| {
                if show_link_menu(&url, computer.clone(), event.position, window, cx) {
                    cx.stop_propagation();
                }
            },
        )
    }
}

impl<E: gpui::InteractiveElement> LinkMenuExt for E {}
