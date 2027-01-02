//! The notice modal: a notice that needs the user's answer (an approval, an Undo, Open Accounts,
//! Copy details), shown in the middle of the window instead of as a toast.
//!
//! CDXC:AppModal 2026-11-08 DECISION:
//! User: "please 1 thing we must fix is to never show toasts with buttons inside them 1- they look ugly 2- they can be missed. show a nice modal middle of screen for all such cases so the user doesnt' miss it and make sure the dialog looks nice please". On Windows they nearly missed a Windows Hello approval that came as a toast while adding a remote computer. Every app toast that carries a button (`GpuiAppToast::has_buttons`) opens this modal instead, centred over the main window in the dialog style: an icon, a clear title, one or two plain lines, who asked and on which computer when there is one, and the buttons. Several waiting show one at a time with "1 of 3" and move on after each answer; they never stack. An approval never approves on Enter: only a click on Approve (and then the system prompt) does (and since 2026-12-06 Cmd+Enter or Ctrl+Enter, below), and Escape, Close or the corner X only puts it aside, still waiting, until the next notice arrives (a pairing card's Escape denies, below). Toasts stay for plain information with no button.
//!
//! CDXC:AppModal 2026-12-06 DECISION:
//! User: "Approve only with Ctrl+Enter (Cmd+Enter on Mac)". On Warchief (Hyprland, no mouse) the "Let <computer> link its agents with this computer?" card had focus but Tab did nothing, so Approve couldn't be reached. This keeps the 2026-11-08 rule above (an approval never approves on Enter) and replaces the 2026-12-03 wording that let Enter or Space press a focused Approve. Tab and Shift+Tab move a visible focus ring between Deny and Approve, the window's only GPUI tab stops (the window's `Root` binds Tab and Shift+Tab to walk tab stops, so the card does not handle Tab). An approval opens with Deny focused. Plain Enter or Space never approves: on a focused Deny they deny, on a focused Approve they do nothing. Approve takes a click or Cmd+Enter (Ctrl+Enter off the Mac) with no other modifier, from either button; a held key's repeats do not count. Escape denies on a card with a PIN to compare (a phone or computer pairing, a server link); any other approval keeps Escape as put aside. A keyboard Approve sends the same `Act` as a click, so gxserver's check of who approved (`link_approval` in server/src/remote_access/server_links.rs: only this app's owner session or a paired phone, never a terminal or an agent) and Settings > Security's Touch ID or password apply to it unchanged.
//!
//! The view only draws the notices it is given and reports clicks; the app keeps the queue
//! (app/notice_modal_host.rs). It holds no app types, so the native-modal-demo draws it too.
//! SEE-ALSO: apps/desktop/src/app/notice_modal_host.rs, apps/desktop/src/app/window/toast.rs.
use super::native_modal_kit::*;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, ClipboardItem, Context, FocusHandle, FontWeight, InteractiveElement as _,
    IntoElement, KeyDownEvent, ParentElement as _, Render, Rgba, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use gpui_component::{h_flex, v_flex};
use std::{cell::Cell, rc::Rc, time::Duration};
use web_time::Instant;

pub(crate) const NOTICE_MODAL_WIDTH: f32 = 440.0;
/// First-frame height only; the window is resized to the measured layout on the first prepaint.
pub(crate) const NOTICE_MODAL_INITIAL_HEIGHT: f32 = 200.0;

/// Between the words, the who-asked panel and the hint.
const NOTICE_CONTENT_GAP: f32 = 16.0;
/// The window padding and the gap above the footer, added with the footer to the content column.
const NOTICE_FIT_EXTRA_HEIGHT: f32 = MODAL_WINDOW_PADDING * 2.0 + MODAL_SECTION_GAP;
/// The longest label a notice's own button has beside Close; a longer one, such as one that names
/// two computers, gets the whole row above it.
const NOTICE_SHORT_LABEL_CHARS: usize = 26;

const ICON_APPROVAL: &str = "modals/settings/shield-check.svg";
const ICON_INFO: &str = "modals/settings/info-circle.svg";
const ICON_SUCCESS: &str = "modals/settings/circle-check.svg";
const ICON_WARNING: &str = "modals/settings/alert-triangle.svg";
const ICON_ERROR: &str = "modals/settings/circle-x.svg";
const ICON_COPY: &str = "modals/settings/copy.svg";
const ICON_COPIED: &str = "modals/settings/circle-check.svg";

/// What kind of notice it is: its icon, and whether its buttons are Deny and Approve.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NoticeModalTone {
    Info,
    Success,
    Warning,
    Error,
    /// An owner approval: Deny and Approve as keyboard stops, Deny focused first; only a click or
    /// Cmd+Enter (Ctrl+Enter off the Mac) approves.
    Approval,
}

