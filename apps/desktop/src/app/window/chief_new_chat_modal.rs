//! "Start a new chat with Main Hub?": what New Chat always asks first.
//!
//! CDXC:Chief 2026-12-14 DECISION:
//! User (Q1557 note): "remove ask before new chat, make that always on (just fully remove this
//! setting)". The question always shows; the `chiefConfirmNewChat` setting, its Settings row, its
//! menu row and this dialog's "Don't ask again" box are gone. Supersedes the box of Q1910.
//! Change Agent keeps the chat since 2026-12-24 (joined_chat/role.rs in gxserver), so it asks this
//! only when it takes a new chat: an older computer, or an agent with no chat view.
//!
//! SEE-ALSO: apps/desktop/src/app/native_sidebar/chief.rs (opens it and runs the change),
//! server/src/chief/session.rs (CDXC:Chief 2026-11-08 DECISION on New Chat, Q1910).
use super::native_modal_kit::*;
use gpui::{App, Context, FocusHandle, IntoElement, KeyDownEvent, Render, SharedString, Window};
use std::rc::Rc;

pub(crate) const CHIEF_NEW_CHAT_MODAL_WIDTH: f32 = 440.0;
/// First-frame height only; the window is resized to the measured layout on the first prepaint.
pub(crate) const CHIEF_NEW_CHAT_MODAL_INITIAL_HEIGHT: f32 = 200.0;

/// What the dialog asks its host to do. The dialog removes its own window before sending either.
pub(crate) enum ChiefNewChatModalCommand {
    /// "New Chat" or Enter.
    Start,
    /// "Cancel", Escape or the corner close.
    Cancel,
}

pub(crate) type ChiefNewChatModalHost = Rc<dyn Fn(ChiefNewChatModalCommand, &mut App)>;

pub(crate) struct GpuiChiefNewChatModalWindow {
    host: ChiefNewChatModalHost,
    palette: ModalPalette,
    title: SharedString,
    message: SharedString,
    confirm_label: SharedString,
    fit: ModalFit,
    focus_handle: FocusHandle,
}

impl GpuiChiefNewChatModalWindow {
    /// `title`, `message` and `confirm_label` differ for New Chat and Change Agent.
    pub(crate) fn new(
        palette: ModalPalette,
        host: ChiefNewChatModalHost,
        title: String,
        message: String,
        confirm_label: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);
        Self {
            host,
            palette,
            title: title.into(),
            message: message.into(),
            confirm_label: confirm_label.into(),
            fit: ModalFit::new(),
            focus_handle,
        }
    }

    fn close_window_and_send(
        &mut self,
        command: ChiefNewChatModalCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.remove_window();
        (self.host)(command, cx);
    }

    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_window_and_send(ChiefNewChatModalCommand::Start, window, cx);
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "enter" => self.start(window, cx),
            "escape" => self.close_window_and_send(ChiefNewChatModalCommand::Cancel, window, cx),
            _ => return,
        }
        cx.stop_propagation();
    }
}

impl Render for GpuiChiefNewChatModalWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let footer = modal_footer(vec![
            modal_action_button(
                &p,
                "chief-new-chat-cancel",
                "Cancel",
                None,
                ModalButtonTone::Neutral,
                false,
                |this, window, cx| {
                    this.close_window_and_send(ChiefNewChatModalCommand::Cancel, window, cx)
                },
                cx,
            ),
            modal_action_button(
                &p,
                "chief-new-chat-start",
                self.confirm_label.clone(),
                None,
                ModalButtonTone::Primary,
                false,
                |this, window, cx| this.start(window, cx),
                cx,
            ),
        ]);
        modal_shell(
            &p,
            "ghostex-gpui-chief-new-chat-modal",
            &self.focus_handle,
            &self.fit,
            Self::on_key_down,
            vec![
                modal_header(&p, self.title.clone(), Some(self.message.clone())).into_any_element(),
            ],
            footer,
            None,
            cx,
        )
    }
}

impl ModalCornerClose for GpuiChiefNewChatModalWindow {
    fn close_from_corner(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_window_and_send(ChiefNewChatModalCommand::Cancel, window, cx);
    }
}
