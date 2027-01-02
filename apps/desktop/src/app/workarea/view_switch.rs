//! What turns a view off and on, wherever its x is: a card of `Open a view` (render/view_cards.rs)
//! or a row of New pane's menu in Ghostex Flow (islands/new_pane_menu.rs).
//!
//! CDXC:Workarea 2026-12-28 DECISION:
//! User, of the menu of New pane and of `Open a view`: "have x button i need to click twice to disable a view / and at the bottom we need to show item called "Views" like we do in rail we show "Extensions" there". The x moves the view's own switch, the one in Settings > Extensions > Views, so the view goes from every project on this computer, in Ghostex Flow and in Classic, and nothing is deleted. A pane that has it open keeps it until it is closed, also after a restart (`in_own_pane` in view_visibility.rs). An extension stays only as the page that is loaded, so not after a restart; turning off one with a server of its own ends that server, and Undo loads the page again. Chat has no switch.

use gpui::Context;
use serde_json::Value;

use crate::GhostexGpuiApp;
use crate::app::helpers::titlebar::mode_switcher::{
    gpui_custom_view, titlebar_mode_view_tab_hidden_settings_key,
};
use crate::app::model::titlebar_mode::*;
use crate::app::render::view_picker::pane_choice_label;
use crate::app::window::toast::{
    GPUI_APP_TOAST_DEFAULT_DURATION_MS, GpuiAppToast, GpuiAppToastLevel,
};
use crate::shared_settings;

pub(crate) enum ViewSwitch {
    /// A built-in view or website: the setting that hides it.
    Setting(&'static str),
    /// One the user added.
    Custom(ExtensionId),
    /// An installed extension's: the extension's own.
    Extension(ExtensionId),
}

impl ViewSwitch {
    /// None for what is always there.
    pub(crate) fn of(mode: TitlebarMode) -> Option<Self> {
        if let Some(key) = titlebar_mode_view_tab_hidden_settings_key(mode) {
            return Some(Self::Setting(key));
        }
        let TitlebarMode::Extension(id) = mode else {
            return None;
        };
        Some(match gpui_custom_view(id) {
            Some(_) => Self::Custom(id),
            None => Self::Extension(id),
        })
    }
}

/// What the x of the view says its second click does.
pub(crate) fn view_turn_off_hint(mode: TitlebarMode) -> &'static str {
    match (ViewSwitch::of(mode), mode) {
        (Some(ViewSwitch::Extension(_)), _) => {
            "Click twice to turn this extension off. Nothing is deleted."
        }
        (_, TitlebarMode::Automate) => "Click twice to turn it off. Your automations keep running.",
        _ => "Click twice to turn it off. Nothing is deleted.",
    }
}

impl GhostexGpuiApp {
    /// The second click on the x of a view. Its notice says where it comes back, with Undo.
    pub(crate) fn turn_view_off(&mut self, mode: TitlebarMode, cx: &mut Context<Self>) {
        // Its name comes from the extension or view that is about to go.
        let name = pane_choice_label(mode);
        if ViewSwitch::of(mode).is_none() || !self.set_view_on(mode, false, cx) {
            return;
        }
        // The page the last row of both lists opens.
        let comes_back = ghostex_i18n::tr("Turn it on again under Views.");
        self.show_undo_notice(
            ghostex_i18n::tr_args("{name} turned off", &[("name", &name)]),
            Some(comes_back.to_string()),
            move |app, cx| _ = app.set_view_on(mode, true, cx),
            cx,
        );
    }

    /// Returns whether the view is that now.
    fn set_view_on(&mut self, mode: TitlebarMode, on: bool, cx: &mut Context<Self>) -> bool {
        let saved = match ViewSwitch::of(mode) {
            None => return false,
            Some(ViewSwitch::Setting(_)) => {
                self.set_project_workarea_titlebar_mode_hidden(mode, !on, cx)
            }
            Some(ViewSwitch::Custom(id)) => self.set_custom_view_on(id, on, cx),
            Some(ViewSwitch::Extension(id)) => {
                self.set_rail_extension_on(id.as_str(), on, cx);
                Ok(())
            }
        };
        if let Err(error) = &saved {
            let toast = GpuiAppToast {
                id: "view-switch-failed".to_string(),
                level: GpuiAppToastLevel::from_raw(Some("error")),
                title: error.clone(),
                description: None,
                copy_text: None,
                action: None,
                loading: false,
                persistent: false,
                duration_ms: GPUI_APP_TOAST_DEFAULT_DURATION_MS,
                epoch: 0,
            };
            self.upsert_gpui_app_toast(toast, cx);
        }
        self.refresh_new_pane_menu(cx);
        cx.notify();
        saved.is_ok()
    }

    fn set_custom_view_on(
        &mut self,
        id: ExtensionId,
        on: bool,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let mut settings = shared_settings::shared_sidebar_settings_snapshot()
            .object()
            .clone();
        let views = settings.get_mut("customViews");
        let mut views = views.and_then(Value::as_array_mut).into_iter().flatten();
        let Some(view) = views.find(|view| view["id"] == id.as_str()) else {
            return Err("That view is not there any more.".to_string());
        };
        view["enabled"] = on.into();
        shared_settings::write_shared_sidebar_settings_object(settings)
            .map_err(|error| format!("Could not save this view's switch: {error:?}"))?;
        self.move_off_view_hidden_just_now(cx);
        self.refresh_gpui_plugins_modal(cx);
        Ok(())
    }
}