/// One notice as the modal draws it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct NoticeModalItem {
    pub(crate) id: String,
    pub(crate) tone: NoticeModalTone,
    pub(crate) title: String,
    /// One or two plain sentences.
    pub(crate) message: Option<String>,
    /// Who asked and where ("Asked by", "Computer"), drawn as label and value rows.
    pub(crate) source: Vec<(String, String)>,
    /// The notice's own button (Open Accounts, Undo, Install with Homebrew); Approve on an
    /// approval.
    pub(crate) action_label: Option<String>,
    /// An approval's other button when it is not Deny ("Not now" on the project file question,
    /// app/project_file_trust.rs); on any other notice, the word on its Close button ("Not now").
    pub(crate) deny_label: Option<String>,
    /// An approval's third button, between Deny and Approve ("Allow once" on the Remote screen
    /// ask, app/remote_screen_state.rs), or a notice's second answer in place of Close ("Pick
    /// another agent"); it sends [`NoticeModalCommand::Middle`].
    pub(crate) middle_label: Option<String>,
    /// The third button is the lasting yes ("Keep from now on"), so the approve chord isn't its.
    pub(crate) middle_lasts: bool,
    /// The raw error behind Copy details.
    pub(crate) copy_text: Option<String>,
    /// A small line under the rest: what Approve does next (the system prompt).
    pub(crate) hint: Option<String>,
    /// A phone or computer asking to pair: drawn like the Connect a phone window, with its name,
    /// its PIN and Not my phone beside Approve (CDXC:RemotePairing 2026-11-10 in
    /// window/connect_device_modal.rs).
    pub(crate) pairing: Option<NoticeModalPairing>,
}

/// The pairing a notice asks about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct NoticeModalPairing {
    pub(crate) name: String,
    /// "iPhone", "Android", "phone" or "computer".
    pub(crate) kind_label: String,
    pub(crate) phone: bool,
    /// The match PIN (replaces word codes); `None` only for older peers.
    pub(crate) pin: Option<String>,
    pub(crate) words: Vec<String>,
    /// The one line under the PIN/words: "Approve only if m7-arch shows the same PIN."
    pub(crate) check: String,
}

/// What a click asks the app to do with the notice `id`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum NoticeModalCommand {
    /// The notice's own button, or Approve.
    Act { id: String },
    /// Deny on an approval.
    Deny { id: String },
    /// An approval's third button ([`NoticeModalItem::middle_label`]).
    Middle { id: String },
    /// Close, Escape or the corner X: an approval stays waiting, anything else is done.
    Close { id: String },
}

pub(crate) type NoticeModalHost = Rc<dyn Fn(NoticeModalCommand, &mut App)>;

/// What a key pressed on the notice modal does (CDXC:AppModal 2026-12-06 above).
///
/// Tab and Shift+Tab never come here: the window's `Root` binds them and walks GPUI's tab stops,
/// which on an approval are Deny and Approve alone, wrapping round. Plain Enter and Space don't
/// either: GPUI presses a focused Deny itself, on the key's release and only when the key went
/// down on it, and Approve ignores them (`modal_focusable_action_button` without `keys_press`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NoticeKey {
    /// Cmd+Enter (Ctrl+Enter off the Mac) on an approval.
    Approve,
    /// The same chord on an approval with a middle button: that button ([`notice_key`]).
    Middle,
    /// Escape on a card with a PIN to compare.
    Deny,
    /// Escape (an approval is put aside, still waiting), or Enter on a notice that is no approval.
    Close,
    /// Not the modal's key.
    Pass,
}

/// The modifiers on a key the notice modal reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NoticeKeyMods {
    /// No modifier at all.
    Plain,
    /// The approve chord's modifier alone: Cmd on the Mac, Ctrl elsewhere.
    ApproveChord,
    /// Anything else.
    Other,
}

/// Whether the shown notice opens with Deny focused: every approval does, so a stray Enter or
/// Space never approves. Any other notice gives the dialog itself the keys.
pub(crate) fn opens_on_deny(item: Option<&NoticeModalItem>) -> bool {
    item.is_some_and(|item| item.tone == NoticeModalTone::Approval)
}

/// What `key` does on the shown notice `item`. `held` is a key repeat.
pub(crate) fn notice_key(
    item: Option<&NoticeModalItem>,
    key: &str,
    mods: NoticeKeyMods,
    held: bool,
) -> NoticeKey {
    let Some(item) = item else {
        return NoticeKey::Pass;
    };
    let approval = item.tone == NoticeModalTone::Approval;
    match key {
        // CDXC:RemoteScreen 2026-12-06 WHY: an exception to the approve chord of CDXC:AppModal
        // 2026-12-06 (Q621). On an approval with a middle button (Remote screen's Decline, Allow
        // once, Always allow) the chord answers the middle one, never the most lasting answer,
        // and the footer has no room for its hint, which that prompt leaves out (the coordinator's
        // pick, option b).
        "enter"
            if approval
                && item.middle_label.is_some()
                && !item.middle_lasts
                && mods == NoticeKeyMods::ApproveChord
                && !held =>
        {
            NoticeKey::Middle
        }
        // A held chord (Cmd+Enter from the chat composer as the card opened) repeats here
        // without a press of its own on the card, so only a fresh press approves.
        "enter" if approval && mods == NoticeKeyMods::ApproveChord && !held => NoticeKey::Approve,
        "escape" if approval && item.pairing.is_some() && mods == NoticeKeyMods::Plain => {
            NoticeKey::Deny
        }
        "escape" => NoticeKey::Close,
        // Enter on a notice that is no approval closes it, as its Close button does.
        "enter" if !approval => NoticeKey::Close,
        _ => NoticeKey::Pass,
    }
}

pub(crate) struct GpuiNoticeModalWindow {
    host: NoticeModalHost,
    palette: ModalPalette,
    /// Waiting notices, oldest first; the first is shown.
    items: Vec<NoticeModalItem>,
    /// The notice whose Copy details was just pressed, which reads Copied.
    copied: Option<String>,
    fit: ModalFit,
    /// The footer's height as last drawn: a long label takes more than one line.
    footer_height: Rc<Cell<f32>>,
    focus_handle: FocusHandle,
    /// An approval's Deny and Approve, as tab stops.
    deny_focus: FocusHandle,
    /// The third button between them when the approval has one ([`NoticeModalItem::middle_label`]).
    middle_focus: FocusHandle,
    approve_focus: FocusHandle,
    /// Another notice came to the front: focus it on the next frame ([`opens_on_deny`]).
    refocus: bool,
    /// Since when the shown notice reads as it does ([`TOO_SOON`]).
    drawn_at: Instant,
}

