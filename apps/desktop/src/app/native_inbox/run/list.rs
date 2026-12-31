//! The Inbox beside an item: Urgent, every project, then Suggestions, with what is open now
//! highlighted, what is done checked, and a section that is done folded to one line.
//!
//! Its heads have the chevron of the sidebar's projects. The folds are the run's own
//! (gx-core `InboxRun::toggle_fold`): Catch up goes past a folded section, and starts with all of
//! them open.

use std::collections::HashSet;
use std::rc::Rc;

use ghostex_gx_chat_core::extras::inbox_hints;
use ghostex_gx_core::{
    InboxMark, InboxPart, InboxRun, InboxRunEntry, InboxRunGroup, InboxRunPhase, InboxRunPlaces,
    InboxRunProject, InboxRunSection, InboxSectionState, InboxStepId,
};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use gpui_component::tooltip::ManagedTooltipExt as _;
use gpui_component::{ElementExt as _, h_flex, v_flex};

use super::bar::{NOTICE_FOOT, NoticePlace};
use super::parts::{key_of, tick_box};
use super::{LIST_WIDTH, LIST_WIDTH_NARROW};
use crate::app::element::{RowHeights, RowKinds, count_badge, on_screen, rows_on_screen};
use crate::app::native_chat::zoom::chat_scale;
use crate::app::native_chat::{AGE_WIDTH, mark_text, rest_mark};
use crate::app::native_inbox::folds::fold_all_picture;
use crate::app::native_inbox::menus::done_menu;
use crate::app::native_inbox::motion::{
    Rows, Side, SplitFrame, finished_name, head_name, row_name,
};
use crate::app::native_inbox::page::InboxPage;
use crate::app::native_inbox::parts::{
    ROW_TEXT, age, at, icon_at, icon_button, icon_button_saying, section_chevron, suggestions_tile,
    urgent_tile,
};
use crate::app::native_inbox::rows::{mark, row_rating, row_repeats, suggestion_word, text};
use crate::app::native_sidebar::status::QUESTION_COLOR;
use crate::app::screenshot_mode::masked_string;
use crate::app::window::native_modal_kit::{
    ModalPalette, app_vertical_scrollbar, hsla, rgba_of, ui_focus_ring_inset, ui_hover_wash,
};
use crate::app::window::toast::list_behind_toast;
use crate::fold_motion::{FoldMotion, render_fold};

const HEAD: f32 = 32.0;
const ROW: f32 = 30.0;
/// Where a row's title and a head's name start, and the middle of their lines.
const ROW_TITLE: (f32, f32) = (30.0, ROW / 2.0);
const HEAD_NAME: (f32, f32) = (56.0, HEAD / 2.0);

/// Where the rows of a run are and what they are called, read once per change of the run and not on
/// every frame of a scroll.
pub(super) struct RunLines {
    run: Rc<InboxRun>,
    /// The projects whose finished work is unfolded in the other list.
    unfolded: HashSet<String>,
    places: InboxRunPlaces,
    sections: Vec<Rc<SectionLines>>,
}

struct SectionLines {
    /// Each row's place in the run (`InboxRun::entry_at`).
    entries: Vec<usize>,
    names: Rc<[SharedString]>,
    /// What each goes by in both lists.
    in_both: Rc<[SharedString]>,
    /// The one that is open.
    open: Option<usize>,
}

impl SectionLines {
    fn read(run: &InboxRun, entries: &[usize], unfolded: &HashSet<String>) -> Rc<Self> {
        let mut folded = false;
        let mut names = Vec::with_capacity(entries.len());
        let mut in_both = Vec::with_capacity(entries.len());
        let mut open = None;
        let current = run.current().map(|id| id.0.as_str());
        for (at, entry) in (entries.iter().filter_map(|at| run.entry_at(*at))).enumerate() {
            // Folded in the other list, the first one comes out of the line they are folded into.
            let unfolds =
                entry.part == InboxPart::Finished && !folded && !unfolded.contains(&entry.project);
            folded |= unfolds;
            let name = row_name(&entry.key);
            in_both.push(match unfolds {
                true => finished_name(&entry.project),
                false => name.clone(),
            });
            names.push(name);
            if current == Some(entry.key.as_str()) {
                open = Some(at);
            }
        }
        Rc::new(Self {
            entries: entries.to_vec(),
            names: names.into(),
            in_both: in_both.into(),
            open,
        })
    }
}

