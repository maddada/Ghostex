//! The Inbox beside an item: Urgent, then every project, with what is open now highlighted, what
//! is done checked, and a project that is done folded to one line.

use ghostex_gx_core::{
    InboxMark, InboxPart, InboxRun, InboxRunEntry, InboxRunPhase, InboxRunProject, InboxRunSection,
    InboxSectionState, InboxStepId,
};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, px,
};
use gpui_component::{ElementExt as _, h_flex, v_flex};

use super::parts::tick_box;
use super::{LIST_WIDTH, LIST_WIDTH_NARROW};
use crate::app::element::count_badge;
use crate::app::native_chat::zoom::chat_scale;
use crate::app::native_inbox::motion::{
    Rows, Side, SplitFrame, finished_name, head_name, row_name,
};
use crate::app::native_inbox::page::InboxPage;
use crate::app::native_inbox::parts::{ROW_TEXT, age, at, icon_at, urgent_tile};
use crate::app::native_inbox::rows::{mark, text};
use crate::app::native_sidebar::status::QUESTION_COLOR;
use crate::app::screenshot_mode::masked_string;
use crate::app::window::native_modal_kit::{
    ModalPalette, app_vertical_scrollbar, hsla, rgba_of, ui_focus_ring_inset, ui_hover_wash,
};

const HEAD: f32 = 32.0;
const ROW: f32 = 30.0;
/// Where a row's title and a head's name start, and the middle of their lines.
const ROW_TITLE: (f32, f32) = (30.0, ROW / 2.0);
const HEAD_NAME: (f32, f32) = (32.0, HEAD / 2.0);

impl InboxPage {
    pub(super) fn run_list_width(&self) -> f32 {
        if self.is_narrow() {
            LIST_WIDTH_NARROW
        } else {
            LIST_WIDTH
        }
    }

