//! The list the Projects page opens on: every project with what it does its own way, its worktrees
//! under it, and a Find field once there are more than a few. A row opens the project's page
//! (project_page.rs).
use super::super::super::super::native_modal_kit::*;
use super::super::super::fields::{
    FieldStates, ROW_MIN_HEIGHT, ROW_PADDING_X, ROW_PADDING_Y, filter_by_score, icon,
    settings_icon, settings_note_row, settings_section, settings_text_input_with_trailing,
};
use super::super::super::page::PageBlock;
use super::super::super::palette::SettingsPalette;
use super::ProjectsTab;
use super::items::{ProjectItem, line_with_full, project_icon, worktree_label};
use super::project_page::changes_label;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use gpui_component::{h_flex, v_flex};
use serde_json::Value;
use std::collections::HashSet;

pub(super) const LIST_ANCHOR: &str = "projectList";
const FIND_FIELD: &str = "projects-find";
const FIND_WIDTH: f32 = 220.0;
/// From this many projects on, the list has its Find field.
const FIND_FROM: usize = 5;
/// The worktrees a project lists before "N more".
const WORKTREES_SHOWN: usize = 2;
/// The projects listed before "Show N more", and how many there have to be for that row.
const PROJECTS_SHOWN: usize = 10;
const SHORTEN_FROM: usize = 13;
const ICON_SIZE: f32 = 18.0;
const ICON_GAP: f32 = 12.0;

/// One row of the list. The numbers are places in the project list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ListRow {
    Project(usize),
    Worktree(usize),
    /// "N more" under the project at `under`.
    MoreWorktrees {
        under: usize,
        hidden: usize,
    },
    /// "Show N more" at the end.
    MoreProjects(usize),
}

/// What the list was asked to show.
struct ListView<'a> {
    query: &'a str,
    /// The project of the window Settings opened from.
    current: &'a str,
    /// The projects with every worktree listed.
    expanded: &'a HashSet<String>,
    every_project: bool,
}

/// The rows of the list. Without a query: the project being worked in first, then the others in
/// sidebar order, each followed by its first worktrees. With one: the projects that match by name
/// or path, or that have a worktree that does, best match first, each with its matching worktrees.
/// A worktree whose project isn't listed stands alone.
fn list_rows(projects: &[ProjectItem], view: &ListView) -> Vec<ListRow> {
    let parents: Vec<Option<usize>> = projects
        .iter()
        .map(|project| {
            let parent = project.worktree_parent_project_id.as_ref()?;
            projects.iter().position(|candidate| {
                &candidate.project_id == parent && candidate.worktree_parent_project_id.is_none()
            })
        })
        .collect();
    let values: Vec<String> = projects
        .iter()
        .map(|project| format!("{} {}", project.name, project.path))
        .collect();
    // Each project's place in the search (0 is best); every project matches an empty query.
    let mut rank: Vec<Option<usize>> = vec![None; projects.len()];
    for (position, index) in filter_by_score(&values, view.query).into_iter().enumerate() {
        rank[index] = Some(position);
    }
    let searching = !view.query.trim().is_empty();
    let is_current = |index: usize| projects[index].project_id == view.current;
    let mut groups: Vec<(bool, usize, usize)> = (0..projects.len())
        .filter(|index| parents[*index].is_none())
        .filter_map(|top| {
            let own = || {
                (0..projects.len()).filter(|index| *index == top || parents[*index] == Some(top))
            };
            let best = own().filter_map(|index| rank[index]).min()?;
            let later = searching || !own().any(is_current);
            Some((later, best, top))
        })
        .collect();
    groups.sort();
    let shown_groups = if searching || view.every_project || groups.len() < SHORTEN_FROM {
        groups.len()
    } else {
        PROJECTS_SHOWN
    };
    let mut rows = Vec::new();
    for (_, _, top) in groups.iter().take(shown_groups) {
        let top = *top;
        rows.push(ListRow::Project(top));
        let worktrees: Vec<usize> = (0..projects.len())
            .filter(|index| parents[*index] == Some(top))
            .filter(|index| !searching || rank[*index].is_some())
            .collect();
        let current_hidden = worktrees
            .iter()
            .skip(WORKTREES_SHOWN)
            .any(|index| is_current(*index));
        let show_all = searching
            || current_hidden
            || worktrees.len() <= WORKTREES_SHOWN + 1
            || view.expanded.contains(&projects[top].project_id);
        let shown = if show_all {
            worktrees.len()
        } else {
            WORKTREES_SHOWN
        };
        rows.extend(
            worktrees
                .iter()
                .take(shown)
                .map(|index| ListRow::Worktree(*index)),
        );
        if shown < worktrees.len() {
            rows.push(ListRow::MoreWorktrees {
                under: top,
                hidden: worktrees.len() - shown,
            });
        }
    }
    if shown_groups < groups.len() {
        rows.push(ListRow::MoreProjects(groups.len() - shown_groups));
    }
    rows
}

