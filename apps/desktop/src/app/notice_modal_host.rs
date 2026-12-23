//! The queue behind the notice modal: every app toast that carries a button comes here instead of
//! the toast stack, and waits in the centred modal (window/notice_modal.rs) until it is answered.
//! The desktop and the GPUI web build compile this file; each opens the modal's window its own way
//! (`open_app_notice_window`: app/notice_modal_window.rs here, web_host/toasts.rs on the page).
//!
//! SEE-ALSO: apps/desktop/src/app/window/notice_modal.rs (the CDXC:AppModal 2026-11-08 DECISION).

use gpui::{
    AnyElement, Entity, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, WindowHandle, px,
};
use gpui_component::{Root, h_flex};

use crate::GhostexGpuiApp;
use crate::app::consts::TITLEBAR_CONTROL_HEIGHT;
use crate::app::helpers::{
    chrome_uses_light_appearance, titlebar_active_text_color, titlebar_popup_menu_hover_color,
    titlebar_svg_icon,
};
use crate::app::window::native_modal_kit::{approve_presence_hint, this_computer_place};
use crate::app::window::notice_modal::{
    GpuiNoticeModalWindow, NoticeModalChoice, NoticeModalCommand, NoticeModalHost, NoticeModalItem,
    NoticeModalPairing, NoticeModalTone,
};
use crate::app::window::toast::{
    GpuiAppToast, GpuiAppToastAction, GpuiAppToastLevel, RemoteScreenDecision,
    gpui_app_toast_without_repeats,
};

/// The notices waiting for an answer and the modal that shows them.
#[derive(Default)]
pub(crate) struct AppNotices {
    /// Oldest first; the first one not put aside is shown.
    pub(crate) queue: Vec<GpuiAppToast>,
    /// Approvals closed without an answer: still waiting, back in the modal with the next notice.
    pub(crate) set_aside: Vec<String>,
    pub(crate) window: Option<(WindowHandle<Root>, Entity<GpuiNoticeModalWindow>)>,
    /// A notice arrived while another app was frontmost: its modal opens when the user comes back
    /// to Ghostex (`release_app_notices_held_for_return`), never over the app they are in.
    pub(crate) held: bool,
}

impl GpuiAppToast {
    /// A toast with a button (an action, or Copy details) is shown as a notice modal instead.
    /// Switch-request toasts (`GpuiAppToastAction::SwitchRequest`) stay inline in the bottom-center
    /// toast stack (CDXC:SwitchRequests 2026-11-23, Q4706), and so does a chat's Undo toast
    /// (`GpuiAppToastAction::ChatUndo`, Q4931: the small toast with Undo the user asked for).
    pub(crate) fn has_buttons(&self) -> bool {
        (self.action.is_some()
            && !matches!(
                self.action,
                Some(GpuiAppToastAction::SwitchRequest(_) | GpuiAppToastAction::ChatUndo(_))
            ))
            || self.copy_text.is_some()
    }

    fn is_approval(&self) -> bool {
        matches!(
            self.action,
            Some(
                GpuiAppToastAction::SecurityApproval { .. }
                    | GpuiAppToastAction::RemoteScreenApproval { .. }
            )
        )
    }
}

/// "This Mac" for a row value; another computer's name as it is.
fn capitalized_place(place: &str) -> String {
    match place.strip_prefix("this ") {
        Some(rest) => format!("This {rest}"),
        None => place.to_string(),
    }
}

/// "Let the agents on studio and this computer reach each other" ends with a full stop.
fn sentence(text: &str) -> String {
    let text = text.trim();
    if text.ends_with(['.', '!', '?']) {
        text.to_string()
    } else {
        format!("{text}.")
    }
}

