//! What the small search window finds: projects, GBots, the user's own chats and Live pages, by
//! name.

use std::sync::Arc;

use ghostex_gx_core::text_search::{Scorer, fold_into, folded_terms};
use ghostex_gx_core::{MachineId, ProjectKey};
use serde_json::Value;

use crate::list::{AirChat, AirList, AirProject};

/// How many of each kind a search lists.
const FOUND: usize = 8;
/// How many projects and Live pages show before anything is typed.
const AT_FIRST: usize = 5;

#[derive(Clone, Debug, PartialEq)]
pub struct AirPage {
    /// The computer it is on; `None` is this one.
    pub machine: Option<String>,
    pub url: String,
    pub title: String,
    /// The name of its project, when the sidebar lists that one.
    pub project: Option<String>,
}

/// One row, as an index into what [`AirSearch`] holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AirFound {
    Project(usize),
    Chat {
        project: usize,
        chat: usize,
    },
    /// One of Ghostex AI's chats, the one its row opens first.
    AiChat(usize),
    Page(usize),
}

struct Named {
    folded: String,
    found: AirFound,
}

impl Named {
    fn new(name: &str, found: AirFound) -> Self {
        let mut folded = String::new();
        fold_into(name, &mut folded);
        Self { folded, found }
    }
}

/// The names of one open search window. It keeps the projects as they were when it opened, so no
/// row moves under the pointer.
pub struct AirSearch {
    list: Arc<AirList>,
    projects: Vec<Named>,
    bots: Vec<Named>,
    chats: Vec<Named>,
    /// With when each was made, as gxserver writes it.
    pages: Vec<(String, AirPage)>,
    page_names: Vec<Named>,
}

fn chats(project: &AirProject) -> impl Iterator<Item = &AirChat> {
    project
        .main
        .iter()
        .chain(&project.coordinators)
        .chain(&project.sessions)
}

impl AirSearch {
    pub fn new(list: Arc<AirList>) -> Self {
        let mut projects = Vec::new();
        let mut bots = Vec::new();
        let ai = list.ai_chats().enumerate();
        let mut found: Vec<Named> = ai
            .map(|(at, chat)| Named::new(&chat.title, AirFound::AiChat(at)))
            .collect();
        for (at, project) in list.all().enumerate() {
            let names = match project.bot {
                Some(_) => &mut bots,
                None => &mut projects,
            };
            names.push(Named::new(&project.title, AirFound::Project(at)));
            for (chat_at, chat) in chats(project).enumerate() {
                // A chat named like its project is what the project's own row opens.
                if chat.title != project.title {
                    let place = AirFound::Chat {
                        project: at,
                        chat: chat_at,
                    };
                    found.push(Named::new(&chat.title, place));
                }
            }
        }
        Self {
            list,
            projects,
            bots,
            chats: found,
            pages: Vec::new(),
            page_names: Vec::new(),
        }
    }

    /// Takes one computer's answer of `/api/readSearchNames`, whose `pages` rows are id, title,
    /// createdAt and the chat's global reference.
    pub fn add_pages(&mut self, machine: Option<&str>, answer: &Value) {
        let base = answer["visualBase"].as_str().unwrap_or_default();
        let rows = answer["pages"]["rows"].as_array();
        for row in rows.into_iter().flatten() {
            let (Some(id), Some(title)) = (row[0].as_str(), row[1].as_str()) else {
                continue;
            };
            let project = row[3]
                .as_str()
                .and_then(|chat| chat.split(':').nth(1))
                .map(|project_id| {
                    ProjectKey {
                        machine: match machine {
                            Some(id) => MachineId::Remote(id.to_string()),
                            None => MachineId::Local,
                        },
                        project_id: project_id.to_string(),
                    }
                    .to_sidebar_group_id()
                })
                .and_then(|group| self.list.all().find(|project| project.group_id == group))
                .map(|project| project.title.clone());
            let page = AirPage {
                machine: machine.map(str::to_string),
                url: format!("{base}{id}"),
                title: title.trim().to_string(),
                project,
            };
            let made = row[2].as_str().unwrap_or_default().to_string();
            self.pages.push((made, page));
        }
        self.pages.sort_by(|a, b| b.0.cmp(&a.0));
        self.page_names = self
            .pages
            .iter()
            .enumerate()
            .map(|(at, (_, page))| Named::new(&page.title, AirFound::Page(at)))
            .collect();
    }

    /// The projects, then the GBots, the chats and the Live pages that `query` finds. With nothing
    /// typed, the first projects of the sidebar and the newest pages.
    pub fn find(&self, query: &str) -> [Vec<AirFound>; 4] {
        let terms = folded_terms(query);
        if terms.is_empty() {
            let first = |names: &[Named]| names.iter().take(AT_FIRST).map(|n| n.found).collect();
            return [
                first(&self.projects),
                Vec::new(),
                Vec::new(),
                first(&self.page_names),
            ];
        }
        let scorer = Scorer::new(&terms);
        let best = |names: &[Named]| {
            let mut scored: Vec<(f64, AirFound)> = names
                .iter()
                .filter_map(|name| Some((scorer.score(&name.folded)?.0, name.found)))
                .collect();
            scored.sort_by(|a, b| b.0.total_cmp(&a.0));
            scored.truncate(FOUND);
            scored.into_iter().map(|(_, found)| found).collect()
        };
        [
            best(&self.projects),
            best(&self.bots),
            best(&self.chats),
            best(&self.page_names),
        ]
    }

    pub fn project(&self, at: usize) -> Option<&AirProject> {
        self.list.all().nth(at)
    }

    pub fn chat(&self, project: usize, chat: usize) -> Option<&AirChat> {
        chats(self.project(project)?).nth(chat)
    }

    pub fn ai_chat(&self, at: usize) -> Option<&AirChat> {
        self.list.ai_chats().nth(at)
    }

    pub fn page(&self, at: usize) -> Option<&AirPage> {
        self.pages.get(at).map(|(_, page)| page)
    }
}
