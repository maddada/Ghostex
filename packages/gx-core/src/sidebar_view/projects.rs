//! Which projects the list shows, in which order, and what rides on each of them: the parked
//! ones, the icon, the worktree metadata, and the manual order.
//!
//! Ported from `createGpuiPresentationProjectProjectionMetadata` in the deleted
//! `gxserver-runtime/helpers/presentation-projection.ts` (see git history).
//!
//! SEE-ALSO: packages/shared/project-worktree-order.ts (deleted 2026-10-01),
//! packages/shared/gxserver-presentation-sidebar-projection.ts (deleted 2026-10-01)
//! (`orderGxserverPresentationSidebarProjects`).

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use ghostex_gx_protocol::PresentationProject;
use serde_json::Value;

use crate::presentation_store::MachinePresentation;

use super::text::js_trim;
use super::view::WorktreeView;
use crate::project_docs::{
    order_projects_with_worktrees as order_items_with_worktrees, ProjectOrderItem,
};
use ghostex_gx_protocol::{project_ghost_color, project_letter, ProjectIconTile};

/// What the projection knows about one project beside its daemon row.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ProjectOverlay {
    pub(crate) icon_data_url: Option<Arc<str>>,
    /// The letter or icon chosen for it, drawn in place of that picture.
    pub(crate) icon_tile: Option<ProjectIconTile>,
    pub(crate) ghost_color: Option<String>,
    /// The Hermes profile a bot project stands for (`default` for `HERMES_HOME` itself).
    pub(crate) bot_profile: Option<String>,
    pub(crate) order_index: Option<usize>,
    pub(crate) worktree: Option<WorktreeView>,
}

impl ProjectOverlay {
    /// Whether the fields read by `ProjectContextInput` are identical (ignores `order_index` and
    /// short-circuits identical `Arc<str>` icons via pointer equality).
    pub(crate) fn same_context(&self, other: &Self) -> bool {
        same_opt_arc_str(&self.icon_data_url, &other.icon_data_url)
            && self.icon_tile == other.icon_tile
            && self.ghost_color == other.ghost_color
            && self.bot_profile == other.bot_profile
            && self.worktree == other.worktree
    }
}

fn same_opt_arc_str(left: &Option<Arc<str>>, right: &Option<Arc<str>>) -> bool {
    match (left, right) {
        (None, None) => true,
        (Some(a), Some(b)) => Arc::ptr_eq(a, b) || a == b,
        _ => false,
    }
}

/// Every project fact the list needs, rebuilt when a project, a domain row, or the manual order
/// changes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ProjectMeta {
    pub(crate) overlays: BTreeMap<String, ProjectOverlay>,
    pub(crate) hidden_project_ids: BTreeSet<String>,
    /// Visible projects in sidebar order, worktrees under their parents.
    pub(crate) project_order: Vec<String>,
    /// Visible bot projects in sidebar order, which Bots mode lists instead of `project_order`.
    pub(crate) bot_order: Vec<String>,
    /// GBots' projects (`gbotsBot`), as All GBots draws them (gbots.rs).
    pub(crate) gbot_order: Vec<String>,
    /// `project_order` with the GBots among it, each where the user dropped it (gbots.rs
    /// `among_projects`).
    pub(crate) order_with_gbots: Vec<String>,
    /// Precomputed count of visible worktrees in `project_order` per raw `parent_project_id`,
    /// avoiding an O(N^2) scan in `project_context` across hundreds of projects.
    pub(crate) worktree_counts: HashMap<String, usize>,
    /// How many projects the Projects settings page would list; the empty state reads it.
    pub(crate) project_settings_count: usize,
}

impl ProjectMeta {
    pub(crate) fn overlay(&self, project_id: &str) -> Option<&ProjectOverlay> {
        self.overlays.get(project_id)
    }

    pub(crate) fn worktree_count(&self, owner_id: &str) -> usize {
        self.worktree_counts.get(owner_id).copied().unwrap_or(0)
    }