/*
CDXC:Security 2026-11-17 DECISION:
User, on the approval cards page (docs/2026-11-17/approval-ux/index.html): Q3720 "A card in the middle", Q3721 "Big boxes", Q3722 "Let … ?". An approval the app knows (a computer joining, a phone, a pairing code, another app asking to manage a computer) shows one plain question naming both sides, one line on what Approve lets it do, the words to check big with one line, then Deny and Approve (`ghostex_gx_protocol::plain_ask`). "Let this Mac manage <computer> again?" shows the plain words written for it (`owner_security::old_key_unlock_card`) and the name the computer gives itself, not the request's own sentence, which it used to. Anything else keeps gxserver's sentence with who asked, now named by its computer.
*/
/// How the modal draws `toast`.
fn notice_item(toast: &GpuiAppToast) -> NoticeModalItem {
    // "Trust <project>'s project file?" (app/project_file_trust.rs): asked like an approval, so
    // Enter never trusts, with the two buttons the user picked (Q5829): Not now, Trust this project.
    if let Some(GpuiAppToastAction::ProjectFileTrust { .. }) = &toast.action {
        return NoticeModalItem {
            id: toast.id.clone(),
            tone: NoticeModalTone::Approval,
            title: toast.title.clone(),
            message: toast.description.clone(),
            source: Vec::new(),
            action_label: Some("Trust this project".to_string()),
            deny_label: Some("Not now".to_string()),
            copy_text: None,
            hint: None,
            middle_label: None,
            pairing: None,
            choice: None,
        };
    }
    // Windowless web views' cards (app/windowless_switch_back.rs): their own word on Close.
    if let Some(GpuiAppToastAction::WindowlessRestart {
        label, close_label, ..
    }) = &toast.action
    {
        return NoticeModalItem {
            id: toast.id.clone(),
            tone: match toast.level {
                GpuiAppToastLevel::Warning => NoticeModalTone::Warning,
                _ => NoticeModalTone::Info,
            },
            title: toast.title.clone(),
            message: toast.description.clone(),
            source: Vec::new(),
            action_label: Some(label.to_string()),
            deny_label: Some(close_label.to_string()),
            copy_text: None,
            hint: None,
            middle_label: None,
            pairing: None,
            choice: None,
        };
    }
    // "Codex isn't installed": Pick another agent (Settings > Agents) and Install Codex, which
    // installs it and starts the chat (CDXC:AgentLauncher 2026-12-09 in gx_store/create/agent.rs).
    if let Some(GpuiAppToastAction::InstallAgent { name, .. }) = &toast.action {
        return NoticeModalItem {
            id: toast.id.clone(),
            tone: NoticeModalTone::Warning,
            title: toast.title.clone(),
            message: toast.description.clone(),
            source: Vec::new(),
            action_label: Some(format!("Install {name}")),
            deny_label: None,
            copy_text: None,
            hint: None,
            middle_label: Some("Pick another agent".to_string()),
            pairing: None,
            choice: None,
        };
    }
    // "Let <device> see this screen?" / "Let <device> control this screen?"
    // (app/remote_screen_state.rs): Decline, Allow once, Always allow, with View and control /
    // View only when a new device asks for control.
    if let Some(GpuiAppToastAction::RemoteScreenApproval {
        requested_access_level,
        selected_access_level,
        is_control_upgrade,
        sound_enabled,
        ..
    }) = &toast.action
    {
        let control_hint = if *sound_enabled {
            "It can move the pointer, type, use files and hear this computer's sound."
        } else {
            "It can move the pointer, type and use files."
        };
        let choice = (!*is_control_upgrade && requested_access_level.allows_control()).then(|| {
            NoticeModalChoice {
                options: vec![
                    ("View and control", control_hint),
                    ("View only", "It sees the screen, nothing else."),
                ],
                selected: usize::from(selected_access_level.is_view_only()),
            }
        });
        return NoticeModalItem {
            id: toast.id.clone(),
            tone: NoticeModalTone::Approval,
            title: toast.title.clone(),
            message: toast.description.clone(),
            source: Vec::new(),
            action_label: Some("Always allow".to_string()),
            deny_label: Some("Decline".to_string()),
            copy_text: None,
            hint: None,
            middle_label: Some("Allow once".to_string()),
            pairing: None,
            choice,
        };
    }
    if let Some(GpuiAppToastAction::SecurityApproval {
        request,
        computer,
        require_presence,
        ..
    }) = &toast.action
    {
        let place = computer
            .clone()
            .unwrap_or_else(|| this_computer_place().to_string());
        // This app's own ask, which its old key may let in: the card written for it.
        if crate::app::owner_security::asks_for_this_app(request) {
            return NoticeModalItem {
                id: toast.id.clone(),
                tone: NoticeModalTone::Approval,
                title: toast.title.clone(),
                message: toast.description.clone(),
                source: crate::app::owner_security::reported_computer_name(request)
                    .map(|name| vec![("It says it is".to_string(), name)])
                    .unwrap_or_default(),
                action_label: Some("Approve".to_string()),
                deny_label: None,
                copy_text: None,
                hint: Some("Approve only if that is the computer you expect.".to_string()),
                middle_label: None,
                pairing: None,
                choice: None,
            };
        }
        if let Some(ask) = ghostex_gx_protocol::plain_ask::plain_ask(request, &place) {
            let phone = request.summary.trim_start().starts_with("Pair ");
            return NoticeModalItem {
                id: toast.id.clone(),
                tone: NoticeModalTone::Approval,
                title: ask.question,
                message: ask.body,
                source: Vec::new(),
                action_label: Some("Approve".to_string()),
                deny_label: None,
                copy_text: None,
                hint: None,
                middle_label: None,
                pairing: (ask.pin.is_some() || !ask.words.is_empty()).then(|| NoticeModalPairing {
                    name: String::new(),
                    kind_label: String::new(),
                    phone,
                    pin: ask.pin,
                    words: ask.words,
                    check: ask.check.unwrap_or_default(),
                }),
                choice: None,
            };
        }
        let asker = match request.requested_by.kind.as_str() {
            "owner" => "Ghostex".to_string(),
            _ if request.requested_by.label.trim().is_empty() => "An agent".to_string(),
            _ => request.requested_by.label.trim().to_string(),
        };
        let mut message = sentence(&request.summary);
        if let Some(detail) = request
            .detail
            .as_deref()
            .map(str::trim)
            .filter(|detail| !detail.is_empty())
        {
            message.push(' ');
            message.push_str(&sentence(detail));
        }
        // Only when it will (Settings > Permissions, or an older gxserver): a plain Approve is one click.
        let hint = require_presence.then(|| approve_presence_hint().to_string());
        return NoticeModalItem {
            id: toast.id.clone(),
            tone: NoticeModalTone::Approval,
            title: toast.title.clone(),
            message: Some(message),
            source: vec![
                ("Asked by".to_string(), asker),
                ("Computer".to_string(), capitalized_place(&place)),
            ],
            action_label: Some("Approve".to_string()),
            deny_label: None,
            copy_text: None,
            hint,
            middle_label: None,
            pairing: None,
            choice: None,
        };
    }
    NoticeModalItem {
        id: toast.id.clone(),
        tone: match toast.level {
            GpuiAppToastLevel::Info => NoticeModalTone::Info,
            GpuiAppToastLevel::Success => NoticeModalTone::Success,
            GpuiAppToastLevel::Warning => NoticeModalTone::Warning,
            GpuiAppToastLevel::Error => NoticeModalTone::Error,
        },
        title: toast.title.clone(),
        message: toast.description.clone(),
        source: Vec::new(),
        action_label: toast
            .action
            .as_ref()
            .map(|action| action.label().to_string()),
        deny_label: None,
        copy_text: toast.copy_text.clone(),
        hint: None,
        middle_label: None,
        pairing: None,
        choice: None,
    }
}

