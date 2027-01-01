//! The frosted child windows the app's menus and tooltips draw in while the main window is glass.
//!
//! CDXC:Theming 2026-11-29 DECISION:
//! On the floating-windows survey (2026-11-29) the user picked "blurred art" (Q228), "picture" (Q229) and "inside" (Q230), after: "in terms of transparency im fine if we jus show the art blurred in the bg of those modals/tooltips instead of showing them as separte windows". The sidebar's menus, every tooltip, the usage strip, modal dropdowns, Quick Access pickers and the other pieces that moved here only to blur what is behind them draw inside their window again, over the theme's blurred artwork (helpers/floating_glass.rs, `frosted_hosting_active`). These host windows stay only for what floats above a web page or past a small window's edge (the page window's ⋯ menu, a text field's menu, the tooltips of windows that always hand theirs over). Supersedes the 2026-09-25 decision that put every menu and tooltip in a blurred window of its own under glass.
//!
//! CDXC:Theming 2026-09-25 WHY:
//! Only one menu and one tooltip are ever up, so each kind keeps one window and hides it between uses rather than opening a new one each time (a GPUI window pays for a new Metal surface; tooltips come and go on every hover). A window's blur is limited to the rounded frames its content reports (`Window::report_frosted_region`), so a menu with a submenu, or a tooltip bubble with its margins, blurs only its panels. A window that is replaced is closed first, and nothing here holds its owner alive, so a leftover can never outlive what it showed (the lesson of the stacked scroll pills).

use std::{cell::RefCell, rc::Rc};

use gpui::{
    AnyElement, AnyWindowHandle, App, AppContext as _, Bounds, Context, EntityId, IntoElement,
    ParentElement as _, Pixels, Render, Styled as _, Subscription, Window, WindowBounds,
    WindowHandle, WindowOptions, div,
};

use crate::app::helpers::window_glass_active;

/// What a frosted host window shows, rendered in that window.
pub(crate) type FrostedContent = Rc<dyn Fn(&mut Window, &mut App) -> AnyElement>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FrostedHostKind {
    Tooltip,
    /// One panel of the sidebar's menu: the menu itself at 0, each submenu stacked above it.
    SidebarMenu(u8),
    /// The Docs toolbar over selected text (`native_docs/notes_windows.rs`).
    DocsSelectionToolbar,
    /// A Quick Access filter's picker (`window/quick_access/chrome.rs`), drawn over the Quick
    /// Access window rather than the main one.
    QuickAccessPicker,
    /// A Quick Access row's actions menu or its Actions panel (`window/quick_access/actions_menu.rs`).
    QuickAccessActions,
    /// The sidebar's account usage strip while it peeks over the list unpinned
    /// (`native_sidebar/usage.rs`).
    SidebarUsage,
    /// A native app modal's open dropdown (`window/modal_popover_host.rs`), drawn over the modal's
    /// window rather than the main one.
    ModalPopover,
    /// The terminal bar's ⋯ menu (`render/terminal_agent_action_bar/flyout_host.rs`).
    TerminalBarMenu,
    /// The terminal bar ⋯ menu's Switch Account or Skills flyout
    /// (`render/terminal_agent_action_bar/flyout_host.rs`).
    TerminalBarFlyout,
    /// A coordinator board card's menu (`native_chat/coordinator_board/`), the sidebar menu's
    /// look, over the window its board is in.
    BoardCardMenu,
    /// The floating Ghostex page window's ⋯ menu (`window/visual_page_modal/more_menu.rs`), the
    /// sidebar menu's look, over the page window, whose page is a native view nothing in the
    /// window can draw over.
    PageWindowMenu,
    /// That menu's Snooze lengths, beside it.
    PageWindowSubmenu,
    /// A text field's right-click menu (`window/text_field_menu.rs`), the sidebar menu's look,
    /// over whichever window the field is in.
    TextFieldMenu,
}

/// How many stacked sidebar menu panels get a window of their own; deeper ones share none.
pub(crate) const SIDEBAR_MENU_HOST_LEVELS: u8 = 4;

/// The corner radius of a sidebar menu panel's window (the panel's own corner at 100% zoom, the
/// UI scale's panel corner).
pub(crate) const SIDEBAR_MENU_HOST_RADIUS: f32 =
    crate::app::window::native_modal_kit::UI_RADIUS_PANEL;

/// The corner radius of the page window's ⋯ menu and its Snooze lengths, which their windows'
/// blur takes too: `MENU_RADIUS` in `visual_page_modal/more_menu_panel.rs`, which the GPUI web
/// build does not compile.
const PAGE_WINDOW_MENU_HOST_RADIUS: f32 = crate::app::window::native_modal_kit::UI_RADIUS_PANEL;

/// Whether a sidebar menu panel drawn alone in its host window takes that window's whole height
/// rather than its own, so nothing of the window shows below it.
///
/// CDXC:ContextMenus 2026-10-31 WHY:
/// User, on Windows with transparency on: "when i show the context menu in the sidebar on windows and transparency is enabled i see a weird thick border from the bottom". The host window came out taller than the panel it shows (about 7px in the user's screenshot), and the panel drew at its own height, top-aligned, so the window's bare blur showed as a band below its bottom border. Every step that sizes the window (the measured height, `move_host`, GPUI's `WM_SIZE`) is exact on paper, so the panel fills its window instead and no window height can leave a band. The sidebar menu is the one host whose frame is worked out from its rows rather than taken from something already laid out (the terminal bar's ⋯ menu, Quick Access's pickers, the usage strip), and tooltips clip their blur to the bubble. macOS sizes the window to the panel and keeps drawing it at its own height.
pub(crate) fn hosted_menu_fills_window() -> bool {
    cfg!(all(target_os = "windows", not(ghostex_web)))
}

