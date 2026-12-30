//! Asks at the app's start how long the Settings pages are that were never opened on this computer
//! (window/settings_modal/first_shapes.rs says which, and why).
use std::rc::Rc;
use std::time::Duration;

use gpui::{AppContext as _, AsyncApp, Context, Entity, WeakEntity};
use serde_json::json;

use crate::GhostexGpuiApp;
use crate::app::helpers::board_gxserver::gxserver_health_and_daemon::gpui_gxserver_rpc_result;
use crate::app::window::settings_modal::first_shapes::{Answered, FIRST_READS};
use crate::app::window::settings_modal::model::{SettingsModalHost, SettingsOpenRequest};
use crate::app::window::settings_modal::palette::SettingsPalette;
use crate::app::window::settings_modal::restore::OpenFormMemory;
use crate::app::window::settings_modal::store::SettingsStore;
use crate::app::workspace_windows::other_workspace_window_apps;

/// The app has more important things to do right after its start.
const AFTER_START: Duration = Duration::from_secs(5);
const BETWEEN_PAGES: Duration = Duration::from_secs(1);
/// How often it looks whether Settings was closed.
const WHILE_SETTINGS_IS_OPEN: Duration = Duration::from_secs(10);
const TIMEOUT: Duration = Duration::from_secs(60);

/// Asks for every page nothing is known of yet, one after the other.
pub(super) async fn read_first_shapes(app: &WeakEntity<GhostexGpuiApp>, cx: &mut AsyncApp) {
    let background = cx.background_executor().clone();
    background.timer(AFTER_START).await;
    let wanted = with_quiet_settings(app, cx, |store| {
        let reads = FIRST_READS.iter().filter(|read| read.wanted(store));
        reads.collect::<Vec<_>>()
    });
    let wanted = wanted.await.unwrap_or_default();
    for read in wanted {
        background.timer(BETWEEN_PAGES).await;
        // Another page may have given the same, or Settings was open and the page was visited.
        match with_quiet_settings(app, cx, |store| read.wanted(store)).await {
            Some(true) => {}
            Some(false) => continue,
            None => return,
        }
        let next = read.next;
        let answers = background.spawn(async move {
            let mut answered: Vec<Answered> = Vec::new();
            while let Some((path, params)) = next(&answered) {
                let answer = gpui_gxserver_rpc_result(path, &params, TIMEOUT).ok()?;
                answered.push((path, params, Some(answer)));
            }
            Some(answered)
        });
        let Some(answered) = answers.await else {
            continue;
        };
        let kept = with_quiet_settings(app, cx, |store| {
            store.keep_first_shape((read.shape)(store, &answered))
        });
        let Some(memory) = kept.await else {
            return;
        };
        if let Some(memory) = memory {
            let _ = app.update(cx, |app, cx| {
                app.handle_gpui_app_modal_update_settings_patch_message(
                    &json!({
                        "patch": { "settingsModalNavigation": memory },
                        "source": "settings:navigation",
                        "type": "updateSettingsPatch",
                    }),
                    cx,
                );
            });
        }
    }
}

/// `act` on the settings as they are now, once no Settings window is open: an open one shows its
/// skeletons and saves what its pages remember itself. `None` when the app window is gone.
async fn with_quiet_settings<R>(
    app: &WeakEntity<GhostexGpuiApp>,
    cx: &mut AsyncApp,
    act: impl FnOnce(&SettingsStore) -> R,
) -> Option<R> {
    loop {
        let store = app.update(cx, |app, cx| app.quiet_settings(cx)).ok()?;
        if let Some(store) = store {
            return app.update(cx, |_, cx| act(store.read(cx))).ok();
        }
        let background = cx.background_executor().clone();
        background.timer(WHILE_SETTINGS_IS_OPEN).await;
    }
}

impl GhostexGpuiApp {
    /// The settings and projects in a store that no window draws and that saves nothing. `None`
    /// while a Settings window is open or the projects aren't read yet.
    fn quiet_settings(&self, cx: &mut Context<Self>) -> Option<Entity<SettingsStore>> {
        let others = other_workspace_window_apps(cx.entity_id());
        if self.settings_window.is_some()
            || (others.iter()).any(|other| other.read(cx).settings_window.is_some())
        {
            return None;
        }
        let hydrate = self.app_modal_gxserver_hydrate.as_ref()?;
        let state = self.gpui_app_modal_sidebar_state_message_for_hydrate(hydrate);
        let palette = SettingsPalette::resolve(&self.gpui_native_panel_palette());
        let host: SettingsModalHost = Rc::new(|_, _| {});
        // Drawn by the app: it changes nothing about where Settings reopens.
        let request = SettingsOpenRequest {
            drawn_by_app: true,
            ..Default::default()
        };
        let forms = OpenFormMemory::default();
        Some(cx.new(|_| SettingsStore::new(host, palette, request, state, forms)))
    }
}
