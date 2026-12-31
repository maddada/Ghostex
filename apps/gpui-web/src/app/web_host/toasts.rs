//! The page's toasts, placed as the desktop places them (window/toast/placement.rs).
use gpui::{AnyElement, AppContext as _, Context, Entity, Styled as _, px};

use crate::GhostexGpuiApp;
use crate::app::window::notice_modal::{
    GpuiNoticeModalWindow, NOTICE_MODAL_INITIAL_HEIGHT, NOTICE_MODAL_WIDTH, NoticeModalHost,
    NoticeModalItem,
};
use crate::app::window::toast::{
    BesideSidebar, GPUI_APP_TOAST_DEFAULT_DURATION_MS, GPUI_APP_TOAST_WIDTH,
    GPUI_SWITCH_REQUEST_TOAST_DURATION_MS, GPUI_SWITCH_REQUEST_TOAST_ID, GpuiAppToast,
    GpuiAppToastAction, GpuiAppToastLevel, GpuiAppToastWindow, GpuiChatUndoToast,
    GpuiSwitchRequestToast, ToastPlacement, ToastTimes, gpui_app_toast_from_bridge_message,
    gpui_app_toast_without_repeats, gpui_normalized_app_toast_description,
    gpui_switch_request_now_ms, switch_request_hotkey_chord,
};

#[derive(Default)]
pub(crate) struct WebToasts {
    toasts: Vec<GpuiAppToast>,
    sidebar_toast_ids: std::collections::HashSet<String>,
    pub(super) view: Option<Entity<GpuiAppToastWindow>>,
    pub(super) sidebar_view: Option<Entity<GpuiAppToastWindow>>,
    id_counter: u64,
    epoch: u64,
    times: ToastTimes,
}

impl GhostexGpuiApp {
    /// The desktop sends this to the open app modal's toast layer, or to the app toast window when no modal is open. The page has one toast stack for both.
    pub(crate) fn dispatch_gpui_app_modal_toast(
        &mut self,
        level: &str,
        title: &str,
        description: &str,
        cx: &mut Context<Self>,
    ) {
        self.dispatch_gpui_workspace_action_toast(level, title, description, cx);
    }

    pub(crate) fn dispatch_gpui_workspace_action_toast(
        &mut self,
        level: &str,
        title: &str,
        description: &str,
        cx: &mut Context<Self>,
    ) {
        self.raise_gpui_workspace_action_toast(None, level, title, description, cx);
    }

    /// The desktop's twin (modals/modal_messages_and_toasts.rs): it takes the place of the toast
    /// that says `words` already.
    pub(crate) fn dispatch_gpui_workspace_action_toast_once(
        &mut self,
        words: &str,
        level: &str,
        title: &str,
        description: &str,
        cx: &mut Context<Self>,
    ) {
        let mut shown = self.web_host.toasts.toasts.iter();
        let same =
            shown.find(|toast| toast.title == words || toast.description.as_deref() == Some(words));
        let id = same.map(|toast| toast.id.clone());
        self.raise_gpui_workspace_action_toast(id, level, title, description, cx);
    }

    fn raise_gpui_workspace_action_toast(
        &mut self,
        id: Option<String>,
        level: &str,
        title: &str,
        description: &str,
        cx: &mut Context<Self>,
    ) {
        let id = id.unwrap_or_else(|| {
            let toasts = &mut self.web_host.toasts;
            toasts.id_counter = toasts.id_counter.wrapping_add(1);
            format!("gpui-app-toast-{}", toasts.id_counter)
        });
        self.upsert_gpui_app_toast(
            GpuiAppToast {
                id,
                copy_text: None,
                level: GpuiAppToastLevel::from_raw(Some(level)),
                title: title.to_string(),
                description: (!description.is_empty()).then(|| description.to_string()),
                loading: false,
                persistent: false,
                duration_ms: GPUI_APP_TOAST_DEFAULT_DURATION_MS,
                action: None,
                epoch: 0,
            },
            cx,
        );
    }

    pub(crate) fn dispatch_gpui_sidebar_toast(
        &mut self,
        level: &str,
        title: &str,
        description: &str,
        cx: &mut Context<Self>,
    ) {
        self.raise_gpui_sidebar_toast(None, level, title, description, cx);
    }

    pub(crate) fn dispatch_gpui_sidebar_toast_once(
        &mut self,
        words: &str,
        level: &str,
        title: &str,
        description: &str,
        cx: &mut Context<Self>,
    ) {
        let mut shown = self.web_host.toasts.toasts.iter();
        let same =
            shown.find(|toast| toast.title == words || toast.description.as_deref() == Some(words));
        let id = same.map(|toast| toast.id.clone());
        self.raise_gpui_sidebar_toast(id, level, title, description, cx);
    }