    /// Whether two `ProjectMeta`s give the same context overlay for `project_id`.
    pub(crate) fn same_project_overlay(&self, other: &Self, project_id: &str) -> bool {
        match (self.overlay(project_id), other.overlay(project_id)) {
            (None, None) => true,
            (Some(a), Some(b)) => a.same_context(b),
            _ => false,
        }
    }

    /// Every project that gets a project group: projects with the GBots among them, then Hermes'
    /// bots. Every kind is built in either mode; `assemble` draws the kind the mode lists, the way
    /// it applies a Space.
    pub(crate) fn grouped_project_ids(&self) -> impl Iterator<Item = &String> {
        self.order_with_gbots.iter().chain(&self.bot_order)
    }

    pub(crate) fn is_gbot(&self, project_id: &str) -> bool {
        self.gbot_order.iter().any(|id| id == project_id)
    }

    pub(crate) fn bot_profile(&self, project_id: &str) -> Option<&str> {
        self.overlay(project_id)?.bot_profile.as_deref()
    }
}

fn string_field(value: Option<&Value>, key: &str) -> Option<String> {
    let text = value?.get(key)?.as_str()?;
    let trimmed = js_trim(text);
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

fn boolean_field(value: Option<&Value>, key: &str) -> Option<bool> {
    value?.get(key)?.as_bool()
}

/// `normalizeGpuiProjectPath`.
fn normalize_project_path(value: Option<&str>) -> Option<String> {
    let trimmed = js_trim(value?);
    if trimmed.is_empty() {
        return None;
    }
    Some(trimmed.trim_end_matches('/').to_string())
}

/// `normalizeGpuiPathForProjectComparison`.
fn path_for_comparison(value: &str) -> Cow<'_, str> {
    let trimmed = js_trim(value);
    let stripped = trimmed.trim_end_matches('/');
    if stripped.is_empty() {
        Cow::Borrowed(trimmed)
    } else {
        Cow::Borrowed(stripped)
    }
}

/// The icon a project's sidebar row draws, as a data URL: the image set for the project, else the
/// one gxserver found in its folder. Settings > Projects draws the same icon.
pub fn project_sidebar_icon_data_url(
    machine: &MachinePresentation,
    project_id: &str,
) -> Option<String> {
    chosen_icon_of(machine, project_id)
        .and_then(|chosen| chosen.data_url)
        .map(|url| url.as_ref().to_string())
        .or_else(|| {
            machine
                .loaded()?
                .project(project_id)?
                .discovered_icon_data_url
                .clone()
        })
}

/// Whether Ghostex made `project` for its own chats: Main Hub, Ask Ghostex AI's folder, No project,
/// a GBot's folder or Autopilot's.
pub fn is_ghostex_own_project(project: &PresentationProject) -> bool {
    super::home_space::stands_at_home(project)
        || project.gbots_project
        || project.gbots_bot.is_some()
        || project.autopilot_supervisor_project
}

/// The letter or icon chosen for a project, which a tile of its own draws in place of the picture
/// [`project_sidebar_icon_data_url`] answers.
pub fn project_sidebar_icon_tile(
    machine: &MachinePresentation,
    project_id: &str,
) -> Option<ProjectIconTile> {
    chosen_icon_of(machine, project_id)?.tile
}

/// What the user chose for a project in Edit Project.
#[derive(Clone)]
struct ChosenIcon {
    data_url: Option<Arc<str>>,
    tile: Option<ProjectIconTile>,
}

impl ChosenIcon {
    /// `None` while the project is on Automatic.
    fn of(machine: &MachinePresentation, project_id: &str, project: &Value) -> Option<Self> {
        let chosen = Self {
            data_url: machine.domain_project_icon_url(project_id),
            tile: project.get("identityIcon").and_then(ProjectIconTile::read),
        };
        (chosen.data_url.is_some() || chosen.tile.is_some()).then_some(chosen)
    }

