mod resources;
mod resources_tooltips;

// C1 wave-2 extraction: the titlebar popup/reading/tips/resources panel window entities moved verbatim out of main.rs (pure
// move, no logic changes; items made pub(crate) so main.rs and sibling
// modules can still reach them). See docs/2026-08-22/repo-restructure/SPLITS.md C1.

use super::resources_style::*;
use crate::app::helpers::menu_letters::key_comes_again;
use crate::app::helpers::*;
use crate::app::titlebar::actions_menu_rows::{StartMenuPick, on_start_menu_picks};
use crate::app::titlebar::menu_picks::{MenuPicks, watch_menu_picks};
use crate::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GpuiTitlebarPopupKind {
    AccountUsage(ExtensionId),
    Actions,
    /// The Broadcasting pill's menu (titlebar/broadcast_menu.rs).
    Broadcast,
    BrowserActions(BrowserPaneId),
    BrowserDeviceView(BrowserPaneId),
    /// The chat header's Share popover (Ghostex Collab, window/collab_share.rs).
    CollabShare,
    /// The chat header's ⋯ menu: the controls not pinned to the header
    /// (render/workarea_header/header_pins.rs).
    HeaderMore,
    ContextMenu,
    /// The header's jobs button's popover (window/jobs_popover.rs).
    Jobs,
    Extensions,
    Git,
    Help,
    Notifications,
    OpenTargets,
    Resources,
    RemoteSites,
    SessionLinks,
    Updates,
}

impl GpuiTitlebarPopupKind {
    /// A popover panel, not a menu of rows: it fades in as it opens (CDXC:AppModal 2026-11-13 in
    /// popup_frame.rs).
    pub(crate) fn is_panel(self) -> bool {
        matches!(
            self,
            Self::AccountUsage(_)
                | Self::CollabShare
                | Self::Jobs
                | Self::Notifications
                | Self::RemoteSites
                | Self::Resources
                | Self::SessionLinks
        )
    }

    /// A popover whose height is known only once it has drawn (or loaded) its content: it opens
    /// held and transparent, and is shown once fitted (`fit_popup_window_to_content`).
    pub(crate) fn fits_itself_before_showing(self) -> bool {
        matches!(self, Self::AccountUsage(_) | Self::CollabShare | Self::Jobs)
    }

    pub(crate) fn diagnostic_label(self) -> &'static str {
        match self {
            Self::AccountUsage(_) => "accountUsage",
            Self::Actions => "actions",
            Self::Broadcast => "broadcast",
            Self::BrowserActions(_) => "browserActions",
            Self::BrowserDeviceView(_) => "browserDeviceView",
            Self::CollabShare => "collabShare",
            Self::HeaderMore => "headerMore",
            Self::Jobs => "jobs",
            Self::ContextMenu => "contextMenu",
            Self::Extensions => "extensions",
            Self::Git => "git",
            Self::Help => "help",
            Self::Notifications => "notifications",
            Self::OpenTargets => "openTargets",
            Self::Resources => "resources",
            Self::RemoteSites => "remoteSites",
            Self::SessionLinks => "sessionLinks",
            Self::Updates => "updates",
        }
    }
}

pub(crate) struct GpuiTitlebarPopupState {
    pub(crate) kind: GpuiTitlebarPopupKind,
    pub(crate) trigger_bounds: Bounds<Pixels>,
}

#[derive(Clone, Copy, Default)]
pub(crate) struct GpuiTitlebarPopupAnchorState {
    pub(crate) bounds: Bounds<Pixels>,
    pub(crate) trigger_bounds_captured: bool,
}

#[derive(Clone)]
pub(crate) enum GpuiTitlebarPopupContent {
    AccountUsage(Entity<super::account_usage::AccountUsagePanel>),
    Menu(Entity<PopupMenu>),
    Reading(Entity<GpuiTitlebarReadingPanel>),
    RemoteSites(Entity<crate::app::window::remote_sites::RemoteSitesPanel>),
    CollabShare(Entity<crate::app::window::collab_share::CollabSharePanel>),
    Jobs(Entity<crate::app::window::jobs_popover::JobsPopoverPanel>),
    SessionLinks(Entity<crate::app::native_sidebar::links_list::SessionLinksList>),
}

