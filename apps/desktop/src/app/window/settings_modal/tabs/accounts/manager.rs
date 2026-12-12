//! `AccountSetup` (accounts/manager.tsx (deleted 2026-10-01)): Add account's agent picker and a
//! Claude or Codex add, each shown in the page's focused pane (overview.rs). The List and detail
//! layout of CDXC:Settings 2026-10-14 is superseded by CDXC:Settings 2026-12-12 in overview.rs.
use super::super::super::super::native_modal_kit::*;
use super::super::super::palette::SettingsPalette;
use super::data::{Account, AccountsState, helper_label, provider_label};
use super::editor::DETAIL_INSET;
use super::widgets::{account_logo, account_text};
use super::{AccountsTab, Pane};
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, Styled as _, Window, div, px,
};
use gpui_component::{h_flex, v_flex};

/// `AccountSetup`'s own state: the existing login it adds.
#[derive(Clone, Debug, Default)]
pub(crate) struct SetupDraft {
    pub(crate) selected: String,
}

impl AccountsTab {
    /// `AccountSetup`: Add a <provider> account. Installs the helper first when it is missing,
    /// offers logins the helper already saved, and otherwise signs in to a new one.
    pub(super) fn render_add_pane(
        &mut self,
        p: &SettingsPalette,
        provider: &'static str,
        data: &AccountsState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let label = provider_label(provider);
        let helper = data.helper(provider);
        let registered = data.registered(provider);
        let installed = helper
            .as_ref()
            .is_some_and(|helper| helper["installed"].as_bool() == Some(true));
        let mut body: Vec<AnyElement> = Vec::new();
        let intro = if registered.is_empty() {
            format!(
                "{label} uses your current CLI login until you add an account. Adding one shows its usage and reset times in Ghostex and lets sessions switch accounts at a limit."
            )
        } else {
            format!(
                "Sign in with the {label} account you want to add. Ghostex opens your browser and saves the account when you finish."
            )
        };
        body.push(muted(p, intro));
        if let (false, Some(missing)) = (installed, self.helper_missing_sentence(provider, cx)) {
            // The setup row at the top owns Install (CDXC:AgentProviders 2026-11-17 in helper_tools.rs).
            body.push(muted(p, missing));
        } else if !installed && helper.is_some() && self.helper_offers_install(provider) {
            body.push(muted(
                p,
                format!(
                    "Ghostex needs {} to keep several {label} logins. It installs it on this computer, then continues here.",
                    helper_label(provider)
                ),
            ));
            if let Some(button) = self.render_helper_install_button(p, provider, "setup", cx) {
                body.push(h_flex().child(button).into_any_element());
            }
        } else if !installed {
            if let Some(helper) = helper {
                body.push(muted(
                    p,
                    format!(
                        "Install {} on this computer, then refresh accounts.",
                        helper_label(provider)
                    ),
                ));
                let command = helper["installCommand"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string();
                body.push(self.copy_command_block(
                    p,
                    format!("setup-{provider}-install"),
                    &command,
                    cx,
                ));
                if let Some(button) = self.install_run_in_terminal_button(
                    p,
                    format!("setup-{provider}-install-run"),
                    &helper,
                    cx,
                ) {
                    body.push(h_flex().child(button).into_any_element());
                }
            }
        } else if provider == "codex"
            && helper
                .as_ref()
                .is_some_and(|helper| helper["codexSwapNeedsUpdate"] == true)
        {
            body.push(muted(
                p,
                "Codex Swap needs an update to add an account without its email. Update it, then sign in.".into(),
            ));
            body.push(
                h_flex()
                    .child(super::super::super::fields::settings_sized_button(
                        p,
                        "accounts-codex-swap-update",
                        "Update Codex Swap",
                        Some("modals/settings/download.svg"),
                        None,
                        super::super::super::fields::SizedButtonVariant::Primary,
                        super::super::super::fields::SizedButtonSize::Sm,
                        self.helpers.tools.iter().any(|tool| {
                            tool.provider() == "codex" && tool.running_action().is_some()
                        }),
                        Some("Codex Swap is being updated.".into()),
                        |page: &mut Self, _window, cx| {
                            page.run_helper_action("codex".to_string(), "update", cx)
                        },
                        cx,
                    ))
                    .into_any_element(),
            );
        } else {
            let flow = self.render_connect_flow(
                p,
                format!("setup:{provider}:new"),
                provider,
                None,
                None,
                false,
                false,
                window,
                cx,
            );
            return super::overview::focused_stage(
                p,
                "accounts-browser",
                account_logo(p, provider, 26.0),
                format!("Sign in to {label}"),
                None,
                vec![flow],
                vec![],
            );
        }
        v_flex()
            .id(SharedString::from(format!("accounts-{provider}-add-pane")))
            .w_full()
            .p(px(DETAIL_INSET))
            .gap(px(12.0))
            .child(
                h_flex()
                    .gap(px(10.0))
                    .items_center()
                    .child(account_logo(p, provider, 20.0))
                    .child(
                        div()
                            .text_size(px(16.0))
                            .line_height(px(22.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(hsla(p.foreground))
                            .child(format!("Add a {label} account")),
                    ),
            )
            .children(body)
            .into_any_element()
    }

    /// Adds a login the helper already saved, without signing in, and shows it.
    fn register_existing(
        &mut self,
        provider: &'static str,
        selector: String,
        cx: &mut Context<Self>,
    ) {
        let this = cx.weak_entity();
        let (client, store) = (self.client.clone(), self.store.clone());
        let added = selector.clone();
        self.account_request(
            serde_json::json!({ "operation": "register", "provider": provider, "selector": selector, "shareHistory": true }),
            Some(Box::new(move |ok, cx| {
                if ok {
                    super::show_added_account_in_sidebar(
                        &client,
                        &store,
                        |a| a.provider() == provider && a.selector() == added,
                        cx,
                    );
                    let _ = this.update(cx, |page, cx| {
                        page.pane = None;
                        cx.notify();
                    });
                }
            })),
            cx,
        );
    }

    /// The usage-only providers Add account offers. Cursor and Copilot sign in through this
    /// computer's browser profiles and Antigravity reads this computer's agy, so another computer
    /// offers none of them; Antigravity is offered on Linux, macOS and Windows (gxserver's
    /// `antigravity::supported_here`).
    pub(crate) fn offered_usage_providers(&self, cx: &gpui::App) -> Vec<&'static str> {
        if self.shown_machine_name(cx).is_some() {
            return Vec::new();
        }
        super::data::USAGE_PROVIDERS
            .into_iter()
            .filter(|provider| {
                if let Some(data) = &self.client.read(cx).data
                    && let Some(list) = data.raw["usageProvidersOffered"].as_array()
                {
                    return list.iter().any(|key| key == *provider);
                }
                *provider != "antigravity"
                    || cfg!(any(
                        target_os = "linux",
                        target_os = "macos",
                        target_os = "windows"
                    ))
            })
            .collect()
    }

    /// Picking a provider in Add account: Claude and Codex start their sign-in at once (once their
    /// helper is there), Cursor, Antigravity and Copilot theirs.
    pub(crate) fn pick_provider(
        &mut self,
        provider: &'static str,
        data: &AccountsState,
        cx: &mut Context<Self>,
    ) {
        if super::data::USAGE_PROVIDERS.contains(&provider) {
            self.select_pane(Pane::AddUsage(provider), cx);
            self.start_usage_sign_in(provider, None, cx);
            return;
        }
        self.select_pane(Pane::Add(provider), cx);
        let helper = data.helper(provider);
        let ready = helper.as_ref().is_some_and(|helper| {
            helper["installed"] == true && helper["codexSwapNeedsUpdate"] != true
        });
        if ready {
            let key = format!("setup:{provider}:new");
            self.flows.insert(
                key.clone(),
                super::connect::FlowState::new(String::new(), true, None),
            );
            self.start_flow(&key, provider, None, None, cx);
        }
    }

    /// Add account: the agent first (Claude and Codex), the logins Claude Swap or Codex Swap
    /// already keep, then Track usage only and a CLIProxyAPI hub. With nothing saved yet it is the
    /// page's first screen, "Choose your agent".
    ///
    /// CDXC:Settings 2026-11-05 DECISION:
    /// User asked for adding an account to work like the reference flow they chose: one Add account button, then a provider list ("Choose a provider to sign in to."), and the browser opens as soon as one is picked. Logins Claude Swap or Codex Swap already keep are listed under it with an Add button, replacing the Login to add menu of the old Add pane.
    /// Since 2026-12-12 (CDXC:Settings in overview.rs, Q1 "Agent first") the agents come first as large choices and the usage-only meters sit one step further, under Track usage only.
    pub(super) fn render_add_pick(
        &mut self,
        p: &SettingsPalette,
        data: &AccountsState,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let hide = self.hide_emails(cx);
        let place = self.helper_place(cx);
        let sign_in = self.sign_in_providers(cx);
        let usage_providers = self.offered_usage_providers(cx);
        let nothing_saved = sign_in
            .iter()
            .chain(super::data::USAGE_PROVIDERS.iter())
            .all(|provider| data.listed(provider).is_empty());
        let mut body: Vec<AnyElement> = Vec::new();
        let mut agents: Vec<AnyElement> = Vec::new();
        for provider in sign_in.iter().copied() {
            let pick_data = data.clone();
            let note = if data.listed(provider).is_empty() {
                format!("Sign in on {place}")
            } else {
                "Add another account".to_string()
            };
            agents.push(super::overview::destination(
                p,
                SharedString::from(format!("accounts-pick-{provider}")),
                account_logo(p, provider, 24.0),
                provider_label(provider).to_string(),
                Some(note),
                cx.listener(move |page, _: &gpui::ClickEvent, _window, cx| {
                    let key = format!("setup:{provider}:new");
                    if page.flow_running(&key) {
                        page.pane = Some(Pane::Add(provider));
                        cx.notify();
                    } else if pick_data.listed(provider).is_empty() {
                        page.select_pane(Pane::Purpose(provider), cx);
                    } else {
                        page.pick_provider(provider, &pick_data, cx);
                    }
                }),
            ));
        }
        if !agents.is_empty() {
            body.push(
                h_flex()
                    .w_full()
                    .gap(px(10.0))
                    .children(
                        agents
                            .into_iter()
                            .map(|card| div().flex_1().min_w_0().child(card)),
                    )
                    .into_any_element(),
            );
        }
        let saved: Vec<Account> = data
            .accounts()
            .into_iter()
            .filter(|account| {
                sign_in.contains(&account.provider().as_str())
                    && !account.registered()
                    && account.status() == "ready"
            })
            .collect();
        if !saved.is_empty() {
            body.push(muted(p, format!("Already signed in on {place}:")));
            for account in saved {
                let provider: &'static str = if account.provider() == "claude" {
                    "claude"
                } else {
                    "codex"
                };
                let name = account_text(
                    &if account.name().is_empty() {
                        account.email()
                    } else {
                        account.name()
                    },
                    hide,
                );
                let selector = account.selector();
                let add = super::super::super::fields::settings_sized_button(
                    p,
                    SharedString::from(format!("accounts-pick-saved-{}", account.id())),
                    "Add",
                    None,
                    None,
                    super::super::super::fields::SizedButtonVariant::Outline,
                    super::super::super::fields::SizedButtonSize::Sm,
                    self.client.read(cx).busy,
                    None,
                    move |page: &mut Self, _window, cx| {
                        page.register_existing(provider, selector.clone(), cx)
                    },
                    cx,
                );
                body.push(
                    h_flex()
                        .id(SharedString::from(format!(
                            "accounts-pick-saved-row-{}",
                            account.id()
                        )))
                        .w_full()
                        .px(px(12.0))
                        .py(px(8.0))
                        .gap(px(10.0))
                        .items_center()
                        .rounded(px(MODAL_RADIUS_CONTROL))
                        .border_1()
                        .border_color(hsla(p.hairline))
                        .child(account_logo(p, provider, 18.0))
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    div()
                                        .text_size(px(13.0))
                                        .text_color(hsla(p.foreground))
                                        .child(name),
                                )
                                .child(div().text_size(px(11.5)).text_color(hsla(p.muted)).child(
                                    format!(
                                        "{} · kept by {}",
                                        provider_label(provider),
                                        helper_label(provider)
                                    ),
                                )),
                        )
                        .child(add)
                        .into_any_element(),
                );
            }
        }
        if !usage_providers.is_empty() {
            let names: Vec<&str> = usage_providers
                .iter()
                .map(|provider| provider_label(provider))
                .collect();
            let names = match names.split_last() {
                Some((last, rest)) if !rest.is_empty() => format!("{} or {last}", rest.join(", ")),
                Some((last, _)) => last.to_string(),
                None => String::new(),
            };
            body.push(super::overview::destination(
                p,
                SharedString::from("accounts-pick-usage"),
                super::super::super::fields::settings_icon(
                    "modals/settings/chart-bar.svg",
                    20.0,
                    p.muted,
                )
                .into_any_element(),
                "Track usage only".to_string(),
                Some(names),
                cx.listener(|page, _: &gpui::ClickEvent, _window, cx| {
                    page.select_pane(Pane::AddUsagePick, cx)
                }),
            ));
        }
        // A first hub can also be the first connection on this computer.
        if !self.sign_ins_denied(cx) {
            let enabled = data.hubs().is_some();
            body.push(super::overview::destination(
                p,
                SharedString::from("accounts-pick-hub"),
                super::super::super::fields::settings_icon(
                    "modals/settings/server.svg",
                    20.0,
                    p.muted,
                )
                .into_any_element(),
                "CLIProxyAPI hub".to_string(),
                Some(
                    if enabled {
                        "Use a hub you run"
                    } else {
                        "Set up a hub you run"
                    }
                    .to_string(),
                ),
                cx.listener(move |page, _: &gpui::ClickEvent, _window, cx| {
                    if enabled {
                        page.select_pane(Pane::AddHub, cx)
                    } else {
                        page.show_view(super::overview::AccountsView::Hubs, cx)
                    }
                }),
            ));
        }
        let (title, note) = if nothing_saved && !sign_in.is_empty() {
            (
                "Choose your agent",
                "Start a chat or save an account for usage and switching.",
            )
        } else {
            (
                "Add account",
                "Accounts of one agent share their chat history. New ones are used automatically.",
            )
        };
        let mark = super::super::super::fields::settings_icon(
            "modals/settings/users.svg",
            24.0,
            p.foreground,
        )
        .into_any_element();
        let _ = DETAIL_INSET;
        super::overview::focused_stage(
            p,
            "accounts-add-pick",
            mark,
            title.to_string(),
            Some(note.to_string()),
            body,
            Vec::new(),
        )
    }

    /// Run in terminal under a helper's install command, when the shown computer's gxserver offers
    /// it (`helpers[].installRunInTerminal`; an older one sends none): a Main Hub terminal there with
    /// the command typed in (server/src/shown_commands/).
    pub(crate) fn install_run_in_terminal_button(
        &mut self,
        p: &SettingsPalette,
        key: String,
        helper: &serde_json::Value,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let command_id = helper["installRunInTerminal"]
            .as_str()
            .filter(|id| !id.is_empty())?
            .to_string();
        let machine_id = self.client.read(cx).machine().map(str::to_string);
        Some(super::super::super::fields::run_in_terminal_button(
            p,
            SharedString::from(key),
            &self.store,
            command_id,
            machine_id,
            cx,
        ))
    }

    /// `CopyCommand` with its 1.8s check.
    pub(crate) fn copy_command_block(
        &mut self,
        p: &SettingsPalette,
        key: String,
        command: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let copied = self
            .copied
            .as_ref()
            .is_some_and(|(copied, _)| *copied == key);
        let text = command.to_string();
        let copy_key = key.clone();
        super::widgets::copy_command(
            p,
            SharedString::from(key),
            command,
            copied,
            move |page: &mut Self, _window, cx| {
                super::super::super::store::store_copy_to_clipboard(&page.store, text.clone(), cx);
                let key = copy_key.clone();
                let reset = cx.spawn(async move |this, cx| {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(1800))
                        .await;
                    let _ = this.update(cx, |page, cx| {
                        if page
                            .copied
                            .as_ref()
                            .is_some_and(|(copied, _)| *copied == key)
                        {
                            page.copied = None;
                            cx.notify();
                        }
                    });
                });
                page.copied = Some((copy_key.clone(), reset));
                cx.notify();
            },
            cx,
        )
    }
}

fn muted(p: &SettingsPalette, text: String) -> AnyElement {
    div()
        .text_size(px(13.0))
        .line_height(px(19.0))
        .text_color(hsla(p.muted))
        .child(text)
        .into_any_element()
}
