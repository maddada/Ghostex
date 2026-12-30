//! The projects the page lists (`hud.projectSettingsProjects`), and the name, icon and hover path
//! each one is drawn with.
use super::super::super::super::native_modal_kit::*;
use super::super::super::fields::{full_value_tooltip, settings_icon};
use super::super::super::palette::SettingsPalette;
use ghostex_gx_protocol::cloud_box::ProjectCloudBoxSettings;
use gpui::{
    AnyElement, InteractiveElement as _, IntoElement as _, ParentElement as _, SharedString,
    Styled as _, div,
};
use serde_json::Value;

const ICON_FOLDER: &str = "modals/settings/folder.svg";
const ICON_BRANCH: &str = "modals/create-worktree/git-branch.svg";

/// `SidebarProjectSettingsItem`.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct ProjectItem {
    pub(crate) project_id: String,
    pub(crate) name: String,
    pub(crate) path: String,
    pub(crate) worktree_command: String,
    pub(crate) beads_display_key: String,
    pub(crate) beads_directory: String,
    pub(crate) docs_directory: String,
    pub(crate) worktree_parent_project_id: Option<String>,
    pub(crate) workspace_id: Option<String>,
    pub(crate) cloud_box: ProjectCloudBoxSettings,
    /// Ghostex made it for its own chats: Main Hub, No project, a GBot's folder.
    pub(crate) ghostex_own: bool,
    /// The icon its sidebar row draws, as a data URL.
    pub(crate) icon_data_url: Option<String>,
    /// The letter or icon chosen for it, drawn in place of that picture.
    pub(crate) icon_tile: Option<ghostex_gx_protocol::ProjectIconTile>,
}

fn text(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn filled(value: &Value, key: &str) -> Option<String> {
    Some(text(value, key)).filter(|text| !text.is_empty())
}

pub(super) fn projects_from_hud(hud: Option<&Value>) -> Vec<ProjectItem> {
    hud.and_then(|hud| hud.get("projectSettingsProjects"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|project| {
            Some(ProjectItem {
                project_id: filled(project, "projectId")?,
                name: text(project, "name"),
                path: text(project, "path"),
                worktree_command: text(project, "worktreeCommand"),
                beads_display_key: text(project, "beadsDisplayKey"),
                beads_directory: text(project, "beadsDirectory"),
                docs_directory: text(project, "docsDirectory"),
                worktree_parent_project_id: filled(project, "worktreeParentProjectId"),
                workspace_id: filled(project, "workspaceId"),
                cloud_box: (project.get("cloudBox").cloned())
                    .and_then(|saved| serde_json::from_value(saved).ok())
                    .unwrap_or_default(),
                ghostex_own: project.get("ghostexOwn").and_then(Value::as_bool) == Some(true),
                icon_data_url: filled(project, "iconDataUrl"),
                icon_tile: project
                    .get("iconTile")
                    .and_then(ghostex_gx_protocol::ProjectIconTile::from_icon),
            })
        })
        .collect()
}

/// The project a worktree belongs to, when the page lists it.
pub(super) fn parent_of<'a>(
    projects: &'a [ProjectItem],
    project: &ProjectItem,
) -> Option<&'a ProjectItem> {
    let parent = project.worktree_parent_project_id.as_ref()?;
    projects.iter().find(|item| &item.project_id == parent)
}

/// A worktree's short name: its folder name without its project's name in front
/// (`Ghostex-fbefda46` under Ghostex reads `fbefda46`).
pub(super) fn worktree_label(project: &ProjectItem, parent: Option<&ProjectItem>) -> String {
    parent
        .and_then(|parent| project.name.strip_prefix(&format!("{}-", parent.name)))
        .filter(|rest| !rest.is_empty())
        .unwrap_or(&project.name)
        .to_string()
}

/// A project's sidebar icon, or a folder when it has none; a worktree under its project shows the
/// branch mark.
pub(super) fn project_icon(
    p: &SettingsPalette,
    project: &ProjectItem,
    worktree: bool,
    size: f32,
) -> AnyElement {
    if worktree {
        return settings_icon(ICON_BRANCH, size - 2.0, p.muted)
            .flex_shrink_0()
            .into_any_element();
    }
    if let Some(tile) = &project.icon_tile {
        return crate::app::native_sidebar::project_tile::glass_tile(
            Some(tile),
            &project.name,
            p.light,
            size,
        );
    }
    let picture = project.icon_data_url.as_deref();
    if let Some(image) = picture.and_then(|url| crate::data_url_image::image(url, false)) {
        return crate::app::native_sidebar::project_tile::project_picture(image, p.light, size);
    }
    settings_icon(ICON_FOLDER, size, p.muted)
        .flex_shrink_0()
        .into_any_element()
}

/// One line of text that shows `full` on hover, masked in Broadcast mode: a project's name can be
/// its folder's, which holds the user name (CDXC:ScreenshotMode 2026-12-16 in
/// app/screenshot_mode.rs).
pub(super) fn line_with_full(
    id: impl Into<SharedString>,
    text: impl Into<String>,
    full: &str,
    color: gpui::Rgba,
) -> AnyElement {
    full_value_tooltip(
        div()
            .id(id.into())
            .min_w_0()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .text_color(hsla(color))
            .child(crate::app::screenshot_mode::masked_string(text)),
        full.to_string(),
    )
    .into_any_element()
}
