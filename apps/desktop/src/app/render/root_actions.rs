//! The app's action handlers, which the main window's root carries and the side panel's own
//! window (app/side_panel_window/) carries too, so a menu row or a shortcut pressed there reaches the
//! same handler as in the main window.

#![allow(unused_imports)]
use crate::app::actions::*;
use crate::app::claude_web::{
    AddGrokWebLogin, ManageClaudeWebAccounts, ManageGrokWebLogins, SelectClaudeWebAccount,
    SelectCodexWebAccount, SelectGrokWebLogin, SignOutClaudeWebAccount, SignOutCodexWebAccount,
};
use crate::app::consts::*;
use crate::app::helpers::*;
use crate::app::hotkeys::*;
use crate::app::model::*;
use crate::app::window::*;
use crate::*;
use gpui::ClipboardItem;
use gpui::Focusable as _;
use gpui::InteractiveElement as _;
use gpui::IntoElement;
use gpui::KeyDownEvent;
use gpui::MouseButton;
use gpui::MouseDownEvent;
use gpui::MouseMoveEvent;
use gpui::MouseUpEvent;
use gpui::ParentElement as _;
use gpui::Pixels;
use gpui::Render;
use gpui::Styled as _;
use gpui::Window;
use gpui::div;
use gpui::prelude::FluentBuilder as _;
use gpui::px;
use gpui::{CursorStyle, Decorations, ResizeEdge};
use gpui_component::WindowExt as _;
use gpui_component::h_flex;
use gpui_component::notification::Notification;
use gpui_component::v_flex;

