//! The sidebar HUD: the one document of launcher agents, Actions, Recent Projects, appearance
//! settings and view-scope options that the sidebar, its menus and the view scopes read.
//!
//! The host gathers the sources (its settings file, gxserver's `/api/readSidebarHud` and
//! `/api/listRecentProjects`, each remote machine's HUD, and the remote machines' client-parked
//! projects) and calls [`compose_sidebar_hud`]; everything that comes from the presentation (the
//! Spaces, the projects the sidebar lists, the active project) is read from the store.
//!
//! **The HUD's contract is what Rust reads.** These fields are produced, each as
//! the app runtime's `createGpuiSidebarHudState` (deleted with QuickJS; see git history)
//! built it and the sidebar store normalized it: `activeProjectId`, `activeProjectSpaceRefs`,
//! `activeSessionsSortMode`, `agentManagerZoomPercent`, `agents`, `commandsByProject`,
//! `createSessionOnSidebarDoubleClick`, `debuggingMode`, `globalCommands`, `projectViewProjects`,
//! `projectViewSpaces`, `recentProjects`, `renameSessionOnDoubleClick`, `settings` (see
//! `settings.rs`) and `theme`. The runtime's other fields (the active project's `commands`, git,
//! command-session indicators, focus title, slot labels) had no Rust reader and are not produced; a reader that needs one adds it
//! here.
//!
//! CDXC:Sidebar 2026-09-25 WHY:
//! The HUD used to reach Rust on the runtime's facts channel (`CDXC:Sidebar 2026-09-21 DECISION`,
//! which said the channel dies with QuickJS). The app runtime port (family F2) builds it here so
//! the desktop and the web build compose one HUD, and the channel's `hud` kind is gone.

mod actions;
mod recent;
mod scopes;
pub mod settings;

pub use scopes::active_project_space_refs;

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value};

use crate::core::Core;
use crate::keys::MachineId;

/// What the host supplies. Every field is what it last read; `None` for a read that has not
/// answered yet.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HudSources {
    /// The saved settings object, as the settings file holds it.
    pub settings: Value,
    pub debugging_mode: bool,
    /// This computer's `/api/readSidebarHud` answer.
    pub sidebar_hud: Option<Value>,
    /// Each remote machine's `/api/readSidebarHud` answer, by machine id.
    pub remote_sidebar_huds: BTreeMap<String, Value>,
    /// This computer's `/api/listRecentProjects` rows.
    pub recent_projects: Vec<Value>,
    /// The projects parked on each remote machine by this client, in the stored order.
    pub remote_recent_projects: Vec<(String, Vec<Value>)>,
    /// The project the workspace shows: a raw id for this computer's, a machine-scoped one for a
    /// remote machine's.
    pub active_project_id: Option<String>,
}

/// The saved remote machines as `(id, name)`, in their saved order.
fn remote_machines(settings: &Value) -> Vec<(String, String)> {
    crate::sidebar_actions::normalize_remote_machine_settings(settings.get("remoteMachines"))
        .into_iter()
        .filter_map(|machine| {
            Some((
                machine.get("id")?.as_str()?.to_string(),
                machine.get("name")?.as_str()?.to_string(),
            ))
        })
        .collect()
}

/// The projects each machine keeps parked, which the sidebar does not list.
fn parked_projects(recent_projects: &Value) -> BTreeMap<MachineId, BTreeSet<String>> {
    let mut parked: BTreeMap<MachineId, BTreeSet<String>> = BTreeMap::new();
    for row in recent_projects
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
    {
        let Some(project_id) = row.get("projectId").and_then(Value::as_str) else {
            continue;
        };
        match row.get("remoteMachineId").and_then(Value::as_str) {
            None => {
                parked
                    .entry(MachineId::Local)
                    .or_default()
                    .insert(project_id.to_string());
            }
            Some(machine_id) => {
                if let Some(key) = crate::keys::ProjectKey::parse_workspace_project_id(project_id)
                    .filter(|key| key.machine.remote_id() == Some(machine_id))
                {
                    parked
                        .entry(key.machine)
                        .or_default()
                        .insert(key.project_id);
                }
            }
        }
    }
    parked
}

/// The HUD document.
pub fn compose_sidebar_hud(core: &Core, sources: &HudSources) -> Value {
    compose_sidebar_hud_if_changed(core, sources, None, &mut HudCache::default())
        .expect("initial HUD")
}

#[derive(Default)]
pub struct HudCache {
    local: Option<(String, BTreeMap<MachineId, BTreeSet<String>>)>,
}

impl HudCache {
    /// Local rows come only from the recent-projects request. Remote rows
    /// depend on live presentation data, so they never take the reuse path.
    pub fn invalidate_recent_projects(&mut self) {
        self.local = None;
    }
}