    /// The icon chosen for `parent`, as its worktrees' rows draw it.
    ///
    /// CDXC:Icons 2026-12-25 WHY: a worktree has no Edit Project of its own and shares only the logo gxserver finds in the main checkout, so without this it kept that logo after the user chose an icon for its project. The project's choice wins over whatever the worktree's own record holds. The phone does the same in apps/mobile/app/src/contract/mobileSummary/parseSummary.ts.
    fn for_worktree_of(
        machine: &MachinePresentation,
        parent_id: &str,
        parent: &Value,
    ) -> Option<Self> {
        let mut chosen = Self::of(machine, parent_id, parent)?;
        if let Some(tile) = chosen.tile.as_mut().filter(|tile| tile.icon.is_none()) {
            tile.letter = parent
                .get("name")
                .and_then(Value::as_str)
                .map(project_letter);
        }
        Some(chosen)
    }
}

/// The icon chosen for a project: a worktree's is its project's, when that has one.
fn chosen_icon_of(machine: &MachinePresentation, project_id: &str) -> Option<ChosenIcon> {
    let project = machine.domain_project(project_id)?;
    string_field(project.get("worktree"), "parentProjectId")
        .and_then(|parent_id| {
            let parent = machine.domain_project(&parent_id)?;
            ChosenIcon::for_worktree_of(machine, &parent_id, parent)
        })
        .or_else(|| ChosenIcon::of(machine, project_id, project))
}

/// `gpuiPresentationProjectIconDataUrl`: the user's attached image, else the stored data URL. A
/// typed image icon whose data URL does not validate is no icon at all, and the legacy field is
/// read instead (`normalizeWorkspaceProjectIcon` returns nothing for it).
pub(crate) fn extract_project_icon_data_url(project: &Value) -> Option<&str> {
    let identity_icon = project.get("identityIcon")?;
    let icon = identity_icon.get("icon");
    if icon
        .and_then(|icon| icon.get("kind"))
        .and_then(Value::as_str)
        == Some("image")
    {
        if let Some(data_url) = icon
            .and_then(|icon| icon.get("dataUrl"))
            .and_then(Value::as_str)
            .filter(|value| is_project_icon_data_url(value))
        {
            return Some(data_url);
        }
    }
    identity_icon
        .get("iconDataUrl")
        .and_then(Value::as_str)
        .filter(|value| is_project_icon_data_url(value))
}

/// `normalizeWorkspaceProjectIconDataUrl`: `^data:image\/(?:png|svg\+xml);base64,`.
fn is_project_icon_data_url(value: &str) -> bool {
    value.starts_with("data:image/png;base64,") || value.starts_with("data:image/svg+xml;base64,")
}

/// `normalizeGpuiSidebarWorktreeMetadata`: every field is required.
pub(super) fn normalize_worktree(worktree: Option<&Value>) -> Option<WorktreeView> {
    Some(WorktreeView {
        branch: string_field(worktree, "branch")?,
        name: string_field(worktree, "name")?,
        parent_project_id: string_field(worktree, "parentProjectId")?,
        parent_project_name: string_field(worktree, "parentProjectName")?,
        parent_project_path: string_field(worktree, "parentProjectPath")?,
    })
}

/// One candidate parent project for `resolveGpuiProjectWorktreeParentMetadata`.
struct ParentCandidate<'a> {
    project_id: &'a str,
    name: Option<&'a str>,
    path: Option<&'a str>,
}

/// `resolveGpuiProjectWorktreeParentMetadata`: point the worktree at the project that really owns
/// its parent path, when one is registered.
fn resolve_worktree_parent(
    worktree: Option<WorktreeView>,
    candidates_by_path: &HashMap<Cow<'_, str>, Vec<ParentCandidate<'_>>>,
) -> Option<WorktreeView> {
    let worktree = worktree?;
    let parent_path = path_for_comparison(&worktree.parent_project_path);
    let canonical = candidates_by_path
        .get(parent_path.as_ref())
        .and_then(|bucket| {
            bucket
                .iter()
                .find(|candidate| candidate.project_id != worktree.parent_project_id)
        });
    let Some(canonical) = canonical else {
        return Some(worktree);
    };
    let name = canonical
        .name
        .map(js_trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string);
    let path = canonical
        .path
        .map(js_trim)
        .filter(|path| !path.is_empty())
        .map(str::to_string);
    Some(WorktreeView {
        parent_project_id: canonical.project_id.to_string(),
        parent_project_name: name.unwrap_or(worktree.parent_project_name),
        parent_project_path: path.unwrap_or(worktree.parent_project_path),
        ..worktree
    })
}

