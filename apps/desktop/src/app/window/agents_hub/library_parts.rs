//! The Hub's parts, which the strip of icons at its left switches between, and what each part's list
//! holds. Drawing them is library_columns.rs.
use super::library_ui::{ICON_BOLT, ICON_ROBOT, ICON_SETTINGS};
use super::model::*;
use super::widgets::{ICON_BOOK, ICON_FILE_TEXT, ICON_FOLDER, ICON_LINK};
use super::window::GpuiAgentsHubModalWindow;
use std::collections::HashSet;

/// What stands in front of a part or a row.
#[derive(Clone)]
pub(crate) enum Lead {
    Icon(&'static str),
    /// An agent's logo, by its icon id and name.
    Logo(String, String),
    /// Something needs attention.
    Dot,
}

pub(crate) struct Part {
    pub(crate) view: HubView,
    pub(crate) title: String,
    pub(crate) lead: Lead,
    pub(crate) count: Option<usize>,
    /// Another kind of thing starts here: a line stands above it.
    pub(crate) apart: bool,
}

/// What a click on a list's row does.
#[derive(Clone)]
pub(crate) enum RowOpens {
    View(HubView),
    /// The rules for every project aren't there yet: the click writes them.
    CreateEveryProjectRules,
}

pub(crate) struct ListEntry {
    pub(crate) title: String,
    pub(crate) sub: String,
    /// A word on the right: when agents use a skill if that isn't "when it fits", or that it is
    /// this project's own.
    pub(crate) note: Option<String>,
    pub(crate) lead: Lead,
    pub(crate) opens: RowOpens,
}

pub(crate) enum ListRow {
    /// A name over the rows after it.
    Group(String),
    Entry(ListEntry),
    /// The files agents keep for themselves, folded or not.
    InternalFiles {
        count: usize,
    },
}

impl ListRow {
    pub(crate) fn entry(&self) -> Option<&ListEntry> {
        match self {
            ListRow::Entry(entry) => Some(entry),
            _ => None,
        }
    }
}

fn named(file: &str, title: String, subtitle: String) -> RowOpens {
    RowOpens::View(HubView::File(HubFileTarget {
        path: file.to_string(),
        title,
        subtitle,
        ..HubFileTarget::default()
    }))
}

fn instruction_entries(library: &HubAnswer) -> Vec<ListEntry> {
    let mut entries = Vec::new();
    if let Some(project) = library.project.as_ref() {
        let instructions = &library.instructions;
        let mut targets: Vec<(HubFileTarget, &str)> = instructions
            .project
            .iter()
            .chain(&instructions.folders)
            .map(|file| (file.target(project), file.folder.as_str()))
            .collect();
        let missing = instructions.project.is_empty();
        if missing {
            targets.insert(0, (library.new_instructions(project), ""));
        }
        for (index, (target, folder)) in targets.into_iter().enumerate() {
            entries.push(ListEntry {
                title: if folder.is_empty() {
                    target.title.clone()
                } else {
                    format!("{folder}/{}", target.title)
                },
                sub: if missing && index == 0 {
                    format!("{} has none yet", project.name)
                } else {
                    target.subtitle.clone()
                },
                note: None,
                lead: Lead::Icon(ICON_FILE_TEXT),
                opens: RowOpens::View(HubView::File(target)),
            });
        }
    }
    let every = &library.instructions.every_project;
    entries.push(ListEntry {
        title: "Rules for every project".into(),
        sub: if every.exists {
            "~/.agents/main.md".into()
        } else {
            "Not set up. Click to create them.".into()
        },
        note: None,
        lead: Lead::Icon(ICON_FILE_TEXT),
        opens: if every.exists {
            RowOpens::View(HubView::File(every.target()))
        } else {
            RowOpens::CreateEveryProjectRules
        },
    });
    entries
}

fn command_entry(library: &HubAnswer, command: &HubCommand) -> ListEntry {
    let agent = library
        .agent(&command.agent_id)
        .cloned()
        .unwrap_or_default();
    let title = if command.kind == "command" {
        format!("/{}", command.name)
    } else {
        command.name.clone()
    };
    let place = if command.scope == "project" {
        "this project"
    } else {
        "every project"
    };
    let sub = format!("{} · {place}", agent.name);
    ListEntry {
        opens: named(&command.path, title.clone(), sub.clone()),
        title,
        sub,
        note: None,
        lead: Lead::Logo(agent.icon, agent.name),
    }
}

/// A file under this computer's home, written from `~`: a list's row is too short for all of it.
fn home_as_tilde(path: &str) -> String {
    std::env::home_dir()
        .and_then(|home| {
            let rest = std::path::Path::new(path).strip_prefix(home).ok()?;
            Some(format!("~{}{}", std::path::MAIN_SEPARATOR, rest.display()))
        })
        .unwrap_or_else(|| path.to_string())
}

fn settings_entry(library: &HubAnswer, file: &HubSettingsFile) -> ListEntry {
    let agent = library.agent(&file.agent_id).cloned().unwrap_or_default();
    ListEntry {
        title: file.name.clone(),
        sub: format!("{} · {}", agent.name, home_as_tilde(&file.path)),
        note: None,
        opens: named(&file.path, file.name.clone(), agent.name.clone()),
        lead: Lead::Logo(agent.icon, agent.name),
    }
}

impl GpuiAgentsHubModalWindow {
    /// The parts under Home's icon. The ones the library hasn't answered yet aren't there.
    pub(crate) fn parts(&self, library: &HubAnswer) -> Vec<Part> {
        let part = |view: HubView, lead, count, apart| Part {
            title: view.back_label(),
            view,
            lead,
            count,
            apart,
        };
        let mut parts = Vec::new();
        let attention = library.attention.len() + self.elsewhere.len();
        if attention > 0 {
            parts.push(part(HubView::Attention, Lead::Dot, Some(attention), false));
        }
        let instructions = &library.instructions;
        parts.push(part(
            HubView::Instructions,
            Lead::Icon(ICON_FILE_TEXT),
            Some(
                instructions.project.len()
                    + instructions.folders.len()
                    + usize::from(instructions.every_project.exists),
            ),
            false,
        ));
        if let Some(project) = library.project.as_ref() {
            let count = library
                .skills
                .iter()
                .filter(|skill| skill.scope == "project")
                .count();
            parts.push(Part {
                title: format!("Skills in {}", project.name),
                ..part(
                    HubView::Skills { project: true },
                    Lead::Icon(ICON_FOLDER),
                    Some(count),
                    false,
                )
            });
        }
        parts.push(part(
            HubView::Skills { project: false },
            Lead::Icon(ICON_BOOK),
            Some(library.skills.len()),
            false,
        ));
        for (index, built_in) in library.built_in.iter().enumerate() {
            let agent = library
                .agent(&built_in.agent_id)
                .cloned()
                .unwrap_or_default();
            parts.push(Part {
                title: format!("Built into {}", agent.name),
                ..part(
                    HubView::BuiltIn(built_in.agent_id.clone()),
                    Lead::Logo(agent.icon, agent.name),
                    Some(built_in.skills.len()),
                    index == 0,
                )
            });
        }
        parts.push(part(
            HubView::Commands,
            Lead::Icon(ICON_ROBOT),
            Some(library.commands.len()),
            true,
        ));
        parts.push(part(
            HubView::Hooks,
            Lead::Icon(ICON_BOLT),
            Some(library.hooks.yours.len()),
            false,
        ));
        let settings = library.settings_files.iter().filter(|file| !file.internal);
        parts.push(part(
            HubView::SettingsFiles,
            Lead::Icon(ICON_SETTINGS),
            Some(settings.count()),
            false,
        ));
        parts.push(part(HubView::Sharing, Lead::Icon(ICON_LINK), None, false));
        parts
    }