    fn raise_gpui_sidebar_toast(
        &mut self,
        id: Option<String>,
        level: &str,
        title: &str,
        description: &str,
        cx: &mut Context<Self>,
    ) {
        let id = id.unwrap_or_else(|| {
            let toasts = &mut self.web_host.toasts;
            toasts.id_counter = toasts.id_counter.wrapping_add(1);
            format!("gpui-app-toast-{}", toasts.id_counter)
        });
        self.upsert_gpui_sidebar_toast(
            GpuiAppToast {
                id,
                copy_text: None,
                level: GpuiAppToastLevel::from_raw(Some(level)),
                title: title.to_string(),
                description: (!description.is_empty()).then(|| description.to_string()),
                loading: false,
                persistent: false,
                duration_ms: GPUI_APP_TOAST_DEFAULT_DURATION_MS,
                action: None,
                epoch: 0,
            },
            cx,
        );
    }

    pub(crate) fn dispatch_gpui_sidebar_toast_with_details(
        &mut self,
        level: &str,
        title: &str,
        description: &str,
        details: &str,
        cx: &mut Context<Self>,
    ) {
        let toasts = &mut self.web_host.toasts;
        toasts.id_counter = toasts.id_counter.wrapping_add(1);
        let id = format!("gpui-app-toast-{}", toasts.id_counter);
        self.upsert_gpui_sidebar_toast(
            GpuiAppToast {
                id,
                copy_text: (!details.trim().is_empty()).then(|| details.to_string()),
                level: GpuiAppToastLevel::from_raw(Some(level)),
                title: title.to_string(),
                description: (!description.is_empty()).then(|| description.to_string()),
                loading: false,
                persistent: false,
                duration_ms: GPUI_APP_TOAST_DEFAULT_DURATION_MS,
                action: None,
                epoch: 0,
            },
            cx,
        );
    }

    pub(crate) fn receive_gpui_app_toast_bridge_message(
        &mut self,
        message: &serde_json::Value,
        cx: &mut Context<Self>,
    ) {
        let toasts = &mut self.web_host.toasts;
        toasts.id_counter = toasts.id_counter.wrapping_add(1);
        let generated_id = format!("gpui-app-toast-{}", toasts.id_counter);
        if let Some(toast) = gpui_app_toast_from_bridge_message(message, generated_id) {
            self.upsert_gpui_app_toast(toast, cx);
        }
    }

    pub(crate) fn receive_gpui_sidebar_toast_bridge_message(
        &mut self,
        message: &serde_json::Value,
        cx: &mut Context<Self>,
    ) {
        let toasts = &mut self.web_host.toasts;
        toasts.id_counter = toasts.id_counter.wrapping_add(1);
        let generated_id = format!("gpui-app-toast-{}", toasts.id_counter);
        if let Some(toast) = gpui_app_toast_from_bridge_message(message, generated_id) {
            self.upsert_gpui_sidebar_toast(toast, cx);
        }
    }

    /// A chat's Undo toast (`gpui_chat_undo_toast_from_bridge_message`), whose Undo runs in `chat`.
    pub(crate) fn receive_chat_undo_toast(
        &mut self,
        message: &serde_json::Value,
        chat: gpui::WeakEntity<crate::app::native_chat::state::NativeChatView>,
        cx: &mut Context<Self>,
    ) {
        let toasts = &mut self.web_host.toasts;
        toasts.id_counter = toasts.id_counter.wrapping_add(1);
        let generated_id = format!("gpui-app-toast-{}", toasts.id_counter);
        if let Some(toast) = crate::app::window::toast::gpui_chat_undo_toast_from_bridge_message(
            message,
            generated_id,
            chat,
        ) {
            self.upsert_gpui_app_toast(toast, cx);
        }
    }

    /// The notice for one drop, or a chat that got another place (native_sidebar/undo.rs on the
    /// desktop).
    pub(crate) fn selection_undo_record(
        &mut self,
        steps: Vec<ghostex_gx_core::SidebarUndoStep>,
        lanes: Option<String>,
        text: String,
        stays: Option<String>,
        _row: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let command = serde_json::json!({ "sidebarUndo": lanes });
        self.show_sidebar_undo(
            command,
            text,
            stays,
            move |app, cx| {
                if let Some(change) = &lanes {
                    app.gx_store_undo_chat_place(change, cx);
                }
                for message in steps.iter().rev().flat_map(|step| &step.reverse) {
                    app.dispatch_native_sidebar_command(message.clone(), cx);
                }
            },
            cx,
        );
    }

    /// The web build shows no "Closed" notice, so there is none to take back.
    pub(crate) fn sidebar_undo_drop_close(
        &mut self,
        _session: &ghostex_gx_core::SessionKey,
        _cx: &mut Context<Self>,
    ) {
    }