/// CDXC:Security 2026-12-26 WHY:
/// The words, the PIN and the order of the waiting approvals come from gxservers, and one that lies
/// could change the shown card under the pointer, so that a click meant for one card said yes to
/// another. A yes this soon after the shown approval changed was meant for what stood there before.
const TOO_SOON: Duration = Duration::from_millis(700);

impl GpuiNoticeModalWindow {
    pub(crate) fn new(
        palette: ModalPalette,
        host: NoticeModalHost,
        items: Vec<NoticeModalItem>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut this = Self {
            host,
            palette,
            items,
            copied: None,
            fit: ModalFit::new(),
            footer_height: Rc::new(Cell::new(MODAL_FOOTER_BUTTON_HEIGHT)),
            focus_handle: cx.focus_handle(),
            // Tab stops, the window's only two: Root's Tab and Shift+Tab move between them.
            deny_focus: cx.focus_handle().tab_stop(true),
            middle_focus: cx.focus_handle().tab_stop(true),
            approve_focus: cx.focus_handle().tab_stop(true),
            refocus: true,
            drawn_at: Instant::now(),
        };
        this.apply_initial_focus(window, cx);
        this
    }

    /// Focuses what the shown notice starts on: Deny on an approval, the dialog otherwise.
    fn apply_initial_focus(&mut self, window: &mut Window, cx: &mut App) {
        self.refocus = false;
        if opens_on_deny(self.items.first()) {
            self.deny_focus.focus(window, cx);
        } else {
            self.focus_handle.focus(window, cx);
        }
    }

    /// The waiting notices changed: a new one joined, or the shown one was answered.
    pub(crate) fn set_items(&mut self, items: Vec<NoticeModalItem>, cx: &mut Context<Self>) {
        if items.first().map(|item| &item.id) != self.items.first().map(|item| &item.id) {
            // Another notice is shown: fit the window to it, shrinking too, and start it on its
            // own first focus, so the next card never inherits a focused Approve.
            self.fit.refit();
            self.copied = None;
            self.refocus = true;
        }
        if items.first() != self.items.first() {
            self.drawn_at = Instant::now();
        }
        self.items = items;
        cx.notify();
    }

    /// The waiting notices, the shown one first.
    #[allow(dead_code)] // The native-modal-demo's host moves its queue on with it.
    pub(crate) fn items(&self) -> &[NoticeModalItem] {
        &self.items
    }

    /// Shows the first notice's Copy details as just pressed (the native-modal-demo's `copied`).
    #[allow(dead_code)]
    pub(crate) fn mark_copied(&mut self) {
        self.copied = self.items.first().map(|item| item.id.clone());
    }

    pub(crate) fn set_palette(&mut self, palette: ModalPalette, cx: &mut Context<Self>) {
        self.palette = palette;
        cx.notify();
    }

    fn send(&mut self, command: impl FnOnce(String) -> NoticeModalCommand, cx: &mut Context<Self>) {
        let Some(item) = self.items.first() else {
            return;
        };
        let command = command(item.id.clone());
        let yes = matches!(
            command,
            NoticeModalCommand::Act { .. } | NoticeModalCommand::Middle { .. }
        );
        if yes && item.tone == NoticeModalTone::Approval && self.drawn_at.elapsed() < TOO_SOON {
            return;
        }
        (self.host)(command, cx);
    }

    fn close_current(&mut self, cx: &mut Context<Self>) {
        self.send(|id| NoticeModalCommand::Close { id }, cx);
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let modifiers = &keystroke.modifiers;
        let mods = if !modifiers.modified() {
            NoticeKeyMods::Plain
        } else if modifiers.secondary(cx) && modifiers.number_of_modifiers() == 1 {
            NoticeKeyMods::ApproveChord
        } else {
            NoticeKeyMods::Other
        };
        match notice_key(
            self.items.first(),
            keystroke.key.as_str(),
            mods,
            event.is_held,
        ) {
            NoticeKey::Approve => self.send(|id| NoticeModalCommand::Act { id }, cx),
            NoticeKey::Middle => self.send(|id| NoticeModalCommand::Middle { id }, cx),
            NoticeKey::Deny => self.send(|id| NoticeModalCommand::Deny { id }, cx),
            NoticeKey::Close => self.close_current(cx),
            NoticeKey::Pass => return,
        }
        cx.stop_propagation();
    }

    fn text(size: f32, line: f32, color: Rgba, text: impl Into<SharedString>) -> gpui::Div {
        let size = size.max(crate::app::window::native_modal_kit::UI_TEXT_MIN);
        div()
            .text_size(px(size))
            .line_height(px(line))
            .text_color(hsla(color))
            .child(text.into())
    }

    fn icon(&self, tone: NoticeModalTone) -> AnyElement {
        let p = self.palette;
        let (path, color) = match tone {
            NoticeModalTone::Approval => (ICON_APPROVAL, p.foreground),
            NoticeModalTone::Info => (ICON_INFO, p.foreground),
            NoticeModalTone::Success => (ICON_SUCCESS, p.success),
            NoticeModalTone::Warning => (
                ICON_WARNING,
                if p.light {
                    gpui::rgb(0xb45309)
                } else {
                    gpui::rgb(0xfbbf24)
                },
            ),
            NoticeModalTone::Error => (ICON_ERROR, p.destructive),
        };
        div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .size(px(36.0))
            .rounded(px(10.0))
            .bg(hsla(p.raised))
            .child(modal_icon(path, 20.0, color))
            .into_any_element()
    }