impl GhostexGpuiApp {
    /// Called by `upsert_gpui_app_toast` first: a toast with a button joins the notice modal and
    /// `None` comes back; a plain toast comes back to be shown, and ends a waiting notice of the
    /// same id (the daemon's "couldn't start" notice once it started after all).
    pub(crate) fn app_notice_take(
        &mut self,
        toast: GpuiAppToast,
        cx: &mut gpui::Context<Self>,
    ) -> Option<GpuiAppToast> {
        if !toast.has_buttons() {
            self.app_notice_remove(&toast.id, cx);
            return Some(toast);
        }
        // The notice ends a toast of its id ("Committing…" becomes "Committing didn't finish").
        // A notice already waiting under the id has no toast left to end, and stays where it is.
        if !self
            .app_notices
            .queue
            .iter()
            .any(|notice| notice.id == toast.id)
        {
            self.remove_gpui_app_toast(&toast.id, cx);
        }
        self.app_notice_push(toast, cx);
        None
    }

    /// Adds `toast` to the notices, or updates the one with its id. The repeat rule of toasts
    /// (CDXC:AppModal 2026-10-24 in window/toast.rs) holds here too, so a refusal raised again
    /// and again never stacks notices; approvals (tracked by request id) and explicit user-launched
    /// missing-agent notices bypass the 10-second repeat cooldown so retrying immediately shows the
    /// notice again.
    pub(crate) fn app_notice_push(&mut self, toast: GpuiAppToast, cx: &mut gpui::Context<Self>) {
        // A project file question is waited on by a worktree call: it must never be dropped.
        let bypass_repeat = toast.is_approval()
            || matches!(
                toast.action,
                Some(
                    GpuiAppToastAction::OpenAgentSettings
                        | GpuiAppToastAction::InstallAgent { .. }
                        | GpuiAppToastAction::ProjectFileTrust { .. }
                )
            );
        let toast = if bypass_repeat {
            toast
        } else {
            match gpui_app_toast_without_repeats(&self.app_notices.queue, toast) {
                Some(toast) => toast,
                None => return,
            }
        };
        self.app_notice_insert(toast, cx);
    }