/// The corner radius of the sidebar's peeking usage strip, which its window's blur takes too.
pub(crate) const SIDEBAR_USAGE_HOST_RADIUS: f32 =
    crate::app::window::native_modal_kit::UI_RADIUS_PANEL;

/// The corner radius of the terminal bar's ⋯ menu and its flyouts, which their windows' blur
/// takes too.
pub(crate) const TERMINAL_BAR_FLYOUT_HOST_RADIUS: f32 = 10.0;

/// The corner radius of the Docs selection toolbar, which its window's blur takes too.
pub(crate) const DOCS_SELECTION_TOOLBAR_RADIUS: f32 =
    crate::app::window::native_modal_kit::UI_RADIUS_PANEL;

/// Whether menus and tooltips drawn inside the main window move into frosted host windows now:
/// never. They draw inside their window on every platform, over the theme's blurred artwork when
/// one shows (helpers/floating_glass.rs). The host windows stay for what still floats above a web
/// page or outside a small window: the page window's ⋯ menu, a text field's menu and the tooltips
/// of windows that hand theirs over always ([`host_window_tooltips_always`]).
///
/// CDXC:Theming 2026-11-29 DECISION:
/// User picked "blurred art" on the floating-windows survey (Q228, with Q229 "picture" and Q230 "inside"): the sidebar's menus and usage strip, tooltips, modal dropdowns, Quick Access pickers and the other pieces that were windows only to blur what is behind them draw inside their window, over the theme's blurred artwork. Supersedes the 2026-09-27 rule that ran these frosted host windows on Windows and macOS under glass, and the 2026-09-25 decision at the top of this file for these pieces.
pub(crate) fn frosted_hosting_active() -> bool {
    false
}

/// Whether the host windows that remain (the page window's ⋯ menu, a text field's menu, tooltips
/// of windows that always hand theirs over) are blurred glass now, so what they show takes the
/// thinned frosted fill: macOS and Windows under window glass, as before.
pub(crate) fn host_windows_blur() -> bool {
    cfg!(any(
        all(target_os = "macos", not(ghostex_web)),
        all(target_os = "windows", not(ghostex_web))
    )) && window_glass_active()
}

/// Whether a hidden host keeps its window, hidden, for its next use; elsewhere hiding closes it and
/// the next use opens a new one.
///
/// CDXC:PlatformSupport 2026-11-14 WHY:
/// The floating Ghostex page window's ⋯ menu could not be opened on Omarchy. Its page is a native browser view nothing in the window can draw over, so that menu always asks for a host window of its own (more_menu.rs), on every platform; the host only knew how to attach to a macOS view or a Windows HWND, so on Linux it opened nothing and the ⋯ press went nowhere. On Linux a host is an override-redirect pop-up owned by its window through `x11_parent` (clickable on Hyprland, placed where the app puts it, never focused) and moved against that window. X11 gives no way here to hide one and show it again where it was, so hiding closes it.
const HIDDEN_HOSTS_KEEP_THEIR_WINDOW: bool = cfg!(any(
    all(target_os = "macos", not(ghostex_web)),
    all(target_os = "windows", not(ghostex_web))
));

#[derive(Default)]
struct HostSlot {
    handle: Option<WindowHandle<FrostedHostView>>,
    /// The window the open host is attached to.
    parent: Option<AnyWindowHandle>,
    /// The frame on screen, in the parent's content coordinates, or `None` while hidden.
    shown: Option<Bounds<Pixels>>,
    /// Where the latest request wants it (`None` hides it).
    wanted: Option<(AnyWindowHandle, Bounds<Pixels>)>,
    content: Option<FrostedContent>,
    /// Identifies the content, so the same tooltip reported again changes nothing.
    content_key: Option<EntityId>,
    /// Content that must repaint when this entity notifies (a menu drawn from the app's state).
    observe: Option<gpui::Entity<crate::GhostexGpuiApp>>,
    busy: bool,
}

thread_local! {
    static TOOLTIP_HOST: RefCell<HostSlot> = RefCell::default();
    static DOCS_SELECTION_TOOLBAR_HOST: RefCell<HostSlot> = RefCell::default();
    static QUICK_ACCESS_PICKER_HOST: RefCell<HostSlot> = RefCell::default();
    static QUICK_ACCESS_ACTIONS_HOST: RefCell<HostSlot> = RefCell::default();
    static SIDEBAR_USAGE_HOST: RefCell<HostSlot> = RefCell::default();
    static MODAL_POPOVER_HOST: RefCell<HostSlot> = RefCell::default();
    static TERMINAL_BAR_MENU_HOST: RefCell<HostSlot> = RefCell::default();
    static TERMINAL_BAR_FLYOUT_HOST: RefCell<HostSlot> = RefCell::default();
    static BOARD_CARD_MENU_HOST: RefCell<HostSlot> = RefCell::default();
    static PAGE_WINDOW_MENU_HOST: RefCell<HostSlot> = RefCell::default();
    static PAGE_WINDOW_SUBMENU_HOST: RefCell<HostSlot> = RefCell::default();
    static TEXT_FIELD_MENU_HOST: RefCell<HostSlot> = RefCell::default();
    static SIDEBAR_MENU_HOSTS: RefCell<Vec<HostSlot>> = RefCell::default();
}