    fn header(&self, item: &NoticeModalItem) -> AnyElement {
        let p = self.palette;
        let count = (self.items.len() > 1).then(|| {
            div()
                .flex_none()
                .whitespace_nowrap()
                .px(px(8.0))
                .h(px(20.0))
                .flex()
                .items_center()
                .rounded_full()
                .bg(hsla(p.raised))
                .text_size(px(12.0))
                .text_color(hsla(p.muted))
                .child(format!("1 of {}", self.items.len()))
        });
        h_flex()
            .w_full()
            .items_start()
            .gap(px(12.0))
            .child(self.icon(item.tone))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(4.0))
                    .child(
                        h_flex()
                            .w_full()
                            .items_start()
                            .gap(px(8.0))
                            .child(
                                Self::text(
                                    crate::app::window::native_modal_kit::UI_TEXT_TITLE,
                                    20.0,
                                    p.foreground,
                                    // Broadcast mode masks the notice; Copy details keeps the real
                                    // text (CDXC:ScreenshotMode 2026-12-16 in app/screenshot_mode.rs).
                                    crate::app::screenshot_mode::masked_string(item.title.clone()),
                                )
                                .flex_1()
                                .min_w_0()
                                .font_weight(FontWeight::SEMIBOLD),
                            )
                            .children(count),
                    )
                    .children(item.message.as_deref().map(|message| {
                        Self::text(
                            13.0,
                            20.0,
                            p.muted,
                            crate::app::screenshot_mode::masked_string(ghostex_i18n::tr_sent(
                                message,
                            )),
                        )
                    })),
            )
            .into_any_element()
    }

    /// The PIN (or legacy words) to check, big in boxes, and the one line on how (CDXC:Security
    /// 2026-11-17 DECISION in packages/gx-protocol/src/plain_ask.rs: Q3721 "Big boxes"). The
    /// question above already names who asks, so no device row.
    fn pairing(&self, item: &NoticeModalItem) -> Option<AnyElement> {
        let pairing = item.pairing.as_ref()?;
        let p = self.palette;
        let has_pin = pairing
            .pin
            .as_deref()
            .is_some_and(|pin| !pin.trim().is_empty());
        let check = if pairing.check.is_empty() {
            pairing_check_sentence(pairing.phone, has_pin)
        } else {
            pairing.check.clone()
        };
        Some(
            v_flex()
                .w_full()
                .gap(px(NOTICE_CONTENT_GAP))
                .child(pairing_code_boxes(
                    &p,
                    pairing.pin.as_deref(),
                    &pairing.words,
                    CodeSize::Big,
                ))
                .child(Self::text(13.0, 19.0, p.muted, check))
                .into_any_element(),
        )
    }

    /// Who asked and where, as label and value rows in a panel.
    fn source(&self, item: &NoticeModalItem) -> Option<AnyElement> {
        if item.source.is_empty() {
            return None;
        }
        let p = self.palette;
        Some(
            modal_panel(&p)
                .children(
                    item.source
                        .iter()
                        .enumerate()
                        .map(|(index, (label, value))| {
                            h_flex()
                                .w_full()
                                .items_start()
                                .gap(px(12.0))
                                .px(px(12.0))
                                .py(px(8.0))
                                .when(index > 0, |row| {
                                    row.border_t_1().border_color(hsla(p.hairline))
                                })
                                .child(
                                    Self::text(
                                        12.0,
                                        18.0,
                                        p.muted,
                                        crate::app::screenshot_mode::masked_string(label.clone()),
                                    )
                                    .w(px(84.0))
                                    .flex_none(),
                                )
                                .child(
                                    Self::text(
                                        13.0,
                                        18.0,
                                        p.foreground,
                                        crate::app::screenshot_mode::masked_string(value.clone()),
                                    )
                                    .flex_1()
                                    .min_w_0(),
                                )
                        }),
                )
                .into_any_element(),
        )
    }

    /// Copy details, in the button row, never a small button of its own.
    ///
    /// CDXC:AppModal 2026-11-08 DECISION:
    /// User, answering the notices page (Q1948): never show Copy details as a small separate
    /// button. A dialog with one button gets Copy details as a second full button on the same row,
    /// left of it, each half the width; a dialog that already has two buttons gets it as an
    /// icon-only button (copy icon, "Copy details" on hover), leftmost on the row. Once pressed it
    /// reads Copied, with a check.
    fn copy_details_button(
        &self,
        item: &NoticeModalItem,
        icon_only: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let text = item.copy_text.clone()?;
        let p = self.palette;
        let copied = self.copied.as_deref() == Some(item.id.as_str());
        let id = item.id.clone();
        let copy = move |this: &mut Self, cx: &mut Context<Self>| {
            cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
            this.copied = Some(id.clone());
            cx.notify();
        };
        let icon = if copied {
            modal_icon(ICON_COPIED, 16.0, p.success)
        } else {
            modal_icon(ICON_COPY, 16.0, p.foreground)
        };
        if !icon_only {
            return Some(modal_action_button(
                &p,
                "notice-modal-copy-details",
                if copied { "Copied" } else { "Copy details" },
                Some(icon.into_any_element()),
                ModalButtonTone::Neutral,
                false,
                move |this: &mut Self, _, cx| copy(this, cx),
                cx,
            ));
        }
        let fills = neutral_button_fills(p.light);
        let tip: &'static str = if copied { "Copied" } else { "Copy details" };
        Some(
            div()
                .id("notice-modal-copy-details")
                .role(gpui::Role::Button)
                .aria_label("Copy details")
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(MODAL_FOOTER_BUTTON_HEIGHT))
                .rounded(px(MODAL_RADIUS_CONTROL))
                .bg(hsla(fills.rest))
                .cursor_pointer()
                .hover(move |button| button.bg(hsla(fills.hover)))
                .active(move |button| button.bg(hsla(fills.pressed)))
                .tooltip(move |window, cx| {
                    crate::app::screenshot_mode::tooltip(tip).build(window, cx)
                })
                .on_click(cx.listener(move |this, _, _, cx| copy(this, cx)))
                .child(icon)
                .into_any_element(),
        )
    }

    /// The approve hotkey's icons and "to approve" at the left of an approval's footer: the chord
    /// `on_key_down` approves with, which every approval takes.
    ///
    /// CDXC:AppModal 2026-12-06 DECISION:
    /// User picked option B of the approve shortcut mockups (Q621): a quiet key cap and "to
    /// approve" on the left of the footer, Deny and Approve at their natural width (at least
    /// 112px) on the right. "the text for the hotkey doesn't look right the glyphs are touching
    /// fix": the cap draws each key as its own glyph with a gap between them, never "⌘↩" run
    /// together. The cap is a faint wash of the text colour, with no border, colour or accent.
    /// The words follow the approve button's first word ("to trust" beside Trust this project).
    fn approve_shortcut_hint(&self, approve_label: &str, cx: &App) -> AnyElement {
        let p = self.palette;
        // The same test as the chord itself (`Modifiers::secondary` in `on_key_down`).
        let mac = cx.platform_info().is_mac();
        let keys = ghostex_settings_catalog::key_icons::hotkey_keys(
            &crate::hotkey_label::hotkey_chord_label("cmd+enter", mac),
        );
        let verb = approve_label
            .split_whitespace()
            .next()
            .unwrap_or("Approve")
            .to_lowercase();
        // Windows and Linux keys take no cap around them.
        let spaced = ghostex_settings_catalog::key_icons::keys_are_spaced(mac);
        let cap = h_flex()
            .flex_none()
            .items_center()
            .justify_center()
            .h(px(20.0))
            .min_w(px(20.0))
            .when(!spaced, |cap| {
                cap.gap(px(4.0))
                    .px(px(6.0))
                    .rounded(px(5.0))
                    .bg(hsla(p.foreground).opacity(0.1))
            })
            .text_size(px(12.0))
            .line_height(px(16.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(hsla(p.foreground).opacity(0.8))
            .children(keys.into_iter().map(|key| div().flex_none().child(key)));
        h_flex()
            .id("notice-modal-approve-hint")
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(px(6.0))
            .overflow_hidden()
            .whitespace_nowrap()
            .child(cap)
            .child(
                Self::text(12.0, 16.0, p.muted, format!("to {verb}"))
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis(),
            )
            .into_any_element()
    }

    /// The footer, whose height the window's own counts ([`Self::footer_height`]).
    fn measured_footer(&self, footer: AnyElement) -> AnyElement {
        let height = self.footer_height.clone();
        let refit = self.fit.refitter();
        div()
            .w_full()
            .flex_none()
            .on_children_prepainted(move |bounds, window, cx| {
                let drawn = bounds.first().map(|bounds| f32::from(bounds.size.height));
                if let Some(drawn) = drawn.filter(|drawn| (drawn - height.get()).abs() >= 1.0) {
                    height.set(drawn);
                    refit();
                    // A refresh asked for while the window draws is dropped.
                    window.defer(cx, |window, _| window.refresh());
                }
            })
            .child(footer)
            .into_any_element()
    }

    fn footer(&self, item: &NoticeModalItem, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        if item.tone == NoticeModalTone::Approval {
            // Deny answers Enter or Space when focused; Approve only a click, and Cmd+Enter
            // (Ctrl+Enter off the Mac) from `on_key_down` sends the same `Act` (CDXC:AppModal
            // 2026-12-06 above). The chord's hint takes the left of the row
            // (`approve_shortcut_hint`), so the two buttons keep their natural width.
            let approve_label = item
                .action_label
                .clone()
                .unwrap_or_else(|| "Approve".into());
            return h_flex()
                .w_full()
                .items_center()
                .gap(px(8.0))
                .justify_end()
                // A middle button takes the hint's room (`notice_key`).
                .children(
                    item.middle_label
                        .is_none()
                        .then(|| self.approve_shortcut_hint(&approve_label, cx)),
                )
                .child(modal_focusable_action_button(
                    &p,
                    "notice-modal-deny",
                    item.deny_label.clone().unwrap_or_else(|| "Deny".into()),
                    ModalButtonTone::Neutral,
                    &self.deny_focus,
                    true,
                    true,
                    |this: &mut Self, _, cx| this.send(|id| NoticeModalCommand::Deny { id }, cx),
                    cx,
                ))
                .children(item.middle_label.clone().map(|label| {
                    modal_focusable_action_button(
                        &p,
                        "notice-modal-middle",
                        label,
                        ModalButtonTone::Neutral,
                        &self.middle_focus,
                        false,
                        true,
                        |this: &mut Self, _, cx| {
                            this.send(|id| NoticeModalCommand::Middle { id }, cx)
                        },
                        cx,
                    )
                }))
                .child(modal_focusable_action_button(
                    &p,
                    "notice-modal-approve",
                    approve_label,
                    ModalButtonTone::Primary,
                    &self.approve_focus,
                    false,
                    true,
                    |this: &mut Self, _, cx| this.send(|id| NoticeModalCommand::Act { id }, cx),
                    cx,
                ))
                .into_any_element();
        }
        // Copy details joins the row: a full half-width button beside a lone Close, an icon
        // button ahead of Close and the notice's own button (`copy_details_button`).
        let mut buttons: Vec<AnyElement> = self
            .copy_details_button(item, item.action_label.is_some(), cx)
            .into_iter()
            .collect();
        // A notice that names its dismiss button ("Not now") shows that word on Close. One with a
        // second answer (Pick another agent beside Install) drops Close: the corner X and Escape
        // still close it, and the row keeps two buttons.
        if item.middle_label.is_none() {
            buttons.push(modal_action_button(
                &p,
                "notice-modal-close",
                item.deny_label.clone().unwrap_or_else(|| "Close".into()),
                None,
                if item.action_label.is_some() {
                    ModalButtonTone::Neutral
                } else {
                    ModalButtonTone::Primary
                },
                false,
                |this: &mut Self, _, cx| this.close_current(cx),
                cx,
            ));
        }
        if let Some(label) = item.middle_label.clone() {
            buttons.push(modal_action_button(
                &p,
                "notice-modal-middle",
                label,
                None,
                ModalButtonTone::Neutral,
                false,
                |this: &mut Self, _, cx| this.send(|id| NoticeModalCommand::Middle { id }, cx),
                cx,
            ));
        }
        if let Some(label) = item.action_label.clone() {
            if tr_text(label.clone()).chars().count() > NOTICE_SHORT_LABEL_CHARS {
                let action = modal_wide_action_button(
                    &p,
                    "notice-modal-action",
                    label,
                    ModalButtonTone::Primary,
                    |this: &mut Self, _, cx| this.send(|id| NoticeModalCommand::Act { id }, cx),
                    cx,
                );
                return v_flex()
                    .w_full()
                    .gap(px(8.0))
                    .child(action)
                    .child(modal_footer(buttons))
                    .into_any_element();
            }
            buttons.push(modal_action_button(
                &p,
                "notice-modal-action",
                label,
                None,
                ModalButtonTone::Primary,
                false,
                |this: &mut Self, _, cx| this.send(|id| NoticeModalCommand::Act { id }, cx),
                cx,
            ));
        }
        modal_footer(buttons)
    }
}

impl Render for GpuiNoticeModalWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.refocus {
            self.apply_initial_focus(window, cx);
        }
        let p = self.palette;
        let Some(item) = self.items.first().cloned() else {
            return div().id("ghostex-gpui-notice-modal").size_full();
        };
        crate::app::window::window_name::name_window(window, &item.title, cx);
        let mut content = vec![self.header(&item)];
        content.extend(self.pairing(&item));
        content.extend(self.source(&item));
        content.extend(
            item.hint
                .clone()
                .map(|hint| modal_hint(&p, hint).into_any_element()),
        );
        let footer = self.footer(&item, cx);
        // One content column, measured whole: the kit's `modal_shell` fits a header and a body
        // with a 20px gap between them, which left a notice without a body 20px too tall and cut
        // the bottom off an approval's three parts.
        let measured = v_flex()
            .w_full()
            .on_children_prepainted(
                self.fit
                    .listener(NOTICE_FIT_EXTRA_HEIGHT + self.footer_height.get()),
            )
            .child(
                v_flex()
                    .w_full()
                    .gap(px(NOTICE_CONTENT_GAP))
                    .children(content),
            );
        let content = if self.fit.scrolls() {
            div()
                .id("ghostex-gpui-notice-modal-content")
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_y_scroll()
                .child(measured)
                .into_any_element()
        } else {
            measured.flex_1().into_any_element()
        };
        div()
            .id("ghostex-gpui-notice-modal")
            .size_full()
            .overflow_hidden()
            .bg(hsla(p.surface))
            .font_family(MODAL_UI_FONT)
            .text_size(px(14.0))
            .line_height(px(20.0))
            .text_color(hsla(p.foreground))
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .child(
                v_flex()
                    .size_full()
                    .p(px(MODAL_WINDOW_PADDING))
                    .gap(px(MODAL_SECTION_GAP))
                    .child(content)
                    .child(self.measured_footer(footer)),
            )
    }
}