/// Pass the last document from this cache and invalidate it on a new local list.
pub fn compose_sidebar_hud_if_changed(
    core: &Core,
    sources: &HudSources,
    previous: Option<&Value>,
    cache: &mut HudCache,
) -> Option<Value> {
    let store = core.presentation();
    let empty = Map::new();
    let raw_settings = sources.settings.as_object().unwrap_or(&empty);
    let settings = settings::hud_settings(&sources.settings, sources.debugging_mode);
    let theme_setting = settings::sidebar_theme_setting(raw_settings);
    let theme = settings::resolved_dark_theme(theme_setting).to_string();
    let machines = remote_machines(&sources.settings);
    let machine_names: BTreeMap<String, String> = machines.iter().cloned().collect();
    let local_only = sources.remote_recent_projects.is_empty();
    let reuse = local_only
        && cache
            .local
            .as_ref()
            .is_some_and(|(old_theme, _)| old_theme == &theme)
        && previous.and_then(|hud| hud.get("recentProjects")).is_some();
    let mut fresh_rows = None;
    let remote_parked;
    let parked = if reuse {
        &cache.local.as_ref().unwrap().1
    } else {
        let rows = recent::recent_projects(
            store,
            &sources.recent_projects,
            &sources.remote_recent_projects,
            &machine_names,
            &theme,
        );
        let parked = parked_projects(&rows);
        fresh_rows = Some(rows);
        if local_only {
            &cache.local.insert((theme.clone(), parked)).1
        } else {
            cache.local = None;
            remote_parked = parked;
            &remote_parked
        }
    };
    // The Actions extension is off: the HUD carries no Actions, so the sidebar's pinned Actions,
    // a sidebar Action run and Quick Access find none. They stay saved in gxserver.
    let actions_on = ghostex_settings_catalog::built_in_extensions::enabled(
        raw_settings,
        ghostex_settings_catalog::built_in_extensions::ACTIONS,
    );
    let sidebar_hud = sources.sidebar_hud.as_ref();
    let actions_hud = sidebar_hud.filter(|_| actions_on);
    // A remote machine's Actions count only while its stream is live: the runtime dropped a
    // machine's HUD with its presentation when the machine went away.
    let remote_huds: BTreeMap<String, Value> = sources
        .remote_sidebar_huds
        .iter()
        .filter(|_| actions_on)
        .filter(|(machine_id, _)| {
            store
                .loaded_live(&MachineId::Remote((*machine_id).clone()))
                .is_some()
        })
        .map(|(machine_id, hud)| (machine_id.clone(), hud.clone()))
        .collect();

    let mut hud = Map::new();
    if let Some(active) = &sources.active_project_id {
        hud.insert("activeProjectId".into(), Value::from(active.as_str()));
    }
    // With Spaces off there is one Space: the active project resolves into none, so per-Space
    // view rules do not apply and the scope editor offers no Space to pick.
    let spaces_on = ghostex_settings_catalog::spaces::enabled(raw_settings);
    hud.insert(
        "activeProjectSpaceRefs".into(),
        if spaces_on {
            scopes::active_project_space_refs(store, sources.active_project_id.as_deref())
        } else {
            Value::Array(Vec::new())
        },
    );
    hud.insert("activeSessionsSortMode".into(), Value::from("lastActivity"));
    hud.insert(
        "agentManagerZoomPercent".into(),
        settings::agent_manager_zoom_percent(raw_settings),
    );
    hud.insert("agents".into(), actions::agents(sidebar_hud));
    if let Some(commands_by_project) = actions::commands_by_project(actions_hud, &remote_huds) {
        hud.insert("commandsByProject".into(), commands_by_project);
    }
    hud.insert(
        "createSessionOnSidebarDoubleClick".into(),
        settings["createSessionOnSidebarDoubleClick"].clone(),
    );
    hud.insert("debuggingMode".into(), Value::Bool(sources.debugging_mode));
    hud.insert(
        "globalCommands".into(),
        actions::global_commands(actions_hud),
    );
    hud.insert(
        "projectViewProjects".into(),
        scopes::project_view_projects(store, &machines, parked),
    );
    hud.insert(
        "projectViewSpaces".into(),
        if spaces_on {
            scopes::project_view_spaces(store, &machine_names)
        } else {
            Value::Array(Vec::new())
        },
    );
    hud.insert(
        "renameSessionOnDoubleClick".into(),
        settings["renameSessionOnDoubleClick"].clone(),
    );
    hud.insert("settings".into(), settings);
    hud.insert("theme".into(), Value::from(theme));
    if let Some(rows) = fresh_rows {
        hud.insert("recentProjects".into(), rows);
        let document = Value::Object(hud);
        return (previous != Some(&document)).then_some(document);
    }

    // On focus or status changes compare only the live fields. Materialize the
    // unchanged recent list only when a new document actually has to be posted.
    let old = previous?.as_object()?;
    if old.len() == hud.len() + 1 && hud.iter().all(|(key, value)| old.get(key) == Some(value)) {
        return None;
    }
    hud.insert("recentProjects".into(), old["recentProjects"].clone());
    Some(Value::Object(hud))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_recents_survive_focus_changes_and_refresh_after_a_new_list() {
        let core = Core::new();
        let mut cache = HudCache::default();
        let mut sources = HudSources::default();
        sources.recent_projects.push(serde_json::json!({
            "title":"Parked", "path":"/project", "projectId":"P1"
        }));
        let initial = compose_sidebar_hud_if_changed(&core, &sources, None, &mut cache).unwrap();
        assert_eq!(initial["recentProjects"][0]["title"], "Parked");
        assert!(
            compose_sidebar_hud_if_changed(&core, &sources, Some(&initial), &mut cache).is_none()
        );
        sources.active_project_id = Some("P2".to_owned());
        let changed =
            compose_sidebar_hud_if_changed(&core, &sources, Some(&initial), &mut cache).unwrap();
        assert_eq!(changed, compose_sidebar_hud(&core, &sources));
        sources.recent_projects.clear();
        cache.invalidate_recent_projects();
        let refreshed =
            compose_sidebar_hud_if_changed(&core, &sources, Some(&changed), &mut cache).unwrap();
        assert_eq!(refreshed["recentProjects"], serde_json::json!([]));
    }
}
