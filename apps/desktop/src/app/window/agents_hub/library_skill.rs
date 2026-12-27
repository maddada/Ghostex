//! A skill's page: when agents use it, which agents have it and which copy each one reads, its
//! files, and Remove.
use super::super::native_modal_kit::{ModalSegmentedItem, modal_segmented_control};
use super::library_file::toolbar_button;
use super::library_ui::*;
use super::model::*;
use super::widgets::*;
use super::window::{AgentsHubModalCommand, GpuiAgentsHubModalWindow, HubDialog};
use gpui::{
    AnyElement, Context, IntoElement, ParentElement as _, SharedString, Styled as _, div, px,
};

/// The three ways an agent can use a skill, in the order the switch shows them.
const MODES: [&str; 3] = ["auto", "typed", "off"];

impl GpuiAgentsHubModalWindow {
    pub(crate) fn render_skill(&mut self, name: String, cx: &mut Context<Self>) -> AnyElement {
        let hp = self.hp;
        let back = self.render_back(cx);
        let Some(library) = self.library.clone() else {
            return page_column().child(back).into_any_element();
        };
        let detail = self
            .skill_detail
            .clone()
            .filter(|detail| detail.skill.name == name);
        let Some(skill) = detail
            .as_ref()
            .map(|detail| detail.skill.clone())
            .or_else(|| library.skill(&name).cloned())
        else {
            return page_column()
                .child(back)
                .child(note(
                    &hp,
                    format!("{name} isn't on this computer any more."),
                ))
                .into_any_element();
        };
        let folder = detail
            .as_ref()
            .map(|detail| detail.folder.clone())
            .filter(|folder| !folder.is_empty());
        let mut actions = Vec::new();
        if let Some(folder) = folder.clone() {
            let copy = folder.clone();
            let copied = self.path_copied();
            actions.push(toolbar_button(
                &hp,
                "agents-hub-skill-copy-path",
                if copied { ICON_CHECK } else { ICON_COPY },
                if copied {
                    "Path copied"
                } else {
                    "Copy folder path"
                },
                false,
                move |this: &mut Self, _window, cx| this.copy_path(copy.clone(), cx),
                cx,
            ));
            actions.push(toolbar_button(
                &hp,
                "agents-hub-skill-open-folder",
                ICON_FOLDER_OPEN,
                "Open folder",
                false,
                move |this: &mut Self, _window, cx| {
                    this.send(
                        AgentsHubModalCommand::OpenPath {
                            path: folder.clone(),
                        },
                        cx,
                    )
                },
                cx,
            ));
        }
        let place = match skill.scope.as_str() {
            "project" => library.project.as_ref().map_or_else(
                || "This project".to_string(),
                |project| format!("In {}", project.name),
            ),
            "shared" => "Shared by every agent".to_string(),
            _ => "Only in an agent's own folder".to_string(),
        };
        let subtitle = if skill.description.is_empty() {
            place
        } else {
            skill.description.clone()
        };
        let mut column = page_column().child(back).child(detail_head(
            &hp,
            Some(lead_icon(&hp, ICON_BOOK)),
            &skill.name,
            &subtitle,
            actions,
        ));
        column = column
            .child(section(&hp, "When agents use it", None, None, None))
            .child(self.mode_switch(&skill, detail.as_ref(), &library, cx));
        column = column
            .child(section(
                &hp,
                "Who has it",
                Some(skill.agents.len()),
                None,
                Some("Expected from the files on this computer."),
            ))
            .child(card(&hp, self.holder_rows(&library, &skill, cx)));
        column = column.child(section(
            &hp,
            "Files",
            detail.as_ref().map(|detail| detail.files.len()),
            None,
            None,
        ));
        column = match detail.as_ref() {
            Some(detail) => column.child(card(&hp, self.skill_file_rows(&skill.name, detail, cx))),
            None => column.child(note(&hp, "Reading its files…")),
        };
        if skill.ghostex {
            column = column.child(div().pt(px(14.0)).child(note(
                &hp,
                "Ghostex brings this skill and keeps it up to date.",
            )));
        } else {
            let remove_name = skill.name.clone();
            column = column.child(div().pt(px(18.0)).child(card(
                &hp,
                vec![plain_row(
                    &hp,
                    RowParts::new("Remove this skill")
                        .lead(lead_icon(&hp, ICON_TRASH))
                        .sub("It moves to a backup folder, and no agent sees it any more.")
                        .right(
                            hub_button(
                                &hp,
                                "agents-hub-skill-remove",
                                HubButtonVariant::Quiet,
                                HubButtonSize::Small,
                                None,
                                Some(SharedString::from("Remove")),
                                self.busy.contains("remove"),
                                move |this: &mut Self, _window, cx| {
                                    this.dialog = Some(HubDialog::Remove(remove_name.clone()));
                                    cx.notify();
                                },
                                cx,
                            )
                            .into_any_element(),
                        ),
                )],
            )));
        }
        column.into_any_element()
    }