fn with_slot<R>(kind: FrostedHostKind, f: impl FnOnce(&mut HostSlot) -> R) -> R {
    match kind {
        FrostedHostKind::Tooltip => TOOLTIP_HOST.with(|slot| f(&mut slot.borrow_mut())),
        FrostedHostKind::DocsSelectionToolbar => {
            DOCS_SELECTION_TOOLBAR_HOST.with(|slot| f(&mut slot.borrow_mut()))
        }
        FrostedHostKind::QuickAccessPicker => {
            QUICK_ACCESS_PICKER_HOST.with(|slot| f(&mut slot.borrow_mut()))
        }
        FrostedHostKind::QuickAccessActions => {
            QUICK_ACCESS_ACTIONS_HOST.with(|slot| f(&mut slot.borrow_mut()))
        }
        FrostedHostKind::SidebarUsage => SIDEBAR_USAGE_HOST.with(|slot| f(&mut slot.borrow_mut())),
        FrostedHostKind::ModalPopover => MODAL_POPOVER_HOST.with(|slot| f(&mut slot.borrow_mut())),
        FrostedHostKind::TerminalBarMenu => {
            TERMINAL_BAR_MENU_HOST.with(|slot| f(&mut slot.borrow_mut()))
        }
        FrostedHostKind::TerminalBarFlyout => {
            TERMINAL_BAR_FLYOUT_HOST.with(|slot| f(&mut slot.borrow_mut()))
        }
        FrostedHostKind::BoardCardMenu => {
            BOARD_CARD_MENU_HOST.with(|slot| f(&mut slot.borrow_mut()))
        }
        FrostedHostKind::PageWindowMenu => {
            PAGE_WINDOW_MENU_HOST.with(|slot| f(&mut slot.borrow_mut()))
        }
        FrostedHostKind::PageWindowSubmenu => {
            PAGE_WINDOW_SUBMENU_HOST.with(|slot| f(&mut slot.borrow_mut()))
        }
        FrostedHostKind::TextFieldMenu => {
            TEXT_FIELD_MENU_HOST.with(|slot| f(&mut slot.borrow_mut()))
        }
        FrostedHostKind::SidebarMenu(level) => SIDEBAR_MENU_HOSTS.with(|slots| {
            let mut slots = slots.borrow_mut();
            let level = usize::from(level);
            if slots.len() <= level {
                slots.resize_with(level + 1, HostSlot::default);
            }
            f(&mut slots[level])
        }),
    }
}

/// Shows `content` in `kind`'s host at `frame` (in `parent`'s content coordinates). `key`
/// identifies the content: a request with the same key and frame as the last one does nothing.
/// `observe` repaints the host whenever that entity notifies. Safe to call while drawing.
pub(crate) fn show_frosted_host(
    kind: FrostedHostKind,
    parent: AnyWindowHandle,
    frame: Bounds<Pixels>,
    key: Option<EntityId>,
    content: FrostedContent,
    observe: Option<gpui::Entity<crate::GhostexGpuiApp>>,
    cx: &mut App,
) {
    let schedule = with_slot(kind, |slot| {
        let same = key.is_some()
            && slot.content_key == key
            && slot.wanted == Some((parent, frame))
            && slot.content.is_some();
        if same {
            return false;
        }
        slot.content = Some(content);
        slot.content_key = key;
        slot.observe = observe;
        slot.wanted = Some((parent, frame));
        !std::mem::replace(&mut slot.busy, true)
    });
    if schedule {
        cx.defer(move |cx| apply(kind, cx));
    }
}

/// Hides `kind`'s host, keeping its window for the next use. Safe to call while drawing, and
/// cheap when it is already hidden.
pub(crate) fn hide_frosted_host(kind: FrostedHostKind, cx: &mut App) {
    let schedule = with_slot(kind, |slot| {
        if slot.wanted.is_none() && slot.content.is_none() {
            return false;
        }
        slot.wanted = None;
        slot.content = None;
        slot.content_key = None;
        slot.observe = None;
        !std::mem::replace(&mut slot.busy, true)
    });
    if schedule {
        cx.defer(move |cx| apply(kind, cx));
    }
}

/// Hides `kind`'s host only while it sits over `parent`, leaving a host over another window alone.
pub(crate) fn hide_frosted_host_over(kind: FrostedHostKind, parent: AnyWindowHandle, cx: &mut App) {
    if with_slot(kind, |slot| {
        slot.wanted.is_some_and(|(over, _)| over == parent)
    }) {
        hide_frosted_host(kind, cx);
    }
}

/// Hides every host sitting over `parent`, which is closing, so none keeps its app alive or stays
/// on screen without it (app/workspace_windows/).
#[allow(dead_code)] // the GPUI web build compiles this file and has a single window
pub(crate) fn hide_frosted_hosts_over(parent: AnyWindowHandle, cx: &mut App) {
    let menu_levels = SIDEBAR_MENU_HOSTS.with(|slots| slots.borrow().len());
    let kinds = [
        FrostedHostKind::Tooltip,
        FrostedHostKind::DocsSelectionToolbar,
        FrostedHostKind::QuickAccessPicker,
        FrostedHostKind::QuickAccessActions,
        FrostedHostKind::SidebarUsage,
        FrostedHostKind::ModalPopover,
        FrostedHostKind::TerminalBarMenu,
        FrostedHostKind::TerminalBarFlyout,
        FrostedHostKind::BoardCardMenu,
        FrostedHostKind::PageWindowMenu,
        FrostedHostKind::PageWindowSubmenu,
        FrostedHostKind::TextFieldMenu,
    ]
    .into_iter()
    .chain(
        (0..menu_levels)
            .filter_map(|level| u8::try_from(level).ok().map(FrostedHostKind::SidebarMenu)),
    );
    for kind in kinds {
        hide_frosted_host_over(kind, parent, cx);
    }
}