    /// The web build records no Undo of its own for list actions.
    pub(crate) fn without_sidebar_undo(&mut self, run: impl FnOnce(&mut Self)) {
        run(self);
    }

    /// The notice for a chat that went to another project (native_sidebar/move_to_project.rs).
    pub(crate) fn moved_chat_undo_record(
        &mut self,
        back: serde_json::Value,
        text: String,
        _row: String,
        cx: &mut Context<Self>,
    ) {
        let command = back.clone();
        self.show_sidebar_undo(
            command,
            text,
            None,
            move |app, cx| app.dispatch_native_sidebar_command(back.clone(), cx),
            cx,
        );
    }

    /// Undo toast with an optional line under the title (used by sidebar rail and Library).
    pub(crate) fn show_undo_notice(
        &mut self,
        title: String,
        description: Option<String>,
        undo: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        self.show_sidebar_undo(
            serde_json::json!({ "railUndo": true }),
            title,
            description,
            undo,
            cx,
        );
    }

    fn show_sidebar_undo(
        &mut self,
        command: serde_json::Value,
        text: String,
        description: Option<String>,
        undo: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        const TOAST_ID: &str = "sidebar-undo";
        let app = cx.weak_entity();
        let run: std::rc::Rc<dyn Fn(&mut gpui::App)> = std::rc::Rc::new(move |cx| {
            let _ = app.update(cx, |app, cx| {
                undo(app, cx);
                app.remove_gpui_app_toast(TOAST_ID, cx);
            });
        });
        let undo = GpuiChatUndoToast {
            chat: gpui::WeakEntity::new_invalid(),
            command,
            label: None,
            run: Some(run),
            clock: Default::default(),
        };
        self.upsert_gpui_sidebar_toast(
            GpuiAppToast {
                id: TOAST_ID.to_string(),
                copy_text: None,
                level: GpuiAppToastLevel::Success,
                title: text,
                description,
                loading: false,
                persistent: false,
                duration_ms: 5_000,
                action: Some(GpuiAppToastAction::ChatUndo(Box::new(undo))),
                epoch: 0,
            },
            cx,
        );
    }

    /// The desktop's `upsert_gpui_app_toast`: same id replaces in place, capped per stack, auto-dismiss guarded by the epoch.
    pub(crate) fn upsert_gpui_app_toast(&mut self, toast: GpuiAppToast, cx: &mut Context<Self>) {
        self.upsert_gpui_app_toast_inner(toast, false, cx);
    }

    pub(crate) fn upsert_gpui_sidebar_toast(
        &mut self,
        toast: GpuiAppToast,
        cx: &mut Context<Self>,
    ) {
        self.upsert_gpui_app_toast_inner(toast, true, cx);
    }

    fn upsert_gpui_app_toast_inner(
        &mut self,
        mut toast: GpuiAppToast,
        sidebar: bool,
        cx: &mut Context<Self>,
    ) {
        toast.description =
            gpui_normalized_app_toast_description(&toast.title, toast.description.as_deref());
        // A toast with a button waits in the centred notice modal instead, as on the desktop
        // (notice_modal_host.rs).
        let Some(toast) = self.app_notice_take(toast, cx) else {
            return;
        };
        // The desktop's repeat rule (CDXC:AppModal 2026-10-24 in `window/toast.rs`).
        let Some(mut toast) = gpui_app_toast_without_repeats(&self.web_host.toasts.toasts, toast)
        else {
            return;
        };
        let toasts = &mut self.web_host.toasts;
        if sidebar {
            toasts.sidebar_toast_ids.insert(toast.id.clone());
        } else {
            toasts.sidebar_toast_ids.remove(&toast.id);
        }
        toasts.epoch = toasts.epoch.wrapping_add(1);
        toast.epoch = toasts.epoch;
        toast.start_undo_clock();
        let auto_dismiss =
            (!toast.persistent).then(|| (toast.id.clone(), toast.epoch, toast.shown_ms()));
        if let Some(existing) = toasts
            .toasts
            .iter_mut()
            .find(|existing| existing.id == toast.id)
        {
            toasts.times.replace(existing, toast);
        } else {
            (toasts.times).insert(&mut toasts.toasts, toast, &toasts.sidebar_toast_ids);
        }
        if let Some((toast_id, epoch, duration_ms)) = auto_dismiss {
            self.start_web_toast_timer((toast_id, epoch, duration_ms), cx);
        }
        if self.web_host.toasts.times.is_held() {
            self.pause_gpui_switch_request_toast(cx);
        }
        self.sync_web_toasts(cx);
    }

