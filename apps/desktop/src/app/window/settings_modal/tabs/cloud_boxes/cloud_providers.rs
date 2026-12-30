//! "Services": Instabox, Boat, Agent 37 and AgentBox (and the debug-only Local provider), each with
//! its plan and account, or what it offers, and what a normal box costs there. One Connect button
//! starts what the service has: the browser, or a pasted key (Q998 "browser then key").
//! Instabox's browser sign-in finishes on its own; Boat's asks for the account's email first and
//! then shows a 6-digit code to type on Boat's page.
use super::super::super::fields::{
    ButtonVariant, ListItemStatus, MenuRow, MoreMenu, settings_button, settings_more_menu,
    settings_section_unread, settings_text_input, skeleton, unread_line,
};
use super::super::super::palette::SettingsPalette;
use super::cloud_state::ConnectForm;
use super::model::{StatusSummary, status_summary};
use super::rows::{Line, Row, RowIcon, plain_title, price_block, row_info};
use super::{CloudBoxesTab, homepage_link};
use ghostex_gx_protocol::cloud_box::{
    CloudConnectMethod, CloudProvider, CloudProviderConnectionState, CloudProviderId,
    ConnectResult, ProvidersResult,
};
use gpui::{
    AnyElement, App, AppContext as _, Context, IntoElement, ParentElement as _, SharedString,
    Styled as _, Window, div, px,
};
use gpui_component::input::InputState;
use gpui_component::{h_flex, v_flex};
use serde_json::{Value, json};
use std::time::Duration;

const ICON_CLOUD: &str = "modals/settings/cloud.svg";
const ICON_BOX: &str = "modals/settings/box.svg";
const ICON_KEY: &str = "modals/settings/key.svg";
const ICON_EXTERNAL: &str = "modals/settings/external-link.svg";

/// Validating a key or starting a sign-in reaches the provider.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(45);

/// The providers this page always lists, in order; Local joins when gxserver lists it.
pub(super) const LISTED: [(&str, &str); 3] = [
    ("instabox", "Instabox"),
    ("boat", "Boat"),
    ("agent37", "Agent 37"),
];

/// Whether a pasted key is the only way to connect the service.
pub(super) fn connects_by_key(provider: &CloudProvider) -> bool {
    !(provider.connect_methods).contains(&CloudConnectMethod::Browser)
}

/// Each service's own page. Local has none.
fn homepage(id: &str) -> Option<&'static str> {
    match id {
        "instabox" => Some("https://instabox.sh"),
        "boat" => Some("https://boat.dev"),
        "agent37" => Some("https://www.agent37.com"),
        _ => None,
    }
}

const LOCAL_TOOLTIP: &str = "For development: a box is a Docker container on this computer running the same Ghostex server a cloud box runs. Free, and shown only with Show debug UI controls on.";

pub(super) fn plan_text(provider: &CloudProvider) -> Option<String> {
    let mut parts = Vec::new();
    if let Some(account) = provider
        .account_label
        .as_ref()
        .or(provider.account_email.as_ref())
    {
        // Masked in Broadcast mode (CDXC:ScreenshotMode 2026-12-16 in app/screenshot_mode.rs).
        parts.push(crate::app::screenshot_mode::masked_string(account.clone()));
    }
    if let Some(plan) = provider.plan.as_ref().filter(|plan| !plan.is_empty()) {
        let mut plan = plan.clone();
        if let Some(first) = plan.get_mut(..1) {
            first.make_ascii_uppercase();
        }
        parts.push(ghostex_i18n::tr_args("{plan} plan", &[("plan", &plan)]));
    }
    // The one limit that matters day to day. The provider's own note names the plan again, and one
    // saved by an older Ghostex can be out of date.
    if let Some(limits) = &provider.limits {
        if limits.max_boxes == Some(1) {
            parts.push(ghostex_i18n::tr("One box at a time").to_string());
        } else if let Some(hours) = (limits.max_box_run_seconds)
            .map(|seconds| seconds / 3600)
            .filter(|hours| *hours > 0)
        {
            parts.push(ghostex_i18n::tr_args(
                "Boxes stop after {hours} hours",
                &[("hours", &hours.to_string())],
            ));
        }
    }
    (!parts.is_empty()).then(|| parts.join(" · "))
}

