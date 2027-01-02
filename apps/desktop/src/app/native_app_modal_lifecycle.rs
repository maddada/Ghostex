//! One open, fit, deliver, and close path for every native GPUI app modal.
//!
//! CDXC:AppModal 2026-09-15 WHY:
//! The React app modals share one reusable CEF child window (`open_gpui_app_modal_window_inner`).
//! The native GPUI modals share this path instead: one borderless child window centered on the
//! main window, opened at the modal's first-frame estimate and then sized by the modal's own
//! layout, with the app holding a single `NativeAppModal` so the "one app modal at a time" rule
//! spans both hosts. Every native modal's window root is a gpui-component `Root` because its text
//! inputs read the window root as one while painting.
//! SEE-ALSO: apps/desktop/src/app/window/native_modal_kit/ (chrome and controls), apps/desktop/src/app/modals/modal_window.rs (the React host launcher that closes a native modal when it opens).
use crate::app::core::*;
use crate::app::helpers::frozen_glass::*;
use crate::app::helpers::theme_roles::*;
use crate::app::helpers::titlebar::chrome_colors::*;
use crate::app::helpers::window_glass::*;
use crate::app::model::app_modal_kind::*;
use crate::app::model::command_pane_focus_return::*;
use crate::app::remote_conn::app_update::UpdateQuestion;
use crate::app::window::modal_window_frame::*;
use crate::app::window::native_modal_kit::palette::*;
use crate::app::window::native_modal_kit::shell::*;
use crate::app::window::toast::*;
use crate::gpui_platform_window_app_id;
use crate::gpui_platform_window_icon;
use crate::prelude::*;
use crate::shared_settings;
use gpui::{AnyEntity, WindowHandle};
use gpui_component::Root;
use std::cell::RefCell;
use std::rc::Rc;

pub(crate) struct NativeAppModal {
    pub(crate) kind: GpuiAppModalKind,
    pub(crate) window: WindowHandle<Root>,
    pub(crate) view: AnyEntity,
}

/// A modal's window as `Root` draws it: `view` in its frame, on a card with what is frozen behind it
/// for a `card`.
pub(crate) fn modal_root<V: ModalCornerClose>(
    view: gpui::Entity<V>,
    palette: ModalPalette,
    follows_moves: bool,
    card: Option<Option<FrozenGlass>>,
    window: &mut Window,
    cx: &mut gpui::Context<Root>,
) -> Root {
    let frame = cx.new(|cx| {
        cx.observe_window_activation(window, |_, window, cx| {
            if window.is_window_active() {
                crate::app::workspace_windows::schedule_release_all_popups_held_for_return(cx);
            }
        })
        .detach();
        if follows_moves && let Some(follow) = ModalWindowFrame::follow_window_moves(window, cx) {
            follow.detach();
        }
        let frame = ModalWindowFrame::new(view, palette);
        match card {
            Some(frozen) => frame.on_card(frozen),
            None => frame,
        }
    });
    Root::new(frame, window, cx)
        .bordered(false)
        .bg(gpui::transparent_black())
}

impl GhostexGpuiApp {
    /// The modal palette for the current appearance and sidebar theme, frosted under window glass,
    /// where the modal's window blurs what is behind it (`open_native_app_modal`).
    pub(crate) fn gpui_native_modal_palette(&self) -> ModalPalette {
        let palette = self.gpui_native_modal_solid_palette();
        if !window_glass_active() {
            return palette;
        }
        palette.frosted_dialog(frosted_panel_fill(palette.surface.into()).into())
    }

    /// The palette of a dialog whose window frame draws its background (Send Bug / Feedback, Add
    /// Project, Rename and the like, `GpuiAppModalKind::on_card`).
    pub(crate) fn gpui_native_dialog_palette(&self) -> ModalPalette {
        let palette = self.gpui_native_modal_solid_palette();
        if !window_glass_active() {
            return palette;
        }
        palette.on_card()
    }

    /// The palette of the notice window (window/notice_modal.rs) and the Docs and Canvas dialogs:
    /// under glass the cards' look (`ModalPalette::notice_on_glass`, `card_glass`);
    /// glass off, the solid dialog palette.
    pub(crate) fn gpui_native_notice_palette(&self) -> ModalPalette {
        let palette = self.gpui_native_modal_solid_palette();
        if !window_glass_active() {
            return palette;
        }
        palette.notice_on_glass()
    }

    /// The palette of a large panel (Settings and its pages, the Agents Hub, the New Thread
    /// picker): the dialogs' frost and washes over the panel tint (`frosted_panel_fill`).
    pub(crate) fn gpui_native_panel_palette(&self) -> ModalPalette {
        let palette = self.gpui_native_modal_solid_palette();
        if !window_glass_active() {
            return palette;
        }
        palette.frosted_dialog(frosted_panel_fill(palette.surface.into()).into())
    }

