//! The pages behind Settings › Accounts' More rows (What Ghostex reads, Claude Swap and Codex Swap,
//! Hubs, More rules) and Install & sign in on Add account's second step. Accounts itself and the
//! focused pane are in overview.rs (CDXC:Settings 2026-12-28 there).
use super::super::super::super::native_modal_kit::*;
use super::super::super::fields::{
    ITEM_GROUP, InfoIcon, ROW_PADDING_X, SizedButtonSize, SizedButtonVariant, explained,
    settings_section, settings_sized_button, tooltip_text, waiting_bar,
};
use super::super::super::model::SettingsTabId;
use super::super::super::palette::SettingsPalette;
use super::data::{AccountsState, helper_label, provider_label};
use super::{AccountsTab, Pane};
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use gpui_component::{h_flex, v_flex};
use serde_json::json;

impl AccountsTab {
    /// What Ghostex reads is independent of the selected computer’s account list.
    pub(crate) fn render_privacy_view(
        &mut self,
        p: &SettingsPalette,
        cx: &mut Context<Self>,
    ) -> Vec<(String, AnyElement)> {
        let mut sections = Vec::new();
        if let Some(section) = self.render_agent_reads_section(p, cx) {
            sections.push((super::agent_reads::SECTION.to_string(), section));
        }
        sections.push((
            "accounts-privacy-note".to_string(),
            div()
                .group(ITEM_GROUP)
                .w_full()
                .rounded(px(MODAL_RADIUS_CONTROL))
                .border_1()
                .border_color(hsla(p.hairline))
                .bg(hsla(p.raised))
                .px(px(ROW_PADDING_X))
                .py(px(14.0))
                .text_size(px(14.0))
                .text_color(hsla(p.foreground))
                .child(explained(
                    p,
                    "accounts-privacy-note",
                    "Each computer keeps its logins",
                    "Settings sync can carry names, numbers and preferences. A new computer still needs a sign-in.",
                ))
                .into_any_element(),
        ));
        sections.push((
            "accounts-broadcast-mode".to_string(),
            self.render_broadcast_mode_line(p, cx),
        ));
        sections
    }