impl CloudBoxesTab {
    pub(super) fn cloud_providers_section(
        &mut self,
        p: &SettingsPalette,
        show: impl Fn(&str) -> bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let services = self.listed_services();
        let ids: Vec<&'static str> = services.iter().map(|(id, _)| *id).collect();
        let groups = self.service_groups(&ids, cx);
        let searching = self.store.read(cx).is_searching();
        // Someone new picks from all of them, with no heading between.
        let pick = !searching && self.first_visit(cx);
        // A search for prices shows what each service asks for.
        let prices = show("cloudBoxesPrices");
        let mut rows = Vec::new();
        // Without a service to show, the line under the page's title says it.
        let known = self.cloud.providers.is_some();
        let mut failed = (self.cloud.providers_error.as_ref())
            .filter(|_| known)
            .map(|error| {
                ghostex_i18n::tr_args(
                    "Ghostex could not read the services: {error}",
                    &[("error", error)],
                )
            });
        let mut rest = Vec::new();
        let mut rest_count = 0;
        for (id, label) in services {
            let key = match id {
                "agent37" => "cloudBoxesAgent37",
                "boat" => "cloudBoxesBoat",
                "agentbox" => "agentboxStatus",
                _ => "cloudBoxesInstabox",
            };
            if !show(key) && !prices {
                continue;
            }
            let on = pick || groups.on.contains(&id);
            if !on {
                rest_count += 1;
                if !groups.rest_open && !searching {
                    continue;
                }
            }
            let row = if id == "agentbox" {
                let summary = status_summary(self.status.as_ref());
                // Its row says only that the check failed. Not a word for the translators: a name
                // and what the server said.
                failed = failed.or_else(|| {
                    let error = self.agentbox_error(&summary)?;
                    Some(["AgentBox", error].join(": "))
                });
                self.status_row(p, &summary, window, cx)
            } else {
                self.cloud_provider_row(p, id, label, window, cx)
            };
            let form = self.connect_form(p, id, window, cx);
            if on {
                rows.push(self.moved_row(p, id, row, cx));
                rows.extend(form);
            } else {
                rest.push(row);
                rest.extend(form);
            }
        }
        if rest_count > 0 {
            rows.push(self.rest_heading(p, rest_count, groups.rest_open, searching, cx));
            rows.extend(rest);
        }
        // Rows from before wait for a read that works. The reason takes the room of the line over
        // them, so nothing under it moves, however long it is.
        let unread = failed.map(|failed| {
            unread_line(
                p,
                "cloud-providers-unread",
                &failed,
                self.cloud.loading.contains("providers") || self.status_loading,
                |page: &mut Self, _window, cx| {
                    page.cloud.regroup = true;
                    page.refresh_all(cx);
                },
                cx,
            )
        });
        let (title, description) = if pick {
            ("Pick a service", "You can connect more than one.")
        } else {
            (
                "Services",
                "On your own accounts. They bill you, not Ghostex.",
            )
        };
        let all_prices = self.prices_button(p, cx);
        settings_section_unread(p, title, Some(description.into()), unread, all_prices, rows)
            .map(IntoElement::into_any_element)
    }

    /// Why AgentBox's last check failed: gxserver didn't answer, or AgentBox reported it.
    pub(super) fn agentbox_error<'a>(&'a self, summary: &'a StatusSummary) -> Option<&'a str> {
        let reported = summary.error.as_ref();
        (self.status_error.as_ref())
            .or(reported.filter(|_| summary.installed == Some(true)))
            .map(String::as_str)
    }

    /// The services of the page, in order.
    pub(super) fn listed_services(&self) -> Vec<(&'static str, &'static str)> {
        let mut services = LISTED.to_vec();
        if self.cloud.provider("local").is_some() {
            services.push(("local", "Local (Docker)"));
        }
        services.push(("agentbox", "AgentBox"));
        services
    }

