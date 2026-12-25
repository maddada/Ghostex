//! The Project dropdown that heads the project's panel: a one-line trigger like every Settings
//! dropdown (the project's icon, its name, the chevron) and the searchable menu of every project,
//! aligned to the trigger's right edge. Each project is one line (its sidebar icon, `iconDataUrl`
//! through the app's bounded image cache data_url_image.rs, else a folder icon); its worktrees sit
//! under it by their short name with a branch mark, two of them and then "N more"; the full path
//! shows on hover.
//!
//! CDXC:Projects 2026-06-14-17:29 SEE-ALSO: one selector with a searchable dropdown of project paths replaces the always-visible project list (packages/core-ui/settings-modal/tabs/projects.tsx (deleted 2026-10-01), `.projects-settings-selector-*` in styles/modals.css (deleted 2026-11-06)).
//! CDXC:Projects 2026-12-10 DECISION:
//! User, of this picker ("this project picker sucks"), picked "Worktrees under their project" (Q1228): one-line rows, worktrees under their project by branch name with two shown and the rest behind "N more", a folder icon instead of a letter tile, the path on hover, and a one-line trigger. Supersedes the two-line rows (bold name over path) and the 40px trigger with its icon tile.
use super::super::super::super::native_modal_kit::*;
use super::super::super::fields::{
    CONTROL_HEIGHT, SELECT_CHEVRON, SearchableList, SearchableListKey, SearchablePopoverSpec,
    filter_by_score, full_value_tooltip, searchable_popover, searchable_row, settings_icon,
};
use super::super::super::palette::SettingsPalette;
use super::{ProjectItem, ProjectsTab};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, ClickEvent, Context, InteractiveElement as _, IntoElement, KeyDownEvent,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    px,
};
use gpui_component::h_flex;

const TRIGGER_WIDTH: f32 = 300.0;
const ROW_HEIGHT: f32 = 32.0;
/// The worktrees a project lists before "N more".
const WORKTREES_SHOWN: usize = 2;
const ICON_FOLDER: &str = "modals/settings/folder.svg";
const ICON_BRANCH: &str = "modals/create-worktree/git-branch.svg";

/// The size the sidebar draws a project icon at.
const ICON_SIZE: f32 = 16.0;

/// A project's sidebar icon, or a folder when it has none.
fn project_icon(p: &SettingsPalette, project: &ProjectItem) -> AnyElement {
    if let Some(tile) = &project.icon_tile {
        return crate::app::native_sidebar::project_tile::glass_tile(
            Some(tile),
            &project.name,
            p.light,
            ICON_SIZE,
        );
    }
    let picture = project.icon_data_url.as_deref();
    if let Some(image) = picture.and_then(|url| crate::data_url_image::image(url, false)) {
        return crate::app::native_sidebar::project_tile::project_picture(
            image, p.light, ICON_SIZE,
        );
    }
    settings_icon(ICON_FOLDER, ICON_SIZE, p.muted)
        .flex_shrink_0()
        .into_any_element()
}

/// A worktree's short name: its folder name without its project's name in front
/// (`Ghostex-fbefda46` under Ghostex reads `fbefda46`).
fn worktree_label(project: &ProjectItem, parent: Option<&ProjectItem>) -> String {
    parent
        .and_then(|parent| project.name.strip_prefix(&format!("{}-", parent.name)))
        .filter(|rest| !rest.is_empty())
        .unwrap_or(&project.name)
        .to_string()
}

/// One-line text that shows `full` on hover.
fn line_with_path(id: SharedString, text: String, full: &str, color: gpui::Rgba) -> AnyElement {
    full_value_tooltip(
        div()
            .id(id)
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .text_color(hsla(color))
            // A project's name can be its folder's, which holds the user name: masked in
            // Broadcast mode (CDXC:ScreenshotMode 2026-12-16 in app/screenshot_mode.rs).
            .child(crate::app::screenshot_mode::masked_string(text)),
        full.to_string(),
    )
    .into_any_element()
}

fn picker(tab: &mut ProjectsTab) -> &mut SearchableList {
    &mut tab.picker
}

/// What choosing a row does.
#[derive(Clone)]
enum RowAction {
    Select(String),
    ShowAll(String),
}

