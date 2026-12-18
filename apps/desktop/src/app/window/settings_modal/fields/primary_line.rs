//! The "From <primary>" line under a Settings row whose setting follows the primary computer
//! (CDXC:SettingsSync 2026-12-05 in gx-core settings_sync/primary.rs). Which settings follow and
//! the primary's name come from gxserver's `/api/readSettingsSync` (`primary.followedSettings`),
//! read when Settings opens, when sync changes something and whenever the Sync page reads it.
//! Nothing shows on the primary itself or while no primary is set.

use std::collections::HashSet;
use std::time::Duration;

use gpui::{App, Entity, Global, SharedString};
use serde_json::{Value, json};

use super::super::store::{SettingsStore, store_gxserver_rpc};

#[derive(Default)]
struct FollowedByPrimary {
    name: SharedString,
    settings: HashSet<String>,
}

impl Global for FollowedByPrimary {}

/// The main computer (Settings > Sync > Main computer): its name and whether it is this one.
#[derive(Default, Clone)]
pub(crate) struct MainComputer {
    pub(crate) name: SharedString,
    pub(crate) this_computer: bool,
}

impl Global for MainComputer {}

/// The main computer, or `None` while none is set (Copy from <main>, tabs/coordinators/copy_from.rs).
pub(crate) fn main_computer(cx: &App) -> Option<MainComputer> {
    cx.try_global::<MainComputer>()
        .filter(|main| !main.name.is_empty())
        .cloned()
}

/// Keeps what a `/api/readSettingsSync` answer says follows the primary.
pub(crate) fn remember_followed_settings(status: &Value, cx: &mut App) {
    let main = status
        .get("primary")
        .map(|primary| MainComputer {
            name: primary
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
                .into(),
            this_computer: primary.get("thisComputer").and_then(Value::as_bool) == Some(true),
        })
        .unwrap_or_default();
    cx.set_global(main);
    let followed = status
        .get("primary")
        .filter(|primary| primary.get("thisComputer").and_then(Value::as_bool) != Some(true))
        .map(|primary| FollowedByPrimary {
            name: primary
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
                .into(),
            settings: primary
                .get("followedSettings")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect(),
        })
        .unwrap_or_default();
    cx.set_global(followed);
}

/// Reads this computer's sync status for the rows' line.
pub(crate) fn refresh_followed_settings(store: &Entity<SettingsStore>, cx: &mut App) {
    if !store.read(cx).request().gxserver_rpc_available {
        return;
    }
    // The open page draws again with the line (pages redraw when the store notifies).
    let weak = store.downgrade();
    store_gxserver_rpc(
        store,
        "/api/readSettingsSync",
        json!({}),
        Duration::from_secs(10),
        move |result, cx| {
            if let Ok(status) = result {
                remember_followed_settings(&status, cx);
                let _ = weak.update(cx, |_, cx| cx.notify());
            }
        },
        cx,
    );
}

/// The primary computer's name while this computer follows one (`None` on the primary itself
/// and while no primary is set), for the "Use <main>'s settings" rows (tabs/follow_main.rs).
pub(crate) fn followed_primary_name(cx: &App) -> Option<SharedString> {
    cx.try_global::<FollowedByPrimary>()
        .map(|followed| followed.name.clone())
        .filter(|name| !name.is_empty())
}

/// "From Atlas" for a row of a setting that follows the primary computer Atlas.
pub(crate) fn primary_line(setting: &str, cx: &App) -> Option<SharedString> {
    let followed = cx.try_global::<FollowedByPrimary>()?;
    (!followed.name.is_empty() && followed.settings.contains(setting))
        .then(|| format!("From {}", followed.name).into())
}