fn build_parent_candidates<'a>(
    loaded: &'a crate::presentation_store::LoadedPresentation,
    machine: &'a MachinePresentation,
) -> HashMap<Cow<'a, str>, Vec<ParentCandidate<'a>>> {
    let mut candidates_by_path: HashMap<Cow<'a, str>, Vec<ParentCandidate<'a>>> =
        HashMap::with_capacity(loaded.projects().len() + machine.domain_projects.len());
    for project in loaded.projects() {
        if string_field(project.worktree.as_ref(), "parentProjectId").is_some() {
            continue;
        }
        let Some(path) = project.path.as_deref().filter(|path| !path.is_empty()) else {
            continue;
        };
        candidates_by_path
            .entry(path_for_comparison(path))
            .or_default()
            .push(ParentCandidate {
                project_id: project.project_id.as_str(),
                name: Some(project.title.as_str()),
                path: Some(path),
            });
    }
    for (project_id, project) in &machine.domain_projects {
        if string_field(project.get("worktree"), "parentProjectId").is_some() {
            continue;
        }
        let Some(path) = project
            .get("path")
            .and_then(Value::as_str)
            .filter(|path| !path.is_empty())
        else {
            continue;
        };
        candidates_by_path
            .entry(path_for_comparison(path))
            .or_default()
            .push(ParentCandidate {
                project_id: project_id.as_str(),
                name: project.get("name").and_then(Value::as_str),
                path: Some(path),
            });
    }
    candidates_by_path
}

/// Computes the overlay for a single project without building overlays or ordering for all other
/// projects on the machine (`active_project_context.rs`).
pub(crate) fn project_overlay_for(
    machine: &MachinePresentation,
    project_id: &str,
) -> Option<ProjectOverlay> {
    let loaded = machine.loaded()?;
    let domain = machine.domain_project(project_id);
    let presented = loaded.project(project_id);
    let domain_wt = domain.and_then(|project| normalize_worktree(project.get("worktree")));
    let loaded_wt = presented.and_then(|project| normalize_worktree(project.worktree.as_ref()));
    let raw_wt = loaded_wt.or(domain_wt);
    let worktree = if raw_wt.is_some() {
        let candidates = build_parent_candidates(loaded, machine);
        resolve_worktree_parent(raw_wt, &candidates)
    } else {
        None
    };
    let mut overlay = ProjectOverlay {
        icon_data_url: domain.and_then(|_| machine.domain_project_icon_url(project_id)),
        icon_tile: domain
            .and_then(|project| project.get("identityIcon"))
            .and_then(ProjectIconTile::read),
        ghost_color: domain
            .and_then(|project| project.get("identityIcon"))
            .and_then(project_ghost_color),
        bot_profile: presented.and_then(|project| project.bot_profile.clone()),
        order_index: None,
        worktree,
    };
    if let Some(worktree) = overlay.worktree.as_ref() {
        if let Some(chosen) = machine
            .domain_project(&worktree.parent_project_id)
            .and_then(|parent| {
                ChosenIcon::for_worktree_of(machine, &worktree.parent_project_id, parent)
            })
        {
            overlay.icon_data_url = chosen.data_url;
            overlay.icon_tile = chosen.tile;
        }
    }
    let has_any = overlay.icon_data_url.is_some()
        || overlay.icon_tile.is_some()
        || overlay.ghost_color.is_some()
        || overlay.bot_profile.is_some()
        || overlay.worktree.is_some();
    has_any.then_some(overlay)
}