    /// The plan and the account of a connected service. [`plan_text`] is Gx Air's.
    fn account_facts(provider: &CloudProvider) -> Vec<String> {
        let mut facts = Vec::new();
        match provider.plan.as_ref().filter(|plan| !plan.is_empty()) {
            Some(plan) => {
                let mut plan = plan.clone();
                if let Some(first) = plan.get_mut(..1) {
                    first.make_ascii_uppercase();
                }
                facts.push(ghostex_i18n::tr_args("{plan} plan", &[("plan", &plan)]));
            }
            None if provider.id == CloudProviderId::Agent37 => {
                facts.push(ghostex_i18n::tr("No plan needed").to_string())
            }
            None => {}
        }
        if let Some(account) = (provider.account_email.as_ref())
            .or(provider.account_label.as_ref())
            .filter(|account| !account.is_empty())
        {
            // Masked in Broadcast mode (CDXC:ScreenshotMode 2026-12-16 in app/screenshot_mode.rs).
            facts.push(crate::app::screenshot_mode::masked_string(account.clone()));
        }
        // The one limit that matters day to day.
        if let Some(limits) = &provider.limits {
            if limits.max_boxes == Some(1) {
                facts.push(ghostex_i18n::tr("One box at a time").to_string());
            } else if let Some(hours) = (limits.max_box_run_seconds)
                .map(|seconds| seconds / 3600)
                .filter(|hours| *hours > 0)
            {
                facts.push(ghostex_i18n::tr_args(
                    "Boxes stop after {hours} hours",
                    &[("hours", &hours.to_string())],
                ));
            }
        }
        if facts.is_empty() {
            facts.push(ghostex_i18n::tr("Connected").to_string());
        }
        facts
    }

    fn provider_line(&self, id: &str, cx: &Context<Self>) -> Line {
        let tr = |words: &'static str| ghostex_i18n::tr(words).to_string();
        let waiting = matches!(
            &self.cloud.connect,
            Some((open, ConnectForm::Waiting { .. })) if open == id
        );
        if !self.rpc_available(cx) {
            return Line::new(ListItemStatus::Warning, tr("Server not reachable"));
        }
        let Some(provider) = self.cloud.provider(id) else {
            return if self.to_come("providers", cx) {
                Line::to_come(self.likely_line(id, cx))
            } else {
                Line::new(ListItemStatus::Neutral, tr("Not connected"))
            };
        };
        if waiting {
            return Line::new(
                ListItemStatus::Neutral,
                tr("Waiting for you to finish in the browser…"),
            );
        }
        match &provider.state {
            CloudProviderConnectionState::Connected => {
                // Local has no account or plan.
                let mut facts = if id == "local" {
                    vec![tr("Free")]
                } else {
                    Self::account_facts(provider)
                };
                if provider.available {
                    if id == "local" {
                        facts.push(tr("Docker running"));
                    }
                } else if let Some(reason) = &provider.unavailable_reason {
                    let reason = if id == "local" {
                        reason.split(". ").next().unwrap_or_default()
                    } else {
                        reason
                    };
                    facts.push(ghostex_i18n::tr_sent(reason.trim_end_matches('.')));
                }
                Line {
                    dot: if provider.available {
                        ListItemStatus::Success
                    } else {
                        ListItemStatus::Warning
                    },
                    facts,
                    strong: None,
                    to_come: None,
                }
            }
            // The notice at the top of the page says what that means (notices.rs).
            CloudProviderConnectionState::Expired => {
                Line::new(ListItemStatus::Warning, tr("Refused your key"))
            }
            CloudProviderConnectionState::Error => Line::new(
                ListItemStatus::Warning,
                (provider.error.as_deref())
                    .map_or_else(|| tr("Connection failed"), ghostex_i18n::tr_sent),
            ),
            _ if self.to_come("sizes", cx) => Line::to_come(self.likely_offer(id)),
            _ => {
                let offer = (self.cloud.about(id)).map(|about| about.offer.as_str());
                Line::new(
                    ListItemStatus::Neutral,
                    ghostex_i18n::tr_sent(
                        offer
                            .filter(|offer| !offer.is_empty())
                            .unwrap_or("Not connected"),
                    ),
                )
            }
        }
    }

    /// What will most likely stand under the name of service `id`: its account when the last visit
    /// saw it connected, else what gxserver says it offers (packages/gx-cloud `services`).
    pub(super) fn likely_line(&self, id: &str, cx: &Context<Self>) -> String {
        if id != "agentbox" && self.was_on(id, cx) {
            let plan = if id == "agent37" {
                ghostex_i18n::tr("No plan needed").to_string()
            } else {
                ghostex_i18n::tr_args("{plan} plan", &[("plan", "starter")])
            };
            let limit = ghostex_i18n::tr("One box at a time");
            return format!("{plan} · name@example.com · {limit}");
        }
        self.likely_offer(id)
    }

