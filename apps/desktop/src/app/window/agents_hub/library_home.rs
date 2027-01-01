//! The library's Home: Needs attention, Instructions, Skills, Built into your agents and More,
//! in that order, and which page is drawn beside the strip (library_columns.rs).
//!
//! CDXC:AgentLauncher 2026-12-21 DECISION:
//! User picked design A, "One library" (Q2129), for the Agents Hub: one page in the Connectors' shape with no tabs, opening on the project you're in, Home in this order: Needs attention (only verified problems), Instructions (the project's AGENTS.md/CLAUDE.md, folder files, Rules for every project with Create), Skills (this project's first, then the shared ones), Built into your agents, then More (Hooks, Subagents and commands, Agent settings files, Sharing between agents, Apps and MCP servers in Settings › Connectors). It replaces the five tabs (Skills, MDs, Hooks, Configs & MCPs, Agent Sync) of CDXC:AgentLauncher 2026-09-28; Agent Sync lives on as Sharing between agents. Since 2026-12-28 Home is the first of the Hub's parts and not its only page (library_columns.rs).
//! SEE-ALSO: server/src/agents_hub/ (the list and every change), the phone's Settings › Agents Hub (apps/mobile/app/src/screens/settings/), /home/madda/.local/share/agent-work/Ghostex/agents-hub-redesign/decisions.md.
use super::super::native_modal_kit::hsla;
use super::library_parts::{Lead, ListEntry, Part, RowOpens};
use super::library_ui::*;
use super::model::*;
use super::widgets::{
    HubButtonSize, HubButtonVariant, ICON_BOOK, ICON_CHEVRON_DOWN, ICON_EXTERNAL_LINK,
    ICON_FILE_TEXT, ICON_FOLDER, ICON_LINK, ICON_PLUS, ICON_REFRESH, empty_note, hub_button,
    hub_search_input, icon,
};
use super::window::{AgentsHubModalCommand, GpuiAgentsHubModalWindow};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use gpui_component::scroll::Scrollbar;

/// How many skills Home lists before "All N skills".
const HOME_SKILLS: usize = 6;