impl ModalCornerClose for GpuiNoticeModalWindow {
    fn close_from_corner(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.close_current(cx);
    }
}

#[cfg(test)]
mod tests {
    //! The notice modal's keyboard (CDXC:AppModal 2026-12-06 above): Deny focused first, Tab and
    //! Shift+Tab between Deny and Approve, Enter and Space deny on Deny and do nothing on Approve,
    //! Cmd+Enter (Ctrl+Enter off the Mac) approves, Escape.
    //!
    //! The key map is tested as a plain function. The `window` tests open the real view inside
    //! gpui-component's `Root`, as the app's notice window does (Root owns Tab and Shift+Tab), and
    //! send each key down and up as the platform delivers it; they need GPUI's test platform:
    //! `cargo test --bin ghostex-gpui --features modal-demo-snapshot notice_modal`.

    use super::*;

    fn approval(id: &str, words: bool) -> NoticeModalItem {
        NoticeModalItem {
            id: id.to_string(),
            tone: NoticeModalTone::Approval,
            title: "Let m7-arch link its agents with this Mac?".to_string(),
            message: Some(
                "Agents on m7-arch can then start, message and read agents on this Mac."
                    .to_string(),
            ),
            source: Vec::new(),
            action_label: Some("Approve".to_string()),
            deny_label: None,
            copy_text: None,
            hint: None,
            middle_label: None,
            middle_lasts: false,
            pairing: words.then(|| NoticeModalPairing {
                name: String::new(),
                kind_label: String::new(),
                phone: false,
                pin: Some("K7M4QX".to_string()),
                words: Vec::new(),
                check: "Approve only if m7-arch shows the same PIN.".to_string(),
            }),
        }
    }