    pub(super) fn likely_offer(&self, id: &str) -> String {
        if let Some(about) = (self.cloud.about(id)).filter(|about| !about.offer.is_empty()) {
            return ghostex_i18n::tr_sent(&about.offer);
        }
        ghostex_i18n::tr_sent(match id {
            "instabox" => {
                "Free plan with one box and a card, which isn't charged. Then from $20 a month."
            }
            "boat" => "Free for 7 days with a card. Then from $20 a month.",
            "agent37" => "$5 free with a card, which isn't charged. No plan needed.",
            _ => "Free tool for your own server or five more clouds.",
        })
    }

    /// What service `id` asks for an hour, at the right of its row.
    pub(super) fn service_price(
        &self,
        p: &SettingsPalette,
        id: &str,
        cx: &App,
    ) -> Option<AnyElement> {
        if let Some(about) = self.cloud.about(id) {
            return price_block(p, &about.price, &about.price_of);
        }
        if id == "local" || !self.to_come("sizes", cx) {
            return None;
        }
        let likely = price_block(p, "$0.034 an hour", "for 4 CPU and 8 GB");
        likely.map(|price| skeleton(p, price).into_any_element())
    }

    fn cloud_provider_row(
        &mut self,
        p: &SettingsPalette,
        id: &'static str,
        label: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let line = (self.failed_line(id)).unwrap_or_else(|| self.provider_line(id, cx));
        let provider = self.cloud.provider(id).cloned();
        let held = self.cloud.held("providers");
        let off = self
            .cloud
            .off("providers", cx)
            .or(self.cloud.busy.contains(id));
        let form_open = matches!(&self.cloud.connect, Some((open, _)) if open == id);
        let state = provider.as_ref().map(|provider| provider.state.clone());
        let mut controls: Vec<AnyElement> = self.service_price(p, id, cx).into_iter().collect();
        if provider.is_none() && self.to_come("providers", cx) {
            let likely = if self.was_on(id, cx) {
                div().size(px(32.0)).into_any_element()
            } else {
                settings_button(
                    p,
                    SharedString::from(format!("cloud-boxes-connect-{id}")),
                    "Connect…",
                    None,
                    ButtonVariant::Outline,
                    false,
                    None,
                    |_: &mut Self, _, _| {},
                    cx,
                )
            };
            controls.push(skeleton(p, likely).into_any_element());
        }
        if self.rpc_available(cx)
            && id != "local"
            && let Some(provider) = &provider
        {
            let connected = state == Some(CloudProviderConnectionState::Connected);
            let known = connected || state == Some(CloudProviderConnectionState::Expired);
            if !known && !form_open {
                controls.push(settings_button(
                    p,
                    SharedString::from(format!("cloud-boxes-connect-{id}")),
                    "Connect…",
                    None,
                    ButtonVariant::Outline,
                    off,
                    Some(held.unwrap_or("Starting the sign-in…").into()),
                    move |page: &mut Self, _window, cx| page.start_connect(id, cx),
                    cx,
                ));
            }
            if known {
                let mut menu = Vec::new();
                if !connected {
                    let words = if connects_by_key(provider) {
                        "Paste a New Key"
                    } else {
                        "Connect Again"
                    };
                    menu.push(
                        MenuRow::action(words, move |page: &mut Self, cx| {
                            page.start_connect(id, cx)
                        })
                        .off(off),
                    );
                }
                menu.push(
                    MenuRow::action("Disconnect", move |page: &mut Self, cx| {
                        page.disconnect_provider(id, cx)
                    })
                    .off(off)
                    .group(),
                );
                controls.push(settings_more_menu(
                    self,
                    p,
                    MoreMenu {
                        page: "cloud-boxes",
                        key: id,
                        tooltip: "More".into(),
                        size: 32.0,
                    },
                    menu,
                    cx,
                ));
            }
        }
        let row = format!("cloud-provider-{id}");
        let (icon, title, info) = match homepage(id) {
            Some(url) => {
                let lines = self.about_lines(id);
                (
                    ICON_CLOUD,
                    homepage_link(p, id, label, url, cx),
                    self.service_info(p, id, label, lines, window, cx),
                )
            }
            None => {
                let reason = (provider.as_ref())
                    .and_then(|provider| provider.unavailable_reason.as_deref())
                    .unwrap_or_default();
                let tooltip = format!("{LOCAL_TOOLTIP} {reason}").trim_end().to_string();
                (
                    ICON_BOX,
                    plain_title(label),
                    Some(row_info(p, &row, tooltip)),
                )
            }
        };
        Row {
            id: &row,
            icon: RowIcon::Plain(icon),
            title,
            info,
            line,
            controls,
        }
        .render(p)
    }