    /// `app_notice_push` without the repeat rule: for a toast already shown, which was given a
    /// button after it was raised.
    pub(crate) fn app_notice_insert(&mut self, toast: GpuiAppToast, cx: &mut gpui::Context<Self>) {
        let notices = &mut self.app_notices;
        if let Some(waiting) = notices
            .queue
            .iter_mut()
            .find(|waiting| waiting.id == toast.id)
        {
            *waiting = toast;
        } else {
            notices.queue.push(toast);
            // Approvals put aside come back with the next new notice.
            notices.set_aside.clear();
        }
        self.sync_app_notice_window(cx);
    }

    /// The notice `id` is over: answered somewhere else, run out, or replaced by a plain toast.
    pub(crate) fn app_notice_remove(&mut self, id: &str, cx: &mut gpui::Context<Self>) {
        let notices = &mut self.app_notices;
        let before = notices.queue.len();
        notices.queue.retain(|notice| notice.id != id);
        notices.set_aside.retain(|aside| aside != id);
        if notices.queue.len() != before {
            self.sync_app_notice_window(cx);
        }
    }

    /// Shows the waiting notices that are not put aside, or closes the modal when none is left.
    pub(crate) fn sync_app_notice_window(&mut self, cx: &mut gpui::Context<Self>) {
        // The header's Approvals waiting pill counts the approvals put aside.
        cx.notify();
        let notices = &self.app_notices;
        let items: Vec<NoticeModalItem> = notices
            .queue
            .iter()
            .filter(|notice| !notices.set_aside.contains(&notice.id))
            .map(notice_item)
            .collect();
        if items.is_empty() {
            if let Some((handle, _)) = self.app_notices.window.take() {
                let _ = handle.update(cx, |_, window, _| window.remove_window());
                self.app_notice_window_closed(cx);
            }
            return;
        }
        let palette = self.gpui_native_notice_palette();
        if let Some((handle, view)) = self.app_notices.window.clone() {
            let shown = handle.update(cx, |_, _, cx| {
                view.update(cx, |view, cx| {
                    view.set_palette(palette, cx);
                    view.set_items(items.clone(), cx);
                })
            });
            if shown.is_ok() {
                return;
            }
            self.app_notices.window = None;
        }
        // CDXC:FocusRouting 2026-11-28 DECISION (issue #792): every toast with a button lands here,
        // most of them because an agent or a computer did something, and the modal is a window
        // that takes the keyboard. While another app is frontmost it waits, and opens when the
        // user comes back to Ghostex.
        if !crate::app::window_activation::may_take_keyboard(cx) {
            if !self.app_notices.held {
                crate::app::window_activation::log_held("notice");
            }
            self.app_notices.held = true;
            return;
        }
        self.app_notices.held = false;
        let host: NoticeModalHost =
            self.native_app_modal_host(cx, |app, command, cx| app.answer_app_notice(command, cx));
        self.app_notices.window = self.open_app_notice_window(palette, host, items, cx);
    }

    /// The user came back to Ghostex: the notices that waited while they were in another app open.
    /// The browser build never holds a notice (its page is the app), so nothing calls this there.
    #[cfg_attr(ghostex_web, allow(dead_code))]
    pub(crate) fn release_app_notices_held_for_return(&mut self, cx: &mut gpui::Context<Self>) {
        if self.app_notices.held {
            self.sync_app_notice_window(cx);
        }
    }