fn apply(kind: FrostedHostKind, cx: &mut App) {
    loop {
        let (wanted, handle, parent, shown) = with_slot(kind, |slot| {
            (slot.wanted, slot.handle, slot.parent, slot.shown)
        });
        let handle = handle.filter(|handle| handle.update(cx, |_, _, _| ()).is_ok());
        match wanted {
            None => {
                let handle = match handle {
                    Some(handle) if shown.is_some() && !HIDDEN_HOSTS_KEEP_THEIR_WINDOW => {
                        let _ = handle.update(cx, |_, window, _| window.remove_window());
                        None
                    }
                    Some(handle) if shown.is_some() => {
                        set_visible(handle.into(), None, false, cx);
                        Some(handle)
                    }
                    handle => handle,
                };
                with_slot(kind, |slot| {
                    slot.handle = handle;
                    slot.shown = None;
                });
            }
            Some((target, frame)) => {
                if let Some(handle) = handle
                    && parent == Some(target)
                {
                    if shown != Some(frame) {
                        move_host(handle.into(), target, frame, cx);
                    }
                    if shown.is_none() {
                        // After the move above, which also runs from a task, so a reused window
                        // never shows at its last spot first.
                        cx.spawn(async move |cx| {
                            cx.update(|cx| set_visible(handle.into(), Some(target), true, cx));
                        })
                        .detach();
                    }
                    let observe = with_slot(kind, |slot| slot.observe.clone());
                    let _ = handle.update(cx, |view, _, cx| {
                        view.observe(observe, cx);
                        cx.notify();
                    });
                    with_slot(kind, |slot| slot.shown = Some(frame));
                } else {
                    if let Some(handle) = handle {
                        let _ = handle.update(cx, |_, window, _| window.remove_window());
                    }
                    let opened = open_host(kind, target, frame, cx);
                    with_slot(kind, |slot| {
                        slot.handle = opened;
                        slot.parent = opened.map(|_| target);
                        slot.shown = opened.map(|_| frame);
                    });
                }
            }
        }
        // A request that arrived while this one was applied is applied next.
        let done = with_slot(kind, |slot| {
            let done = slot.wanted == wanted;
            if done {
                slot.busy = false;
            }
            done
        });
        if done {
            return;
        }
    }
}

fn open_host(
    kind: FrostedHostKind,
    parent: AnyWindowHandle,
    frame: Bounds<Pixels>,
    cx: &mut App,
) -> Option<WindowHandle<FrostedHostView>> {
    // On Linux the host is owned through `x11_parent` below, not attached to a native view.
    #[cfg(not(all(target_os = "linux", not(ghostex_web))))]
    let parent_view = native_view_of(parent, cx)?;
    #[cfg(all(target_os = "linux", not(ghostex_web)))]
    let parent_view = std::ptr::null_mut();
    let (origin, owner) = parent
        .update(cx, |_, window, cx| {
            (
                crate::app::native_chat::child_window::content_bounds(window).origin,
                crate::app::window::popup_frame::PopupOwner::of(window, cx),
            )
        })
        .ok()?;
    let screen_frame = Bounds::new(origin + frame.origin, frame.size);
    let display_id = owner.display_for(screen_frame, cx);
    cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(screen_frame)),
            display_id,
            titlebar: None,
            kind: gpui::WindowKind::PopUp,
            // Owned by the window it sits over, so `move_host` can place it against that window.
            #[cfg(all(target_os = "linux", not(ghostex_web)))]
            x11_parent: Some(parent),
            focus: false,
            // On macOS, attach_host_window orders the child above its parent at the parent's level
            // so a tooltip or hover host never flashes at NSPopUpMenuWindowLevel over another app.
            show: !cfg!(target_os = "macos"),
            is_movable: false,
            is_resizable: false,
            is_minimizable: false,
            app_id: crate::gpui_platform_window_app_id(),
            icon: crate::gpui_platform_window_icon(),
            window_background: gpui::WindowBackgroundAppearance::Blurred,
            ..Default::default()
        },
        move |window, cx| {
            apply_host_blur(window, kind);
            match kind {
                // A tooltip bubble sits inside margins, so its window's blur follows the bubble.
                FrostedHostKind::Tooltip => window.set_frosted_surface(true),
                // A menu panel fills its window exactly, the way a header dropdown does, so the
                // window is simply rounded to the panel's corners.
                FrostedHostKind::SidebarMenu(_)
                | FrostedHostKind::BoardCardMenu
                | FrostedHostKind::TextFieldMenu => {
                    window.set_background_corner_radius(gpui::px(SIDEBAR_MENU_HOST_RADIUS))
                }
                FrostedHostKind::PageWindowMenu | FrostedHostKind::PageWindowSubmenu => {
                    window.set_background_corner_radius(gpui::px(PAGE_WINDOW_MENU_HOST_RADIUS))
                }
                FrostedHostKind::DocsSelectionToolbar => {
                    window.set_background_corner_radius(gpui::px(DOCS_SELECTION_TOOLBAR_RADIUS))
                }
                FrostedHostKind::QuickAccessPicker => {
                    window.set_background_corner_radius(gpui::px(
                        crate::app::window::quick_access::palette::QUICK_ACCESS_RADIUS_ACTIONS_MENU,
                    ))
                }
                FrostedHostKind::QuickAccessActions => {
                    window.set_background_corner_radius(gpui::px(
                        crate::app::window::quick_access::palette::QUICK_ACCESS_RADIUS_ACTIONS_MENU,
                    ))
                }
                FrostedHostKind::SidebarUsage => {
                    window.set_background_corner_radius(gpui::px(SIDEBAR_USAGE_HOST_RADIUS))
                }
                FrostedHostKind::ModalPopover => window.set_background_corner_radius(gpui::px(
                    super::native_modal_kit::UI_RADIUS_PANEL,
                )),
                FrostedHostKind::TerminalBarMenu | FrostedHostKind::TerminalBarFlyout => {
                    window.set_background_corner_radius(gpui::px(TERMINAL_BAR_FLYOUT_HOST_RADIUS))
                }
            }
            attach_host_window(window, parent_view, kind);
            let observe = with_slot(kind, |slot| slot.observe.clone());
            cx.new(|cx| {
                let mut view = FrostedHostView {
                    kind,
                    _observe: None,
                };
                view.observe(observe, cx);
                view
            })
        },
    )
    .ok()
}

