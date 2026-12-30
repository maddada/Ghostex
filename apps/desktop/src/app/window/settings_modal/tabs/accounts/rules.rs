//! Which account gets used: the account new chats start on and what happens when an account hits its
//! limit, side by side for each agent on Accounts itself, and every rule of one agent (which account
//! to try first, retrying after temporary errors, the saved-reset switches) behind More rules.
use super::super::super::super::native_modal_kit::*;
use super::super::super::catalog::SettingOption;
use super::super::super::fields::{
    Off, OpenRow, Options, ROW_MIN_HEIGHT, ROW_PADDING_X, ROW_PADDING_Y, RowSpec, setting_row,
    settings_open_row, settings_section, settings_select, skeleton, switch_control,
};
use super::super::super::palette::SettingsPalette;
use super::AccountsTab;
use super::data::{AccountsState, POLICY_PRIORITY_OPTIONS, new_session_rules, provider_label};
use super::editor::DETAIL_CONTROL_WIDTH;
use super::overview::AccountsView;
use super::rows::columns_fit;
use super::widgets::{account_logo, account_text};
use gpui::{
    AnyElement, Context, IntoElement, ParentElement as _, SharedString, Styled as _, Window, div,
    px,
};
use gpui_component::h_flex;
use serde_json::{Value, json};

/// The merged limit menu's choices: (value, label, enabled, atLimit).
const LIMIT_CHOICES: [(&str, &str, bool, &str); 3] = [
    ("switch", "Switch accounts", true, "switch"),
    ("wait", "Wait for reset", true, "wait"),
    ("off", "Do nothing", false, "wait"),
];

/// The width of the two rules' menus on Accounts itself, one column an agent.
const TABLE_CONTROL_WIDTH: f32 = 194.0;
/// The same with room beside them: the longest choice also fits in German and French.
const TABLE_CONTROL_WIDE: f32 = 240.0;

/// The same with three agents side by side.
const TABLE_CONTROL_THREE: f32 = 156.0;

/// What a Grok Build chat does at its limit, of what the computer offers (server/src/accounts/grok_limit.rs).
const GROK_LIMIT_CHOICES: [(&str, &str); 2] = [("ask", "Ask me"), ("wait", "Wait for reset")];

/// The [`LIMIT_CHOICES`] value a saved policy stands for.
fn limit_choice(policy: &Value) -> &'static str {
    if policy["enabled"].as_bool() != Some(true) {
        "off"
    } else if policy["atLimit"] == "switch" {
        "switch"
    } else {
        "wait"
    }
}

impl AccountsTab {
    pub(crate) fn render_rules_pane(
        &mut self,
        p: &SettingsPalette,
        provider: &'static str,
        data: &AccountsState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let busy = self.client.read(cx).off(cx);
        let hide = self.hide_emails(cx);
        let policy = data.defaults(provider);
        let mut rows: Vec<AnyElement> =
            vec![self.render_new_session_row(p, provider, data, busy, hide, window, cx)];
        if provider == "grok" {
            // No Try first, retries or saved resets: they are Claude's and Codex's.
            rows.extend(self.render_grok_limit_row(p, data, busy, window, cx));
            return settings_section(p, "", None, None, rows)
                .map(IntoElement::into_any_element)
                .unwrap_or_else(|| div().into_any_element());
        }
        let mut limit_rows = self.render_limit_rows(p, provider, &policy, busy, window, cx);
        let switching = policy["enabled"].as_bool() == Some(true)
            && policy["atLimit"].as_str() == Some("switch");
        // Continue on Opus and Auto-redeem are this computer's own settings, so they are not shown
        // while another one is.
        let here = self.shown_machine.is_none();
        if provider == "claude" && switching && here {
            // Under the limit choice and Try first, above Retry after temporary errors (shown
            // while switching).
            let at = limit_rows.len().saturating_sub(1);
            limit_rows.insert(at, self.render_fable_fallback_row(p, cx));
        }
        rows.extend(limit_rows);
        if here {
            rows.extend(self.render_auto_redeem_rows(p, provider, cx));
        }
        settings_section(p, "", None, None, rows)
            .map(IntoElement::into_any_element)
            .unwrap_or_else(|| div().into_any_element())
    }