    /// The desktop's `schedule_gpui_app_toast_auto_dismiss`.
    fn start_web_toast_timer(&mut self, timer: (String, u64, u64), cx: &mut Context<Self>) {
        self.web_host.toasts.times.start(&timer);
        cx.spawn(async move |this, cx| {
            let (toast_id, epoch, duration_ms) = timer;
            cx.background_executor()
                .timer(std::time::Duration::from_millis(duration_ms))
                .await;
            let _ = this.update(cx, |this, cx| {
                let toasts = &this.web_host.toasts;
                if (toasts.times).leaves(&toasts.toasts, &toast_id, epoch) {
                    this.remove_gpui_app_toast(&toast_id, cx);
                } else {
                    this.sync_web_toasts(cx);
                }
            });
        })
        .detach();
    }

    /// A toast was opened to its whole text, or closed.
    pub(crate) fn set_app_toast_open(
        &mut self,
        toast_id: &str,
        open: bool,
        cx: &mut Context<Self>,
    ) {
        let toasts = &mut self.web_host.toasts;
        let timer = (toasts.times).set_open(toast_id, open, &mut toasts.toasts, &mut toasts.epoch);
        if let Some(timer) = timer {
            self.start_web_toast_timer(timer, cx);
        }
        self.sync_web_toasts(cx);
    }

    /// The desktop's: the pointer came onto the toasts or left them.
    pub(crate) fn hold_app_toasts(
        &mut self,
        stack: gpui::EntityId,
        held: bool,
        cx: &mut Context<Self>,
    ) {
        let toasts = &mut self.web_host.toasts;
        if held {
            if toasts.times.hold(stack) {
                self.pause_gpui_switch_request_toast(cx);
                // The countdowns stand still from here on.
                self.sync_web_toasts(cx);
            }
            return;
        }
        let timers = (toasts.times).release(
            stack,
            &mut toasts.toasts,
            &toasts.sidebar_toast_ids,
            &mut toasts.epoch,
        );
        if toasts.times.is_held() {
            return;
        }
        for timer in timers {
            self.start_web_toast_timer(timer, cx);
        }
        self.resume_gpui_switch_request_toast(cx);
        self.sync_web_toasts(cx);
    }

    /// A notice's button. The page has no Settings, so it says where to go.
    pub(crate) fn run_gpui_app_toast_action(
        &mut self,
        action: &GpuiAppToastAction,
        cx: &mut Context<Self>,
    ) {
        match action {
            GpuiAppToastAction::SwitchRequest(_) => {
                let _ = self.accept_gpui_switch_request_toast(None, cx);
            }
            GpuiAppToastAction::ChatUndo(undo) => undo.run(cx),
            // Raised only by the app, which has the parts (app/first_use.rs).
            GpuiAppToastAction::FirstUsePart { .. } => {}
            GpuiAppToastAction::OpenAccounts { .. } => self.dispatch_gpui_workspace_action_toast(
                "info",
                "Not in the browser",
                "Accounts are in the Ghostex app's Settings > Accounts.",
                cx,
            ),
            GpuiAppToastAction::OpenViewSettings => {
                self.open_gpui_settings_extensions_page(None, cx)
            }
            // Raised only by the app's note after Canvas's boards became drawings
            // (app/canvas/note.rs), which a page does not get.
            GpuiAppToastAction::OpenCanvas => {}
            // Raised only by the app's Updates (app/updates/password.rs), which a page has not.
            GpuiAppToastAction::OpenPasswordTerminal { .. } => {}
            // Desktop only: the web build answers chat file links with its own toast.
            GpuiAppToastAction::OpenChatFileInCode { .. } => {}
            GpuiAppToastAction::OpenAgentSettings | GpuiAppToastAction::InstallAgent { .. } => self
                .dispatch_gpui_workspace_action_toast(
                    "info",
                    "Not in the browser",
                    "Agents are installed in the Ghostex app's Settings > Agents.",
                    cx,
                ),
            GpuiAppToastAction::NativeProjectPathAction { payload, .. } => {
                self.receive_sidebar_native_project_path_action_payload(&payload.to_string(), cx);
            }
            // Raised only by the app's terminal extensions, which a page does not open.
            GpuiAppToastAction::RunInNewTerminal { .. } => {}
            // Raised only by the Linux AppImage updater, which a page does not run.
            GpuiAppToastAction::OpenUpdateDownloadPage => {}
            // Raised only by the app's settings sync notes (gx_store/settings_sync.rs), which a page
            // does not get.
            GpuiAppToastAction::UndoSyncedChange { .. }
            | GpuiAppToastAction::OpenSyncSettings { .. } => {}
            // Raised only by the Linux app at launch (display_scale_offer.rs); a page's size
            // follows the browser.
            GpuiAppToastAction::ResetInterfaceScale => {}
            // Raised only by the Mac app's SpaceO watch (os_integration/spaceo_heal.rs); Repair
            // runs SpaceO's operator recovery on that Mac, which a page must not start.
            GpuiAppToastAction::RepairSpaceo => {}
            // Raised only by the app's own installs (os_integration/toast_and_status_dispatch.rs
            // `dispatch_gpui_setup_failure`), which a page does not run.
            GpuiAppToastAction::RetrySetupStep { .. } => {}
            // Raised only by the app's approval cards (app/owner_security/ui.rs); approving needs
            // the computer's own key store and presence prompt, which a page has not.
            GpuiAppToastAction::SecurityApproval { .. } => {}
            // Raised only by the app's approval notices (app/owner_security/ui.rs); asking to
            // manage a computer needs this computer's own owner keys, which a page has not.
            GpuiAppToastAction::AskToManage { .. } => {}
            // Raised only by the desktop app, whose web pages a browser page does not draw
            // (app/windowless_switch_back.rs).
            GpuiAppToastAction::WindowlessRestart { .. } => {}
            // A page's calls never ask gxserver to wait for this question
            // (app/project_file_trust.rs); answered for completeness.
            GpuiAppToastAction::ProjectFileTrust { ask_id } => {
                crate::app::project_file_trust::answer(ask_id, true);
            }
            // Raised only by the desktop app, for its own computer's screen
            // (app/remote_screen_state.rs).
            GpuiAppToastAction::RemoteScreenApproval { .. } => {}
        }
    }

