//! App modals in the page. The desktop opens every app modal through one door (`open_app_modal_from_bridge`): the native GPUI dialogs (and Quick Access) as borderless child windows, the rest in its reusable CEF window. The page has no CEF, so only the native dialogs open here, as the platform's overlay windows, through the desktop's own dialog and lifecycle files; a modal that exists only as a CEF page is answered with a toast that says so.
use gpui::{
    AppContext as _, Bounds, Context, Styled as _, Window, WindowBounds, WindowOptions, px, size,
};
use gpui_component::Root;
use serde_json::Value;
use std::cell::RefCell;
use std::rc::Rc;

use crate::GhostexGpuiApp;
use crate::app::model::GpuiAppModalKind;
use crate::app::native_app_modal_lifecycle::NativeAppModal;

/// The dialogs that open in the page: the ones whose actions reach gxserver through the executor files this build compiles. The others need the file system, a folder picker or a CEF page.
fn opens_in_browser(kind: GpuiAppModalKind) -> bool {
    matches!(
        kind,
        GpuiAppModalKind::RenameSession
            | GpuiAppModalKind::ExportTranscriptResult
            | GpuiAppModalKind::SessionNote
            | GpuiAppModalKind::DelayedSend
            | GpuiAppModalKind::AgentHooksRequired
            | GpuiAppModalKind::Worktree
            | GpuiAppModalKind::DeleteWorktree
            | GpuiAppModalKind::RenameWorktree
            | GpuiAppModalKind::CommandPalette
            | GpuiAppModalKind::RecentProjects
            | GpuiAppModalKind::PreviousSessions
            | GpuiAppModalKind::StashedPrompts
            | GpuiAppModalKind::QuickAccess
            | GpuiAppModalKind::QuickAccessFiles
            | GpuiAppModalKind::FindPrompts
            | GpuiAppModalKind::NewCoordinator
            | GpuiAppModalKind::MakeCoordinator
            | GpuiAppModalKind::Feedback
            | GpuiAppModalKind::CreateLinearTicket
            | GpuiAppModalKind::WorkLinkPicker
            | GpuiAppModalKind::AddSessionLink
            | GpuiAppModalKind::AgentUpdatePassword
            | GpuiAppModalKind::NativeModeIntro
            | GpuiAppModalKind::CoordinatorsV2Intro
            | GpuiAppModalKind::Settings
            | GpuiAppModalKind::Hotkeys
            | GpuiAppModalKind::ConfigureAgents
            | GpuiAppModalKind::ConfigureActions
            | GpuiAppModalKind::OpenTargets
    )
}

/// The corner radius of an app modal's window in the page, near the rounded corners macOS gives
/// the desktop's borderless modal window.
const MODAL_WINDOW_CORNER_RADIUS: f32 = 12.0;

/// Gives `window` the page's keyboard back. `activate_window` only marks an overlay window active:
/// what is typed goes to whichever window's hidden text field holds the page's focus.
pub(crate) fn focus_window_keyboard(window: &gpui::Window) {
    focus_window_id_keyboard(window.window_handle().window_id().as_u64());
}

pub(crate) fn focus_window_id_keyboard(id: u64) {
    use wasm_bindgen::JsCast as _;
    if let Some(field) = web_sys::window()
        .and_then(|window| window.document())
        .and_then(|document| {
            document
                .query_selector(&format!("textarea[data-gpui-window-input=\"{id}\"]"))
                .ok()
                .flatten()
        })
        .and_then(|element| element.dyn_into::<web_sys::HtmlElement>().ok())
    {
        let _ = field.focus();
    }
}