    /// New chats start on: its row on the rules page.
    #[allow(clippy::too_many_arguments)]
    fn render_new_session_row(
        &mut self,
        p: &SettingsPalette,
        provider: &'static str,
        data: &AccountsState,
        busy: Off,
        hide: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let label = provider_label(provider);
        let has_hubs = data.hubs().is_some_and(|hubs| !hubs.is_empty());
        let control = self.new_chats_select(
            p,
            provider,
            data,
            busy,
            hide,
            DETAIL_CONTROL_WIDTH,
            window,
            cx,
        );
        setting_row(
            p,
            SharedString::from(format!("accounts-{provider}-default-account-row")),
            RowSpec::new("New chats start on")
                .description(format!("{}{}", ghostex_i18n::tr_args("Quick launch starts new {label} chats with this account. The automatic rules only consider accounts set to Automatically: Auto weighs remaining limit against time to reset and picks the account that can absorb the most usage before any of its limits resets, Most limit remaining picks the account with the most limit left, Soonest reset the one whose limit resets first, Most used first keeps draining the account already in use, and Same as last session reuses the account of the last chat.", &[("label", &label)]), if has_hubs { format!(" {}", ghostex_i18n::tr("On the hub starts them on that CLIProxyAPI hub, which picks among its own accounts.")) } else { String::new() }))
                .coming(self.never_read(cx)),
            None,
            control,
            cx,
        )
    }

    /// The menu of the account new chats start on: the automatic rules, then each saved account.
    ///
    /// CDXC:AgentProviders 2026-09-11 DECISION:
    /// User: the row lists the automatic rules first, Auto (recommended) on top as the default, then each saved account so one specific account can be pinned instead. Choices saved before these rules existed migrate to Auto.
    /// SEE-ALSO: server/src/accounts/default_account.rs.
    #[allow(clippy::too_many_arguments)]
    fn new_chats_select(
        &mut self,
        p: &SettingsPalette,
        provider: &'static str,
        data: &AccountsState,
        busy: Off,
        hide: bool,
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let choice = data.new_session_choice(provider);
        let value = if choice["rule"] == "pinned" {
            choice["id"].as_str().unwrap_or_default().to_string()
        } else {
            choice["rule"].as_str().unwrap_or("auto").to_string()
        };
        let mut options: Vec<SettingOption> = new_session_rules()
            .iter()
            .map(|(rule, label)| SettingOption {
                label: ghostex_i18n::tr(label).to_string(),
                value: rule.clone(),
            })
            .collect();
        options.extend(
            data.registered(provider)
                .iter()
                .filter(|account| !account.user_disabled() || account.id() == value)
                .map(|account| SettingOption {
                    label: if account.user_disabled() {
                        ghostex_i18n::tr_args(
                            "{account} · Paused (using Auto)",
                            &[("account", &account_text(&account.shown_name(), hide))],
                        )
                    } else {
                        account_text(&account.shown_name(), hide)
                    },
                    value: account.id(),
                }),
        );
        // A pin to a hub while the CLIProxyAPI extension is off (no hubs listed): its name, and
        // that Auto is used meanwhile (server/src/accounts/hub/launch.rs `default_hub`).
        if value.starts_with("cliproxy:") && data.hubs().is_none() {
            let label = data.raw["newSessionHubLabels"][provider]
                .as_str()
                .unwrap_or(ghostex_i18n::tr("removed hub"));
            options.push(SettingOption {
                label: ghostex_i18n::tr_args(
                    "On the hub · {hub} (CLIProxyAPI is off: Auto is used)",
                    &[("hub", &label)],
                ),
                value: value.clone(),
            });
        }
        // A CLIProxyAPI hub, saved as the pinned account `cliproxy:<hub id>`
        // (CDXC:AgentProviders 2026-11-19 in server/src/accounts/hub/launch.rs).
        options.extend(
            data.hubs()
                .unwrap_or_default()
                .into_iter()
                .map(|hub| SettingOption {
                    label: ghostex_i18n::tr_args("On the hub · {hub}", &[("hub", &hub.label())]),
                    value: format!("cliproxy:{}", hub.id()),
                }),
        );
        settings_select(
            self,
            p,
            SharedString::from(format!("accounts-{provider}-default-account")),
            Options::said(&options),
            &value,
            Some(width),
            busy,
            Some("Accounts are being updated.".into()),
            move |page: &mut Self, next, _window, cx| {
                let choice = if new_session_rules().iter().any(|(rule, _)| *rule == next) {
                    json!({ "rule": next })
                } else {
                    json!({ "rule": "pinned", "id": next })
                };
                page.account_request(
                    json!({ "operation": "defaultAccount", "provider": provider, "choice": choice }),
                    None,
                    cx,
                );
            },
            window,
            cx,
        )
    }