impl ProjectsTab {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn list_block(
        &mut self,
        p: &SettingsPalette,
        projects: &[ProjectItem],
        current: &str,
        custom_views: &Value,
        beads_on: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<PageBlock> {
        let find = (projects.len() >= FIND_FROM).then(|| self.find_field(p, window, cx));
        let rows = list_rows(
            projects,
            &ListView {
                query: if find.is_some() { &self.find } else { "" },
                current,
                expanded: &self.expanded_worktrees,
                every_project: self.every_project,
            },
        );
        let mut drawn: Vec<AnyElement> = rows
            .into_iter()
            .map(|row| match row {
                ListRow::Project(index) => self.project_row(
                    p,
                    projects,
                    &projects[index],
                    None,
                    custom_views,
                    beads_on,
                    cx,
                ),
                ListRow::Worktree(index) => {
                    let project = &projects[index];
                    let parent = super::items::parent_of(projects, project);
                    self.project_row(p, projects, project, parent, custom_views, beads_on, cx)
                }
                ListRow::MoreWorktrees { under, hidden } => {
                    let parent = projects[under].project_id.clone();
                    more_row(
                        p,
                        format!("projects-more-worktrees-{parent}"),
                        ghostex_i18n::tr_args("{count} more", &[("count", &hidden.to_string())]),
                        true,
                        move |tab, cx| {
                            tab.expanded_worktrees.insert(parent.clone());
                            cx.notify();
                        },
                        cx,
                    )
                }
                ListRow::MoreProjects(hidden) => more_row(
                    p,
                    "projects-more-projects".to_string(),
                    ghostex_i18n::tr_args("Show {count} more", &[("count", &hidden.to_string())]),
                    false,
                    |tab, cx| {
                        tab.every_project = true;
                        cx.notify();
                    },
                    cx,
                ),
            })
            .collect();
        if drawn.is_empty() {
            drawn.push(settings_note_row(p, "No project has that name"));
        }
        settings_section(p, "Pick a project", None, find, drawn)
            .map(|section| PageBlock::section(LIST_ANCHOR, section))
    }

    fn find_field(
        &mut self,
        p: &SettingsPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let typed = self.find.clone();
        let state = FieldStates::text_state(
            self,
            &SharedString::from(FIND_FIELD),
            &typed,
            Some(ghostex_i18n::tr("Find a project")),
            |tab: &mut Self, typed, _window, cx| {
                tab.find = typed;
                cx.notify();
            },
            window,
            cx,
        );
        let glass = settings_icon(icon::SEARCH, 15.0, p.muted).into_any_element();
        settings_text_input_with_trailing(
            p,
            &state,
            Some(FIND_WIDTH),
            false,
            false,
            Some(glass),
            window,
            cx,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn project_row(
        &mut self,
        p: &SettingsPalette,
        projects: &[ProjectItem],
        project: &ProjectItem,
        parent: Option<&ProjectItem>,
        custom_views: &Value,
        beads_on: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = format!("projects-list-{}", project.project_id);
        let changes = self.changes(projects, project, custom_views, beads_on);
        // Not one of the changes counted beside it: Put back leaves a cloud box alone.
        let cloud_box = (self.has_own_cloud_box(project, parent, cx))
            .then(|| ghostex_i18n::tr("Cloud box").to_string());
        let line = if !changes.is_empty() || cloud_box.is_some() {
            (changes.iter().map(|change| change.name()))
                .chain(cloud_box)
                .collect::<Vec<_>>()
                .join(", ")
        } else if let Some(parent) = parent {
            ghostex_i18n::tr_args("Worktree of {project}", &[("project", &parent.name)])
        } else {
            ghostex_i18n::tr("Same as every project").to_string()
        };
        let name = worktree_label(project, parent);
        let full_name = if project.path.is_empty() {
            &project.name
        } else {
            &project.path
        };
        let text = v_flex()
            .flex_1()
            .min_w_0()
            .gap(px(2.0))
            .child(
                div()
                    .text_size(px(14.0))
                    .line_height(px(18.9))
                    .child(line_with_full(
                        format!("{id}-name"),
                        name.clone(),
                        full_name,
                        p.foreground,
                    )),
            )
            .child(
                div()
                    .text_size(px(13.0))
                    .line_height(px(17.5))
                    .child(line_with_full(
                        format!("{id}-line"),
                        line.clone(),
                        &line,
                        p.muted,
                    )),
            );
        let hover = p.raised_hover;
        let ring = ui_focus_ring_inset(p.ring);
        let project_id = project.project_id.clone();
        h_flex()
            .id(SharedString::from(id.clone()))
            .role(gpui::Role::Button)
            .aria_label(SharedString::from(name))
            .focusable()
            .tab_stop(true)
            .focus_visible(move |this| this.shadow(ring))
            // A mouse press leaves the focus where it was.
            .on_mouse_down(gpui::MouseButton::Left, |_, window, _| {
                window.prevent_default()
            })
            .w_full()
            .min_h(px(ROW_MIN_HEIGHT))
            .px(px(ROW_PADDING_X))
            .py(px(ROW_PADDING_Y))
            .when(parent.is_some(), |row| {
                row.pl(px(ROW_PADDING_X + ICON_SIZE + ICON_GAP))
            })
            .gap(px(ICON_GAP))
            .items_center()
            .cursor_pointer()
            .hover(move |this| this.bg(hsla(hover)))
            .on_press(cx, move |tab: &mut Self, window, cx| {
                tab.show_project(&project_id, window, cx)
            })
            .child(
                div()
                    .flex_shrink_0()
                    .w(px(ICON_SIZE))
                    .flex()
                    .justify_center()
                    .child(project_icon(p, project, parent.is_some(), ICON_SIZE)),
            )
            .child(text)
            .children(changes_label(changes.len()).map(|label| {
                div()
                    .flex_shrink_0()
                    .text_size(px(13.0))
                    .line_height(px(18.0))
                    .text_color(hsla(p.muted))
                    .child(label)
            }))
            .child(settings_icon(icon::CHEVRON_RIGHT, 16.0, p.muted).flex_shrink_0())
            .into_any_element()
    }
}

/// A row that lists what the list left out.
fn more_row(
    p: &SettingsPalette,
    id: String,
    label: String,
    under_a_project: bool,
    on_press: impl Fn(&mut ProjectsTab, &mut Context<ProjectsTab>) + 'static,
    cx: &mut Context<ProjectsTab>,
) -> AnyElement {
    let hover = p.raised_hover;
    let ring = ui_focus_ring_inset(p.ring);
    let indent = if under_a_project {
        2.0 * (ICON_SIZE + ICON_GAP)
    } else {
        ICON_SIZE + ICON_GAP
    };
    h_flex()
        .id(SharedString::from(id))
        .role(gpui::Role::Button)
        .aria_label(SharedString::from(label.clone()))
        .focusable()
        .tab_stop(true)
        .focus_visible(move |this| this.shadow(ring))
        .on_mouse_down(gpui::MouseButton::Left, |_, window, _| {
            window.prevent_default()
        })
        .w_full()
        .min_h(px(40.0))
        .pl(px(ROW_PADDING_X + indent))
        .pr(px(ROW_PADDING_X))
        .items_center()
        .cursor_pointer()
        .text_size(px(13.0))
        .line_height(px(18.0))
        .text_color(hsla(p.muted))
        .hover(move |this| this.bg(hsla(hover)))
        .on_press(cx, move |tab, _window, cx| on_press(tab, cx))
        .child(label)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(name: &str, parent: Option<&str>) -> ProjectItem {
        ProjectItem {
            project_id: name.to_string(),
            name: name.to_string(),
            worktree_parent_project_id: parent.map(str::to_string),
            ..Default::default()
        }
    }

    fn rows(projects: &[ProjectItem], query: &str, current: &str) -> Vec<ListRow> {
        list_rows(
            projects,
            &ListView {
                query,
                current,
                expanded: &HashSet::new(),
                every_project: false,
            },
        )
    }

    #[test]
    fn the_project_being_worked_in_comes_first_with_its_worktree() {
        let mut projects = vec![project("web", None), project("ghostex", None)];
        projects.extend(["a", "b", "c", "d"].map(|name| project(name, Some("ghostex"))));
        assert_eq!(
            rows(&projects, "", "web"),
            vec![
                ListRow::Project(0),
                ListRow::Project(1),
                ListRow::Worktree(2),
                ListRow::Worktree(3),
                ListRow::MoreWorktrees {
                    under: 1,
                    hidden: 2
                },
            ]
        );
        // The worktree Settings opened from is never behind "N more".
        let from_worktree = rows(&projects, "", "d");
        assert_eq!(from_worktree.first(), Some(&ListRow::Project(1)));
        assert!(from_worktree.contains(&ListRow::Worktree(5)));
    }

    #[test]
    fn many_projects_are_shortened_until_one_is_searched_for() {
        let projects: Vec<ProjectItem> = (0..40)
            .map(|number| project(&format!("project-{number}"), None))
            .collect();
        let short = rows(&projects, "", "");
        assert_eq!(short.len(), PROJECTS_SHOWN + 1);
        assert_eq!(short.last(), Some(&ListRow::MoreProjects(30)));
        assert_eq!(
            rows(&projects, "project-39", "").first(),
            Some(&ListRow::Project(39))
        );
    }

    #[test]
    fn a_worktree_that_matches_shows_under_its_project() {
        let projects = [project("ghostex", None), project("inbox", Some("ghostex"))];
        assert_eq!(
            rows(&projects, "inbox", ""),
            vec![ListRow::Project(0), ListRow::Worktree(1)]
        );
    }
}