    pub(crate) fn remove_gpui_app_toast(&mut self, toast_id: &str, cx: &mut Context<Self>) {
        self.app_notice_remove(toast_id, cx);
        let before = self.web_host.toasts.toasts.len();
        self.web_host
            .toasts
            .toasts
            .retain(|toast| toast.id != toast_id);
        if self.web_host.toasts.toasts.len() != before {
            self.sync_web_toasts(cx);
        }
    }

    fn sync_web_toasts(&mut self, cx: &mut Context<Self>) {
        // A toast given a button after it was raised moves to the notice modal (the desktop's
        // `sync_gpui_app_toast_window`).
        if self
            .web_host
            .toasts
            .toasts
            .iter()
            .any(GpuiAppToast::has_buttons)
        {
            let (notices, toasts) = std::mem::take(&mut self.web_host.toasts.toasts)
                .into_iter()
                .partition(GpuiAppToast::has_buttons);
            self.web_host.toasts.toasts = toasts;
            for notice in notices {
                self.app_notice_insert(notice, cx);
            }
        }
        let state = &mut self.web_host.toasts;
        state
            .sidebar_toast_ids
            .retain(|id| state.toasts.iter().any(|toast| &toast.id == id));
        let (sidebar, main): (Vec<_>, Vec<_>) = state
            .toasts
            .iter()
            .cloned()
            .partition(|toast| state.sidebar_toast_ids.contains(&toast.id));
        let mut sidebar_view = state.sidebar_view.take();
        let mut main_view = state.view.take();
        GpuiAppToastWindow::sync_view(&mut sidebar_view, sidebar, cx);
        GpuiAppToastWindow::sync_view(&mut main_view, main, cx);
        self.web_host.toasts.sidebar_view = sidebar_view;
        self.web_host.toasts.view = main_view;
        let toasts = &mut self.web_host.toasts;
        let stacks =
            [&toasts.sidebar_view, &toasts.view].map(|stack| stack.as_ref().map(Entity::entity_id));
        if let Some(gone) = toasts.times.sync(&toasts.toasts, &stacks) {
            self.hold_app_toasts(gone, false, cx);
        }
        self.hand_toasts_to_settings(self.web_host.toasts.view.clone(), cx);
    }

    pub(crate) fn native_sidebar_toast_view(&self) -> Option<Entity<GpuiAppToastWindow>> {
        (!self.sidebar_toasts_on_rail())
            .then(|| self.web_host.toasts.sidebar_view.clone())
            .flatten()
    }

    pub(crate) fn sidebar_toasts_on_rail(&self) -> bool {
        self.sidebar_layout_collapsed()
            && !self.docked_sidebar_sliding()
            && !self.web_floating_reveal_open()
    }

    /// The page's toasts above the controls of the chat they came from or the open chat, or at
    /// the bottom centre with no chat drawn (window/toast/placement.rs, as the desktop places them),
    /// plus sidebar toasts beside the rail while the sidebar is hidden.
    pub(crate) fn render_web_toasts(&self) -> Option<AnyElement> {
        let main = self.toasts_for_main_window(&self.web_host.toasts.view);
        let beside = self
            .sidebar_toasts_on_rail()
            .then(|| self.web_host.toasts.sidebar_view.clone())
            .flatten()
            .map(|view| BesideSidebar {
                view,
                edge: self.sidebar_rail_width(),
                widest: GPUI_APP_TOAST_WIDTH,
            });
        if main.is_none() && beside.is_none() {
            return None;
        }
        let mut chats = Vec::new();
        if let Some(open) = self.web_visible_session()
            && let Some((_, chat)) = self.native_chats.get(open)
        {
            chats.push(chat.clone());
        }
        chats.extend(self.native_chats.values().map(|(_, chat)| chat.clone()));
        ToastPlacement {
            main,
            beside,
            chats,
        }
        .into_overlay()
    }