    /// The first step of connecting: the key form for a service that has nothing else, the email
    /// Boat asks for, or the service's sign-in page in the browser.
    pub(super) fn start_connect(&mut self, id: &'static str, cx: &mut Context<Self>) {
        // A notice's button: the services it goes to say what is missing.
        if self.cloud.held("providers").is_some() {
            return;
        }
        if self.cloud.provider(id).is_some_and(connects_by_key) {
            self.open_connect_form(id, ConnectForm::Key, cx);
        } else if id == "boat" {
            self.open_connect_form(id, ConnectForm::Email, cx);
        } else {
            self.connect_provider(id, json!({ "method": "browser" }), cx);
        }
    }

    pub(super) fn open_connect_form(
        &mut self,
        id: &str,
        form: ConnectForm,
        cx: &mut Context<Self>,
    ) {
        self.cloud.connect = Some((id.to_string(), form));
        self.cloud.connect_error = None;
        cx.notify();
    }

    pub(super) fn close_connect_form(&mut self, cx: &mut Context<Self>) {
        self.cloud.connect = None;
        self.cloud.connect_error = None;
        self.cloud.key_input = None;
        self.cloud.email_input = None;
        cx.notify();
    }

    /// `connect` with `extra` (`method`, `key` or `email`); a waiting browser sign-in keeps the
    /// form open with its code, and the page polls `connectStatus`.
    pub(super) fn connect_provider(
        &mut self,
        id: &'static str,
        extra: Value,
        cx: &mut Context<Self>,
    ) {
        let mut params = json!({ "provider": id });
        if let (Some(params), Value::Object(extra)) = (params.as_object_mut(), extra) {
            params.extend(extra);
        }
        self.cloud.busy.insert(id.to_string());
        self.cloud.connect_error = None;
        cx.notify();
        self.cloud_rpc(
            "connect",
            params,
            CONNECT_TIMEOUT,
            move |page, result, cx| {
                page.cloud.busy.remove(id);
                page.apply_connect_result(id, result, cx);
            },
            cx,
        );
    }

    fn apply_connect_result(
        &mut self,
        id: &'static str,
        result: Result<Value, String>,
        cx: &mut Context<Self>,
    ) {
        let answer = result.and_then(|value| {
            serde_json::from_value::<ConnectResult>(value).map_err(|error| {
                ghostex_i18n::tr_args(
                    "Unexpected answer: {error}",
                    &[("error", &error.to_string())],
                )
            })
        });
        match answer {
            Ok(answer) if answer.state == CloudProviderConnectionState::Connected => {
                self.close_connect_form(cx);
                self.air_picking = false;
                self.cloud.regroup = true;
                self.toast(
                    "success",
                    &ghostex_i18n::tr_args("{service} connected", &[("service", &label_of(id))]),
                    "",
                    cx,
                );
                self.read_after_change("providers", cx);
                self.load_cloud_spend(true, cx);
            }
            Ok(answer) if answer.state == CloudProviderConnectionState::Connecting => {
                if let Some(connect_id) = answer.connect_id {
                    self.cloud.connect = Some((
                        id.to_string(),
                        ConnectForm::Waiting {
                            connect_id,
                            auth_url: answer.auth_url,
                            user_code: answer.user_code,
                        },
                    ));
                }
            }
            Ok(answer) => {
                self.cloud.connect_error = Some(
                    answer
                        .error
                        .unwrap_or_else(|| "The sign-in didn't finish.".to_string()),
                );
                if matches!(
                    &self.cloud.connect,
                    Some((open, ConnectForm::Waiting { .. })) if open == id
                ) {
                    self.cloud.connect = Some((id.to_string(), ConnectForm::Key));
                }
            }
            Err(error) => {
                if self.cloud.connect.is_none() {
                    let title = ghostex_i18n::tr_args(
                        "Couldn't connect {service}",
                        &[("service", label_of(id))],
                    );
                    self.fail(id, &title, &error, cx);
                } else {
                    self.cloud.connect_error = Some(error);
                }
            }
        }
    }