    fn answer_app_notice(&mut self, command: NoticeModalCommand, cx: &mut gpui::Context<Self>) {
        if let NoticeModalCommand::SelectChoice { id, index } = command {
            if let Some(notice) = self.app_notices.queue.iter_mut().find(|n| n.id == id) {
                if let Some(GpuiAppToastAction::RemoteScreenApproval {
                    requested_access_level,
                    selected_access_level,
                    ..
                }) = notice.action.as_mut()
                {
                    *selected_access_level = if index == 1 || requested_access_level.is_view_only()
                    {
                        ghostex_gx_protocol::remote_screen::RemoteScreenAccessLevel::View
                    } else {
                        ghostex_gx_protocol::remote_screen::RemoteScreenAccessLevel::Control
                    };
                    self.sync_app_notice_window(cx);
                }
            }
            return;
        }
        let (id, deny, close) = match &command {
            NoticeModalCommand::Act { id } => (id.clone(), false, false),
            NoticeModalCommand::Deny { id } => (id.clone(), true, false),
            NoticeModalCommand::Close { id } => (id.clone(), false, true),
            // Only the Remote screen ask has a third button (Allow once).
            NoticeModalCommand::Middle { id } => (id.clone(), false, false),
            NoticeModalCommand::SelectChoice { .. } => unreachable!(),
        };
        let middle = matches!(command, NoticeModalCommand::Middle { .. });
        let Some(index) = self.app_notices.queue.iter().position(|n| n.id == id) else {
            return;
        };
        // The project file question: Trust this project is the yes; Not now, Escape, Close and
        // the corner X are all Not now, so the waiting worktree call goes on without the file.
        if let Some(GpuiAppToastAction::ProjectFileTrust { ask_id }) =
            self.app_notices.queue[index].action.clone()
        {
            self.app_notices.queue.remove(index);
            self.sync_app_notice_window(cx);
            crate::app::project_file_trust::answer(&ask_id, !deny && !close);
            return;
        }
        if close {
            // Closed without an answer: an approval keeps waiting, anything else is done.
            if self.app_notices.queue[index].is_approval() {
                self.app_notices.set_aside.push(id);
            } else {
                self.app_notices.queue.remove(index);
            }
            self.sync_app_notice_window(cx);
            return;
        }
        let notice = self.app_notices.queue.remove(index);
        self.sync_app_notice_window(cx);
        let Some(mut action) = notice.action else {
            return;
        };
        if let GpuiAppToastAction::SecurityApproval { deny: denied, .. } = &mut action {
            *denied = deny;
        } else if let GpuiAppToastAction::RemoteScreenApproval { decision, .. } = &mut action {
            *decision = if deny {
                RemoteScreenDecision::Decline
            } else if middle {
                RemoteScreenDecision::Once
            } else {
                RemoteScreenDecision::Always
            };
        } else if middle && matches!(action, GpuiAppToastAction::InstallAgent { .. }) {
            // The missing agent's other button, Pick another agent.
            action = GpuiAppToastAction::OpenAgentSettings;
        } else if deny || middle {
            return;
        }
        self.run_gpui_app_toast_action(&action, cx);
    }

    /// The approvals put aside with Escape, Close or the corner X that still wait.
    pub(crate) fn app_notices_set_aside_count(&self) -> usize {
        let notices = &self.app_notices;
        notices
            .set_aside
            .iter()
            .filter(|id| notices.queue.iter().any(|notice| &notice.id == *id))
            .count()
    }

    /// The Approvals waiting pill: every approval put aside comes back in the notice modal.
    pub(crate) fn app_notices_reopen(&mut self, cx: &mut gpui::Context<Self>) {
        self.app_notices.set_aside.clear();
        self.sync_app_notice_window(cx);
    }

    /// "2 approvals waiting" in the work area header while approvals put aside still wait; nothing
    /// when none does. `compact` (a narrow header) keeps the icon and the number.
    ///
    /// CDXC:AppModal 2026-11-08 DECISION: User (via the coordinator, answering whether set-aside
    /// approvals need a place to reopen them): "Yes to the pill". An approval closed without an
    /// answer stays waiting; this pill, desktop and browser alike, reopens the notice modal on
    /// it, and goes when no approval is put aside.
    pub(crate) fn render_approvals_waiting_pill(
        &self,
        compact: bool,
        cx: &mut gpui::Context<Self>,
    ) -> Option<AnyElement> {
        let count = self.app_notices_set_aside_count();
        if count == 0 {
            return None;
        }
        let text = titlebar_active_text_color();
        let hover = titlebar_popup_menu_hover_color();
        // The notice modal's warning amber, so the waiting approval catches the eye.
        let amber: gpui::Hsla = if chrome_uses_light_appearance() {
            gpui::rgb(0xb45309).into()
        } else {
            gpui::rgb(0xfbbf24).into()
        };
        let label: SharedString = if compact {
            count.to_string().into()
        } else if count == 1 {
            "1 approval waiting".into()
        } else {
            format!("{count} approvals waiting").into()
        };
        Some(
            h_flex()
                .id("header-approvals-waiting")
                .flex_none()
                .h(px(TITLEBAR_CONTROL_HEIGHT))
                .px(px(8.0))
                .gap(px(5.0))
                .items_center()
                .rounded_full()
                .bg(hover.opacity(1.6))
                .text_size(px(12.0))
                .text_color(text)
                .whitespace_nowrap()
                .cursor_pointer()
                .hover(move |pill| pill.bg(hover.opacity(2.6)))
                .child(titlebar_svg_icon("titlebar/shield-check.svg", 14.0, amber))
                .child(label)
                .tooltip(|window, cx| {
                    crate::app::screenshot_mode::tooltip(
                        "Approvals you closed are still waiting. Click to answer them.",
                    )
                    .build(window, cx)
                })
                .on_click(cx.listener(|app, _, _, cx| app.app_notices_reopen(cx)))
                .into_any_element(),
        )
    }
}