    /// The notice modal as an overlay window centred on the page (the desktop's
    /// app/notice_modal_window.rs), separate from the page's one dialog slot so it never closes an
    /// open dialog.
    pub(crate) fn open_app_notice_window(
        &mut self,
        palette: crate::app::window::ModalPalette,
        host: NoticeModalHost,
        items: Vec<NoticeModalItem>,
        cx: &mut Context<Self>,
    ) -> Option<(
        gpui::WindowHandle<gpui_component::Root>,
        Entity<GpuiNoticeModalWindow>,
    )> {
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
        let bounds = gpui::Bounds::centered_at(
            gpui::point(px(page.0 / 2.0), px(page.1 / 2.0)),
            gpui::size(px(NOTICE_MODAL_WIDTH), px(NOTICE_MODAL_INITIAL_HEIGHT)),
        );
        let options = gpui::WindowOptions {
            kind: crate::app::window::popup_frame::child_window_kind(),
            window_bounds: Some(gpui::WindowBounds::Windowed(bounds)),
            focus: true,
            show: true,
            is_resizable: false,
            is_minimizable: false,
            titlebar: None,
            ..Default::default()
        };
        let slot: std::rc::Rc<std::cell::RefCell<Option<Entity<GpuiNoticeModalWindow>>>> =
            Default::default();
        let out = slot.clone();
        let window_border = palette.window_border();
        let window = cx
            .open_window(options, move |window, cx| {
                crate::app::window::popup_frame::frame_app_modal_window(window, window_border);
                window.activate_window();
                let view =
                    cx.new(|cx| GpuiNoticeModalWindow::new(palette, host, items, window, cx));
                *out.borrow_mut() = Some(view.clone());
                let frame = cx.new(|_| {
                    crate::app::window::ModalWindowFrame::new(view, palette).on_card(None)
                });
                cx.new(|cx| {
                    gpui_component::Root::new(frame, window, cx).bg(gpui::transparent_black())
                })
            })
            .ok()?;
        let view = slot.borrow_mut().take()?;
        Some((window, view))
    }

    /// The page gives focus back by itself when the notice window goes.
    pub(crate) fn app_notice_window_closed(&mut self, _cx: &mut Context<Self>) {}

    /// Shows (or replaces in place, latest wins) an agent switch-request toast in gpui-web.
    pub(crate) fn show_gpui_switch_request_toast(
        &mut self,
        machine: ghostex_gx_core::MachineId,
        request: ghostex_gx_protocol::SwitchRequest,
        cx: &mut Context<Self>,
    ) {
        let machine_id = machine.remote_id().map(str::to_string);
        let primary_label = if request.primary_label.trim().is_empty() {
            "Switch".to_string()
        } else {
            request.primary_label.clone()
        };
        let description = request.subtitle.clone();
        let switch_request = GpuiSwitchRequestToast {
            external_url: request.external_url.clone(),
            external_browser: request.external_browser == Some(true),
            icon: request.icon.clone(),
            primary_label,
            machine_id,
            request: request.clone(),
            started_at_ms: gpui_switch_request_now_ms(),
            remaining_ms: GPUI_SWITCH_REQUEST_TOAST_DURATION_MS,
            paused: false,
        };
        let title = if request.title.trim().is_empty() {
            "Switch view".to_string()
        } else {
            request.title
        };
        self.upsert_gpui_app_toast(
            GpuiAppToast {
                id: GPUI_SWITCH_REQUEST_TOAST_ID.to_string(),
                level: GpuiAppToastLevel::Info,
                title,
                description,
                copy_text: None,
                action: Some(GpuiAppToastAction::SwitchRequest(Box::new(switch_request))),
                loading: false,
                persistent: false,
                duration_ms: GPUI_SWITCH_REQUEST_TOAST_DURATION_MS,
                epoch: 0,
            },
            cx,
        );
    }

    pub(crate) fn has_gpui_switch_request_toast(&self) -> bool {
        self.web_host
            .toasts
            .toasts
            .iter()
            .any(|toast| toast.id == GPUI_SWITCH_REQUEST_TOAST_ID)
    }

