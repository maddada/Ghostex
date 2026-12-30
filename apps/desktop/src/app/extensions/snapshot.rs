use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Component, Path};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use gpui::{Image, ImageFormat};

use crate::app::helpers::{gpui_gxserver_domain_projects_result, gpui_gxserver_rpc_result};
use crate::{ExtensionId, GhostexGpuiApp};

use super::{
    GpuiExtensionPermission, GpuiExtensionPlacement, GpuiExtensionPopupSize,
    GpuiExtensionProjectMetadata, GpuiExtensionScope, GpuiExtensionsSnapshot,
    GpuiInstalledExtension,
};

/// `live_sessions`: the local machine's sessions from the app's live store, as the snapshot sends
/// them; `None` reads the snapshot from gxserver (the store has not loaded yet).
pub(crate) fn read_gpui_extensions_snapshot(
    live_sessions: Option<Vec<serde_json::Value>>,
) -> Result<
    (
        GpuiExtensionsSnapshot,
        HashMap<String, GpuiExtensionProjectMetadata>,
        HashMap<String, serde_json::Value>,
    ),
    String,
> {
    let result = gpui_gxserver_rpc_result(
        "/api/listExtensions",
        &serde_json::json!({}),
        Duration::from_secs(5),
    )?;
    let canvas_moved = result
        .get("canvasMoved")
        .filter(|note| note.is_object())
        .cloned();
    let extensions = result
        .get("extensions")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| "gxserver returned invalid extension metadata.".to_string())?;
    let installed = extensions
        .iter()
        .filter_map(parse_installed_extension)
        .map(|extension| (extension.id.clone(), extension))
        .collect();
    let projects: HashMap<_, _> = gpui_gxserver_domain_projects_result(Duration::from_secs(5))?
        .iter()
        .filter_map(parse_project_metadata)
        .map(|project| (project.project_id.clone(), project))
        .collect();
    let live_sessions = match live_sessions {
        Some(sessions) => sessions,
        None => gpui_gxserver_rpc_result(
            "/api/readPresentationSnapshot",
            &serde_json::json!({}),
            Duration::from_secs(5),
        )?
        .get("snapshot")
        .and_then(|snapshot| snapshot.get("sessions"))
        .and_then(serde_json::Value::as_array)
        .cloned()
        .unwrap_or_default(),
    };
    let presentation_sessions = live_sessions
        .iter()
        .filter_map(|session| copy_details_from_presentation_session(session, &projects))
        .collect();
    Ok((
        GpuiExtensionsSnapshot {
            installed,
            canvas_moved,
        },
        projects,
        presentation_sessions,
    ))
}

impl GhostexGpuiApp {
    /// CDXC:Extensions 2026-09-18 WHY:
    /// The titlebar action refresh chained a full extension refresh, which reads the extension list, the project list, and the whole presentation snapshot from gxserver; with active-project snapshots changing about twice a second that was three heavy requests per second for data that rarely changes.
    /// Refreshes that ride on unrelated state changes go through here and run at most every 30 seconds; extension events and bootstrap changes still refresh immediately.
    pub(crate) fn refresh_extensions_if_stale(&mut self, cx: &mut gpui::Context<Self>) {
        if self
            .extensions_refreshed_at
            .is_some_and(|at| at.elapsed() < Duration::from_secs(30))
        {
            return;
        }
        self.refresh_extensions_in_background(cx);
    }

    /// gxserver said an extension was installed, updated, removed or switched on or off, or the
    /// server of a view has started.
    ///
    /// CDXC:Extensions 2026-12-30 WHY:
    /// Installing over an extension ends its server, and the next one has another address. The app only read the extensions again when something else in the window changed, so an open page of the extension stayed on the dead address until then, or for good when its server was running again by that time. A read that is under way may be from before the change, so another follows it.
    pub(crate) fn extensions_changed(&mut self, cx: &mut gpui::Context<Self>) {
        crate::app::native_sidebar::extension_panel::forget_extension_icons();
        self.extensions_refresh_again = self.extensions_refresh_in_flight;
        self.refresh_extensions_in_background(cx);
    }

