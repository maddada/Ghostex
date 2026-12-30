//! The Phone page of Gx Air's settings: the code and three steps, then the phones. Max's own dialog
//! shows the real code, and Max's own rows ask about a phone that waits.

use super::super::super::super::connect_device_modal::{
    GHOSTEX_ANDROID_INSTALL_URL, GHOSTEX_IPHONE_INSTALL_URL,
};
use super::super::super::super::native_modal_kit::*;
use super::super::super::air::{
    PillKind, RowText, air_card, air_heading, air_pill, air_row, air_small,
};
use super::super::super::fields::settings_icon;
use super::super::super::palette::SettingsPalette;
use super::model::{PairedDevice, is_paired_device_connected_now, is_phone_platform};
use super::paired_devices::{pending_device_row, shown_device_name};
use super::style::*;
use super::your_devices::Answer;
use super::{RemoteTab, no_server_line};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, Div, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, Stateful, Styled as _, div, px,
};
use gpui_component::{h_flex, v_flex};

const TILE: f32 = 176.0;

/// "Used today", or what keeps the phone out.
fn phone_line(device: &PairedDevice, now: i64) -> String {
    if device.legacy {
        return ghostex_i18n::tr("Connect it again from the phone").to_string();
    }
    if is_paired_device_connected_now(device, now) {
        return ghostex_i18n::tr("Connected now").to_string();
    }
    let Some(seen) = device.last_seen_at.as_deref() else {
        return ghostex_i18n::tr("Not used yet").to_string();
    };
    match super::model::format_paired_device_day(seen, now).as_str() {
        "today" => ghostex_i18n::tr("Used today").to_string(),
        "yesterday" => ghostex_i18n::tr("Used yesterday").to_string(),
        day => ghostex_i18n::tr_args("Last used {day}", &[("day", day)]),
    }
}

/// The place of the code, which shows in the Connect a phone window: never here, where anyone who
/// looks over could scan it (CDXC:RemotePairing 2026-10-24 in easy_connect.rs).
fn code_tile(p: &SettingsPalette, show: BoundPress) -> Div {
    let quiet = hsla(p.foreground_alpha(0.22));
    let corner = move || {
        div()
            .absolute()
            .size(px(34.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(8.0))
            .border_2()
            .border_color(quiet)
            .child(div().size(px(12.0)).rounded(px(3.0)).bg(quiet))
    };
    div()
        .relative()
        .flex_shrink_0()
        .size(px(TILE))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(UI_RADIUS_CHAT))
        .border_1()
        .border_color(hsla(p.hairline))
        .bg(hsla(p.foreground_alpha(0.03)))
        .child(corner().left(px(18.0)).top(px(18.0)))
        .child(corner().right(px(18.0)).top(px(18.0)))
        .child(corner().left(px(18.0)).bottom(px(18.0)))
        .child(air_pill(
            p,
            "air-show-code",
            "Show the code",
            None,
            PillKind::Main,
            show,
        ))
}

impl RemoteTab {
    pub(super) fn render_air_phone(&mut self, cx: &mut Context<Self>) -> Div {
        let t = self.tokens(cx);
        let page = v_flex().w_full().gap(px(18.0));
        if !self.rpc_available(cx) {
            return page.child(no_server_line(&t));
        }
        page.child(self.air_connect(&t, cx))
            .children(self.air_waiting(&t, cx))
            .children(self.air_phones(&t, cx))
    }