    pub(crate) fn pause_gpui_switch_request_toast(&mut self, cx: &mut Context<Self>) {
        let now = gpui_switch_request_now_ms();
        let mut changed = false;
        self.web_host.toasts.epoch = self.web_host.toasts.epoch.wrapping_add(1);
        let next_epoch = self.web_host.toasts.epoch;
        if let Some(toast) = self
            .web_host
            .toasts
            .toasts
            .iter_mut()
            .find(|toast| toast.id == GPUI_SWITCH_REQUEST_TOAST_ID)
        {
            if let Some(GpuiAppToastAction::SwitchRequest(sr)) = &mut toast.action {
                if !sr.paused {
                    let elapsed = now.saturating_sub(sr.started_at_ms);
                    sr.remaining_ms = sr.remaining_ms.saturating_sub(elapsed).max(3_000);
                    sr.paused = true;
                    toast.epoch = next_epoch;
                    changed = true;
                }
            }
        }
        if changed {
            self.sync_web_toasts(cx);
        }
    }

    pub(crate) fn resume_gpui_switch_request_toast(&mut self, cx: &mut Context<Self>) {
        let now = gpui_switch_request_now_ms();
        let mut schedule: Option<(String, u64, u64)> = None;
        self.web_host.toasts.epoch = self.web_host.toasts.epoch.wrapping_add(1);
        let next_epoch = self.web_host.toasts.epoch;
        if let Some(toast) = self
            .web_host
            .toasts
            .toasts
            .iter_mut()
            .find(|toast| toast.id == GPUI_SWITCH_REQUEST_TOAST_ID)
        {
            if let Some(GpuiAppToastAction::SwitchRequest(sr)) = &mut toast.action {
                if sr.paused {
                    sr.paused = false;
                    sr.started_at_ms = now;
                    toast.epoch = next_epoch;
                    schedule = Some((toast.id.clone(), next_epoch, sr.remaining_ms));
                }
            }
        }
        if let Some((toast_id, epoch, remaining_ms)) = schedule {
            self.start_web_toast_timer((toast_id, epoch, remaining_ms), cx);
            self.sync_web_toasts(cx);
        }
    }

    pub(crate) fn accept_gpui_switch_request_toast(
        &mut self,
        _window: Option<&mut gpui::Window>,
        cx: &mut Context<Self>,
    ) -> bool {
        let sr = self
            .web_host
            .toasts
            .toasts
            .iter()
            .find(|toast| toast.id == GPUI_SWITCH_REQUEST_TOAST_ID)
            .and_then(|toast| match &toast.action {
                Some(GpuiAppToastAction::SwitchRequest(sr)) => Some((**sr).clone()),
                _ => None,
            });
        let Some(sr) = sr else {
            return false;
        };
        self.remove_gpui_app_toast(GPUI_SWITCH_REQUEST_TOAST_ID, cx);
        let machine = match sr.machine_id {
            Some(id) => ghostex_gx_core::MachineId::Remote(id),
            None => ghostex_gx_core::MachineId::Local,
        };
        match sr.request.action.as_str() {
            "focusSession" | "renameCommand" => {
                if let (Some(project_id), Some(session_id)) =
                    (sr.request.project_id.clone(), sr.request.session_id.clone())
                {
                    let key = ghostex_gx_core::SessionKey {
                        machine,
                        project_id,
                        session_id,
                    };
                    let terminal = self.show_terminal;
                    self.web_open_session_in_work_area(key, terminal, cx);
                }
            }
            "openBrowser" | "openBrowserPane" => {
                if let Some(url) = sr.external_url.as_deref() {
                    crate::app::helpers::gpui_open_external_url(url, cx);
                }
            }
            "openPage" => self.open_agent_page(&sr.request.payload, machine, cx),
            "focusGroup" | "switchProject" => {
                if let Some(project_id) = sr.request.project_id.as_deref() {
                    if let Some(session) = self
                        .gx_store
                        .sidebar_view()
                        .groups
                        .iter()
                        .find(|group| {
                            group.core.group_id == project_id || group.core.storage_id == project_id
                        })
                        .and_then(|group| group.core.sessions.first())
                        .and_then(|session| session.row.key.clone())
                    {
                        let terminal = self.show_terminal;
                        self.web_open_session_in_work_area(session, terminal, cx);
                    }
                }
            }
            _ => {
                self.dispatch_gpui_workspace_action_toast(
                    "info",
                    "Not in the browser",
                    "This switch action is available in the Ghostex desktop app.",
                    cx,
                );
            }
        }
        true
    }