    /// When an account hits its limit (switch, wait or do nothing), Try first while switching, and
    /// Retry after temporary errors.
    ///
    /// CDXC:AgentProviders 2026-10-14 DECISION:
    /// User picked "One When an account hits its limit menu instead of a switch plus a choice". The Continue automatically switch and the When the account runs out choice are one menu: Switch accounts, Wait for reset, or Do nothing (auto-continue off), still saved as the policy's `enabled` and `atLimit`. Supersedes the Settings 2026-09-10 decision that drew the policy as a switch, a segmented control and a dropdown.
    fn render_limit_rows(
        &mut self,
        p: &SettingsPalette,
        provider: &'static str,
        policy: &Value,
        busy: Off,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let enabled = policy["enabled"].as_bool() == Some(true);
        let current = limit_choice(policy);
        let save =
            move |page: &mut Self, patch: Vec<(&'static str, Value)>, cx: &mut Context<Self>| {
                page.save_policy(provider, patch, cx)
            };
        let unread = self.never_read(cx);
        let mut rows: Vec<AnyElement> = vec![setting_row(
            p,
            SharedString::from(format!("accounts-{provider}-policy-limit-row")),
            RowSpec::new("When an account hits its limit")
                .description(
                    "Switch accounts moves the chat to an account set to Automatically, and waits when every account is at its limit. Wait for reset picks up on the same account. Do nothing leaves the chat stopped.",
                )
                .coming(unread),
            None,
            self.limit_select(p, provider, policy, busy, DETAIL_CONTROL_WIDTH, window, cx),
            cx,
        )];
        if current == "switch" {
            let options: Vec<SettingOption> = POLICY_PRIORITY_OPTIONS
                .iter()
                .map(|(value, label)| SettingOption {
                    label: label.to_string(),
                    value: value.to_string(),
                })
                .collect();
            let priority = policy["priority"]
                .as_str()
                .unwrap_or("soonestReset")
                .to_string();
            rows.push(setting_row(
                p,
                SharedString::from(format!("accounts-{provider}-policy-priority-row")),
                RowSpec::new("Try first")
                    .description("Which account set to Automatically Ghostex tries first.")
                    .coming(unread)
                    .dependent(),
                None,
                settings_select(
                    self,
                    p,
                    SharedString::from(format!("accounts-{provider}-policy-priority")),
                    &options,
                    &priority,
                    Some(DETAIL_CONTROL_WIDTH),
                    busy,
                    Some("Accounts are being updated.".into()),
                    move |page: &mut Self, next, _window, cx| {
                        save(page, vec![("priority", json!(next))], cx)
                    },
                    window,
                    cx,
                ),
                cx,
            ));
        }
        // CDXC:Settings 2026-11-14 DECISION (AGENTS.md, Q3107): hidden while At a limit is Do
        // nothing, no longer greyed out.
        if enabled {
            rows.push(setting_row(
                p,
                SharedString::from(format!("accounts-{provider}-policy-retry")),
                RowSpec::new("Retry after temporary errors")
                    .coming(unread)
                    .dependent()
                    .description(
                        "A lost connection or server error retries once the network is back, after 5s, 15s, 1m, 2m and 5m, then after 5, 10, 20, 40, then every 60 minutes. Other temporary errors use the slower schedule. Login and permission requests need your attention. Stop cancels recovery for the current task.",
                    ),
                None,
                switch_control(
                    p,
                    SharedString::from(format!("accounts-{provider}-policy-retry-switch")),
                    "Retry after temporary errors",
                    policy["retryErrors"].as_bool() == Some(true),
                    busy,
                    Some("Accounts are being updated.".into()),
                    move |page: &mut Self, next, _window, cx| {
                        save(page, vec![("retryErrors", json!(next))], cx)
                    },
                    cx,
                ),
                cx,
            ));
        }
        rows
    }

