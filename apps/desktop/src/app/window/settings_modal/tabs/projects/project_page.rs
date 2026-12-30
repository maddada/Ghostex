//! The page of one project, opened from its row in the list (project_list.rs): what it does its
//! own way and what it shares, its cloud box and its custom views, as rows with the shared value
//! or its own one under each name.
use super::super::super::super::native_modal_kit::*;
use super::super::super::fields::{
    MenuRow, MoreMenu, SubPageHeader, say_unread, settings_more_menu, settings_section,
    sub_page_header, unread_line,
};
use super::super::super::page::PageBlock;
use super::super::super::palette::SettingsPalette;
use super::super::super::search::{TabSearch, should_show_section};
use super::items::{ProjectItem, parent_of, project_icon, worktree_label};
use super::own_values::OwnValue;
use super::{ProjectsTab, leads, linear_key, views};
use gpui::{
    AnyElement, Context, FontWeight, IntoElement as _, ParentElement as _, SharedString,
    Styled as _, Window, div, px,
};
use gpui_component::h_flex;
use serde_json::Value;

/// The catalog sections of a project's page.
const SETTINGS_SECTION: &str = "projectSettings";
const CLOUD_BOX_SECTION: &str = "projectCloudBox";

/// Whether a link to `section` opens a project's page. Issues Workflow was a section of its own
/// for the Linear key until 2026-12-28.
pub(super) fn is_project_section(section: &str) -> bool {
    matches!(
        section,
        SETTINGS_SECTION | CLOUD_BOX_SECTION | leads::SECTION | "issuesWorkflow"
    )
}

/// One thing a project does its own way, with a Put back on its row.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Change {
    Value(OwnValue),
    LinearKey,
    View {
        id: String,
        name: String,
    },
    /// Leads are on for it (leads.rs).
    Leads,
}

impl Change {
    /// Its name in the list's line under the project.
    pub(super) fn name(&self) -> String {
        match self {
            Self::Value(value) => ghostex_i18n::tr(value.label()).to_string(),
            Self::LinearKey => ghostex_i18n::tr(linear_key::LABEL).to_string(),
            Self::View { name, .. } => ghostex_i18n::tr_args("{name} view", &[("name", name)]),
            Self::Leads => ghostex_i18n::tr("Leads").to_string(),
        }
    }
}

/// "2 changes", "1 change"; nothing for none.
///
/// CDXC:Projects 2026-12-28 DECISION: user, of the count on a project's row ("With a small count"): "just say 2 changes 1 change".
pub(super) fn changes_label(count: usize) -> Option<String> {
    match count {
        0 => None,
        1 => Some(ghostex_i18n::tr("1 change").to_string()),
        _ => Some(ghostex_i18n::tr_args(
            "{count} changes",
            &[("count", &count.to_string())],
        )),
    }
}

impl ProjectsTab {
    /// What `project` does its own way, in the order of its page.
    pub(super) fn changes(
        &self,
        projects: &[ProjectItem],
        project: &ProjectItem,
        custom_views: &Value,
        beads_on: bool,
    ) -> Vec<Change> {
        let mut changes: Vec<Change> = OwnValue::shown(beads_on)
            .iter()
            .filter(|value| !self.own_value(project, **value).is_empty())
            .map(|value| Change::Value(*value))
            .collect();
        if self.has_own_linear_key(&project.project_id) {
            // Where its row is: before Beads' two.
            changes.insert(
                changes
                    .iter()
                    .take_while(|change| {
                        matches!(
                            change,
                            Change::Value(OwnValue::WorktreeCommand | OwnValue::DocsFolder)
                        )
                    })
                    .count(),
                Change::LinearKey,
            );
        }
        changes.extend(
            views::changed_views(custom_views, parent_of(projects, project), project)
                .into_iter()
                .map(|(id, name)| Change::View { id, name }),
        );
        changes.extend(self.leads_on(&project.project_id).then_some(Change::Leads));
        changes
    }

