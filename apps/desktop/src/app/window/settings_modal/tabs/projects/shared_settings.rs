//! "For every project": the fold at the bottom of the Projects page with the settings every project
//! shares, one row each. A project's own value (own_values.rs) wins over them.
use super::super::super::super::native_modal_kit::*;
use super::super::super::fields::{FoldFrame, FoldRow, settings_fold_row, settings_section};
use super::super::super::page::PageBlock;
use super::super::super::palette::SettingsPalette;
use super::super::super::search::TabSearch;
use super::super::super::store::store_gxserver_rpc;
use super::ProjectsTab;
use super::value_row::{
    EditRow, TextKind, TextSpec, ValueRow, edit_row, first_line, page_action, row_button,
    save_button, value_row,
};
use gpui::{
    AnyElement, Context, IntoElement as _, ParentElement as _, Styled as _, Window, div, px,
};
use serde_json::json;
use std::time::Duration;

/// The fold's section in the settings catalog, and its place on the page for links.
pub(super) const SECTION: &str = "everyProject";
/// The sections it was before 2026-12-28, which older links still name.
const OLDER_SECTIONS: [&str; 5] = [
    "globalSettings",
    "newProjects",
    "noProject",
    "docs",
    "globalDefaults",
];

pub(super) fn is_shared_section(section: &str) -> bool {
    section == SECTION || OLDER_SECTIONS.contains(&section)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SharedValue {
    WorktreeCommand,
    DocsFolder,
    WorktreesFolder,
    ProjectsFolder,
    ChatsFolder,
    AgentsFolder,
    FilesFolders,
}

const ALL: [SharedValue; 7] = [
    SharedValue::WorktreeCommand,
    SharedValue::DocsFolder,
    SharedValue::WorktreesFolder,
    SharedValue::ProjectsFolder,
    SharedValue::ChatsFolder,
    SharedValue::AgentsFolder,
    SharedValue::FilesFolders,
];

/// The folders the Files view always looks in (server/src/project_docs/scan_roots.rs).
const FILES_FOLDERS: &str = "docs, artifacts, ai, tmp";

impl SharedValue {
    /// Its row in the settings catalog.
    fn row_key(self) -> &'static str {
        match self {
            Self::FilesFolders => "docsFolders",
            other => other.setting(),
        }
    }

    fn setting(self) -> &'static str {
        match self {
            Self::WorktreeCommand => "globalWorktreeCommand",
            Self::DocsFolder => "globalDocsDirectory",
            // CDXC:Worktrees 2026-12-14 SEE-ALSO: server/src/worktree_sessions.rs `worktree_parent_directory` places new worktrees here.
            Self::WorktreesFolder => "globalWorktreesFolder",
            // SEE-ALSO: apps/desktop/src/app/remote_conn/clone_job_and_preview.rs hands this folder to the Add Project dialog as This machine's start folder.
            Self::ProjectsFolder => "defaultProjectsFolder",
            // CDXC:Projects 2026-12-15 SEE-ALSO: server/src/no_project/project.rs `place_home_cwd` starts new No project chats here (GitHub #1610).
            Self::ChatsFolder => "noProjectChatsFolder",
            // SEE-ALSO: server/src/library/place.rs, which also refuses a folder it can't be.
            Self::AgentsFolder => ghostex_settings_catalog::help::AGENTS_FOLDER_SETTING,
            Self::FilesFolders => "manageAdditionalDocsFolders",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::WorktreeCommand => "Run in new worktrees",
            Self::DocsFolder => "Extra docs folder",
            Self::WorktreesFolder => "New worktrees go in",
            Self::ProjectsFolder => "New projects go in",
            Self::ChatsFolder => "Chats without a project start in",
            Self::AgentsFolder => "Files from agents go in",
            Self::FilesFolders => "Folders Files looks for docs in",
        }
    }

    fn help(self) -> &'static str {
        match self {
            Self::WorktreeCommand => {
                "Runs in the folder of every new worktree before an agent starts in it, for example to install what the project needs. A project with its own command, or its own setup file you trusted, runs that one."
            }
            // CDXC:Docs 2026-08-09 SEE-ALSO: the Docs directory is added beside each project's own docs, never swapped in for them.
            Self::DocsFolder => {
                "One more folder the Files view shows in every project, beside the project's own docs. A project with its own folder shows that one."
            }
            Self::WorktreesFolder => {
                "Each project gets its own folder in it, for example to keep worktrees on a second disk. With none, new worktrees are made beside the project. The ones you have stay where they are."
            }
            Self::ProjectsFolder => {
                "Add Project opens here, and new projects are made here. With none, it suggests the folder your current project is in, and remembers where you make your first new project."
            }
            Self::ChatsFolder => {
                "Keeps the files these chats make together. The folder is made when it isn't there yet. With none, they start in your home folder. Chats you already have keep their folder."
            }
            Self::AgentsFolder => {
                "Ghostex keeps a copy of what your agents make for you there: pictures, videos, sounds, documents and pages. The Library in the app shows them. After a change, new files go to the new folder; the ones you have stay where they are and stay in the Library."
            }
            Self::FilesFolders => {
                "The Files view always looks in docs, artifacts, ai and tmp, also one folder down, and for Markdown, HTML and Excalidraw files at the top of the project. Add more folders of your projects here, with commas between them."
            }
        }
    }

    fn placeholder(self) -> &'static str {
        match self {
            Self::WorktreeCommand => "bun install",
            Self::DocsFolder => "~/Documents/notes",
            Self::WorktreesFolder => "/data/worktrees",
            Self::ProjectsFolder => "~/dev",
            Self::ChatsFolder => "~/Scratch",
            Self::AgentsFolder => "~/Agents",
            Self::FilesFolders => "plans, my documents, folders/folder name",
        }
    }

    /// The line under the name while nothing is set: what happens then.
    fn nothing(self) -> &'static str {
        match self {
            Self::WorktreeCommand => "Nothing yet",
            Self::DocsFolder => "None",
            Self::WorktreesFolder => "Beside the project",
            Self::ProjectsFolder => "The folder your current project is in",
            Self::ChatsFolder => "Your home folder",
            Self::AgentsFolder => "Agents, in your home folder",
            Self::FilesFolders => FILES_FOLDERS,
        }
    }

    fn button(self, set: bool) -> &'static str {
        match self {
            Self::WorktreeCommand if !set => "Add command",
            Self::DocsFolder if !set => "Add folder",
            _ => "Change",
        }
    }
}