/// The selector with its popover, `projects` in sidebar order.
pub(super) fn project_picker(
    tab: &mut ProjectsTab,
    p: &SettingsPalette,
    projects: &[ProjectItem],
    selected: &ProjectItem,
    window: &mut Window,
    cx: &mut Context<ProjectsTab>,
) -> AnyElement {
    let expanded = tab.expanded_worktrees.clone();
    let list = picker(tab);
    list.sync_query(cx);
    let query = list.query(cx);
    // The rows, and their icons, are built only while the popover shows them.
    let results = if list.open {
        dropdown_rows(projects, &query, &expanded, &selected.project_id)
    } else {
        Vec::new()
    };
    list.reveal_chosen(results.iter().position(|row| {
        row.kind != RowKind::More && projects[row.index].project_id == selected.project_id
    }));
    let (open, highlight, focus, trigger_bounds) = (
        list.open,
        list.highlight,
        list.focus.clone(),
        list.trigger.clone(),
    );
    let focused = focus.is_focused(window);
    let p = *p;
    let parent_of = |project: &ProjectItem| {
        project
            .worktree_parent_project_id
            .as_ref()
            .and_then(|parent| projects.iter().find(|item| &item.project_id == parent))
    };
    let trigger_label = match parent_of(selected) {
        Some(parent) => format!(
            "{} · {}",
            parent.name,
            worktree_label(selected, Some(parent))
        ),
        None => selected.name.clone(),
    };
    let trigger = h_flex()
        .id("projects-selector-trigger")
        .track_focus(&focus)
        .w(px(TRIGGER_WIDTH))
        .max_w_full()
        .h(px(CONTROL_HEIGHT))
        .px(px(12.0))
        .gap(px(8.0))
        .items_center()
        .rounded(px(MODAL_RADIUS_CONTROL))
        .border_1()
        .border_color(hsla(if focused || open {
            p.focus_border
        } else {
            p.hairline
        }))
        .bg(hsla(p.raised))
        .text_size(px(14.0))
        .line_height(px(20.0))
        .cursor_pointer()
        .hover(move |this| this.bg(hsla(p.raised_hover)))
        .on_click(
            cx.listener(|tab: &mut ProjectsTab, _: &ClickEvent, window, cx| {
                let list = picker(tab);
                if list.open {
                    list.close(window, cx);
                } else {
                    list.open(true, window, cx);
                }
                cx.notify();
            }),
        )
        .child(project_icon(&p, selected))
        .child(line_with_path(
            "projects-selector-trigger-label".into(),
            trigger_label,
            &selected.path,
            p.foreground,
        ))
        .child(settings_icon(SELECT_CHEVRON, 16.0, p.muted).flex_shrink_0());
    let actions: Vec<RowAction> = results
        .iter()
        .map(|row| {
            let project = &projects[row.index];
            match row.kind {
                RowKind::More => RowAction::ShowAll(project.project_id.clone()),
                _ => RowAction::Select(project.project_id.clone()),
            }
        })
        .collect();
    let rows: Vec<AnyElement> = results
        .iter()
        .enumerate()
        .map(|(position, row)| {
            let project = &projects[row.index];
            let mut content = Vec::new();
            match row.kind {
                RowKind::Project => {
                    content.push(project_icon(&p, project));
                    content.push(line_with_path(
                        SharedString::from(format!("projects-selector-path-{}", row.index)),
                        project.name.clone(),
                        &project.path,
                        p.foreground,
                    ));
                }
                RowKind::Worktree => {
                    content.push(div().w(px(8.0)).flex_shrink_0().into_any_element());
                    content.push(
                        settings_icon(ICON_BRANCH, 14.0, p.muted)
                            .flex_shrink_0()
                            .into_any_element(),
                    );
                    content.push(line_with_path(
                        SharedString::from(format!("projects-selector-path-{}", row.index)),
                        worktree_label(project, parent_of(project)),
                        &project.path,
                        p.foreground,
                    ));
                }
                RowKind::More => {
                    content.push(div().w(px(30.0)).flex_shrink_0().into_any_element());
                    content.push(
                        div()
                            .text_color(hsla(p.muted))
                            .child(format!("{} more", row.hidden))
                            .into_any_element(),
                    );
                }
            }
            let action = actions[position].clone();
            searchable_row(
                &p,
                ("projects-selector-option", position),
                ROW_HEIGHT,
                6.0,
                8.0,
                position == highlight,
                row.kind != RowKind::More && project.project_id == selected.project_id,
                content,
                move |tab: &mut ProjectsTab, window, cx| run_action(tab, &action, window, cx),
                cx,
            )
        })
        .collect();
    let spec = SearchablePopoverSpec {
        id: SharedString::from("projects-selector-popover"),
        min_width: 300.0,
        align_end: true,
        side_offset: 6.0,
        list_max_height: 360.0,
        heading: None,
        empty_text: "No matching projects".into(),
        empty_compact: false,
        row_height: ROW_HEIGHT,
    };
    let popover = searchable_popover(
        &p,
        picker(tab),
        spec,
        rows,
        |tab: &mut ProjectsTab, window, cx| {
            picker(tab).close(window, cx);
            cx.notify();
        },
        |tab: &mut ProjectsTab, window, cx| {
            let list = picker(tab);
            list.search.update(cx, |input, cx| {
                input.set_value("", window, cx);
                input.focus(window, cx);
            });
            cx.notify();
        },
        window,
        cx,
    );
    div()
        .max_w_full()
        .on_key_down(cx.listener(
            move |tab: &mut ProjectsTab, event: &KeyDownEvent, window, cx| {
                let list = picker(tab);
                if !list.open {
                    if matches!(event.keystroke.key.as_str(), "enter" | "space" | "down")
                        && list.focus.is_focused(window)
                    {
                        list.open(true, window, cx);
                        cx.stop_propagation();
                        cx.notify();
                    }
                    return;
                }
                match list.handle_key(event, actions.len(), window, cx) {
                    SearchableListKey::Choose(position) => {
                        if let Some(action) = actions.get(position).cloned() {
                            run_action(tab, &action, window, cx);
                        }
                    }
                    SearchableListKey::Close => {
                        list.close(window, cx);
                        list.search
                            .update(cx, |input, cx| input.set_value("", window, cx));
                    }
                    SearchableListKey::Moved => {}
                    SearchableListKey::Ignored => return,
                }
                cx.stop_propagation();
                cx.notify();
            },
        ))
        .on_children_prepainted(capture_child_bounds(trigger_bounds, 0))
        .child(trigger)
        .when_some(popover, |this, popover| this.child(popover))
        .into_any_element()
}