/// Builds every project fact of one machine.
///
/// `parked_project_ids` are the projects the daemon keeps as Recent Projects. They are normally
/// out of the presentation already, but the list is the authoritative one, so a project that is
/// still in a snapshot while it is being parked is hidden here too.
pub(crate) fn build_project_meta(
    machine: &MachinePresentation,
    project_order: &[String],
    parked_project_ids: &BTreeSet<String>,
) -> ProjectMeta {
    let mut meta = ProjectMeta {
        hidden_project_ids: parked_project_ids.clone(),
        ..ProjectMeta::default()
    };
    let Some(loaded) = machine.loaded() else {
        return meta;
    };
    let order_index: HashMap<&str, usize> = project_order
        .iter()
        .enumerate()
        .filter_map(|(index, name)| {
            let project_id = super::gbots::project_of_place(name);
            let project = loaded.project(project_id);
            let is_gbot = project.is_some_and(|project| project.gbots_bot.is_some());
            (super::gbots::place_name(is_gbot, project_id) == *name).then_some((project_id, index))
        })
        .collect();
    let has_any_worktree = loaded.projects().iter().any(|p| p.worktree.is_some())
        || machine
            .domain_projects
            .values()
            .any(|p| p.get("worktree").is_some_and(|w| !w.is_null()));
    let candidates_by_path = if has_any_worktree {
        build_parent_candidates(loaded, machine)
    } else {
        HashMap::new()
    };

    for (project_id, project) in &machine.domain_projects {
        let worktree = if has_any_worktree {
            resolve_worktree_parent(
                normalize_worktree(project.get("worktree")),
                &candidates_by_path,
            )
        } else {
            None
        };
        if boolean_field(Some(project), "isRecentProject") == Some(true) {
            meta.hidden_project_ids.insert(project_id.clone());
        }
        merge_overlay(
            &mut meta.overlays,
            project_id,
            ProjectOverlayPatch {
                icon_data_url: machine.domain_project_icon_url(project_id),
                icon_tile: project.get("identityIcon").and_then(ProjectIconTile::read),
                ghost_color: project.get("identityIcon").and_then(project_ghost_color),
                order_index: order_index.get(project_id.as_str()).copied(),
                worktree,
                ..ProjectOverlayPatch::default()
            },
        );
    }
    for project in loaded.projects() {
        // CDXC:GBots 2026-11-09 WHY:
        // A GBot's project is its folder, never one of the user's projects: while GBots are on it is drawn as the bot's row under Chief of Staff (gbots.rs), and while they are off (`gbotsProject` without `gbotsBot`) nothing of it shows.
        if project.gbots_project && project.gbots_bot.is_none() {
            meta.hidden_project_ids.insert(project.project_id.clone());
        }
        let index = order_index.get(project.project_id.as_str()).copied();
        let worktree = if has_any_worktree {
            resolve_worktree_parent(
                normalize_worktree(project.worktree.as_ref()),
                &candidates_by_path,
            )
        } else {
            None
        };
        // CDXC:Bots 2026-09-26 WHY:
        // A bot is an ordinary gxserver project flagged in `launchSettings` (`isBot`, `botProfile`), so no schema migration and no `systemKind` value is needed.
        // The presentation row carries the profile (`botProfile`), which every client holds from its first frame.
        let bot_profile = project.bot_profile.clone();
        if index.is_some() || worktree.is_some() || bot_profile.is_some() {
            merge_overlay(
                &mut meta.overlays,
                &project.project_id,
                ProjectOverlayPatch {
                    order_index: index,
                    worktree,
                    bot_profile,
                    ..ProjectOverlayPatch::default()
                },
            );
        }
    }

    if has_any_worktree {
        // Cache parent chosen icons per parent_project_id so hundreds of worktrees share the
        // parent's `Arc<str>` icon without re-reading JSON or copying base64 strings.
        let mut parent_chosen: HashMap<&str, Option<ChosenIcon>> = HashMap::new();
        for overlay in meta.overlays.values_mut() {
            let Some(parent_id) = overlay
                .worktree
                .as_ref()
                .map(|worktree| worktree.parent_project_id.as_str())
            else {
                continue;
            };
            let chosen = parent_chosen
                .entry(parent_id)
                .or_insert_with(|| {
                    machine
                        .domain_project(parent_id)
                        .and_then(|parent| ChosenIcon::for_worktree_of(machine, parent_id, parent))
                })
                .clone();
            if let Some(chosen) = chosen {
                overlay.icon_data_url = chosen.data_url;
                overlay.icon_tile = chosen.tile;
            }
        }
    }

    let visible: Vec<&PresentationProject> = loaded
        .projects()
        .iter()
        .filter(|project| {
            !meta.hidden_project_ids.contains(&project.project_id)
                && !machine.is_project_hidden(&project.project_id)
        })
        .collect();
    let (gbots, visible): (Vec<&PresentationProject>, Vec<&PresentationProject>) = visible
        .iter()
        .copied()
        .partition(|project| project.gbots_bot.is_some());
    let (bots, projects): (Vec<&PresentationProject>, Vec<&PresentationProject>) = visible
        .iter()
        .copied()
        .partition(|project| meta.bot_profile(&project.project_id).is_some());
    meta.gbot_order = super::gbots::order_gbot_projects(gbots.clone());
    let project_order = order_sidebar_projects(projects.into_iter(), &meta);
    meta.order_with_gbots = super::gbots::among_projects(
        &project_order,
        gbots,
        |project_id| meta.overlay(project_id)?.order_index,
        |project_id| {
            meta.overlay(project_id)
                .is_some_and(|overlay| overlay.worktree.is_some())
        },
    );
    let bot_order = order_sidebar_projects(bots.into_iter(), &meta);
    let mut worktree_counts: HashMap<String, usize> = HashMap::new();
    for project_id in &project_order {
        if let Some(parent_id) = meta
            .overlay(project_id)
            .and_then(|overlay| overlay.worktree.as_ref())
            .map(|worktree| worktree.parent_project_id.as_str())
        {
            *worktree_counts.entry(parent_id.to_string()).or_insert(0) += 1;
        }
    }
    meta.worktree_counts = worktree_counts;
    meta.project_order = project_order;
    meta.bot_order = bot_order;
    meta.project_settings_count = project_settings_count(machine);
    meta
}

