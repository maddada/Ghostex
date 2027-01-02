//! The Cloud boxes page of Gx Air's settings: a service to connect, then what a day may cost, when a box
//! sleeps and the accounts it may use. The boxes themselves start when work needs one, as in Gx Max.

use super::super::super::super::native_modal_kit::*;
use super::super::super::air::{
    PillKind, RowText, air_card, air_heading, air_intro, air_pill, air_row, air_small, air_status,
};
use super::super::super::fields::{settings_icon, settings_number_input, settings_select};
use super::super::super::palette::SettingsPalette;
use super::CloudBoxesTab;
use super::cloud_limit::{LimitBox, amount};
use super::cloud_providers::plan_text;
use super::cloud_spend::{IDLE_KEY, row_options, usd};
use super::cloud_state::ConnectForm;
use super::rows::only_shown;
use ghostex_gx_protocol::cloud_box::{CloudAgentLogin, CloudProviderConnectionState};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, Div, FontWeight, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, Stateful, Styled as _, Window, div, px, svg,
};
use gpui_component::{h_flex, v_flex};
use serde_json::json;

/// The services to pick from, with what each is good for.
const SERVICES: [(&str, &str); 3] = [
    ("instabox", "Instabox"),
    ("agent37", "Agent 37"),
    ("boat", "Boat"),
];

/// The extension's own switch.
const SWITCH_KEY: &str = "cloudBoxesEnabled";

const GHOST_COLOR: u32 = 0x8b8bf0;
const GHOST_INK: u32 = 0x161616;

fn sleeping_ghost(size: f32) -> Div {
    let layer = |path: &'static str, color: u32| {
        svg()
            .absolute()
            .top_0()
            .left_0()
            .size(px(size))
            .path(path)
            .text_color(gpui::rgb(color))
    };
    div()
        .relative()
        .flex_shrink_0()
        .size(px(size))
        .child(layer("gbots/ghost.svg", GHOST_COLOR))
        .child(layer("gbots/face-sleepy.svg", GHOST_INK))
}

impl CloudBoxesTab {
    fn air_connected(&self, id: &str) -> bool {
        self.cloud
            .provider(id)
            .is_some_and(|service| service.state == CloudProviderConnectionState::Connected)
    }

    pub(super) fn render_air(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.store.read(cx).palette();
        let page = v_flex().w_full().gap(px(16.0));
        if !self.rpc_available(cx) {
            return page.child(air_intro(&p, "Gx can't reach its server on this computer."));
        }
        let failed = self.air_failed(&p, cx);
        if self.waits_for_answers(cx) || self.cloud.providers.is_none() {
            return if self.cloud.providers_error.is_some() && !failed.is_empty() {
                page.children(failed)
            } else {
                page.child(air_intro(&p, "Looking for your cloud boxes…"))
            };
        }
        let on = self.store.read(cx).bool(SWITCH_KEY)
            && SERVICES.iter().any(|(id, _)| self.air_connected(id));
        if self.air_picking || self.cloud.connect.is_some() {
            return page
                .children(self.air_pick(&p, window, cx))
                .children(failed);
        }
        if !on {
            return page.child(self.air_nothing_yet(&p, cx)).children(failed);
        }
        page.children(self.air_ready(&p, window, cx))
            .children(failed)
    }

    /// What this visit could not read, at the end of the page: the rows it belongs to wait for it.
    fn air_failed(&self, p: &SettingsPalette, cx: &Context<Self>) -> Vec<AnyElement> {
        let reads = [
            ("providers", &self.cloud.providers_error),
            ("runLimit", &self.cloud.limit_error),
            ("agentLogins", &self.cloud.logins_error),
        ];
        let failed = (reads.into_iter())
            .find_map(|(read, error)| (error.as_ref()).filter(|_| self.cloud.held(read).is_some()));
        let Some(error) = failed else {
            return Vec::new();
        };
        let again = bind_press(cx, |page: &mut Self, _, cx| page.load_cloud_all(cx));
        let again = air_pill(
            p,
            "air-cloud-again",
            "Try again",
            None,
            PillKind::Plain,
            again,
        );
        vec![
            air_intro(p, error.clone()).into_any_element(),
            h_flex().child(again).into_any_element(),
        ]
    }

    fn air_go_pick(&self, cx: &Context<Self>) -> BoundPress {
        bind_press(cx, |page: &mut Self, _, cx| {
            page.air_picking = true;
            page.store.update(cx, |store, cx| {
                if !store.bool(SWITCH_KEY) {
                    store.update_setting(SWITCH_KEY, json!(true), cx);
                }
            });
            cx.notify();
        })
    }