    /// One `connectStatus` read for a waiting browser sign-in (the page's poll calls it).
    pub(super) fn poll_connect(&mut self, cx: &mut Context<Self>) {
        let Some((id, ConnectForm::Waiting { connect_id, .. })) = self.cloud.connect.clone() else {
            return;
        };
        let Some(id) = LISTED
            .iter()
            .map(|(known, _)| *known)
            .find(|known| *known == id)
        else {
            return;
        };
        if !self.cloud.loading.insert("connectStatus") {
            return;
        }
        self.cloud_rpc(
            "connectStatus",
            json!({ "provider": id, "connectId": connect_id }),
            CONNECT_TIMEOUT,
            move |page, result, cx| {
                page.cloud.loading.remove("connectStatus");
                // The user may have cancelled while the read was out.
                if matches!(&page.cloud.connect, Some((open, ConnectForm::Waiting { .. })) if open == id)
                {
                    page.apply_connect_result(id, result, cx);
                }
            },
            cx,
        );
    }

    fn disconnect_provider(&mut self, id: &'static str, cx: &mut Context<Self>) {
        self.cloud.busy.insert(id.to_string());
        self.cloud.failed = None;
        cx.notify();
        self.cloud_rpc(
            "disconnect",
            json!({ "provider": id }),
            CONNECT_TIMEOUT,
            move |page, result, cx| {
                page.cloud.busy.remove(id);
                match result.and_then(|value| {
                    serde_json::from_value::<ProvidersResult>(value).map_err(|error| {
                        ghostex_i18n::tr_args(
                            "Unexpected answer: {error}",
                            &[("error", &error.to_string())],
                        )
                    })
                }) {
                    Ok(answer) => {
                        page.cloud.providers = Some(answer.providers);
                        page.cloud.overtake("providers");
                        page.cloud.regroup = true;
                    }
                    Err(error) => {
                        let title = ghostex_i18n::tr_args(
                            "Couldn't disconnect {service}",
                            &[("service", label_of(id))],
                        );
                        page.fail(id, &title, &error, cx);
                    }
                }
            },
            cx,
        );
    }

