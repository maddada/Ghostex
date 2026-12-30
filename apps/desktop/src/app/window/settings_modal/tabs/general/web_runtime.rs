//! The Chromium runtime (CEF) row of the Browser page (its Web runtime section): status, Reinstall,
//! Uninstall behind a confirm dialog, Install once it is uninstalled, and the undo while a change
//! waits for the next launch. The runtime installs on its own (CDXC:CefRuntime 2026-12-03 in
//! app/helpers/web_runtime.rs) until the user uninstalls it here (CDXC:CefRuntime 2026-12-08 in
//! app/helpers/web_runtime_removed.rs).
//!
//! CDXC:CefRuntime 2026-10-29 DECISION:
//! User: "A small row in Settings > Integrations". The web runtime left the Extensions store, so
//! its management lives here as one compact row beside the Tools, in the Embedded browser section (tool_sections.rs); it installs from the first view
//! that needs it too (CDXC:CefRuntime 2026-09-28 in app/helpers/web_runtime.rs). The status comes
//! from plugins_modal.rs (`pluginSettingsStatus`); the actions are its `reinstallPlugin`,
//! `uninstallPlugin` and `cancelPluginChange` handlers (delayed_send/app_modal_sidebar_command/
//! settings_tools.rs).
//! CDXC:Settings 2026-11-26: the row moved from Integrations > Embedded browser to Settings >
//! Browser (CDXC:Settings 2026-11-26 at `SettingsTabId::RAIL_ORDER` in model.rs); Integrations keeps
//! a line pointing here.
use super::super::super::fields::{
    ButtonVariant, ListItemStatus, SettingsDialogSpec, SizedButtonSize, SizedButtonVariant,
    dialog_footer, full_value_tooltip, is_long_value, settings_button, settings_dialog,
    settings_icon, settings_list_item, settings_sized_button, settings_square_button,
    short_version,
};
use super::super::super::palette::SettingsPalette;
use super::super::super::store::post_store_message;
use super::GeneralTab;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    Styled as _, Window, div, px,
};
use gpui_component::h_flex;
use serde_json::{Value, json};

const ICON_DEVICE_DESKTOP: &str = "modals/settings/device-desktop.svg";
const ICON_REFRESH: &str = "modals/settings/refresh.svg";
const ICON_TRASH: &str = "modals/settings/trash.svg";
const ICON_DOWNLOAD: &str = "modals/settings/download.svg";

/// CDXC:CefRuntime 2026-12-08 DECISION:
/// User (on the Uninstall the built-in browser page, pointing at Browser pages: Beside the views / In their own row): "please adjust settings when chromium is uninstalled. this one doesn't make sense". While the built-in browser is uninstalled these rows leave Settings and its search (store.rs `refresh_search`), as a dependent row does while its parent is off: hidden, never greyed out. They are the rest of the Browser page (so it shows only this Web runtime row with its Install button), the Permissions page's Open preview pages in the Browser, the Grok Bot page settings and the VS Code view's Editor rows. Customize's Browser, VS Code and website view cards hide too (extensions/mod.rs `official_gate_open`).
pub(crate) const BUILT_IN_BROWSER_SETTING_KEYS: &[&str] = &[
    ghostex_settings_catalog::help::AGENT_PAGES_OPEN_WITHOUT_ASKING_SETTING,
    "agentPreviewBrowser",
    "webLinkOpenTarget",
    "sessionLinkOpenTarget",
    "browserPagesInViewRow",
    "reloadBrowserTabsOnStartup",
    "autoSleepBrowserIdleMinutes",
    "browserSignins",
    "browserSitePermissions",
    "browserProfilesList",
    "browserProfileDelete",
    "permissionsOpenPages",
    "grokWebStartPage",
    "grokWebLogins",
    "codeServerLinkVscodeUserConfig",
    "codeServerUseVscodeInsidersUserConfig",
    "codeServerNewWindowsAsTabs",
];

/// The user uninstalled the built-in browser and has not installed it again.
pub(crate) fn built_in_browser_removed() -> bool {
    crate::app::helpers::web_runtime_removed::web_runtime_removed()
}

pub(crate) const TITLE: &str = "Chromium runtime (CEF)";
pub(crate) const DESCRIPTION: &str = "The web runtime behind the Browser, the VS Code view, website and extension views, Live pages and HTML files in Files. Ghostex installs it and keeps it up to date on its own until you uninstall it here.";

/// The row's detail line: the status label, the version, a change waiting for the next launch, and
/// the last error.
/// How it stands with a part Ghostex downloads (plugins_modal.rs), in the app's language.
pub(crate) fn component_status(label: &str) -> &str {
    match label {
        "Install failed" => ghostex_i18n::tr("Install failed"),
        "Restart required" => ghostex_i18n::tr("Restart required"),
        "Uninstalled" => ghostex_i18n::tr("Uninstalled"),
        "Verifying…" => ghostex_i18n::tr("Verifying…"),
        "Finishing…" => ghostex_i18n::tr("Finishing…"),
        // Installed, Not installed, Checking…, Downloading…, Installing…: other pages say them too.
        other => ghostex_i18n::tr(other),
    }
}