impl ProjectsTab {
    pub(super) fn save_setting(
        &mut self,
        key: &'static str,
        value: String,
        cx: &mut Context<Self>,
    ) {
        self.store.update(cx, |store, cx| {
            if store.string(key) != value {
                store.update_setting(key, json!(value), cx);
            }
        });
    }

    /// Saves the folder agents' files go to, once gxserver said that it can be one.
    fn save_agents_folder(&mut self, key: String, folder: String, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        store_gxserver_rpc(
            &self.store.clone(),
            "/api/readAgentsFolder",
            json!({ "folder": folder.clone() }),
            Duration::from_secs(15),
            move |answer, cx| {
                let _ = this.update(cx, |tab, cx| {
                    // Typed on, or closed, meanwhile.
                    if tab.typed(&key).as_deref() != Some(folder.as_str()) {
                        return;
                    }
                    let problem = match answer {
                        Ok(answer) => answer["problem"]
                            .as_str()
                            .map(|problem| ghostex_i18n::tr(problem).to_string()),
                        Err(error) => Some(error),
                    };
                    if problem.is_none() {
                        tab.save_setting(SharedValue::AgentsFolder.setting(), folder, cx);
                        tab.close_text(&key, cx);
                    }
                    tab.agents_folder_problem = problem;
                    cx.notify();
                });
            },
            cx,
        );
    }

    /// The rows a search leaves on screen (all of them while not searching).
    fn shared_rows(
        &mut self,
        p: &SettingsPalette,
        search: &TabSearch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        ALL.into_iter()
            .filter(|value| search.row_visible(SECTION, value.row_key()))
            .map(|value| self.shared_row(p, value, window, cx))
            .collect()
    }