    /// The modal palette for the current appearance and sidebar theme with glass off: uses the
    /// theme's elevated modal/menu surface rather than raw near-black `titlebar_background`.
    fn gpui_native_modal_solid_palette(&self) -> ModalPalette {
        let settings = shared_settings::shared_sidebar_settings_snapshot();
        ModalPalette::resolve(
            CHROME_LIGHT_APPEARANCE.load(std::sync::atomic::Ordering::Relaxed),
            settings
                .object()
                .get("sidebarTheme")
                .and_then(serde_json::Value::as_str),
        )
        .tinted(modal_surface_background().into())
        .with_theme_roles()
    }

    /// Opens `kind` as a native window whose content is built by `build`.
    /// Replaces any open app modal, React or native; Settings (every Settings page kind) opens in
    /// a slot of its own (`settings_window`), which only another Settings open replaces.
    pub(crate) fn open_native_app_modal<V: ModalCornerClose>(
        &mut self,
        kind: GpuiAppModalKind,
        width: f32,
        initial_height: f32,
        build: impl FnOnce(&mut Window, &mut App) -> Entity<V>,
        cx: &mut gpui::Context<Self>,
    ) {
        let settings = kind.uses_settings_slot();
        self.clear_way_for_app_modal(kind, cx);
        if settings {
            self.remove_settings_window(cx);
        }
        // Settings is back: the Back to Settings button of a claude.ai sign-in has done its job.
        if kind == GpuiAppModalKind::Settings {
            crate::app::claude_cloud_sign_in_return::hide_claude_sign_in_return_button(cx);
        }
        let (width, initial_height) = if kind.is_large_panel() || V::RESIZE_MIN.is_some() {
            let (width, height) = kind.large_panel_size(width, initial_height);
            self.gpui_native_modal_size_on_screen(size(px(width), px(height)), cx)
        } else {
            (width, initial_height)
        };
        let window_size = size(px(width), px(initial_height));
        // The page window is moved and resized by the reader and opens where they left the last one
        // (CDXC:SessionChat 2026-11-04 DECISION in app/window/visual_page_modal/frame.rs); the
        // Settings window is moved, not resized, and opens where it was left (CDXC:Settings
        // 2026-12-05 DECISION in app/window/settings_modal/shell.rs).
        let movable = kind == GpuiAppModalKind::VisualPage || settings;
        let minimum = V::RESIZE_MIN
            .map(|(w, h)| size(px(w.min(width)), px(h.min(initial_height))))
            .or_else(|| {
                (kind == GpuiAppModalKind::VisualPage)
                    .then_some(crate::app::window::visual_page_modal::frame::MIN_SIZE)
            });
        // A page window left on another display opens there, placed against that display and
        // shown on it (CDXC:SessionChat 2026-12-01 in app/window/visual_page_modal/frame.rs).
        let mut off_main_display = None;
        let window_bounds = if movable {
            use crate::app::window::visual_page_modal::frame;
            // Placed in the space all displays share, against the displays there are now, and
            // given back measured from the main window's display, as `display_id` below reads it.
            let shift = self
                .main_window_popup_owner()
                .to_global(gpui::point(px(0.0), px(0.0)), cx);
            let main =
                crate::app::ghostex_capture::platform::window_frame(self.parent_ns_view as usize)
                    .unwrap_or(gpui::Bounds::new(
                        self.main_window_bounds.origin + shift,
                        self.main_window_bounds.size,
                    ));
            let screens = frame::Screens::now(main, false, cx);
            let memory = if kind == GpuiAppModalKind::Docs {
                &frame::DOCS_WINDOW
            } else if settings {
                &frame::SETTINGS_WINDOW
            } else {
                &frame::PAGE_WINDOW
            };
            let opening = memory.opening_frame(main, window_size, &screens);
            #[cfg(not(ghostex_web))]
            let opening = (kind == GpuiAppModalKind::VisualPage)
                .then(|| {
                    crate::app::window::visual_page_modal::window_fit::opening_frame(
                        self.parent_ns_view as usize,
                        main,
                        opening,
                        cx,
                    )
                })
                .flatten()
                .unwrap_or(opening);
            if frame::opens_off_main_display(opening, &screens) {
                let (bounds, display) = crate::app::window::popup_frame::place_global(opening, cx);
                off_main_display = Some(display);
                bounds
            } else {
                gpui::Bounds::new(opening.origin - shift, opening.size)
            }
        } else if kind == GpuiAppModalKind::ThemeEditor {
            // Compact floating Theme Editor opens near the right edge of the main window so the
            // user can see the sidebar and work area update live while dragging it anywhere.
            // From the rail (its ⋯ menu's Theme row or a pinned Theme button) it opens beside that
            // button instead, its top level with it, kept 8pt inside the window (CDXC:Sidebar
            // 2026-11-25 on gx-core `RAIL_MENU_GROUPS`).
            let main = self.main_window_bounds;
            let origin = match self.sidebar_rail.theme_editor_anchor.take() {
                Some(anchor) => {
                    let lowest = main.bottom() - window_size.height - px(8.0);
                    gpui::point(
                        main.left() + anchor.right() + px(6.0),
                        (main.top() + anchor.top())
                            .min(lowest)
                            .max(main.top() + px(8.0)),
                    )
                }
                None => gpui::point(
                    main.right() - window_size.width - px(16.0),
                    main.top() + px(48.0),
                ),
            };
            self.gpui_native_modal_frame_on_screen(gpui::Bounds::new(origin, window_size), cx)
        } else {
            self.gpui_native_modal_frame_on_screen(
                gpui::Bounds::centered_at(self.main_window_bounds.center(), window_size),
                cx,
            )
        };
        let take_focus = crate::app::window_activation::may_take_keyboard(cx);
        let options = WindowOptions {
            kind: crate::app::window::popup_frame::child_window_kind(),
            window_decorations: crate::app::window::popup_frame::child_window_decorations(),
            #[cfg(target_os = "linux")]
            x11_parent: self.main_window_handle,
            window_bounds: Some(WindowBounds::Windowed(window_bounds)),
            app_id: gpui_platform_window_app_id(),
            focus: take_focus,
            icon: gpui_platform_window_icon(),
            show: true,
            is_resizable: minimum.is_some(),
            window_min_size: minimum,
            is_minimizable: false,
            display_id: off_main_display.unwrap_or_else(|| {
                self.main_window_popup_owner()
                    .display_for(window_bounds, cx)
            }),
            titlebar: None,
            // Under window glass (including over art themes) the modal blurs what is behind it.
            window_background: if kind.on_card() {
                card_window_background()
            } else {
                modal_window_glass_background_appearance()
            },
            ..Default::default()
        };
        let view_slot: Rc<RefCell<Option<AnyEntity>>> = Rc::new(RefCell::new(None));
        let view_out = view_slot.clone();
        let palette = self.gpui_native_modal_palette();
        let window_border = palette.window_border();
        let main_window_native_view = self.parent_ns_view;
        let on_card = kind.on_card();
        let frozen = on_card
            .then(|| self.freeze_behind_card(Vec::new(), cx))
            .flatten();
        let window = cx
            .open_window(options, move |window, cx| {
                crate::app::window::popup_frame::frame_app_modal_window(window, window_border);
                apply_frosted_menu_blur(window);
                if matches!(
                    kind,
                    GpuiAppModalKind::VisualPage
                        | GpuiAppModalKind::MermaidDiagram
                        | GpuiAppModalKind::MarkdownTable
                ) {
                    // These open without a title for Hyprland's rules (window/window_name.rs).
                    crate::app::window::window_name::name_window(window, kind.window_title(), cx);
                } else {
                    window.set_window_title(kind.window_title());
                }
                crate::app::window_activation::activate_window_if_frontmost(
                    window,
                    cx,
                    kind.modal_id(),
                );
                // An AppKit child of the main window moves with it (CDXC:AppModal 2026-10-04 in
                // workspace_windows/owned_windows.rs); a no-op elsewhere.
                if movable || minimum.is_some() {
                    crate::app::window::visual_page_modal::frame::attach_to_main_window(
                        window,
                        main_window_native_view,
                    );
                    // The page window sees to it itself (`open_with_window_fit`).
                    #[cfg(target_os = "linux")]
                    if settings {
                        crate::app::window::visual_page_modal::window_fit::stand_where_left(
                            window, cx,
                        );
                    }
                } else {
                    attach_gpui_app_modal_window_to_main_window(window, main_window_native_view);
                }
                if let Some(minimum) = minimum
                    && let Ok(native) = crate::app::helpers::cef_parent_native_view(window)
                {
                    crate::app::ghostex_capture::platform::make_resizable(native as usize, minimum);
                }
                /*
                CDXC:AppModal 2026-10-06 WHY:
                GPUI owns a Windows pop-up by whichever window is active when it opens. A modal opened while another modal was active (`ghostex settings open` with Settings already open, any modal replacing another) was owned by the modal it replaced, and that modal's removal, which GPUI runs after this window exists, destroyed this one with it: every second `settings open` closed Settings. An app modal belongs to the main window, so it is owned by it.
                */
                #[cfg(target_os = "windows")]
                crate::app::window::own_gpui_dialog_window(window, main_window_native_view, cx);
                let view = build(window, cx);
                *view_out.borrow_mut() = Some(view.clone().into_any());
                let follows_moves = movable || minimum.is_some();
                let card = on_card.then_some(frozen);
                cx.new(|cx| modal_root(view, palette, follows_moves, card, window, cx))
            })
            .ok();
        let view = view_slot.borrow_mut().take();
        let modal = match (window, view) {
            (Some(window), Some(view)) => Some(NativeAppModal { kind, window, view }),
            _ => None,
        };
        if settings {
            self.settings_window = modal;
        } else {
            self.native_app_modal = modal;
        }
        self.sync_app_modal_over_chat(cx);
    }

