use crate::app::core::*;
use crate::app::helpers::board_gxserver::gxserver_health_and_daemon::*;
use crate::app::helpers::remote::websocket_presentation::*;
use crate::app::model::titlebar_mode::*;
use crate::app::window::account_usage::AccountUsagePanel;
use crate::app::window::titlebar_panels::*;
use serde_json::{Value, json};
use std::time::Duration;

/// gxserver's `BELL_SIGN_IN_PREFIX` and `BELL_BOX_TOKEN_PREFIX`.
pub(crate) const SIGN_IN_ENDS_PREFIX: &str = "signin:";
pub(crate) const BOX_TOKEN_ENDS_PREFIX: &str = "boxtoken:";

impl GhostexGpuiApp {
    /// CDXC:Notifications 2026-10-05 DECISION:
    /// User: a banked reset expiry warning has "an action to redeem now / open the usage panel". Opening the row (click, jump key, or its system notification) opens that account's usage panel, where its resets are used, anchored to the bell. An account without a titlebar usage button on this computer has no panel to open, so it opens Settings > Accounts instead.
    pub(crate) fn open_account_notification(
        &mut self,
        account_id: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        // The reminder before a sign-in or a cloud box token ends (server/src/accounts/sign_in_ends.rs)
        // opens where a new one is made.
        if let Some(account_id) = account_id.strip_prefix(SIGN_IN_ENDS_PREFIX) {
            self.open_gpui_settings_accounts_on(Some(account_id), None, false, None, cx);
            return;
        }
        if account_id.starts_with(BOX_TOKEN_ENDS_PREFIX) {
            self.open_gpui_settings_tab("cloudBoxes", None, cx);
            return;
        }
        let usage = self
            .titlebar_accounts
            .iter()
            .find(|a| a["id"].as_str() == Some(account_id) && a["titlebarMachine"] == "local")
            .and_then(|a| ExtensionId::new(a["titlebarKey"].as_str().unwrap_or("")));
        // CDXC:Extensions 2026-12-03 WHY: the bell is off by default now (packages/settings-catalog
        // defaults.rs), so a warning opened from its system notification has no bell to hang from,
        // and the bell's last spot is stale once it is turned off. The popup then hangs from the
        // sidebar's menu button instead of opening Settings > Accounts.
        let anchor = if self.titlebar_notification_bell_visible() {
            self.titlebar_notification_bell_bounds.get()
        } else {
            Some(self.sidebar_menu_panel_trigger_bounds())
        };
        let (Some(id), Some(main), Some(anchor)) = (usage, self.main_window_handle, anchor) else {
            self.open_gpui_settings_accounts_page(None, cx);
            return;
        };
        let app = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = main.update(cx, |_, window, cx| {
                let _ = app.update(cx, |app, cx| {
                    if !app.titlebar_popup_menu_open(GpuiTitlebarPopupKind::AccountUsage(id)) {
                        app.open_titlebar_account_usage(id, anchor, window, cx);
                    }
                });
            });
        });
    }

    /// The usage panel's Refresh now and Usage > Limits' Try again: reads the account's usage
    /// again on the gxserver that owns it (`readUsageNow`), then refreshes every account button and
    /// calls `done` with `Ok(())` or a plain explanation of why usage could not be refreshed.
    pub(crate) fn refresh_account_usage_now(
        &mut self,
        titlebar_key: &str,
        cx: &mut gpui::Context<Self>,
        done: impl FnOnce(Result<(), String>, &mut gpui::AsyncApp) + 'static,
    ) {
        let account = self
            .titlebar_accounts
            .iter()
            .find(|a| a["titlebarKey"] == titlebar_key && a["registered"] == true)
            .cloned()
            .unwrap_or(Value::Null);
        let machine = account["titlebarMachine"].as_str().unwrap_or("local");
        let target = if machine == "local" {
            Some(None)
        } else {
            self.remote_gxserver_connections
                .get(machine)
                .map(|connection| Some(connection.request_target()))
        };
        let request = account["id"]
            .as_str()
            .zip(target)
            .map(|(id, target)| (target, json!({"operation":"readUsageNow","id":id})));
        cx.spawn(async move |this, cx| {
            let outcome = if let Some((target, params)) = request {
                let response = cx
                    .background_executor()
                    .spawn(async move {
                        let timeout = Duration::from_secs(120);
                        match target {
                            Some(target) => gpui_remote_gxserver_rpc_result(
                                &target,
                                "/api/agentAccounts",
                                &params,
                                timeout,
                            ),
                            None => {
                                gpui_gxserver_rpc_result("/api/agentAccounts", &params, timeout)
                            }
                        }
                    })
                    .await;
                let _ = this.update(cx, |this, cx| {
                    this.titlebar_accounts_revision =
                        this.titlebar_accounts_revision.wrapping_add(1);
                    this.refresh_titlebar_accounts(cx);
                });
                match response {
                    Ok(answer) if answer["ok"] == false => {
                        let message = answer["message"]
                            .as_str()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .unwrap_or("Could not refresh this account's usage right now.")
                            .to_string();
                        Err(message)
                    }
                    Ok(_) => Ok(()),
                    Err(error) => Err(error),
                }
            } else {
                Err("Could not reach this account's computer to refresh usage.".to_string())
            };
            done(outcome, cx);
        })
        .detach();
    }

    /// Claims the reset the user confirmed in an account's usage panel on the gxserver that owns the account, then refreshes every account button and hands the result back to the panel.
    pub(crate) fn redeem_account_reset(
        &mut self,
        titlebar_key: &str,
        credit_id: String,
        request_id: String,
        panel: gpui::WeakEntity<AccountUsagePanel>,
        cx: &mut gpui::Context<Self>,
    ) {
        self.redeem_account_reset_then(
            titlebar_key,
            credit_id,
            request_id,
            move |outcome, message, cx| {
                let _ = panel.update(cx, |panel, cx| panel.finish_claim(&outcome, message, cx));
            },
            cx,
        );
    }

    /// Claims a confirmed reset on the gxserver that owns the account (`redeemReset`), refreshes
    /// every account button and calls `done` with the outcome and its sentence: the account pop-up
    /// and Usage > Limits both claim through it.
    pub(crate) fn redeem_account_reset_then(
        &mut self,
        titlebar_key: &str,
        credit_id: String,
        request_id: String,
        done: impl FnOnce(String, String, &mut gpui::AsyncApp) + 'static,
        cx: &mut gpui::Context<Self>,
    ) {
        let account = self
            .titlebar_accounts
            .iter()
            .find(|a| a["titlebarKey"] == titlebar_key && a["registered"] == true)
            .cloned()
            .unwrap_or(Value::Null);
        let machine = account["titlebarMachine"]
            .as_str()
            .unwrap_or("local")
            .to_string();
        let target = if machine == "local" {
            Ok(None)
        } else {
            self.remote_gxserver_connections
                .get(&machine)
                .map(|connection| Some(connection.request_target()))
                .ok_or("That computer is no longer connected.")
        };
        let request = match (account["id"].as_str(), target) {
            (Some(id), Ok(target)) => Ok((
                target,
                json!({"operation":"redeemReset","id":id,"creditId":credit_id,"requestId":request_id}),
            )),
            (None, _) => Err("This account is no longer available.".to_string()),
            (_, Err(error)) => Err(error.to_string()),
        };
        cx.spawn(async move |this, cx| {
            let result = match request {
                Ok((target, params)) => {
                    cx.background_executor()
                        .spawn(async move {
                            let timeout = Duration::from_secs(90);
                            match target {
                                Some(target) => gpui_remote_gxserver_rpc_result(
                                    &target,
                                    "/api/agentAccounts",
                                    &params,
                                    timeout,
                                ),
                                None => {
                                    gpui_gxserver_rpc_result("/api/agentAccounts", &params, timeout)
                                }
                            }
                        })
                        .await
                }
                Err(error) => Err(error),
            };
            let (outcome, message) = match result {
                Ok(value) => (
                    value["outcome"].as_str().unwrap_or("failed").to_string(),
                    value["message"].as_str().unwrap_or("").to_string(),
                ),
                Err(error) => (
                    "failed".to_string(),
                    super::account_usage::account_display_text(&error),
                ),
            };
            let _ = this.update(cx, |this, cx| {
                this.titlebar_accounts_revision = this.titlebar_accounts_revision.wrapping_add(1);
                this.refresh_titlebar_accounts(cx);
            });
            done(outcome, message, cx);
        })
        .detach();
    }
}