fn detail(runtime: &Value) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(label) = runtime["statusLabel"]
        .as_str()
        .filter(|label| !label.is_empty())
    {
        parts.push(component_status(label).to_string());
    }
    // A build string shows as its version number; the whole one is on hover (long_value.rs).
    if let Some(version) = runtime["version"].as_str().and_then(short_version) {
        parts.push(format!("v{version}"));
    }
    match runtime["pendingChange"].as_str() {
        Some("uninstall") => parts.push(
            ghostex_i18n::tr(
                "Removed when Ghostex next starts; links already open in your default browser",
            )
            .to_string(),
        ),
        Some("reinstall") => {
            parts.push(ghostex_i18n::tr("Reinstalled when Ghostex next starts").to_string())
        }
        _ if runtime["removed"].as_bool() == Some(true) => {
            parts.push(ghostex_i18n::tr("Links open in your default browser").to_string())
        }
        _ => {}
    }
    if let Some(error) = runtime["errorMessage"]
        .as_str()
        .filter(|error| !error.is_empty())
    {
        parts.push(error.to_string());
    }
    parts.join(" · ")
}

impl GeneralTab {
    /// The component status is read when the Browser page opens without one.
    pub(super) fn request_web_runtime_status_if_missing(&mut self, cx: &mut Context<Self>) {
        if self
            .store
            .read(cx)
            .host_payload("pluginSettingsStatus")
            .is_none()
        {
            self.post_web_runtime_message(json!({ "type": "requestPluginSettingsStatus" }), cx);
        }
    }

    fn post_web_runtime_message(&mut self, message: Value, cx: &mut Context<Self>) {
        post_store_message(&self.store, message, cx);
    }

    /// The web runtime lives on this computer, so another machine's page has no row for it.
    pub(super) fn web_runtime_status_row(
        &mut self,
        p: &SettingsPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let runtime = self
            .store
            .read(cx)
            .host_payload("pluginSettingsStatus")
            .and_then(|status| status["plugins"].as_array())
            .and_then(|plugins| plugins.iter().find(|plugin| plugin["id"] == "cef"))
            .cloned();
        match runtime {
            // The neutral dot keeps the row on its neighbours' columns while the status loads.
            None => settings_list_item(
                p,
                Some(ListItemStatus::Neutral),
                Some(settings_icon(ICON_DEVICE_DESKTOP, 17.0, p.muted).into_any_element()),
                TITLE,
                Some(
                    div()
                        .child(ghostex_i18n::tr("Checking what is installed…"))
                        .into_any_element(),
                ),
                None,
            ),
            Some(runtime) => self.web_runtime_row(p, &runtime, cx),
        }
    }