    fn info(id: &str) -> NoticeModalItem {
        NoticeModalItem {
            id: id.to_string(),
            tone: NoticeModalTone::Warning,
            title: "Account unavailable".to_string(),
            message: None,
            source: Vec::new(),
            action_label: Some("Open Accounts".to_string()),
            deny_label: None,
            copy_text: None,
            hint: None,
            middle_label: None,
            middle_lasts: false,
            pairing: None,
        }
    }

    #[test]
    fn an_approval_opens_with_deny_focused() {
        assert!(opens_on_deny(Some(&approval("a", true))));
        assert!(opens_on_deny(Some(&approval("a", false))));
        assert!(!opens_on_deny(Some(&info("i"))));
        assert!(!opens_on_deny(None));
    }

    use NoticeKeyMods::{ApproveChord, Other, Plain};

    #[test]
    fn plain_enter_space_and_tab_are_left_to_gpui_on_an_approval() {
        let card = approval("a", true);
        for key in ["enter", "space", "tab"] {
            assert_eq!(
                notice_key(Some(&card), key, Plain, false),
                NoticeKey::Pass,
                "{key}"
            );
        }
    }

    #[test]
    fn only_a_fresh_approve_chord_on_enter_approves() {
        for words in [true, false] {
            let card = approval("a", words);
            assert_eq!(
                notice_key(Some(&card), "enter", ApproveChord, false),
                NoticeKey::Approve
            );
            // A held chord's repeats, another chord, or the chord on Space never approve.
            assert_eq!(
                notice_key(Some(&card), "enter", ApproveChord, true),
                NoticeKey::Pass
            );
            assert_eq!(
                notice_key(Some(&card), "enter", Other, false),
                NoticeKey::Pass
            );
            assert_eq!(
                notice_key(Some(&card), "space", ApproveChord, false),
                NoticeKey::Pass
            );
        }
        // On a notice that is no approval the chord is no Approve.
        assert_ne!(
            notice_key(Some(&info("i")), "enter", ApproveChord, false),
            NoticeKey::Approve
        );
    }

