//! The Projects page: a list of projects (project_list.rs), each opening its own page
//! (project_page.rs), and the settings they all share in a fold at the bottom
//! (shared_settings.rs). With a single project the page is that project's. Its Power User Flags come
//! last of all (leads.rs).
//!
//! CDXC:Projects 2026-06-19-12:11 SEE-ALSO: the page edits project metadata only and never offers project deletion.
mod cloud_box;
mod items;
mod leads;
mod linear_key;
mod own_values;
mod preview;
mod project_list;
mod project_page;
mod shared_settings;
mod value_row;
mod views;

use super::super::super::native_modal_kit::*;
use super::super::fields::notice::settings_notice_colors;
use super::super::fields::{
    FieldStates, HasMoreMenu, OpenMenu, SettingsPage, Wait, push_power_user_flags,
};
use super::super::model::SettingsTabId;
use super::super::page::{PageBlock, settings_page, settings_sub_page};
use super::super::palette::SettingsPalette;
use super::super::rail::{rail_pages, render_no_matches};
use super::super::store::{SettingsStore, store_host_message};
use gpui::{
    AnyElement, AnyView, App, AppContext as _, Context, Entity, IntoElement, ParentElement as _,
    Pixels, Point, Render, SharedString, Styled as _, Window, div, point, px,
};
use items::{ProjectItem, projects_from_hud};
use own_values::{OwnValue, SetupFile, ValueOnItsWay};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use value_row::TextEdit;
use views::ViewDraft;

const TAB: SettingsTabId = SettingsTabId::Projects;
/// The page's name for the answers it keeps while the app runs (fields/steady.rs).
const PAGE: &str = "projects";

/// Creates the Projects page view.
pub(crate) fn projects_tab_view(
    store: &Entity<SettingsStore>,
    _window: &mut Window,
    cx: &mut App,
) -> AnyView {
    cx.new(|cx| ProjectsTab::new(store.clone(), cx)).into()
}

/// CDXC:Projects 2026-12-28 DECISION:
/// User, on the Projects page layouts: picked "B. A list of projects first" for the page and "At the bottom, closed" for the settings every project shares. The page opens on the projects, each with how many changes it has, a project opens a page of its own, and Change edits a value in its row, for this project or for every one. Supersedes the two panels with the Global settings fold on top (2026-11-10) and the Project dropdown over all of a project's fields (Q1228, 2026-12-10), whose worktrees under their project, two and then "N more", and path on hover the list keeps.
pub(crate) struct ProjectsTab {
    store: Entity<SettingsStore>,
    fields: FieldStates,
    /// The secret fields' masks, by field.
    masked: HashMap<SharedString, bool>,
    /// The project whose page is open; the list otherwise.
    open_project: Option<String>,
    /// Where the list was scrolled to when a project was opened.
    list_offset: Point<Pixels>,
    /// What is typed in the list's Find field.
    find: String,
    /// The projects whose every worktree the list shows.
    expanded_worktrees: HashSet<String>,
    /// "Show N more" was pressed.
    every_project: bool,
    /// Whether the "For every project" fold is open.
    shared_open: bool,
    /// Why the folder typed for agents' files can't be it.
    agents_folder_problem: Option<String>,
    /// The rows open for editing. They stay as they are while another project's page is open.
    text_edits: HashMap<String, TextEdit>,
    view_drafts: HashMap<String, ViewDraft>,
    file_drafts: HashMap<String, cloud_box::FileDraft>,
    /// Saved values the project list doesn't show yet.
    on_their_way: HashMap<(String, OwnValue), ValueOnItsWay>,
    save_number: u64,
    /// What the read of each project's setup file said (`None`: it has none), once it answered.
    setup_files: HashMap<String, Option<SetupFile>>,
    /// The projects whose setup file was asked for since the page opened.
    setup_files_asked: HashSet<String>,
    /// The projects whose setup file this visit read itself; Change starts from its command.
    setup_files_read: HashSet<String>,
    /// Since when the newest of those is waited for.
    setup_files_wait: Wait,
    /// Since when the page waits for its first answers.
    wait: Wait,
    linear: linear_key::LinearKeys,
    leads: leads::ProjectLeads,
    cloud_box: cloud_box::ProjectCloudBoxState,
    more_menu: Option<OpenMenu>,
    preview_applied: bool,
}