    /// Claude Swap and Codex Swap with their state and actions, and where the other
    /// sign-ins live.
    pub(crate) fn render_tools_view(
        &mut self,
        p: &SettingsPalette,
        cx: &mut Context<Self>,
    ) -> Vec<(String, AnyElement)> {
        let mut sections = Vec::new();
        let place = self.helper_place(cx);
        for provider in super::data::PROVIDERS {
            let tool = self.helper_tool(provider, cx);
            let reading = !self.helpers_were_read();
            let unread = reading && self.never_read(cx);
            let name = helper_label(provider);
            let mut rows: Vec<AnyElement> = Vec::new();
            match tool {
                None => rows.push(super::super::super::fields::settings_list_item(
                    p,
                    None,
                    None,
                    ghostex_i18n::tr("Not read yet"),
                    None,
                    None,
                )),
                Some(tool) if tool.offers_install() || !tool.installed() => {
                    let install = self.render_helper_install_button(p, provider, "tools", cx);
                    rows.push(super::super::super::fields::settings_list_item(
                        p,
                        None,
                        None,
                        explained(
                            p,
                            format!("tools-{provider}-setup"),
                            "Setup needed",
                            ghostex_i18n::tr_args(
                                "Ghostex needs {helper} on {computer} to save and switch {agent} accounts. Your logins stay there.",
                                &[
                                    ("helper", name),
                                    ("computer", &place),
                                    ("agent", provider_label(provider)),
                                ],
                            ),
                        ),
                        None,
                        install,
                    ));
                }
                Some(tool) => {
                    let running = tool.running_action();
                    let idle = running.is_none() && !self.helpers.checking && !reading;
                    let state = match (&running, tool.update_available()) {
                        _ if reading => ghostex_i18n::tr("Checking…").to_string(),
                        (Some(action), _) => super::data::running_words(action, name),
                        (None, Some(true)) => {
                            let latest = tool.latest_version().unwrap_or_default();
                            ghostex_i18n::tr_args("{version} is available", &[("version", &latest)])
                        }
                        (None, Some(false)) => ghostex_i18n::tr("Up to date").to_string(),
                        (None, None) => ghostex_i18n::tr("Installed").to_string(),
                    };
                    let version = tool
                        .version()
                        .map(|version| {
                            ghostex_i18n::tr_args("Version {version}", &[("version", &version)])
                        })
                        .unwrap_or_else(|| ghostex_i18n::tr("Installed").to_string());
                    let update = if tool.update_available() == Some(true) {
                        settings_sized_button(
                            p,
                            SharedString::from(format!("tools-{provider}-update")),
                            "Update",
                            None,
                            None,
                            SizedButtonVariant::Primary,
                            SizedButtonSize::Sm,
                            !(idle && tool.can("update")),
                            None,
                            move |page: &mut Self, _window, cx| {
                                page.run_helper_action(provider.to_string(), "update", cx)
                            },
                            cx,
                        )
                    } else {
                        settings_sized_button(
                            p,
                            SharedString::from(format!("tools-{provider}-check")),
                            "Check for updates",
                            None,
                            None,
                            SizedButtonVariant::Outline,
                            SizedButtonSize::Sm,
                            !idle,
                            None,
                            move |page: &mut Self, _window, cx| {
                                page.check_helper_updates(provider.to_string(), cx)
                            },
                            cx,
                        )
                    };
                    rows.push(super::super::super::fields::settings_list_item(
                        p,
                        None,
                        None,
                        match unread {
                            true => waiting_bar(p, 104.0, 18.9),
                            false => div().child(version),
                        },
                        Some(match unread {
                            true => waiting_bar(p, 72.0, 18.2).into_any_element(),
                            false => div().child(state).into_any_element(),
                        }),
                        Some(update),
                    ));
                    let reinstall = settings_sized_button(
                        p,
                        SharedString::from(format!("tools-{provider}-reinstall")),
                        "Reinstall",
                        None,
                        None,
                        SizedButtonVariant::Outline,
                        SizedButtonSize::Sm,
                        !(idle && tool.can("reinstall")),
                        None,
                        move |page: &mut Self, _window, cx| {
                            page.run_helper_action(provider.to_string(), "reinstall", cx)
                        },
                        cx,
                    );
                    let uninstall = settings_sized_button(
                        p,
                        SharedString::from(format!("tools-{provider}-uninstall")),
                        "Uninstall…",
                        None,
                        None,
                        SizedButtonVariant::Destructive,
                        SizedButtonSize::Sm,
                        !(idle && tool.can("uninstall")),
                        None,
                        move |page: &mut Self, _window, cx| {
                            page.helpers.confirm_uninstall = Some(provider.to_string());
                            cx.notify();
                        },
                        cx,
                    );
                    rows.push(super::super::super::fields::settings_list_item(
                        p,
                        None,
                        None,
                        explained(
                            p,
                            format!("tools-{provider}-maintenance"),
                            "Maintenance",
                            "Uninstalling keeps saved logins and shared chat history.",
                        ),
                        None,
                        Some(
                            h_flex()
                                .gap(px(6.0))
                                .child(reinstall)
                                .child(uninstall)
                                .into_any_element(),
                        ),
                    ));
                }
            }
            rows.extend(self.render_helper_footer(p, provider, cx));
            if let Some(section) = settings_section(
                p,
                name,
                Some(
                    ghostex_i18n::tr_args(
                        "Saves and switches {agent} accounts on {place}.",
                        &[
                            ("agent", &provider_label(provider)),
                            ("place", &place.to_string()),
                        ],
                    )
                    .into(),
                ),
                None,
                rows,
            ) {
                sections.push((
                    format!("accounts-tools-{provider}"),
                    section.into_any_element(),
                ));
            }
        }
        let pages: Vec<SettingsTabId> = super::super::super::rail::rail_pages(self.store.read(cx))
            .into_iter()
            .map(|page| page.tab)
            .collect();
        let others: Vec<AnyElement> = [
            (SettingsTabId::Connectors, "Services and developer tools"),
            (
                SettingsTabId::CloudBoxes,
                "Provider and agent logins on cloud boxes",
            ),
            (
                SettingsTabId::Workspaces,
                "Linear, Jira and browser sign-ins",
            ),
            (SettingsTabId::Dictation, "Dictation and ChatGPT voice"),
            (SettingsTabId::GrokWeb, "Saved Grok website logins"),
        ]
        .into_iter()
        .filter(|(tab, _)| pages.contains(tab))
        .map(|(tab, label)| {
            let store = self.store.clone();
            super::super::super::fields::settings_list_item(
                p,
                None,
                None,
                label,
                Some(
                    div()
                        .child(ghostex_i18n::tr_args(
                            "Settings › {title}",
                            &[("title", &tab.title())],
                        ))
                        .into_any_element(),
                ),
                Some(settings_sized_button(
                    p,
                    SharedString::from(format!("tools-open-{}", tab.id())),
                    "Open",
                    None,
                    Some("modals/settings/chevron-right.svg"),
                    SizedButtonVariant::Ghost,
                    SizedButtonSize::Sm,
                    false,
                    None,
                    move |_page: &mut Self, _window, cx| {
                        store.update(cx, |store, cx| store.set_active_tab(tab, cx))
                    },
                    cx,
                )),
            )
        })
        .collect();
        if let Some(section) = settings_section(p, "Other sign-ins", None, None, others) {
            sections.push((
                "accounts-tools-other".to_string(),
                section.into_any_element(),
            ));
        }
        sections
    }