    #[test]
    fn escape_denies_a_card_with_words_and_puts_any_other_approval_aside() {
        assert_eq!(
            notice_key(Some(&approval("a", true)), "escape", Plain, false),
            NoticeKey::Deny
        );
        // Shift+Escape or another chord is no Deny; it only puts the card aside.
        assert_eq!(
            notice_key(Some(&approval("a", true)), "escape", Other, false),
            NoticeKey::Close
        );
        assert_eq!(
            notice_key(Some(&approval("a", false)), "escape", Plain, false),
            NoticeKey::Close
        );
    }

    #[test]
    fn notices_that_are_no_approval_keep_their_keys() {
        assert_eq!(
            notice_key(Some(&info("i")), "enter", Plain, false),
            NoticeKey::Close
        );
        assert_eq!(
            notice_key(Some(&info("i")), "escape", Plain, false),
            NoticeKey::Close
        );
        assert_eq!(
            notice_key(Some(&info("i")), "tab", Plain, false),
            NoticeKey::Pass
        );
        assert_eq!(notice_key(None, "escape", Plain, false), NoticeKey::Pass);
    }

    #[cfg(feature = "modal-demo-snapshot")]
    mod window {
        use super::*;
        use gpui::{
            AppContext as _, Entity, KeyUpEvent, Keystroke, TestAppContext, VisualTestContext,
        };
        use gpui_component::Root;
        use std::cell::RefCell;

        type Sent = Rc<RefCell<Vec<NoticeModalCommand>>>;

        /// The approval button that has the keyboard.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        enum Button {
            Deny,
            Approve,
        }
        use Button::{Approve, Deny};

        fn open(
            items: Vec<NoticeModalItem>,
            cx: &mut TestAppContext,
        ) -> (Entity<GpuiNoticeModalWindow>, &mut VisualTestContext, Sent) {
            cx.update(gpui_component::init);
            let sent: Sent = Rc::default();
            let host: NoticeModalHost = {
                let sent = sent.clone();
                Rc::new(move |command, _| sent.borrow_mut().push(command))
            };
            let palette = ModalPalette::resolve(false, None);
            let slot: Rc<RefCell<Option<Entity<GpuiNoticeModalWindow>>>> = Rc::default();
            let (_, cx) = cx.add_window_view({
                let slot = slot.clone();
                move |window, cx| {
                    let view =
                        cx.new(|cx| GpuiNoticeModalWindow::new(palette, host, items, window, cx));
                    *slot.borrow_mut() = Some(view.clone());
                    Root::new(view, window, cx)
                }
            });
            cx.update(|window, cx| window.draw(cx).clear(cx));
            let view = slot.borrow_mut().take().expect("the notice view");
            view.update(cx, |view, _| view.drawn_at -= TOO_SOON);
            (view, cx, sent)
        }

