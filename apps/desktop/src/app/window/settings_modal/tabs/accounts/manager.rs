//! `AccountSetup` (accounts/manager.tsx (deleted 2026-10-01)): what Add account's second step says
//! for Claude or Codex (the wizard is add_wizard.rs). The List and detail layout of
//! CDXC:Settings 2026-10-14 is superseded by CDXC:Settings 2026-12-12 in overview.rs.
use super::super::super::super::native_modal_kit::*;
use super::super::super::palette::SettingsPalette;
use super::data::{Account, AccountsState, helper_label, provider_label};
use super::widgets::{account_logo, account_text};
use super::{AccountsTab, Pane};
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    Styled as _, Window, div, px,
};
use gpui_component::{h_flex, v_flex};

/// `AccountSetup`'s own state: the existing login it adds.
#[derive(Clone, Debug, Default)]
pub(crate) struct SetupDraft {
    pub(crate) selected: String,
}

impl AccountsTab {
    /// `AccountSetup`: what Add a <provider> account's second step says. Installs the helper first
    /// when it is missing, offers logins the helper already saved, and otherwise signs in to a new
    /// one.
    pub(super) fn add_step_body(
        &mut self,
        p: &SettingsPalette,
        provider: &'static str,
        data: &AccountsState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let label = provider_label(provider);
        let helper = data.helper(provider);
        let registered = data.registered(provider);
        let installed = helper
            .as_ref()
            .is_some_and(|helper| helper["installed"].as_bool() == Some(true));
        let mut body: Vec<AnyElement> = Vec::new();
        let intro = if provider == "grok" && registered.iter().all(Account::usage_only) {
            ghostex_i18n::tr("Grok Build is signed in to one account on this computer. Sign in with another one here: each chat then runs on the account you pick, and both show their usage.").to_string()
        } else if registered.is_empty() {
            ghostex_i18n::tr_args(
                "{label} uses your current CLI login until you add an account. Adding one shows its usage and reset times in Ghostex and lets sessions switch accounts at a limit.",
                &[("label", &label)],
            )
        } else {
            ghostex_i18n::tr_args(
                "Sign in with the {label} account you want to add. Ghostex opens your browser and saves the account when you finish.",
                &[("label", &label)],
            )
        };
        body.push(muted(p, intro));
        if let (false, Some(missing)) = (installed, self.helper_missing_sentence(provider, cx)) {
            // The setup row at the top owns Install (CDXC:AgentProviders 2026-11-17 in helper_tools.rs).
            body.push(muted(p, missing));
        } else if !installed && helper.is_some() && self.helper_offers_install(provider) {
            body.push(muted(
                p,
                self.here_or_there(
                    &ghostex_i18n::tr_args("Ghostex needs {helper} to keep several {label} logins. It installs it on this computer, then continues here.", &[("helper", &helper_label(provider)), ("label", &label)]),
                    |name| {
                        ghostex_i18n::tr_args("Ghostex needs {helper} to keep several {label} logins. It installs it on {name}, then continues here.", &[("helper", &helper_label(provider)), ("label", &label), ("name", &name)])
                    },
                    cx,
                ),
            ));
            if let Some(button) = self.render_helper_install_button(p, provider, "setup", cx) {
                body.push(h_flex().child(button).into_any_element());
            }
        } else if !installed {
            if let Some(helper) = helper {
                body.push(muted(
                    p,
                    self.here_or_there(
                        &ghostex_i18n::tr_args(
                            "Install {helper} on this computer, then refresh accounts.",
                            &[("helper", &helper_label(provider))],
                        ),
                        |name| {
                            ghostex_i18n::tr_args(
                                "Install {helper} on {name}, then refresh accounts.",
                                &[("helper", &helper_label(provider)), ("name", &name)],
                            )
                        },
                        cx,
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
            body.extend(self.saved_logins(p, provider, data, cx));
            body.push(self.render_connect_flow(
                p,
                format!("setup:{provider}:new"),
                provider,
                None,
                None,
                false,
                false,
                window,
                cx,
            ));
        }
        body
    }

    /// The logins Claude Swap or Codex Swap already keep on the shown computer that are not added
    /// yet, each with Add (no sign-in needed).
    fn saved_logins(
        &mut self,
        p: &SettingsPalette,
        provider: &'static str,
        data: &AccountsState,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let hide = self.hide_emails(cx);
        let saved = unregistered_logins(provider, data);
        if saved.is_empty() {
            return Vec::new();
        }
        let mut rows = vec![muted(
            p,
            ghostex_i18n::tr_args(
                "Already signed in on {computer}:",
                &[("computer", &self.helper_place(cx))],
            ),
        )];
        for account in saved {
            let name = account_text(
                &if account.name().is_empty() {
                    account.email()
                } else {
                    account.shown_name()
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
                self.client.read(cx).off(cx),
                None,
                move |page: &mut Self, _window, cx| {
                    page.register_existing(provider, selector.clone(), cx)
                },
                cx,
            );
            rows.push(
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
                                ghostex_i18n::tr_args(
                                    "{agent} · kept by {helper}",
                                    &[
                                        ("agent", &provider_label(provider)),
                                        ("helper", &helper_label(provider)),
                                    ],
                                ),
                            )),
                    )
                    .child(add)
                    .into_any_element(),
            );
        }
        rows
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

    /// The usage-only providers Add account offers. Antigravity is offered on Linux, macOS and
    /// Windows (gxserver's `antigravity::supported_here`).
    ///
    /// CDXC:AgentProviders 2026-12-29 DECISION:
    /// User, on GitHub #2960 (Antigravity couldn't be added for a connected computer without a screen): "build this for 15.1 please tell him we'll do it see how t3code does it pls". As in T3 Code, the sign-in runs on the picked computer, Google's page opens on this one, and the code that page shows is pasted here. Switch Google account stays on the computer itself (Q230). Another computer offers Antigravity only when it says it can (`usageProvidersOffered`), and none of the others: Cursor and Copilot sign in through this computer's browser, and Grok Build opens its page on the computer it runs on.
    pub(crate) fn offered_usage_providers(&self, cx: &gpui::App) -> Vec<&'static str> {
        if self.shown_machine_name(cx).is_some() {
            let offered = self
                .client
                .read(cx)
                .data
                .as_ref()
                .and_then(|data| data.raw["usageProvidersOffered"].as_array())
                .is_some_and(|list| list.iter().any(|key| key == "antigravity"));
            return offered.then_some("antigravity").into_iter().collect();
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

    /// Continue on Add account's first step: Claude and Codex start their sign-in at once (once
    /// their helper is there, and unless it already keeps logins to add), Grok Build, Copilot,
    /// Antigravity and Cursor their second step (add_wizard.rs).
    ///
    /// CDXC:Settings 2026-11-05 DECISION:
    /// User asked for adding an account to work like the reference flow they chose: one Add account button, then a provider list ("Choose a provider to sign in to."), and the browser opens as soon as one is picked. Logins Claude Swap or Codex Swap already keep are listed under it with an Add button, replacing the Login to add menu of the old Add pane.
    /// Since 2026-12-12 (CDXC:Settings in overview.rs, Q1 "Agent first") the agents come first as large choices. Since 2026-12-14 (CDXC:Settings in add_wizard.rs) the agents are the wizard's logo tiles and Continue opens the browser; the logins Claude Swap or Codex Swap keep are listed on the second step, where the browser waits for a press instead of opening by itself.
    pub(crate) fn pick_provider(
        &mut self,
        provider: &'static str,
        data: &AccountsState,
        cx: &mut Context<Self>,
    ) {
        if super::data::USAGE_PROVIDERS.contains(&provider)
            && !(provider == "grok" && data.adds_grok_account())
        {
            self.select_pane(Pane::AddUsage(provider), cx);
            self.start_cli_login_step(provider, cx);
            return;
        }
        self.select_pane(Pane::Add(provider), cx);
        let helper = data.helper(provider);
        // Grok Build keeps its accounts itself.
        let ready = provider == "grok"
            || helper.as_ref().is_some_and(|helper| {
                helper["installed"] == true && helper["codexSwapNeedsUpdate"] != true
            });
        if ready && unregistered_logins(provider, data).is_empty() {
            let key = format!("setup:{provider}:new");
            self.flows.insert(
                key.clone(),
                super::connect::FlowState::new(String::new(), true, None),
            );
            self.start_flow(&key, provider, None, None, cx);
        }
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
        .child(crate::app::window::native_modal_kit::tr_text(text))
        .into_any_element()
}

/// The logins the helper keeps for `provider` that are not added yet.
fn unregistered_logins(provider: &str, data: &AccountsState) -> Vec<Account> {
    data.accounts()
        .into_iter()
        .filter(|account| {
            account.provider() == provider && !account.registered() && account.status() == "ready"
        })
        .collect()
}
