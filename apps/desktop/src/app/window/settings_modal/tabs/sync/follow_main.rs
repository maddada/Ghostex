//! Settings > Sync's "Set things once" card (the one-time offer to an existing install to turn
//! every switch on) and the Restore row for the settings this computer had before it followed the
//! main computer (CDXC:SettingsSync 2026-12-19 in server/src/settings_sync/follow_main.rs).
use super::super::super::fields::{
    ButtonVariant, RowSpec, setting_row, settings_button, settings_section,
};
use super::super::super::palette::SettingsPalette;
use super::turn_on::AsksFirst as _;
use super::{SyncTab, ago};
use ghostex_gx_core::settings_sync::SYNC_CATEGORIES;
use ghostex_i18n::{tr_args, tr_sent};
use gpui::{AnyElement, Context, Div, IntoElement as _, ParentElement as _, Styled as _, div, px};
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
        // Without a main computer "Turn all on" saves at once, so that has to be what is true now.
        let settled = self.loading || self.has_main() || self.newest == super::Newest::Good;
        let disabled = self.waits(cx).or(!settled);
        let accept = settings_button(
            p,
            "sync-offer-accept",
            "Turn all on",
            None,
            ButtonVariant::Default,
            disabled,
            None,
            |page: &mut Self, _window, cx| {
                if !page.has_main() {
                    page.call(
                        "/api/answerSettingsSyncOffer",
                        json!({ "accept": true }),
                        cx,
                    );
                    return;
                }
                let values = page.store.read(cx).values();
                let off = SYNC_CATEGORIES
                    .iter()
                    .filter(|category| category.available && !values.bool(category.setting_key))
                    .map(|category| category.setting_key)
                    .collect();
                page.ask_first(super::turn_on::Ask::Switches(off), cx);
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
            .unwrap_or(ghostex_i18n::tr("the main computer"))
            .to_string();
        let at = backup.get("atMs").and_then(Value::as_u64).unwrap_or(now);
        let count = backup.get("count").and_then(Value::as_u64).unwrap_or(0);
        let disabled = self.waits(cx);
        let switches: Vec<String> = backup
            .get("switches")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|label| label.as_str().map(str::to_string))
            .collect();
        let also_off = (!switches.is_empty()).then(|| {
            let switches: Vec<String> = switches.iter().map(|label| tr_sent(label)).collect();
            tr_args(
                "It also turns these off for all your computers: {switches}.",
                &[("switches", &switches.join(", "))],
            )
            .to_string()
        });
        let changes = super::list(backup, "changes");
        let show = self.show_replaced;
        let list_button = settings_button(
            p,
            "sync-backup-show",
            if show {
                "Hide the list"
            } else {
                "What changed"
            },
            None,
            ButtonVariant::Outline,
            false,
            None,
            |page: &mut Self, _window, cx| {
                page.show_replaced = !page.show_replaced;
                cx.notify();
            },
            cx,
        );
        let go_back = settings_button(
            p,
            "sync-restore-backup",
            "Go back",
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
            RowSpec::new(
                tr_args(
                    "Your settings from before {computer}",
                    &[("computer", &main)],
                )
                .to_string(),
            )
            // Going back reaches the user's other computers too, so that stays in view.
            .hint(
                std::iter::once(format!(
                    "{} · {}",
                    super::turn_on::count_settings(count as usize),
                    tr_sent(&ago(now, at))
                ))
                .chain(also_off)
                .collect::<Vec<_>>()
                .join("\n"),
            ),
            None,
            h_flex()
                .gap(px(8.0))
                .child(list_button)
                .child(go_back)
                .into_any_element(),
            cx,
        );
        let mut rows = vec![row];
        if show {
            rows.push(
                div()
                    .w_full()
                    .px(px(20.0))
                    .py(px(8.0))
                    .children(super::turn_on::change_rows(p, &changes))
                    .into_any_element(),
            );
        }
        let about = tr_args(
            "This computer uses {computer}'s settings and kept a copy of its own. Go back puts them back here.",
            &[("computer", &main)],
        )
        .to_string();
        settings_section(p, "Go back", Some(about.into()), None, rows)
    }
}