/// Merges one patch into a project's overlay, creating it only when the patch says something
/// (`mergeGpuiPresentationProjectOverlay`).
fn merge_overlay(
    overlays: &mut BTreeMap<String, ProjectOverlay>,
    project_id: &str,
    patch: ProjectOverlayPatch,
) {
    if !overlays.contains_key(project_id) && patch.is_empty() {
        return;
    }
    let overlay = overlays.entry(project_id.to_string()).or_default();
    if let Some(icon_data_url) = patch.icon_data_url {
        overlay.icon_data_url = Some(icon_data_url);
    }
    if let Some(icon_tile) = patch.icon_tile {
        overlay.icon_tile = Some(icon_tile);
    }
    if let Some(ghost_color) = patch.ghost_color {
        overlay.ghost_color = Some(ghost_color);
    }
    if let Some(bot_profile) = patch.bot_profile {
        overlay.bot_profile = Some(bot_profile);
    }
    if let Some(order_index) = patch.order_index {
        overlay.order_index = Some(order_index);
    }
    if let Some(worktree) = patch.worktree {
        overlay.worktree = Some(worktree);
    }
}

#[derive(Default)]
struct ProjectOverlayPatch {
    icon_data_url: Option<Arc<str>>,
    icon_tile: Option<ProjectIconTile>,
    ghost_color: Option<String>,
    bot_profile: Option<String>,
    order_index: Option<usize>,
    worktree: Option<WorktreeView>,
}

