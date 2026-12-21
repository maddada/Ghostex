//! The one-time Linux notice "Easy Connect is more secure": this computer now hosts Easy Connect
//! only with Ghostex's own checked helper, that gave it a new address, and the devices paired with
//! the old one are listed, each with Reconnect (Connect a device on its tab) until it pairs again.
//!
//! CDXC:RemotePairing 2026-12-03 DECISION:
//! User (Q353, then the notice page Q1 to Q3 and Q369 "Yes, build it"): title "Easy Connect is more secure" and the text "To improve security, this computer now uses only Ghostex's own checked version of Easy Connect. Phones connected to it need to pair again."; then "we need to show the connected phones/devices with reconnect button for each one so it's easier that way". Only the devices that used Easy Connect are listed, each Reconnect opens Connect a device on that device's tab, a device that pairs again reads Reconnected, the notice closes by itself once all have, and the footer has only Close.
//!
//! The view only draws the rows it is given and reports clicks; the app polls gxserver and keeps
//! it open (app/easy_connect_helper_notice_lifecycle.rs). It holds no app types.
//! SEE-ALSO: server/src/tailcat/helper_notice.rs (when it is due, and the rows).
use super::native_modal_kit::*;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Context, FocusHandle, FontWeight, InteractiveElement as _, IntoElement,
    KeyDownEvent, ParentElement as _, Render, Rgba, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, div, px,
};
use gpui_component::{h_flex, v_flex};
use std::rc::Rc;

pub(crate) const EASY_CONNECT_HELPER_NOTICE_WIDTH: f32 = 440.0;
/// First-frame height only; the window is resized to the measured layout on the first prepaint.
pub(crate) const EASY_CONNECT_HELPER_NOTICE_INITIAL_HEIGHT: f32 = 320.0;

const CONTENT_GAP: f32 = 20.0;
const FIT_EXTRA_HEIGHT: f32 =
    MODAL_WINDOW_PADDING * 2.0 + MODAL_SECTION_GAP + MODAL_FOOTER_BUTTON_HEIGHT;
/// Past this many rows the list scrolls inside the notice.
const VISIBLE_ROWS: f32 = 4.0;
const ROW_HEIGHT: f32 = 56.0;

const ICON_SHIELD: &str = "modals/settings/shield-check.svg";
const ICON_PHONE: &str = "modals/settings/device-mobile.svg";
const ICON_COMPUTER: &str = "modals/settings/device-laptop.svg";
const ICON_CHECK: &str = "modals/settings/check.svg";

pub(crate) const EASY_CONNECT_HELPER_NOTICE_TITLE: &str = "Easy Connect is more secure";
pub(crate) const EASY_CONNECT_HELPER_NOTICE_TEXT: &str = "To improve security, this computer now uses only Ghostex's own checked version of Easy Connect. Phones connected to it need to pair again.";

/// One device the notice lists.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct HelperNoticeDevice {
    pub(crate) id: String,
    pub(crate) name: String,
    /// A phone (Connect a device's Phone tab) or a computer (its Computer tab).
    pub(crate) phone: bool,
    /// "Last connected today", or "Paired again" once it has.
    pub(crate) detail: String,
    pub(crate) reconnected: bool,
}

/// What a click asks the app to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum HelperNoticeCommand {
    /// Reconnect on a row: Connect a device on that device's tab.
    Reconnect { phone: bool },
    /// Close, Escape or the corner X: not shown again.
    Close,
}

pub(crate) type HelperNoticeHost = Rc<dyn Fn(HelperNoticeCommand, &mut App)>;

pub(crate) struct GpuiEasyConnectHelperNoticeWindow {
    host: HelperNoticeHost,
    palette: ModalPalette,
    devices: Vec<HelperNoticeDevice>,
    fit: ModalFit,
    focus_handle: FocusHandle,
}