    fn air_connect(&self, t: &RemoteTokens, cx: &mut Context<Self>) -> AnyElement {
        let p = &t.p;
        let step = |number: &'static str, text: &'static str| {
            h_flex()
                .gap(px(12.0))
                .items_center()
                .child(
                    div()
                        .size(px(24.0))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .bg(hsla(p.foreground_alpha(0.10)))
                        .text_size(px(12.5))
                        .child(number),
                )
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .text_size(px(14.5))
                        .child(tr_text(text)),
                )
        };
        let store = |id: &'static str, label: &'static str, url: &'static str| {
            let press = bind_press(cx, move |tab: &mut Self, _, cx| tab.open_url(url, cx));
            air_pill(p, id, label, None, PillKind::Plain, press)
        };
        let iphone = store("air-iphone", "iPhone", GHOSTEX_IPHONE_INSTALL_URL);
        let android = store("air-android", "Android", GHOSTEX_ANDROID_INSTALL_URL);
        let show = bind_press(cx, |tab: &mut Self, _, cx| {
            tab.open_connect_device("phone", cx)
        });
        h_flex()
            .w_full()
            .items_start()
            .gap(px(26.0))
            .pt(px(4.0))
            .child(code_tile(p, show))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(12.0))
                    .child(step("1", "Get Gx on your phone"))
                    .child(
                        h_flex()
                            .pl(px(36.0))
                            .gap(px(8.0))
                            .child(iphone)
                            .child(android),
                    )
                    .child(step("2", "Open it and scan the code"))
                    .child(step("3", "Your chats are there")),
            )
            .into_any_element()
    }

    /// A phone or computer that scanned the code and waits for the user.
    fn air_waiting(&mut self, t: &RemoteTokens, cx: &mut Context<Self>) -> Option<AnyElement> {
        let waiting = self.pending_devices.clone();
        let rows: Vec<Stateful<Div>> = waiting
            .into_iter()
            .map(|device| {
                div()
                    .id(SharedString::from(format!("air-waiting-{}", device.id)))
                    .child(pending_device_row(self, t, true, device, cx))
            })
            .collect();
        (!rows.is_empty()).then(|| air_card(&t.p, rows).into_any_element())
    }

    fn air_phones(&mut self, t: &RemoteTokens, cx: &mut Context<Self>) -> Option<AnyElement> {
        let devices = self.paired_devices.clone()?;
        let phones: Vec<(usize, PairedDevice)> = devices
            .into_iter()
            .enumerate()
            .filter(|(_, device)| is_phone_platform(&device.platform))
            .collect();
        if phones.is_empty() {
            return None;
        }
        let rows = phones
            .into_iter()
            .map(|(index, device)| self.air_phone_row(t, index, &device, cx))
            .collect();
        let still_open = self.still_open.clone();
        Some(
            v_flex()
                .w_full()
                .gap(px(10.0))
                .child(air_heading(&t.p, "Your phones"))
                .child(air_card(&t.p, rows))
                // Said where Remove was pressed, until those computers have followed.
                .children(still_open.into_iter().map(|line| air_small(&t.p, line)))
                .into_any_element(),
        )
    }

    fn air_phone_row(
        &self,
        t: &RemoteTokens,
        index: usize,
        device: &PairedDevice,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = &t.p;
        let name = shown_device_name(&device.name, &device.platform, Some(index));
        let removing = self.removing_device.as_deref() == Some(device.id.as_str());
        let off = self.waits_for(Answer::Paired, cx).or(removing);
        let asking = self.confirming_device.as_deref() == Some(device.id.as_str());
        let pill = |what: &str, label: &'static str, kind, press: BoundPress| {
            air_pill(
                p,
                format!("air-phone-{}-{what}", device.id),
                label,
                None,
                if off.dimmed() { PillKind::Off } else { kind },
                off.press(press),
            )
        };
        let id = device.id.clone();
        let end = if asking {
            let cancel = bind_press(cx, |tab: &mut Self, _, cx| {
                tab.confirming_device = None;
                cx.notify();
            });
            let remove = bind_press(cx, move |tab: &mut Self, _, cx| {
                tab.confirming_device = None;
                tab.remove_paired_device(id.clone(), cx);
            });
            h_flex()
                .gap(px(8.0))
                .child(pill("keep", "Keep", PillKind::Plain, cancel))
                .child(pill("sure", "Remove", PillKind::Danger, remove))
        } else {
            let ask = bind_press(cx, move |tab: &mut Self, _, cx| {
                tab.confirming_device = Some(id.clone());
                cx.notify();
            });
            h_flex().child(pill("remove", "Remove", PillKind::Plain, ask))
        };
        let line = if removing {
            ghostex_i18n::tr("Removing…").to_string()
        } else if asking && device.out_everywhere {
            ghostex_i18n::tr("It loses all your computers").to_string()
        } else if asking {
            ghostex_i18n::tr("It loses this computer").to_string()
        } else {
            phone_line(device, self.now)
        };
        let picture = settings_icon("modals/settings/device-mobile.svg", 19.0, p.muted);
        air_row(
            p,
            format!("air-phone-{}", device.id),
            Some(picture.into_any_element()),
            RowText::plain(name).line(line),
            Some(end.into_any_element()),
        )
        .when(removing, |row| row.opacity(0.6))
    }
}