    pub(super) fn render_run_list(
        &self,
        run: &InboxRun,
        split: &SplitFrame,
        p: &ModalPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let width = self.run_list_width();
        let place = (self.split).rows(Side::Beside, split, &self.run_view.list_scroll);
        let sections = run.sections();
        let count = sections.len();
        let mut column = v_flex().w(at(width)).px(at(8.0)).py(at(4.0));
        for (index, section) in sections.iter().enumerate() {
            column = column.child(
                v_flex()
                    .w_full()
                    .py(at(5.0))
                    .when(index + 1 < count, |section| {
                        section.border_b_1().border_color(hsla(p.hairline))
                    })
                    .children(self.run_section(run, section, &place, p, cx)),
            );
        }
        div()
            .relative()
            .flex_shrink_0()
            .h_full()
            // On its way the room it is in is as wide as the edge leaves it.
            .when(split.moving(), |list| list.w_full())
            .when(!split.moving(), |list| list.w(at(width)))
            .child(
                div()
                    .id("inbox-run-list")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.run_view.list_scroll)
                    .child(self.run_view.steady.content(
                        &self.run_view.list_scroll,
                        !split.moving(),
                        place.content(column),
                    )),
            )
            .child(app_vertical_scrollbar(&self.run_view.list_scroll))
            .into_any_element()
    }

    /// A section's head and its rows; the head alone for a project that is done or left out.
    fn run_section(
        &self,
        run: &InboxRun,
        section: &InboxRunSection<'_>,
        place: &Rows,
        p: &ModalPalette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let starting = run.phase == InboxRunPhase::Start;
        let state = run.section_state(section);
        let name = head_name(section.project.map(|project| project.key.as_str()));
        let head = |line: AnyElement| place.row(name.clone(), HEAD_NAME, line);
        if starting {
            let off = section
                .project
                .is_some_and(|project| run.is_off(&project.key));
            let mut lines = vec![head(self.run_start_head(run, section, false, p, cx))];
            if !off {
                lines.extend(self.run_rows(run, section, place, p, cx));
            }
            return lines;
        }
        match state {
            InboxSectionState::Open => {
                let mut lines = vec![head(self.run_head(run, section, p, cx))];
                lines.extend(self.run_rows(run, section, place, p, cx));
                lines
            }
            InboxSectionState::Skipped => vec![head(self.run_fold(run, section, None, p, cx))],
            InboxSectionState::Done(words) => {
                vec![head(self.run_fold(run, section, Some(words), p, cx))]
            }
        }
    }

    fn run_name(
        &self,
        project: Option<&InboxRunProject>,
        quiet: bool,
        p: &ModalPalette,
        cx: &gpui::App,
    ) -> Vec<AnyElement> {
        let mut parts = Vec::new();
        if let Some(project) = project {
            parts.push(self.run_tile(project, p, cx));
        }
        parts.push(
            div()
                .min_w_0()
                .truncate()
                .text_size(at(ROW_TEXT))
                .font_weight(if quiet {
                    FontWeight::MEDIUM
                } else {
                    FontWeight::SEMIBOLD
                })
                .text_color(hsla(if quiet { p.muted } else { p.foreground }))
                .child(match project {
                    Some(project) => masked_string(project.name.clone()),
                    None => "Urgent".to_string(),
                })
                .into_any_element(),
        );
        if let Some((project, computer)) =
            project.and_then(|project| Some((project, project.computer.clone()?)))
        {
            parts.push(
                h_flex()
                    .min_w_0()
                    .gap(at(4.0))
                    .text_size(at(ROW_TEXT))
                    .text_color(hsla(p.muted))
                    .child(
                        crate::app::gx_chat::session_directory::machine_icon(
                            project
                                .machine
                                .remote_id()
                                .unwrap_or(ghostex_gx_core::LOCAL_MACHINE_ID),
                        )
                        .element(13.0, 1.0, hsla(p.muted)),
                    )
                    .child(div().min_w_0().truncate().child(masked_string(computer)))
                    .into_any_element(),
            );
        }
        parts
    }

    /// The project's icon or letter, as the list draws it.
    pub(super) fn run_tile(
        &self,
        project: &InboxRunProject,
        p: &ModalPalette,
        cx: &gpui::App,
    ) -> AnyElement {
        self.tile_of(&project.machine, &project.project_id, &project.name, p, cx)
    }

    fn run_counts(&self, section: &InboxRunSection<'_>, p: &ModalPalette) -> Vec<AnyElement> {
        let waits = |entry: &&&InboxRunEntry| {
            !entry.gone && matches!(entry.mark, None | Some(InboxMark::Later))
        };
        let count = |wanted: &dyn Fn(InboxPart) -> bool| {
            (section.entries.iter())
                .filter(waits)
                .filter(|entry| wanted(entry.part))
                .count()
        };
        [
            (
                count(&|part| matches!(part, InboxPart::Quick | InboxPart::Page)),
                gpui::rgb(QUESTION_COLOR),
            ),
            (
                count(&|part| part == InboxPart::Review),
                crate::app::native_chat::review_blue(p.light),
            ),
            (count(&|part| part == InboxPart::Finished), p.success),
        ]
        .into_iter()
        .filter(|(count, _)| *count > 0)
        .map(|(count, color)| {
            count_badge(count.to_string(), hsla(color), chat_scale()).into_any_element()
        })
        .collect()
    }

    fn run_head(
        &self,
        run: &InboxRun,
        section: &InboxRunSection<'_>,
        p: &ModalPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let group = SharedString::from(format!(
            "inbox-run-head-{}",
            section.project.map_or("urgent", |project| &project.key)
        ));
        // The one that is open has its Skip over the item.
        let here = run.can_skip().map(|project| project.key.clone());
        let skip = section
            .project
            .filter(|project| here.is_some() && here.as_ref() != Some(&project.key))
            .filter(|_| {
                section
                    .entries
                    .iter()
                    .any(|entry| entry.mark.is_none() && !entry.gone)
            })
            .map(|project| project.key.clone());
        let ring = p.focus_border;
        let (ink, wash) = (p.foreground, ui_hover_wash(p.foreground));
        h_flex()
            .group(group.clone())
            .w_full()
            .h(at(HEAD))
            .pl(at(8.0))
            .pr(at(4.0))
            .gap(at(8.0))
            .when(section.project.is_none(), |head| head.child(urgent_tile()))
            .children(self.run_name(section.project, false, p, cx))
            .child(div().flex_1())
            .when_some(skip, |head, project| {
                head.child(
                    div()
                        .invisible()
                        .group_hover(group.clone(), |skip| skip.visible())
                        .child(
                            div()
                                .id(SharedString::from(format!("inbox-run-skip-{project}")))
                                .role(gpui::Role::Button)
                                .aria_label("Skip this project")
                                .tab_index(0)
                                .focus_visible(move |skip| skip.shadow(ui_focus_ring_inset(ring)))
                                .px(at(7.0))
                                .rounded(at(6.0))
                                .cursor_pointer()
                                .text_size(at(ROW_TEXT))
                                .line_height(at(22.0))
                                .text_color(hsla(p.muted))
                                .hover(move |skip| skip.bg(hsla(wash)).text_color(hsla(ink)))
                                .child("Skip")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let project = project.clone();
                                    this.with_app(cx, move |app, cx| {
                                        app.inbox_run_skip(&project, cx)
                                    });
                                })),
                        ),
                )
            })
            .into_any_element()
    }

    /// Before Start, a press anywhere on a project's head takes it in or out. `alone` where its rows
    /// are not listed under it.
    fn run_start_head(
        &self,
        run: &InboxRun,
        section: &InboxRunSection<'_>,
        alone: bool,
        p: &ModalPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(project) = section.project.filter(|_| run.projects().len() > 1) else {
            return self.run_head(run, section, p, cx);
        };
        let on = !run.is_off(&project.key);
        let key = project.key.clone();
        let wash = ui_hover_wash(p.foreground);
        let ring = p.focus_border;
        h_flex()
            .id(SharedString::from(format!("inbox-run-tick-{key}")))
            .role(gpui::Role::CheckBox)
            .aria_label(project.name.clone())
            .aria_toggled(if on {
                gpui::Toggled::True
            } else {
                gpui::Toggled::False
            })
            .tab_index(0)
            .focus_visible(move |head| head.shadow(ui_focus_ring_inset(ring)))
            .w_full()
            .h(at(HEAD))
            .px(at(8.0))
            .gap(at(8.0))
            .rounded(at(8.0))
            .cursor_pointer()
            .hover(move |head| head.bg(hsla(wash)))
            .when(!on, |head| head.opacity(0.5))
            .child(tick_box(on, p))
            .children(self.run_name(Some(project), false, p, cx))
            // Its rows say it, unless they are not shown.
            .when(alone || !on, |head| {
                head.children(self.run_counts(section, p))
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                let key = key.clone();
                this.run_step(cx, move |run| run.toggle_project(&key));
            }))
            .into_any_element()
    }

    /// The projects to tick when the page is too narrow for the list.
    pub(super) fn run_ticks(
        &self,
        run: &InboxRun,
        p: &ModalPalette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        run.sections()
            .iter()
            .filter(|section| section.project.is_some() && run.projects().len() > 1)
            .map(|section| self.run_start_head(run, section, true, p, cx))
            .collect()
    }

    /// A section with nothing left in it; `words` is `None` for a skipped project, which a press
    /// brings back.
    fn run_fold(
        &self,
        run: &InboxRun,
        section: &InboxRunSection<'_>,
        words: Option<String>,
        p: &ModalPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let name = section.project.map_or("urgent", |project| &project.key);
        let skipped = words.is_none();
        let back = skipped.then(|| section.project.map(|project| project.key.clone()));
        let later = section
            .entries
            .iter()
            .map(|entry| InboxStepId::One(entry.key.clone()))
            .find(|id| run.opens(id));
        let icon = if skipped {
            "titlebar/chevron-right.svg"
        } else if later.is_some() {
            "titlebar/clock.svg"
        } else {
            "titlebar/check.svg"
        };
        let presses = skipped || later.is_some();
        let wash = ui_hover_wash(p.foreground);
        let ring = p.focus_border;
        h_flex()
            .id(SharedString::from(format!("inbox-run-fold-{name}")))
            .w_full()
            .h(at(HEAD))
            .px(at(8.0))
            .gap(at(8.0))
            .rounded(at(8.0))
            .child(icon_at(icon, 14.0, p.muted))
            .children(self.run_name(section.project, true, p, cx))
            .child(div().flex_1())
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(at(ROW_TEXT))
                    .text_color(hsla(p.muted))
                    .child(words.unwrap_or_else(|| "Skipped".to_string())),
            )
            .when(presses, |line| {
                line.role(gpui::Role::Button)
                    .aria_label("Go back to it")
                    .tab_index(0)
                    .focus_visible(move |line| line.shadow(ui_focus_ring_inset(ring)))
                    .cursor_pointer()
                    .hover(move |line| line.bg(hsla(wash)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let (back, later) = (back.clone().flatten(), later.clone());
                        match (back, later) {
                            (Some(project), _) => {
                                this.run_step(cx, move |run| run.unskip(&project))
                            }
                            (None, Some(id)) => this.pick_run_step(id, cx),
                            _ => {}
                        }
                    }))
            })
            .into_any_element()
    }

    fn run_rows(
        &self,
        run: &InboxRun,
        section: &InboxRunSection<'_>,
        place: &Rows,
        p: &ModalPalette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let (finished, asked): (Vec<&InboxRunEntry>, Vec<&InboxRunEntry>) = section
            .entries
            .iter()
            .copied()
            .partition(|entry| entry.part == InboxPart::Finished && section.project.is_some());
        let mut rows: Vec<AnyElement> = asked
            .into_iter()
            .map(|entry| {
                let name = row_name(&entry.key);
                if let Some(space) = place.space(name.clone(), ROW_TITLE, Some(ROW)) {
                    return space;
                }
                place.row(name, ROW_TITLE, self.run_row(run, entry, p, cx))
            })
            .collect();
        match (finished.as_slice(), section.project) {
            ([only], _) => {
                let row = self.run_row(run, only, p, cx);
                // Folded in the other list, it comes out of the line it is folded into.
                let name = match only.project.as_str() {
                    project if !self.finished.contains(project) => finished_name(project),
                    _ => row_name(&only.key),
                };
                rows.push(place.row(name, ROW_TITLE, row));
            }
            ([_, ..], Some(project)) => {
                let row = self.run_finished_row(run, project, &finished, p, cx);
                rows.push(place.row(finished_name(&project.key), ROW_TITLE, row));
            }
            _ => {}
        }
        rows
    }

    fn run_line(
        &self,
        run: &InboxRun,
        id: InboxStepId,
        on: bool,
        dim: bool,
        label: String,
        p: &ModalPalette,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let name = match &id {
            InboxStepId::One(key) => format!("inbox-run-row-{key}"),
            InboxStepId::Finished(project) => format!("inbox-run-finished-{project}"),
        };
        let wash = ui_hover_wash(p.foreground);
        let ring = p.focus_border;
        let opens = run.opens(&id);
        let (reveal, scroll, scroll_to) = (
            self.run_view.reveal.clone(),
            self.run_view.list_scroll.clone(),
            self.run_view.scroll_to.clone(),
        );
        h_flex()
            .id(SharedString::from(name))
            .relative()
            .w_full()
            .h(at(ROW))
            .px(at(8.0))
            .gap(at(8.0))
            .rounded(at(8.0))
            .text_size(at(ROW_TEXT))
            .when(dim, |row| row.opacity(0.45))
            .when(on, |row| row.bg(hsla(rgba_of(p.foreground, 0.1))))
            .when(opens, |row| {
                row.role(gpui::Role::Button)
                    .aria_label(label)
                    .tab_index(0)
                    .focus_visible(move |row| row.shadow(ui_focus_ring_inset(ring)))
                    .cursor_pointer()
                    .when(!on, |row| row.hover(move |row| row.bg(hsla(wash))))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let id = id.clone();
                        this.pick_run_step(id, cx);
                    }))
            })
            .when(on, |row| {
                row.child(
                    div()
                        .absolute()
                        .size_full()
                        .on_prepaint(move |bounds, window, _| {
                            if !reveal.replace(false) {
                                return;
                            }
                            let view = scroll.bounds();
                            let over = view.top() + at(44.0) - bounds.top();
                            let under = bounds.bottom() + at(44.0) - view.bottom();
                            let mut offset = scroll.offset();
                            if over > px(0.0) {
                                offset.y = (offset.y + over).min(px(0.0));
                            } else if under > px(0.0) {
                                offset.y = (offset.y - under).max(-scroll.max_offset().y);
                            } else {
                                return;
                            }
                            scroll_to.set(Some(f32::from(offset.y)));
                            window.refresh();
                        }),
                )
            })
    }

    fn run_row(
        &self,
        run: &InboxRun,
        entry: &InboxRunEntry,
        p: &ModalPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = InboxStepId::One(entry.key.clone());
        let on = run.current() == Some(&id);
        let title = masked_string(text(&entry.row, "title"));
        let done = entry.mark.is_some() || entry.gone;
        let (icon, color) = match entry.mark {
            Some(InboxMark::Later) => ("titlebar/clock.svg", p.muted),
            _ if done => ("titlebar/check.svg", p.muted),
            _ => mark(&entry.row, p),
        };
        let review = &entry.row["review"];
        let quiet = done || (entry.part == InboxPart::Finished) || review["opened"] == true;
        let dim = !done && !run.in_scope(entry);
        let row = self
            .run_line(run, id, on, dim, title.clone(), p, cx)
            .child(icon_at(icon, 14.0, color))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(hsla(if quiet && !on { p.muted } else { p.foreground }))
                    .child(title),
            )
            .when(entry.fresh && !done, |row| row.child(new_tag(p)))
            .child(row_age(entry.row["at"].as_i64(), p));
        (self.run_view.steady).row(row_name(&entry.key), row.into_any_element())
    }

    fn run_finished_row(
        &self,
        run: &InboxRun,
        project: &InboxRunProject,
        entries: &[&InboxRunEntry],
        p: &ModalPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = InboxStepId::Finished(project.key.clone());
        let on = run.current() == Some(&id)
            || entries
                .iter()
                .any(|entry| run.current() == Some(&InboxStepId::One(entry.key.clone())));
        let done = entries.iter().all(|entry| entry.mark.is_some());
        let later = entries
            .iter()
            .any(|entry| entry.mark == Some(InboxMark::Later));
        let (icon, color) = match (done, later) {
            (true, true) => ("titlebar/clock.svg", p.muted),
            (true, false) => ("titlebar/check.svg", p.muted),
            _ => ("titlebar/circle-check.svg", p.success),
        };
        let dim = !done && entries.iter().all(|entry| !run.in_scope(entry));
        let label = format!("{} finished", entries.len());
        let row = self
            .run_line(run, id, on, dim, label.clone(), p, cx)
            .child(icon_at(icon, 14.0, color))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(hsla(if on { p.foreground } else { p.muted }))
                    .child(label),
            )
            .when(!on && entries.iter().any(|entry| entry.fresh), |row| {
                row.child(new_tag(p))
            });
        (self.run_view.steady).row(finished_name(&project.key), row.into_any_element())
    }
}

/// On what came in while Catch up was open and was not opened yet.
fn new_tag(p: &ModalPalette) -> gpui::Div {
    div()
        .flex_shrink_0()
        .px(at(7.0))
        .rounded_full()
        .bg(hsla(rgba_of(p.foreground, 0.14)))
        .text_size(at(11.0))
        .line_height(at(18.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(hsla(p.foreground))
        .child("New")
}

pub(super) fn row_age(since: Option<i64>, p: &ModalPalette) -> AnyElement {
    div()
        .flex_shrink_0()
        .min_w(at(28.0))
        .text_right()
        .text_size(at(ROW_TEXT))
        .text_color(hsla(p.muted))
        .child(age(since))
        .into_any_element()
}