    /// Goes back to the shared value everywhere this project had its own.
    fn put_all_back(&mut self, project: &ProjectItem, changes: &[Change], cx: &mut Context<Self>) {
        let mut views = Vec::new();
        for change in changes {
            match change {
                Change::Value(value) => self.save_own_value(project, *value, "", cx),
                Change::LinearKey => self.remove_own_linear_key(project.project_id.clone(), cx),
                Change::View { id, .. } => views.push(id.clone()),
                Change::Leads => self.set_leads(project.project_id.clone(), false, cx),
            }
        }
        self.put_views_back(&views, &project.project_id, cx);
    }

    /// The page's blocks, and the Power User Flags for the page's very end.
    /// `alone`: it is the only project, so there is no list to go back to and nothing to share with.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn project_blocks(
        &mut self,
        p: &SettingsPalette,
        projects: &[ProjectItem],
        project: &ProjectItem,
        alone: bool,
        search: &TabSearch,
        custom_views: &Value,
        beads_on: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Vec<PageBlock>, Vec<PageBlock>) {
        self.read_setup_file(&project.project_id, cx);
        let changes = self.changes(projects, project, custom_views, beads_on);
        self.say_what_is_unread(p, project, parent_of(projects, project).is_some(), cx);
        let mut blocks = vec![self.project_header(p, projects, project, alone, changes, cx)];
        let shows = |id: &str| should_show_section(&search.section(id), None);
        let cloud_box = if shows(CLOUD_BOX_SECTION) {
            self.cloud_box_blocks(p, project, window, cx)
        } else {
            Default::default()
        };
        if shows(SETTINGS_SECTION) {
            let mut rows = Vec::new();
            let mut row = |tab: &mut Self, value: OwnValue, cx: &mut Context<Self>| {
                search
                    .row_visible(SETTINGS_SECTION, value.row_key())
                    .then(|| tab.own_value_row(p, project, !alone, value, window, cx))
            };
            rows.extend(row(self, OwnValue::WorktreeCommand, cx));
            rows.extend(row(self, OwnValue::DocsFolder, cx));
            let beads: Vec<AnyElement> = if beads_on {
                [OwnValue::TicketKey, OwnValue::BeadsFolder]
                    .into_iter()
                    .filter_map(|value| row(self, value, cx))
                    .collect()
            } else {
                Vec::new()
            };
            if search.row_visible(SETTINGS_SECTION, "projectLinearApiKey") {
                rows.push(self.linear_key_row(p, projects, project, !alone, window, cx));
            }
            rows.extend(beads);
            blocks.extend(
                settings_section(p, "Worktrees, docs and tickets", None, None, rows)
                    .map(|section| PageBlock::section(SETTINGS_SECTION, section)),
            );
        }
        // Something wrong is said right above the group it is about. It comes with an answer: when
        // the group was drawn without it, the group's first row says it (cloud_box.rs).
        blocks.extend(
            cloud_box
                .notice
                .map(|notice| PageBlock::section("projectNotice", notice)),
        );
        blocks.extend(
            cloud_box
                .section
                .map(|section| PageBlock::section(CLOUD_BOX_SECTION, section)),
        );
        // The custom views have no catalog rows: a search shows them only when it names the page.
        if !search.tab.is_searching || search.tab.group_title_matches {
            let rows = self.view_rows(p, projects, project, alone, custom_views, window, cx);
            blocks.extend(
                settings_section(p, "Views", None, None, rows)
                    .map(|section| PageBlock::section("projectViews", section)),
            );
        }
        let flags = if !search.tab.is_searching || search.row_visible(leads::SECTION, leads::ROW) {
            let worktree = parent_of(projects, project).is_some();
            self.flag_blocks(p, project, worktree, cx)
        } else {
            Vec::new()
        };
        (blocks, flags)
    }

    /// Says under the project's name what couldn't be read, while its skeletons stay
    /// (fields/steady.rs). Try again reads all of it again.
    fn say_what_is_unread(
        &self,
        p: &SettingsPalette,
        project: &ProjectItem,
        worktree: bool,
        cx: &mut Context<Self>,
    ) {
        let leads = !worktree && self.store.read(cx).power_user_flags_shown(super::TAB);
        let failed = (self.cloud_box.what_is_unread(&project.project_id))
            .or_else(|| (self.linear.failed()).then(|| ("Ghostex couldn't read your keys", None)))
            .or_else(|| {
                let error = self.leads.failed().filter(|_| leads)?;
                Some(("Some settings couldn't be read", Some(error)))
            });
        let Some((words, error)) = failed else {
            return;
        };
        let words = ghostex_i18n::tr(words);
        let line = match error {
            Some(error) => format!("{words}: {error}"),
            None => words.to_string(),
        };
        let reading = self.cloud_box.reads_again(&project.project_id)
            || self.linear.reading()
            || self.leads.reads_again();
        let project_id = project.project_id.clone();
        let line = unread_line(
            p,
            "projects-unread",
            &line,
            reading,
            move |tab: &mut Self, _window, cx| {
                tab.read_cloud_box_again(&project_id, cx);
                if tab.linear.failed() {
                    tab.read_linear_keys(cx);
                }
                tab.read_leads_again(cx);
                cx.notify();
            },
            cx,
        );
        say_unread(line, cx);
    }

    fn project_header(
        &mut self,
        p: &SettingsPalette,
        projects: &[ProjectItem],
        project: &ProjectItem,
        alone: bool,
        changes: Vec<Change>,
        cx: &mut Context<Self>,
    ) -> PageBlock {
        let parent = parent_of(projects, project);
        let worktree = parent.is_some();
        let icon = project_icon(p, project, worktree, 20.0);
        let title = crate::app::screenshot_mode::masked_string(worktree_label(project, parent));
        let mut controls = Vec::new();
        if let Some(label) = changes_label(changes.len()) {
            controls.push(
                div()
                    .text_size(px(13.0))
                    .line_height(px(18.0))
                    .text_color(hsla(p.muted))
                    .child(label)
                    .into_any_element(),
            );
            let put_back = if changes.len() == 1 {
                ghostex_i18n::tr("Put the 1 change back").to_string()
            } else {
                ghostex_i18n::tr_args(
                    "Put all {count} changes back",
                    &[("count", &changes.len().to_string())],
                )
            };
            let owner = project.clone();
            controls.push(settings_more_menu(
                self,
                p,
                MoreMenu {
                    page: "projects",
                    key: "project",
                    tooltip: "More for this project".into(),
                    size: 32.0,
                },
                vec![MenuRow::action(put_back, move |tab: &mut Self, cx| {
                    tab.put_all_back(&owner, &changes, cx)
                })],
                cx,
            ));
        }
        if alone {
            // No list to go back to: the name alone, under the page's own title.
            return PageBlock::plain(
                h_flex()
                    .w_full()
                    .min_h(px(32.0))
                    .px(px(2.0))
                    .gap(px(12.0))
                    .items_center()
                    .child(icon)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(17.0))
                            .line_height(px(24.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(hsla(p.foreground))
                            .child(title),
                    )
                    .children(controls),
            );
        }
        let note = parent.map(|parent| {
            let name = crate::app::screenshot_mode::masked_string(parent.name.clone());
            SharedString::from(ghostex_i18n::tr_args(
                "Worktree of {project}",
                &[("project", &name)],
            ))
        });
        PageBlock::plain(sub_page_header(
            p,
            SubPageHeader {
                id: "projects-project".into(),
                back: "All projects".into(),
                icon: Some(icon),
                title: title.into(),
                tag: None,
                note,
                controls,
            },
            |tab: &mut Self, window, cx| tab.show_list(window, cx),
            cx,
        ))
    }
}
