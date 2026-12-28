//! Usage and explicit reset confirmation on the account in focus. The reset belongs to a
//! specific account and credit, even if an automatic refresh reorders or consumes credits.
use super::super::super::super::native_modal_kit::*;
use super::super::super::fields::{
    SizedButtonSize, SizedButtonVariant, settings_list_item, settings_section,
    settings_sized_button,
};
use super::super::super::palette::SettingsPalette;
use super::AccountsTab;
use super::client::AccountsClient;
use super::data::Account;
use super::widgets::{account_text, usage_lines};
use gpui::{AnyElement, Context, IntoElement, ParentElement as _, Styled as _, Window, div, px};
use gpui_component::{h_flex, v_flex};
use serde_json::json;

impl AccountsTab {
    pub(super) fn detail_usage(
        &mut self,
        p: &SettingsPalette,
        account: &Account,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        // CDXC:ScreenshotMode 2026-12-16 WHY: the plan's inventory found an account's plan and
        // usage still showing in Broadcast mode; they say who the account is, so its usage block
        // is left out while Broadcast mode is on (in app/screenshot_mode.rs).
        if account.user_disabled()
            || account.needs_sign_in()
            || crate::app::screenshot_mode::screenshot_mode_on()
        {
            return None;
        }
        let bars = account.usage_bars();
        let main = super::overview::overview_windows(account);
        let extra = bars
            .into_iter()
            .filter(|w| !main.iter().any(|a| a.id == w.id && a.model == w.model))
            .collect::<Vec<_>>();
        let busy = self.client.read(cx).busy || self.client.read(cx).refreshing;
        let refresh = settings_sized_button(
            p,
            "accounts-detail-refresh",
            if busy { "Refreshing…" } else { "Refresh" },
            Some("modals/settings/refresh.svg"),
            None,
            SizedButtonVariant::Outline,
            SizedButtonSize::Sm,
            busy,
            None,
            |page: &mut Self, _, cx| {
                page.account_request(json!({"operation":"list","refresh":true}), None, cx)
            },
            cx,
        );
        let mut usage = v_flex().w_full().p(px(14.)).gap(px(10.));
        // A one-year token can't read its own usage: a refresh finds nothing newer, and the notice
        // below the bars says what does (gxserver's accounts/long_token/usage.rs).
        let own_reading = account.raw["longToken"].is_null();
        if own_reading && account.raw["usageStale"] == true {
            usage = usage.child(
                div()
                    .text_size(px(12.))
                    .text_color(hsla(p.muted))
                    .child("Last known usage. Refresh for a new reading."),
            );
        }
        let mut meters = h_flex().items_center().gap(px(16.)).w_full();
        if main.is_empty() {
            meters = meters.child(
                div()
                    .flex_1()
                    .text_color(hsla(p.muted))
                    .child("No usage reading yet"),
            );
        } else {
            for w in main {
                meters = meters.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(super::overview::gauge(p, &w, true)),
                );
            }
        }
        usage = usage
            .child(meters.children(own_reading.then_some(refresh)))
            .children(usage_lines(p, &extra, window));
        if let Some(error) = account.usage_error() {
            usage = usage.child(
                div()
                    .text_size(px(12.))
                    .text_color(hsla(p.muted))
                    .child(account_text(&error, self.hide_emails(cx))),
            );
        }
        let mut rows = vec![usage.into_any_element()];
        let draft = self.editor_draft(account);
        if let Some(count) = account.reset_credits() {
            let id = account.id();
            let credit = account.raw["resetCreditDetails"]
                .as_array()
                .and_then(|list| {
                    list.iter()
                        .filter(|v| v["id"].is_string())
                        .min_by_key(|c| c["expiresAt"].as_str().unwrap_or("~"))
                });
            // The reset Use spends: "Fable" when it only covers Fable, nothing when it covers all
            // usage (CDXC:AgentProviders 2026-12-15 in server/src/accounts/claude_resets.rs `scope`).
            let scope = credit
                .and_then(|v| v["scope"].as_str())
                .map(str::trim)
                .filter(|scope| !scope.is_empty());
            let expires = credit
                .and_then(|v| v["expiresAt"].as_str())
                .and_then(|date| chrono::DateTime::parse_from_rfc3339(date).ok())
                .map(|date| {
                    format!(
                        "Expires {}",
                        date.with_timezone(&chrono::Local)
                            .format("%a %-d %b, %-H:%M")
                    )
                });
            let detail = credit
                .and_then(|v| v["note"].as_str())
                .map(str::to_owned)
                .or(expires);
            let detail = match (scope, detail) {
                (Some(scope), Some(detail)) => Some(format!("{detail} · {scope}")),
                (Some(scope), None) => Some(scope.to_string()),
                (None, detail) => detail,
            };
            let note = draft.reset_notice.clone().or(detail);
            let mut buttons = h_flex().gap(px(8.));
            let mut title = match count {
                0 => "No resets available".to_string(),
                1 => "1 reset available".to_string(),
                n => format!("{n} resets available"),
            };
            if let Some(key) = credit
                .and_then(|c| c["id"].as_str())
                .filter(|_| count > 0)
                .map(str::to_owned)
            {
                let confirm = draft.confirm_reset.as_ref() == Some(&key);
                if confirm {
                    title = format!(
                        "Use one {}reset for {}?",
                        scope.map(|scope| format!("{scope} ")).unwrap_or_default(),
                        account_text(&account.shown_name(), self.hide_emails(cx))
                    );
                    let cancel = id.clone();
                    buttons = buttons.child(settings_sized_button(
                        p,
                        "cancel-account-reset",
                        "Cancel",
                        None,
                        None,
                        SizedButtonVariant::Outline,
                        SizedButtonSize::Sm,
                        draft.reset_busy,
                        None,
                        move |page: &mut Self, _, cx| {
                            page.update_editor(&cancel, cx, |d| d.confirm_reset = None)
                        },
                        cx,
                    ));
                }
                buttons=buttons.child(settings_sized_button(p,"use-account-reset",if draft.reset_busy {"Applying…"}else if confirm {"Use one reset"}else{"Use a reset…"},None,None,
                    if confirm{SizedButtonVariant::Primary}else{SizedButtonVariant::Outline},SizedButtonSize::Sm,busy || draft.reset_busy,None,
                    move |page:&mut Self,_,cx|{
                        if !confirm {
                            page.update_editor(&id,cx,|d|{d.confirm_reset=Some(key.clone());d.reset_notice=None;});
                            return;
                        }
                        if page.client.read(cx).data.as_ref().is_none_or(|data|!data.accounts().iter().any(|a|a.id()==id && a.raw["resetCreditDetails"].as_array().is_some_and(|list|list.iter().any(|c|c["id"]==key)))) {return;}
                        page.update_editor(&id,cx,|d|d.reset_busy=true);
                        let this=cx.weak_entity();
                        let request=format!("accounts-{}",chrono::Utc::now().timestamp_micros());
                        let machine=page.shown_machine.clone();
                        let result_id=id.clone();
                        AccountsClient::call(&page.client,json!({"operation":"redeemReset","id":id,"creditId":key,"requestId":request}),move|result,cx|{
                            let _=this.update(cx,|page,cx|{
                                if machine!=page.shown_machine{return;}
                                let note=match result {Ok(v)=>v["message"].as_str().unwrap_or("Check the refreshed usage.").to_string(),Err(e)=>e};
                                page.update_editor(&result_id,cx,|d|{d.confirm_reset=None;d.reset_busy=false;d.reset_notice=Some(note);});
                                page.account_request(json!({"operation":"list","refresh":true}),None,cx);
                            });
                        },cx);
                    },cx));
            }
            rows.push(settings_list_item(
                p,
                None,
                None,
                title,
                note.map(|text| div().child(text).into_any_element()),
                Some(buttons.into_any_element()),
            ));
        }
        settings_section(p, "Usage", None, None, rows).map(IntoElement::into_any_element)
    }
}