/// A tooltip bubble keeps the Menu blur value; the page window's ⋯ menu and its Snooze lengths
/// take its raised glass's stronger blur (CDXC:SessionChat 2026-11-25 in
/// `visual_page_modal/more_menu_panel.rs`); every other host takes the frosted surfaces' 25% more
/// (CDXC:AppModal 2026-10-29 on `frosted_dialog_fill`).
fn apply_host_blur(window: &Window, kind: FrostedHostKind) {
    match kind {
        FrostedHostKind::Tooltip => crate::app::helpers::apply_frosted_tooltip_blur(window),
        FrostedHostKind::PageWindowMenu | FrostedHostKind::PageWindowSubmenu => {
            crate::app::helpers::apply_raised_menu_blur(window)
        }
        _ => crate::app::helpers::apply_frosted_menu_blur(window),
    }
}

/// Whether `kind`'s window casts a shadow: the page window's ⋯ menu and its Snooze lengths, whose
/// raised glass floats above the page. Every other host stays flat.
///
/// CDXC:SessionChat 2026-11-25 WHY:
/// The user's pick for that menu (option A) has a soft 40px shadow, but its panel fills a window of its own, and a shadow drawn in that window would need a transparent margin around the panel that takes the page's clicks. macOS draws a window's own shadow outside its frame instead, following the panel's rounded corners, and takes no clicks there.
#[cfg_attr(not(all(target_os = "macos", not(ghostex_web))), allow(dead_code))]
fn host_casts_shadow(kind: FrostedHostKind) -> bool {
    matches!(
        kind,
        FrostedHostKind::PageWindowMenu | FrostedHostKind::PageWindowSubmenu
    )
}

pub(crate) struct FrostedHostView {
    kind: FrostedHostKind,
    _observe: Option<Subscription>,
}

impl FrostedHostView {
    fn observe(
        &mut self,
        entity: Option<gpui::Entity<crate::GhostexGpuiApp>>,
        cx: &mut Context<Self>,
    ) {
        self._observe = entity.map(|entity| cx.observe(&entity, |_, _, cx| cx.notify()));
    }
}

impl Render for FrostedHostView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The host window is reused, so it follows the Menu blur slider here rather than at open
        // (CDXC:Theming 2026-10-15 on `apply_frosted_menu_blur`).
        #[cfg(all(target_os = "macos", not(ghostex_web)))]
        apply_host_blur(window, self.kind);
        // A window's shadow is worked out from what it drew, so it is cast again after each frame
        // (the menu's rows change, the window is reused at another size).
        #[cfg(all(target_os = "macos", not(ghostex_web)))]
        if host_casts_shadow(self.kind) {
            window.on_next_frame(|window, _| recast_host_shadow(window));
        }
        // A sidebar menu's host hands its tooltips (the New Orchestrator… (i)) to the frosted
        // tooltip window, attached above this one, so the bubble is neither clipped to the menu's
        // window nor drawn under it.
        if matches!(self.kind, FrostedHostKind::SidebarMenu(_)) {
            sync_frosted_tooltip_presenter(window, cx);
        }
        let content = with_slot(self.kind, |slot| slot.content.clone());
        let mut host = div().size_full();
        if let Some(content) = content {
            host = host.child(content(window, cx));
        }
        // A field in a hosted menu (a menu's search field) opens its right-click menu over this
        // window, which has no GPUI Kit `Root` to carry its layer (window/text_field_menu.rs).
        host.children(super::text_field_menu::rootless_layer(window))
    }
}

// Linux hosts are owned through `x11_parent` and never need a native view.
#[cfg_attr(all(target_os = "linux", not(ghostex_web)), allow(dead_code))]
fn native_view_of(window: AnyWindowHandle, cx: &mut App) -> Option<*mut std::ffi::c_void> {
    window
        .update(cx, |_, window, _| native_view(window))
        .ok()
        .flatten()
}

#[cfg(all(target_os = "macos", not(ghostex_web)))]
fn native_view(window: &Window) -> Option<*mut std::ffi::c_void> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::AppKit(handle) => Some(handle.ns_view.as_ptr()),
        _ => None,
    }
}

#[cfg(all(target_os = "windows", not(ghostex_web)))]
fn native_view(window: &Window) -> Option<*mut std::ffi::c_void> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(handle.hwnd.get() as *mut std::ffi::c_void),
        _ => None,
    }
}

#[cfg(not(any(
    all(target_os = "macos", not(ghostex_web)),
    all(target_os = "windows", not(ghostex_web))
)))]
#[cfg_attr(all(target_os = "linux", not(ghostex_web)), allow(dead_code))]
fn native_view(_: &Window) -> Option<*mut std::ffi::c_void> {
    None
}

/// Moves an open host onto `frame` in `parent`'s content coordinates.
#[cfg(all(target_os = "macos", not(ghostex_web)))]
fn move_host(
    handle: AnyWindowHandle,
    parent: AnyWindowHandle,
    frame: Bounds<Pixels>,
    cx: &mut App,
) {
    let parent_view = native_view_of(parent, cx);
    crate::app::native_chat::child_window::move_child_window(
        handle,
        parent_view.unwrap_or(std::ptr::null_mut()),
        frame,
        cx,
    );
}