    /// When it fits / Only when typed / Off, for every agent at once, and what the choice means.
    fn mode_switch(
        &self,
        skill: &HubSkill,
        detail: Option<&HubSkillDetail>,
        library: &HubAnswer,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let hp = self.hp;
        let selected = MODES
            .iter()
            .position(|mode| *mode == skill.mode)
            .unwrap_or(usize::MAX);
        let name = skill.name.clone();
        let switch = modal_segmented_control(
            &hp.modal,
            "agents-hub-skill-mode",
            &[
                ModalSegmentedItem {
                    icon: None,
                    label: "When it fits",
                },
                ModalSegmentedItem {
                    icon: None,
                    label: "Only when typed",
                },
                ModalSegmentedItem {
                    icon: None,
                    label: "Off",
                },
            ],
            selected,
            move |this: &mut Self, index, _window, cx| {
                if let Some(mode) = MODES.get(index) {
                    this.set_skill_mode(name.clone(), *mode, None, cx);
                }
            },
            cx,
        );
        let meaning = match skill.mode.as_str() {
            "auto" => format!(
                "Agents read what it's for and use it when a task fits. Typing /{} in a chat uses it too.",
                skill.name
            ),
            "typed" => format!("Agents use it only when you type /{} in a chat.", skill.name),
            "off" => "Agents don't see it.".to_string(),
            _ => "Agents use it in different ways. Pick one for all of them, or change one agent below.".to_string(),
        };
        let mut lines = vec![note(&hp, meaning)];
        let cannot: Vec<String> = detail
            .map(|detail| detail.cannot_turn_off.clone())
            .unwrap_or_default()
            .into_iter()
            .filter(|id| skill.agents.iter().any(|row| row.agent_id == *id))
            .collect();
        if skill.mode == "off" && !cannot.is_empty() {
            lines.push(note(
                &hp,
                format!(
                    "{} can't turn single skills off, so they keep it.",
                    agent_names(&cannot, library)
                ),
            ));
        }
        gpui_component::v_flex()
            .w_full()
            .gap(px(8.0))
            .child(div().w(px(420.0)).max_w_full().child(switch))
            .children(lines)
            .into_any_element()
    }

    /// One row per agent: which copy it reads, and Compare where its own copy differs.
    fn holder_rows(
        &self,
        library: &HubAnswer,
        skill: &HubSkill,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let hp = self.hp;
        if skill.agents.is_empty() {
            return vec![plain_row(
                &hp,
                RowParts::new("No agent has it")
                    .sub("None of your agents read the folder it's in."),
            )];
        }
        skill
            .agents
            .iter()
            .map(|row| {
                let agent = library.agent(&row.agent_id).cloned().unwrap_or_default();
                let name = if agent.name.is_empty() {
                    row.agent_id.clone()
                } else {
                    agent.name.clone()
                };
                let mut parts = RowParts::new(name)
                    .lead(lead_logo(&hp, &agent.icon, &agent.name))
                    .sub(copy_label(row, library));
                if skill.mode == "varies" {
                    parts = parts.right(trailing(
                        &hp,
                        mode_label(&row.mode).unwrap_or("When it fits"),
                    ));
                }
                if row.copy == "own" && row.differs && skill.scope == "shared" {
                    let skill_name = skill.name.clone();
                    let agent_id = row.agent_id.clone();
                    parts = parts.right(
                        hub_button(
                            &hp,
                            SharedString::from(format!("agents-hub-compare-{}", row.agent_id)),
                            HubButtonVariant::Quiet,
                            HubButtonSize::Small,
                            None,
                            Some(SharedString::from("Compare")),
                            false,
                            move |this: &mut Self, _window, cx| {
                                this.open_compare(skill_name.clone(), agent_id.clone(), cx)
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

    fn skill_file_rows(
        &self,
        skill: &str,
        detail: &HubSkillDetail,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let hp = self.hp;
        detail
            .files
            .iter()
            .map(|file| {
                let target = HubFileTarget {
                    path: file.path.clone(),
                    title: file.relative.clone(),
                    subtitle: skill.to_string(),
                    readers: Vec::new(),
                    instructions: false,
                    ..HubFileTarget::default()
                };
                let mut parts =
                    RowParts::new(file.relative.clone()).lead(lead_icon(&hp, ICON_FILE_TEXT));
                if let Some(age) = edited_ago(file.modified_ms) {
                    parts = parts.right(trailing(&hp, age));
                }
                nav_row(
                    &hp,
                    SharedString::from(format!("agents-hub-skill-file-{}", file.path)),
                    parts,
                    move |this, window, cx| {
                        this.open_view(HubView::File(target.clone()), window, cx)
                    },
                    cx,
                )
            })
            .collect()
    }
}
