//! The Claude view: a built-in view with a fixed tab identity that loads claude.ai. It needs no
//! project, so the same page opens from every project.
//!
//! CDXC:Extensions 2026-10-25 DECISION:
//! User: claude.ai in Ghostex "has to be built in extension", not an external Ghostex extension. The view is listed beside Storybook and the project websites as a built-in view (helpers/titlebar/mode_switcher.rs) and exists only while the Claude switch on Settings > Extensions is on (`claudeWebHidden`, packages/settings-catalog/src/data/official_extensions.rs).

use crate::app::helpers::titlebar::mode_switcher::*;
use crate::app::model::titlebar_mode::*;
use crate::shared_settings;
use serde_json::json;

const CLAUDE_WEB_URL: &str = "https://claude.ai/";

/// Whether the Claude built-in extension is on.
pub(crate) fn claude_web_enabled() -> bool {
    shared_settings::shared_sidebar_settings_snapshot().claude_web_enabled()
}

pub(crate) fn claude_web_view_id() -> ExtensionId {
    ExtensionId::new(CLAUDE_WEB_VIEW_ID).expect("built-in view ID")
}

/// The view as the built-in view list carries it. A URL view without a `source`, so every project
/// can show it.
pub(crate) fn claude_web_view() -> GpuiCustomView {
    GpuiCustomView {
        id: claude_web_view_id(),
        title: "Claude".into(),
        enabled: claude_web_enabled(),
        url: CLAUDE_WEB_URL.into(),
        definition: json!({"id": CLAUDE_WEB_VIEW_ID, "name": "Claude", "availability": "all"}),
    }
}

/// What the Grok page opens on when its start page setting is empty or not a web address.
pub(crate) const GROK_WEB_FALLBACK_URL: &str = "https://grok.com/";

/// The Grok start page (`grokWebStartPage`, Settings > Grok Bot Embed): any http or https
/// address, else grok.com.
///
/// CDXC:Extensions 2026-11-09 DECISION:
/// User: "that url is mine but it should open grok.com usually please". The page opens grok.com unless the user puts a page of their own here (one of their Grok bots, say); a typo or a cleared box falls back to grok.com rather than a blank or broken page.
pub(crate) fn grok_web_start_page(saved: Option<&str>) -> String {
    saved
        .map(str::trim)
        .and_then(|text| url::Url::parse(text).ok())
        .filter(|url| matches!(url.scheme(), "http" | "https") && url.host_str().is_some())
        .map(String::from)
        .unwrap_or_else(|| GROK_WEB_FALLBACK_URL.to_string())
}

/// The Grok view as the built-in view list carries it, opening on the start page.
pub(crate) fn grok_web_view() -> GpuiCustomView {
    let settings = shared_settings::shared_sidebar_settings_snapshot();
    let start = grok_web_start_page(
        settings
            .object()
            .get("grokWebStartPage")
            .and_then(serde_json::Value::as_str),
    );
    GpuiCustomView {
        id: ExtensionId::new(GROK_WEB_VIEW_ID).expect("built-in view ID"),
        title: "Grok Bot".into(),
        enabled: settings.grok_web_enabled(),
        url: start,
        definition: json!({"id": GROK_WEB_VIEW_ID, "name": "Grok Bot", "availability": "all"}),
    }
}

/// Codex Web's shared browser profile, used while no Codex account is saved (each saved account
/// has its own, claude_web/codex.rs). Never a Codex CLI login or the workspace's browsing data.
pub(crate) const CODEX_WEB_PROFILE: &str = "workspace-codex-web";

/// Where the Codex Web page opens, and where Sign out of ChatGPT sends it back to.
pub(crate) const CODEX_WEB_URL: &str = "https://chatgpt.com/codex/";

/// The Codex web workspace is the same built-in view in every project.
pub(crate) fn codex_web_view() -> GpuiCustomView {
    let place = super::place::WebPlace::Codex;
    GpuiCustomView {
        id: place.view_id(),
        title: place.title().into(),
        enabled: place.enabled(),
        url: CODEX_WEB_URL.into(),
        definition: json!({"id": CODEX_WEB_VIEW_ID, "name": place.title(), "availability": "all"}),
    }
}

/// Hermes Web's browser profile: its sign-in to the local gateway, never the workspace's browsing
/// data. Hermes picks its own profiles inside the page.
pub(crate) const HERMES_WEB_PROFILE: &str = "workspace-hermes-web";

/// Where the Hermes Web page opens: the Hermes gateway's default local address. The saved view
/// holds only this, never a sign-in link (claude_web/hermes.rs).
pub(crate) const HERMES_WEB_URL: &str = "http://127.0.0.1:9120/";

/// The Hermes web workspace is the same built-in view in every project (CDXC:Extensions
/// 2026-12-13 in packages/settings-catalog/src/data/official_extensions.rs).
pub(crate) fn hermes_web_view() -> GpuiCustomView {
    let place = super::place::WebPlace::Hermes;
    GpuiCustomView {
        id: place.view_id(),
        title: place.title().into(),
        enabled: place.enabled(),
        url: HERMES_WEB_URL.into(),
        definition: json!({"id": HERMES_WEB_VIEW_ID, "name": place.title(), "availability": "all"}),
    }
}