/// Moves an open host onto `frame` in `parent`'s content coordinates, without activating it or
/// changing its stacking (a non-activating pop-up keeps the parent's keyboard).
///
/// CDXC:ContextMenus 2026-10-02 WHY:
/// `SetWindowPos` delivers `WM_SIZE` synchronously, and GPUI's resize callback updates the window's layout size through the app. Called straight from `apply` (a deferred callback that holds the app) that update failed, so a reused menu host grew to the new menu's frame but kept laying out at the previous menu's size: the agent launcher drew inside the compact session menu's 178px box and lost its last rows (New Coordinator…, Configure). The move runs from a task, as the macOS host's does, so the app is free when `WM_SIZE` arrives.
#[cfg(all(target_os = "windows", not(ghostex_web)))]
fn move_host(
    handle: AnyWindowHandle,
    parent: AnyWindowHandle,
    frame: Bounds<Pixels>,
    cx: &mut App,
) {
    use crate::app::native_chat::child_window::{content_bounds, place_child_hwnd};
    cx.spawn(async move |cx| {
        let Ok((origin, scale)) = parent.update(cx, |_, window, _| {
            (content_bounds(window).origin, window.scale_factor())
        }) else {
            return;
        };
        let Ok(Some(hwnd)) = handle.update(cx, |_, window, _| native_view(window)) else {
            return;
        };
        place_child_hwnd(hwnd, origin, scale, frame);
    })
    .detach();
}

/// Moves an open host onto `frame` in the content coordinates of the window it was opened over
/// (its `x11_parent`).
#[cfg(all(target_os = "linux", not(ghostex_web)))]
fn move_host(handle: AnyWindowHandle, _: AnyWindowHandle, frame: Bounds<Pixels>, cx: &mut App) {
    crate::app::native_chat::child_window::move_child_window(
        handle,
        std::ptr::null_mut(),
        frame,
        cx,
    );
}

#[cfg(not(any(
    all(target_os = "macos", not(ghostex_web)),
    all(target_os = "windows", not(ghostex_web)),
    all(target_os = "linux", not(ghostex_web))
)))]
fn move_host(_: AnyWindowHandle, _: AnyWindowHandle, _: Bounds<Pixels>, _: &mut App) {}

/// Attaches the host above its parent without ever taking key status from it (the same attachment
/// the composer's suggestions use), and lets a tooltip pass the mouse through.
#[cfg(all(target_os = "macos", not(ghostex_web)))]
fn attach_host_window(window: &mut Window, parent: *mut std::ffi::c_void, kind: FrostedHostKind) {
    let ignores_mouse = kind == FrostedHostKind::Tooltip;
    unsafe extern "C" {
        fn GhostexGpuiAttachComposerSuggestionsWindow(
            view: *mut std::ffi::c_void,
            parent: *mut std::ffi::c_void,
        );
        fn GhostexGpuiSetWindowIgnoresMouse(view: *mut std::ffi::c_void, ignores: bool);
        fn GhostexGpuiSetWindowCastsShadow(view: *mut std::ffi::c_void, casts: bool);
        fn GhostexGpuiSetWindowIdentifier(
            view: *mut std::ffi::c_void,
            identifier: *const std::ffi::c_char,
        );
    }
    if let Some(view) = native_view(window) {
        unsafe {
            GhostexGpuiAttachComposerSuggestionsWindow(view, parent);
            // Set either way: left at its default, AppKit passes a click through any part of a
            // non-opaque window it sees as transparent, which is how clicks on the frosted menu's
            // rows fell through to the sidebar underneath.
            GhostexGpuiSetWindowIgnoresMouse(view, ignores_mouse);
            if host_casts_shadow(kind) {
                GhostexGpuiSetWindowCastsShadow(view, true);
            }
            if matches!(kind, FrostedHostKind::SidebarMenu(_)) {
                // The sidebar's outside-click monitor must not read a press here as leaving the menu.
                GhostexGpuiSetWindowIdentifier(view, c"ghostex.frostedSidebarMenu".as_ptr());
            }
        }
    }
}

/// Works the host's shadow out again from what it drew last (`host_casts_shadow`).
#[cfg(all(target_os = "macos", not(ghostex_web)))]
fn recast_host_shadow(window: &Window) {
    unsafe extern "C" {
        fn GhostexGpuiSetWindowCastsShadow(view: *mut std::ffi::c_void, casts: bool);
    }
    if let Some(view) = native_view(window) {
        unsafe { GhostexGpuiSetWindowCastsShadow(view, true) };
    }
}

/// On Windows a host is a pop-up owned by its parent window (`own_gpui_popup_window`)
/// (`WindowKind::PopUp` with `focus: false`). A tooltip's window is clipped to its bubble
/// (`set_frosted_surface`), and the pointer passes through the bubble itself
/// (`make_gpui_popup_window_click_through`), as on macOS.
///
/// CDXC:ContextMenus 2026-09-28 WHY:
/// GPUI activates even a `focus: false` pop-up when it is clicked, so a click on a frosted menu row deactivated the owner window first, and the owner's deactivation observer (which closes the sidebar menu when Ghostex loses focus) took the menu down before the click reached the row. The host keeps activation on its owner, as the macOS host and the titlebar dropdowns do, and as every frosted surface expects: the owner keeps the keyboard.
#[cfg(all(target_os = "windows", not(ghostex_web)))]
fn attach_host_window(window: &mut Window, parent: *mut std::ffi::c_void, kind: FrostedHostKind) {
    if kind == FrostedHostKind::Tooltip {
        super::make_gpui_popup_window_click_through(window);
    } else {
        super::make_gpui_popup_window_non_activating(window);
    }
    super::own_gpui_popup_window(window, parent);
}

#[cfg(not(any(
    all(target_os = "macos", not(ghostex_web)),
    all(target_os = "windows", not(ghostex_web))
)))]
fn attach_host_window(_: &mut Window, _: *mut std::ffi::c_void, _: FrostedHostKind) {}