    /// Takes the open app modal away for `kind`, which opens now.
    pub(crate) fn clear_way_for_app_modal(
        &mut self,
        kind: GpuiAppModalKind,
        cx: &mut gpui::Context<Self>,
    ) {
        let settings = kind.uses_settings_slot();
        let popup = self.session_popup_asking_for_dialog(kind, cx);
        self.remove_gpui_app_modal_window_without_focus_restore(cx);
        // A Ghostex page is put aside rather than closed, so opening a second page (or any other
        // modal) over it loses nothing (app/visual_page_hidden.rs). Onboarding steps aside for
        // Settings the same way and comes back when it closes (app/onboarding_wrap_up.rs).
        if settings && self.native_app_modal_kind() == Some(GpuiAppModalKind::Onboarding) {
            self.hide_onboarding_for_settings(cx);
        } else if !self.hide_visual_page_modal(cx) {
            self.remove_native_app_modal_window(cx);
        }
        // Only now: a page put aside gives the keyboard back, which uses up the note.
        self.session_popup_note_dialog(popup);
    }

    /// The app behind a card that opens now, with the app's dialogs `over` it, blurred for the card's
    /// background.
    pub(crate) fn freeze_behind_card(
        &self,
        over: Vec<gpui::AnyWindowHandle>,
        cx: &mut App,
    ) -> Option<FrozenGlass> {
        use crate::app::ghostex_capture::own_window::{PicturedWindow, freeze_behind_card};
        let window = PicturedWindow {
            native: self.parent_ns_view as usize,
            frame: self.main_window_bounds,
        };
        freeze_behind_card(self.main_window_handle, window, over, cx)
    }