/// Gives the dialog window just opened the frame the desktop's window server draws around it:
/// rounded corners and the modal's rim (`ModalPalette::window_border`), so the dialog reads as a
/// card over the page instead of a square of its surface colour.
///
/// CDXC:WebGpui 2026-11-13 WHY:
/// GitHub issue #602: in the browser the Rename dialog looked like a dark backdrop whose edge
/// stopped partway across the chat. There is no backdrop on either build: a native app modal's
/// view paints its surface to the edges of its own window, and on the desktop the OS rounds that
/// borderless window and draws its rim (macOS) or DWM border (Windows, `frame_app_modal_window`).
/// The page's overlay canvas got neither, so the dialog's 24px padded surface showed as an
/// edgeless near-black rectangle over the chat. The overlay window is the last canvas in the body
/// (gpui_web appends each one as it opens, and removes it on close), so the frame is CSS on that
/// element: `border-radius` clips the canvas, and a 1px spread `box-shadow` draws the rim outside
/// it without changing the size the dialog lays out at. No drop shadow, no page-wide fill.
fn frame_modal_canvas(border: gpui::Rgba, glass: bool) {
    let Some(style) = modal_canvas_style() else {
        return;
    };
    let channel = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
    let rim = format!(
        "rgba({}, {}, {}, {:.3})",
        channel(border.r),
        channel(border.g),
        channel(border.b),
        border.a.clamp(0.0, 1.0)
    );
    let _ = style.set_property("border-radius", &format!("{MODAL_WINDOW_CORNER_RADIUS}px"));
    let _ = style.set_property(
        "box-shadow",
        &format!("0 0 0 1px {rim}, 0 20px 50px rgba(0, 0, 0, 0.42)"),
    );
    if glass {
        let _ = style.set_property("backdrop-filter", "blur(20px)");
        let _ = style.set_property("-webkit-backdrop-filter", "blur(20px)");
    } else {
        let _ = style.remove_property("backdrop-filter");
        let _ = style.remove_property("-webkit-backdrop-filter");
    }
}

/// The style of the open modal's canvas: the last overlay in the page.
fn modal_canvas_style() -> Option<web_sys::CssStyleDeclaration> {
    use wasm_bindgen::JsCast as _;
    let canvas = web_sys::window()?
        .document()?
        .query_selector("body > canvas:last-of-type")
        .ok()
        .flatten()?
        .dyn_into::<web_sys::HtmlElement>()
        .ok()?;
    let style = canvas.style();
    // Only an overlay window's canvas is fixed; never restyle the page's own.
    (style.get_property_value("position").ok().as_deref() == Some("fixed")).then_some(style)
}

/// Moves the open modal so that at `width` it stands in the middle of the page, and answers the
/// width the page has room for. The caller resizes the window.
pub(crate) fn centre_modal_canvas(width: f32) -> f32 {
    let page = web_sys::window()
        .and_then(|window| window.inner_width().ok())
        .and_then(|width| width.as_f64())
        .map_or(width, |width| width as f32);
    let room = page - crate::app::window::MODAL_SCROLL_FIT_SCREEN_MARGIN * 2.0;
    let width = if room > 0.0 { width.min(room) } else { width };
    if let Some(style) = modal_canvas_style() {
        let _ = style.set_property("left", &format!("{}px", ((page - width) / 2.0).max(0.0)));
    }
    width
}

impl GhostexGpuiApp {
    /// Whether a dialog is open on the page (the desktop's `first_run_onboarding.rs`).
    pub(crate) fn has_open_app_modal(&self) -> bool {
        self.native_app_modal.is_some()
    }