    fn shared_row(
        &mut self,
        p: &SettingsPalette,
        value: SharedValue,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = format!("shared:{}", value.setting());
        let saved = self
            .store
            .read(cx)
            .string(value.setting())
            .trim()
            .to_string();
        if self.typed(&key).is_some() {
            return self.shared_edit(p, value, &key, window, cx);
        }
        let set = !saved.is_empty();
        let line = match value {
            _ if !set => ghostex_i18n::tr(value.nothing()).to_string(),
            SharedValue::FilesFolders => format!("{FILES_FOLDERS}, {saved}"),
            _ => first_line(&saved),
        };
        let full = (set && value != SharedValue::FilesFolders).then(|| saved.clone());
        let owner = key.clone();
        let change = row_button(
            p,
            format!("{key}-change"),
            value.button(set),
            false,
            move |tab, _window, cx| tab.open_text(&owner, saved.clone(), cx),
            cx,
        );
        value_row(
            p,
            ValueRow {
                key: key.into(),
                label: value.label().into(),
                help: Some(value.help().into()),
                value: line,
                full,
                state: None,
                controls: vec![change],
            },
        )
    }

    fn shared_edit(
        &mut self,
        p: &SettingsPalette,
        value: SharedValue,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let spec = TextSpec {
            kind: if value == SharedValue::WorktreeCommand {
                TextKind::Lines
            } else {
                TextKind::Line {
                    width: None,
                    secret: false,
                }
            },
            placeholder: value.placeholder(),
            normalize: None,
        };
        let field = self.text_field(p, key, spec, window, cx);
        let save = {
            let key = key.to_string();
            page_action(move |tab, _window, cx| {
                let text = tab.typed(&key);
                if let (SharedValue::AgentsFolder, Some(folder)) = (value, text.as_deref())
                    && !folder.is_empty()
                {
                    tab.save_agents_folder(key.clone(), folder.to_string(), cx);
                    return;
                }
                if let Some(text) = text {
                    tab.save_setting(value.setting(), text, cx);
                }
                tab.agents_folder_problem = None;
                tab.close_text(&key, cx);
            })
        };
        let button = save_button(
            p,
            format!("{key}-save"),
            "Save",
            true,
            false,
            save.clone(),
            cx,
        );
        let cancel = {
            let key = key.to_string();
            page_action(move |tab, _window, cx| {
                tab.agents_folder_problem = None;
                tab.close_text(&key, cx)
            })
        };
        let note = match value {
            SharedValue::FilesFolders => {
                Some(ghostex_i18n::tr("Always: docs, artifacts, ai, tmp").to_string())
            }
            SharedValue::AgentsFolder => self.agents_folder_problem.clone(),
            _ => None,
        };
        edit_row(
            p,
            EditRow {
                key: key.to_string().into(),
                label: value.label().into(),
                help: Some(value.help().into()),
                fields: vec![field],
                note,
                cancel,
                save,
                enter_is_a_new_line: value == SharedValue::WorktreeCommand,
                buttons: vec![button],
            },
            cx,
        )
    }

    /// The fold and, while it is open, its rows. A search that matches one of them holds it open;
    /// `always_open` (no projects yet) draws them without the fold.
    pub(super) fn shared_blocks(
        &mut self,
        p: &SettingsPalette,
        search: &TabSearch,
        always_open: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<PageBlock> {
        let searching = search.tab.is_searching;
        let rows_open = always_open || searching || self.shared_open;
        let rows = if rows_open {
            self.shared_rows(p, search, window, cx)
        } else {
            Vec::new()
        };
        if searching && rows.is_empty() {
            return Vec::new();
        }
        if always_open || searching {
            return settings_section(p, "For every project", None, None, rows)
                .map(|section| PageBlock::section(SECTION, section))
                .into_iter()
                .collect();
        }
        let note = div()
            .min_w_0()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .text_size(px(13.0))
            .line_height(px(17.5))
            .text_color(hsla(p.muted))
            .child(ghostex_i18n::tr(
                "Used where a project has nothing of its own",
            ))
            .into_any_element();
        let fold = settings_fold_row(
            p,
            FoldRow {
                id: "settings-projects-shared-fold".into(),
                label: ghostex_i18n::tr("For every project").to_string().into(),
                open: self.shared_open,
                frame: FoldFrame::Card,
                trailing: Some(note),
                held_open: None,
            },
            |tab: &mut Self, _window, cx| {
                tab.shared_open = !tab.shared_open;
                cx.notify();
            },
            cx,
        );
        let mut blocks = vec![PageBlock::section(SECTION, fold)];
        if let Some(section) = settings_section(p, "", None, None, rows) {
            // Under its fold, not a group of its own.
            blocks.push(PageBlock {
                margin_top: -12.0,
                ..PageBlock::plain(section)
            });
        }
        blocks
    }
}