impl GpuiAgentsHubModalWindow {
    /// The shown page, beside the strip and the list.
    pub(crate) fn render_page(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let body = match self.current_view().clone() {
            HubView::Sharing => return self.render_sharing(window, cx),
            HubView::File(target) => return self.render_file_view(target, window, cx),
            HubView::BuiltInSkill(target) => return self.render_built_in_skill(target, window, cx),
            HubView::Home => self.render_home(window, cx),
            HubView::Attention => self.render_attention(cx),
            HubView::Skill(name) => self.render_skill(name, cx),
            HubView::Hooks => self.render_hooks(cx),
            part @ (HubView::Instructions
            | HubView::Skills { .. }
            | HubView::BuiltIn(_)
            | HubView::Commands
            | HubView::SettingsFiles) => self.render_nothing_picked(&part),
        };
        page_frame()
            .child(
                div()
                    .id("agents-hub-page")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.page_scroll)
                    .child(body),
            )
            .child(Scrollbar::vertical(&self.page_scroll))
            .into_any_element()
    }

    /// Beside a list with nothing in it: what would be there.
    fn render_nothing_picked(&self, part: &HubView) -> AnyElement {
        let line = match part {
            HubView::Instructions => "The rules your agents read before they start.",
            HubView::Skills { project: true } => {
                "Only agents that work in this project have these. Add skill can put one here."
            }
            HubView::Skills { .. } => {
                "Add skill finds one on skills.sh, takes a GitHub link, or starts your own."
            }
            HubView::Commands => {
                "Subagents are helpers an agent hands work to. Commands are prompts you start with /name."
            }
            HubView::SettingsFiles => {
                "Each agent's own settings: its model, permissions, hooks and the servers it reaches."
            }
            _ => "Skills an agent brought with it or got from its own account.",
        };
        page_column()
            .when(self.library.is_some(), |column| {
                column.child(detail_head(
                    &self.hp,
                    None,
                    &part.back_label(),
                    line,
                    Vec::new(),
                ))
            })
            .into_any_element()
    }

    /// "‹ <previous view>" over a view that has one to go back to.
    pub(crate) fn render_back(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.has_back() {
            return None;
        }
        let under = self.views.get(self.views.len().checked_sub(2)?)?;
        let label = match (under, self.library.as_ref()) {
            (HubView::BuiltIn(agent), Some(library)) => built_into(library, agent),
            _ => under.back_label(),
        };
        Some(back_link(&self.hp, label, cx))
    }

    fn render_home(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let hp = self.hp;
        let refreshing = self.loading;
        let mut actions = Vec::new();
        if let Some(project) = self
            .library
            .as_ref()
            .and_then(|library| library.project.as_ref())
        {
            actions.push(
                gpui_component::h_flex()
                    .gap(px(6.0))
                    .items_center()
                    .child(icon(ICON_FOLDER, 14.0, hp.muted))
                    .child(trailing(&hp, project.name.clone()))
                    .into_any_element(),
            );
        }
        actions.push(
            hub_button(
                &hp,
                "agents-hub-refresh",
                HubButtonVariant::Ghost,
                HubButtonSize::Default,
                Some(ICON_REFRESH),
                None,
                refreshing,
                |this: &mut Self, _window, cx| this.reload(cx),
                cx,
            )
            .into_any_element(),
        );
        actions.push(
            hub_button(
                &hp,
                "agents-hub-add-skill",
                HubButtonVariant::Quiet,
                HubButtonSize::Default,
                Some(ICON_PLUS),
                Some(SharedString::from("Add skill")),
                self.library.is_none(),
                |this: &mut Self, window, cx| this.open_add(window, cx),
                cx,
            )
            .into_any_element(),
        );
        let mut column = page_column()
            .child(page_header(
                &hp,
                "Agents Hub",
                "Skills and instructions for every agent. Ghostex keeps them all in step.",
                actions,
            ))
            .child(div().pt(px(10.0)).child(hub_search_input(
                &hp,
                &self.inputs.search,
                window,
                cx,
            )));
        let Some(library) = self.library.clone() else {
            let message = match self.library_error.as_deref() {
                Some(error)
                    if error.contains("404")
                        || error.to_lowercase().contains("unknown")
                        || error.to_lowercase().contains("no gxserver endpoint") => {
                    "Ghostex's background service on this computer is older than this app. Restart Ghostex to finish updating.".to_string()
                }
                Some(error) => format!("Couldn't read your agents' files. {error}"),
                None => "Reading your agents' files…".to_string(),
            };
            return column.child(empty_note(&hp, message)).into_any_element();
        };
        let query = self.query.trim().to_string();
        if !query.is_empty() {
            let found = self.found(&library);
            if found.is_empty() {
                column = column.child(note(&hp, format!("Nothing matches “{query}”.")));
            }
            for (part, entries) in found {
                column = column
                    .child(section(&hp, &part.title, Some(entries.len()), None, None))
                    .child(card(&hp, self.found_rows(&library, &part, entries, cx)));
            }
            return column.into_any_element();
        }
        let attention = library.attention.len() + self.elsewhere.len();
        if attention > 0 {
            column = column
                .child(section(&hp, "Needs attention", Some(attention), None, None))
                .child(card(&hp, self.attention_rows(&library, cx)));
        }
        column = column
            .child(section(&hp, "Instructions", None, None, None))
            .child(card(&hp, self.instruction_rows(&library, cx)));
        let skills = library.ordered_skills("");
        let where_first = library
            .project
            .as_ref()
            .map(|project| format!("In {} first, then the shared ones", project.name));
        column = column
            .child(section(
                &hp,
                "Skills",
                Some(skills.len()),
                where_first,
                None,
            ))
            .child(card(&hp, self.home_skill_rows(&library, &skills, cx)));
        if !library.built_in.is_empty() {
            column = column
                .child(section(
                    &hp,
                    "Built into your agents",
                    Some(library.built_in_count()),
                    None,
                    Some("Skills an agent brought with it or got from its own account. They work next to the shared ones."),
                ))
                .child(card(&hp, self.built_in_rows(&library, cx)));
        }
        column
            .child(section(&hp, "More", None, None, None))
            .child(card(&hp, self.more_rows(&library, cx)))
            .into_any_element()
    }

    pub(crate) fn attention_rows(
        &self,
        library: &HubAnswer,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let hp = self.hp;
        library
            .attention
            .iter()
            .chain(&self.elsewhere)
            .enumerate()
            .map(|(index, problem)| {
                if let Some(file) = problem.rules_file.as_ref() {
                    return self.rules_file_row(problem, file, index, cx);
                }
                let mut parts = RowParts::new(problem.title.clone())
                    .lead(attention_dot(&hp))
                    .sub(problem.detail.clone());
                if let Some(label) = problem.action_label.clone() {
                    let problem = problem.clone();
                    let busy = self.busy.contains(&problem.id)
                        || problem
                            .action
                            .as_ref()
                            .is_some_and(|action| self.busy.contains(action));
                    parts = parts.right(
                        hub_button(
                            &hp,
                            SharedString::from(format!("agents-hub-attention-{index}")),
                            HubButtonVariant::Quiet,
                            HubButtonSize::Small,
                            None,
                            Some(SharedString::from(label)),
                            busy,
                            move |this: &mut Self, _window, cx| {
                                this.run_problem_action(problem.clone(), cx)
                            },
                            cx,
                        )
                        .into_any_element(),
                    );
                }
                plain_row(&hp, parts)
            })
            .collect()
    }

    fn instruction_rows(&self, library: &HubAnswer, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let hp = self.hp;
        let mut rows = Vec::new();
        if let Some(project) = library.project.as_ref() {
            for file in &library.instructions.project {
                let readers = if file.readers.is_empty() {
                    "No agent reads it here".to_string()
                } else {
                    let names = agent_names(&file.readers, library);
                    let verb = if file.readers.len() == 1 && names != "All agents" {
                        "reads"
                    } else {
                        "read"
                    };
                    format!("{names} {verb} it")
                };
                let target = file.target(project);
                let mut parts = RowParts::new(file.name.clone())
                    .lead(lead_icon(&hp, ICON_FILE_TEXT))
                    .sub(format!("{} · {readers}", project.name));
                if let Some(age) = edited_ago(file.modified_ms) {
                    parts = parts.right(trailing(&hp, age));
                }
                rows.push(self.nav_row(
                    SharedString::from(format!("agents-hub-instr-{}", file.name)),
                    parts,
                    move |this, window, cx| {
                        this.open_view(HubView::File(target.clone()), window, cx)
                    },
                    cx,
                ));
            }
            if library.instructions.project.is_empty() {
                let target = library.new_instructions(project);
                rows.push(self.nav_row("agents-hub-instr-new",
                    RowParts::new("AGENTS.md")
                        .lead(lead_icon(&hp, ICON_FILE_TEXT))
                        .sub(format!(
                            "{} has none yet. Write the rules every agent follows in this project.",
                            project.name
                        )),
                    move |this, window, cx| {
                        this.open_view(HubView::File(target.clone()), window, cx)
                    },
                    cx,
                ));
            }
            let folders = &library.instructions.folders;
            if !folders.is_empty() {
                let names: Vec<String> = folders.iter().map(|file| file.folder.clone()).collect();
                let first = folders[0].target(project);
                let title = if folders.len() == 1 {
                    "1 folder file".to_string()
                } else {
                    format!("{} folder files", folders.len())
                };
                rows.push(
                    self.nav_row(
                        "agents-hub-instr-folders",
                        RowParts::new(title)
                            .lead(lead_icon(&hp, ICON_FOLDER))
                            .sub(format!(
                                "{} · each one applies only in its folder",
                                some_names(&names, 3)
                            )),
                        move |this, window, cx| {
                            // The list holds them all; the first is shown while there is room beside it.
                            let first = this
                                .side_by_side(&HubView::Instructions)
                                .then(|| HubView::File(first.clone()));
                            this.show_in_part(HubView::Instructions, first, window, cx)
                        },
                        cx,
                    ),
                );
            }
        }
        let every = &library.instructions.every_project;
        if every.exists {
            let sub = if every.not_reading.is_empty() {
                format!(
                    "{} read it in every project",
                    agent_names(&every.readers, library)
                )
            } else {
                format!(
                    "{} don't read it yet. Sharing between agents sets them up.",
                    agent_names(&every.not_reading, library)
                )
            };
            let target = every.target();
            let mut parts = RowParts::new("Rules for every project")
                .lead(lead_icon(&hp, ICON_FILE_TEXT))
                .sub(sub);
            if let Some(age) = edited_ago(every.modified_ms) {
                parts = parts.right(trailing(&hp, age));
            }
            rows.push(self.nav_row(
                "agents-hub-instr-every",
                parts,
                move |this, window, cx| this.open_view(HubView::File(target.clone()), window, cx),
                cx,
            ));
        } else {
            rows.push(plain_row(
                &hp,
                RowParts::new("Rules for every project")
                    .lead(lead_icon(&hp, ICON_FILE_TEXT))
                    .sub("Not set up. Write them once and every agent reads them in every project.")
                    .right(
                        hub_button(
                            &hp,
                            "agents-hub-create-every",
                            HubButtonVariant::Quiet,
                            HubButtonSize::Small,
                            None,
                            Some(SharedString::from("Create")),
                            self.busy.contains("createEveryProjectRules"),
                            |this: &mut Self, _window, cx| this.create_every_project_rules(cx),
                            cx,
                        )
                        .into_any_element(),
                    ),
            ));
        }
        if library.project.is_none() {
            rows.push(plain_row(
                &hp,
                RowParts::new("No project open")
                    .sub("Open a project to see the instructions and skills it keeps."),
            ));
        }
        rows
    }

    /// A skill's row: its name and tags, what it does, and who has it.
    pub(crate) fn skill_row(
        &self,
        library: &HubAnswer,
        skill: &HubSkill,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let hp = self.hp;
        let mut parts = RowParts::new(skill.name.clone())
            .lead(lead_icon(&hp, ICON_BOOK))
            .sub(skill.description.clone());
        if skill.scope == "project" {
            parts = parts.tag(tag(&hp, "This project"));
        }
        if let Some(mode) = mode_label(&skill.mode) {
            parts = parts.tag(tag(&hp, mode));
        }
        let holders: Vec<String> = skill
            .agents
            .iter()
            .filter(|row| row.mode != "off")
            .map(|row| row.agent_id.clone())
            .collect();
        let audience = match agent_names(&holders, library) {
            _ if holders.is_empty() => "No agent".to_string(),
            names if names == "All agents" || holders.len() <= 3 => names,
            _ => format!("{} agents", holders.len()),
        };
        parts = parts.right(trailing(&hp, audience));
        let name = skill.name.clone();
        self.nav_row(
            SharedString::from(format!("agents-hub-skill-{}", skill.name)),
            parts,
            move |this, window, cx| this.open_view(HubView::Skill(name.clone()), window, cx),
            cx,
        )
    }

    fn home_skill_rows(
        &self,
        library: &HubAnswer,
        skills: &[&HubSkill],
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let hp = self.hp;
        if skills.is_empty() {
            return vec![plain_row(
                &hp,
                RowParts::new("No skills yet").sub(
                    "Add skill finds one on skills.sh, takes a GitHub link, or starts your own.",
                ),
            )];
        }
        let shown = if self.all_skills_open {
            skills.len()
        } else {
            skills.len().min(HOME_SKILLS)
        };
        let mut rows: Vec<AnyElement> = skills[..shown]
            .iter()
            .map(|skill| self.skill_row(library, skill, cx))
            .collect();
        if shown < skills.len() {
            let shared = skills
                .iter()
                .filter(|skill| skill.scope == "shared")
                .count();
            let project = skills
                .iter()
                .filter(|skill| skill.scope == "project")
                .count();
            let own = skills.len() - shared - project;
            let mut counts = vec![format!("{shared} shared")];
            if project > 0 {
                counts.push(format!("{project} in this project"));
            }
            if own > 0 {
                counts.push(format!("{own} only in one agent's folder"));
            }
            let hover = hsla(hp.raised_hover);
            rows.push(
                div()
                    .id("agents-hub-all-skills")
                    .w_full()
                    .cursor_pointer()
                    .hover(move |style| style.bg(hover))
                    .on_click(cx.listener(|this, _: &gpui::ClickEvent, _window, cx| {
                        this.all_skills_open = true;
                        cx.notify();
                    }))
                    .child(plain_row(
                        &hp,
                        RowParts::new(format!("All {} skills", skills.len()))
                            .lead(icon(ICON_CHEVRON_DOWN, 16.0, hp.muted))
                            .sub(counts.join(" · ")),
                    ))
                    .into_any_element(),
            );
        }
        rows
    }

    fn built_in_rows(&self, library: &HubAnswer, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let hp = self.hp;
        library
            .built_in
            .iter()
            .map(|built_in| {
                let agent = library
                    .agent(&built_in.agent_id)
                    .cloned()
                    .unwrap_or_default();
                let names: Vec<String> = built_in
                    .skills
                    .iter()
                    .map(|skill| skill.name.clone())
                    .collect();
                let id = built_in.agent_id.clone();
                self.nav_row(
                    SharedString::from(format!("agents-hub-builtin-{id}")),
                    RowParts::new(agent.name.clone())
                        .lead(lead_logo(&hp, &agent.icon, &agent.name))
                        .sub(some_names(&names, 4))
                        .right(trailing(&hp, built_in.skills.len().to_string())),
                    move |this, window, cx| {
                        this.open_view(HubView::BuiltIn(id.clone()), window, cx)
                    },
                    cx,
                )
            })
            .collect()
    }

    fn more_rows(&self, library: &HubAnswer, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let hp = self.hp;
        let yours = library.hooks.yours.len();
        let reporting = library
            .hooks
            .ghostex
            .iter()
            .filter(|hooks| hooks.state == "installed")
            .count();
        let hooks_sub = match (yours, reporting) {
            (0, 0) => "None of yours".to_string(),
            (yours, 0) => format!("{yours} of yours"),
            (0, reporting) => format!("Ghostex status updates in {}", plural(reporting, "agent")),
            (yours, reporting) => format!(
                "{yours} of yours · Ghostex status updates in {}",
                plural(reporting, "agent")
            ),
        };
        let subagents = library
            .commands
            .iter()
            .filter(|c| c.kind == "subagent")
            .count();
        let commands = library.commands.len() - subagents;
        let commands_sub = match (subagents, commands) {
            (0, 0) => "None yet".to_string(),
            (subagents, 0) => plural(subagents, "subagent"),
            (0, commands) => plural(commands, "command"),
            (subagents, commands) => format!(
                "{} · {}",
                plural(subagents, "subagent"),
                plural(commands, "command")
            ),
        };
        let mut with_files: Vec<String> = Vec::new();
        for file in library.settings_files.iter().filter(|file| !file.internal) {
            let name = library.agent_name(&file.agent_id);
            if !with_files.contains(&name) {
                with_files.push(name);
            }
        }
        let sharing = &library.sharing;
        let sharing_sub = if !sharing.own_copies.is_empty() {
            let names: Vec<String> = sharing
                .own_copies
                .iter()
                .map(|(agent, _)| library.agent_name(agent))
                .collect();
            let most = sharing
                .own_copies
                .iter()
                .map(|(_, count)| *count)
                .max()
                .unwrap_or(0);
            format!(
                "{} keep their own copies of up to {} shared skills",
                join_names(&names),
                most
            )
        } else if sharing.agents_needing_changes > 0 {
            format!(
                "{} can be set up to share",
                plural(sharing.agents_needing_changes, "agent")
            )
        } else {
            "Every agent shares the same skills and rules".to_string()
        };
        vec![
            self.nav_row(
                "agents-hub-more-hooks",
                RowParts::new("Hooks")
                    .lead(lead_icon(&hp, ICON_BOLT))
                    .sub(hooks_sub),
                |this, window, cx| this.open_view(HubView::Hooks, window, cx),
                cx,
            ),
            self.nav_row(
                "agents-hub-more-commands",
                RowParts::new("Subagents and commands")
                    .lead(lead_icon(&hp, ICON_ROBOT))
                    .sub(commands_sub),
                |this, window, cx| this.open_view(HubView::Commands, window, cx),
                cx,
            ),
            self.nav_row(
                "agents-hub-more-settings",
                RowParts::new("Agent settings files")
                    .lead(lead_icon(&hp, ICON_SETTINGS))
                    .sub(join_names(&with_files)),
                |this, window, cx| this.open_view(HubView::SettingsFiles, window, cx),
                cx,
            ),
            self.nav_row(
                "agents-hub-more-sharing",
                RowParts::new("Sharing between agents")
                    .lead(icon(ICON_LINK, 18.0, hp.muted))
                    .sub(sharing_sub),
                |this, window, cx| this.open_view(HubView::Sharing, window, cx),
                cx,
            ),
            {
                let hover = hsla(hp.raised_hover);
                div()
                    .id("agents-hub-more-connectors")
                    .w_full()
                    .cursor_pointer()
                    .hover(move |style| style.bg(hover))
                    .on_click(cx.listener(|this, _: &gpui::ClickEvent, _window, cx| {
                        this.send(AgentsHubModalCommand::OpenConnectors, cx)
                    }))
                    .child(plain_row(
                        &hp,
                        RowParts::new("Apps and MCP servers")
                            .lead(lead_icon(&hp, ICON_PLUG))
                            .sub("In Settings › Connectors")
                            .right(icon(ICON_EXTERNAL_LINK, 16.0, hp.muted)),
                    ))
                    .into_any_element()
            },
        ]
    }

    /// What the search found in one part. A skill's row is the one Home shows it in.
    fn found_rows(
        &self,
        library: &HubAnswer,
        part: &Part,
        entries: Vec<ListEntry>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        entries
            .into_iter()
            .enumerate()
            .filter_map(|(index, entry)| {
                let RowOpens::View(view) = entry.opens else {
                    return None;
                };
                if let HubView::Skill(name) = &view {
                    return Some(self.skill_row(library, library.skill(name)?, cx));
                }
                let home = part.view.clone();
                Some(
                    self.nav_row(
                        format!("agents-hub-found-{home:?}-{index}"),
                        RowParts::new(entry.title)
                            .lead(self.row_lead(&entry.lead))
                            .sub(entry.sub),
                        move |this, window, cx| {
                            this.show_in_part(home.clone(), Some(view.clone()), window, cx)
                        },
                        cx,
                    ),
                )
            })
            .collect()
    }

    fn row_lead(&self, lead: &Lead) -> AnyElement {
        match lead {
            Lead::Icon(path) => lead_icon(&self.hp, path),
            Lead::Logo(id, name) => lead_logo(&self.hp, id, name),
            Lead::Dot => attention_dot(&self.hp),
        }
    }
}

/// "Built into Codex".
pub(crate) fn built_into(library: &HubAnswer, agent_id: &str) -> String {
    format!("Built into {}", library.agent_name(agent_id))
}

/// "1 agent", "3 agents".
pub(crate) fn plural(count: usize, noun: &str) -> String {
    if count == 1 {
        format!("1 {noun}")
    } else {
        format!("{count} {noun}s")
    }
}