    /// The slot that holds a native modal of `kind`: Settings' own, or the one app modal.
    fn native_modal_slot(&self, kind: GpuiAppModalKind) -> Option<&NativeAppModal> {
        if kind.uses_settings_slot() {
            self.settings_window.as_ref()
        } else {
            self.native_app_modal.as_ref()
        }
        .filter(|modal| modal.kind == kind)
    }

    /// The page kind of the open Settings window.
    pub(crate) fn settings_window_kind(&self) -> Option<GpuiAppModalKind> {
        self.settings_window.as_ref().map(|modal| modal.kind)
    }

    /// Removes the open Settings window: another Settings open replaces it.
    pub(crate) fn remove_settings_window(&mut self, cx: &mut gpui::Context<Self>) -> bool {
        let Some(modal) = self.settings_window.take() else {
            return false;
        };
        self.sync_app_modal_over_chat(cx);
        modal
            .window
            .update(cx, |_root, window, _cx| window.remove_window())
            .is_ok()
    }

    /// Tells every chat whether an app modal is open over the main window, so their floating
    /// controls (which sit at a higher window level than the modal) step down while it is.
    pub(crate) fn sync_app_modal_over_chat(&self, cx: &mut gpui::Context<Self>) {
        self.hand_toasts_to_settings(self.app_toast_view.clone(), cx);
        crate::app::native_chat::frosted_overlay_window::set_app_modal_over_chat(
            self.has_open_app_modal() || self.settings_window.is_some(),
            cx,
        );
    }

    pub(crate) fn native_app_modal_kind(&self) -> Option<GpuiAppModalKind> {
        // The browser app has no dialog inside the window yet; its dialogs are its own.
        #[cfg(not(ghostex_web))]
        if let Some(kind) =
            (self.in_window_modal.as_ref().map(|modal| modal.kind)).or(self.in_window_modal_opening)
        {
            return Some(kind);
        }
        self.native_app_modal.as_ref().map(|modal| modal.kind)
    }