        fn focused(
            view: &Entity<GpuiNoticeModalWindow>,
            cx: &mut VisualTestContext,
        ) -> Option<Button> {
            cx.update(|window, cx| {
                let view = view.read(cx);
                if view.deny_focus.is_focused(window) {
                    Some(Deny)
                } else if view.approve_focus.is_focused(window) {
                    Some(Approve)
                } else {
                    None
                }
            })
        }

        /// One key as a keyboard sends it: down, then up.
        fn press(cx: &mut VisualTestContext, key: &'static str) {
            cx.simulate_keystrokes(key);
            let keystroke = Keystroke::parse(key).unwrap();
            cx.simulate_event(KeyUpEvent { keystroke });
            cx.update(|window, cx| window.draw(cx).clear(cx));
            cx.run_until_parked();
        }

        #[gpui::test]
        fn deny_has_focus_and_a_stray_enter_only_denies(cx: &mut TestAppContext) {
            let (view, cx, sent) = open(vec![approval("link", true)], cx);
            assert_eq!(focused(&view, cx), Some(Deny));
            press(cx, "enter");
            assert_eq!(
                *sent.borrow(),
                vec![NoticeModalCommand::Deny { id: "link".into() }]
            );
        }

        /// The approve chord on the test platform: Cmd+Enter on the Mac, Ctrl+Enter elsewhere.
        fn approve_chord(cx: &mut VisualTestContext) -> &'static str {
            if cx.update(|_, cx| cx.platform_info().is_mac()) {
                "cmd-enter"
            } else {
                "ctrl-enter"
            }
        }

        #[gpui::test]
        fn enter_or_space_on_a_focused_approve_does_nothing(cx: &mut TestAppContext) {
            let (view, cx, sent) = open(vec![approval("link", true)], cx);
            press(cx, "tab");
            assert_eq!(focused(&view, cx), Some(Approve));
            press(cx, "enter");
            press(cx, "space");
            assert!(
                sent.borrow().is_empty(),
                "plain Enter or Space never approves"
            );
        }

        #[gpui::test]
        fn the_approve_chord_approves_from_either_button(cx: &mut TestAppContext) {
            let (_, cx, sent) = open(vec![approval("link", true)], cx);
            let chord = approve_chord(cx);
            press(cx, chord);
            assert_eq!(
                *sent.borrow(),
                vec![NoticeModalCommand::Act { id: "link".into() }]
            );
            press(cx, "tab");
            press(cx, chord);
            assert_eq!(sent.borrow().len(), 2);
            assert_eq!(
                sent.borrow()[1],
                NoticeModalCommand::Act { id: "link".into() }
            );
        }

        #[gpui::test]
        fn a_yes_right_after_the_card_changed_does_not_count(cx: &mut TestAppContext) {
            let (view, cx, sent) = open(vec![approval("link", true)], cx);
            let mut swapped = approval("link", true);
            swapped.title = "Another question".into();
            view.update(cx, |view, cx| view.set_items(vec![swapped], cx));
            let chord = approve_chord(cx);
            press(cx, chord);
            assert!(sent.borrow().is_empty());
        }

        #[gpui::test]
        fn tab_wraps_and_shift_tab_goes_back(cx: &mut TestAppContext) {
            let (view, cx, sent) = open(vec![approval("link", true)], cx);
            press(cx, "tab");
            press(cx, "tab");
            assert_eq!(focused(&view, cx), Some(Deny));
            press(cx, "shift-tab");
            assert_eq!(focused(&view, cx), Some(Approve));
            press(cx, "shift-tab");
            assert_eq!(focused(&view, cx), Some(Deny));
            assert!(sent.borrow().is_empty());
        }

        #[gpui::test]
        fn space_on_deny_denies_and_on_approve_does_nothing(cx: &mut TestAppContext) {
            let (_, cx, sent) = open(vec![approval("link", true)], cx);
            press(cx, "space");
            press(cx, "tab");
            press(cx, "space");
            assert_eq!(
                *sent.borrow(),
                vec![NoticeModalCommand::Deny { id: "link".into() }]
            );
        }

        #[gpui::test]
        fn escape_denies_even_with_approve_focused(cx: &mut TestAppContext) {
            let (_, cx, sent) = open(vec![approval("link", true)], cx);
            press(cx, "tab");
            press(cx, "escape");
            assert_eq!(
                *sent.borrow(),
                vec![NoticeModalCommand::Deny { id: "link".into() }]
            );
        }

        /// A key that went down somewhere else (Enter in the chat composer as the card opened) and
        /// is released over the card presses nothing: GPUI presses a button only when the key went
        /// down on it.
        #[gpui::test]
        fn a_key_released_without_its_press_does_nothing(cx: &mut TestAppContext) {
            let (_, cx, sent) = open(vec![approval("link", true)], cx);
            cx.simulate_event(KeyUpEvent {
                keystroke: Keystroke::parse("enter").unwrap(),
            });
            cx.run_until_parked();
            assert!(sent.borrow().is_empty());
        }

        /// The next card in the queue starts on its own Deny, never on the Approve the last one had.
        #[gpui::test]
        fn the_next_card_starts_on_deny(cx: &mut TestAppContext) {
            let (view, cx, _) = open(vec![approval("first", true), approval("second", true)], cx);
            press(cx, "tab");
            assert_eq!(focused(&view, cx), Some(Approve));
            view.update(cx, |view, cx| {
                view.set_items(vec![approval("second", true)], cx)
            });
            cx.update(|window, cx| window.draw(cx).clear(cx));
            assert_eq!(focused(&view, cx), Some(Deny));
        }
    }
}