#[cfg(all(target_os = "macos", not(ghostex_web)))]
fn set_visible(
    handle: AnyWindowHandle,
    parent: Option<AnyWindowHandle>,
    visible: bool,
    cx: &mut App,
) {
    unsafe extern "C" {
        fn GhostexGpuiSetFrostedChildWindowVisible(
            child: *mut std::ffi::c_void,
            parent: *mut std::ffi::c_void,
            visible: bool,
        );
    }
    let parent_view = parent.and_then(|parent| native_view_of(parent, cx));
    if let Some(view) = native_view_of(handle, cx) {
        unsafe {
            GhostexGpuiSetFrostedChildWindowVisible(
                view,
                parent_view.unwrap_or(std::ptr::null_mut()),
                visible,
            );
        }
    }
}

/// A host shown again first takes its owner's band (`own_popup_hwnd`): its owner may have become
/// topmost while it was hidden, and a non-topmost host would then show behind it.
#[cfg(all(target_os = "windows", not(ghostex_web)))]
fn set_visible(
    handle: AnyWindowHandle,
    parent: Option<AnyWindowHandle>,
    visible: bool,
    cx: &mut App,
) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SW_HIDE, SW_SHOWNOACTIVATE, ShowWindow};
    if let Some(hwnd) = native_view_of(handle, cx) {
        if visible && let Some(owner) = parent.and_then(|parent| native_view_of(parent, cx)) {
            super::own_popup_hwnd(hwnd, owner);
        }
        unsafe {
            ShowWindow(hwnd, if visible { SW_SHOWNOACTIVATE } else { SW_HIDE });
        }
    }
}

#[cfg(not(any(
    all(target_os = "macos", not(ghostex_web)),
    all(target_os = "windows", not(ghostex_web))
)))]
fn set_visible(_: AnyWindowHandle, _: Option<AnyWindowHandle>, _: bool, _: &mut App) {}

thread_local! {
    static TOOLTIPS_ALWAYS_HOSTED: RefCell<std::collections::HashSet<gpui::WindowId>> =
        RefCell::default();
    /// The tooltip that opens right under an element rather than at the pointer, and that
    /// element's bounds in its window (`anchor_tooltip_below`).
    static TOOLTIP_ANCHOR: RefCell<Option<(EntityId, Bounds<Pixels>)>> = RefCell::default();
    /// Every window that hands its tooltips to the host, and where it is on screen, as of its
    /// last render (`clamp_into_app_window`).
    static WINDOW_FRAMES: RefCell<std::collections::HashMap<gpui::WindowId, Bounds<Pixels>>> =
        RefCell::default();
}

/// Keeps a tooltip `owner` presents inside the app window: the largest window whose frame holds
/// the owner's (the main window, for a child window over it such as the floating Files list or a
/// sidebar menu), or the owner itself when none does (a modal of its own). `bounds` is in the
/// owner's coordinates, before and after.
///
/// CDXC:Tooltips 2026-10-25 DECISION:
/// User, of the Files Search summary's (i) tooltip running off the window: "it should be below and to the left of that hover trigger", and keep every tooltip inside the window. A tooltip is placed against its own window's edges only for the side it opens on; this keeps it inside the app window, so one opened in the narrow floating Files list is no longer pinned to that list's left edge and pushed past the main window's right edge.
fn clamp_into_app_window(owner: gpui::WindowId, bounds: Bounds<Pixels>) -> Bounds<Pixels> {
    WINDOW_FRAMES.with(|frames| {
        let frames = frames.borrow();
        let Some(owner_frame) = frames.get(&owner).copied() else {
            return bounds;
        };
        let holds = |outer: &Bounds<Pixels>, inner: &Bounds<Pixels>| {
            let slack = gpui::px(1.0);
            outer.left() <= inner.left() + slack
                && outer.top() <= inner.top() + slack
                && outer.right() + slack >= inner.right()
                && outer.bottom() + slack >= inner.bottom()
        };
        let container = frames
            .iter()
            .filter(|(id, frame)| **id != owner && holds(frame, &owner_frame))
            .map(|(_, frame)| *frame)
            .max_by(|a, b| {
                (f32::from(a.size.width) * f32::from(a.size.height))
                    .total_cmp(&(f32::from(b.size.width) * f32::from(b.size.height)))
            })
            .unwrap_or(owner_frame);
        let margin = gpui::px(8.0);
        let screen_x = owner_frame.left() + bounds.left();
        let screen_y = owner_frame.top() + bounds.top();
        let x = screen_x
            .min(container.right() - margin - bounds.size.width)
            .max(container.left() + margin);
        let y = screen_y
            .min(container.bottom() - margin - bounds.size.height)
            .max(container.top());
        Bounds::new(
            gpui::point(x - owner_frame.left(), y - owner_frame.top()),
            bounds.size,
        )
    })
}

/// The place of a tooltip under `element`, left edges aligned; above it where the app window has no
/// room below, so keeping it inside the window never pushes it over its own button.
fn anchored_tooltip_bounds(
    owner: gpui::WindowId,
    element: Bounds<Pixels>,
    bounds: Bounds<Pixels>,
) -> Bounds<Pixels> {
    let at = |y: Pixels| {
        clamp_into_app_window(
            owner,
            Bounds::new(gpui::point(element.left(), y), bounds.size),
        )
    };
    let slack = gpui::px(1.0);
    let below = at(element.bottom());
    if below.top() + slack >= element.bottom() {
        return below;
    }
    let above = at(element.top() - bounds.size.height);
    if above.bottom() <= element.top() + slack {
        above
    } else {
        below
    }
}

/// Shows the tooltip `view` (once it is handed to the tooltip host) right under `element`, left
/// edges aligned, at the size it laid out at: how a link row's card sits under its row the way
/// the sidebar's session card sits under its card. Only one tooltip is up at a time, so the last
/// anchor is the one that counts.
///
/// CDXC:SessionLinks 2026-10-25 DECISION:
/// User: "also please make this tooltip width and placement aligned right below the link card". A link row's card opens directly below the row, as wide as it and left-aligned with it, in the tooltip host window so it is never cut off by the links card's window.
pub(crate) fn anchor_tooltip_below(view: EntityId, element: Bounds<Pixels>) {
    TOOLTIP_ANCHOR.with(|anchor| *anchor.borrow_mut() = Some((view, element)));
}