    /// Hubs: the CLIProxyAPI card and, while it is on, the hubs with their accounts.
    pub(crate) fn render_hubs_view(
        &mut self,
        p: &SettingsPalette,
        data: Option<&AccountsState>,
        cx: &mut Context<Self>,
    ) -> Vec<(String, AnyElement)> {
        let mut sections = vec![
            (
                "accounts-hubs-intro".to_string(),
                super::hubs_intro::render_hubs_intro(p),
            ),
            (
                "accounts-cliproxy".to_string(),
                self.render_cliproxy_card(p, cx),
            ),
        ];
        let list = match data {
            Some(data) => {
                let hide = self.hide_emails(cx);
                let pane = self.pane.clone().unwrap_or(Pane::AddWizard);
                self.render_hub_list(p, data, &pane, hide, cx)
            }
            None => match self.last_rows(super::to_come::HUBS, 0, cx) {
                0 => Vec::new(),
                rows => super::hubs::hub_list_to_come(p, rows),
            },
        };
        if !list.is_empty() {
            sections.push((
                "accounts-hub-list".to_string(),
                v_flex()
                    .id("accounts-hub-list")
                    .w_full()
                    .p(px(6.0))
                    .rounded(px(MODAL_RADIUS_SECTION))
                    .border_1()
                    .border_color(hsla(p.hairline))
                    .bg(hsla(p.raised))
                    .children(list)
                    .into_any_element(),
            ));
        }
        sections
    }