    pub(crate) fn refresh_extensions_in_background(&mut self, cx: &mut gpui::Context<Self>) {
        if self.extensions_refresh_in_flight {
            return;
        }
        self.extensions_refresh_in_flight = true;
        self.extensions_refreshed_at = Some(std::time::Instant::now());
        /*
        CDXC:Extensions 2026-11-05 DECISION:
        User (Q1244): the app's own readers take what its live store already holds instead of
        fetching full snapshots. The store keeps this machine's sessions current over the event
        socket; each refresh used to fetch the whole presentation snapshot (about 0.9 MB on a Mac
        with 45 sessions) for a dozen fields per session. Every field the extension context reads
        survives the typed store row unchanged (server test
        `the_fields_the_extension_context_reads_survive_the_typed_store_row`). Before the store has
        loaded, the snapshot is read as before.
        */
        let live_sessions = self
            .gx_store
            .core
            .presentation()
            .loaded_live(&ghostex_gx_core::MachineId::Local)
            .map(|loaded| {
                loaded
                    .server_sessions()
                    .filter_map(|session| serde_json::to_value(session).ok())
                    .collect::<Vec<_>>()
            });
        let background = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let result = background
                .spawn(async move { read_gpui_extensions_snapshot(live_sessions) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.extensions_refresh_in_flight = false;
                if std::mem::take(&mut this.extensions_refresh_again) {
                    this.refresh_extensions_in_background(cx);
                    return;
                }
                if let Ok((snapshot, projects, session_details)) = result {
                    let pinned_popup_runtimes = snapshot
                        .installed
                        .values()
                        .filter(|extension| {
                            extension.enabled
                                && extension.pinned
                                && extension.placement == Some(GpuiExtensionPlacement::Popup)
                                && extension.runtime_url.is_none()
                        })
                        .filter_map(|extension| ExtensionId::new(&extension.id))
                        .collect();
                    // The built-in Canvas takes the `canvas` id once the Community extension is
                    // gone (app/canvas/).
                    // (The custom views' cache is keyed on it, so the next read sees the change.)
                    crate::app::canvas::note_canvas_extension_installed(
                        snapshot
                            .installed
                            .contains_key(crate::app::canvas::CANVAS_VIEW_ID),
                    );
                    if let Some(note) = snapshot.canvas_moved.clone() {
                        this.canvas_show_moved_note(note, cx);
                    }
                    let views_before = enabled_extension_views(&this.extensions_snapshot);
                    let views_now = enabled_extension_views(&snapshot);
                    // The first read after the app starts is no change: what was on stays as the
                    // user left it in the header.
                    let seen_before = EXTENSIONS_SNAPSHOT_SEEN.swap(true, Ordering::Relaxed);
                    // Most refreshes return what is already shown; only a change redraws the window.
                    let changed = this.extensions_snapshot != snapshot
                        || this.extension_projects != projects
                        || this.extension_session_details != session_details;
                    this.extensions_snapshot = snapshot;
                    this.clear_failed_extension_web_blocks_for_installed();
                    this.sidebar_rail_extensions_answered(None, cx);
                    this.forget_stopped_extension_view_runtimes(cx);
                    if seen_before {
                        this.pin_newly_enabled_extension_views(&views_before, &views_now, cx);
                    }
                    this.extension_projects = projects;
                    this.extension_session_details = session_details;
                    this.coerce_active_mode_to_available_project_context(cx);
                    this.broadcast_extension_context_changes(cx);
                    this.start_pinned_extension_runtimes(pinned_popup_runtimes, cx);
                    if changed {
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }
}

/// Whether this app has read the installed extensions once since it started.
static EXTENSIONS_SNAPSHOT_SEEN: AtomicBool = AtomicBool::new(false);

/// The installed extensions that are on and shown as a view.
fn enabled_extension_views(snapshot: &GpuiExtensionsSnapshot) -> HashSet<String> {
    snapshot
        .installed
        .values()
        .filter(|extension| {
            extension.enabled
                && extension.placements.contains(&GpuiExtensionPlacement::View)
                && extension.placement == Some(GpuiExtensionPlacement::View)
        })
        .map(|extension| extension.id.clone())
        .collect()
}

impl GhostexGpuiApp {
    /// CDXC:Extensions 2026-12-10 DECISION:
    /// User (Q1164): "it can't be rail man, because rail is for stuff that's more general (App wide stuff mostly). the header above makes more sense (the 3 dots allow u to pin and unpin whatever u want from the header) … this extension is for the current project only"; then (Q1181, option A) each extension says its scope and "New extensions land in the right place by themselves". An extension view that turns on (installed, or switched on in Settings or with `ghostex extensions`) is pinned where its scope says: a project extension to the work area header (its `pinned` state, the same pin "Unpin from header" clears), an app-wide one at the end of the rail's top group. Supersedes the same day's header-only rule. Unpinning it keeps it off until it is turned off and on again; extensions already on when the app starts are left as they are.
    fn pin_newly_enabled_extension_views(
        &mut self,
        before: &HashSet<String>,
        now: &HashSet<String>,
        cx: &mut gpui::Context<Self>,
    ) {
        let mut turned_on: Vec<&GpuiInstalledExtension> = now
            .difference(before)
            .filter_map(|id| self.extensions_snapshot.installed.get(id))
            .collect();
        turned_on.sort_by(|left, right| left.id.cmp(&right.id));
        let mut header: Vec<String> = Vec::new();
        let mut rail: Vec<String> = Vec::new();
        for extension in turned_on {
            match extension.scope {
                GpuiExtensionScope::App => rail.push(extension.id.clone()),
                GpuiExtensionScope::Project if !extension.pinned => {
                    header.push(extension.id.clone())
                }
                GpuiExtensionScope::Project => {}
            }
        }
        for id in header {
            self.update_extension_pin(id, true, cx);
        }
        if rail.is_empty() {
            return;
        }
        let mut layout = ghostex_gx_core::sidebar_rail::rail_layout(
            crate::shared_settings::shared_sidebar_settings_snapshot().object(),
        );
        let mut changed = false;
        for id in rail {
            let key = ghostex_gx_core::sidebar_rail::rail_extension_pin_key(&id);
            if !layout.contains(&key) {
                layout = layout.push_in(ghostex_gx_core::sidebar_rail::RailSection::Top, &key);
                changed = true;
            }
        }
        if changed {
            self.save_sidebar_rail_layout(&layout, cx);
        }
    }
}

fn parse_installed_extension(value: &serde_json::Value) -> Option<GpuiInstalledExtension> {
    let object = value.as_object()?;
    let id = text(object.get("id"))?.to_string();
    let manifest = object.get("manifest")?.as_object()?;
    let state = object.get("state")?.as_object()?;
    let title = text(manifest.get("title"))?.to_string();
    let description = text(manifest.get("description"))
        .unwrap_or_default()
        .to_string();
    let icon_image = extension_icon_image(&id, text(manifest.get("icon"))?)?;
    let declared_permissions = parse_permissions(manifest.get("permissions"));
    let granted_permissions = parse_permissions(state.get("grantedPermissions"));
    let placements = manifest
        .get("placements")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(serde_json::Value::as_str)
        .filter_map(GpuiExtensionPlacement::from_str)
        .collect();
    let placement = state
        .get("placement")
        .and_then(serde_json::Value::as_str)
        .and_then(GpuiExtensionPlacement::from_str);
    let preferences = value_map(state.get("preferences"));
    let storage = value_map(state.get("storage"));
    let runtime_url = object
        .get("runtime")
        .and_then(serde_json::Value::as_object)
        .and_then(|runtime| runtime.get("url"))
        .and_then(serde_json::Value::as_str)
        .map(str::to_string);
    let popup_size = manifest
        .get("popup")
        .and_then(serde_json::Value::as_object)
        .and_then(|size| {
            Some(GpuiExtensionPopupSize {
                width: size.get("width")?.as_u64()?.min(420) as f32,
                height: size.get("height")?.as_u64()?.min(640) as f32,
            })
        });
    let badge_lines = object
        .get("badge")
        .and_then(serde_json::Value::as_object)
        .and_then(|badge| badge.get("lines"))
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(serde_json::Value::as_str)
        .map(str::to_string)
        .collect();
    Some(GpuiInstalledExtension {
        id,
        title,
        description,
        icon_image,
        declared_permissions,
        granted_permissions,
        placements,
        placement,
        popup_size,
        preferences,
        storage,
        runtime_url,
        badge_lines,
        enabled: state.get("enabled").and_then(serde_json::Value::as_bool) == Some(true),
        pinned: state.get("pinned").and_then(serde_json::Value::as_bool) == Some(true),
        terminal_pane: manifest.get("kind").and_then(serde_json::Value::as_str)
            == Some("terminal-pane"),
        scope: parse_scope(manifest),
        remote_url_server: manifest
            .get("server")
            .and_then(serde_json::Value::as_object)
            .is_some_and(|server| server.contains_key("url")),
    })
}

/// The manifest's `scope`, or the default for one without (or with a scope this app does not
/// know): a sidebar extension has its own sidebar mode and is app-wide by nature; a view or
/// terminal pane works on the project on screen, so it stays in the header unless it says
/// otherwise. An older gxserver drops the field, and this gives the same default.
fn parse_scope(manifest: &serde_json::Map<String, serde_json::Value>) -> GpuiExtensionScope {
    match manifest.get("scope").and_then(serde_json::Value::as_str) {
        Some("project") => GpuiExtensionScope::Project,
        Some("app") => GpuiExtensionScope::App,
        _ if manifest.get("kind").and_then(serde_json::Value::as_str) == Some("sidebar") => {
            GpuiExtensionScope::App
        }
        _ => GpuiExtensionScope::Project,
    }
}

fn extension_icon_image(id: &str, icon: &str) -> Option<std::sync::Arc<Image>> {
    let icon = Path::new(icon);
    if icon.is_absolute()
        || icon
            .components()
            .any(|component| matches!(component, Component::ParentDir | Component::RootDir))
    {
        return None;
    }
    let payload_dir = crate::shared_settings::ghostex_storage_paths()
        .extensions_dir()
        .join("installed")
        .join(id);
    let bytes = std::fs::read(payload_dir.join(icon)).ok()?;
    if bytes.is_empty() || bytes.len() > 256 * 1024 {
        return None;
    }
    let bytes = normalize_extension_titlebar_svg(bytes)?;
    Some(std::sync::Arc::new(Image::from_bytes(
        ImageFormat::Svg,
        bytes,
    )))
}

fn normalize_extension_titlebar_svg(bytes: Vec<u8>) -> Option<Vec<u8>> {
    const TITLEBAR_ICON_COLOR: &str = "#b9b9b9";

    let mut svg = String::from_utf8(bytes)
        .ok()?
        .replace("currentColor", TITLEBAR_ICON_COLOR);
    let svg_start = svg.find("<svg")?;
    let tag_end = svg[svg_start..].find('>')? + svg_start;
    if !svg_tag_has_attribute(&svg[svg_start..tag_end], "fill") {
        svg.insert_str(tag_end, " fill=\"#b9b9b9\"");
    }
    Some(svg.into_bytes())
}

fn svg_tag_has_attribute(tag: &str, name: &str) -> bool {
    tag.match_indices(name).any(|(start, _)| {
        let before = tag[..start].chars().next_back();
        let after = tag[start + name.len()..].trim_start();
        before.is_none_or(|character| character.is_ascii_whitespace() || character == '<')
            && after.starts_with('=')
    })
}

fn parse_permissions(value: Option<&serde_json::Value>) -> HashSet<GpuiExtensionPermission> {
    value
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(serde_json::Value::as_str)
        .filter_map(GpuiExtensionPermission::from_str)
        .collect()
}

fn value_map(value: Option<&serde_json::Value>) -> BTreeMap<String, serde_json::Value> {
    value
        .and_then(serde_json::Value::as_object)
        .map(|object| {
            object
                .iter()
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect()
        })
        .unwrap_or_default()
}

fn parse_project_metadata(value: &serde_json::Value) -> Option<GpuiExtensionProjectMetadata> {
    let object = value.as_object()?;
    let project_id = text(object.get("projectId"))?.to_string();
    let worktree = object
        .get("worktree")
        .and_then(serde_json::Value::as_object);
    let remote_machine_name = object
        .get("remoteMachineContext")
        .and_then(serde_json::Value::as_object)
        .and_then(|remote| text(remote.get("machineName")))
        .or_else(|| text(object.get("remoteMachine")))
        .or_else(|| text(object.get("machineName")))
        .map(str::to_string);
    Some(GpuiExtensionProjectMetadata {
        git_remote_origin_url: text(object.get("gitRemoteOriginUrl")).map(str::to_string),
        project_id,
        name: text(object.get("title"))
            .or_else(|| text(object.get("name")))
            .unwrap_or("")
            .to_string(),
        path: text(object.get("path")).map(str::to_string),
        remote_machine_name,
        is_worktree: worktree.is_some(),
        worktree_branch: worktree
            .and_then(|value| text(value.get("branch")))
            .map(str::to_string),
        worktree_name: worktree
            .and_then(|value| text(value.get("name")))
            .map(str::to_string),
        parent_project_id: worktree
            .and_then(|value| text(value.get("parentProjectId")))
            .map(str::to_string),
        parent_project_name: worktree
            .and_then(|value| text(value.get("parentProjectName")))
            .map(str::to_string),
    })
}

fn text(value: Option<&serde_json::Value>) -> Option<&str> {
    value
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

pub(super) fn copy_details_from_presentation_session(
    value: &serde_json::Value,
    projects: &HashMap<String, GpuiExtensionProjectMetadata>,
) -> Option<(String, serde_json::Value)> {
    let session = value.as_object()?;
    let session_id = text(session.get("sessionId"))?.to_string();
    let project_id = text(session.get("projectId"));
    let project = project_id.and_then(|id| projects.get(id));
    let session_ref = project_id.map(|project_id| format!("{project_id}:{session_id}"));
    let title = text(session.get("displayTitle"))
        .or_else(|| text(session.get("primaryTitle")))
        .or_else(|| text(session.get("alias")))
        .unwrap_or("Session");
    let alias = text(session.get("alias")).filter(|alias| *alias != title);
    let terminal_title = text(session.get("terminalTitle")).filter(|terminal| *terminal != title);
    let persistence_provider = text(session.get("sessionPersistenceProvider"));
    let persistence_name = text(session.get("sessionPersistenceName"));
    let persistence = match (persistence_provider, persistence_name) {
        (Some(provider), Some(name)) => Some(format!("{provider} ({name})")),
        (Some(provider), None) => Some(provider.to_string()),
        (None, Some(name)) => Some(name.to_string()),
        (None, None) => None,
    };
    let remote_machine = text(session.get("remoteMachine"))
        .or_else(|| text(session.get("remoteMachineName")))
        .or_else(|| project.and_then(|project| project.remote_machine_name.as_deref()));
    Some((
        session_id.clone(),
        serde_json::json!({
            "session": session_ref,
            "title": title,
            "alias": alias,
            "sessionId": session_id,
            "routingId": text(session.get("sessionRoutingId")),
            "kind": text(session.get("sessionKind")).or_else(|| text(session.get("kind"))),
            "status": text(session.get("lifecycleState")).or_else(|| text(session.get("status"))),
            "activity": text(session.get("activityLabel")).or_else(|| text(session.get("activity"))),
            "agent": text(session.get("agentIcon")),
            "agentSessionId": text(session.get("agentSessionId")),
            "terminalTitle": terminal_title,
            "detail": text(session.get("detail")),
            "persistence": persistence,
            "remoteMachine": remote_machine,
            "project": project.map(|project| project.name.as_str()),
            "projectPath": project.and_then(|project| project.path.as_deref()),
            "worktree": project.and_then(|project| project.worktree_name.as_deref()),
            "worktreeBranch": project.and_then(|project| project.worktree_branch.as_deref()),
            "parentProject": project.and_then(|project| project.parent_project_name.as_deref()),
            "lastActive": text(session.get("lastInteractionAt")),
        }),
    ))
}