/// Hands `window`'s tooltips to the tooltip host window with glass on or off: for small pop-up
/// windows whose tooltips are taller than they are (the links card beside the sidebar, the
/// header's "+N" list), which a tooltip drawn inside them would be cut off by.
///
/// CDXC:SessionLinks 2026-10-24 WHY:
/// The user saw a link's hover card cut off at its bottom ("Repo: joeblau/voice" was its last visible line): a GPUI tooltip is drawn inside its window, and the links card's window is often shorter than the card. The tooltip host window draws it above, at its full height; the bubble keeps its usual fill with glass off.
pub(crate) fn host_window_tooltips_always(window: &mut Window, cx: &mut App) {
    let new = TOOLTIPS_ALWAYS_HOSTED.with(|hosted| {
        hosted
            .borrow_mut()
            .insert(window.window_handle().window_id())
    });
    if new {
        sync_frosted_tooltip_presenter(window, cx);
    }
}

/// Hands a window's tooltips to the frosted tooltip host while glass is on, and takes them back
/// when it is off. Called on every root render (the main window's glass sync, and every other
/// window through [`FrostedTooltipRootPlugin`]).
///
/// CDXC:Theming 2026-09-27 WHY:
/// The user saw sidebar tooltips "appearing and disappearing multiple times per second when transparency is enabled". Every window with a presenter reports each frame it draws, `None` when it shows no tooltip, and that `None` hid the one shared tooltip host even when the tooltip belonged to another window; any other window redrawing (a Docs window, a frosted chat control, a modal) took the main window's tooltip down and the next main-window frame put it back. A window now hides the host only while the host shows its own tooltip.
pub(crate) fn sync_frosted_tooltip_presenter(window: &mut Window, cx: &mut App) {
    WINDOW_FRAMES.with(|frames| {
        frames
            .borrow_mut()
            .insert(window.window_handle().window_id(), window.bounds())
    });
    let wanted = frosted_hosting_active()
        || (cfg!(any(
            all(target_os = "macos", not(ghostex_web)),
            all(target_os = "windows", not(ghostex_web))
        )) && TOOLTIPS_ALWAYS_HOSTED.with(|hosted| {
            hosted
                .borrow()
                .contains(&window.window_handle().window_id())
        }));
    if window.tooltip_presenter_active() == wanted {
        return;
    }
    if !wanted {
        window.set_tooltip_presenter(None);
        hide_frosted_host(FrostedHostKind::Tooltip, cx);
        return;
    }
    let parent = window.window_handle();
    window.set_tooltip_presenter(Some(Rc::new(
        move |presentation, cx: &mut App| match presentation {
            Some((view, bounds)) => {
                let key = view.entity_id();
                let anchor = TOOLTIP_ANCHOR.with(|anchor| {
                    (*anchor.borrow())
                        .filter(|(anchored, _)| *anchored == key)
                        .map(|(_, element)| element)
                });
                let bounds = match anchor {
                    Some(element) => anchored_tooltip_bounds(parent.window_id(), element, bounds),
                    None => clamp_into_app_window(parent.window_id(), bounds),
                };
                show_frosted_host(
                    FrostedHostKind::Tooltip,
                    parent,
                    bounds,
                    Some(key),
                    Rc::new(move |_, _| div().size_full().child(view.clone()).into_any_element()),
                    None,
                    cx,
                );
            }
            // Only the window whose tooltip is up may take it down: every window with a presenter
            // reports `None` on each frame it draws without a tooltip.
            None => hide_frosted_host_over(FrostedHostKind::Tooltip, parent, cx),
        },
    )));
}

/// Gives every other GPUI window's tooltips to the frosted tooltip host too, the way the main
/// window's own root does (`render/root.rs`): the hover-out sidebar panel, the app modals, the
/// header's dropdowns and panels, and the chat's pop-up windows. Registered once as a
/// gpui-component root plugin, so it runs on each window root's render; the frosted host windows
/// themselves draw without a root, so a tooltip never hosts itself.
///
/// CDXC:Theming 2026-11-29 DECISION:
/// On the floating-windows survey (2026-11-29) the user picked "blurred art" (Q228), "picture" (Q229) and "inside" (Q230), after: "in terms of transparency im fine if we jus show the art blurred in the bg of those modals/tooltips instead of showing them as separte windows". A tooltip draws inside the window it belongs to, over the theme's blurred artwork (`set_tooltip_backdrop`, helpers/floating_glass.rs); only the windows that hand theirs over always still use this host. Supersedes the 2026-09-27 rule that handed every window's tooltips to this host under glass.
pub(crate) struct FrostedTooltipRootPlugin {
    /// Hides the tooltip host when this window goes away while one of its tooltips is up.
    _release: Subscription,
}

impl gpui_component::RootPlugin for FrostedTooltipRootPlugin {
    fn prepare(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        sync_frosted_tooltip_presenter(window, cx);
    }
}

impl Render for FrostedTooltipRootPlugin {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// Registers [`FrostedTooltipRootPlugin`] for every window opened from now on.
pub(crate) fn register_frosted_tooltip_root_plugin(cx: &mut App) {
    gpui_component::Root::register_plugin::<FrostedTooltipRootPlugin>(cx, |window, cx| {
        let parent = window.window_handle();
        FrostedTooltipRootPlugin {
            _release: cx.on_release(move |_, cx| {
                WINDOW_FRAMES.with(|frames| frames.borrow_mut().remove(&parent.window_id()));
                hide_frosted_host_over(FrostedHostKind::Tooltip, parent, cx);
                super::modal_popover_host::forget_modal_popover_over(parent, cx);
            }),
        }
    });
}
