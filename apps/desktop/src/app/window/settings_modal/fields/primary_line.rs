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
    /// When the main computer is out of touch: when this computer last synced with it, if ever
    /// (`Some(None)`: never).
    offline_since: Option<Option<u64>>,
    now_ms: u64,
}

/// What a page with a Sync switch says while no main computer is set: whether this computer syncs
/// with any other (Settings > Sync's computers besides this one and phones).
#[derive(Default, Clone, Copy)]
pub(crate) struct SyncGroupSize {
    pub(crate) other_computers: usize,
}

impl Global for SyncGroupSize {}

/// How recent a sync with the main computer still counts as in touch (sync.rs `RECENT_SYNC_MS`).
const IN_TOUCH_MS: u64 = 10 * 60_000;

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

/// [`remember_followed_settings`] with the answer from the app's start, unless Settings has read a
/// newer one: the first page then opens with these lines, not with everything moving down for them.
pub(crate) fn know_main_computer(status: &Value, cx: &mut App) {
    if !cx.has_global::<MainComputer>() {
        remember_followed_settings(status, cx);
    }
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
    let other_computers = status
        .get("computers")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|computer| {
            computer.get("thisComputer").and_then(Value::as_bool) != Some(true)
                && computer.get("phone").and_then(Value::as_bool) != Some(true)
                && computer.get("removed").and_then(Value::as_bool) != Some(true)
        })
        .count();
    cx.set_global(SyncGroupSize { other_computers });
    let now_ms = status.get("nowMs").and_then(Value::as_u64).unwrap_or(0);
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
            offline_since: {
                let last = primary.get("lastSyncMs").and_then(Value::as_u64);
                let connected = primary.get("connected").and_then(Value::as_bool) == Some(true);
                let recent = last.is_some_and(|at| now_ms.saturating_sub(at) < IN_TOUCH_MS);
                (!connected && !recent).then_some(last)
            },
            now_ms,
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

/// The small computer icon a followed row shows beside its label: "From Atlas" in its tooltip,
/// and whether the row is read-only because Atlas is offline.
pub(crate) struct FollowedMarker {
    pub(crate) tooltip: SharedString,
    pub(crate) offline: bool,
}

/// How many followed rows the page being drawn has shown, for its one banner
/// ([`take_followed_banner`]).
#[derive(Default)]
struct FollowedRowsShown(usize);

impl Global for FollowedRowsShown {}

/// The marker for a row of `setting` while it follows the main computer (counted for the banner).
pub(crate) fn followed_marker(setting: &str, cx: &mut App) -> Option<FollowedMarker> {
    let followed = cx.try_global::<FollowedByPrimary>()?;
    if followed.name.is_empty() || !followed.settings.contains(setting) {
        return None;
    }
    let marker = FollowedMarker {
        tooltip: ghostex_i18n::tr_args("From {name}", &[("name", &followed.name)]).into(),
        offline: followed.offline_since.is_some(),
    };
    note_followed_shown(cx);
    Some(marker)
}

/// A page that shows followed settings outside a Settings row (Autopilot's own controls) counts
/// them for the banner.
pub(crate) fn note_followed_shown(cx: &mut App) {
    cx.default_global::<FollowedRowsShown>().0 += 1;
}

/// The page's one line about the main computer, once some followed row was drawn since the last
/// call: (text, offline). Resets the count for the next page.
pub(crate) fn take_followed_banner(cx: &mut App) -> Option<(String, bool)> {
    let shown = std::mem::take(&mut cx.default_global::<FollowedRowsShown>().0);
    if shown == 0 {
        return None;
    }
    let followed = cx.try_global::<FollowedByPrimary>()?;
    if followed.name.is_empty() {
        return None;
    }
    let name = &followed.name;
    Some(match main_offline_words(followed) {
        Some(offline) => (
            ghostex_i18n::tr_args(
                "{name}, your main computer, is {offline}. Settings marked with the computer icon are read-only until it is back.",
                &[("name", &name), ("offline", &offline)],
            ),
            true,
        ),
        None => (
            ghostex_i18n::tr_args(
                "Settings marked with the computer icon follow {name}, your main computer. Changing one here changes it on {name} too.",
                &[("name", &name)],
            ),
            false,
        ),
    })
}

