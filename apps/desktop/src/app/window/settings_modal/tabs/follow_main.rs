//! The "Use <main>'s settings" row under the computer picker of Settings > Coordinators, Agents,
//! Accounts and Background model: the page's Settings > Sync "What follows <main>" switch, shown
//! while this computer follows a main computer (gx-core settings_sync/primary.rs).
//!
//! CDXC:SettingsSync 2026-12-18 DECISION:
//! User (issue #1814, Live page Q1935 "follow=page"): a page with a Sync category gets a row under the picker, "Use <main>'s settings", which is that category's existing Sync switch (Coordinators: Coordinator, Agents: Agents, Accounts: Accounts, Background model: Agent defaults). Permissions never gets one. It shows only while this computer's own settings are on the page and a main computer other than this one is set.
//! SEE-ALSO: apps/desktop/src/app/window/settings_modal/tabs/sync.rs, apps/desktop/src/app/window/settings_modal/fields/primary_line.rs, apps/mobile/app/src/screens/settings/FollowMainRow.tsx.
use super::super::fields::primary_line::followed_primary_name;
use super::super::fields::{RowSpec, SettingsPage, settings_section, toggle_field};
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
    let row = follow_main_row(page, p, key, what, cx)?;
    settings_section(p, "Main computer", None, None, vec![row])
        .map(|section| section.into_any_element())
}