impl GpuiEasyConnectHelperNoticeWindow {
    pub(crate) fn new(
        palette: ModalPalette,
        host: HelperNoticeHost,
        devices: Vec<HelperNoticeDevice>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);
        Self {
            host,
            palette,
            devices,
            fit: ModalFit::new(),
            focus_handle,
        }
    }

    pub(crate) fn set_devices(&mut self, devices: Vec<HelperNoticeDevice>, cx: &mut Context<Self>) {
        if devices.len() != self.devices.len() {
            self.fit.refit();
        }
        if devices != self.devices {
            self.devices = devices;
            cx.notify();
        }
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        (self.host)(HelperNoticeCommand::Close, cx);
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            // Escape only: Enter typed for a chat as the notice opens would dismiss it for good.
            "escape" => self.close(cx),
            _ => return,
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

    fn header(&self) -> AnyElement {
        let p = self.palette;
        h_flex()
            .w_full()
            .items_start()
            .gap(px(12.0))
            .child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .justify_center()
                    .size(px(36.0))
                    .rounded(px(10.0))
                    .bg(hsla(p.raised))
                    .child(modal_icon(ICON_SHIELD, 20.0, p.foreground)),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(4.0))
                    .child(
                        Self::text(16.0, 21.0, p.foreground, EASY_CONNECT_HELPER_NOTICE_TITLE)
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(Self::text(
                        13.0,
                        20.0,
                        p.muted,
                        EASY_CONNECT_HELPER_NOTICE_TEXT,
                    )),
            )
            .into_any_element()
    }

    fn device_row(
        &self,
        index: usize,
        device: &HelperNoticeDevice,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = self.palette;
        let value = if device.reconnected {
            h_flex()
                .flex_shrink_0()
                .items_center()
                .gap(px(6.0))
                .child(modal_icon(ICON_CHECK, 14.0, p.muted))
                .child(Self::text(13.0, 18.0, p.muted, "Reconnected").whitespace_nowrap())
                .into_any_element()
        } else {
            let phone = device.phone;
            reconnect_button(
                &p,
                SharedString::from(format!("easy-connect-helper-notice-reconnect-{index}")),
                move |this: &mut Self, _, cx| {
                    (this.host)(HelperNoticeCommand::Reconnect { phone }, cx);
                },
                cx,
            )
        };
        h_flex()
            .w_full()
            .min_h(px(40.0))
            .px(px(12.0))
            .py(px(8.0))
            .gap(px(12.0))
            .items_center()
            .justify_between()
            .when(index > 0, |row| {
                row.border_t_1().border_color(hsla(p.hairline))
            })
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(3.0))
                    .child(
                        h_flex()
                            .min_w_0()
                            .items_center()
                            .gap(px(6.0))
                            .child(modal_icon(
                                if device.phone {
                                    ICON_PHONE
                                } else {
                                    ICON_COMPUTER
                                },
                                15.0,
                                p.foreground,
                            ))
                            .child(
                                Self::text(14.0, 20.0, p.foreground, device.name.clone())
                                    .min_w_0()
                                    .truncate(),
                            ),
                    )
                    .child(Self::text(
                        12.0,
                        16.0,
                        p.muted,
                        crate::app::screenshot_mode::masked_string(device.detail.clone()),
                    )),
            )
            .child(value)
            .into_any_element()
    }

    fn device_list(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.devices.is_empty() {
            return None;
        }
        let p = self.palette;
        let rows: Vec<AnyElement> = self
            .devices
            .clone()
            .iter()
            .enumerate()
            .map(|(index, device)| self.device_row(index, device, cx))
            .collect();
        Some(
            div()
                .id("easy-connect-helper-notice-devices")
                .w_full()
                .max_h(px(ROW_HEIGHT * VISIBLE_ROWS))
                .overflow_y_scroll()
                .rounded(px(MODAL_RADIUS_CONTROL))
                .border_1()
                .border_color(hsla(p.hairline))
                .child(v_flex().w_full().children(rows))
                .into_any_element(),
        )
    }
}

/// A row's Reconnect: the notice's plain small button, never an accent one.
fn reconnect_button<V: 'static>(
    p: &ModalPalette,
    id: SharedString,
    on_click: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
    cx: &mut Context<V>,
) -> AnyElement {
    let fills = neutral_button_fills(p.light);
    h_flex()
        .id(id.clone())
        .role(gpui::Role::Button)
        .aria_label("Reconnect")
        .flex_shrink_0()
        .h(px(28.0))
        .px(px(10.0))
        .items_center()
        .justify_center()
        .rounded(px(MODAL_RADIUS_CONTROL))
        .bg(hsla(fills.rest))
        .text_size(px(13.0))
        .text_color(hsla(p.foreground))
        .whitespace_nowrap()
        .cursor_pointer()
        .hover(move |this| this.bg(hsla(fills.hover)))
        .active(move |this| this.bg(hsla(fills.pressed)))
        .on_bound_press(bind_press(cx, on_click))
        .child("Reconnect")
        .into_any_element()
}

impl Render for GpuiEasyConnectHelperNoticeWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let mut content = vec![self.header()];
        content.extend(self.device_list(cx));
        let footer = modal_footer(vec![modal_action_button(
            &p,
            "easy-connect-helper-notice-close",
            "Close",
            None,
            ModalButtonTone::Neutral,
            false,
            |this: &mut Self, _, cx| this.close(cx),
            cx,
        )]);
        let measured = v_flex()
            .w_full()
            .on_children_prepainted(self.fit.listener(FIT_EXTRA_HEIGHT))
            .child(v_flex().w_full().gap(px(CONTENT_GAP)).children(content));
        let content = if self.fit.scrolls() {
            div()
                .id("easy-connect-helper-notice-content")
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
            .id("ghostex-gpui-easy-connect-helper-notice")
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
                    .child(footer),
            )
    }
}

impl ModalCornerClose for GpuiEasyConnectHelperNoticeWindow {
    fn close_from_corner(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.close(cx);
    }
}
