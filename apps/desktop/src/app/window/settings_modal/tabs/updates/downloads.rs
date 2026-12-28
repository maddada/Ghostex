//! Settings > Updates > Downloads: Download proxy, and the Proxy address it uses while it says
//! This address (CDXC:Updates 2026-12-10 in packages/settings-catalog/src/download_proxy.rs;
//! gxserver applies it, server/src/components/proxy.rs).
use super::super::super::catalog::SettingOption;
use super::super::super::fields::{
    RowSpec, reset_key, select_field, settings_section, text_field_with_save,
};
use super::super::super::model::SettingsTabId;
use super::super::super::palette::SettingsPalette;
use super::UpdatesTab;
use ghostex_settings_catalog::download_proxy::{
    DOWNLOAD_PROXY, DOWNLOAD_PROXY_CUSTOM, DOWNLOAD_PROXY_DEFAULT, DOWNLOAD_PROXY_OPTIONS,
    DOWNLOAD_PROXY_URL,
};
use gpui::{AnyElement, Context, IntoElement as _, Window};
use serde_json::json;

/// The section's search id (packages/settings-catalog/src/pages/updates.rs).
pub(super) const DOWNLOADS_SECTION: &str = "downloads";

impl UpdatesTab {
    pub(super) fn downloads_section(
        &mut self,
        p: &SettingsPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (values, search) = {
            let store = self.store.read(cx);
            (store.values(), store.tab_search(SettingsTabId::Updates))
        };
        let options: Vec<SettingOption> = DOWNLOAD_PROXY_OPTIONS
            .iter()
            .map(|option| SettingOption {
                label: option.label.to_string(),
                value: option.value.to_string(),
            })
            .collect();
        let allowed: Vec<String> = options.iter().map(|option| option.value.clone()).collect();
        let picked = Some(values.choice(DOWNLOAD_PROXY, &allowed))
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| DOWNLOAD_PROXY_DEFAULT.to_string());
        let mut rows: Vec<AnyElement> = Vec::new();
        if search.row_visible(DOWNLOADS_SECTION, DOWNLOAD_PROXY) {
            rows.push(select_field(
                self,
                p,
                DOWNLOAD_PROXY,
                RowSpec::new("Download proxy")
                    .description(
                        "How Ghostex reaches GitHub to download language files, Collab, the Easy Connect helper and extensions.",
                    )
                    .keyed(&values, DOWNLOAD_PROXY),
                Some(reset_key::<Self>(DOWNLOAD_PROXY)),
                &options,
                &picked,
                None,
                |tab: &mut Self, next, _window, cx| {
                    tab.store.update(cx, |store, cx| {
                        store.update_setting(DOWNLOAD_PROXY, json!(next), cx)
                    });
                },
                window,
                cx,
            ));
        }
        // The address matters only while Download proxy says This address, so it is hidden
        // otherwise (Settings rows that depend on another setting, ai/ui-rules.md).
        if picked == DOWNLOAD_PROXY_CUSTOM
            && search.row_visible(DOWNLOADS_SECTION, DOWNLOAD_PROXY_URL)
        {
            rows.push(text_field_with_save(
                self,
                p,
                DOWNLOAD_PROXY_URL,
                RowSpec::new("Proxy address")
                    .description("Every download goes through it, even when NO_PROXY lists GitHub.")
                    .dependent()
                    .keyed(&values, DOWNLOAD_PROXY_URL),
                Some(reset_key::<Self>(DOWNLOAD_PROXY_URL)),
                &values.string(DOWNLOAD_PROXY_URL),
                Some("http://127.0.0.1:3067"),
                window,
                cx,
            ));
        }
        settings_section(p, "Downloads", None, None, rows).map(|section| section.into_any_element())
    }
}