impl ProjectsTab {
    fn new(store: Entity<SettingsStore>, cx: &mut Context<Self>) -> Self {
        cx.observe(&store, |_, _, cx| cx.notify()).detach();
        Self {
            store,
            fields: FieldStates::default(),
            masked: HashMap::new(),
            open_project: None,
            list_offset: Point::default(),
            find: String::new(),
            expanded_worktrees: HashSet::new(),
            every_project: false,
            shared_open: false,
            agents_folder_problem: None,
            text_edits: HashMap::new(),
            view_drafts: HashMap::new(),
            file_drafts: HashMap::new(),
            on_their_way: HashMap::new(),
            save_number: 0,
            setup_files: HashMap::new(),
            setup_files_asked: HashSet::new(),
            setup_files_read: HashSet::new(),
            setup_files_wait: Wait::default(),
            wait: Wait::begin(cx),
            linear: linear_key::LinearKeys::last_known(),
            leads: leads::ProjectLeads::last_known(),
            cloud_box: Default::default(),
            more_menu: None,
            preview_applied: false,
        }
    }

    /// The projects the page is about. Ghostex's own (Main Hub, No project) are left out, so a
    /// person with one project gets that project's page; one with a value of its own stays, or
    /// nobody could see or change it.
    fn listed_projects(
        &self,
        projects: Vec<ProjectItem>,
        custom_views: &Value,
        beads_on: bool,
    ) -> Vec<ProjectItem> {
        let kept: Vec<bool> = projects
            .iter()
            .map(|project| {
                !project.ghostex_own
                    || self
                        .changes(&projects, project, custom_views, beads_on)
                        .iter()
                        // What was read after the page was drawn doesn't add a row to it.
                        .any(|change| match change {
                            project_page::Change::LinearKey => !self.linear.came_late,
                            project_page::Change::Leads => !self.leads.came_late,
                            _ => true,
                        })
            })
            .collect();
        projects
            .into_iter()
            .zip(kept)
            .filter_map(|(project, kept)| kept.then_some(project))
            .collect()
    }

    /// Opens a project's page at its top.
    fn show_project(&mut self, project_id: &str, _window: &mut Window, cx: &mut Context<Self>) {
        let scroll = self.store.update(cx, |store, _| store.scroll_handle(TAB));
        if self.open_project.is_none() {
            self.list_offset = scroll.offset();
        }
        scroll.set_offset(point(px(0.0), px(0.0)));
        self.linear.came_late = self.linear.unread();
        self.leads.came_late = self.leads.unread();
        self.open_project = Some(project_id.to_string());
        self.more_menu = None;
        cx.notify();
    }

    /// Back to the list, where it was left. A search shows a project's page too, so it ends.
    fn show_list(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.open_project = None;
        self.linear.came_late = self.linear.unread();
        self.leads.came_late = self.leads.unread();
        self.more_menu = None;
        let offset = self.list_offset;
        self.store.update(cx, |store, cx| {
            store.scroll_handle(TAB).set_offset(offset);
            store.set_search_query(String::new(), cx);
        });
        cx.notify();
    }

    /// A link to one of the page's sections opens what holds it: a project's page, or the fold.
    fn follow_link(&mut self, current: Option<&ProjectItem>, cx: &mut Context<Self>) {
        let tracker = self.store.update(cx, |store, _| store.tracker(TAB));
        let mut tracker = tracker.borrow_mut();
        let Some(section) = tracker.pending_scroll.clone() else {
            return;
        };
        if shared_settings::is_shared_section(&section) {
            self.open_project = None;
            self.shared_open = true;
            tracker.pending_scroll = Some(shared_settings::SECTION.to_string());
        } else if project_page::is_project_section(&section)
            && let Some(current) = current
        {
            self.open_project = Some(current.project_id.clone());
            // Its first group is under the project's name: start there. The others are scrolled to,
            // which also opens the Power User Flags.
            if section != "projectCloudBox" && section != leads::SECTION {
                tracker.pending_scroll = None;
            }
        }
    }
}

impl super::HoldsUnsavedInput for ProjectsTab {
    /// A row is open with something changed in it, on any project's page.
    fn holds_unsaved_input(&self, _cx: &App) -> bool {
        self.holds_typed_text() || self.holds_view_draft() || self.holds_file_draft()
    }
}

impl SettingsPage for ProjectsTab {
    fn settings_store(&self) -> &Entity<SettingsStore> {
        &self.store
    }

    fn field_states(&mut self) -> &mut FieldStates {
        &mut self.fields
    }
}