pub(crate) struct GpuiTitlebarPopupWindow {
    main_app: gpui::WeakEntity<GhostexGpuiApp>,
    /// The dropdown's own window, which its close removes (never a window a callback was handed);
    /// the main window for a dropdown drawn inside it (`in_window`), which its close keeps.
    popup_window: gpui::AnyWindowHandle,
    /// Drawn inside the main window rather than in a window of its own
    /// (titlebar/in_window_popup.rs).
    in_window: bool,
    kind: GpuiTitlebarPopupKind,
    content: GpuiTitlebarPopupContent,
    /// Its root's focus: a panel drawn inside the main window takes the keyboard on it.
    focus_handle: gpui::FocusHandle,
    /// What the menu's letters pick (titlebar/menu_picks.rs).
    pub(crate) picks: MenuPicks,
    /// The letter whose row asks "Are you sure?" since it was pressed: Enter answers it.
    pub(crate) armed_letter: Option<char>,
    _letters: Option<gpui::Subscription>,
    _dismiss_subscription: Option<gpui::Subscription>,
}

impl GpuiTitlebarPopupWindow {
    pub(crate) fn new(
        main_app: gpui::WeakEntity<GhostexGpuiApp>,
        owner_window: gpui::AnyWindowHandle,
        kind: GpuiTitlebarPopupKind,
        content: GpuiTitlebarPopupContent,
        picks: MenuPicks,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<Self> {
        // Drawn inside the main window (titlebar/in_window_popup.rs), which it must not retitle,
        // resize or give its tooltip host.
        let in_window = gpui::Window::window_handle(window) == owner_window;
        // CDXC:Titlebar 2026-09-23 WHY:
        // Borderless Windows popups still need a native title so accessibility tools can identify their own window without activating the main window behind them.
        #[cfg(target_os = "windows")]
        if !in_window {
            window.set_window_title(match kind {
                GpuiTitlebarPopupKind::AccountUsage(_) => "Ghostex Account Usage",
                GpuiTitlebarPopupKind::Actions => "Ghostex Start",
                GpuiTitlebarPopupKind::Broadcast => "Ghostex Broadcast",
                GpuiTitlebarPopupKind::BrowserActions(_) => "Ghostex Browser Actions",
                GpuiTitlebarPopupKind::BrowserDeviceView(_) => "Ghostex Browser Page Size",
                GpuiTitlebarPopupKind::CollabShare => "Ghostex Collab",
                GpuiTitlebarPopupKind::HeaderMore => "Ghostex More",
                GpuiTitlebarPopupKind::Jobs => "Ghostex Jobs",
                GpuiTitlebarPopupKind::ContextMenu => "Ghostex Menu",
                GpuiTitlebarPopupKind::Extensions => "Ghostex Extensions",
                GpuiTitlebarPopupKind::Git => "Ghostex Commit",
                GpuiTitlebarPopupKind::Help => "Ghostex Help",
                GpuiTitlebarPopupKind::Notifications => "Ghostex Notifications",
                GpuiTitlebarPopupKind::OpenTargets => "Ghostex Open",
                GpuiTitlebarPopupKind::Resources => "Ghostex Resources",
                GpuiTitlebarPopupKind::RemoteSites => "Ghostex Remote Sites",
                GpuiTitlebarPopupKind::SessionLinks => "Ghostex Session Links",
                GpuiTitlebarPopupKind::Updates => "Ghostex Updates",
            });
        }
        /*
        PopupMenu dispatches a clicked row's typed action through the focused
        element in its own window. This dropdown lives in a non-activating
        panel, so opening the OS window does not establish GPUI focus for the
        menu automatically. Focus the menu internally without activating the
        panel so mouse selections reach this popup root's action listeners.
        */
        if let GpuiTitlebarPopupContent::Menu(menu) = &content {
            menu.focus_handle(cx).focus(window, cx);
        }
        // A failed update's reason and the Resources panel's rich hover breakdowns can extend past
        // the popup's edges, so their tooltips draw in the tooltip host window rather than clipping.
        if matches!(
            kind,
            GpuiTitlebarPopupKind::Updates | GpuiTitlebarPopupKind::Resources
        ) && !in_window
        {
            crate::app::window::frosted_host::host_window_tooltips_always(window, cx);
        }
        if let GpuiTitlebarPopupContent::AccountUsage(panel) = &content {
            panel.update(cx, |panel, cx| panel.focus(window, cx));
        }
        let popup_window = gpui::Window::window_handle(window);
        cx.new(|cx| {
            let dismiss_subscription = match &content {
                GpuiTitlebarPopupContent::Menu(menu) => Some(cx.subscribe(
                    menu,
                    |this: &mut Self, _, _: &DismissEvent, cx| {
                        this.close_from_popup_window(cx);
                    },
                )),
                // CDXC:Notifications 2026-12-13 WHY: The focused chat input's deeper
                // Escape binding otherwise interrupts the agent before the dropdown can
                // cancel. This subscription lives only as long as this bell popup.
                GpuiTitlebarPopupContent::Reading(_)
                    if kind == GpuiTitlebarPopupKind::Notifications =>
                {
                    let app = main_app.clone();
                    Some(cx.intercept_keystrokes(move |event, window, cx| {
                        let key = &event.keystroke;
                        let target = gpui::Window::window_handle(window);
                        if (target != owner_window && target != popup_window)
                            || super::text_field_menu::takes_keystroke(key)
                            || key_comes_again()
                        {
                            return;
                        }
                        if key.key == "escape" && !key.modifiers.modified() {
                            cx.stop_propagation();
                            close_titlebar_popup_window(&app, popup_window, kind, None, cx);
                        }
                    }))
                }
                GpuiTitlebarPopupContent::Reading(panel)
                    if kind == GpuiTitlebarPopupKind::Resources =>
                {
                    let app = main_app.clone();
                    let panel = panel.downgrade();
                    Some(cx.intercept_keystrokes(move |event, window, cx| {
                        let key = &event.keystroke;
                        let target = gpui::Window::window_handle(window);
                        if (target != owner_window && target != popup_window)
                            || super::text_field_menu::takes_keystroke(key)
                            || key_comes_again()
                        {
                            return;
                        }
                        if key.key == "escape" && !key.modifiers.modified() {
                            cx.stop_propagation();
                            let closed_menu = panel
                                .update(cx, |panel, cx| panel.dismiss_resources_menu(cx))
                                .unwrap_or(false);
                            if !closed_menu {
                                close_titlebar_popup_window(&app, popup_window, kind, None, cx);
                            }
                        }
                    }))
                }
                GpuiTitlebarPopupContent::Reading(_) => None,
                GpuiTitlebarPopupContent::RemoteSites(panel) => {
                    let app = main_app.clone();
                    let panel = panel.downgrade();
                    Some(cx.intercept_keystrokes(move |event, window, cx| {
                        let key = &event.keystroke;
                        let target = gpui::Window::window_handle(window);
                        if (target == owner_window || target == popup_window)
                            && key.key == "escape"
                            && !key.modifiers.modified()
                            && !key_comes_again()
                        {
                            cx.stop_propagation();
                            let dismissed = panel.update(cx, |panel, cx| panel.dismiss(cx));
                            if !dismissed.unwrap_or(false) {
                                close_titlebar_popup_window(&app, popup_window, kind, None, cx);
                            }
                        }
                    }))
                }
                GpuiTitlebarPopupContent::CollabShare(_) => None,
                GpuiTitlebarPopupContent::Jobs(_) => None,
                GpuiTitlebarPopupContent::SessionLinks(_) => None,
                GpuiTitlebarPopupContent::AccountUsage(_) => None,
            };
            let letters = matches!(content, GpuiTitlebarPopupContent::Menu(_))
                .then(|| watch_menu_picks(cx.weak_entity(), popup_window, cx));
            Self {
                main_app,
                popup_window,
                in_window,
                kind,
                content,
                focus_handle: cx.focus_handle(),
                picks,
                armed_letter: None,
                _letters: letters,
                _dismiss_subscription: dismiss_subscription,
            }
        })
    }

    pub(crate) fn focus_handle(&self) -> gpui::FocusHandle {
        self.focus_handle.clone()
    }

    /// The menu it shows, when it shows one.
    pub(crate) fn menu(&self) -> Option<Entity<PopupMenu>> {
        match &self.content {
            GpuiTitlebarPopupContent::Menu(menu) => Some(menu.clone()),
            _ => None,
        }
    }

    pub(crate) fn replace_menu(
        &mut self,
        menu: Entity<PopupMenu>,
        picks: MenuPicks,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        menu.focus_handle(cx).focus(window, cx);
        self._dismiss_subscription = Some(cx.subscribe(&menu, |this, _, _: &DismissEvent, cx| {
            this.close_from_popup_window(cx)
        }));
        self.content = GpuiTitlebarPopupContent::Menu(menu);
        self.picks = picks;
        self.armed_letter = None;
        cx.notify();
    }

    /// CDXC:Titlebar 2026-12-11 WHY:
    /// Issue #1561: the app crashed (Windows, "cannot update GpuiTitlebarPopupWindow while it is already being updated"). A dropdown's row, Escape or dismiss called the app from inside the dropdown's own update, and the app updates the dropdown back (closing it, refreshing its rows or feed), re-entering it. `update_in` also found the app's window from whichever window last drew the app, so the call could land in the dropdown's window or another one. The dropdown now reaches the app only once its own update has ended, in the app's own window, and closes through its own window handle.
    fn close_from_popup_window(&mut self, cx: &mut gpui::Context<Self>) {
        close_titlebar_popup_window(
            &self.main_app,
            self.popup_window,
            self.kind,
            Some(cx.entity_id()),
            cx,
        );
    }

    /// An action the main window's root handles (render/root_actions.rs): drawn inside the main
    /// window the dropdown lets it go on there; from its own window it sends it there. Sent from
    /// inside the main window it would start at the focused menu and come back here.
    fn forward_to_main_window(&self, action: Box<dyn gpui::Action>, cx: &mut gpui::Context<Self>) {
        if self.in_window {
            cx.propagate();
            return;
        }
        self.update_main_window(cx, move |_, window, cx| {
            window.dispatch_action(action, cx);
        });
    }

    fn update_main_window(
        &self,
        cx: &mut gpui::Context<Self>,
        update: impl FnOnce(&mut GhostexGpuiApp, &mut Window, &mut gpui::Context<GhostexGpuiApp>)
        + 'static,
    ) {
        defer_to_main_app(&self.main_app, cx, update);
    }

    pub(crate) fn dismiss_account_reset_menu(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        match &self.content {
            GpuiTitlebarPopupContent::AccountUsage(panel) => {
                panel.update(cx, |panel, cx| panel.dismiss_reset_menu(window, cx))
            }
            GpuiTitlebarPopupContent::Reading(panel) => {
                panel.update(cx, |panel, cx| panel.dismiss_resources_menu(cx))
            }
            _ => false,
        }
    }

    pub(crate) fn update_account_usage(
        &mut self,
        account: serde_json::Value,
        cx: &mut gpui::Context<Self>,
    ) {
        if let GpuiTitlebarPopupContent::AccountUsage(panel) = &self.content {
            panel.update(cx, |panel, cx| panel.update_account(account, cx));
        }
    }

    pub(crate) fn update_notifications_feed(
        &mut self,
        feed: crate::notification_feed::GpuiNotificationFeedState,
        cx: &mut gpui::Context<Self>,
    ) {
        if let GpuiTitlebarPopupContent::Reading(panel) = &self.content {
            panel.update(cx, |panel, cx| {
                panel.update_notifications_feed(feed, cx);
            });
        }
    }
}

/// Runs `update` on the main app in the app's own window once the current update has ended, so a
/// dropdown (or its panel) never calls the app from inside its own update (CDXC:Titlebar 2026-12-11
/// on `GpuiTitlebarPopupWindow::close_from_popup_window`).
pub(crate) fn defer_to_main_app(
    main_app: &gpui::WeakEntity<GhostexGpuiApp>,
    cx: &mut App,
    update: impl FnOnce(&mut GhostexGpuiApp, &mut Window, &mut gpui::Context<GhostexGpuiApp>) + 'static,
) {
    let main_app = main_app.clone();
    cx.defer(move |cx| run_in_main_app(&main_app, cx, update));
}

fn run_in_main_app(
    main_app: &gpui::WeakEntity<GhostexGpuiApp>,
    cx: &mut App,
    update: impl FnOnce(&mut GhostexGpuiApp, &mut Window, &mut gpui::Context<GhostexGpuiApp>),
) {
    let Some(app) = main_app.upgrade() else {
        return;
    };
    let Some(main_window) = app.read(cx).main_window_handle else {
        return;
    };
    let _ = main_window.update(cx, |_, window, cx| {
        app.update(cx, |app, cx| update(app, window, cx));
    });
}

/// Closes dropdown `kind` from inside its own window: the app forgets it, then its window
/// `popup_window` goes, once the current update has ended. The one way for a dropdown to close
/// itself: `popup_window` may be the main window it draws inside, and only this keeps that one.
///
/// CDXC:SessionLinks 2026-12-28 WHY: In Ghostex Flow a click on a row of the Links list quit the app every time (W1309), with no crash report: the list cleared its place in the main window and then removed "its" window, the main one, and the last workspace window going quits Ghostex. Dev servers had done the same. A dropdown's content never calls `remove_window` itself.
pub(crate) fn close_titlebar_popup_window(
    main_app: &gpui::WeakEntity<GhostexGpuiApp>,
    popup_window: gpui::AnyWindowHandle,
    kind: GpuiTitlebarPopupKind,
    view: Option<gpui::EntityId>,
    cx: &mut App,
) {
    let main_app = main_app.clone();
    cx.defer(move |cx| {
        let main_window = main_app
            .upgrade()
            .and_then(|app| app.read(cx).main_window_handle);
        let in_window = Some(popup_window) == main_window;
        run_in_main_app(&main_app, cx, |app, main_window, cx| {
            if in_window {
                // Only the dropdown that asked: a replacement opened since (a submenu, a menu
                // shown again in its place) stays open.
                if !app.in_window_popup_is(view, kind) {
                    return;
                }
                app.close_titlebar_popup_in_window(main_window, cx);
            }
            app.clear_gpui_titlebar_popup_from_window(kind, cx);
        });
        // A dropdown drawn inside the main window has no window of its own to remove.
        if !in_window {
            let _ = popup_window.update(cx, |_, window, _| window.remove_window());
        }
    });
}

impl Render for GpuiTitlebarPopupWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let _profile = crate::profiling::span(crate::profiling::Metric::PopupRender);
        div()
            .id("ghostex-gpui-titlebar-popup-window")
            .size_full()
            .overflow_hidden()
            .track_focus(&self.focus_handle)
            .key_context(TITLEBAR_DROPDOWN_KEY_CONTEXT)
            .on_action(cx.listener(|this, _: &TitlebarDropdownCancel, window, cx| {
                if this.dismiss_account_reset_menu(window, cx) {
                    cx.stop_propagation();
                    return;
                }
                this.close_from_popup_window(cx);
            }))
            .on_action(
                cx.listener(|this, action: &ToggleBrowserDevTools, _window, cx| {
                    let action = *action;
                    this.forward_to_main_window(Box::new(action), cx);
                }),
            )
            // On Linux a dropdown's own window has the keyboard, so the zoom keys come here.
            .on_action(cx.listener(|this, _: &ZoomInFocusedSurface, _window, cx| {
                this.forward_to_main_window(Box::new(ZoomInFocusedSurface), cx);
            }))
            .on_action(cx.listener(|this, _: &ZoomOutFocusedSurface, _window, cx| {
                this.forward_to_main_window(Box::new(ZoomOutFocusedSurface), cx);
            }))
            .on_action(cx.listener(|this, _: &ResetFocusedSurfaceZoom, _window, cx| {
                this.forward_to_main_window(Box::new(ResetFocusedSurfaceZoom), cx);
            }))
            .on_action(cx.listener(|this, _: &UseOlderPageDrawing, _window, cx| {
                this.forward_to_main_window(Box::new(UseOlderPageDrawing), cx);
            }))
            .on_action(cx.listener(|this, action: &OpenBrowserPaneHistory, _window, cx| {
                let action = *action;
                this.forward_to_main_window(Box::new(action), cx);
            }))
            .on_action(
                cx.listener(|this, action: &ShowBrowserPageSizeMenu, _window, cx| {
                    let action = *action;
                    this.forward_to_main_window(Box::new(action), cx);
                }),
            )
            .on_action(
                cx.listener(|this, action: &SetBrowserDeviceView, _window, cx| {
                    let action = *action;
                    this.forward_to_main_window(Box::new(action), cx);
                }),
            )
            .on_action(
                cx.listener(|this, action: &SetBrowserPageAppearance, _window, cx| {
                    let action = *action;
                    this.forward_to_main_window(Box::new(action), cx);
                }),
            )
            .on_action(
                cx.listener(|this, _: &OpenGpuiOpenTargetsModal, _window, cx| {
                    this.update_main_window(cx, |app, window, cx| {
                        app.open_gpui_app_modal_from_titlebar(
                            GpuiAppModalKind::OpenTargets,
                            window,
                            cx,
                        );
                    });
                }),
            )
            .on_action(
                cx.listener(|this, action: &OpenGpuiWorkspaceInTarget, _window, cx| {
                    let target_index = action.target_index as usize;
                    this.update_main_window(cx, move |app, window, cx| {
                        app.open_active_project_with_open_target_index(
                            target_index,
                            window,
                            cx,
                        );
                    });
                }),
            )
            // The Start menu's rows (project Actions, Global Actions, Configure), registered by the
            // menu's own file so no row can be left out (actions_menu_rows.rs).
            .map(|this| {
                on_start_menu_picks(
                    this,
                    cx.listener(|this, pick: &StartMenuPick, _window, cx| {
                        let pick = pick.clone();
                        this.update_main_window(cx, move |app, window, cx| {
                            app.run_start_menu_pick(pick, window, cx);
                        });
                    }),
                )
            })
            .on_action(
                cx.listener(|this, action: &LaunchGpuiExtension, _window, cx| {
                    let extension_id = action.extension_id.clone();
                    this.update_main_window(cx, move |app, main_window, cx| {
                        let Some(trigger_bounds) = app
                            .titlebar_popup_menu
                            .as_ref()
                            .filter(|state| state.kind == GpuiTitlebarPopupKind::Extensions)
                            .map(|state| state.trigger_bounds)
                        else {
                            return;
                        };
                        app.launch_extension_from_titlebar(
                            &extension_id,
                            trigger_bounds,
                            main_window,
                            cx,
                        );
                    });
                    this.close_from_popup_window(cx);
                }),
            )
            .on_action(
                cx.listener(|this, action: &ToggleGpuiExtensionPin, _window, cx| {
                    let extension_id = action.extension_id.clone();
                    let pinned = action.pinned;
                    this.update_main_window(cx, move |app, _window, cx| {
                        app.update_extension_pin(extension_id, pinned, cx);
                    });
                    this.close_from_popup_window(cx);
                }),
            )
            // The ⋯ menu's rows close it and then act, so a row that opens a popover of its own
            // (Commit's Git menu, Share) opens it on a cleared popup slot.
            .on_action(cx.listener(
                |this, action: &crate::app::render::workarea_header::header_pins::RunWorkareaHeaderSlot, _window, cx| {
                    let Some(slot) =
                        crate::app::render::workarea_header::header_pins::HeaderSlot::from_key(&action.slot)
                    else {
                        return;
                    };
                    this.close_from_popup_window(cx);
                    this.update_main_window(cx, move |app, main_window, cx| {
                        app.run_header_slot(slot, main_window, cx);
                    });
                },
            ))
            .on_action(cx.listener(
                |this, _: &crate::app::render::workarea_header::header_pins::CustomizeWorkareaHeaderButtons, _window, cx| {
                    this.close_from_popup_window(cx);
                    this.update_main_window(cx, |app, main_window, cx| {
                        app.open_gpui_settings_header_buttons(Some(main_window), cx);
                    });
                },
            ))
            .on_action(cx.listener(
                |this, action: &crate::app::render::workarea_header::header_pins::PinWorkareaHeaderSlot, _window, cx| {
                    let Some(slot) =
                        crate::app::render::workarea_header::header_pins::HeaderSlot::from_key(&action.slot)
                    else {
                        return;
                    };
                    let pinned = action.pinned;
                    this.update_main_window(cx, move |app, main_window, cx| {
                        app.pin_header_slot_from_menu(slot, pinned, main_window, cx);
                    });
                },
            ))
            .on_action(cx.listener(|this, _: &BrowseGpuiExtensions, _window, cx| {
                this.update_main_window(cx, |app, main_window, cx| {
                    app.open_gpui_settings_extensions_page(Some(main_window), cx);
                });
                this.close_from_popup_window(cx);
            }))
            .on_action(
                cx.listener(|this, action: &RunGpuiTitlebarGitMenuAction, _window, cx| {
                    let row_index = action.row_index as usize;
                    this.update_main_window(cx, move |app, _window, cx| {
                        app.run_gpui_titlebar_git_menu_row(row_index, cx);
                    });
                }),
            )
            .on_action(
                cx.listener(|this, _: &CopyGpuiTitlebarGitBranch, _window, cx| {
                    this.update_main_window(cx, |app, _window, cx| {
                        let Some(branch) = app
                            .titlebar_git_menu_state
                            .as_ref()
                            .and_then(|state| state.branch.clone())
                        else {
                            return;
                        };
                        gpui_copy_to_clipboard(ClipboardItem::new_string(branch), cx);
                    });
                }),
            )
            .on_action(
                cx.listener(|this, _: &OpenGpuiTitlebarGitCommitScreen, _window, cx| {
                    this.update_main_window(cx, |app, _window, cx| {
                        app.dispatch_gpui_titlebar_git_action_selector(
                            GpuiTitlebarGitMenuActionId::Commit.selector(),
                            cx,
                        );
                    });
                }),
            )
            .on_action(
                cx.listener(|this, _: &RunGpuiTitlebarGitRemoteSync, _window, cx| {
                    this.update_main_window(cx, |app, _window, cx| {
                        app.dispatch_gpui_titlebar_git_action_selector(
                            GpuiTitlebarGitMenuActionId::SyncRemote.selector(),
                            cx,
                        );
                    });
                }),
            )
            .on_action(
                cx.listener(|this, action: &TurnOffGpuiBroadcastMode, _window, cx| {
                    let stop_automatic = action.stop_automatic;
                    this.close_from_popup_window(cx);
                    this.update_main_window(cx, move |app, _main_window, cx| {
                        app.turn_off_broadcast_mode(stop_automatic, cx);
                    });
                }),
            )
            .on_action(
                cx.listener(|this, action: &RunGpuiTitlebarUpdates, _window, cx| {
                    let update_all = action.update_all;
                    this.update_main_window(cx, move |app, main_window, cx| {
                        app.run_gpui_titlebar_updates(update_all, Some(main_window), cx);
                    });
                    // Update all keeps the list open so its rows show their spinners.
                    if !update_all {
                        this.close_from_popup_window(cx);
                    }
                }),
            )
            .on_action(
                cx.listener(|this, action: &RunGpuiTitlebarUpdateItem, _window, cx| {
                    let id = action.id.clone();
                    this.update_main_window(cx, move |app, main_window, cx| {
                        app.run_gpui_titlebar_update_item(&id, main_window, cx);
                    });
                }),
            )
            .on_action(cx.listener(
                |this, action: &DismissGpuiTitlebarUpdateFailure, _window, cx| {
                    let (id, error) = (action.id.clone(), action.error.clone());
                    this.update_main_window(cx, move |app, _main_window, cx| {
                        app.dismiss_titlebar_update(&id, &error, cx);
                    });
                },
            ))
            .on_action(
                cx.listener(|this, action: &RunGpuiTitlebarHelpQuestion, _window, cx| {
                    let question_index = action.question_index as usize;
                    this.update_main_window(cx, move |app, _main_window, cx| {
                        app.run_gpui_titlebar_help_question(question_index, cx);
                    });
                    this.close_from_popup_window(cx);
                }),
            )
            .on_action(cx.listener(
                |this, action: &FocusGpuiTitlebarResourceSession, _window, cx| {
                    let session_id = action.session_id.clone();
                    this.update_main_window(cx, move |app, _window, cx| {
                        let _ = app.focus_gpui_titlebar_resource_session(&session_id, cx);
                    });
                },
            ))
            .on_action(
                cx.listener(|this, action: &OpenGpuiTitlebarResourceUrl, _window, cx| {
                    let url = action.url.clone();
                    this.update_main_window(cx, move |app, window, cx| {
                        app.open_gpui_browser_action_url(url, window, cx);
                    });
                }),
            )
            .on_action(
                cx.listener(|this, _: &SleepInactiveSessionsFromTitlebar, _window, cx| {
                    this.update_main_window(cx, |app, _window, cx| {
                        let _ = app.dispatch_gpui_workspace_sleep_inactive_sessions(cx);
                    });
                }),
            )
            .on_action(
                cx.listener(|this, _: &RestartGpuiGxserverFromTitlebar, _window, cx| {
                    this.update_main_window(cx, |app, _window, cx| {
                        app.stop_gpui_local_gxserver_from_titlebar(true, cx);
                    });
                }),
            )
            .child(match &self.content {
                GpuiTitlebarPopupContent::AccountUsage(panel) => panel.clone().into_any_element(),
                GpuiTitlebarPopupContent::Menu(menu) if self.in_window => {
                    menu.clone().into_any_element()
                }
                GpuiTitlebarPopupContent::Menu(menu) => {
                    fit_popup_window_to_menu(menu.clone().into_any_element())
                }
                GpuiTitlebarPopupContent::Reading(panel) => panel.clone().into_any_element(),
                GpuiTitlebarPopupContent::RemoteSites(panel) => panel.clone().into_any_element(),
                GpuiTitlebarPopupContent::CollabShare(panel) => panel.clone().into_any_element(),
                GpuiTitlebarPopupContent::Jobs(panel) => panel.clone().into_any_element(),
                GpuiTitlebarPopupContent::SessionLinks(panel) => panel.clone().into_any_element(),
            })
    }
}