    /// The desktop's door into every app modal, for the dialogs the page can show.
    pub(crate) fn open_app_modal_from_bridge(&mut self, message: Value, cx: &mut Context<Self>) {
        let Some(kind) = message
            .get("modal")
            .and_then(Value::as_str)
            .and_then(GpuiAppModalKind::from_modal_id)
        else {
            return;
        };
        // CDXC:Languages 2026-12-25 DECISION: User picked "Translate the two messages. In all ten languages. The command line stays English." (fix list, 25 Dec), for this message and the Automations one in gx_store/web_commands.rs.
        if !opens_in_browser(kind) {
            self.dispatch_gpui_workspace_action_toast(
                "info",
                &ghostex_i18n::tr_args(
                    "{name} is not available in the browser",
                    &[(
                        "name",
                        ghostex_i18n::tr(kind.window_title().trim_start_matches("Ghostex ")),
                    )],
                ),
                ghostex_i18n::tr("Open this from the Ghostex app."),
                cx,
            );
            return;
        }
        let mut message = message;
        if kind.requires_sidebar_state() {
            message["latestSidebarStateMessage"] =
                serde_json::json!({ "hud": *self.gx_store_sidebar_hud_value() });
        }
        self.web_open_native_app_modal(kind, &message, cx);
    }

    fn web_open_native_app_modal(
        &mut self,
        kind: GpuiAppModalKind,
        message: &Value,
        cx: &mut Context<Self>,
    ) {
        match kind {
            GpuiAppModalKind::RenameSession => self.open_gpui_rename_session_modal(message, cx),
            GpuiAppModalKind::ExportTranscriptResult => {
                self.open_gpui_export_transcript_modal(message, cx)
            }
            GpuiAppModalKind::SessionNote => self.open_gpui_session_note_modal(message, cx),
            GpuiAppModalKind::DelayedSend => self.open_gpui_delayed_send_modal(message, cx),
            GpuiAppModalKind::AgentHooksRequired => {
                self.open_gpui_agent_hooks_required_modal(message, cx)
            }
            GpuiAppModalKind::Worktree => self.open_gpui_create_worktree_modal(message, cx),
            GpuiAppModalKind::DeleteWorktree => self.open_gpui_delete_worktree_modal(message, cx),
            GpuiAppModalKind::RenameWorktree => self.open_gpui_rename_worktree_modal(message, cx),
            GpuiAppModalKind::CommandPalette
            | GpuiAppModalKind::RecentProjects
            | GpuiAppModalKind::PreviousSessions
            | GpuiAppModalKind::StashedPrompts
            | GpuiAppModalKind::QuickAccess
            | GpuiAppModalKind::QuickAccessFiles => {
                self.open_gpui_quick_access_modal(kind, message, cx)
            }
            GpuiAppModalKind::FindPrompts => self.open_gpui_find_prompts_modal(cx),
            GpuiAppModalKind::NewCoordinator => self.open_gpui_new_coordinator_modal(message, cx),
            GpuiAppModalKind::MakeCoordinator => self.open_gpui_make_coordinator_modal(message, cx),
            GpuiAppModalKind::Feedback => self.open_gpui_feedback_modal(true, cx),
            GpuiAppModalKind::CreateLinearTicket => {
                self.open_gpui_create_linear_ticket_modal(message, cx)
            }
            GpuiAppModalKind::WorkLinkPicker => self.open_gpui_work_link_picker_modal(message, cx),
            GpuiAppModalKind::NativeModeIntro => self.open_gpui_native_mode_intro_modal(cx),
            GpuiAppModalKind::CoordinatorsV2Intro => self.open_gpui_coordinators_v2_intro_modal(cx),
            kind if kind.is_settings_modal_entry() => {
                self.open_gpui_settings_modal(kind, message, cx)
            }
            _ => {}
        }
    }