    /// The form under a provider row: Paste Key, Boat's email, or the waiting browser sign-in.
    pub(super) fn connect_form(
        &mut self,
        p: &SettingsPalette,
        id: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (open, form) = self.cloud.connect.clone()?;
        if open != id {
            return None;
        }
        let busy = self.cloud.busy.contains(id);
        let cancel = settings_button(
            p,
            SharedString::from(format!("cloud-boxes-connect-cancel-{id}")),
            "Cancel",
            None,
            ButtonVariant::Ghost,
            false,
            None,
            |page: &mut Self, _window, cx| page.close_connect_form(cx),
            cx,
        );
        let mut body = v_flex().w_full().gap(px(10.0));
        let mut buttons: Vec<AnyElement> = vec![cancel];
        let muted = |text: String| {
            div()
                .min_w_0()
                .whitespace_normal()
                .text_size(px(13.0))
                .line_height(px(18.0))
                .text_color(gpui::Hsla::from(p.muted))
                .child(crate::app::window::native_modal_kit::tr_text(text))
        };
        match form {
            ConnectForm::Key => {
                let input = self
                    .cloud
                    .key_input
                    .get_or_insert_with(|| {
                        cx.new(|cx| {
                            InputState::new(window, cx).masked(true).placeholder(
                                crate::app::window::native_modal_kit::tr_text(if id == "agent37" {
                                    "sk_live_…"
                                } else if id == "boat" {
                                    "boat_…"
                                } else {
                                    "ibk_…"
                                }),
                            )
                        })
                    })
                    .clone();
                body = body
                    .child(muted(ghostex_i18n::tr_args(
                        "Paste an API key from your {service} account settings.",
                        &[("service", &label_of(id))],
                    )))
                    .child(settings_text_input(p, &input, None, true, window, cx));
                buttons.push(settings_button(
                    p,
                    SharedString::from(format!("cloud-boxes-save-key-{id}")),
                    "Save Key",
                    Some(ICON_KEY),
                    ButtonVariant::Outline,
                    busy,
                    Some("Checking the key…".into()),
                    move |page: &mut Self, _window, cx| {
                        let key = page
                            .cloud
                            .key_input
                            .as_ref()
                            .map(|input| input.read(cx).value().trim().to_string())
                            .unwrap_or_default();
                        if key.is_empty() {
                            page.cloud.connect_error = Some("Paste a key first.".to_string());
                            cx.notify();
                            return;
                        }
                        page.connect_provider(id, json!({ "method": "key", "key": key }), cx);
                    },
                    cx,
                ));
            }
            ConnectForm::Email => {
                let input = self
                    .cloud
                    .email_input
                    .get_or_insert_with(|| {
                        cx.new(|cx| InputState::new(window, cx).placeholder("you@example.com"))
                    })
                    .clone();
                body = body
                    .child(muted(
                        "Your Boat account's email. Boat's page opens next and asks for a code Ghostex shows here."
                            .to_string(),
                    ))
                    .child(settings_text_input(p, &input, None, false, window, cx));
                buttons.push(settings_button(
                    p,
                    "cloud-boxes-boat-paste-key",
                    "Paste a Key Instead",
                    None,
                    ButtonVariant::Ghost,
                    false,
                    None,
                    |page: &mut Self, _window, cx| {
                        page.open_connect_form("boat", ConnectForm::Key, cx)
                    },
                    cx,
                ));
                buttons.push(settings_button(
                    p,
                    "cloud-boxes-boat-continue",
                    "Continue",
                    Some(ICON_EXTERNAL),
                    ButtonVariant::Outline,
                    busy,
                    Some("Starting the sign-in…".into()),
                    move |page: &mut Self, _window, cx| {
                        let email = page
                            .cloud
                            .email_input
                            .as_ref()
                            .map(|input| input.read(cx).value().trim().to_string())
                            .unwrap_or_default();
                        if !email.contains('@') {
                            page.cloud.connect_error =
                                Some("Type the email of your Boat account.".to_string());
                            cx.notify();
                            return;
                        }
                        page.connect_provider(
                            id,
                            json!({ "method": "browser", "email": email }),
                            cx,
                        );
                    },
                    cx,
                ));
            }
            ConnectForm::Waiting {
                auth_url,
                user_code,
                ..
            } => {
                body = body.child(muted(match &user_code {
                    Some(_) => ghostex_i18n::tr_args("Type this code on {service}'s page in your browser. This page updates by itself.", &[("service", &label_of(id))]),
                    None => "Finish signing in in your browser. This page updates by itself."
                        .to_string(),
                }));
                if let Some(code) = user_code {
                    body = body.child(
                        div()
                            .text_size(px(22.0))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(gpui::Hsla::from(p.foreground))
                            // A sign-in code in Broadcast mode is dots (CDXC:ScreenshotMode
                            // 2026-12-16 in app/screenshot_mode.rs).
                            .child(if crate::app::screenshot_mode::screenshot_mode_on() {
                                "••••••".to_string()
                            } else {
                                code
                            }),
                    );
                }
                if self.cloud.provider(id).is_some_and(|provider| {
                    provider.connect_methods.contains(&CloudConnectMethod::Key)
                }) {
                    buttons.push(settings_button(
                        p,
                        SharedString::from(format!("cloud-boxes-key-instead-{id}")),
                        "Paste a Key Instead",
                        None,
                        ButtonVariant::Ghost,
                        false,
                        None,
                        move |page: &mut Self, _window, cx| {
                            page.open_connect_form(id, ConnectForm::Key, cx)
                        },
                        cx,
                    ));
                }
                if let Some(url) = auth_url {
                    buttons.push(settings_button(
                        p,
                        SharedString::from(format!("cloud-boxes-open-sign-in-{id}")),
                        "Open the Page Again",
                        Some(ICON_EXTERNAL),
                        ButtonVariant::Outline,
                        false,
                        None,
                        move |page: &mut Self, _window, cx| page.open_url(&url, cx),
                        cx,
                    ));
                }
            }
        }
        let error = self.cloud.connect_error.clone();
        Some(
            div()
                .w_full()
                .px(px(20.0))
                .py(px(14.0))
                .child(
                    body.child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .gap(px(12.0))
                            .child(
                                div()
                                    .min_w_0()
                                    .whitespace_normal()
                                    .text_size(px(13.0))
                                    .text_color(gpui::Hsla::from(p.destructive))
                                    .children(error),
                            )
                            .child(
                                h_flex()
                                    .flex_shrink_0()
                                    .items_center()
                                    .gap(px(8.0))
                                    .children(buttons),
                            ),
                    ),
                )
                .into_any_element(),
        )
    }
}

fn label_of(id: &str) -> &'static str {
    match id {
        "instabox" => "Instabox",
        "boat" => "Boat",
        "agent37" => "Agent 37",
        _ => "Local (Docker)",
    }
}