impl GhostexGpuiApp {
    pub(crate) fn with_root_action_handlers(
        &self,
        root: gpui::Div,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::Div {
        root
            .on_action(cx.listener(|this, action: &crate::app::terminal_sync::gpui_engine_terminal_attachment::PickTerminalAttachmentKind, _, cx| {
                this.request_gpui_engine_terminal_attachment_paths_for_kind(action.target.clone(), action.runtime_session_id, Some(action.directories_only), cx);
            }))
            .on_action(cx.listener(|this, action: &crate::app::native_sidebar::actions::NativeSidebarAction, window, cx| {
                this.handle_native_sidebar_action(action, window, cx);
            }))
            .on_action(cx.listener(|this, _: &crate::app::actions::TryWebRuntimeDownloadAgain, _, cx| {
                this.try_web_runtime_download_again(cx);
            }))
            /*
            CDXC:ContextMenus 2026-10-01 WHY:
            The Files view's menus (`+` New Markdown/HTML/drawing/folder, the overflow menu, a row's right-click menu, the formatting bar's overflow) open over the main window and dispatch from whatever held focus there. With the files list floating in its drawer window, or focus left in a terminal or chat, that is not inside the Docs view, so the row fell back to the root handle and did nothing (New Markdown created no file, reported 2026-10-01). Like the sidebar's action it is handled here, where every menu row reaches.
            */
            .on_action(cx.listener(|this, action: &crate::app::native_docs::actions::NativeDocsAction, window, cx| {
                this.handle_native_docs_action(action, window, cx);
            }))
            // Cmd+Z undoes the chat list's last action while its notice shows and nothing was typed
            // since, before the focused text field sees it (native_sidebar/undo.rs).
            .capture_action(cx.listener(|this, _: &gpui_component::input::Undo, _window, cx| {
                if this.run_sidebar_undo(None, cx) {
                    cx.stop_propagation();
                }
            }))
            .on_action(cx.listener(|this, _: &OpenBrowserHistory, window, cx| {
                this.show_browser_history_popup(this.browser_tabs.focused_pane, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ReloadFocusedBrowser, _window, cx| {
                // Propagating lets the same chord reach its configured hotkey (primary+R renames a session) when the keyboard is not in a Browser pane.
                let ShellFocusTarget::BrowserPane(pane_id) = this.shell_focus else {
                    cx.propagate();
                    return;
                };
                this.perform_browser_toolbar_action(pane_id, BrowserToolbarAction::Reload, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenCommandPane, window, cx| {
                this.open_command_pane_from_keyboard(window, cx);
            }))
            .on_action(
                cx.listener(|this, action: &RunConfiguredGhostexHotkey, window, cx| {
                    if this.propagate_source_workarea_cef_configured_hotkey_passthrough(
                        action.action_id.as_str(),
                        cx,
                    ) {
                        return;
                    }
                    if !this.run_configured_ghostex_hotkey(&action.action_id, window, cx) {
                        cx.propagate();
                    }
                }),
            )
            .on_action(
                cx.listener(|this, _: &PasteIntoFocusedTerminal, window, cx| {
                    if this.propagate_renderer_edit_cef_hotkey_passthrough(cx)
                        || this.propagate_gpui_text_input_paste_passthrough(window, cx)
                    {
                        return;
                    }
                    if !this.paste_into_focused_terminal_from_clipboard(cx) {
                        cx.propagate();
                    }
                }),
            )
            .on_action(cx.listener(|this, _: &FindInFocusedTerminal, window, cx| {
                if this.propagate_source_workarea_cef_hotkey_passthrough(cx) {
                    return;
                }
                if this.start_find_in_focused_browser(window, cx) {
                    return;
                }
                if this.find_in_focused_view(window, cx) {
                    return;
                }
                if this.open_search_in_focused_chat(window, cx) {
                    return;
                }
                let _ = this.start_search_in_focused_terminal_surface(cx);
            }))
            .on_action(
                cx.listener(|this, _: &FindNextInFocusedBrowser, _window, cx| {
                    if this.propagate_source_workarea_cef_hotkey_passthrough(cx) {
                        return;
                    }
                    let ShellFocusTarget::BrowserPane(pane_id) = this.shell_focus else {
                        cx.propagate();
                        return;
                    };
                    let Some(tab_id) = this.browser_tabs.active_tab_id_for_pane(pane_id) else {
                        cx.propagate();
                        return;
                    };
                    if !this.perform_browser_find_navigation(tab_id, true, cx) {
                        cx.propagate();
                    }
                }),
            )
            .on_action(
                cx.listener(|this, _: &FindPreviousInFocusedBrowser, _window, cx| {
                    if this.propagate_source_workarea_cef_hotkey_passthrough(cx) {
                        return;
                    }
                    let ShellFocusTarget::BrowserPane(pane_id) = this.shell_focus else {
                        cx.propagate();
                        return;
                    };
                    let Some(tab_id) = this.browser_tabs.active_tab_id_for_pane(pane_id) else {
                        cx.propagate();
                        return;
                    };
                    if !this.perform_browser_find_navigation(tab_id, false, cx) {
                        cx.propagate();
                    }
                }),
            )
            .on_action(cx.listener(|this, _: &ZoomInFocusedSurface, _window, cx| {
                if !this.perform_focused_surface_zoom(GpuiFocusedSurfaceZoomCommand::In, cx) {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|this, _: &ZoomOutFocusedSurface, _window, cx| {
                if !this.perform_focused_surface_zoom(GpuiFocusedSurfaceZoomCommand::Out, cx) {
                    cx.propagate();
                }
            }))
            .on_action(
                cx.listener(|this, _: &ResetFocusedSurfaceZoom, _window, cx| {
                    if !this.perform_focused_surface_zoom(GpuiFocusedSurfaceZoomCommand::Reset, cx)
                    {
                        cx.propagate();
                    }
                }),
            )
            .on_action(cx.listener(|this, _: &TitlebarDropdownCancel, window, cx| {
                if this.titlebar_popup_menu.is_some() {
                    this.cancel_gpui_titlebar_popup(window, cx);
                } else if this.titlebar_extension_popup.is_some() {
                    this.close_titlebar_extension_popup(window, cx);
                } else {
                    cx.propagate();
                }
            }))
            .on_action(
                cx.listener(|this, _: &SleepInactiveSessionsFromTitlebar, _window, cx| {
                    let _ = this.dispatch_gpui_workspace_sleep_inactive_sessions(cx);
                }),
            )
            .on_action(
                cx.listener(|this, _: &StartGpuiGxserverFromTitlebar, _window, cx| {
                    this.start_gpui_local_gxserver_bootstrap(true, cx);
                }),
            )
            .on_action(
                cx.listener(|this, _: &StopGpuiGxserverFromTitlebar, _window, cx| {
                    this.stop_gpui_local_gxserver_from_titlebar(false, cx);
                }),
            )
            .on_action(
                cx.listener(|this, _: &RestartGpuiGxserverFromTitlebar, _window, cx| {
                    this.stop_gpui_local_gxserver_from_titlebar(true, cx);
                }),
            )
            .on_action(cx.listener(|this, _: &CloseFocusedSurface, window, cx| {
                if this.propagate_source_workarea_cef_hotkey_passthrough(cx) {
                    return;
                }
                this.close_focused_surface(window, cx);
            }))
            .on_action(
                cx.listener(|this, _: &CloseFocusedSurfaceMenuOnly, window, cx| {
                    this.close_focused_surface(window, cx);
                }),
            )
            .on_action(
                cx.listener(|this, _: &ToggleGpuiSidebarCollapsed, _window, cx| {
                    if this.propagate_source_workarea_cef_hotkey_passthrough(cx) {
                        return;
                    }
                    // With Claude on, showing the sidebar leaves Claude (app/claude_web/takeover.rs).
                    this.toggle_sidebar_from_user(cx);
                }),
            )
            .on_action(cx.listener(|this, _: &ToggleViewPanel, window, cx| {
                this.toggle_view_panel(window, cx);
            }))
            .on_action(cx.listener(|this, _: &SleepFocusedSession, _window, cx| {
                if this.propagate_source_workarea_cef_hotkey_passthrough(cx) {
                    return;
                }
                /*
                CDXC:FocusMode 2026-06-25-14:56:
                Option+Shift+S sleeps whichever terminal session owns shell focus. Command tabs use their native sleep mutation; Agents and companion sessions use the same scoped lifecycle request as their tab action.
                */
                if !this.sleep_focused_command_pane_session(cx)
                    && let Some(session_id) = this.focused_agents_or_companion_shell_session_id()
                    && let Some(pane_id) = this.agents_workspace.pane_id_for_session(session_id)
                {
                    let _ = this.sleep_agents_tabs_for_scope(
                        pane_id,
                        session_id,
                        AgentsWorkspaceTabSleepScope::Sleep,
                        cx,
                    );
                }
            }))
            .on_action(cx.listener(|this, _: &WakeFocusedSession, _window, cx| {
                /*
                CDXC:FocusMode 2026-06-25-15:01:
                Wake Focused Session has no default key, but the shared command palette and Hotkeys UI expose it. Keep the GPUI action unbound by default and route it only through the command-pane focused sleeping tab wake path.
                */
                this.wake_focused_command_pane_session(cx);
            }))
            .on_action(cx.listener(|this, _: &NewTerminalTab, window, cx| {
                if this.propagate_source_workarea_cef_hotkey_passthrough(cx) {
                    return;
                }
                this.add_terminal_placeholder_tab_from_hotkey(window, cx);
            }))
            .on_action(
                cx.listener(|this, _: &SplitFocusedTerminalRight, _window, cx| {
                    if this.propagate_source_workarea_cef_hotkey_passthrough(cx) {
                        return;
                    }
                    this.split_focused_terminal_from_hotkey(
                        FocusedTerminalSplitDirection::Right,
                        cx,
                    );
                }),
            )
            .on_action(
                cx.listener(|this, _: &SplitFocusedTerminalDown, _window, cx| {
                    if this.propagate_source_workarea_cef_hotkey_passthrough(cx) {
                        return;
                    }
                    this.split_focused_terminal_from_hotkey(
                        FocusedTerminalSplitDirection::Down,
                        cx,
                    );
                }),
            )
            .on_action(cx.listener(|this, _: &NewBrowserTab, window, cx| {
                if this.propagate_source_workarea_cef_hotkey_passthrough(cx) {
                    return;
                }
                this.add_browser_tab_from_hotkey(window, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleAgentsFocusMode, _window, cx| {
                if this.propagate_source_workarea_cef_hotkey_passthrough(cx) {
                    return;
                }
                this.toggle_agents_focus_mode(cx);
            }))
            .on_action(cx.listener(|this, _: &MergeAllTabs, _window, cx| {
                if this.propagate_source_workarea_cef_hotkey_passthrough(cx) {
                    return;
                }
                this.merge_all_agents_tabs_from_hotkey(cx);
            }))
            .on_action(cx.listener(|this, _: &SwitchAgentsWorkarea, window, cx| {
                this.switch_workarea_from_hotkey(TitlebarMode::Agents, window, cx);
            }))
            .on_action(cx.listener(|this, _: &SwitchSourceWorkarea, window, cx| {
                this.switch_workarea_from_hotkey(TitlebarMode::Source, window, cx);
            }))
            .on_action(cx.listener(|this, _: &SwitchBrowserWorkarea, window, cx| {
                this.switch_workarea_from_hotkey(TitlebarMode::Browser, window, cx);
            }))
            .on_action(cx.listener(|this, _: &SwitchKanbanWorkarea, window, cx| {
                this.switch_workarea_from_hotkey(TitlebarMode::Kanban, window, cx);
            }))
            .on_action(cx.listener(|this, _: &SwitchManageWorkarea, window, cx| {
                this.switch_workarea_from_hotkey(TitlebarMode::Manage, window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenGpuiHotkeysModal, window, cx| {
                this.open_gpui_app_modal_from_titlebar(GpuiAppModalKind::Hotkeys, window, cx);
            }))
            .on_action(
                cx.listener(|this, _: &OpenGpuiConfigureAgentsModal, window, cx| {
                    this.open_gpui_app_modal_from_titlebar(
                        GpuiAppModalKind::ConfigureAgents,
                        window,
                        cx,
                    );
                }),
            )
            .on_action(
                cx.listener(|this, _: &OpenGpuiConfigureActionsModal, window, cx| {
                    this.open_gpui_settings_actions_modal_from_titlebar(window, cx);
                }),
            )
            .on_action(
                cx.listener(|this, _: &OpenGpuiOpenTargetsModal, window, cx| {
                    this.open_gpui_app_modal_from_titlebar(
                        GpuiAppModalKind::OpenTargets,
                        window,
                        cx,
                    );
                }),
            )
            .on_action(
                cx.listener(|this, action: &OpenGpuiWorkspaceInTarget, window, cx| {
                    this.open_active_project_with_open_target_index(
                        action.target_index as usize,
                        window,
                        cx,
                    );
                }),
            )
            .on_action(
                cx.listener(|this, action: &SelectGpuiTitlebarMode, window, cx| {
                    this.select_titlebar_mode_from_menu(action.mode_index, window, cx);
                }),
            )
            .on_action(
                cx.listener(|this, action: &OpenGpuiViewTab, window, cx| {
                    if let Some(mode) = this.view_tab_mode_for_index(action.mode_index) {
                        this.open_view_tab(mode, window, cx);
                    }
                }),
            )
            .on_action(
                cx.listener(|this, _: &OpenNewBrowserTabFromViewMenu, window, cx| {
                    this.open_new_browser_tab_from_view_menu(window, cx);
                }),
            )
            .on_action(
                cx.listener(|this, action: &ToggleGpuiViewStripTabPinned, _window, cx| {
                    let key = match action.browser_tab_id {
                        Some(tab_id) => Some(ViewStripTabKey::Browser(BrowserTabId(tab_id))),
                        None => this
                            .view_tab_mode_for_index(action.mode_index)
                            .map(ViewStripTabKey::View),
                    };
                    if let Some(key) = key {
                        this.toggle_view_strip_tab_pinned(key, cx);
                    }
                }),
            )
            .on_action(
                cx.listener(|this, action: &CloseGpuiViewTab, window, cx| {
                    if let Some(mode) = this.view_tab_mode_for_index(action.mode_index) {
                        this.close_view_tab(mode, window, cx);
                    }
                }),
            )
            .on_action(
                cx.listener(|this, action: &BringBackGpuiSideChatTab, _window, cx| {
                    this.invoke_side_chat_tab_action(
                        SideChatTabId(action.tab_id),
                        "bringBackSideChat",
                        cx,
                    );
                }),
            )
            .on_action(
                cx.listener(|this, action: &DeleteGpuiSideChatTab, _window, cx| {
                    this.invoke_side_chat_tab_action(
                        SideChatTabId(action.tab_id),
                        "deleteSideChat",
                        cx,
                    );
                }),
            )
            .on_action(
                cx.listener(|this, action: &CloseGpuiSideChatTab, window, cx| {
                    this.close_side_chat_tab(SideChatTabId(action.tab_id), window, cx);
                }),
            )
            .on_action(
                cx.listener(|this, action: &PopOutGpuiViewTab, _window, cx| {
                    if let Some(mode) = this.view_tab_mode_for_index(action.mode_index) {
                        this.pop_out_view(mode, cx);
                    }
                }),
            )
            .on_action(
                cx.listener(|this, _: &ToggleGpuiViewPanelMaximized, _window, cx| {
                    this.toggle_view_panel_maximized(cx);
                }),
            )
            .on_action(
                cx.listener(|this, action: &ToggleGpuiViewProjectScope, _window, cx| {
                    this.toggle_view_project_scope(action.mode_index, cx);
                }),
            )
            .on_action(
                cx.listener(|this, action: &ToggleGpuiViewSpaceScope, _window, cx| {
                    this.toggle_view_space_scope(action.mode_index, &action.space_key, cx);
                }),
            )
            .on_action(
                cx.listener(|this, action: &ShowGpuiHiddenViewHere, window, cx| {
                    this.show_hidden_view_here(action.mode_index, window, cx);
                }),
            )
            .on_action(
                cx.listener(|this, action: &OpenGpuiViewScopeSettings, window, cx| {
                    this.open_view_scope_settings(action.mode_index, window, cx);
                }),
            )
            .on_action(
                cx.listener(|this, action: &ReloadGpuiTitlebarView, window, cx| {
                    if let Some(mode) = this.titlebar_view_mode_for_index(action.mode_index) {
                        this.reload_titlebar_view(mode, window, cx);
                    }
                }),
            )
            .on_action(
                cx.listener(|this, action: &SleepGpuiTitlebarView, _window, cx| {
                    if let Some(mode) = this.titlebar_view_mode_for_index(action.mode_index) {
                        this.sleep_titlebar_view(mode, cx);
                    }
                }),
            )
            .map(|this| {
                crate::app::titlebar::actions_menu_rows::on_start_menu_picks(
                    this,
                    cx.listener(|this, pick: &crate::app::titlebar::actions_menu_rows::StartMenuPick, window, cx| {
                        this.run_start_menu_pick(pick.clone(), window, cx);
                    }),
                )
            })
            .on_action(
                cx.listener(|this, action: &RunGpuiTitlebarGitMenuAction, _window, cx| {
                    this.run_gpui_titlebar_git_menu_row(action.row_index as usize, cx);
                }),
            )
            .on_action(
                cx.listener(|this, _: &CopyGpuiTitlebarGitBranch, _window, cx| {
                    let Some(branch) = this
                        .titlebar_git_menu_state
                        .as_ref()
                        .and_then(|state| state.branch.clone())
                    else {
                        return;
                    };
                    gpui_copy_to_clipboard(ClipboardItem::new_string(branch), cx);
                }),
            )
            .on_action(
                cx.listener(|this, _: &OpenGpuiTitlebarGitCommitScreen, _window, cx| {
                    this.dispatch_gpui_titlebar_git_action_selector(
                        GpuiTitlebarGitMenuActionId::Commit.selector(),
                        cx,
                    );
                }),
            )
            .on_action(
                cx.listener(|this, _: &RunGpuiTitlebarGitRemoteSync, _window, cx| {
                    this.dispatch_gpui_titlebar_git_action_selector(
                        GpuiTitlebarGitMenuActionId::SyncRemote.selector(),
                        cx,
                    );
                }),
            )
            .on_action(
                cx.listener(|this, action: &StartGpuiKeepAwakePeriod, window, cx| {
                    let Some(duration_minutes) =
                        shared_settings::SharedKeepAwakeDurationMinutes::from_minutes(
                            action.duration_minutes,
                        )
                    else {
                        return;
                    };
                    this.start_gpui_keep_awake_period(duration_minutes, window, cx);
                }),
            )
            .on_action(cx.listener(|this, _: &StopGpuiKeepAwake, _window, cx| {
                this.stop_gpui_keep_awake_from_titlebar(cx);
            }))
            .on_action(
                cx.listener(|this, _: &OpenGpuiPowerSettingsModal, window, cx| {
                    this.open_gpui_power_settings_modal_from_titlebar(window, cx);
                }),
            )
            .on_action(
                cx.listener(|this, _: &OpenGpuiCommandPaletteModal, window, cx| {
                    this.open_gpui_app_modal_from_titlebar(
                        GpuiAppModalKind::CommandPalette,
                        window,
                        cx,
                    );
                }),
            )
            .on_action(cx.listener(|this, action: &crate::app::project_views::ProjectViewCommand, window, cx| { this.project_view_command(action, window, cx); }))
            .on_action(cx.listener(|this, _: &OpenGpuiExtensionsModal, window, cx| {
                /*
                CDXC:Titlebar 2026-08-13:
                GPUI popup menu dispatches through the main window's rendered
                action tree. Handle Extensions on that tree, alongside the
                other titlebar menu actions, so right-click selection opens
                the explicit Settings > Extensions route instead of relying
                on an app-global fallback that this window dispatch may
                never reach.
                */
                this.open_gpui_settings_extensions_page(Some(window), cx);
            }))
            .on_action(cx.listener(|this, action: &ToggleGpuiExtensionPin, _window, cx| {
                this.update_extension_pin(action.extension_id.clone(), action.pinned, cx);
            }))
            // A header control's right-click Unpin (render/workarea_header/header_pins.rs).
            .on_action(cx.listener(
                |this, action: &crate::app::render::workarea_header::header_pins::PinWorkareaHeaderSlot, _window, cx| {
                    if let Some(slot) =
                        crate::app::render::workarea_header::header_pins::HeaderSlot::from_key(&action.slot)
                    {
                        this.set_header_slot_pinned(slot, action.pinned, cx);
                    }
                },
            ))
            .on_action(cx.listener(|this, action: &DisableGpuiExtension, _window, cx| {
                this.disable_extension(action.extension_id.clone(), cx);
            }))
            .on_action(cx.listener(|this, _: &OpenGpuiAccountsModal, window, cx| {
                this.open_gpui_settings_accounts_page(Some(window), cx);
            }))
            .on_action(
                cx.listener(|this, _: &OpenGpuiPreviousSessionsModal, window, cx| {
                    this.open_gpui_app_modal_from_titlebar(
                        GpuiAppModalKind::PreviousSessions,
                        window,
                        cx,
                    );
                }),
            )
            .on_action(cx.listener(|this, _: &OpenGpuiAgentsHubModal, window, cx| {
                this.open_gpui_app_modal_from_titlebar(GpuiAppModalKind::AgentsHub, window, cx);
            }))
            .on_action(
                cx.listener(|this, action: &NewTerminalTabInPane, _window, cx| {
                    this.add_agents_registered_terminal_tab(WorkspacePaneId(action.pane_id), cx);
                }),
            )
            .on_action(cx.listener(
                |this, action: &SplitPaneRightWithNewTerminal, _window, cx| {
                    this.split_agents_registered_terminal_right(
                        WorkspacePaneId(action.pane_id),
                        cx,
                    );
                },
            ))
            .on_action(cx.listener(
                |this, action: &SplitPaneBelowWithNewTerminal, _window, cx| {
                    this.split_agents_registered_terminal_below(
                        WorkspacePaneId(action.pane_id),
                        cx,
                    );
                },
            ))
            .on_action(
                cx.listener(|this, action: &RotateAgentsPanesForPane, _window, cx| {
                    this.rotate_agents_panes_for_pane(WorkspacePaneId(action.pane_id), cx);
                }),
            )
            .on_action(cx.listener(
                |this, action: &AppendFullWidthTerminalRowForPane, _window, cx| {
                    this.append_agents_registered_terminal_bottom_row(
                        WorkspacePaneId(action.pane_id),
                        cx,
                    );
                },
            ))
            .on_action(
                cx.listener(|this, action: &MergeAllTabsForPane, _window, cx| {
                    this.merge_all_agents_tabs_for_pane(WorkspacePaneId(action.pane_id), cx);
                }),
            )
            .on_action(cx.listener(|this, action: &CloseAgentsPane, _window, cx| {
                this.close_agents_pane(WorkspacePaneId(action.pane_id), cx);
            }))
            .on_action(cx.listener(
                |this, action: &crate::app::actions::OpenAgentsPaneInNewWindow, _window, cx| {
                    if let Some(session_id) = this
                        .agents_workspace
                        .find_leaf(WorkspacePaneId(action.pane_id))
                        .and_then(|leaf| leaf.tab_group.active_session_id())
                    {
                        this.open_session_popup_for_shell(session_id, cx);
                    }
                },
            ))
            .on_action(
                cx.listener(|this, action: &ToggleFocusModeForPane, _window, cx| {
                    this.toggle_agents_focus_mode_for_pane(WorkspacePaneId(action.pane_id), cx);
                }),
            )
            .on_action(
                cx.listener(|this, action: &SelectAgentsWorkspaceTab, _window, cx| {
                    this.select_agents_tab_from_action(
                        WorkspacePaneId(action.pane_id),
                        TerminalSessionId(action.session_id),
                        cx,
                    );
                }),
            )
            .on_action(
                cx.listener(|this, action: &CloseAgentsWorkspaceTab, _window, cx| {
                    this.close_agents_tab_from_action(
                        WorkspacePaneId(action.pane_id),
                        TerminalSessionId(action.session_id),
                        cx,
                    );
                }),
            )
            .on_action(cx.listener(
                |this, action: &CloseAgentsWorkspaceTabsByScope, _window, cx| {
                    this.close_agents_tabs_for_scope_from_action(
                        WorkspacePaneId(action.pane_id),
                        TerminalSessionId(action.session_id),
                        action.scope,
                        cx,
                    );
                },
            ))
            .on_action(cx.listener(
                |this, action: &SleepAgentsWorkspaceTabsByScope, _window, cx| {
                    this.sleep_agents_tabs_for_scope_from_action(
                        WorkspacePaneId(action.pane_id),
                        TerminalSessionId(action.session_id),
                        action.scope,
                        cx,
                    );
                },
            ))
            .on_action(
                cx.listener(|this, action: &RenameAgentsWorkspaceTab, _window, cx| {
                    this.open_gpui_rename_session_modal_for_agents_tab(
                        TerminalSessionId(action.session_id),
                        cx,
                    );
                }),
            )
            .on_action(
                cx.listener(|this, action: &FocusAgentsWorkspaceTab, _window, cx| {
                    this.toggle_agents_focus_mode_for_tab_from_action(
                        WorkspacePaneId(action.pane_id),
                        TerminalSessionId(action.session_id),
                        cx,
                    );
                }),
            )
            .on_action(
                cx.listener(|this, action: &ForkAgentsWorkspaceTab, _window, cx| {
                    let _ = this.dispatch_gpui_workspace_terminal_runtime_action(
                        "forkSession",
                        TerminalSessionId(action.session_id),
                        cx,
                    );
                }),
            )
            .on_action(
                cx.listener(|this, action: &ReloadAgentsWorkspaceTab, _window, cx| {
                    let _ = this.dispatch_gpui_workspace_terminal_runtime_action(
                        "fullReloadSession",
                        TerminalSessionId(action.session_id),
                        cx,
                    );
                }),
            )
            .on_action(
                cx.listener(|this, action: &SetVoiceAgentCallMode, _window, cx| {
                    this.set_voice_agent_call_mode(action.push_to_talk, cx);
                }),
            )
            .on_action(
                cx.listener(|this, action: &ClaudeCloudMenuPicked, _window, cx| {
                    this.run_claude_cloud_menu_pick(action, cx);
                }),
            )
            .on_action(cx.listener(|this, action: &CloudBoxMenuPicked, _window, cx| {
                this.run_cloud_box_menu_pick(action, cx);
            }))
            .on_action(cx.listener(|this, _: &VoiceCallAllSessions, _window, cx| {
                this.voice_call_all_sessions(cx);
            }))
            .on_action(
                cx.listener(|this, action: &VoiceCallAboutSession, window, cx| {
                    let key = ghostex_gx_core::SessionKey {
                        machine: action.remote_machine.clone().map_or(
                            ghostex_gx_core::MachineId::Local,
                            ghostex_gx_core::MachineId::Remote,
                        ),
                        project_id: action.project_id.clone(),
                        session_id: action.session_id.clone(),
                    };
                    if let Some(target) = this.voice_call_target_for(key) {
                        if action.gbot {
                            this.call_gbot_about(target, window, cx);
                        } else {
                            this.voice_call_about(target, window, cx);
                        }
                    }
                }),
            )
            .on_action(
                cx.listener(|this, action: &SetVoiceAgentSpeed, _window, cx| {
                    this.set_voice_agent_speed(f32::from(action.hundredths) / 100.0, cx);
                }),
            )
            .on_action(cx.listener(|_, action: &CopyVoiceAgentText, _window, cx| {
                gpui_copy_to_clipboard(ClipboardItem::new_string(action.text.clone()), cx);
            }))
            .on_action(cx.listener(
                |this, action: &SetBrowserDeviceView, _window, cx| {
                    this.set_browser_device_view_for_pane(
                        BrowserPaneId(action.pane_id),
                        action.device_view,
                        cx,
                    );
                },
            ))
            .on_action(cx.listener(
                |this, action: &SetBrowserPageAppearance, window, cx| {
                    if let Err(error) = cef::set_browser_page_appearance(action.appearance) {
                        window.push_notification(
                            Notification::error(format!("Could not save browser appearance: {error}")),
                            cx,
                        );
                    }
                    this.refresh_browser_pane_backgrounds(cx);
                    cx.notify();
                },
            ))
            .on_action(
                cx.listener(|this, action: &NewBrowserTabInPane, window, cx| {
                    this.add_browser_tab_in_pane_from_action(
                        BrowserPaneId(action.pane_id),
                        window,
                        cx,
                    );
                }),
            )
            .on_action(cx.listener(
                |this, action: &SplitBrowserPaneRightWithBrowserTab, window, cx| {
                    this.split_browser_pane_with_new_tab_from_action(
                        BrowserPaneId(action.pane_id),
                        WorkspaceDropZone::Right,
                        window,
                        cx,
                    );
                },
            ))
            .on_action(cx.listener(
                |this, action: &SplitBrowserPaneBelowWithBrowserTab, window, cx| {
                    this.split_browser_pane_with_new_tab_from_action(
                        BrowserPaneId(action.pane_id),
                        WorkspaceDropZone::Bottom,
                        window,
                        cx,
                    );
                },
            ))
            .on_action(
                cx.listener(|this, action: &SelectBrowserTabInPane, window, cx| {
                    this.select_browser_tab_from_action(
                        BrowserPaneId(action.pane_id),
                        BrowserTabId(action.tab_id),
                        window,
                        cx,
                    );
                }),
            )
            .on_action(
                cx.listener(|this, action: &CloseBrowserTabInPane, window, cx| {
                    this.close_browser_tab_from_action(
                        BrowserPaneId(action.pane_id),
                        BrowserTabId(action.tab_id),
                        window,
                        cx,
                    );
                }),
            )
            .on_action(
                cx.listener(|this, action: &DuplicateBrowserTab, window, cx| {
                    this.duplicate_browser_tab(
                        BrowserPaneId(action.pane_id),
                        BrowserTabId(action.tab_id),
                        window,
                        cx,
                    );
                }),
            )
            .on_action(
                cx.listener(|this, action: &ReopenClosedBrowserTab, window, cx| {
                    this.reopen_closed_browser_tab(
                        BrowserPaneId(action.pane_id),
                        BrowserTabId(action.tab_id),
                        window,
                        cx,
                    );
                }),
            )
            .on_action(cx.listener(|this, action: &PopOutBrowserTab, _window, cx| {
                this.pop_out_browser_tab(BrowserTabId(action.tab_id), cx);
            }))
            .on_action(
                cx.listener(|this, action: &ToggleBrowserTabMuted, _window, cx| {
                    this.toggle_browser_tab_muted(BrowserTabId(action.tab_id), cx);
                }),
            )
            .on_action(cx.listener(|this, action: &SleepBrowserTabInPane, _window, cx| {
                this.sleep_browser_tab_from_action(
                    BrowserPaneId(action.pane_id),
                    BrowserTabId(action.tab_id),
                    cx,
                );
            }))
            .on_action(cx.listener(|this, _: &ToggleAnnotate, window, cx| {
                // In Flow this page is Classic's, behind it.
                if this.active_mode == TitlebarMode::Browser && !this.islands_on() {
                    this.run_browser_feedback_tool_from_toolbar(
                        this.browser_tabs.focused_pane,
                        window,
                        cx,
                    );
                }
            }))
            .on_action(cx.listener(|this, _: &RunBrowserFeedbackTool, window, cx| {
                this.run_browser_feedback_tool_from_toolbar(
                    this.browser_tabs.focused_pane,
                    window,
                    cx,
                );
            }))
            .on_action(cx.listener(|this, _: &ResetBrowserZoom, window, cx| {
                this.reset_browser_zoom_from_toolbar(this.browser_tabs.focused_pane, window, cx);
            }))
            .on_action(
                cx.listener(|this, action: &ToggleBrowserDevTools, window, cx| {
                    this.toggle_browser_devtools_from_toolbar(
                        BrowserPaneId(action.pane_id),
                        window,
                        cx,
                    );
                }),
            )
            .on_action(cx.listener(|this, _: &UseOlderPageDrawing, _window, cx| {
                this.confirm_older_page_drawing(cx);
            }))
            .on_action(cx.listener(|this, action: &OpenBrowserPaneHistory, window, cx| {
                this.show_browser_history_popup(BrowserPaneId(action.pane_id), window, cx);
            }))
            .on_action(
                cx.listener(|this, action: &ShowBrowserPageSizeMenu, window, cx| {
                    // No trigger bounds: the ⋯ button's prepaint opens it under itself
                    // (render_browser_pane_actions_button).
                    this.set_gpui_titlebar_popup_open(
                        GpuiTitlebarPopupKind::BrowserDeviceView(BrowserPaneId(action.pane_id)),
                        true,
                        None,
                        window,
                        cx,
                    );
                }),
            )
            .on_action(
                cx.listener(|this, action: &SelectClaudeWebAccount, _window, cx| {
                    this.select_claude_web_account(&action.account_id, cx);
                }),
            )
            .on_action(cx.listener(|this, _: &SignOutClaudeWebAccount, _window, cx| {
                this.sign_out_claude_web_account(cx);
            }))
            .on_action(cx.listener(|this, _: &ManageClaudeWebAccounts, _window, cx| {
                this.open_gpui_settings_tab_from_new_thread_picker("accounts", cx);
            }))
            .on_action(
                cx.listener(|this, action: &SelectCodexWebAccount, _window, cx| {
                    this.select_codex_web_account(&action.account_id, cx);
                }),
            )
            .on_action(cx.listener(|this, _: &SignOutCodexWebAccount, _window, cx| {
                this.sign_out_codex_web_account(cx);
            }))
            .on_action(cx.listener(|this, action: &SelectGrokWebLogin, _window, cx| {
                this.select_grok_web_login(&action.login_id, cx);
            }))
            .on_action(cx.listener(|this, _: &AddGrokWebLogin, _window, cx| {
                this.add_grok_web_login(cx);
            }))
            .on_action(cx.listener(|this, _: &ManageGrokWebLogins, _window, cx| {
                this.manage_grok_web_logins(cx);
            }))
            .on_action(
                cx.listener(|this, action: &SelectBrowserProfile, window, cx| {
                    this.select_browser_profile_from_menu(
                        BrowserPaneId(action.pane_id),
                        BrowserProfileId(action.profile_id),
                        window,
                        cx,
                    );
                }),
            )
            .on_action(cx.listener(|this, _: &ModifyBrowserProfiles, _window, cx| {
                this.open_browser_profiles_settings(cx);
            }))
            .on_action(
                cx.listener(|this, action: &CreateBrowserProfile, window, cx| {
                    this.create_browser_profile_from_menu(
                        BrowserPaneId(action.pane_id),
                        window,
                        cx,
                    );
                }),
            )
            .on_action(
                cx.listener(|this, action: &CloseCommandPaneTabsByScope, _window, cx| {
                    this.close_command_pane_tabs_for_scope_from_action(
                        CommandPaneGroupId(action.group_id),
                        CommandSessionId(action.session_id),
                        action.scope,
                        cx,
                    );
                }),
            )
            .on_action(
                cx.listener(|this, action: &SleepCommandPaneTabsByScope, _window, cx| {
                    this.sleep_command_pane_tabs_for_scope_from_action(
                        CommandPaneGroupId(action.group_id),
                        CommandSessionId(action.session_id),
                        action.scope,
                        cx,
                    );
                }),
            )
            .on_action(
                cx.listener(|this, action: &RenameCommandPaneTab, _window, cx| {
                    this.open_gpui_rename_session_modal_for_command_pane_tab(
                        CommandPaneGroupId(action.group_id),
                        CommandSessionId(action.session_id),
                        cx,
                    );
                }),
            )
            .on_action(
                cx.listener(|this, action: &DelayedSendCommandPaneTab, window, cx| {
                    this.open_gpui_delayed_send_modal_for_command_pane_tab(
                        CommandPaneGroupId(action.group_id),
                        CommandSessionId(action.session_id),
                        window,
                        cx,
                    );
                }),
            )
            .on_action(cx.listener(
                |this, action: &ToggleCloseAfterDoneCommandPaneTab, _window, cx| {
                    this.toggle_gpui_command_close_after_done_for_command_pane_tab(
                        CommandPaneGroupId(action.group_id),
                        CommandSessionId(action.session_id),
                        cx,
                    );
                },
            ))
            .on_action(
                cx.listener(|this, action: &FocusCommandPaneTab, _window, cx| {
                    this.toggle_command_pane_focus_mode_for_tab(
                        CommandPaneGroupId(action.group_id),
                        CommandSessionId(action.session_id),
                        cx,
                    );
                }),
            )
            .on_action(cx.listener(|this, _: &FocusWorkspaceLeft, window, cx| {
                this.focus_workspace_direction(WorkspaceFocusDirection::Left, window, cx);
            }))
            .on_action(cx.listener(|this, _: &FocusWorkspaceUp, window, cx| {
                if this.propagate_source_workarea_cef_hotkey_passthrough(cx) {
                    return;
                }
                this.focus_workspace_direction(WorkspaceFocusDirection::Up, window, cx);
            }))
            .on_action(cx.listener(|this, _: &FocusWorkspaceRight, window, cx| {
                this.focus_workspace_direction(WorkspaceFocusDirection::Right, window, cx);
            }))
            .on_action(cx.listener(|this, _: &FocusWorkspaceDown, window, cx| {
                if this.propagate_source_workarea_cef_hotkey_passthrough(cx) {
                    return;
                }
                this.focus_workspace_direction(WorkspaceFocusDirection::Down, window, cx);
            }))
    }
}