    /// Opens an explicit preview modal on `gpui-web` when `?previewModal=nativeModeIntro`,
    /// `coordinatorsV2Intro`, `settings` or `feedback` (Send Bug / Feedback) is in the query string (used for visual verification and
    /// screenshots; normal `gpui-web` visits never auto-open the desktop first-launch modal).
    /// `settings` waits for the first settings read so the window opens on the saved values.
    pub(crate) fn maybe_open_web_preview_modal(&mut self, cx: &mut Context<Self>) {
        use std::sync::atomic::{AtomicBool, Ordering};
        static OPENED: AtomicBool = AtomicBool::new(false);
        if OPENED.load(Ordering::Relaxed) || self.native_app_modal_kind().is_some() {
            return;
        }
        let search = web_sys::window()
            .and_then(|w| w.location().search().ok())
            .unwrap_or_default();
        let open_native = search.contains("previewModal=nativeModeIntro");
        let open_cv2 = search.contains("previewModal=coordinatorsV2Intro");
        let open_settings = search.contains("previewModal=settings");
        let open_feedback = search.contains("previewModal=feedback");
        if !open_native && !open_cv2 && !open_settings && !open_feedback {
            return;
        }
        if open_settings && self.settings_window.is_some() {
            return;
        }
        OPENED.store(true, Ordering::Relaxed);
        let app = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = app.update(cx, |app, cx| {
                if open_settings {
                    // `&settingsTab=<id>&settingsSection=<anchor>` open a page and section, as the
                    // desktop's deep links do (a screenshot of Permissions' activity log dialog).
                    let param = |name: &str| {
                        search
                            .trim_start_matches('?')
                            .split('&')
                            .find_map(|pair| pair.strip_prefix(name)?.strip_prefix('='))
                            .map(str::to_string)
                    };
                    let mut open = serde_json::json!({ "modal": "settings", "type": "open" });
                    if let Some(tab) = param("settingsTab") {
                        open["initialTab"] = tab.into();
                    }
                    if let Some(section) = param("settingsSection") {
                        open["initialSection"] = section.into();
                    }
                    app.open_app_modal_from_bridge(open, cx);
                } else if open_feedback {
                    app.open_gpui_feedback_modal(true, cx);
                } else if open_cv2 {
                    app.open_gpui_coordinators_v2_intro_modal(cx);
                } else {
                    app.open_gpui_native_mode_intro_modal(cx);
                }
            });
        });
    }

    /// Opens the Native mode announcement modal in `gpui-web` as a safe no-op preview (matching
    /// desktop's `open_native_mode_intro_preview`): never writes `agentSessionMode` or switches
    /// running sessions, and never auto-opens on normal `gpui-web` visits.
    pub(crate) fn open_gpui_native_mode_intro_modal(&mut self, cx: &mut Context<Self>) {
        use crate::app::window::{
            GpuiNativeModeIntroModalWindow, NATIVE_MODE_INTRO_MODAL_INITIAL_HEIGHT,
            NATIVE_MODE_INTRO_MODAL_WIDTH, NativeModeIntroCommand, NativeModeIntroHost,
            NativeModeIntroModalConfig,
        };
        let config = NativeModeIntroModalConfig {
            palette: self.gpui_native_dialog_palette(),
        };
        let host: NativeModeIntroHost =
            self.native_app_modal_host(cx, |app, command, cx| match command {
                NativeModeIntroCommand::TurnOn | NativeModeIntroCommand::Dismiss => {
                    app.release_native_app_modal_window(GpuiAppModalKind::NativeModeIntro, cx);
                    cx.notify();
                }
            });
        self.open_native_app_modal(
            GpuiAppModalKind::NativeModeIntro,
            NATIVE_MODE_INTRO_MODAL_WIDTH,
            NATIVE_MODE_INTRO_MODAL_INITIAL_HEIGHT,
            move |window, cx| {
                cx.new(|cx| GpuiNativeModeIntroModalWindow::new(config, host, window, cx))
            },
            cx,
        );
    }

    pub(crate) fn open_gpui_coordinators_v2_intro_modal(&mut self, cx: &mut Context<Self>) {
        use crate::app::window::{
            COORDINATORS_V2_INTRO_MODAL_INITIAL_HEIGHT, COORDINATORS_V2_INTRO_MODAL_WIDTH,
            CoordinatorsV2IntroCommand, CoordinatorsV2IntroHost, CoordinatorsV2IntroModalConfig,
            GpuiCoordinatorsV2IntroModalWindow,
        };
        let config = CoordinatorsV2IntroModalConfig {
            palette: self.gpui_native_dialog_palette(),
        };
        let host: CoordinatorsV2IntroHost =
            self.native_app_modal_host(cx, |app, command, cx| match command {
                CoordinatorsV2IntroCommand::LookAtNumbers => {
                    app.release_native_app_modal_window(GpuiAppModalKind::CoordinatorsV2Intro, cx);
                    cx.spawn(async move |this, cx| {
                        let result = crate::app::gx_store::gx_rpc(
                            None,
                            "/api/openCoordinatorsV2NumbersPage",
                            serde_json::json!({}),
                        )
                        .await;
                        let _ = this.update(cx, |app, cx| match result {
                            Ok(value) => {
                                if let Some(url) = value
                                    .get("url")
                                    .and_then(serde_json::Value::as_str)
                                    .filter(|u| !u.is_empty())
                                {
                                    if let Some(win) = web_sys::window() {
                                        let _ = win.open_with_url_and_target(url, "_blank");
                                    }
                                }
                            }
                            Err(err) => {
                                app.dispatch_gpui_app_modal_toast(
                                    "error",
                                    "Could not open numbers page",
                                    &err.message,
                                    cx,
                                );
                            }
                        });
                    })
                    .detach();
                }
                CoordinatorsV2IntroCommand::Dismiss => {
                    app.release_native_app_modal_window(GpuiAppModalKind::CoordinatorsV2Intro, cx);
                    cx.notify();
                }
            });
        self.open_native_app_modal(
            GpuiAppModalKind::CoordinatorsV2Intro,
            COORDINATORS_V2_INTRO_MODAL_WIDTH,
            COORDINATORS_V2_INTRO_MODAL_INITIAL_HEIGHT,
            move |window, cx| {
                cx.new(|cx| GpuiCoordinatorsV2IntroModalWindow::new(config, host, window, cx))
            },
            cx,
        );
    }

    pub(crate) fn close_app_modal_from_bridge(&mut self, cx: &mut Context<Self>) {
        self.remove_native_app_modal_window(cx);
    }

    /// Opens `kind` as an overlay window centred on the page, replacing any open dialog. Settings
    /// (and the pages that open it) has a slot of its own, as on the desktop, so a dialog it opens
    /// shows over it instead of closing it.
    pub(crate) fn open_native_app_modal<V: crate::app::window::ModalCornerClose>(
        &mut self,
        kind: GpuiAppModalKind,
        width: f32,
        initial_height: f32,
        build: impl FnOnce(&mut Window, &mut gpui::App) -> gpui::Entity<V>,
        cx: &mut Context<Self>,
    ) {
        let settings = kind.is_settings_modal_entry();
        self.remove_native_app_modal_window(cx);
        if settings {
            self.remove_settings_window(cx);
        }
        let page = web_sys::window()
            .map(|window| {
                let dimension = |value: Result<wasm_bindgen::JsValue, wasm_bindgen::JsValue>| {
                    value.ok().and_then(|value| value.as_f64()).unwrap_or(800.0) as f32
                };
                (
                    dimension(window.inner_width()),
                    dimension(window.inner_height()),
                )
            })
            .unwrap_or((1280.0, 800.0));
        let (width, initial_height) = if kind.is_large_panel() || V::RESIZE_MIN.is_some() {
            // Kept inside the page the way the desktop keeps it on screen.
            let fit = |value: f32, page: f32| {
                let room = page - crate::app::window::MODAL_SCROLL_FIT_SCREEN_MARGIN * 2.0;
                if room > 0.0 { value.min(room) } else { value }
            };
            let (width, height) = kind.large_panel_size(width, initial_height);
            (fit(width, page.0), fit(height, page.1))
        } else {
            (width, initial_height)
        };
        let window_size = size(px(width), px(initial_height));
        let bounds =
            Bounds::centered_at(gpui::point(px(page.0 / 2.0), px(page.1 / 2.0)), window_size);
        let options = WindowOptions {
            kind: crate::app::window::popup_frame::child_window_kind(),
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            focus: true,
            show: true,
            is_resizable: V::RESIZE_MIN.is_some(),
            window_min_size: V::RESIZE_MIN
                .map(|(w, h)| size(px(w.min(width)), px(h.min(initial_height)))),
            is_minimizable: false,
            titlebar: None,
            ..Default::default()
        };
        let view_slot: Rc<RefCell<Option<gpui::AnyEntity>>> = Rc::new(RefCell::new(None));
        let view_out = view_slot.clone();
        let palette = self.gpui_native_modal_palette();
        let window_border = palette.window_border();
        let window = cx
            .open_window(options, move |window, cx| {
                crate::app::window::popup_frame::frame_app_modal_window(window, window_border);
                window.activate_window();
                let view = build(window, cx);
                *view_out.borrow_mut() = Some(view.clone().into_any());
                let frame = cx.new(|_| {
                    let frame = crate::app::window::ModalWindowFrame::new(view, palette);
                    if kind.on_card() {
                        frame.on_card(None)
                    } else {
                        frame
                    }
                });
                cx.new(|cx| Root::new(frame, window, cx).bg(gpui::transparent_black()))
            })
            .ok();
        if window.is_some() {
            frame_modal_canvas(window_border, palette.glass);
        }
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

    /// The desktop's helper of the same name (native_app_modal_lifecycle.rs): every chat's floating
    /// controls step down while a dialog is open over the page.
    pub(crate) fn sync_app_modal_over_chat(&self, cx: &mut gpui::Context<Self>) {
        self.hand_toasts_to_settings(self.web_host.toasts.view.clone(), cx);
        crate::app::native_chat::frosted_overlay_window::set_app_modal_over_chat(
            self.native_app_modal.is_some() || self.settings_window.is_some(),
            cx,
        );
    }

    /// Drops the handle after a dialog removed its own window.
    pub(crate) fn release_native_app_modal_window(
        &mut self,
        kind: GpuiAppModalKind,
        cx: &mut Context<Self>,
    ) {
        if kind.is_settings_modal_entry() {
            if self.settings_window.as_ref().map(|modal| modal.kind) == Some(kind) {
                self.settings_window = None;
                self.sync_app_modal_over_chat(cx);
            }
            return;
        }
        if self.native_app_modal_kind() == Some(kind) {
            self.native_app_modal = None;
            self.sync_app_modal_over_chat(cx);
        }
    }

    /// Closes the Settings window, if open.
    pub(crate) fn remove_settings_window(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(modal) = self.settings_window.take() else {
            return false;
        };
        self.sync_app_modal_over_chat(cx);
        modal
            .window
            .update(cx, |_root, window, _cx| window.remove_window())
            .is_ok()
    }

    pub(crate) fn remove_native_app_modal_window(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(modal) = self.native_app_modal.take() else {
            return false;
        };
        self.sync_app_modal_over_chat(cx);
        // Quick Access's controller stops publishing when its window goes, as on the desktop.
        if crate::app::window::quick_access::QuickAccessTabId::from_modal_kind(modal.kind).is_some()
        {
            self.dispatch_gpui_quick_access_command(serde_json::json!({ "type": "closed" }), cx);
        }
        modal
            .window
            .update(cx, |_root, window, _cx| window.remove_window())
            .is_ok()
    }

    /// A host message meant for the open dialog (the Delayed Send agent list, a worktree result).
    pub(crate) fn receive_native_app_modal_message(
        &mut self,
        message: &Value,
        cx: &mut Context<Self>,
    ) -> bool {
        match self.native_app_modal_kind() {
            Some(GpuiAppModalKind::DelayedSend) => {
                self.receive_gpui_delayed_send_modal_message(message, cx)
            }
            Some(GpuiAppModalKind::Worktree) => {
                self.receive_gpui_create_worktree_modal_message(message, cx)
            }
            _ => false,
        }
    }
}