fn main_offline_words(followed: &FollowedByPrimary) -> Option<String> {
    let since = followed.offline_since?;
    Some(match since {
        Some(at) => {
            let minutes = followed.now_ms.saturating_sub(at) / 60_000;
            let ago = match minutes {
                0 => ghostex_i18n::tr("just now").to_string(),
                1..=59 => {
                    ghostex_i18n::tr_args("{count} min ago", &[("count", &minutes.to_string())])
                }
                60..=1439 => ghostex_i18n::tr_args(
                    "{count} h ago",
                    &[("count", &(minutes / 60).to_string())],
                ),
                _ => ghostex_i18n::tr_args(
                    "{count} d ago",
                    &[("count", &(minutes / 1440).to_string())],
                ),
            };
            ghostex_i18n::tr_args("offline (last seen {ago})", &[("ago", &ago)])
        }
        None => ghostex_i18n::tr("offline").to_string(),
    })
}

/// While the main computer is offline, the settings that follow it are read-only here
/// (`None` otherwise): the words saying why, for the toast a refused change shows.
///
/// CDXC:SettingsSync 2026-12-19 DECISION:
/// User (Live page Q1968): with no main computer picked, pages stay editable and say to pick one; while the main computer is offline, the settings that follow it are read-only on the other computers and say when it was last seen. The one case of read-only on a computer that isn't the main one: while it is in touch, a followed setting stays editable and a change also changes the main computer (Q1963, "editable as today"). Supersedes the 2026-12-05 rule that the others "may still change things" while the main computer is offline.
pub(crate) fn followed_while_main_offline(settings: &[&str], cx: &App) -> Option<String> {
    let followed = cx.try_global::<FollowedByPrimary>()?;
    if followed.name.is_empty() || !settings.iter().any(|key| followed.settings.contains(*key)) {
        return None;
    }
    let offline = main_offline_words(followed)?;
    Some(ghostex_i18n::tr_args(
        "{name} is {offline}. Settings that follow it change again once it is back, or on {name} itself.",
        &[("name", &followed.name), ("offline", &offline)],
    ))
}

/// Whether no main computer is set while this computer syncs with another (pages with a Sync
/// switch then say to pick one).
pub(crate) fn no_main_with_others(cx: &App) -> bool {
    main_computer(cx).is_none()
        && cx
            .try_global::<SyncGroupSize>()
            .is_some_and(|group| group.other_computers > 0)
}

#[cfg(all(test, feature = "modal-demo-snapshot"))]
mod tests {
    use super::{
        followed_marker, know_main_computer, main_computer, remember_followed_settings,
        take_followed_banner,
    };
    use serde_json::json;

    #[gpui::test]
    fn the_answer_from_the_start_never_replaces_a_newer_one(cx: &mut gpui::TestAppContext) {
        let main = |name: &str| json!({ "primary": { "name": name } });
        cx.update(|cx| {
            know_main_computer(&main("Atlas"), cx);
            assert_eq!(main_computer(cx).unwrap().name, "Atlas");
            remember_followed_settings(&main("Borea"), cx);
            know_main_computer(&main("Atlas"), cx);
            assert_eq!(main_computer(cx).unwrap().name, "Borea");
        });
    }

    #[gpui::test]
    fn rows_that_still_wait_bring_the_banner_already(cx: &mut gpui::TestAppContext) {
        let main = json!({ "primary": {
            "name": "Atlas", "connected": true, "followedSettings": ["dictateHotkeyMode"],
        } });
        cx.update(|cx| {
            remember_followed_settings(&main, cx);
            let _ = followed_marker("dictateMicrophone", cx);
            assert!(take_followed_banner(cx).is_none());
            let _ = followed_marker("dictateHotkeyMode", cx);
            assert!(take_followed_banner(cx).is_some());
        });
    }
}
