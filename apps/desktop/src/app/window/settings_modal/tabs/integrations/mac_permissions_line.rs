//! Computer Use's one line about its macOS permissions: whether macOS lets the installed tools see
//! the screen, click and type, and the button to Settings > System > Permissions, where that is
//! allowed (CDXC:MacPermissions 2026-12-24 in packages/gx-protocol/src/mac_permissions.rs).

use super::super::super::fields::settings_list_item;
use super::super::mac_permissions::state_label;
use super::*;
use ghostex_gx_protocol::mac_permissions::{
    MacPermissionId, MacPermissionRow, MacPermissionState, MacPermissions,
};

/// Whether the line was there the last time (`SettingsStore::skeleton_rows`).
const PERMISSIONS: &str = "computerUse/permissions";
/// The page asks for the list this often while it is open.
const READ_EVERY: Duration = Duration::from_secs(4);

impl IntegrationsTab {
    /// Keeps the line current while Computer Use is the open page.
    pub(super) fn watch_mac_permissions(&self, cx: &mut Context<Self>) -> Option<Task<()>> {
        if !cfg!(target_os = "macos") || self.tab != SettingsTabId::ComputerUse {
            return None;
        }
        Some(cx.spawn(async move |page, cx| {
            loop {
                let read = page.update(cx, |page, cx| {
                    if page.store.read(cx).active_tab() == SettingsTabId::ComputerUse {
                        post_store_message(
                            &page.store,
                            json!({ "type": "requestMacPermissions" }),
                            cx,
                        );
                    }
                });
                if read.is_err() {
                    return;
                }
                cx.background_executor().timer(READ_EVERY).await;
            }
        }))
    }

    /// What the line says, if there is one; `None` until macOS was asked.
    fn permissions_said(&self, cx: &App) -> Option<Option<(MacPermissionRow, String)>> {
        let payload = self.store.read(cx).host_payload("macPermissions")?;
        let list = payload.get("permissions")?.clone();
        serde_json::from_value::<MacPermissions>(list)
            .ok()
            .map(|list| line(&list))
    }

    /// Keeps whether there is a line, for the next visit's first frame.
    pub(super) fn remember_permissions(&self, cx: &mut Context<Self>) {
        if let Some(said) = self.permissions_said(cx) {
            self.keep_lists(vec![(PERMISSIONS, usize::from(said.is_some()))], cx);
        }
    }

    /// `None` until a tool that needs a permission is installed.
    pub(super) fn mac_permissions_line(
        &mut self,
        p: &SettingsPalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (state, detail) = match self.permissions_said(cx) {
            Some(said) => {
                let (row, detail) = said?;
                (
                    state_label(p, &row).into_any_element(),
                    ghostex_i18n::tr(&detail).to_string().into_any_element(),
                )
            }
            None if self.store.read(cx).skeleton_rows(PERMISSIONS, 0) > 0 => {
                let likely = MacPermissionRow {
                    id: MacPermissionId::ComputerUse,
                    state: MacPermissionState::Allowed,
                    refused: false,
                };
                (
                    skeleton(p, state_label(p, &likely)).into_any_element(),
                    waiting_bar(p, 280.0, 18.2).into_any_element(),
                )
            }
            None => return None,
        };
        let open = settings_button(
            p,
            "computer-use-mac-permissions",
            "Open",
            None,
            ButtonVariant::Outline,
            false,
            None,
            |page: &mut Self, _window, cx| {
                page.store.clone().update(cx, |store, cx| {
                    store.set_active_tab(SettingsTabId::MacPermissions, cx)
                });
            },
            cx,
        );
        let end = h_flex()
            .items_center()
            .gap(px(14.0))
            .child(state)
            .child(open);
        let row = settings_list_item(
            p,
            None,
            None,
            ghostex_i18n::tr("Permissions"),
            Some(detail),
            Some(end.into_any_element()),
        );
        settings_section(p, "", None, None, vec![row]).map(IntoElement::into_any_element)
    }
}

/// The installed tools' worst state, and what it means for agents.
fn line(list: &MacPermissions) -> Option<(MacPermissionRow, String)> {
    let tools: Vec<&MacPermissionRow> = list
        .rows
        .iter()
        .filter(|row| {
            matches!(
                row.id,
                MacPermissionId::ComputerUse | MacPermissionId::Spaceo
            )
        })
        .collect();
    let named = |wanted: fn(&MacPermissionRow) -> bool| -> Vec<&MacPermissionRow> {
        tools.iter().copied().filter(|row| wanted(row)).collect()
    };
    let names = |rows: &[&MacPermissionRow]| {
        let names: Vec<_> = rows
            .iter()
            .map(|row| ghostex_i18n::tr(row.id.title()))
            .collect();
        crate::app::window::settings_modal::fields::and_list(&names)
    };
    let missing = named(|row| row.state.missing());
    if let Some(first) = missing.first() {
        return Some((
            **first,
            ghostex_i18n::tr_args(
                "macOS doesn't allow {names} yet.",
                &[("names", &names(&missing))],
            ),
        ));
    }
    let restart = named(|row| row.state == MacPermissionState::NeedsRestart);
    if let Some(first) = restart.first() {
        return Some((
            **first,
            ghostex_i18n::tr_args(
                "macOS allows it. Restart {names} to use it.",
                &[("names", &names(&restart))],
            ),
        ));
    }
    let unknown = named(|row| row.state == MacPermissionState::Unknown);
    let shown = unknown.first().or(tools.first())?;
    Some((
        **shown,
        "macOS lets agents see, click and type in apps.".to_string(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_line_says_which_tool_is_held_up() {
        let list = |rows: &[(MacPermissionId, MacPermissionState)]| MacPermissions {
            rows: rows
                .iter()
                .map(|(id, state)| MacPermissionRow {
                    id: *id,
                    state: *state,
                    refused: false,
                })
                .collect(),
            ..MacPermissions::default()
        };
        use MacPermissionId::*;
        use MacPermissionState::*;
        let said = |rows: &[_]| line(&list(rows)).map(|(row, text)| (row.state, text));
        assert_eq!(said(&[(Screenshots, NotAllowed)]), None);
        assert_eq!(
            said(&[(ComputerUse, NotAllowed), (Spaceo, OutOfDate)]),
            Some((
                NotAllowed,
                "macOS doesn't allow Computer Use and SpaceO yet.".to_string()
            ))
        );
        assert_eq!(
            said(&[(ComputerUse, Allowed), (Spaceo, NeedsRestart)]).map(|(state, _)| state),
            Some(NeedsRestart)
        );
        assert_eq!(
            said(&[(ComputerUse, Allowed)]).map(|(state, _)| state),
            Some(Allowed)
        );
    }
}