impl InboxPage {
    fn run_lines(&self, run: &Rc<InboxRun>) -> Rc<RunLines> {
        let mut kept = self.run_view.lines.borrow_mut();
        if let Some(lines) = &*kept
            && Rc::ptr_eq(&lines.run, run)
            && lines.unfolded == self.finished
        {
            return lines.clone();
        }
        let places = run.places();
        let sections = (places.entries())
            .map(|entries| SectionLines::read(run, entries, &self.finished))
            .collect();
        let lines = Rc::new(RunLines {
            run: run.clone(),
            unfolded: self.finished.clone(),
            places,
            sections,
        });
        kept.insert(lines).clone()
    }

    /// Sends every section's motion to where its fold is now, before the list is drawn.
    pub(super) fn step_run_folds(&mut self, run: &InboxRun, cx: &gpui::App) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let duration = app.read(cx).native_sidebar_fold_duration();
        for section in run.sections() {
            let key = section.group.key();
            let folded = run.is_folded(key);
            (self.run_view.folds.entry(key.to_string()))
                .or_insert_with(|| FoldMotion::settled(folded))
                .fold_to(folded, duration);
        }
    }

    /// The button over the list that folds all its sections or opens them again, as the list alone
    /// has it.
    pub(super) fn run_fold_all_button(
        &self,
        run: &InboxRun,
        p: &ModalPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (label, icon) = fold_all_picture(run.any_section_open());
        icon_button("inbox-run-fold-all", icon, label, p)
            .on_click(cx.listener(|this, _, _, cx| {
                this.run_step(cx, InboxRun::toggle_fold_all);
            }))
            .into_any_element()
    }

    pub(super) fn run_list_width(&self) -> f32 {
        if self.is_narrow() {
            LIST_WIDTH_NARROW
        } else {
            LIST_WIDTH
        }
    }

    pub(super) fn render_run_list(
        &self,
        run: &Rc<InboxRun>,
        split: &SplitFrame,
        p: &ModalPalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let width = self.run_list_width();
        let place = (self.split).rows(Side::Beside, split, &self.run_view.list_scroll);
        let lines = self.run_lines(run);
        let sections = run.sections_at(&lines.places);
        let count = sections.len();
        let mut column = v_flex()
            .w(at(width))
            .px(at(8.0))
            .pt(at(4.0))
            .pb(at(4.0) + self.run_notice_room(run));
        for (index, (section, rows)) in sections.iter().zip(&lines.sections).enumerate() {
            column = column.child(
                v_flex()
                    .w_full()
                    .py(at(5.0))
                    .when(index + 1 < count, |section| {
                        section.border_b_1().border_color(hsla(p.hairline))
                    })
                    .children(self.run_section(run, (section, rows), &place, p, cx)),
            );
        }
        let notice = self.run_notice(NoticePlace::List, run, p, window, cx);
        let foot = notice.is_some().then(|| NOTICE_FOOT * chat_scale());
        div()
            .relative()
            .flex_shrink_0()
            .h_full()
            // On its way the room it is in is as wide as the edge leaves it.
            .when(split.moving(), |list| list.w_full())
            .when(!split.moving(), |list| list.w(at(width)))
            .child(list_behind_toast(
                div()
                    .id("inbox-run-list")
                    .overflow_y_scroll()
                    .track_scroll(&self.run_view.list_scroll)
                    .child(self.run_view.steady.content(
                        &self.run_view.list_scroll,
                        !split.moving(),
                        place.content(column),
                    )),
                foot,
            ))
            .child(app_vertical_scrollbar(&self.run_view.list_scroll))
            .children(notice)
            .into_any_element()
    }

    /// A section's head and its rows; the head alone for a project that is done or left out.
    fn run_section(
        &self,
        run: &Rc<InboxRun>,
        (section, rows): (&InboxRunSection<'_>, &Rc<SectionLines>),
        place: &Rows,
        p: &ModalPalette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let starting = run.phase == InboxRunPhase::Start;
        let state = run.section_state(section);
        let name = section_name(section.group);
        let head = |line: AnyElement| place.row(name.clone(), HEAD_NAME, line);
        if starting {
            let off = (section.group.project()).is_some_and(|project| run.is_off(&project.key));
            let mut lines = vec![head(self.run_start_head(run, section, false, p, cx))];
            if !off {
                lines.extend(self.run_rows(run, rows, place, p, cx));
            }
            return lines;
        }
        match state {
            InboxSectionState::Open => {
                let key = section.group.key();
                let mut lines = vec![head(self.run_head(run, section, true, p, cx))];
                let motion = self.run_view.folds.get(key);
                if motion.map_or(!run.is_folded(key), FoldMotion::present) {
                    let rows = v_flex()
                        .w_full()
                        .children(self.run_rows(run, rows, place, p, cx));
                    let name = key.to_string();
                    lines.push(render_fold(
                        cx.entity(),
                        motion,
                        move |page: &mut Self| page.run_view.folds.get_mut(&name),
                        rows,
                    ));
                }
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
        group: InboxRunGroup<'_>,
        quiet: bool,
        p: &ModalPalette,
        cx: &gpui::App,
    ) -> Vec<AnyElement> {
        let project = group.project();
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
                .child(match group {
                    InboxRunGroup::Project(project) => masked_string(project.name.clone()),
                    InboxRunGroup::Urgent => "Urgent".to_string(),
                    InboxRunGroup::Suggestions => "Suggestions".to_string(),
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

    fn run_counts(
        &self,
        section: &InboxRunSection<'_>,
        folded: bool,
        p: &ModalPalette,
    ) -> Vec<AnyElement> {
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
            (
                count(&|part| folded && part == InboxPart::Suggestion),
                p.muted,
            ),
        ]
        .into_iter()
        .filter(|(count, _)| *count > 0)
        .map(|(count, color)| {
            count_badge(count.to_string(), hsla(color), chat_scale()).into_any_element()
        })
        .collect()
    }

    /// `folds` while the run is on: its press folds the section away or opens it again.
    fn run_head(
        &self,
        run: &InboxRun,
        section: &InboxRunSection<'_>,
        folds: bool,
        p: &ModalPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = section.group.key();
        let folded = folds && run.is_folded(key);
        // What is on screen is in here: its row is folded away, so the head stands in for it.
        let holds_open = folded
            && (run.step()).is_some_and(|step| {
                section
                    .entries
                    .iter()
                    .any(|entry| entry.key == step.entry.key)
            });
        let fold_key = key.to_string();
        let group = SharedString::from(format!("inbox-run-head-{key}"));
        // The one that is open has its Skip over the item.
        let here = run.can_skip().map(|project| project.key.clone());
        let skip = (section.group.project())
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
        let name = h_flex()
            .id(SharedString::from(format!("inbox-run-fold-{key}")))
            .flex_1()
            .min_w_0()
            .h_full()
            .pl(at(8.0))
            .gap(at(8.0))
            .children(folds.then(|| section_chevron(folded, chat_scale(), hsla(p.muted))))
            .children(match section.group {
                InboxRunGroup::Urgent => Some(urgent_tile().into_any_element()),
                InboxRunGroup::Suggestions => Some(suggestions_tile(p).into_any_element()),
                InboxRunGroup::Project(_) => None,
            })
            .children(self.run_name(section.group, false, p, cx))
            // An open one's rows are right there to see, as in the list alone.
            .when(folded, |name| {
                let fresh = (section.entries.iter())
                    .any(|entry| entry.fresh && entry.mark.is_none() && !entry.gone);
                name.children(self.run_counts(section, true, p))
                    .when(fresh, |name| name.child(new_tag(p)))
            })
            .when(folds, |name| {
                name.role(gpui::Role::Button)
                    .aria_label(match section.group {
                        InboxRunGroup::Project(project) => project.name.clone(),
                        InboxRunGroup::Urgent => "Urgent".to_string(),
                        InboxRunGroup::Suggestions => "Suggestions".to_string(),
                    })
                    .aria_expanded(!folded)
                    .tab_index(0)
                    .focus_visible(move |name| {
                        name.rounded(at(8.0)).shadow(ui_focus_ring_inset(ring))
                    })
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let key = fold_key.clone();
                        this.run_step(cx, move |run| run.toggle_fold(&key));
                    }))
            });
        h_flex()
            .group(group.clone())
            .w_full()
            .h(at(HEAD))
            .pr(at(4.0))
            .rounded(at(8.0))
            .when(holds_open, |head| head.bg(hsla(rgba_of(p.foreground, 0.1))))
            .when(folds && !holds_open, |head| {
                head.hover(move |head| head.bg(hsla(wash)))
            })
            .child(name)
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
        let Some(project) = (section.group.project()).filter(|_| run.projects().len() > 1) else {
            return self.run_head(run, section, false, p, cx);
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
            .children(self.run_name(section.group, false, p, cx))
            // Its rows say it, unless they are not shown.
            .when(alone || !on, |head| {
                head.children(self.run_counts(section, false, p))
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
            .filter(|section| section.group.project().is_some() && run.projects().len() > 1)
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
        let name = section.group.key();
        let skipped = words.is_none();
        let back = skipped.then(|| section.group.project().map(|project| project.key.clone()));
        let later = section
            .entries
            .iter()
            .map(|entry| InboxStepId(entry.key.clone()))
            .find(|id| run.opens(id));
        // As wide as the chevron, so every section's name starts on one line.
        let mark = |icon| div().px(at(1.0)).child(icon_at(icon, 14.0, p.muted));
        let icon = if skipped {
            section_chevron(true, chat_scale(), hsla(p.muted)).into_any_element()
        } else if later.is_some() {
            mark("titlebar/clock.svg").into_any_element()
        } else {
            mark("titlebar/check.svg").into_any_element()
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
            .child(icon)
            .children(self.run_name(section.group, true, p, cx))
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
                                this.run_step(cx, move |run| run.unskip(&project));
                                this.note_picked_step(cx);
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
        run: &Rc<InboxRun>,
        rows: &Rc<SectionLines>,
        place: &Rows,
        p: &ModalPalette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let (page, p) = (cx.weak_entity(), *p);
        let build = {
            let (run, rows) = (run.clone(), rows.clone());
            move |index: usize, cx: &mut gpui::App| {
                page.update(cx, |page, cx| {
                    let entry = run.entry_at(rows.entries[index])?;
                    Some(page.run_row(&run, entry, &p, cx))
                })
                .ok()
                .flatten()
                .unwrap_or_else(|| div().into_any_element())
            }
        };
        let (scroll, follows) = (&self.run_view.list_scroll, &self.run_view.follows_focus);
        let steady = &self.run_view.steady;
        if !place.moving() {
            let (steady, names) = (steady.clone(), rows.names.clone());
            let lines = rows_on_screen(
                RowKinds::alike(0, rows.entries.len()),
                &RowHeights::default(),
                chat_scale(),
                move |index, _, cx| build(index, cx),
            )
            .tall(at(ROW))
            // The one that is open scrolls itself into view.
            .always(rows.open)
            .follows_focus(scroll, follows)
            .placed(move |_, layout, height, step| {
                steady.lines(names.clone(), layout, height, step);
            });
            return vec![place.lines(rows.in_both.clone(), ROW_TITLE, lines.into_any_element())];
        }
        // On the way to or from the list alone each row goes to a place of its own.
        (0..rows.entries.len())
            .map(|index| {
                let build = build.clone();
                let line = on_screen(at(ROW), move |_, cx| build(index, cx))
                    .always(rows.open == Some(index))
                    .follows_focus(scroll, follows);
                let line = steady.row(rows.names[index].clone(), line.into_any_element());
                place.row(rows.in_both[index].clone(), ROW_TITLE, line)
            })
            .collect()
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
        let name = format!("inbox-run-row-{}", id.0);
        let wash = ui_hover_wash(p.foreground);
        let ring = p.focus_border;
        let opens = run.opens(&id) || run.is_done(&id);
        let (reveal, scroll, scroll_to) = (
            self.run_view.reveal.clone(),
            self.run_view.list_scroll.clone(),
            self.run_view.scroll_to.clone(),
        );
        let notice = self.run_notice_room(run);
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
                            let under = bounds.bottom() + at(44.0) + notice - view.bottom();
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
        let id = InboxStepId(entry.key.clone());
        let on = run.current() == Some(&id);
        let title = masked_string(text(&entry.row, "title"));
        let done = entry.mark.is_some() || entry.gone;
        let (icon, color) = match entry.mark {
            Some(InboxMark::Later) => ("titlebar/arrow-right.svg", p.muted),
            _ if done => ("titlebar/check.svg", p.muted),
            _ => mark(&entry.row, p),
        };
        let review = &entry.row["review"];
        let quiet = done || (entry.part == InboxPart::Finished) || review["opened"] == true;
        let dim = !done && !run.in_scope(entry);
        self.run_line(run, id, on, dim, title.clone(), p, cx)
            .child(icon_at(icon, 14.0, color))
            .children(suggestion_word(&entry.row, p))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(hsla(if quiet && !on { p.muted } else { p.foreground }))
                    .child(title),
            )
            .when(entry.fresh && !done, |row| row.child(new_tag(p)))
            .map(|row| match entry.mark {
                Some(_) => self.done_row(run, entry, row, p, cx),
                None => row
                    .children(
                        rest_mark(&entry.row)
                            .filter(|_| !done)
                            .map(|words| mark_text(words, at(ROW_TEXT), hsla(p.foreground))),
                    )
                    .children(
                        row_repeats("inbox-run-repeats", &entry.key, &entry.row, p)
                            .filter(|_| !done),
                    )
                    .children(
                        row_rating("inbox-run-rating", &entry.key, &entry.row, p).filter(|_| !done),
                    )
                    .child(row_age(entry.row["at"].as_i64(), p)),
            })
            .into_any_element()
    }
}

impl InboxPage {
    /// The end of a done row: its age, and Restore in its place while the pointer is on the row,
    /// which its right-click has too. One that can't be restored says why in its tip.
    fn done_row(
        &self,
        run: &InboxRun,
        entry: &InboxRunEntry,
        row: gpui::Stateful<gpui::Div>,
        p: &ModalPalette,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let key = entry.key.clone();
        let restores = self.run_restores(run, entry, cx);
        let hovered = self.run_view.hovered.as_ref() == Some(&key);
        let (label, _, tip) = Self::run_restore_words(entry);
        let menu = run.session(entry).map(|session| {
            let restore = restores.is_ok().then_some(key.as_str());
            done_menu(&session, &entry.row, restore, label)
        });
        let (over, menu_name) = (key.clone(), format!("inbox-run-done-menu-{key}"));
        row.when_some(menu, |row, menu| {
            row.on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                    let at = gpui::Bounds::new(event.position, gpui::size(px(1.0), px(1.0)));
                    this.show_menu(menu_name.clone(), menu.clone(), at, None, window, cx);
                }),
            )
        })
        // A tip listens for the pointer itself, so the row has one or the other.
        .map(|row| match restores.err() {
            Some(why) => row
                .managed_tooltip_at(gpui_component::Placement::Bottom, move |window, cx| {
                    crate::app::screenshot_mode::tooltip(why).build(window, cx)
                }),
            None => row.on_hover(cx.listener(move |this, on: &bool, _, cx| {
                let own = this.run_view.hovered.as_ref() == Some(&over);
                if *on != own {
                    this.run_view.hovered = on.then(|| over.clone());
                    cx.notify();
                }
            })),
        })
        // The age keeps its room under Restore, so the title does not move.
        .child({
            let restores = hovered && restores.is_ok();
            let button = restores.then(|| {
                // The key works on the row that is open.
                let keys = match run.looking() && run.current() == Some(&InboxStepId(key.clone())) {
                    true => key_of("catchUpRead"),
                    false => String::new(),
                };
                let button = icon_button_saying(
                    format!("inbox-run-restore-{key}"),
                    "titlebar/arrow-back-up.svg",
                    label,
                    (tip, keys),
                    gpui_component::Placement::Bottom,
                    p,
                )
                .size(at(24.0))
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.restore_run_item(key.clone(), cx);
                }));
                h_flex()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right(at(-4.0))
                    .child(button)
            });
            h_flex()
                .relative()
                .flex_shrink_0()
                .h(at(24.0))
                .child(
                    div()
                        .when(restores, |age| age.invisible())
                        .child(row_age(entry.row["at"].as_i64(), p)),
                )
                .children(button)
        })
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

/// The name a section's head goes by, as in the list alone.
fn section_name(group: InboxRunGroup<'_>) -> SharedString {
    match group {
        InboxRunGroup::Urgent => head_name(None),
        group => head_name(Some(group.key())),
    }
}

fn row_age(since: Option<i64>, p: &ModalPalette) -> AnyElement {
    div()
        .flex_shrink_0()
        .min_w(at(AGE_WIDTH))
        .text_right()
        .text_size(at(ROW_TEXT))
        .text_color(hsla(p.muted))
        .child(age(since))
        .into_any_element()
}
