//! Settings > Updates > This version: What's New again after its button is gone, and Downgrade, for
//! this computer only.
//!
//! CDXC:Updates 2026-12-30 DECISION:
//! User: What's New and Downgrade are always here, also after the bar's button is gone. Downgrade opens the same window as from What's New (the report first, then the version), which replaces the Go back row and its own confirm of 2026-11-17: there is one way to an older version, and it asks what is wrong. The app sends `updatesState.thisApp` (app/updates/mod.rs); a computer that can't go back by itself (a build of one's own) gets the GitHub page with every older version.
//! SEE-ALSO: app/whats_new_lifecycle.rs, app/downgrade_lifecycle.rs.
use super::super::super::super::native_modal_kit::*;
use super::super::super::fields::{
    ButtonSize, ButtonVariant, settings_button_sized, settings_list_item_wrapped, settings_section,
};
use super::super::super::palette::SettingsPalette;
use super::UpdatesTab;
use gpui::{AnyElement, Context, IntoElement, ParentElement as _, SharedString, Styled as _, div};
use serde_json::{Value, json};

/// Where every older version can be downloaded.
pub(super) const RELEASES_URL: &str = "https://github.com/maddada/Ghostex/releases";

impl UpdatesTab {
    pub(super) fn this_version_section(
        &mut self,
        p: &SettingsPalette,
        payload: Option<&Value>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        // The section stands from the first frame (still.rs). Until the app has answered it offers
        // Downgrade, which every released version can do.
        let app = payload.map(|payload| &payload["thisApp"]);
        let version = match app {
            Some(app) => app["version"].as_str()?.to_string(),
            None => env!("GHOSTEX_BUILD_MARKETING_VERSION").to_string(),
        };
        let button = |id: &'static str,
                      label: &'static str,
                      op: &'static str,
                      cx: &mut Context<Self>| {
            settings_button_sized(
                p,
                id,
                label,
                None,
                ButtonVariant::Default,
                ButtonSize::Sm,
                false,
                None,
                move |tab: &mut Self, _, cx| tab.post(json!({ "type": "updates", "op": op }), cx),
                cx,
            )
        };
        let mut rows = vec![settings_list_item_wrapped(
            p,
            div().child(ghostex_i18n::tr("What's New")),
            muted(
                p,
                ghostex_i18n::tr_args(
                    "What {version} brought, with pictures and the full changelog.",
                    &[("version", &version)],
                ),
            ),
            Some(button("updates-whats-new", "Open", "whatsNew", cx)),
        )];
        rows.push(if app.is_none_or(|app| app["canDowngrade"] == true) {
            settings_list_item_wrapped(
                p,
                div().child(ghostex_i18n::tr("Downgrade")),
                muted(
                    p,
                    "Go back to an older version when this one isn't working right. Your chats and projects stay.",
                ),
                Some(button("updates-downgrade", "Downgrade…", "downgrade", cx)),
            )
        } else {
            settings_list_item_wrapped(
                p,
                div().child(ghostex_i18n::tr("Older versions")),
                muted(
                    p,
                    "Every earlier version of Ghostex can be downloaded from GitHub.",
                ),
                Some(settings_button_sized(
                    p,
                    "updates-older-versions",
                    "Open GitHub",
                    None,
                    ButtonVariant::Default,
                    ButtonSize::Sm,
                    false,
                    None,
                    |_: &mut Self, _, cx| cx.open_url(RELEASES_URL),
                    cx,
                )),
            )
        });
        settings_section(p, "This version", None, None, rows).map(IntoElement::into_any_element)
    }
}

pub(super) fn muted(p: &SettingsPalette, text: impl Into<SharedString>) -> AnyElement {
    div()
        .whitespace_normal()
        .text_color(hsla(p.muted))
        .child(tr_text(text))
        .into_any_element()
}