impl ProjectOverlayPatch {
    fn is_empty(&self) -> bool {
        self.icon_data_url.is_none()
            && self.icon_tile.is_none()
            && self.ghost_color.is_none()
            && self.bot_profile.is_none()
            && self.order_index.is_none()
            && self.worktree.is_none()
    }
}

/// `orderGxserverPresentationSidebarProjects`: the manual order when there is one, else the
/// daemon's sort key, then worktrees under their parent projects.
///
/// CDXC:StateSync 2026-09-20 SEE-ALSO:
/// packages/shared/gxserver-presentation-sidebar-projection.ts (deleted 2026-10-01) compares these keys with `localeCompare`, which in the desktop's QuickJS was NFC normalization plus a code-point comparison, so the byte order used here is the same order for every string a daemon sends today. It is NOT the same in V8, whose `localeCompare` collates through ICU, so the web build and any other V8 consumer of this crate (M9) needs the difference decided on purpose rather than rediscovered; a string that is not in NFC already differs even on the desktop.
fn order_sidebar_projects<'a>(
    projects: impl Iterator<Item = &'a PresentationProject>,
    meta: &ProjectMeta,
) -> Vec<String> {
    let mut ordered: Vec<&PresentationProject> = projects.collect();
    ordered.sort_by(|left, right| {
        let left_index = meta.overlay(&left.project_id).and_then(|o| o.order_index);
        let right_index = meta.overlay(&right.project_id).and_then(|o| o.order_index);
        if left_index.is_some() || right_index.is_some() {
            return left_index
                .unwrap_or(usize::MAX)
                .cmp(&right_index.unwrap_or(usize::MAX));
        }
        left.sort_key
            .cmp(&right.sort_key)
            .then_with(|| {
                right
                    .updated_at
                    .as_deref()
                    .unwrap_or("")
                    .cmp(left.updated_at.as_deref().unwrap_or(""))
            })
            .then_with(|| left.project_id.cmp(&right.project_id))
    });
    let ids: Vec<String> = ordered
        .iter()
        .map(|project| project.project_id.clone())
        .collect();
    order_projects_with_worktrees(&ids, meta)
}

/// `orderProjectsWithWorktrees` over ids, built into the items the shared rule takes.
///
/// CDXC:Worktrees 2026-09-21 WHY:
/// The rule itself is `crate::project_docs::order_projects_with_worktrees`, shared with the project
/// drag. It used to be written twice, once here over ids and once (from M5 piece 7d) over the
/// items a drag needs, and the two must agree exactly: the list nests a worktree under its parent
/// and a drop has to land it in the same place. One row per project here, so `order_id` is the
/// project id.
fn order_projects_with_worktrees(ids: &[String], meta: &ProjectMeta) -> Vec<String> {
    let items: Vec<ProjectOrderItem> = ids
        .iter()
        .map(|project_id| {
            let overlay = meta.overlay(project_id);
            ProjectOrderItem {
                order_id: project_id.clone(),
                project_id: project_id.clone(),
                parent_project_id: overlay
                    .and_then(|overlay| overlay.worktree.as_ref())
                    .map(|worktree| worktree.parent_project_id.clone()),
            }
        })
        .collect();
    order_items_with_worktrees(&items)
        .into_iter()
        .map(|item| item.project_id)
        .collect()
}

/// `createGpuiProjectSettingsProjects(...).length`.
fn project_settings_count(machine: &MachinePresentation) -> usize {
    if !machine.domain_projects.is_empty() {
        return machine
            .domain_projects
            .values()
            .filter(|project| {
                normalize_project_path(project.get("path").and_then(Value::as_str)).is_some()
                    && boolean_field(Some(project), "isRecentProject") != Some(true)
            })
            .count();
    }
    machine
        .loaded()
        .map(|loaded| {
            loaded
                .projects()
                .iter()
                .filter(|project| normalize_project_path(project.path.as_deref()).is_some())
                .count()
        })
        .unwrap_or_default()
}