    /// The browser toast's Always (#762): saves "Let agents open and switch pages without asking"
    /// on the computer through gxserver, as the chat's own settings switches do, then opens the
    /// page as Open does.
    pub(crate) fn always_accept_gpui_switch_request_toast(
        &mut self,
        cx: &mut Context<Self>,
    ) -> bool {
        let mut patch = serde_json::Map::new();
        patch.insert(
            ghostex_settings_catalog::help::AGENT_PAGES_OPEN_WITHOUT_ASKING_SETTING.to_string(),
            serde_json::Value::Bool(true),
        );
        let mut settings = crate::shared_settings::shared_sidebar_settings_snapshot()
            .object()
            .clone();
        settings.extend(patch.clone());
        crate::shared_settings::install(settings);
        cx.spawn(async move |_, _| {
            let _ = crate::app::gx_store::gx_rpc(
                None,
                "/api/dispatchRendererCommand",
                serde_json::json!({
                    "action": "updateSettingsPatch",
                    "payload": { "patch": patch, "source": "toast:always" },
                }),
            )
            .await;
        })
        .detach();
        self.accept_gpui_switch_request_toast(None, cx)
    }

    /// Flips a visible page toast's External browser switch (#762, Q5026): it is the computer's
    /// "Agents open pages in" (on = My default browser, off = Ghostex Browser), saved through
    /// gxserver as the toast's Always is. A page opened here always goes to this browser, so on
    /// the web page the switch decides where agents' later pages open on the computer.
    pub(crate) fn toggle_gpui_switch_request_external_browser(
        &mut self,
        cx: &mut Context<Self>,
    ) -> bool {
        let mut flipped = None;
        if let Some(toast) = self
            .web_host
            .toasts
            .toasts
            .iter_mut()
            .find(|toast| toast.id == GPUI_SWITCH_REQUEST_TOAST_ID)
            && let Some(GpuiAppToastAction::SwitchRequest(sr)) = &mut toast.action
            && sr.external_url.is_some()
        {
            sr.external_browser = !sr.external_browser;
            flipped = Some((sr.external_browser, sr.machine_id.is_none()));
        }
        let Some((on, local)) = flipped else {
            return false;
        };
        if local {
            let value = if on {
                "system-default-browser"
            } else {
                "internal-browser"
            };
            let mut settings = crate::shared_settings::shared_sidebar_settings_snapshot()
                .object()
                .clone();
            settings.insert(
                "agentPreviewBrowser".to_string(),
                serde_json::Value::String(value.to_string()),
            );
            crate::shared_settings::install(settings);
            cx.spawn(async move |_, _| {
                let _ = crate::app::gx_store::gx_rpc(
                    None,
                    "/api/dispatchRendererCommand",
                    serde_json::json!({
                        "action": "updateSettingsPatch",
                        "payload": {
                            "patch": { "agentPreviewBrowser": value },
                            "source": "toast:external-browser",
                        },
                    }),
                )
                .await;
            })
            .detach();
        }
        self.sync_web_toasts(cx);
        true
    }

    pub(crate) fn handle_web_switch_request_key_down(
        &mut self,
        event: &gpui::KeyDownEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.has_gpui_switch_request_toast() {
            return false;
        }
        let mac = crate::terminal_element::uses_macos_text_editing();
        if switch_request_hotkey_chord("acceptSwitchRequestToast")
            .as_deref()
            .is_some_and(|chord| web_keystroke_matches_chord(&event.keystroke, chord, mac))
        {
            return self.accept_gpui_switch_request_toast(None, cx);
        }
        if switch_request_hotkey_chord("openSwitchRequestExternal")
            .as_deref()
            .is_some_and(|chord| web_keystroke_matches_chord(&event.keystroke, chord, mac))
        {
            return self.toggle_gpui_switch_request_external_browser(cx);
        }
        false
    }
}

fn web_keystroke_matches_chord(keystroke: &gpui::Keystroke, chord: &str, mac: bool) -> bool {
    let mut want_cmd = false;
    let mut want_ctrl = false;
    let mut want_alt = false;
    let mut want_shift = false;
    let mut want_key: Option<&str> = None;
    for part in chord.split('+') {
        let part = part.trim();
        if part.eq_ignore_ascii_case("cmd") || part.eq_ignore_ascii_case("command") {
            if mac {
                want_cmd = true;
            } else {
                want_ctrl = true;
            }
        } else if part.eq_ignore_ascii_case("ctrl") || part.eq_ignore_ascii_case("control") {
            want_ctrl = true;
        } else if part.eq_ignore_ascii_case("alt") || part.eq_ignore_ascii_case("option") {
            want_alt = true;
        } else if part.eq_ignore_ascii_case("shift") {
            want_shift = true;
        } else if !part.is_empty() {
            want_key = Some(part);
        }
    }
    let Some(want_key) = want_key else {
        return false;
    };
    keystroke.modifiers.platform == want_cmd
        && keystroke.modifiers.control == want_ctrl
        && keystroke.modifiers.alt == want_alt
        && keystroke.modifiers.shift == want_shift
        && keystroke.key.eq_ignore_ascii_case(want_key)
}