    /// What a Grok Build chat does at its limit, on the rules page: gone while there is one choice.
    fn render_grok_limit_row(
        &mut self,
        p: &SettingsPalette,
        data: &AccountsState,
        busy: Off,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if data.grok_limit_choices().len() < 2 {
            return None;
        }
        let control = self.grok_limit_select(p, data, busy, DETAIL_CONTROL_WIDTH, window, cx);
        Some(setting_row(
            p,
            SharedString::from("accounts-grok-policy-limit-row"),
            RowSpec::new("When an account hits its limit").description(
                "Ask me shows a card in the chat with the accounts that have room. Wait for reset picks up on the same account.",
            ),
            None,
            control,
            cx,
        ))
    }

    /// Its menu; plain words where the computer offers only one thing.
    fn grok_limit_select(
        &mut self,
        p: &SettingsPalette,
        data: &AccountsState,
        busy: Off,
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let offered = data.grok_limit_choices();
        if offered.len() < 2 {
            return div()
                .w(px(width))
                .text_size(px(13.0))
                .line_height(px(18.0))
                .text_color(hsla(p.muted))
                .child(tr_text("Wait for reset"))
                .into_any_element();
        }
        let options: Vec<SettingOption> = GROK_LIMIT_CHOICES
            .iter()
            .filter(|(value, _)| offered.iter().any(|one| one == value))
            .map(|(value, label)| SettingOption {
                label: label.to_string(),
                value: value.to_string(),
            })
            .collect();
        settings_select(
            self,
            p,
            SharedString::from("accounts-grok-policy-limit"),
            &options,
            data.raw["grokAtLimit"].as_str().unwrap_or("wait"),
            Some(width),
            busy,
            Some("Accounts are being updated.".into()),
            move |page: &mut Self, next, _window, cx| {
                page.account_request(
                    json!({ "operation": "setGrokAtLimit", "choice": next }),
                    None,
                    cx,
                );
            },
            window,
            cx,
        )
    }

    /// The menu of what happens when an account hits its limit.
    #[allow(clippy::too_many_arguments)]
    fn limit_select(
        &mut self,
        p: &SettingsPalette,
        provider: &'static str,
        policy: &Value,
        busy: Off,
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let options: Vec<SettingOption> = LIMIT_CHOICES
            .iter()
            .map(|(value, label, _, _)| SettingOption {
                label: label.to_string(),
                value: value.to_string(),
            })
            .collect();
        settings_select(
            self,
            p,
            SharedString::from(format!("accounts-{provider}-policy-limit")),
            &options,
            limit_choice(policy),
            Some(width),
            busy,
            Some("Accounts are being updated.".into()),
            move |page: &mut Self, next, _window, cx| {
                if let Some((_, _, on, limit)) =
                    LIMIT_CHOICES.iter().find(|(value, ..)| *value == next)
                {
                    let mut patch = vec![("enabled", json!(on))];
                    if *on {
                        patch.push(("atLimit", json!(limit)));
                    }
                    page.save_policy(provider, patch, cx);
                }
            },
            window,
            cx,
        )
    }