    fn web_runtime_row(
        &mut self,
        p: &SettingsPalette,
        runtime: &Value,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let status = runtime["status"].as_str();
        let busy =
            status.is_some_and(|status| !matches!(status, "installed" | "notInstalled" | "failed"));
        let available = runtime["canReinstall"].as_bool() == Some(true);
        let unavailable: SharedString = if busy {
            ghostex_i18n::tr_args("{name} is being installed.", &[("name", &TITLE)]).into()
        } else {
            "This build does not provide a reinstallable remote component.".into()
        };
        let mut controls: Vec<AnyElement> = Vec::new();
        // A change waiting for the next launch offers only its undo (app/helpers/web_runtime_pending.rs).
        if let Some(change) = runtime["pendingChange"].as_str() {
            controls.push(settings_sized_button(
                p,
                "browser-web-runtime-cancel-change",
                if change == "reinstall" {
                    "Cancel reinstall"
                } else {
                    "Keep installed"
                },
                None,
                None,
                SizedButtonVariant::Outline,
                SizedButtonSize::Xs,
                false,
                None,
                |page: &mut Self, _window, cx| {
                    page.post_web_runtime_message(
                        json!({ "pluginId": "cef", "type": "cancelPluginChange" }),
                        cx,
                    )
                },
                cx,
            ));
        } else if status == Some("notInstalled") && runtime["removed"].as_bool() == Some(true) {
            // Uninstalled by the user: nothing downloads it until they install it again here.
            controls.push(settings_sized_button(
                p,
                "browser-web-runtime-install",
                "Install",
                Some(ICON_DOWNLOAD),
                None,
                SizedButtonVariant::Outline,
                SizedButtonSize::Xs,
                !available,
                Some(unavailable.clone()),
                |page: &mut Self, _window, cx| {
                    page.post_web_runtime_message(
                        json!({ "pluginId": "cef", "type": "reinstallPlugin" }),
                        cx,
                    )
                },
                cx,
            ));
        } else if status != Some("notInstalled") {
            controls.push(settings_square_button(
                p,
                "browser-web-runtime-reinstall",
                ICON_REFRESH,
                None,
                SizedButtonVariant::Ghost,
                32.0,
                Some(ghostex_i18n::tr_args("Reinstall {name}", &[("name", &TITLE)]).into()),
                busy || !available,
                Some(unavailable),
                |page: &mut Self, _window, cx| {
                    page.post_web_runtime_message(
                        json!({ "pluginId": "cef", "type": "reinstallPlugin" }),
                        cx,
                    )
                },
                cx,
            ));
            if runtime["canUninstall"].as_bool() == Some(true) {
                controls.push(settings_square_button(
                    p,
                    "browser-web-runtime-uninstall",
                    ICON_TRASH,
                    None,
                    SizedButtonVariant::Ghost,
                    32.0,
                    Some(ghostex_i18n::tr_args("Uninstall {name}", &[("name", &TITLE)]).into()),
                    busy,
                    Some(
                        ghostex_i18n::tr_args("{name} is being installed.", &[("name", &TITLE)])
                            .into(),
                    ),
                    |page: &mut Self, window, cx| {
                        let focus = cx.focus_handle();
                        focus.focus(window, cx);
                        page.web_runtime_uninstall_confirm = Some(focus);
                        cx.notify();
                    },
                    cx,
                ));
            }
        }
        let list_status = match status {
            Some("installed") => ListItemStatus::Success,
            Some("failed") => ListItemStatus::Warning,
            _ => ListItemStatus::Neutral,
        };
        settings_list_item(
            p,
            Some(list_status),
            Some(settings_icon(ICON_DEVICE_DESKTOP, 17.0, p.muted).into_any_element()),
            TITLE,
            Some(
                match runtime["version"]
                    .as_str()
                    .filter(|version| is_long_value(version))
                {
                    Some(version) => full_value_tooltip(
                        div().id("cef-runtime-detail").child(detail(runtime)),
                        ghostex_i18n::tr_args("Version {version}", &[("version", &version)]),
                    )
                    .into_any_element(),
                    None => div().child(detail(runtime)).into_any_element(),
                },
            ),
            Some(
                h_flex()
                    .items_center()
                    .gap(px(8.0))
                    .children(controls)
                    .into_any_element(),
            ),
        )
    }
}

impl GeneralTab {
    /// The Uninstall button's confirm dialog: what stops working, where links go, and that it can
    /// be installed again from the same row.
    pub(super) fn web_runtime_uninstall_dialog(
        &mut self,
        p: &SettingsPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let focus = self.web_runtime_uninstall_confirm.clone()?;
        let at_next_launch = self
            .store
            .read(cx)
            .host_payload("pluginSettingsStatus")
            .and_then(|status| status["plugins"].as_array())
            .and_then(|plugins| plugins.iter().find(|plugin| plugin["id"] == "cef"))
            .is_some_and(|runtime| runtime["removesAtNextLaunch"].as_bool() == Some(true));
        let p = &p.nested_dialog();
        let cancel = settings_button(
            p,
            "browser-web-runtime-uninstall-cancel",
            "Cancel",
            None,
            ButtonVariant::Outline,
            false,
            None,
            |page: &mut Self, _window, cx| {
                page.web_runtime_uninstall_confirm = None;
                cx.notify();
            },
            cx,
        );
        let confirm = settings_button(
            p,
            "browser-web-runtime-uninstall-confirm",
            "Uninstall",
            None,
            ButtonVariant::DestructiveDialog,
            false,
            None,
            |page: &mut Self, _window, cx| {
                page.web_runtime_uninstall_confirm = None;
                page.post_web_runtime_message(
                    json!({ "pluginId": "cef", "type": "uninstallPlugin" }),
                    cx,
                );
            },
            cx,
        );
        let description = if at_next_launch {
            "The Browser, Live pages in Ghostex, the VS Code view and extension views stop working, and links open in your default browser from now on. Its files and Browser sign-ins are removed when Ghostex next starts. You can install it again here."
        } else {
            "The Browser, Live pages in Ghostex, the VS Code view and extension views stop working, and links open in your default browser. Its files and Browser sign-ins are removed now. You can install it again here."
        };
        Some(settings_dialog(
            p,
            SettingsDialogSpec::new(
                "browser-web-runtime-uninstall-dialog",
                ghostex_i18n::tr("Uninstall the built-in browser?").to_string(),
            )
            .width(420.0)
            .spacing(20.0, 16.0)
            .description(div().child(ghostex_i18n::tr(description).to_string())),
            Vec::new(),
            Some(dialog_footer(vec![cancel, confirm])),
            Some(&focus),
            |page: &mut Self, _window, cx| {
                page.web_runtime_uninstall_confirm = None;
                cx.notify();
            },
            window,
            cx,
        ))
    }
}