    /// The one switch from a modal kind to its native opener. `open_message` is
    /// the same payload the React host would have received (verbatim sidebar
    /// message or the allowlisted rebuild, plus `latestSidebarStateMessage`
    /// where the kind requires it). Returns false for kinds still hosted in
    /// React so the launcher falls through to the CEF window.
    pub(crate) fn try_open_native_app_modal(
        &mut self,
        kind: GpuiAppModalKind,
        open_message: &serde_json::Value,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let return_focus_target =
            gpui_app_modal_command_return_focus_target(kind, open_message, &self.command_pane);
        crate::crash_report::note_ui_open("modal", &format!("{kind:?}"));
        match kind {
            GpuiAppModalKind::ExportTranscriptResult => {
                self.open_gpui_export_transcript_modal(open_message, cx);
            }
            GpuiAppModalKind::RenameSession => {
                self.open_gpui_rename_session_modal(open_message, cx);
            }
            GpuiAppModalKind::SessionNote => {
                self.open_gpui_session_note_modal(open_message, cx);
            }
            GpuiAppModalKind::AgentHooksRequired => {
                self.open_gpui_agent_hooks_required_modal(open_message, cx);
            }
            GpuiAppModalKind::MissingProjectFolder => {
                self.open_gpui_missing_project_folder_modal(open_message, cx);
            }
            GpuiAppModalKind::RemoteGxserverInstall => {
                self.open_gpui_remote_gxserver_install_native_modal(open_message, cx);
            }
            GpuiAppModalKind::DeleteWorktree => {
                self.open_gpui_delete_worktree_modal(open_message, cx);
            }
            GpuiAppModalKind::RenameWorktree => {
                self.open_gpui_rename_worktree_modal(open_message, cx);
            }
            GpuiAppModalKind::DelayedSend => {
                self.open_gpui_delayed_send_modal(open_message, cx);
            }
            GpuiAppModalKind::SidebarSpaceEditor => {
                self.open_gpui_space_editor_modal(open_message, cx);
            }
            GpuiAppModalKind::UpdateAvailable => {
                self.open_gpui_update_available_modal(open_message, cx);
            }
            GpuiAppModalKind::WhatsNew => self.open_whats_new(cx),
            // Never from a message (downgrade_lifecycle.rs opens it).
            GpuiAppModalKind::Downgrade => {}
            GpuiAppModalKind::NewCoordinator => {
                self.open_gpui_new_coordinator_modal(open_message, cx);
            }
            GpuiAppModalKind::MakeCoordinator => {
                self.open_gpui_make_coordinator_modal(open_message, cx);
            }
            GpuiAppModalKind::RemoteSetup => {
                self.open_gpui_connect_device_modal(open_message, cx);
            }
            GpuiAppModalKind::Worktree => {
                self.open_gpui_create_worktree_modal(open_message, cx);
            }
            // Gx Air's own small search in place of the whole one. Every other kind of it is a
            // question of its own (a project's history, the files) and stays what it is.
            #[cfg(not(ghostex_web))]
            GpuiAppModalKind::QuickAccess if self.gx_air_on() => self.open_gx_air_search(cx),
            GpuiAppModalKind::CommandPalette
            | GpuiAppModalKind::RecentProjects
            | GpuiAppModalKind::PreviousSessions
            | GpuiAppModalKind::StashedPrompts
            | GpuiAppModalKind::QuickAccess
            | GpuiAppModalKind::QuickAccessFiles => {
                self.open_gpui_quick_access_modal(kind, open_message, cx);
            }
            // CDXC:AppModal 2026-09-27 DECISION:
            // User: "i want the easier to move to gpui ones to actually be switched now" (Browser History, the
            // Markdown table popup and the Mermaid diagram popup; Settings and Agents Hub stayed React for later,
            // and Agents Hub moved on 2026-09-28 below),
            // then "lets migrate find by prompt modal to gpui also please but make it stays exactly same as react
            // one we have now and make sure it's performant" (Search by Prompt).
            // Their React dialogs were deleted, so these kinds must not fall back to the modal host.
            GpuiAppModalKind::BrowserHistory => {
                self.open_gpui_browser_history_modal(open_message, cx);
            }
            GpuiAppModalKind::MarkdownTable => {
                self.open_gpui_markdown_table_modal(open_message, cx);
            }
            GpuiAppModalKind::VisualPage => {
                self.open_gpui_visual_page_modal(open_message, cx);
            }
            GpuiAppModalKind::MermaidDiagram => {
                self.open_gpui_mermaid_diagram_modal(open_message, cx);
            }
            GpuiAppModalKind::FindPrompts => {
                self.open_gpui_find_prompts_modal(cx);
            }
            GpuiAppModalKind::AddProject => {
                self.open_gpui_add_project_modal(open_message, cx);
            }
            GpuiAppModalKind::AgentsHub => {
                self.open_gpui_agents_hub_modal(open_message, cx);
            }
            // The first run, Tips > Setup and Quick Access > Setup all open the native onboarding (onboarding_modal_lifecycle.rs).
            GpuiAppModalKind::Onboarding => {
                self.open_gpui_onboarding_modal(open_message, cx);
            }
            // Every Settings page is native (window/settings_modal/mod.rs).
            GpuiAppModalKind::Settings
            | GpuiAppModalKind::Hotkeys
            | GpuiAppModalKind::ConfigureAgents
            | GpuiAppModalKind::ConfigureActions
            | GpuiAppModalKind::OpenTargets => {
                self.open_gpui_settings_modal(kind, open_message, cx);
            }
            GpuiAppModalKind::ThemeEditor => {
                self.open_gpui_theme_editor_modal(open_message, cx);
            }
            GpuiAppModalKind::Feedback => {
                self.open_gpui_feedback_modal(true, cx);
            }
            GpuiAppModalKind::FlowHello => {
                self.open_flow_hello_from_classic(cx);
            }
            GpuiAppModalKind::ImportChats => {
                self.open_gpui_import_chats_modal(cx);
            }
            GpuiAppModalKind::ConnectApp => {
                self.open_gpui_connect_app_modal(cx);
            }
            GpuiAppModalKind::HexSetup => {
                let machine = open_message["machineId"].as_str().map(str::to_string);
                self.open_hex_setup(machine, cx);
            }
            GpuiAppModalKind::HeyGhostexSetup => {
                self.open_hey_ghostex_setup(open_message["mode"] == "again", cx);
            }
            GpuiAppModalKind::CreateLinearTicket => {
                self.open_gpui_create_linear_ticket_modal(open_message, cx);
            }
            GpuiAppModalKind::WorkLinkPicker => {
                self.open_gpui_work_link_picker_modal(open_message, cx);
            }
            // NATIVE-MODAL-OPEN-ARMS: one arm per converted modal kind.
            _ => return false,
        }
        if self.native_app_modal_kind() == Some(kind) || self.settings_window_kind() == Some(kind) {
            self.app_modal_command_return_focus_target =
                gpui_app_modal_command_return_focus_target_for_active_modal(
                    self.app_modal_command_return_focus_target,
                    return_focus_target,
                );
        }
        true
    }