    fn save_policy(
        &mut self,
        provider: &'static str,
        patch: Vec<(&'static str, Value)>,
        cx: &mut Context<Self>,
    ) {
        let Some(data) = self.client.read(cx).data.clone() else {
            return;
        };
        let mut next = data.defaults(provider);
        for (key, value) in patch {
            next[key] = value;
        }
        self.account_request(
            json!({ "operation": "defaults", "provider": provider, "policy": next }),
            None,
            cx,
        );
    }

    /// The two rules people change, side by side for each of `agents`, the chat Settings was opened
    /// from, and the way to every other rule.
    pub(super) fn render_which_account(
        &mut self,
        p: &SettingsPalette,
        data: &AccountsState,
        agents: &[&'static str],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if agents.is_empty() {
            return None;
        }
        let unread = self.never_read(cx);
        let known = |control: AnyElement| match unread {
            true => skeleton(p, control).into_any_element(),
            false => control,
        };
        let busy = self.client.read(cx).off(cx);
        let hide = self.hide_emails(cx);
        let control_width = if agents.len() > 2 {
            TABLE_CONTROL_THREE
        } else if columns_fit(window) {
            TABLE_CONTROL_WIDE
        } else {
            TABLE_CONTROL_WIDTH
        };
        let line = |label: &'static str, cells: Vec<AnyElement>| {
            h_flex()
                .w_full()
                .min_h(px(if label.is_empty() {
                    40.0
                } else {
                    ROW_MIN_HEIGHT
                }))
                .px(px(ROW_PADDING_X))
                .py(px(if label.is_empty() { 8.0 } else { ROW_PADDING_Y }))
                .flex_wrap()
                .gap_x(px(12.0))
                .gap_y(px(8.0))
                .items_center()
                .child(
                    div()
                        .flex_1()
                        .flex_basis(px(if label.is_empty() { 0.0 } else { 140.0 }))
                        .min_w_0()
                        .text_size(px(14.0))
                        .line_height(px(18.9))
                        .text_color(hsla(p.foreground))
                        .child(tr_text(label)),
                )
                .child(
                    h_flex().ml_auto().gap(px(12.0)).children(
                        cells
                            .into_iter()
                            .map(|cell| div().w(px(control_width)).child(cell)),
                    ),
                )
                .into_any_element()
        };
        let names = agents
            .iter()
            .map(|provider| {
                h_flex()
                    .gap(px(8.0))
                    .items_center()
                    .text_size(px(13.0))
                    .text_color(hsla(p.foreground))
                    .child(account_logo(p, provider, 16.0))
                    .child(provider_label(provider))
                    .into_any_element()
            })
            .collect();
        let mut starts = Vec::new();
        let mut limits = Vec::new();
        for provider in agents.iter().copied() {
            starts.push(known(self.new_chats_select(
                p,
                provider,
                data,
                busy,
                hide,
                control_width,
                window,
                cx,
            )));
            if provider == "grok" {
                limits.push(known(self.grok_limit_select(
                    p,
                    data,
                    busy,
                    control_width,
                    window,
                    cx,
                )));
                continue;
            }
            limits.push(known(self.limit_select(
                p,
                provider,
                &data.defaults(provider),
                busy,
                control_width,
                window,
                cx,
            )));
        }
        let mut rows = vec![
            line("", names),
            line("New chats start on", starts),
            line("When one hits its limit", limits),
        ];
        rows.extend(self.chat_row(p, None, cx));
        rows.push(settings_open_row(
            p,
            "accounts-more-rules",
            OpenRow {
                title: AccountsView::Rules.title().into(),
                detail: Some("Which one to try first, retries and saved resets".into()),
                ..OpenRow::default()
            },
            |page: &mut Self, _window, cx| page.show_view(AccountsView::Rules, cx),
            cx,
        ));
        settings_section(p, "Which account gets used", None, None, rows)
            .map(IntoElement::into_any_element)
    }

