//! Settings > Updates > This version: What's New again after its button is gone, and Downgrade, for
//! this computer only.
//!
//! CDXC:Updates 2026-12-30 DECISION:
//! User: What's New and Downgrade are always here, also after the bar's button is gone. Downgrade opens the same window as from What's New (the report first, then the version), which replaces the Go back row and its own confirm of 2026-11-17: there is one way to an older version, and it asks what is wrong. The app sends `updatesState.thisApp` (app/updates/mod.rs); a computer that can't go back by itself (a build of one's own) gets the GitHub page with every older version. Only which of the two it is waits for the app's answer.
//! SEE-ALSO: app/whats_new_lifecycle.rs, app/downgrade_lifecycle.rs.
use super::super::super::super::native_modal_kit::*;
use super::super::super::fields::{
    ButtonSize, ButtonVariant, explained, settings_button_sized, settings_list_item,
    settings_section, skeleton, waiting_words,
};
use super::super::super::palette::SettingsPalette;
use super::UpdatesTab;
use super::still::DOWNGRADES;
use gpui::{AnyElement, Context, IntoElement, ParentElement as _, SharedString, Styled as _, div};
use serde_json::{Value, json};

/// Where every older version can be downloaded.
pub(super) const RELEASES_URL: &str = "https://github.com/maddada/Ghostex/releases";

const THIS_VERSION: &str = env!("GHOSTEX_BUILD_MARKETING_VERSION");

impl UpdatesTab {
    pub(super) fn this_version_section(
        &mut self,
        p: &SettingsPalette,
        payload: Option<&Value>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let older_versions = match payload {
            Some(payload) => {
                let downgrades = payload["thisApp"]["canDowngrade"].as_bool()?;
                let (name, about, button) = older_versions(p, downgrades, cx);
                let name = explained(p, "updates-older-versions", name, about);
                settings_list_item(p, None, None, name, None, Some(button))
            }
            None => {
                let downgrades = self.store.read(cx).skeleton_rows(DOWNGRADES, 1) > 0;
                let (name, about, button) = older_versions(p, downgrades, cx);
                let name = explained(p, "updates-older-versions", name, about);
                settings_list_item(
                    p,
                    None,
                    None,
                    waiting_words(p, div().child(name), 84.0, 18.9),
                    None,
                    Some(skeleton(p, button).into_any_element()),
                )
            }
        };
        let whats_new = settings_list_item(
            p,
            None,
            None,
            explained(
                p,
                "updates-whats-new",
                "What's New",
                ghostex_i18n::tr_args(
                    "What {version} brought, with pictures and the full changelog.",
                    &[("version", &THIS_VERSION)],
                ),
            ),
            None,
            Some(op_button(p, "updates-whats-new", "Open", "whatsNew", cx)),
        );
        let rows = vec![whats_new, older_versions];
        settings_section(p, "This version", None, None, rows).map(IntoElement::into_any_element)
    }
}

/// The name, the text and the button of the row about older versions.
fn older_versions(
    p: &SettingsPalette,
    downgrades: bool,
    cx: &mut Context<UpdatesTab>,
) -> (&'static str, &'static str, AnyElement) {
    if downgrades {
        return (
            "Downgrade",
            "Go back to an older version when this one isn't working right. Your chats and projects stay.",
            op_button(p, "updates-downgrade", "Downgrade…", "downgrade", cx),
        );
    }
    let button = settings_button_sized(
        p,
        "updates-older-versions",
        "Open GitHub",
        None,
        ButtonVariant::Default,
        ButtonSize::Sm,
        false,
        None,
        |_: &mut UpdatesTab, _, cx| cx.open_url(RELEASES_URL),
        cx,
    );
    (
        "Older versions",
        "Every earlier version of Ghostex can be downloaded from GitHub.",
        button,
    )
}

/// A button that has the app do `op`.
fn op_button(
    p: &SettingsPalette,
    id: &'static str,
    label: &'static str,
    op: &'static str,
    cx: &mut Context<UpdatesTab>,
) -> AnyElement {
    settings_button_sized(
        p,
        id,
        label,
        None,
        ButtonVariant::Default,
        ButtonSize::Sm,
        false,
        None,
        move |tab: &mut UpdatesTab, _, cx| tab.post(json!({ "type": "updates", "op": op }), cx),
        cx,
    )
}

pub(super) fn muted(p: &SettingsPalette, text: impl Into<SharedString>) -> AnyElement {
    div()
        .whitespace_normal()
        .text_color(hsla(p.muted))
        .child(tr_text(text))
        .into_any_element()
}