impl HasMoreMenu for ProjectsTab {
    fn open_more_menu(&mut self) -> &mut Option<OpenMenu> {
        &mut self.more_menu
    }
}

/// A notice card whose button opens Add Project.
fn no_projects(p: &SettingsPalette, cx: &mut Context<ProjectsTab>) -> AnyElement {
    NoticeCard::new(
        "projects-none",
        "titlebar/folder-plus.svg",
        "No projects yet",
    )
    .body("Add a project folder to start agents in it.")
    .action(NoticeAction::primary(
        "Add Project",
        bind_press(cx, |tab: &mut ProjectsTab, _window, cx| {
            store_host_message(
                &tab.store,
                json!({ "type": "open", "modal": "addProject" }),
                cx,
            );
        }),
    ))
    .render(&settings_notice_colors(p))
}

impl Render for ProjectsTab {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (p, search, projects, custom_views, beads_on, current_id, matching) = {
            let store = self.store.read(cx);
            let matching: Vec<SettingsTabId> = if store.is_searching() {
                rail_pages(store).into_iter().map(|page| page.tab).collect()
            } else {
                Vec::new()
            };
            (
                store.palette(),
                store.tab_search(TAB),
                projects_from_hud(store.hud()),
                store.value("customViews"),
                store.built_in_extension_on(ghostex_settings_catalog::built_in_extensions::BEADS),
                store
                    .request()
                    .initial_project_id
                    .clone()
                    .unwrap_or_default(),
                matching,
            )
        };
        self.apply_preview(cx);
        self.settle_saves(&projects);
        let projects = self.listed_projects(projects, &custom_views, beads_on);
        self.ensure_linear_keys(cx);
        self.ensure_project_leads(cx);
        // The project Settings opened from, else the first one.
        let current = projects
            .iter()
            .find(|project| project.project_id == current_id)
            .or(projects.first());
        self.follow_link(current, cx);
        let searching = search.tab.is_searching;
        let open = self
            .open_project
            .as_ref()
            .and_then(|id| projects.iter().find(|project| &project.project_id == id));
        if open.is_none() {
            self.open_project = None;
        }
        let alone = projects.len() == 1;
        // A search looks through one project's rows: the open one, else the current one.
        let shown = open.or(current.filter(|_| alone || searching)).cloned();

        let mut blocks: Vec<PageBlock> = Vec::new();
        if searching && !search.has_matches() {
            let store = self.store.clone();
            blocks.push(PageBlock::plain(render_no_matches(
                &p,
                TAB,
                &matching,
                move |tab, _window, cx| {
                    store.update(cx, |store, cx| store.set_active_tab(tab, cx));
                },
            )));
        }
        if projects.is_empty() && !searching {
            blocks.push(PageBlock::section("noProjects", no_projects(&p, cx)));
        }
        let (mut project_blocks, more_to_come, flags) = shown
            .as_ref()
            .map(|project| {
                self.project_blocks(
                    &p,
                    &projects,
                    project,
                    alone,
                    &search,
                    &custom_views,
                    beads_on,
                    window,
                    cx,
                )
            })
            .unwrap_or_default();
        let flag_may_come = search.row_visible(leads::SECTION, leads::ROW) && self.leads.may_come();
        if searching
            && project_blocks.len() == 1
            && !more_to_come
            && flags.is_empty()
            && !flag_may_come
        {
            // Its name alone: nothing of this project matches.
            project_blocks.clear();
        }
        let sub_page = !alone && !project_blocks.is_empty() && blocks.is_empty();
        blocks.extend(project_blocks);
        if shown.is_none() && !projects.is_empty() {
            blocks.extend(self.list_block(
                &p,
                &projects,
                &current_id,
                &custom_views,
                beads_on,
                window,
                cx,
            ));
        }
        // On a project's own page the shared values are in its rows.
        if (searching || alone || shown.is_none()) && !more_to_come {
            blocks.extend(self.shared_blocks(&p, &search, projects.is_empty(), window, cx));
        }
        if searching {
            // A search lists the flags it finds in place; the fold is for browsing.
            blocks.extend(flags);
        } else {
            let store = self.store.clone();
            push_power_user_flags::<Self>(&store, &p, TAB, &mut blocks, flags, cx);
        }
        let page = if sub_page {
            settings_sub_page(&self.store, TAB, &p, blocks, cx)
        } else {
            settings_page(&self.store, TAB, &p, blocks, cx)
        };
        div().size_full().child(page)
    }
}