    /// What `part`'s list holds; nothing for a part that is a page of its own.
    pub(crate) fn part_rows(&self, library: &HubAnswer, part: &HubView) -> Vec<ListRow> {
        match part {
            HubView::Instructions => instruction_entries(library)
                .into_iter()
                .map(ListRow::Entry)
                .collect(),
            HubView::Skills { project } => library
                .ordered_skills("")
                .into_iter()
                .filter(|skill| !project || skill.scope == "project")
                .map(|skill| {
                    ListRow::Entry(ListEntry {
                        title: skill.name.clone(),
                        sub: skill.description.clone(),
                        note: mode_label(&skill.mode).map(str::to_string).or_else(|| {
                            (!project && skill.scope == "project").then(|| "This project".into())
                        }),
                        lead: Lead::Icon(ICON_BOOK),
                        opens: RowOpens::View(HubView::Skill(skill.name.clone())),
                    })
                })
                .collect(),
            HubView::BuiltIn(agent) => library
                .built_in
                .iter()
                .filter(|built_in| built_in.agent_id == *agent)
                .flat_map(|built_in| &built_in.skills)
                .map(|skill| {
                    ListRow::Entry(ListEntry {
                        title: skill.name.clone(),
                        sub: skill.description.clone(),
                        note: None,
                        lead: Lead::Icon(ICON_BOOK),
                        opens: RowOpens::View(HubView::BuiltInSkill(HubReadTarget::new(
                            agent, skill,
                        ))),
                    })
                })
                .collect(),
            HubView::Commands => {
                let mut rows = Vec::new();
                for (kind, title) in [("subagent", "Subagents"), ("command", "Commands")] {
                    let of_kind: Vec<ListRow> = library
                        .commands
                        .iter()
                        .filter(|command| command.kind == kind)
                        .map(|command| ListRow::Entry(command_entry(library, command)))
                        .collect();
                    if !of_kind.is_empty() {
                        rows.push(ListRow::Group(title.into()));
                        rows.extend(of_kind);
                    }
                }
                rows
            }
            HubView::SettingsFiles => {
                let (internal, mine): (Vec<_>, Vec<_>) = library
                    .settings_files
                    .iter()
                    .partition(|file| file.internal);
                let entry = |file: &HubSettingsFile| ListRow::Entry(settings_entry(library, file));
                let mut rows: Vec<ListRow> = mine.into_iter().map(entry).collect();
                if !internal.is_empty() {
                    rows.push(ListRow::InternalFiles {
                        count: internal.len(),
                    });
                    if self.internal_files_open {
                        rows.extend(internal.into_iter().map(entry));
                    }
                }
                rows
            }
            _ => Vec::new(),
        }
    }

