//! Settings > Sync's "Set things once" card (the one-time offer to an existing install to turn
//! every switch on) and the Restore row for the settings this computer had before it followed the
//! main computer (CDXC:SettingsSync 2026-12-19 in server/src/settings_sync/follow_main.rs).
use super::super::super::fields::{
    ButtonVariant, RowSpec, setting_row, settings_button, settings_section,
};
use super::super::super::palette::SettingsPalette;
use super::{SyncTab, ago};
use ghostex_gx_core::settings_sync::SYNC_CATEGORIES;
use gpui::{AnyElement, Context, Div, IntoElement as _, ParentElement as _, Styled as _, px};
use gpui_component::h_flex;
use serde_json::{Value, json};

impl SyncTab {
    /// The one-time card offering an existing install to turn every switch on, while it hasn't
    /// answered and some switch is still off.
    pub(super) fn all_on_offer(
        &mut self,
        p: &SettingsPalette,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let status = self.status.clone()?;
        if status.get("offerAllOn").and_then(Value::as_bool) != Some(true) {
            return None;
        }
        let values = self.store.read(cx).values();
        if SYNC_CATEGORIES
            .iter()
            .filter(|category| category.available)
            .all(|category| values.bool(category.setting_key))
        {
            return None;
        }
        let disabled = self.loading || !self.rpc_available(cx);
        let accept = settings_button(
            p,
            "sync-offer-accept",
            "Turn all on",
            None,
            ButtonVariant::Default,
            disabled,
            None,
            |page: &mut Self, _window, cx| {
                page.call(
                    "/api/answerSettingsSyncOffer",
                    json!({ "accept": true }),
                    cx,
                )
            },
            cx,
        );
        let later = settings_button(
            p,
            "sync-offer-later",
            "Not now",
            None,
            ButtonVariant::Outline,
            disabled,
            None,
            |page: &mut Self, _window, cx| {
                page.call(
                    "/api/answerSettingsSyncOffer",
                    json!({ "accept": false }),
                    cx,
                )
            },
            cx,
        );
        let buttons = h_flex()
            .gap(px(8.0))
            .child(later)
            .child(accept)
            .into_any_element();
        let row = setting_row(
            p,
            "syncOfferAllOn",
            RowSpec::new("Turn on everything below"),
            None,
            buttons,
            cx,
        );
        settings_section(
            p,
            "Set things once",
            Some("Turn on every switch under What syncs, so your computers use the same settings. Change them on your main computer and the others follow.".into()),
            None,
            vec![row],
        )
    }

    /// Restore for the settings this computer had before it followed the main computer.
    pub(super) fn follow_backup(
        &mut self,
        p: &SettingsPalette,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let status = self.status.clone()?;
        let backup = status
            .get("followBackup")
            .filter(|backup| backup.is_object())?;
        let now = status.get("nowMs").and_then(Value::as_u64).unwrap_or(0);
        let main = backup
            .get("mainName")
            .and_then(Value::as_str)
            .unwrap_or("the main computer")
            .to_string();
        let at = backup.get("atMs").and_then(Value::as_u64).unwrap_or(now);
        let count = backup.get("count").and_then(Value::as_u64).unwrap_or(0);
        let disabled = self.loading || !self.rpc_available(cx);
        let restore = settings_button(
            p,
            "sync-restore-backup",
            "Restore",
            None,
            ButtonVariant::Outline,
            disabled,
            None,
            |page: &mut Self, _window, cx| {
                page.call("/api/restoreSettingsSyncBackup", json!({}), cx)
            },
            cx,
        );
        let row: AnyElement = setting_row(
            p,
            "syncFollowBackup",
            RowSpec::new(format!("Your settings from before {main}")).hint(format!(
                "{count} {} kept {}",
                if count == 1 { "setting" } else { "settings" },
                ago(now, at)
            )),
            None,
            restore,
            cx,
        );
        settings_section(
            p,
            "Backup",
            Some(format!("This computer took {main}'s settings and kept its own. Restore puts them back here; while it follows {main}, they reach {main} and your other computers too.").into()),
            None,
            vec![row],
        )
    }
}