    /// Routes a message meant for the open app-modal window (`toast`,
    /// `projectWorktreesResult`, `delayedSendAgents`, ...) to the open native
    /// modal. Returns false when no native modal is open or it does not consume
    /// that message type, so the React host path can have it.
    pub(crate) fn receive_native_app_modal_message(
        &mut self,
        message: &serde_json::Value,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let Some(kind) = self.native_app_modal_kind() else {
            // Settings, open in its own slot (`settings_window`).
            return self.receive_native_settings_modal_payload(message, cx);
        };
        match kind {
            GpuiAppModalKind::MissingProjectFolder => {
                self.receive_gpui_missing_project_folder_modal_message(message, cx)
            }
            GpuiAppModalKind::DelayedSend => {
                self.receive_gpui_delayed_send_modal_message(message, cx)
            }
            GpuiAppModalKind::Worktree => {
                self.receive_gpui_create_worktree_modal_message(message, cx)
            }
            kind if kind.is_settings_modal_entry() || kind == GpuiAppModalKind::ThemeEditor => {
                self.receive_native_settings_modal_payload(message, cx)
            }
            // NATIVE-MODAL-MESSAGE-ARMS: one arm per modal kind that receives host messages.
            _ => self.receive_native_settings_modal_payload(message, cx),
        }
    }

