//! Usage and explicit reset confirmation on the account in focus. The reset belongs to a
//! specific account and credit, even if an automatic refresh reorders or consumes credits.
use super::super::super::super::native_modal_kit::*;
use super::super::super::fields::{
    ROW_PADDING_X, SizedButtonSize, SizedButtonVariant, settings_list_item, settings_note_row,
    settings_section, settings_sized_button, tooltip_text,
};
use super::super::super::palette::SettingsPalette;
use super::AccountsTab;
use super::client::AccountsClient;
use super::data::{Account, UsageWindow, date};
use super::rows::{overview_windows, reset_mark};
use super::widgets::{account_text, card_label, usage_bar, usage_label_column};
use ghostex_gx_protocol::limit_resets;
use ghostex_i18n::{tr, tr_args, tr_sent};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use gpui_component::h_flex;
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
        let main = overview_windows(account);
        let extra = bars
            .into_iter()
            .filter(|w| !main.iter().any(|a| a.id == w.id && a.model == w.model));
        let windows: Vec<UsageWindow> = main.iter().cloned().chain(extra).collect();
        let client = self.client.read(cx);
        let busy = client.off(cx).or(client.refreshing);
        let mut rows = usage_rows(p, &windows, window);
        // A one-year sign-in can't read its own usage: a refresh finds nothing newer.
        let own_reading = account.raw["longToken"].is_null();
        let note = if let Some(error) = account.usage_error() {
            Some(account_text(&error, self.hide_emails(cx)))
        } else {
            // An older reading says so by its age beside Refresh.
            rows.is_empty().then(|| "No usage reading yet".to_string())
        };
        // Without a reading, the room of the two rows that come with one.
        let room = if rows.is_empty() { 81.0 } else { 0.0 };
        rows.extend(note.map(|note| {
            div()
                .min_h(px(room))
                .child(settings_note_row(p, note))
                .into_any_element()
        }));
        let refresh = own_reading
            .then(|| self.render_refresh(p, "accounts-detail-refresh", Some(account), cx));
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
                .map(|at| {
                    let time = date(at.with_timezone(&chrono::Local), "%a %-d %b, %-H:%M");
                    tr_args("Expires {time}", &[("time", &time)])
                });
            let detail = credit
                .and_then(|v| v["note"].as_str())
                .map(tr_sent)
                .or(expires);
            let detail = match (scope, detail) {
                (Some(scope), Some(detail)) => Some(format!("{detail} · {scope}")),
                (Some(scope), None) => Some(scope.to_string()),
                (None, detail) => detail,
            };
            let mut note = draft.reset_notice.as_deref().map(tr_sent).or(detail);
            let mut buttons = h_flex().gap(px(8.));
            let mut title = match count {
                0 => tr("No resets available").to_string(),
                1 => tr("1 reset available").to_string(),
                n => tr_args("{count} resets available", &[("count", &n.to_string())]),
            };
            if let Some(key) = credit
                .and_then(|c| c["id"].as_str())
                .filter(|_| count > 0)
                .map(str::to_owned)
            {
                let confirm = draft.confirm_reset.as_ref() == Some(&key);
                if confirm {
                    let name = account_text(&account.shown_name(), self.hide_emails(cx));
                    title = match scope {
                        Some(scope) => tr_args(
                            "Use one {scope} reset for {name}?",
                            &[("scope", scope), ("name", &name)],
                        ),
                        None => tr_args("Use one reset for {name}?", &[("name", &name)]),
                    };
                    // A reset for one model that still has room, or that leaves what ran out as it is.
                    if let Some(scope) = scope.filter(|_| {
                        credit.is_some_and(|credit| {
                            limit_resets::fit_of(&account.raw, credit)
                                != limit_resets::ResetFit::Helps
                        })
                    }) {
                        note = Some(tr_args(
                            "It only resets {scope}'s limit.",
                            &[("scope", scope)],
                        ));
                    }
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
                    if confirm{SizedButtonVariant::Primary}else{SizedButtonVariant::Outline},SizedButtonSize::Sm,busy.or(draft.reset_busy),None,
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
        settings_section(p, "Usage", None, refresh, rows).map(IntoElement::into_any_element)
    }
}

/// Usage windows as rows, their names in one column (`usage_label_column` in widgets.rs).
pub(super) fn usage_rows(
    p: &SettingsPalette,
    windows: &[UsageWindow],
    window: &mut Window,
) -> Vec<AnyElement> {
    let labels: Vec<String> = windows.iter().map(card_label).collect();
    let (column, cut) = usage_label_column(&labels, 14.0, window);
    windows
        .iter()
        .zip(labels)
        .enumerate()
        .map(|(index, (usage, label))| usage_row(p, usage, label, column, cut.then_some(index)))
        .collect()
}

/// One usage window as a row: its name, the bar, what is used and when it starts over. `tooltip`
/// names the row when its name may be cut.
fn usage_row(
    p: &SettingsPalette,
    window: &UsageWindow,
    label: String,
    column: f32,
    tooltip: Option<usize>,
) -> AnyElement {
    let used = window.used_percent.clamp(0.0, 100.0);
    h_flex()
        .w_full()
        .min_h(px(40.0))
        .px(px(ROW_PADDING_X))
        .gap(px(16.0))
        .items_center()
        .text_size(px(13.0))
        .child(
            div()
                .id(("account-usage-label", tooltip.unwrap_or(0)))
                .w(px(column))
                .flex_shrink_0()
                .truncate()
                .text_size(px(14.0))
                .text_color(hsla(p.foreground))
                .when(tooltip.is_some(), |this| {
                    this.tooltip(tooltip_text(label.clone()))
                })
                .child(tr_text(label)),
        )
        .child(usage_bar(p, used, 5.0))
        .child(
            div()
                .w(px(40.0))
                .flex_shrink_0()
                .text_right()
                .text_color(hsla(p.foreground))
                .child(format!("{}%", used.round() as i64)),
        )
        .child(
            div()
                .w(px(96.0))
                .flex_shrink_0()
                .children(reset_mark(p, window, used >= 100.0)),
        )
        .into_any_element()
}