fn run_action(
    tab: &mut ProjectsTab,
    action: &RowAction,
    window: &mut Window,
    cx: &mut Context<ProjectsTab>,
) {
    match action {
        RowAction::Select(project_id) => tab.select_project(project_id, window, cx),
        RowAction::ShowAll(parent_id) => {
            tab.expanded_worktrees.insert(parent_id.clone());
            cx.notify();
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RowKind {
    Project,
    Worktree,
    /// "N more" under the project at `index`.
    More,
}

/// One row of the dropdown: the project at `index`, a worktree under its project, or the
/// "`hidden` more" row of the project at `index`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct DropdownRow {
    pub(super) index: usize,
    pub(super) kind: RowKind,
    pub(super) hidden: usize,
}

/// The dropdown's rows. Without a query: the projects in sidebar order, each followed by its
/// worktrees, the first [`WORKTREES_SHOWN`] of them and then "N more" unless the project is in
/// `expanded` (or the chosen worktree is among the rest). With one: the projects whose name, path
/// or worktrees match, best match first, each followed by every matching worktree, so a worktree
/// that matches shows under its project even when the project itself does not match. A worktree
/// whose project is not listed stands alone.
pub(super) fn dropdown_rows(
    projects: &[ProjectItem],
    query: &str,
    expanded: &std::collections::HashSet<String>,
    selected_id: &str,
) -> Vec<DropdownRow> {
    let parent_of = |project: &ProjectItem| {
        project
            .worktree_parent_project_id
            .as_ref()
            .and_then(|parent| {
                projects.iter().position(|candidate| {
                    &candidate.project_id == parent
                        && candidate.worktree_parent_project_id.is_none()
                })
            })
    };
    let parents: Vec<Option<usize>> = projects.iter().map(parent_of).collect();
    let values: Vec<String> = projects
        .iter()
        .map(|project| format!("{} {}", project.name, project.path))
        .collect();
    // Each project's rank in the search (0 is best); every project matches an empty query.
    let mut rank: Vec<Option<usize>> = vec![None; projects.len()];
    for (position, index) in filter_by_score(&values, query).into_iter().enumerate() {
        rank[index] = Some(position);
    }
    let mut groups: Vec<(usize, usize)> = (0..projects.len())
        .filter(|index| parents[*index].is_none())
        .filter_map(|top| {
            let best = (0..projects.len())
                .filter(|index| *index == top || parents[*index] == Some(top))
                .filter_map(|index| rank[index])
                .min()?;
            Some((best, top))
        })
        .collect();
    groups.sort_by_key(|(best, top)| (*best, *top));
    let searching = !query.trim().is_empty();
    let mut rows = Vec::new();
    for (_, top) in groups {
        rows.push(DropdownRow {
            index: top,
            kind: RowKind::Project,
            hidden: 0,
        });
        let worktrees: Vec<usize> = (0..projects.len())
            .filter(|index| parents[*index] == Some(top))
            .filter(|index| !searching || rank[*index].is_some())
            .collect();
        let chosen_hidden = worktrees
            .iter()
            .skip(WORKTREES_SHOWN)
            .any(|index| projects[*index].project_id == selected_id);
        let show_all = searching
            || chosen_hidden
            || worktrees.len() <= WORKTREES_SHOWN + 1
            || expanded.contains(&projects[top].project_id);
        let shown = if show_all {
            worktrees.len()
        } else {
            WORKTREES_SHOWN
        };
        rows.extend(worktrees.iter().take(shown).map(|index| DropdownRow {
            index: *index,
            kind: RowKind::Worktree,
            hidden: 0,
        }));
        if shown < worktrees.len() {
            rows.push(DropdownRow {
                index: top,
                kind: RowKind::More,
                hidden: worktrees.len() - shown,
            });
        }
    }
    rows
}
