//! The dialogs drawn over the library, inside the Hub: Claude skips AGENTS.md, Compare an
//! agent's own copy with the shared one, Remove, leaving an edited file, and Add skill.
use super::super::native_modal_kit::{
    MODAL_MONO_FONT, MarkdownBox, MarkdownColors, ModalSegmentedItem, hsla, modal_segmented_control,
};
use super::library_ui::*;
use super::model::*;
use super::palette::HubPalette;
use super::widgets::*;
use super::window::{AddStep, GpuiAgentsHubModalWindow, HubDialog};
use gpui::{
    AnyElement, ClickEvent, Context, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    px,
};
use gpui_component::{h_flex, v_flex};

/// The Add skill dialog lists this many skills.sh results.
const SEARCH_RESULTS: usize = 8;

fn dialog_title(hp: &HubPalette, title: impl Into<String>) -> AnyElement {
    div()
        .text_size(px(16.0))
        .line_height(px(22.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(hsla(hp.foreground))
        .child(masked(title))
        .into_any_element()
}

fn error_line(hp: &HubPalette, text: &str) -> AnyElement {
    div()
        .text_size(px(13.0))
        .line_height(px(18.0))
        .text_color(hsla(hp.err))
        .child(masked(text))
        .into_any_element()
}

/// A file's text as it is written, in a bordered, scrolling box: Compare puts two copies side by
/// side, where the Markdown signs are part of what differs.
fn text_box(hp: &HubPalette, id: impl Into<SharedString>, text: &str, height: f32) -> AnyElement {
    let shown: String = text.lines().take(400).collect::<Vec<_>>().join("\n");
    div()
        .id(id.into())
        .w_full()
        .h(px(height))
        .overflow_y_scroll()
        .rounded(px(8.0))
        .border_1()
        .border_color(hsla(hp.line))
        .bg(hsla(hp.editor.background))
        .p(px(10.0))
        .font_family(MODAL_MONO_FONT)
        .text_size(px(12.0))
        .line_height(px(17.0))
        .text_color(hsla(hp.editor.foreground))
        .child(masked(shown))
        .into_any_element()
}

/// A SKILL.md without its front matter: the review already shows the name and what it's for.
pub(crate) fn skill_body(content: &str) -> &str {
    let mut lines = content.split_inclusive('\n');
    let Some(first) = lines.next().filter(|line| line.trim_end() == "---") else {
        return content;
    };
    let mut end = first.len();
    for line in lines {
        end += line.len();
        if line.trim_end() == "---" {
            return content[end..].trim_start_matches(['\r', '\n']);
        }
    }
    content
}

fn buttons(children: Vec<AnyElement>) -> AnyElement {
    h_flex()
        .w_full()
        .pt(px(6.0))
        .gap(px(8.0))
        .justify_end()
        .children(children)
        .into_any_element()
}

impl GpuiAgentsHubModalWindow {
    pub(crate) fn render_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let hp = self.hp;
        let (width, body) = match self.dialog.as_ref()? {
            HubDialog::FixClaude(problem) => (480.0, self.fix_claude_dialog(problem.clone(), cx)),
            HubDialog::Compare {
                skill,
                agent_id,
                answer,
                error,
            } => (
                820.0,
                self.compare_dialog(
                    skill.clone(),
                    agent_id.clone(),
                    answer.clone(),
                    error.clone(),
                    cx,
                ),
            ),
            HubDialog::Remove(name) => (440.0, self.remove_dialog(name.clone(), cx)),
            HubDialog::Unsaved => (440.0, self.unsaved_dialog(cx)),
            HubDialog::Add(_) => (600.0, self.add_dialog_body(window, cx)),
        };
        let busy = !self.busy.is_empty()
            || matches!(self.dialog.as_ref(), Some(HubDialog::Add(add)) if add.adding);
        // The Hub's own panels are clear in the main window (they sit on the Settings backdrop),
        // so a dialog takes the lifted dialog fill Settings' dialogs use, over the blurred
        // artwork on an art theme (CDXC:Theming 2026-11-29 in helpers/floating_glass.rs).
        let radius = px(12.0);
        let fill = hsla(hp.modal.lifted_dialog_fill(false));
        let frost = crate::app::helpers::floating_glass_active(window)
            .then(|| {
                crate::app::helpers::floating_glass_backdrop(
                    gpui::Corners::all(radius),
                    fill,
                    hp.light,
                )
            })
            .flatten();
        let card_fill = if frost.is_some() {
            gpui::transparent_black()
        } else {
            fill
        };
        Some(
            div()
                .id("agents-hub-dialog-scrim")
                .occlude()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(hsla(scrim_color(&hp)))
                .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                    if !busy {
                        this.close_dialog(cx);
                    }
                }))
                .child(
                    v_flex()
                        .id("agents-hub-dialog")
                        .relative()
                        .w(px(width))
                        .max_w_full()
                        .max_h_full()
                        .overflow_hidden()
                        .rounded(radius)
                        .border_1()
                        .border_color(hsla(hp.line))
                        .bg(card_fill)
                        .shadow_lg()
                        // A click inside the dialog stays there.
                        .on_click(|_: &ClickEvent, _window, cx| cx.stop_propagation())
                        .children(frost)
                        .child(
                            v_flex()
                                .id("agents-hub-dialog-body")
                                .min_h_0()
                                .overflow_y_scroll()
                                .p(px(20.0))
                                .gap(px(12.0))
                                .child(body),
                        ),
                )
                .into_any_element(),
        )
    }

    fn fix_claude_dialog(&self, problem: HubProblem, cx: &mut Context<Self>) -> AnyElement {
        let hp = self.hp;
        let id = problem.id.clone();
        v_flex()
            .gap(px(10.0))
            // The notice behind the dialog already says what is wrong: this says what each answer
            // does, in the phone's words (AgentsHubCopy.readBothDetail, keepSeparateDetail).
            .child(dialog_title(&hp, "Let Claude read AGENTS.md too?"))
            .child(note(
                &hp,
                "Read both adds one line, @AGENTS.md, at the top of CLAUDE.md. Your CLAUDE.md stays as it is.",
            ))
            .child(note(
                &hp,
                "Keep them separate if that's on purpose: Ghostex stops pointing it out for this project.",
            ))
            .child(buttons(vec![
                hub_button(
                    &hp,
                    "agents-hub-fix-claude-separate",
                    HubButtonVariant::Outline,
                    HubButtonSize::Default,
                    None,
                    Some(SharedString::from("Keep them separate")),
                    self.busy.contains("keepSeparate"),
                    move |this: &mut Self, _window, cx| {
                        this.fix("keepSeparate".into(), Some(id.clone()), cx)
                    },
                    cx,
                )
                .into_any_element(),
                hub_button(
                    &hp,
                    "agents-hub-fix-claude-both",
                    HubButtonVariant::Quiet,
                    HubButtonSize::Default,
                    None,
                    Some(SharedString::from("Read both")),
                    self.busy.contains("addClaudeImport"),
                    |this: &mut Self, _window, cx| this.fix("addClaudeImport".into(), None, cx),
                    cx,
                )
                .into_any_element(),
            ]))
            .into_any_element()
    }

    fn compare_dialog(
        &self,
        skill: String,
        agent_id: String,
        answer: Option<HubCompare>,
        error: Option<String>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let hp = self.hp;
        let agent = self
            .library
            .as_ref()
            .map_or_else(|| agent_id.clone(), |library| library.agent_name(&agent_id));
        let mut body = v_flex()
            .gap(px(10.0))
            .child(dialog_title(&hp, format!("{agent}'s copy of {skill}")))
            .child(note(
                &hp,
                format!("{agent} reads its own copy, and it's different from the shared one the other agents read."),
            ));
        body = match (answer, error) {
            (_, Some(error)) => body.child(error_line(&hp, &error)),
            (None, None) => body.child(note(&hp, "Reading both copies…")),
            (Some(compare), None) => {
                let side = |title: String, text: &str, id: &'static str| {
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap(px(6.0))
                        .child(
                            div()
                                .text_size(px(13.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(hsla(hp.foreground))
                                .child(title),
                        )
                        .child(text_box(&hp, id, text, 300.0))
                };
                let mut body = body.child(
                    h_flex()
                        .w_full()
                        .gap(px(12.0))
                        .items_start()
                        .child(side(
                            "Shared copy".into(),
                            &compare.shared.content,
                            "agents-hub-compare-shared",
                        ))
                        .child(side(
                            format!("{agent}'s copy"),
                            &compare.own.content,
                            "agents-hub-compare-own",
                        )),
                );
                let others: Vec<String> = compare
                    .changed_files
                    .iter()
                    .filter(|file| !file.eq_ignore_ascii_case("SKILL.md"))
                    .cloned()
                    .collect();
                if !others.is_empty() {
                    body = body.child(note(
                        &hp,
                        format!("Also different: {}", some_names(&others, 4)),
                    ));
                }
                body
            }
        };
        let use_skill = skill.clone();
        let use_agent = agent_id.clone();
        body.child(note(
            &hp,
            format!("Giving {agent} the shared copy moves its own to a backup folder."),
        ))
        .child(buttons(vec![
            hub_button(
                &hp,
                "agents-hub-compare-keep",
                HubButtonVariant::Outline,
                HubButtonSize::Default,
                None,
                Some(SharedString::from("Keep both")),
                false,
                |this: &mut Self, _window, cx| this.close_dialog(cx),
                cx,
            )
            .into_any_element(),
            hub_button(
                &hp,
                "agents-hub-compare-use-shared",
                HubButtonVariant::Quiet,
                HubButtonSize::Default,
                None,
                Some(SharedString::from(format!("Give {agent} the shared copy"))),
                self.busy.contains("useShared"),
                move |this: &mut Self, _window, cx| {
                    this.use_shared_copy(use_skill.clone(), use_agent.clone(), cx)
                },
                cx,
            )
            .into_any_element(),
        ]))
        .into_any_element()
    }

    fn remove_dialog(&self, name: String, cx: &mut Context<Self>) -> AnyElement {
        let hp = self.hp;
        v_flex()
            .gap(px(10.0))
            .child(dialog_title(&hp, format!("Remove {name}?")))
            .child(note(
                &hp,
                "It moves to a backup folder, and no agent sees it any more.",
            ))
            .child(buttons(vec![
                hub_button(
                    &hp,
                    "agents-hub-remove-cancel",
                    HubButtonVariant::Outline,
                    HubButtonSize::Default,
                    None,
                    Some(SharedString::from("Cancel")),
                    false,
                    |this: &mut Self, _window, cx| this.close_dialog(cx),
                    cx,
                )
                .into_any_element(),
                hub_button(
                    &hp,
                    "agents-hub-remove-confirm",
                    HubButtonVariant::Quiet,
                    HubButtonSize::Default,
                    Some(ICON_TRASH),
                    Some(SharedString::from("Remove")),
                    self.busy.contains("remove"),
                    move |this: &mut Self, window, cx| this.remove_skill(name.clone(), window, cx),
                    cx,
                )
                .into_any_element(),
            ]))
            .into_any_element()
    }

    fn unsaved_dialog(&self, cx: &mut Context<Self>) -> AnyElement {
        let hp = self.hp;
        v_flex()
            .gap(px(10.0))
            .child(dialog_title(&hp, "Leave without saving?"))
            .child(note(&hp, "Your changes to this file aren't saved yet."))
            .child(buttons(vec![
                hub_button(
                    &hp,
                    "agents-hub-unsaved-leave",
                    HubButtonVariant::Outline,
                    HubButtonSize::Default,
                    None,
                    Some(SharedString::from("Leave without saving")),
                    false,
                    |this: &mut Self, window, cx| this.leave_without_saving(window, cx),
                    cx,
                )
                .into_any_element(),
                hub_button(
                    &hp,
                    "agents-hub-unsaved-stay",
                    HubButtonVariant::Quiet,
                    HubButtonSize::Default,
                    None,
                    Some(SharedString::from("Keep editing")),
                    false,
                    |this: &mut Self, _window, cx| this.close_dialog(cx),
                    cx,
                )
                .into_any_element(),
            ]))
            .into_any_element()
    }

    // ---- Add skill ----------------------------------------------------------------------------

    fn add_dialog_body(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let hp = self.hp;
        let Some(HubDialog::Add(add)) = self.dialog.as_ref() else {
            return div().into_any_element();
        };
        let step = add.step;
        let error = add.error.clone();
        let mut body = v_flex().gap(px(12.0));
        body = match step {
            AddStep::Search => body
                .child(dialog_title(&hp, "Add skill"))
                .child(hub_search_input(&hp, &self.inputs.add_query, window, cx))
                .child(self.search_results(cx))
                .child(
                    h_flex()
                        .gap(px(16.0))
                        .pt(px(4.0))
                        .child(text_link(
                            &hp,
                            "agents-hub-add-link",
                            "Add from a GitHub link",
                            |this: &mut Self, window, cx| {
                                this.set_add_step(AddStep::Link, window, cx)
                            },
                            cx,
                        ))
                        .child(text_link(
                            &hp,
                            "agents-hub-add-write",
                            "Write your own",
                            |this: &mut Self, window, cx| {
                                this.set_add_step(AddStep::Write, window, cx)
                            },
                            cx,
                        )),
                ),
            AddStep::Link => {
                let previewing = add.previewing;
                body.child(self.add_back(cx))
                    .child(dialog_title(&hp, "Add from a GitHub link"))
                    .child(note(
                        &hp,
                        "A repository, or one folder in it that holds a SKILL.md.",
                    ))
                    .child(hub_search_input(&hp, &self.inputs.add_link, window, cx))
                    .child(buttons(vec![
                        hub_button(
                            &hp,
                            "agents-hub-add-link-look",
                            HubButtonVariant::Quiet,
                            HubButtonSize::Default,
                            None,
                            Some(SharedString::from(if previewing {
                                "Looking…"
                            } else {
                                "Look at it"
                            })),
                            previewing,
                            |this: &mut Self, _window, cx| this.preview_link(cx),
                            cx,
                        )
                        .into_any_element(),
                    ]))
            }
            AddStep::Write => {
                let adding = add.adding;
                body.child(self.add_back(cx))
                    .child(dialog_title(&hp, "Write your own skill"))
                    .child(field_label(&hp, "Name"))
                    .child(hub_search_input(&hp, &self.inputs.new_name, window, cx))
                    .child(field_label(&hp, "What it's for"))
                    .child(hub_search_input(&hp, &self.inputs.new_description, window, cx))
                    .child(note(
                        &hp,
                        "Agents read this line to decide when to use it. Letters, numbers and dashes in the name.",
                    ))
                    .children(self.where_choice(cx))
                    .child(buttons(vec![
                        hub_button(
                            &hp,
                            "agents-hub-add-write-create",
                            HubButtonVariant::Quiet,
                            HubButtonSize::Default,
                            Some(ICON_PENCIL),
                            Some(SharedString::from("Create and edit")),
                            adding,
                            |this: &mut Self, _window, cx| this.write_new_skill(cx),
                            cx,
                        )
                        .into_any_element(),
                    ]))
            }
            AddStep::Review => self.review_step(body, cx),
        };
        if let Some(error) = error {
            body = body.child(error_line(&hp, &error));
        }
        body.into_any_element()
    }

    fn add_back(&self, cx: &mut Context<Self>) -> AnyElement {
        text_link(
            &self.hp,
            "agents-hub-add-back",
            "‹ Back to search",
            |this: &mut Self, window, cx| this.set_add_step(AddStep::Search, window, cx),
            cx,
        )
        .into_any_element()
    }

    fn search_results(&self, cx: &mut Context<Self>) -> AnyElement {
        let hp = self.hp;
        let Some(HubDialog::Add(add)) = self.dialog.as_ref() else {
            return div().into_any_element();
        };
        if add.previewing {
            return note(&hp, "Reading the skill…");
        }
        if add.searching && add.results.is_empty() {
            return note(&hp, "Searching skills.sh…");
        }
        if add.searched.chars().count() < 2 {
            return note(
                &hp,
                "Search skills.sh, the open list of skills people share.",
            );
        }
        if add.results.is_empty() {
            return note(
                &hp,
                format!("Nothing on skills.sh matches “{}”.", add.searched),
            );
        }
        let rows = add
            .results
            .iter()
            .take(SEARCH_RESULTS)
            .map(|result| {
                let id = result.id.clone();
                let installs = if result.installs == 1 {
                    "1 install".to_string()
                } else {
                    format!("{} installs", result.installs)
                };
                self.nav_row(
                    SharedString::from(format!("agents-hub-add-result-{}", result.id)),
                    RowParts::new(result.name.clone())
                        .lead(lead_icon(&hp, ICON_BOOK))
                        .sub(format!("{} · {installs}", result.source)),
                    move |this, _window, cx| this.preview_result(id.clone(), cx),
                    cx,
                )
            })
            .collect();
        card(&hp, rows)
    }

    /// Every project, or only the open one.
    fn where_choice(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let hp = self.hp;
        let Some(HubDialog::Add(add)) = self.dialog.as_ref() else {
            return None;
        };
        let project = self.library.as_ref()?.project.as_ref()?.name.clone();
        let switch = modal_segmented_control(
            &hp.modal,
            "agents-hub-add-where",
            &[
                ModalSegmentedItem {
                    icon: None,
                    label: "Every project",
                },
                ModalSegmentedItem {
                    icon: None,
                    label: "This project",
                },
            ],
            usize::from(add.for_project),
            |this: &mut Self, index, _window, cx| {
                if let Some(add) = this.add_dialog() {
                    add.for_project = index == 1;
                }
                cx.notify();
            },
            cx,
        );
        let meaning = if add.for_project {
            format!("Only in {project}, for every agent that works there.")
        } else {
            "Every agent, in every project.".to_string()
        };
        Some(
            v_flex()
                .gap(px(6.0))
                .child(field_label(&hp, "Where"))
                .child(div().w(px(320.0)).child(switch))
                .child(note(&hp, meaning))
                .into_any_element(),
        )
    }

    fn review_step(&self, body: gpui::Div, cx: &mut Context<Self>) -> gpui::Div {
        let hp = self.hp;
        let Some(HubDialog::Add(add)) = self.dialog.as_ref() else {
            return body;
        };
        let Some(preview) = add.preview.as_ref() else {
            return body;
        };
        let Some(skill) = preview.skills.get(add.chosen) else {
            return body;
        };
        let mut body = body
            .child(self.add_back(cx))
            .child(dialog_title(&hp, skill.name.clone()))
            .child(note(
                &hp,
                format!(
                    "From {} · {}",
                    preview.repository,
                    if skill.file_count == 1 {
                        "1 file".to_string()
                    } else {
                        format!("{} files", skill.file_count)
                    }
                ),
            ));
        if !skill.description.is_empty() {
            body = body.child(note(&hp, skill.description.clone()));
        }
        if preview.skills.len() > 1 {
            let rows = preview
                .skills
                .iter()
                .enumerate()
                .map(|(index, other)| {
                    let mut parts =
                        RowParts::new(other.name.clone()).sub(other.description.clone());
                    if index == add.chosen {
                        parts = parts.lead(icon(ICON_CHECK, 16.0, hp.foreground));
                    } else {
                        parts = parts.lead(div().size(px(16.0)).into_any_element());
                    }
                    let hover = hsla(hp.raised_hover);
                    div()
                        .id(SharedString::from(format!("agents-hub-add-pick-{index}")))
                        .w_full()
                        .cursor_pointer()
                        .hover(move |style| style.bg(hover))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                            if let Some(add) = this.add_dialog() {
                                add.chosen = index;
                            }
                            cx.notify();
                        }))
                        .child(plain_row(&hp, parts))
                        .into_any_element()
                })
                .collect();
            body = body
                .child(field_label(
                    &hp,
                    &format!(
                        "This repository has {} skills. Pick one:",
                        preview.skills.len()
                    ),
                ))
                .child(
                    div()
                        .id("agents-hub-add-picks")
                        .max_h(px(180.0))
                        .overflow_y_scroll()
                        .child(card(&hp, rows)),
                );
        }
        body = body
            .child(field_label(&hp, "SKILL.md"))
            .child(
                MarkdownBox::new(
                    "agents-hub-add-content",
                    skill_body(&skill.content).to_string(),
                    MarkdownColors {
                        light: hp.light,
                        foreground: hsla(hp.foreground),
                        muted: hsla(hp.muted),
                        panel: hsla(hp.raised),
                        hairline: hsla(hp.line),
                    },
                )
                .framed()
                .scrolls_within(200.0),
            )
            .children(self.where_choice(cx));
        let label = match (
            add.for_project,
            self.library.as_ref().and_then(|l| l.project.as_ref()),
        ) {
            (true, Some(project)) => format!("Add to {}", project.name),
            _ => "Add to every project".to_string(),
        };
        let adding = add.adding;
        body.child(buttons(vec![
            hub_button(
                &hp,
                "agents-hub-add-confirm",
                HubButtonVariant::Quiet,
                HubButtonSize::Default,
                Some(ICON_PLUS),
                Some(SharedString::from(if adding {
                    "Adding…".to_string()
                } else {
                    label
                })),
                adding,
                |this: &mut Self, _window, cx| this.add_chosen(cx),
                cx,
            )
            .into_any_element(),
        ]))
    }
}

fn field_label(hp: &HubPalette, text: &str) -> AnyElement {
    div()
        .text_size(px(13.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(hsla(hp.foreground))
        .child(text.to_string())
        .into_any_element()
}