    /// Rules: one agent's rules for new chats and limits, with the agent picked above them.
    pub(crate) fn render_rules_view(
        &mut self,
        p: &SettingsPalette,
        data: &AccountsState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<(String, AnyElement)> {
        let providers = self.sign_in_providers(cx);
        if providers.is_empty() {
            return Vec::new();
        }
        if !providers.contains(&self.rules_provider) {
            self.rules_provider = providers[0];
        }
        let provider = self.rules_provider;
        let items: Vec<ModalSegmentedItem> = providers
            .iter()
            .map(|provider| ModalSegmentedItem {
                icon: None,
                label: provider_label(provider),
            })
            .collect();
        let selected = providers.iter().position(|p| *p == provider).unwrap_or(0);
        let picker = modal_segmented_control(
            &p.modal,
            "accounts-rules-agent",
            &items,
            selected,
            move |page: &mut Self, index, _window, cx| {
                if let Some(next) = providers.get(index) {
                    page.rules_provider = next;
                    cx.notify();
                }
            },
            cx,
        );
        let pane = self.render_rules_pane(p, provider, data, window, cx);
        let label = provider_label(provider);
        vec![(
            format!("accounts-{provider}-rules"),
            v_flex()
                .w_full()
                .gap(px(12.0))
                .child(
                    h_flex()
                        .gap(px(8.0))
                        .px(px(2.0))
                        .child(div().max_w(px(260.0)).child(picker))
                        .child(
                            InfoIcon::new(
                                p,
                                "accounts-rules-about",
                                ghostex_i18n::tr_args("For every {label} account. Chats already open keep their accounts.", &[("label", &label)]),
                            )
                            .label(label),
                        ),
                )
                .child(pane)
                .into_any_element(),
        )]
    }

    /// Add account's second step for an agent whose Claude Swap or Codex Swap is missing: one
    /// Install & sign in that installs it and then opens the browser by itself (Q3 "Install and
    /// open"). What the step says, and its buttons.
    pub(crate) fn install_and_sign_in_parts(
        &mut self,
        p: &SettingsPalette,
        provider: &'static str,
        cx: &mut Context<Self>,
    ) -> (Vec<AnyElement>, Vec<AnyElement>) {
        let name = helper_label(provider);
        let label = provider_label(provider);
        let place = self.helper_place(cx);
        let tool = self
            .helpers
            .tools
            .iter()
            .find(|tool| tool.provider() == provider)
            .cloned();
        let installing = tool
            .as_ref()
            .and_then(|tool| tool.running_action())
            .is_some_and(|action| action == "install");
        let waiting = self.install_then_sign_in.contains(provider);
        let failed = tool.as_ref().and_then(|tool| tool.failed_install());
        let unavailable = tool.as_ref().and_then(|tool| tool.unavailable_reason());
        let mut body: Vec<AnyElement> = Vec::new();
        if installing {
            body.push(super::sign_in_code_box::waiting_line(
                p,
                format!("accounts-{provider}-installing"),
                ghostex_i18n::tr_args("Installing {name}…", &[("name", &name)]),
                if waiting {
                    "Your browser opens when it's ready.".to_string()
                } else {
                    ghostex_i18n::tr_args(
                        "Then sign in to add a {label} account.",
                        &[("label", &label)],
                    )
                },
            ));
        } else if let Some((reason, _)) = &failed {
            body.push(
                div()
                    .text_size(px(12.5))
                    .line_height(px(17.0))
                    .text_color(hsla(p.destructive))
                    .child(ghostex_i18n::tr_args(
                        "{name} didn't install. {reason}",
                        &[("name", &name), ("reason", &reason)],
                    ))
                    .into_any_element(),
            );
        } else {
            body.push(
                div()
                    .text_size(px(12.5))
                    .line_height(px(18.0))
                    .text_color(hsla(p.muted))
                    .child(ghostex_i18n::tr_args(
                        "Ghostex needs {name} on {place} to save and switch {label} accounts.",
                        &[
                            ("name", &name),
                            ("place", &place.to_string()),
                            ("label", &label),
                        ],
                    ))
                    .into_any_element(),
            );
        }
        if !installing {
            body.push(
                v_flex()
                    .w_full()
                    .p(px(12.0))
                    .gap(px(2.0))
                    .rounded(px(MODAL_RADIUS_CONTROL))
                    .border_1()
                    .border_color(hsla(p.hairline))
                    .bg(hsla(p.foreground_alpha(0.025)))
                    .child(
                        div()
                            .text_size(px(13.0))
                            .text_color(hsla(p.foreground))
                            .child(ghostex_i18n::tr("Your browser opens next")),
                    )
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(hsla(p.muted))
                            .child(ghostex_i18n::tr_args("You choose the account there. {label} accounts share their chat history.", &[("label", &label)])),
                    )
                    .into_any_element(),
            );
        }
        let mut buttons: Vec<AnyElement> = Vec::new();
        if !installing {
            let tooltip: Option<SharedString> = unavailable
                .clone()
                .or_else(|| tool.as_ref().and_then(|tool| tool.install_plan()))
                .map(SharedString::from);
            let button = settings_sized_button(
                p,
                SharedString::from(format!("accounts-{provider}-install-and-sign-in")),
                if failed.is_some() {
                    "Try again"
                } else {
                    "Install & sign in"
                },
                Some("modals/settings/download.svg"),
                None,
                SizedButtonVariant::Primary,
                SizedButtonSize::Sm,
                unavailable.is_some() || tool.is_none(),
                unavailable.clone().map(SharedString::from),
                move |page: &mut Self, _window, cx| {
                    page.install_then_sign_in.insert(provider);
                    page.run_helper_action(provider.to_string(), "install", cx);
                    cx.notify();
                },
                cx,
            );
            buttons.push(match tooltip {
                Some(tip) => div()
                    .id(SharedString::from(format!(
                        "accounts-{provider}-install-tip"
                    )))
                    .tooltip(tooltip_text(tip))
                    .child(button)
                    .into_any_element(),
                None => button,
            });
        }
        buttons.push(settings_sized_button(
            p,
            SharedString::from(format!("accounts-{provider}-install-cancel")),
            "Cancel",
            None,
            None,
            SizedButtonVariant::Outline,
            SizedButtonSize::Sm,
            false,
            None,
            |page: &mut Self, _window, cx| page.leave_focused(cx),
            cx,
        ));
        // Cancel stands left of the primary button, as in the wizard's other steps.
        buttons.reverse();
        // The install's own trouble (curl and certificates for Codex Swap's installer, Copy
        // details) stays in the setup row this page already has.
        if failed.is_some() || tool.as_ref().is_some_and(|tool| tool.needs_system_tools()) {
            if let Some(tool) = tool.clone() {
                body.push(self.render_helper_setup_row(p, provider, &tool, 0, cx));
            }
        }
        (body, buttons)
    }

    /// After Install & sign in's install ends: the account list is read again (it carries the
    /// helper's state), and a successful install opens the browser for the add the user asked for.
    pub(crate) fn continue_after_install(
        &mut self,
        provider: &'static str,
        installed: bool,
        cx: &mut Context<Self>,
    ) {
        if !self.install_then_sign_in.remove(provider) || !installed {
            cx.notify();
            return;
        }
        let this = cx.weak_entity();
        self.account_request(
            json!({ "operation": "list", "refresh": true }),
            Some(Box::new(move |ok, cx| {
                if !ok {
                    return;
                }
                let _ = this.update(cx, |page, cx| {
                    if page.sign_ins_denied(cx) || page.pane != Some(Pane::Add(provider)) {
                        return;
                    }
                    if let Some(data) = page.client.read(cx).data.clone() {
                        page.pick_provider(provider, &data, cx);
                    }
                });
            })),
            cx,
        );
    }
}