/// A dropdown's menu, its window shrunk to the panel the menu drew.
///
/// CDXC:PlatformSupport 2026-11-16 WHY:
/// A dropdown's window is sized before it draws, from the menu's rows in logical pixels, but GPUI snaps each row, gap, padding and border to whole device pixels, rounding a half toward zero. At 2x (macOS) every length is exact; at a fractional Windows scale each 34px row loses about a pixel (42.5 to 42 at 125%), so the drawn panel ended short of its window and the window's blur, which DWM draws over the whole window, showed as a grey band under the panel, taller the more rows the menu had. The window now takes the height the panel was laid out at.
fn fit_popup_window_to_menu(menu: AnyElement) -> AnyElement {
    #[cfg(target_os = "windows")]
    {
        div()
            .size_full()
            .child(menu)
            .on_children_prepainted(|bounds, window, _cx| {
                let Some(panel) = bounds.first() else {
                    return;
                };
                let drawn = panel.bottom();
                let size = window.bounds().size;
                if drawn > px(0.0) && size.height - drawn > px(0.5) {
                    window.resize(gpui::size(size.width, drawn));
                }
            })
            .into_any_element()
    }
    #[cfg(not(target_os = "windows"))]
    menu
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum NotificationListRow {
    OfflineNotice,
    Heading { title: &'static str, spaced: bool },
    Item { item_index: usize, spaced: bool },
}

pub(crate) enum GpuiTitlebarReadingPanelState {
    Resources {
        machine_id: String,
        computer_name: String,
        target: Option<GpuiRemoteGxserverRequestTarget>,
        snapshot: Option<ServerResourcesSnapshot>,
        loading: bool,
        load_error: Option<String>,
        sort: resources::ResourcesSortMode,
        menu_open: bool,
        expanded_keys: HashSet<String>,
        more_agents_open: bool,
        row_statuses: HashMap<String, resources::ResourceRowStatus>,
        removed_ids: HashSet<String>,
        confirm_sleep_row: Option<String>,
        idle_sleeping: bool,
        toast: Option<String>,
        toast_epoch: u64,
    },
    Notifications {
        feed: crate::notification_feed::GpuiNotificationFeedState,
        /// The hovered row's key (`GpuiNotificationFeedItem::key`), unique across computers.
        hovered_id: Option<String>,
        /// Virtualized list state for the notification cards, headings, and offline notice.
        list_state: gpui::ListState,
        /// Flattened row descriptors rendered on demand by `list_state`.
        rows: Vec<NotificationListRow>,
        /// The zoom `list_state` measured the rows at.
        drawn_scale: f32,
    },
}

pub(crate) struct GpuiTitlebarReadingPanel {
    pub(super) main_app: gpui::WeakEntity<GhostexGpuiApp>,
    pub(super) scroll_handle: ScrollHandle,
    pub(super) state: GpuiTitlebarReadingPanelState,
}

impl GpuiTitlebarReadingPanel {
    /// CDXC:Resources 2026-09-07 DECISION:
    /// User: closing and reopening Resources must collapse all rows. Each new panel records only explicit expansions, so hidden sections cannot shift the initial collapse indexes.
    pub(crate) fn resources(
        main_app: gpui::WeakEntity<GhostexGpuiApp>,
        machine_id: String,
        computer_name: String,
        target: Option<GpuiRemoteGxserverRequestTarget>,
        cx: &mut gpui::Context<Self>,
    ) -> Self {
        let cached = cached_server_resources_snapshot(&machine_id);
        let mut panel = Self {
            main_app,
            scroll_handle: ScrollHandle::new(),
            state: GpuiTitlebarReadingPanelState::Resources {
                machine_id,
                computer_name,
                target,
                snapshot: cached,
                loading: true,
                load_error: None,
                sort: resources::ResourcesSortMode::Heaviest,
                menu_open: false,
                expanded_keys: HashSet::new(),
                more_agents_open: false,
                row_statuses: HashMap::new(),
                removed_ids: HashSet::new(),
                confirm_sleep_row: None,
                idle_sleeping: false,
                toast: None,
                toast_epoch: 0,
            },
        };
        panel.refresh_server_resources(false, cx);
        panel
    }

    pub(crate) fn dismiss_resources_menu(&mut self, cx: &mut gpui::Context<Self>) -> bool {
        if let GpuiTitlebarReadingPanelState::Resources { menu_open, .. } = &mut self.state
            && *menu_open
        {
            *menu_open = false;
            cx.notify();
            return true;
        }
        false
    }

    pub(super) fn close_popup(&self, window: &mut Window, cx: &mut gpui::Context<Self>) {
        let kind = match self.state {
            GpuiTitlebarReadingPanelState::Resources { .. } => GpuiTitlebarPopupKind::Resources,
            GpuiTitlebarReadingPanelState::Notifications { .. } => {
                GpuiTitlebarPopupKind::Notifications
            }
        };
        close_titlebar_popup_window(
            &self.main_app,
            gpui::Window::window_handle(window),
            kind,
            None,
            cx,
        );
    }
}

impl Render for GpuiTitlebarReadingPanel {
    fn render(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        self.sync_notifications_zoom();
        let content = match self.state {
            GpuiTitlebarReadingPanelState::Resources { .. } => {
                self.render_resources(cx).into_any_element()
            }
            GpuiTitlebarReadingPanelState::Notifications { .. } => {
                self.render_notifications(window, cx).into_any_element()
            }
        };
        super::popup_frame::popup_open_frame(
            resource_panel_frame(),
            content,
            false,
            cx.reduce_motion(),
        )
    }
}

pub(crate) fn format_gpui_resource_cpu_compact(cpu: f64) -> String {
    format!("{:.0}%", cpu.max(0.0).trunc())
}

pub(crate) fn format_gpui_resource_memory_compact(memory_mb: f64) -> String {
    let memory_mb = memory_mb.max(0.0);
    if memory_mb >= 1024.0 {
        let gb = (memory_mb / 1024.0 * 10.0).round() / 10.0;
        if gb.fract() == 0.0 {
            format!("{gb:.0} GB")
        } else {
            format!("{gb:.1} GB")
        }
    } else {
        format!("{memory_mb:.0} MB")
    }
}

pub(crate) fn resource_metric_chip(icon: &'static str, label: String, width: f32) -> AnyElement {
    resource_metric(width)
        .child(titlebar_svg_icon(
            icon,
            12.0,
            chrome_ink().opacity(0.62).into(),
        ))
        .child(label)
        .into_any_element()
}