    /// The first thing in `part`'s list that can be shown.
    pub(crate) fn first_in_part(&self, library: &HubAnswer, part: &HubView) -> Option<HubView> {
        self.part_rows(library, part)
            .iter()
            .filter_map(ListRow::entry)
            .find_map(|entry| match &entry.opens {
                RowOpens::View(view) => Some(view.clone()),
                RowOpens::CreateEveryProjectRules => None,
            })
    }

    /// Everything the search finds, under the part it is in. Several agents can have the same skill
    /// built in: it is found once.
    pub(crate) fn found(&self, library: &HubAnswer) -> Vec<(Part, Vec<ListEntry>)> {
        let needle = self.query.trim().to_lowercase();
        let mut built_in = HashSet::new();
        self.parts(library)
            .into_iter()
            .filter(|part| part.view != HubView::Skills { project: true })
            .filter_map(|part| {
                let of_an_agent = matches!(part.view, HubView::BuiltIn(_));
                let entries: Vec<ListEntry> = self
                    .part_rows(library, &part.view)
                    .into_iter()
                    .filter_map(|row| match row {
                        ListRow::Entry(entry) => Some(entry),
                        _ => None,
                    })
                    .filter(|entry| {
                        entry.title.to_lowercase().contains(&needle)
                            || entry.sub.to_lowercase().contains(&needle)
                    })
                    .filter(|entry| !of_an_agent || built_in.insert(entry.title.clone()))
                    .collect();
                (!entries.is_empty()).then_some((part, entries))
            })
            .collect()
    }
}