    /// Continue on Opus when Fable runs out, a shared setting gxserver reads
    /// (server/src/accounts/model_fallback.rs).
    ///
    /// CDXC:AgentProviders 2026-11-13 DECISION:
    /// User: "we also need a new toggle that continues on any open Opus when Fable runs out on all accounts, in Settings for Claude accounts, since that's the most common case. If the user is using Fable then we switch to another account that has Fable usage of course." Claude only, on by default, and only meaningful while At a limit is Switch accounts.
    /// CDXC:Settings 2026-11-14 DECISION (AGENTS.md; Q3110, user: "fix all these too but make sure ux makes sense after fix"): supersedes "dimmed otherwise" above. The row shows only while At a limit is Switch accounts, under Try first, and is hidden otherwise.
    fn render_fable_fallback_row(
        &mut self,
        p: &SettingsPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        const KEY: &str = "claudeFableFallbackToOpus";
        let on = self.store.read(cx).bool(KEY);
        setting_row(
            p,
            SharedString::from("accounts-claude-fable-fallback"),
            RowSpec::new("Continue on Opus when Fable runs out")
                .description(
                    "When no account set to Automatically has Fable usage left, the chat continues on Opus at the same effort, on an account with room. It stays on Opus until you pick Fable again.",
                )
                .dependent(),
            None,
            switch_control(
                p,
                SharedString::from("accounts-claude-fable-fallback-switch"),
                "Continue on Opus when Fable runs out",
                on,
                false,
                None,
                move |page: &mut Self, next: bool, _window: &mut Window, cx: &mut Context<Self>| {
                    let store = page.store.clone();
                    store.update(cx, |store, cx| store.update_setting(KEY, json!(next), cx));
                },
                cx,
            ),
            cx,
        )
    }

    /// The provider's Auto-redeem switches, shared settings gxserver reads
    /// (server/src/accounts/reset_watch.rs): using a reset 5 minutes before it expires, and, under
    /// it, also using one at a usage limit in its last 24 hours.
    fn render_auto_redeem_rows(
        &mut self,
        p: &SettingsPalette,
        provider: &'static str,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let (key, at_limit_key): (&'static str, &'static str) = if provider == "codex" {
            (
                "codexAutoRedeemExpiringResets",
                "codexAutoRedeemResetsAtLimit",
            )
        } else {
            (
                "claudeAutoRedeemExpiringResets",
                "claudeAutoRedeemResetsAtLimit",
            )
        };
        let on = self.store.read(cx).bool(key);
        let at_limit = self.store.read(cx).bool(at_limit_key);
        let save = |key: &'static str| {
            move |page: &mut Self, next: bool, _window: &mut Window, cx: &mut Context<Self>| {
                let store = page.store.clone();
                store.update(cx, |store, cx| store.update_setting(key, json!(next), cx));
            }
        };
        let mut rows = vec![setting_row(
                p,
                SharedString::from(format!("accounts-{provider}-auto-redeem")),
                RowSpec::new("Auto-redeem expiring resets")
                    .description(
                        "Ghostex automatically uses a banked reset 5 minutes before it expires, so it isn't lost.",
                    ),
                None,
                switch_control(
                    p,
                    SharedString::from(format!("accounts-{provider}-auto-redeem-switch")),
                    "Auto-redeem expiring resets",
                    on,
                    false,
                    None,
                    save(key),
                    cx,
                ),
                cx,
            )];
        // CDXC:Settings 2026-11-14 DECISION (AGENTS.md, Q3107): hidden while Auto-redeem expiring
        // resets is off, no longer greyed out.
        // CDXC:Settings 2026-11-27: Also at a limit is a Power User Flag that stays under its parent
        // row, shown only with the Accounts page's flags (packages/settings-catalog power_user_flags.rs).
        let flag_hidden = self
            .store
            .read(cx)
            .general_search()
            .hidden_keys
            .contains(&at_limit_key);
        if on && !flag_hidden {
            rows.push(setting_row(
                p,
                SharedString::from(format!("accounts-{provider}-auto-redeem-at-limit")),
                RowSpec::new("Also at a limit")
                    .description(
                        "When you hit a usage limit and a banked reset expires within 24 hours, Ghostex automatically uses it right away instead of waiting for its last 5 minutes.",
                    )
                    .dependent(),
                None,
                switch_control(
                    p,
                    SharedString::from(format!("accounts-{provider}-auto-redeem-at-limit-switch")),
                    "Also use it when I hit a limit",
                    at_limit,
                    false,
                    None,
                    save(at_limit_key),
                    cx,
                ),
                cx,
            ));
        }
        rows
    }
}
