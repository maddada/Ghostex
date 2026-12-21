//! The "Use <main>'s settings" row under the computer picker of Settings > Coordinators, Agents,
//! Accounts and Background model: the page's Settings > Sync "What follows <main>" switch, shown
//! while this computer follows a main computer (gx-core settings_sync/primary.rs).
//!
//! CDXC:SettingsSync 2026-12-18 DECISION:
//! User (issue #1814, Live page Q1935 "follow=page"): a page with a Sync category gets a row under the picker, "Use <main>'s settings", which is that category's existing Sync switch (Coordinators: Coordinator, Agents: Agents, Accounts: Accounts, Background model: Agent defaults). Permissions never gets one. It shows only while this computer's own settings are on the page and a main computer other than this one is set.
//! SEE-ALSO: apps/desktop/src/app/window/settings_modal/tabs/sync.rs, apps/desktop/src/app/window/settings_modal/fields/primary_line.rs, apps/mobile/app/src/screens/settings/FollowMainRow.tsx.
use super::super::fields::primary_line::{
    followed_primary_name, main_computer, no_main_with_others,
};
use super::super::fields::{
    ButtonVariant, RowSpec, SettingsPage, setting_row, settings_button, settings_section,
    toggle_field,
};
use super::super::model::SettingsTabId;
use super::super::palette::SettingsPalette;
use gpui::{AnyElement, Context, IntoElement as _};

/// The row for Sync switch `key` (`syncCoordinator` and the like), or `None` while this computer
/// follows no main computer. `what` names what follows ("Thread models and usage rules").
pub(crate) fn follow_main_row<V: SettingsPage>(
    page: &V,
    p: &SettingsPalette,
    key: &'static str,
    what: &str,
    cx: &mut Context<V>,
) -> Option<AnyElement> {
    let name = followed_primary_name(cx)?;
    let on = page.settings_store().read(cx).values().bool(key);
    Some(toggle_field(
        page,
        p,
        key,
        RowSpec::new(format!("Use {name}'s settings")).description(format!(
            "{what} follow {name}, the main computer in Settings > Sync. Off, this computer keeps its own."
        )),
        on,
        cx,
    ))
}

/// [`follow_main_row`] in a card of its own, for a page whose computer picker isn't showing.
pub(crate) fn follow_main_section<V: SettingsPage>(
    page: &V,
    p: &SettingsPalette,
    key: &'static str,
    what: &str,
    cx: &mut Context<V>,
) -> Option<AnyElement> {
    let Some(row) = follow_main_row(page, p, key, what, cx) else {
        return pick_main_section(page, p, what, cx);
    };
    settings_section(p, "Main computer", None, None, vec![row])
        .map(|section| section.into_any_element())
}

/// With no main computer picked while this computer syncs with others: a line saying to pick
/// one, with a button to Settings > Sync (CDXC:SettingsSync 2026-12-19 in fields/primary_line.rs).
fn pick_main_section<V: SettingsPage>(
    page: &V,
    p: &SettingsPalette,
    what: &str,
    cx: &mut Context<V>,
) -> Option<AnyElement> {
    if !no_main_with_others(cx) {
        return None;
    }
    let store = page.settings_store().clone();
    let open = settings_button(
        p,
        "follow-main-pick",
        "Open Sync",
        None,
        ButtonVariant::Outline,
        false,
        None,
        move |_page: &mut V, _window, cx| {
            store.update(cx, |store, cx| {
                store.set_active_tab(SettingsTabId::Sync, cx)
            })
        },
        cx,
    );
    let row = setting_row(
        p,
        "followMainPick",
        RowSpec::new("No main computer").hint(format!(
            "Pick one in Settings > Sync to set {} once for all your computers.",
            what.to_lowercase()
        )),
        None,
        open,
        cx,
    );
    settings_section(p, "Main computer", None, None, vec![row])
        .map(|section| section.into_any_element())
}

/// On the main computer, with another computer picked whose page follows this one: what the page
/// shows instead of that computer's settings, or `None` when it doesn't follow (another
/// computer's own settings show as before).
///
/// CDXC:SettingsSync 2026-12-19 DECISION:
/// User (Live page Q1964): on the main computer, a page picked to another computer that follows it shows the main computer's settings read-only instead of that computer's own. Here it says the picked computer uses this computer's settings and switches the picker back to this computer to change them, so nothing is set on the other computer apart.
pub(crate) fn picked_follows_this_section<V: SettingsPage>(
    page: &V,
    p: &SettingsPalette,
    key: &'static str,
    what: &str,
    picked_name: &str,
    cx: &mut Context<V>,
) -> Option<AnyElement> {
    let main = main_computer(cx)?;
    if !main.this_computer || !page.settings_store().read(cx).values().bool(key) {
        return None;
    }
    let store = page.settings_store().clone();
    let show = settings_button(
        p,
        "follow-main-show-here",
        "Change them here",
        None,
        ButtonVariant::Outline,
        false,
        None,
        move |_page: &mut V, _window, cx| {
            store.update(cx, |store, cx| store.set_picked_machine(None, cx))
        },
        cx,
    );
    let row = setting_row(
        p,
        "followMainPicked",
        RowSpec::new(format!("{picked_name} uses this computer's settings")).hint(format!(
            "{what} on {picked_name} follow {}, the main computer. Change them here and {picked_name} gets them.",
            main.name
        )),
        None,
        show,
        cx,
    );
    settings_section(p, "Main computer", None, None, vec![row])
        .map(|section| section.into_any_element())
}

/// A page's own save (one that doesn't go through the settings file) of settings that follow the
/// main computer, while it is offline: refused like a Settings row's (the page's banner says why)
/// (CDXC:SettingsSync 2026-12-19 in fields/primary_line.rs).
pub(crate) fn refuses_while_main_offline(
    store: &gpui::Entity<super::super::store::SettingsStore>,
    rows: &[&str],
    cx: &mut gpui::App,
) -> bool {
    let Some(why) = super::super::fields::primary_line::followed_while_main_offline(rows, cx)
    else {
        return false;
    };
    store.update(cx, |store, cx| {
        store.toast("info", "Main computer offline", &why, cx)
    });
    true
}