    /// A host callback for a native modal: commands are handed to `handler`
    /// on the app through `defer`, because the modal sends them from inside
    /// its own window update and results reach it from inside an app update.
    pub(crate) fn native_app_modal_host<C: 'static>(
        &self,
        cx: &mut gpui::Context<Self>,
        handler: impl Fn(&mut Self, C, &mut gpui::Context<Self>) + 'static,
    ) -> Rc<dyn Fn(C, &mut App)> {
        let main_app = cx.weak_entity();
        let handler = Rc::new(handler);
        Rc::new(move |command, cx: &mut App| {
            let main_app = main_app.clone();
            let handler = handler.clone();
            cx.defer(move |cx| {
                let _ = main_app.update(cx, |app, cx| handler(app, command, cx));
            });
        })
    }

    /// Runs `update` against the open native modal of `kind`. Returns `None`
    /// when no such modal is open; a dead window handle is dropped on the way.
    pub(crate) fn update_native_app_modal<V: 'static, R>(
        &mut self,
        kind: GpuiAppModalKind,
        cx: &mut gpui::Context<Self>,
        update: impl FnOnce(&mut V, &mut Window, &mut gpui::Context<V>) -> R,
    ) -> Option<R> {
        let modal = self.native_modal_slot(kind)?;
        let view = modal.view.clone().downcast::<V>().ok()?;
        let result = modal.window.update(cx, |_root, window, cx| {
            view.update(cx, |view, cx| update(view, window, cx))
        });
        match result {
            Ok(result) => Some(result),
            Err(_) => {
                // A window that is mid-update (a message from Settings itself arrives inside its
                // window's update) refuses updates too, so the handle is dropped only if the
                // window is still unreachable once that update is over.
                let window = modal.window;
                let app = cx.weak_entity();
                cx.defer(move |cx| {
                    if window.update(cx, |_, _, _| ()).is_ok() {
                        return;
                    }
                    let _ = app.update(cx, |app, cx| {
                        if app.native_modal_slot(kind).map(|modal| modal.window) != Some(window) {
                            return;
                        }
                        if kind.uses_settings_slot() {
                            app.settings_window = None;
                        } else {
                            app.native_app_modal = None;
                            #[cfg(not(ghostex_web))]
                            if kind == GpuiAppModalKind::Downgrade {
                                app.downgrade_window_gone();
                            }
                        }
                        app.sync_app_modal_over_chat(cx);
                    });
                });
                None
            }
        }
    }

    /// Repaints the frame of the open native modal of `kind` in the current modal palette: its
    /// corner close button, and on Windows its window border. `open_native_app_modal` hands both
    /// the palette of the moment it opens.
    pub(crate) fn refresh_native_app_modal_frame_palette(
        &mut self,
        kind: GpuiAppModalKind,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(window) = self.native_modal_slot(kind).map(|modal| modal.window) else {
            return;
        };
        let palette = self.gpui_native_modal_palette();
        let background = if kind.on_card() {
            card_window_background()
        } else {
            modal_window_glass_background_appearance()
        };
        let _ = window.update(cx, |root, window, cx| {
            #[cfg(not(target_os = "windows"))]
            window.set_background_appearance(background);
            #[cfg(target_os = "windows")]
            let _ = background;
            apply_frosted_menu_blur(window);
            crate::app::window::popup_frame::frame_app_modal_window(
                window,
                palette.window_border(),
            );
            if let Ok(frame) = root.view().clone().downcast::<ModalWindowFrame>() {
                frame.update(cx, |frame, cx| frame.set_palette(palette, cx));
            }
        });
    }

    /// Drops the handle after a native modal removed its own window and gives
    /// the last focused pane its keyboard back, the way the React host's close does.
    pub(crate) fn release_native_app_modal_window(
        &mut self,
        kind: GpuiAppModalKind,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.release_in_window_modal(kind, cx) || self.native_modal_slot(kind).is_none() {
            return;
        }
        if kind.uses_settings_slot() {
            self.settings_window = None;
            self.sync_app_modal_over_chat(cx);
            if self.show_onboarding_hidden_for_settings(cx) {
                return;
            }
            // Settings closing while another dialog is up leaves the keyboard with that dialog.
            if !self.has_open_app_modal() {
                self.restore_keyboard_focus_after_app_modal(cx);
            }
            return;
        }
        self.native_app_modal = None;
        // An answer has taken the paste before this, so only a question closed by the system still
        // has one, and that is a cancel.
        if kind == GpuiAppModalKind::TerminalPasteConfirm {
            self.drop_terminal_paste_question(cx);
        }
        #[cfg(not(ghostex_web))]
        if kind == GpuiAppModalKind::Onboarding {
            self.put_message_box_after_setup(cx);
        }
        #[cfg(not(ghostex_web))]
        if kind == GpuiAppModalKind::RemoteUpdateConfirm {
            self.remote_update_question_closed(cx);
        }
        if kind == GpuiAppModalKind::UpdateAvailable {
            self.set_own_update_question(UpdateQuestion::Declined, cx);
        }
        #[cfg(not(ghostex_web))]
        if kind == GpuiAppModalKind::MainComputer {
            self.main_card_closed(cx);
        }
        #[cfg(not(ghostex_web))]
        if kind == GpuiAppModalKind::Downgrade {
            self.downgrade_window_gone();
        }
        #[cfg(not(ghostex_web))]
        if kind == GpuiAppModalKind::RemoteSetup {
            self.connect_window_gone(cx);
        }
        #[cfg(not(ghostex_web))]
        if kind == GpuiAppModalKind::ThemeEditor {
            cx.notify();
        }
        self.sync_app_modal_over_chat(cx);
        self.restore_keyboard_focus_after_app_modal(cx);
    }

    /// CDXC:AppModal 2026-11-29 WHY: a native modal closed by the window manager (Hyprland's
    /// close key, a taskbar's Close) never ran its own close, so the app kept its handle and still
    /// counted a modal over the chat, and the chat's Scroll to bottom button stayed hidden until
    /// a modal was opened and closed again. Every other close takes the handle before the window
    /// goes, so only that close finds it here.
    pub(crate) fn handle_native_app_modal_window_closed(
        &mut self,
        window_id: gpui::WindowId,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(kind) = [&self.native_app_modal, &self.settings_window]
            .into_iter()
            .flatten()
            .find(|modal| modal.window.window_id() == window_id)
            .map(|modal| modal.kind)
        else {
            return;
        };
        self.release_native_app_modal_window(kind, cx);
    }

    /// The app's `close` bridge message (`close_app_modal_from_bridge`, sent by the
    /// store; the sidebar runtime sent it until 2026-09-25) for a modal that is native
    /// now (a relocated project folder, a finished flow): remove the window and
    /// give the last focused pane its keyboard back like the React host's close did.
    pub(crate) fn close_native_app_modal_from_bridge(
        &mut self,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        if self.native_app_modal_kind().is_none() {
            return false;
        }
        let return_focus_target = self.app_modal_command_return_focus_target;
        self.remove_native_app_modal_window(cx);
        self.app_modal_command_return_focus_target = return_focus_target;
        self.restore_keyboard_focus_after_app_modal(cx);
        true
    }

    /// The setup is gone: an empty Ghostex Flow gets its message box, unless the setup opens a chat
    /// itself (`islands_put_message_box`).
    #[cfg(not(ghostex_web))]
    fn put_message_box_after_setup(&mut self, cx: &mut gpui::Context<Self>) {
        let app = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = app.update(cx, |app, cx| app.islands_put_message_box(cx));
        });
    }

    /// Removes the open native modal window (another modal is opening, or the
    /// same modal is reopened with a new request).
    pub(crate) fn remove_native_app_modal_window(&mut self, cx: &mut gpui::Context<Self>) -> bool {
        if self.take_in_window_modal(cx) {
            self.app_modal_command_return_focus_target = None;
            return true;
        }
        let Some(modal) = self.native_app_modal.take() else {
            return false;
        };
        if modal.kind == GpuiAppModalKind::Onboarding {
            crate::app::onboarding_wrap_up::forget_onboarding_hidden_for_settings();
            #[cfg(not(ghostex_web))]
            self.put_message_box_after_setup(cx);
        }
        self.sync_app_modal_over_chat(cx);
        self.app_modal_command_return_focus_target = None;
        if modal.kind == GpuiAppModalKind::ExportTranscriptResult {
            self.pending_export_transcript_reveal_path = None;
        }
        // A paste confirmation replaced by another modal is a cancel.
        if modal.kind == GpuiAppModalKind::TerminalPasteConfirm {
            self.drop_terminal_paste_question(cx);
        }
        #[cfg(not(ghostex_web))]
        if modal.kind == GpuiAppModalKind::MainComputer {
            self.main_card_covered();
        }
        #[cfg(not(ghostex_web))]
        if modal.kind == GpuiAppModalKind::RemoteUpdateConfirm {
            self.decline_remote_update_questions(cx);
        }
        if modal.kind == GpuiAppModalKind::UpdateAvailable {
            self.set_own_update_question(UpdateQuestion::Declined, cx);
        }
        #[cfg(not(ghostex_web))]
        if modal.kind == GpuiAppModalKind::Downgrade {
            self.downgrade_window_gone();
        }
        #[cfg(not(ghostex_web))]
        if modal.kind == GpuiAppModalKind::RemoteSetup {
            self.connect_window_gone(cx);
        }
        #[cfg(not(ghostex_web))]
        if modal.kind == GpuiAppModalKind::ThemeEditor {
            cx.notify();
        }
        // Quick Access keeps a live controller (quick_access/host.rs); tell it to
        // stop publishing when its window is replaced or dismissed.
        if crate::app::window::quick_access::QuickAccessTabId::from_modal_kind(modal.kind).is_some()
        {
            self.dispatch_gpui_quick_access_command(serde_json::json!({ "type": "closed" }), cx);
        }
        // A pairing request the Connect a phone window showed gets its notice back.
        if modal.kind == GpuiAppModalKind::RemoteSetup {
            self.owner_security_show_pending_pairing_requests(cx);
        }
        modal
            .window
            .update(cx, |_root, window, _cx| {
                window.remove_window();
            })
            .is_ok()
    }
}