    fn air_nothing_yet(&self, p: &SettingsPalette, cx: &Context<Self>) -> AnyElement {
        v_flex()
            .w_full()
            .pt(px(48.0))
            .gap(px(14.0))
            .items_center()
            .text_center()
            .child(sleeping_ghost(84.0))
            .child(
                div()
                    .text_size(px(18.0))
                    .line_height(px(25.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hsla(p.foreground))
                    .child(tr_text("Work goes on while your computer is off")),
            )
            .child(
                air_intro(
                    p,
                    "A cloud box is a computer on the internet that Gx uses for you. Heavy work runs there, and yours stays quiet.",
                )
                .max_w(px(420.0)),
            )
            .child(air_pill(
                p,
                "air-cloud-start",
                "Set up a cloud box",
                None,
                PillKind::Main,
                self.air_go_pick(cx),
            ))
            .into_any_element()
    }

    fn air_pick(
        &mut self,
        p: &SettingsPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut rows = Vec::new();
        let mut open = None;
        for (id, name) in SERVICES {
            rows.push(self.air_service(p, id, name, cx));
            if let Some(form) = self.connect_form(p, id, window, cx) {
                open = Some(form);
            }
        }
        let back = bind_press(cx, |page: &mut Self, _, cx| {
            page.air_picking = false;
            page.close_connect_form(cx);
        });
        vec![
            air_intro(
                p,
                "Pick who the box comes from. You pay them for the hours it runs, on your own account there.",
            )
            .into_any_element(),
            air_card(p, rows).into_any_element(),
            open.unwrap_or_else(|| div().into_any_element()),
            h_flex()
                .child(air_pill(
                    p,
                    "air-cloud-back",
                    "Back",
                    None,
                    PillKind::Plain,
                    back,
                ))
                .into_any_element(),
        ]
    }

    /// One service: what it offers and Connect, or that it is ready.
    fn air_service(
        &self,
        p: &SettingsPalette,
        id: &'static str,
        name: &'static str,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let service = self.cloud.provider(id);
        let state = service.map(|service| &service.state);
        let line = match state {
            Some(CloudProviderConnectionState::Connected) => service.and_then(plan_text),
            Some(CloudProviderConnectionState::Expired) => Some("Sign in again".to_string()),
            Some(CloudProviderConnectionState::Error) => service.and_then(|s| s.error.clone()),
            _ => (self.cloud.prices.iter())
                .find(|prices| prices.provider.as_str() == id)
                .and_then(|prices| prices.free.split([',', ':', '.']).next())
                .filter(|offer| !offer.is_empty())
                .map(str::to_string),
        };
        let end = if self.air_connected(id) {
            Some(air_status(p, true, "Ready"))
        } else if self.cloud.connect.is_some() || service.is_none() {
            None
        } else {
            let connect = bind_press(cx, move |page: &mut Self, _, cx| {
                if id == "boat" {
                    page.open_connect_form(id, ConnectForm::Email, cx);
                } else {
                    page.connect_provider(id, json!({ "method": "browser" }), cx);
                }
            });
            let off = self
                .cloud
                .off("providers", cx)
                .or(self.cloud.busy.contains(id));
            let kind = if off.dimmed() {
                PillKind::Off
            } else {
                PillKind::Main
            };
            Some(air_pill(
                p,
                format!("air-cloud-{id}"),
                "Connect",
                None,
                kind,
                off.press(connect),
            ))
        };
        let picture = settings_icon("modals/settings/cloud.svg", 19.0, p.muted);
        let text = match line {
            Some(line) => RowText::plain(name).line(line),
            None => RowText::plain(name),
        };
        air_row(
            p,
            format!("air-cloud-row-{id}"),
            Some(picture.into_any_element()),
            text,
            end,
        )
    }

    /// The connected services, what a day costs and may cost, and the accounts.
    fn air_ready(
        &mut self,
        p: &SettingsPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut services: Vec<_> = SERVICES
            .iter()
            .filter(|(id, _)| self.air_connected(id))
            .map(|(id, name)| self.air_service(p, id, name, cx))
            .collect();
        services.extend(self.air_cost_today(p));
        let mut rules = Vec::new();
        rules.extend(self.air_day_limit(p, window, cx));
        rules.push(self.air_sleep(p, window, cx));
        let logins = self.cloud.logins.clone().unwrap_or_default();
        let logins: Vec<_> = logins
            .iter()
            .map(|login| self.air_login(p, login, window, cx))
            .collect();
        let mut page = vec![
            air_card(p, services).into_any_element(),
            air_card(p, rules).into_any_element(),
        ];
        if !logins.is_empty() {
            page.push(air_heading(p, "Accounts it may use").into_any_element());
            page.push(air_card(p, logins).into_any_element());
        }
        page.push(
            air_small(
                p,
                tr_text(
                    "Nothing more to do. Heavy work goes there by itself, or tell a project “do this in the cloud”.",
                ),
            )
            .into_any_element(),
        );
        if SERVICES.iter().any(|(id, _)| !self.air_connected(id)) {
            page.push(
                h_flex()
                    .child(air_pill(
                        p,
                        "air-cloud-more",
                        "Add another",
                        Some("titlebar/plus.svg"),
                        PillKind::Plain,
                        self.air_go_pick(cx),
                    ))
                    .into_any_element(),
            );
        }
        page
    }

    fn air_cost_today(&self, p: &SettingsPalette) -> Option<Stateful<Div>> {
        let limit = self.cloud.limit.as_ref()?;
        // Money is hidden in Broadcast mode.
        if crate::app::screenshot_mode::screenshot_mode_on() {
            return None;
        }
        let share = if limit.limit_usd > 0.0 {
            (limit.today_usd / limit.limit_usd).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };
        let words = ghostex_i18n::tr_args(
            "{cost} of ${limit}",
            &[
                ("cost", &usd(limit.today_usd)),
                ("limit", &amount(limit.limit_usd)),
            ],
        );
        let bar = div()
            .w(px(130.0))
            .h(px(5.0))
            .rounded_full()
            .overflow_hidden()
            .bg(hsla(p.foreground_alpha(0.1)))
            .child(
                div()
                    .h_full()
                    .w(gpui::relative(share))
                    .rounded_full()
                    .bg(hsla(p.foreground_alpha(0.6))),
            );
        let end = h_flex()
            .items_center()
            .gap(px(12.0))
            .child(bar)
            .child(air_small(p, words));
        Some(air_row(
            p,
            "air-cloud-today",
            None,
            RowText::new("Cost today"),
            Some(end.into_any_element()),
        ))
    }

    fn air_day_limit(
        &mut self,
        p: &SettingsPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let kept = self.cloud.limit.as_ref()?.kept_usd;
        let input = self.limit_input(LimitBox::Day, &amount(kept), window, cx);
        let end = h_flex()
            .items_center()
            .gap(px(6.0))
            .child(air_small(p, "$"))
            .child(settings_number_input(p, &input, 96.0, window, cx));
        let end = only_shown(end, self.cloud.off("runLimit", cx));
        Some(air_row(
            p,
            "air-cloud-limit",
            None,
            RowText::new("Most it may cost in a day").about("Work there stops when it gets to it"),
            Some(end.into_any_element()),
        ))
    }

    fn air_sleep(
        &mut self,
        p: &SettingsPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let saved = format!("{:.0}", self.store.read(cx).values().f64(IDLE_KEY));
        let options = row_options(IDLE_KEY, &saved, "minutes");
        let select = settings_select(
            self,
            p,
            "air-cloud-idle",
            &options,
            &saved,
            Some(170.0),
            false,
            None,
            |page: &mut Self, picked: String, _, cx| {
                if let Ok(minutes) = picked.parse::<u32>() {
                    page.store.update(cx, |store, cx| {
                        store.update_setting(IDLE_KEY, json!(minutes), cx)
                    });
                }
            },
            window,
            cx,
        );
        air_row(
            p,
            "air-cloud-sleep",
            None,
            RowText::new("Go to sleep when idle").about("A sleeping box costs almost nothing"),
            Some(select),
        )
    }

    /// Gx Max's row, which says what a token is and how to end one.
    fn air_login(
        &mut self,
        p: &SettingsPalette,
        login: &CloudAgentLogin,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        div()
            .id(SharedString::from(format!(
                "air-cloud-login-{}",
                login.account_id
            )))
            .w_full()
            .px(px(8.0))
            .py(px(4.0))
            .when(self.cloud.busy.contains(&login.account_id), |row| {
                row.opacity(0.6)
            })
            .child(self.cloud_login_row(p, login, window, cx))
    }
}
