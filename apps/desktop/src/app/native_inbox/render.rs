//! What the Inbox page draws: its title, the row above the list with the counts and what goes for
//! all of it, every project's rows, and the foot with what is snoozed or muted. An answer's Undo sits over the foot of the
//! page while it can still be taken back.

use std::rc::Rc;

use ghostex_gx_core::{InboxList, InboxProject, InboxRunKind, InboxRunPhase};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, Div, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use gpui_component::{ElementExt as _, h_flex, v_flex};
use serde_json::json;

use super::folds::{MUTED, SNOOZED, SUGGESTIONS, URGENT};
use super::menus::{
    MenuItems, PROJECTS_MENU, project_menu, section_of, suggestions_menu, urgent_menu,
};
use super::motion::{Rows, Side, SplitFrame, finished_name, head_name};
use super::page::{InboxPage, ListedProject, ListedRow, session_of};
use super::page_rows::{PageRows, ProjectRows, RowRun};
use super::parts::{
    LOOK_AT_FINISHED, ROW_TEXT, at, clear_button, finished_to_see, icon_at, icon_button,
    small_button, suggestions_tile, urgent_tile,
};
use super::projects_menu::{WAITS_UNTICKED, note_same_names, nothing_picked_words, projects_menu};
use super::rows::{ROW, text};
use crate::app::element::count_badge;
use crate::app::gx_store::{InboxSweep, SnoozeSection, can_sweep};
use crate::app::helpers::floating_glass_active;
use crate::app::helpers::workspace_column_background;
use crate::app::native_chat::card_deck::CardDeck as _;
use crate::app::native_chat::zoom::chat_scale;
use crate::app::native_sidebar::menus::{MenuOwner, press_position, record_menu_owner};
use crate::app::native_sidebar::status::QUESTION_COLOR;
use crate::app::screenshot_mode::masked_string;
use crate::app::window::native_modal_kit::{
    ModalPalette, app_vertical_scrollbar, hsla, ui_hover_wash,
};
use crate::app::window::toast::{StandingUndo, standing_toast, standing_toast_room};

/// The list stays readable on a wide window: titles and their buttons keep near each other.
const LIST_WIDTH: f32 = 960.0;
/// How high the row is above the list.
const LIST_BAR: f32 = 48.0;
/// How high a line is that folds rows away.
const FOLD_LINE: f32 = 34.0;
/// Where the name of a project's or a group's own line starts, and the middle of its line.
const HEAD_NAME: (f32, f32) = (54.0, ROW / 2.0);
/// CDXC:Inbox 2026-12-24 DECISION:
/// User, of the counts beside the phone's Inbox buttons: "i dont like how things are cut for 8 need you, 1 to re... remove that text please putword inbox there maybe better". The phone has its title there; here the counts go as soon as the page has no room for all of them.
const SUMMARY_FROM: f32 = 640.0;

impl InboxPage {
    pub(super) fn palette(&self, cx: &gpui::App) -> ModalPalette {
        match self.app.upgrade() {
            Some(app) => app.read(cx).gpui_native_panel_palette(),
            None => {
                ModalPalette::resolve(crate::app::helpers::chrome_uses_light_appearance(), None)
            }
        }
    }

    /// In Flow as tall as the bar of a chat, which no zoom changes, or more for its buttons.
    pub(super) fn top_height(&self) -> gpui::Pixels {
        self.top_frame()
            .map_or(at(48.0), |flow| px(flow.height).max(at(flow.height)))
    }

    fn render_top(
        &self,
        run: Option<InboxRunPhase>,
        // How far its buttons, which are others beside an item, have come.
        shown: f32,
        p: &ModalPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let rows = self.page_rows(cx);
        if run == Some(InboxRunPhase::Item)
            && let Some(run) = self.run(cx)
            && let Some(row) = self.render_run_top(&run, &rows.summary, shown, p, cx)
        {
            return row;
        }
        let going = run.is_some();
        h_flex()
            .id("inbox-top-bar")
            .flex_shrink_0()
            .w_full()
            .h(self.top_height())
            .pl(at(16.0) + px(self.in_flow.map_or(0.0, |flow| flow.past_lights)))
            .pr(at(16.0) + px(self.in_flow.map_or(0.0, |flow| flow.caption)))
            .gap(at(9.0))
            .border_b_1()
            .border_color(hsla(p.hairline))
            .when(self.in_flow.is_some(), |bar| {
                crate::app::render::window_drag_region::window_drag_region(bar)
            })
            .child(icon_at("titlebar/inbox.svg", 16.0, p.muted))
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(at(14.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hsla(p.foreground))
                    .child("Inbox"),
            )
            // Beside an item the counts stand here, since the row above the list is gone.
            .child(self.summary_line(&rows, going, p).opacity(shown))
            .children(
                (run.is_some())
                    .then(|| self.run(cx))
                    .flatten()
                    .and_then(|run| self.run_low_notice(&run, true, p, cx)),
            )
            .when(
                matches!(run, Some(InboxRunPhase::Start | InboxRunPhase::Item)),
                |bar| {
                    let clear = (self.run(cx)).and_then(|run| self.run_clear(&run, p, cx));
                    bar.children(clear)
                        .child(div().opacity(shown).child(self.run_stop(p, cx)))
                },
            )
            .into_any_element()
    }

    /// The counts of the whole list, as soon as the page has room for all of them.
    fn summary_line(&self, rows: &PageRows, shows: bool, p: &ModalPalette) -> Div {
        div()
            .flex_1()
            .min_w_0()
            .truncate()
            .text_size(at(13.0))
            .text_color(hsla(p.muted))
            .when(shows && self.page_width() >= SUMMARY_FROM, |line| {
                line.child(rows.summary.clone())
            })
    }

    /// The row above the list, as wide as the list: the counts and what goes for all of it.
    /// `there` is how much of it shows, 0 to 1: it makes room for an item as that opens.
    ///
    /// CDXC:Inbox 2026-12-28 DECISION:
    /// User, of the buttons in the top right corner of the app: "maybe we move them to be not on top right of the whole app?", and picked "A row above the list" on the page of places. The top bar keeps the title and the window's own buttons. The row stays in sight while the list scrolls under it. A narrow page has no room for the counts, so the Projects filter takes their place on the left.
    fn render_list_bar(
        &self,
        there: f32,
        p: &ModalPalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let rows = self.page_rows(cx);
        if there <= 0.0 || rows.list.projects.is_empty() {
            return None;
        }
        let wide = self.page_width() >= SUMMARY_FROM;
        let filter = self.projects_filter(&rows.list, p, cx);
        let (left, right) = if wide {
            (None, Some(filter))
        } else {
            (Some(filter), None)
        };
        let more = (!rows.all_menu.is_empty()).then(|| self.all_more_button(&rows, p, cx));
        let fold = self.fold_all_button(&rows, p, cx);
        let catch_up = (rows.to_catch_up > 0).then(|| {
            small_button(
                "inbox-catch-up-all",
                Some("titlebar/player-play.svg"),
                "Catch up",
                false,
                p,
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.with_app(cx, |app, cx| {
                    app.start_inbox_run(InboxRunKind::Main, None, cx)
                });
            }))
        });
        let bar = h_flex()
            .flex_shrink_0()
            .w_full()
            .max_w(at(LIST_WIDTH))
            .h(at(LIST_BAR))
            .mx_auto()
            .px(at(18.0))
            .gap(at(9.0))
            .children(left)
            .child(self.summary_line(&rows, wide, p))
            .children(more)
            .children(fold)
            .children(catch_up)
            .children(right);
        Some(
            div()
                .flex_shrink_0()
                .w_full()
                .h(at(LIST_BAR * there))
                .overflow_hidden()
                .opacity(there)
                .child(bar)
                .into_any_element(),
        )
    }

    /// The row's ⋯: what goes for every project shown.
    fn all_more_button(
        &self,
        rows: &PageRows,
        p: &ModalPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let items = rows.all_menu.clone();
        let owner = MenuOwner::default();
        let record = record_menu_owner(&owner);
        icon_button("inbox-all-more", "titlebar/dots.svg", "More", p)
            .on_prepaint(record)
            .on_click(
                cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                    let Some(bounds) = owner.get() else { return };
                    this.show_menu(
                        "inbox-all-more".to_string(),
                        items.clone(),
                        bounds,
                        press_position(event),
                        window,
                        cx,
                    );
                }),
            )
            .into_any_element()
    }

    fn projects_filter(
        &self,
        list: &InboxList,
        p: &ModalPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let items = projects_menu(list);
        let record = record_menu_owner(&self.projects_button);
        small_button(
            PROJECTS_MENU,
            Some("titlebar/filter.svg"),
            list.projects_label(),
            true,
            p,
        )
        .on_prepaint(record)
        .on_click(
            cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                let Some(bounds) = this.projects_button.get() else {
                    return;
                };
                let mut items = items.clone();
                if let Some(app) = this.app.upgrade() {
                    let app = app.read(cx);
                    note_same_names(&mut items, &app.gx_store.inbox.list(), app);
                }
                this.with_app(cx, |app, _| app.gx_store.inbox.projects_menu_opens());
                this.show_menu(
                    PROJECTS_MENU.to_string(),
                    items,
                    bounds,
                    press_position(event),
                    window,
                    cx,
                );
            }),
        )
        .into_any_element()
    }

    /// A project's own line; `pending` of its pings wait under it.
    fn project_head(
        &self,
        listed: &ListedProject,
        pending: usize,
        p: &ModalPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let project = listed.get();
        let key = project.key();
        let folded = self.is_folded(&key);
        let wash = ui_hover_wash(p.foreground);
        let group = SharedString::from(format!("inbox-project-{key}"));
        let fold_key = key.clone();
        let menu: MenuItems = Rc::new({
            let listed = listed.clone();
            move || project_menu(listed.list(), listed.get())
        });
        let menu_name = format!("inbox-more-{key}");
        let menu_by_pointer = (menu.clone(), menu_name.clone());
        h_flex()
            .id(group.clone())
            .group(group.clone())
            .w_full()
            .h(at(ROW))
            .pr(at(8.0))
            .rounded(at(8.0))
            .hover(move |head| head.bg(hsla(wash)))
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                    let at = gpui::Bounds::new(event.position, gpui::size(px(1.0), px(1.0)));
                    let (items, name) = menu_by_pointer.clone();
                    this.show_menu(name, items(), at, None, window, cx);
                }),
            )
            .child(
                h_flex()
                    .id(SharedString::from(format!("inbox-fold-{key}")))
                    .role(gpui::Role::Button)
                    .aria_label(project.name.clone())
                    .aria_expanded(!folded)
                    .tab_index(0)
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .pl(at(6.0))
                    .gap(at(9.0))
                    .cursor_pointer()
                    .child(head_chevron(folded, p))
                    .child(self.project_tile(project, p, cx))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(at(ROW_TEXT))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(hsla(p.foreground))
                            .child(masked_string(project.name.clone())),
                    )
                    .when_some(project.computer.clone(), |line, computer| {
                        line.child(
                            h_flex()
                                .flex_shrink_0()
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
                                    .element(
                                        13.0 * chat_scale(),
                                        chat_scale(),
                                        hsla(p.muted),
                                    ),
                                )
                                .child(masked_string(computer)),
                        )
                    })
                    // CDXC:Inbox 2026-12-24 DECISION:
                    // User: "remove numbers on the top bar of each project pls except if that project header collapsed". An open project's rows are right there to see, in the list, beside Catch up and on the phone.
                    .when(folded && pending > 0, |line| {
                        line.child(count_badge(
                            pending.to_string(),
                            gpui::rgb(QUESTION_COLOR).into(),
                            chat_scale(),
                        ))
                    })
                    .when(folded && !project.review.is_empty(), |line| {
                        line.child(count_badge(
                            project.review.len().to_string(),
                            crate::app::native_chat::review_blue(p.light).into(),
                            chat_scale(),
                        ))
                    })
                    .when(folded && !project.finished.is_empty(), |line| {
                        line.child(count_badge(
                            project.finished.len().to_string(),
                            hsla(p.success),
                            chat_scale(),
                        ))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_fold(&fold_key, cx);
                    })),
            )
            .children(self.snooze_all_button(
                format!("inbox-snooze-{key}").into(),
                &section_of(project),
                group.clone(),
                p,
                cx,
            ))
            .child(self.more_button(menu_name.into(), Some(group), menu, p, cx))
            .into_any_element()
    }

    fn render_project(
        &self,
        project: &Rc<ProjectRows>,
        line_under: bool,
        place: &Rows,
        p: &ModalPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let unfolded = self.finished.contains(&project.key);
        let head = (head_name(Some(&project.key)), HEAD_NAME, ROW);
        let (head_of, look) = (project.clone(), *p);
        let mut column = v_flex()
            .w_full()
            .py(at(8.0))
            .when(line_under, |column| {
                column.border_b_1().border_color(hsla(p.hairline))
            })
            .child(self.line(head, false, place, cx, move |page, cx| {
                page.project_head(&head_of.listed, head_of.pending, &look, cx)
            }));
        if !self.shows_section(&project.key) {
            return column.into_any_element();
        }
        let mut body =
            v_flex()
                .w_full()
                .children(self.render_rows(&project.open, false, place, p, cx));
        if !project.finished.is_empty() {
            let name = finished_name(&project.key);
            let name = (name, (55.0, FOLD_LINE / 2.0), FOLD_LINE);
            let (listed, look) = (project.listed.clone(), *p);
            body = body.child(self.line(name, false, place, cx, move |page, cx| {
                page.finished_line(&listed, unfolded, &look, cx)
            }));
            if unfolded {
                body = body.children(self.render_rows(&project.finished, false, place, p, cx));
            }
        }
        column = column.child(self.section_body(&project.key, body.into_any_element(), cx));
        column.into_any_element()
    }

    /// The line a project's finished work is folded into.
    fn finished_line(
        &self,
        listed: &ListedProject,
        unfolded: bool,
        p: &ModalPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let project = listed.get();
        let key = project.key();
        let (within, finished_key) = (key.clone(), key.clone());
        let clear = (project.machine.clone(), project.project_id.clone());
        let line = SharedString::from(format!("inbox-finished-group-{key}"));
        fold_line(
            SharedString::from(format!("inbox-finished-{key}")),
            p,
            30.0,
            "titlebar/circle-check.svg",
            p.success,
            format!("{} finished", project.finished.len()),
            None,
            unfolded,
        )
        .group(line.clone())
        .child(div().flex_1())
        .child(
            icon_button(
                SharedString::from(format!("inbox-finished-catch-up-{key}")),
                "titlebar/player-play.svg",
                "Go through what finished",
                p,
            )
            .map(|play| self.header_button(play, "", Some(line.clone()), p, cx))
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                let within = Some(within.clone());
                this.with_app(cx, move |app, cx| {
                    app.start_inbox_run(InboxRunKind::Finished, within, cx)
                });
            })),
        )
        .when(can_sweep(project, InboxSweep::ClearFinished), |head| {
            let id = SharedString::from(format!("inbox-finished-clear-{key}"));
            let clear_all = clear_button(id, p);
            let clear_all = self.header_button(clear_all, "", Some(line), p, cx);
            head.child(clear_all.on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                let project = Some(clear.clone());
                this.with_app(cx, move |app, cx| {
                    app.gx_store_sweep_inbox(InboxSweep::ClearFinished, project, &[], cx)
                });
            })))
        })
        .on_click(cx.listener(move |this, _, _, cx| {
            if !this.finished.remove(&finished_key) {
                this.finished.insert(finished_key.clone());
            }
            cx.notify();
        }))
        .into_any_element()
    }

    /// A group of every project's rows: Urgent, what an agent has stopped for, or Suggestions.
    fn render_group(
        &self,
        list: &Rc<InboxList>,
        group: Group,
        rows: &Rc<RowRun>,
        line_under: bool,
        place: &Rows,
        p: &ModalPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (of, count, look) = (list.clone(), rows.len(), *p);
        let mut column = v_flex()
            .w_full()
            .py(at(8.0))
            .when(line_under, |column| {
                column.border_b_1().border_color(hsla(p.hairline))
            })
            .child(self.line(
                (group.head(), HEAD_NAME, ROW),
                false,
                place,
                cx,
                move |page, cx| page.group_head(&of, group, count, &look, cx),
            ));
        if self.shows_section(group.key())
            && let Some(body) = self.render_rows(rows, true, place, p, cx)
        {
            column = column.child(self.section_body(group.key(), body, cx));
        }
        column.into_any_element()
    }

    fn group_head(
        &self,
        list: &InboxList,
        group: Group,
        count: usize,
        p: &ModalPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = group.key();
        let folded = self.is_folded(key);
        let wash = ui_hover_wash(p.foreground);
        let menu = match group {
            Group::Urgent => urgent_menu(list),
            Group::Suggestions => {
                let shown: Vec<_> = list.shown().collect();
                suggestions_menu(shown.iter().copied())
            }
        };
        let hovered = SharedString::from(format!("inbox-group-hover-{key}"));
        let snooze = matches!(group, Group::Urgent)
            .then(|| {
                let id = "inbox-urgent-snooze".into();
                self.snooze_all_button(id, &SnoozeSection::Urgent, hovered.clone(), p, cx)
            })
            .flatten();
        let color = match group {
            Group::Urgent => gpui::rgb(QUESTION_COLOR),
            Group::Suggestions => p.muted,
        };
        h_flex()
            .id(SharedString::from(format!("inbox-group-{key}")))
            .group(hovered.clone())
            .w_full()
            .h(at(36.0))
            .pr(at(8.0))
            .rounded(at(8.0))
            .hover(move |head| head.bg(hsla(wash)))
            .child(
                h_flex()
                    .id(SharedString::from(format!("inbox-fold-{key}")))
                    .role(gpui::Role::Button)
                    .aria_label(group.name())
                    .aria_expanded(!folded)
                    .tab_index(0)
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .pl(at(6.0))
                    .gap(at(9.0))
                    .cursor_pointer()
                    .child(head_chevron(folded, p))
                    .child(match group {
                        Group::Urgent => urgent_tile().into_any_element(),
                        Group::Suggestions => suggestions_tile(p).into_any_element(),
                    })
                    .child(
                        div()
                            .text_size(at(ROW_TEXT))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(hsla(p.foreground))
                            .child(group.name()),
                    )
                    .when(folded, |head| {
                        head.child(count_badge(count.to_string(), hsla(color), chat_scale()))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_fold(key, cx);
                    })),
            )
            .children(snooze)
            .when(!menu.is_empty(), |head| {
                let id = format!("inbox-{key}-more").into();
                let menu = Rc::new(move || menu.clone());
                head.child(self.more_button(id, Some(hovered), menu, p, cx))
            })
            .into_any_element()
    }

    fn render_snoozed(
        &self,
        listed: &ListedRow,
        p: &ModalPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (project, row) = (listed.project.get(), listed.get());
        let session = session_of(project, row);
        let item = row.clone();
        let key = format!("snoozed:{}", super::page::row_key(project, row));
        let at_rest = self.at_rest(&key, cx);
        self.rests(foot_row(&key), &key, cx)
            .child(icon_at("titlebar/clock.svg", 15.0, p.muted))
            .child(foot_title(masked_string(text(row, "title")), p))
            .when(!at_rest, |line| {
                line.child(foot_note(masked_string(project.name.clone()), p))
            })
            .child(foot_note(text(row, "back").to_string(), p))
            .when(!at_rest && row["unsnooze"].is_object(), |line| {
                line.child(
                    small_button(
                        SharedString::from(format!(
                            "inbox-unsnooze-{}",
                            super::page::row_key(project, row)
                        )),
                        None,
                        "Bring back",
                        false,
                        p,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.answer(session.clone(), &item, item["unsnooze"].clone(), None, cx)
                    })),
                )
            })
            .into_any_element()
    }

    fn render_muted(
        &self,
        project: &InboxProject,
        p: &ModalPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let parts: Vec<String> = [
            (
                project.pending_pings(),
                if project.pending_pings() == 1 {
                    "ping"
                } else {
                    "pings"
                },
            ),
            (project.review.len(), "to review"),
            (project.finished.len(), "finished"),
        ]
        .into_iter()
        .filter(|(count, _)| *count > 0)
        .map(|(count, words)| format!("{count} {words}"))
        .collect();
        let waits = match parts.split_last() {
            None => String::new(),
            Some((only, [])) => format!("{only}, not counted"),
            Some((last, rest)) => format!("{} and {last}, not counted", rest.join(", ")),
        };
        let (machine, project_id) = (project.machine.clone(), project.project_id.clone());
        let key = format!("muted:{}", project.key());
        let at_rest = self.at_rest(&key, cx);
        self.rests(foot_row(&key), &key, cx)
            .child(self.project_tile(project, p, cx))
            .child(foot_title(masked_string(project.name.clone()), p))
            .when_some(project.computer.clone(), |line, computer| {
                line.child(foot_note(masked_string(computer), p))
            })
            .child(foot_note(waits, p))
            .children((!at_rest).then(|| {
                small_button(
                    SharedString::from(format!("inbox-unmute-{}", project.key())),
                    None,
                    "Unmute",
                    false,
                    p,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    let muted = ghostex_gx_core::ProjectKey {
                        machine: machine.clone(),
                        project_id: project_id.clone(),
                    };
                    this.with_app(cx, move |app, cx| {
                        app.gx_store_mute_project(muted, false, cx)
                    });
                }))
            }))
            .into_any_element()
    }

    fn render_muted_space(
        &self,
        list: &InboxList,
        space: &ghostex_gx_core::MutedSpace,
        p: &ModalPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let space_id = space.space_id.clone();
        let machine_id = space.machine.remote_id().map(str::to_string);
        let members = space.projects.len();
        let waits = space.pending_pings(list);
        let projects = format!("{members} project{}", if members == 1 { "" } else { "s" });
        let note = match waits {
            0 => projects,
            1 => format!("{projects}, 1 ping, not counted"),
            waits => format!("{projects}, {waits} pings, not counted"),
        };
        let key = format!("muted-space:{space_id}");
        let at_rest = self.at_rest(&key, cx);
        self.rests(foot_row(&key), &key, cx)
            .child(icon_at("titlebar/stack.svg", 15.0, p.muted))
            .child(foot_title(masked_string(space.name.clone()), p))
            .child(foot_note(note, p))
            .children((!at_rest).then(|| {
                small_button(
                    SharedString::from(format!("inbox-unmute-space-{space_id}")),
                    None,
                    "Unmute",
                    false,
                    p,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    let command = json!({
                        "type": "setSpaceMuted",
                        "machineId": machine_id,
                        "spaceId": space_id,
                        "muted": false,
                    });
                    this.with_app(cx, move |app, cx| {
                        app.gx_store_run_mute(&command, cx);
                    });
                }))
            }))
            .into_any_element()
    }

    fn render_foot(&self, p: &ModalPalette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let rows = self.page_rows(cx);
        let (list, snoozed) = (&rows.list, &rows.snoozed);
        let muted: Vec<_> = list.muted().collect();
        let spaces = &list.muted_spaces;
        if snoozed.is_empty() && muted.is_empty() && spaces.is_empty() {
            return None;
        }
        let mut column = v_flex().w_full().py(at(8.0));
        if !snoozed.is_empty() {
            column = column.child(
                fold_line(
                    "inbox-snoozed",
                    p,
                    6.0,
                    "titlebar/clock.svg",
                    p.muted,
                    "Snoozed".to_string(),
                    Some(snoozed.len()),
                    !self.is_folded(SNOOZED),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.toggle_fold(SNOOZED, cx);
                })),
            );
            if self.shows_section(SNOOZED) {
                let body = self.rows_as_lines(snoozed, p, cx, |page, row, _, p, cx| {
                    page.render_snoozed(row, p, cx)
                });
                column = column.child(self.section_body(SNOOZED, body, cx));
            }
        }
        if !muted.is_empty() || !spaces.is_empty() {
            column = column.child(
                fold_line(
                    "inbox-muted",
                    p,
                    6.0,
                    "titlebar/bell-off.svg",
                    p.muted,
                    "Muted".to_string(),
                    Some(muted.len() + spaces.len()),
                    !self.is_folded(MUTED),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.toggle_fold(MUTED, cx);
                })),
            );
            if self.shows_section(MUTED) {
                let mut body = v_flex().w_full();
                for space in spaces {
                    body = body.child(self.render_muted_space(list, space, p, cx));
                }
                for project in muted {
                    body = body.child(self.render_muted(project, p, cx));
                }
                column = column.child(self.section_body(MUTED, body.into_any_element(), cx));
            }
        }
        Some(column.into_any_element())
    }

    /// The newest thing done from the list, with Undo while it can still be taken back.
    fn render_done(
        &self,
        p: &ModalPalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let app = self.app.upgrade()?;
        let (what, title, can, clock) = {
            let app = app.read(cx);
            let (held, can) = app.gx_store.inbox.held()?;
            let (what, title) = held.words.split_once('\n').unwrap_or((&held.words, ""));
            let clock = app.gx_store.inbox.undo_clock(held.id());
            (what.to_string(), title.to_string(), can, clock)
        };
        let undo = can.then(|| {
            let press = cx.listener(|this, _: &(), _, cx| {
                this.with_app(cx, |app, cx| app.gx_store_undo_inbox_answer(cx))
            });
            StandingUndo {
                key: None,
                clock,
                press: Box::new(move |window, cx| press(&(), window, cx)),
            }
        });
        let frosted = floating_glass_active(window);
        let toast = standing_toast("inbox-undo", &what, &title, undo, frosted);
        Some(
            standing_toast_room(16.0, Some(toast))
                .mb(px(12.0))
                .border_t_1()
                .border_color(hsla(p.hairline))
                .into_any_element(),
        )
    }
}

/// A group whose rows are every project's.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Group {
    Urgent,
    Suggestions,
}

impl Group {
    /// What `folded` calls it; a project's own key names its computer too.
    fn key(self) -> &'static str {
        match self {
            Self::Urgent => URGENT,
            Self::Suggestions => SUGGESTIONS,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Urgent => "Urgent",
            Self::Suggestions => "Suggestions",
        }
    }

    fn head(self) -> SharedString {
        head_name(match self {
            Self::Urgent => None,
            Self::Suggestions => Some(self.key()),
        })
    }
}

fn head_chevron(folded: bool, p: &ModalPalette) -> impl IntoElement {
    let icon = if folded {
        "titlebar/chevron-right.svg"
    } else {
        "titlebar/chevron-down.svg"
    };
    icon_at(icon, 14.0, p.muted)
}

/// A line that folds rows away or shows them; the caller adds its click.
#[allow(clippy::too_many_arguments)]
fn fold_line(
    id: impl Into<gpui::ElementId>,
    p: &ModalPalette,
    inset: f32,
    icon: &'static str,
    color: gpui::Rgba,
    label: String,
    count: Option<usize>,
    open: bool,
) -> gpui::Stateful<gpui::Div> {
    let wash = ui_hover_wash(p.foreground);
    h_flex()
        .id(id)
        .role(gpui::Role::Button)
        .aria_label(label.clone())
        .aria_expanded(open)
        .tab_index(0)
        .w_full()
        .h(at(FOLD_LINE))
        .pl(at(inset))
        .pr(at(8.0))
        .gap(at(10.0))
        .rounded(at(8.0))
        .cursor_pointer()
        .hover(move |line| line.bg(hsla(wash)))
        .text_size(at(ROW_TEXT))
        .text_color(hsla(p.muted))
        .child(icon_at(icon, 15.0, color))
        .child(label)
        .when_some(count, |line, count| {
            line.child(count_badge(count.to_string(), hsla(p.muted), chat_scale()))
        })
        .child(icon_at(
            if open {
                "titlebar/chevron-up.svg"
            } else {
                "titlebar/chevron-down.svg"
            },
            13.0,
            p.muted,
        ))
}

/// A line under the list, named by the key its button shows by (`InboxPage::rests`).
fn foot_row(key: &str) -> gpui::Stateful<gpui::Div> {
    h_flex()
        .id(SharedString::from(format!("inbox-foot-{key}")))
        .w_full()
        .h(at(ROW))
        .pl(at(30.0))
        .pr(at(8.0))
        .gap(at(10.0))
}

fn foot_title(title: String, p: &ModalPalette) -> gpui::Div {
    div()
        .flex_1()
        .min_w_0()
        .truncate()
        .text_size(at(ROW_TEXT))
        .text_color(hsla(p.muted))
        .child(title)
}

fn foot_note(words: String, p: &ModalPalette) -> gpui::Div {
    div()
        .flex_shrink_0()
        .text_size(at(ROW_TEXT))
        .text_color(hsla(p.muted))
        .child(words)
}

fn render_empty(list: &InboxList, p: &ModalPalette) -> AnyElement {
    let (title, words) = match nothing_picked_words(list) {
        Some((title, words)) => (title, Some(words)),
        None if list.loaded => (
            "All caught up",
            Some(if list.waits_unticked() {
                ghostex_i18n::tr(WAITS_UNTICKED)
            } else {
                "Nothing waits in the projects shown here."
            }),
        ),
        None => ("Looking through your projects\u{2026}", None),
    };
    v_flex()
        .w_full()
        .py(at(72.0))
        .gap(at(6.0))
        .items_center()
        .child(icon_at("titlebar/inbox.svg", 28.0, p.muted))
        .child(
            div()
                .pt(at(6.0))
                .text_size(at(15.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(hsla(p.foreground))
                .child(title),
        )
        .when_some(words, |column, words| {
            column.child(
                div()
                    .text_size(at(13.0))
                    .text_color(hsla(p.muted))
                    .child(words),
            )
        })
        .into_any_element()
}

impl InboxPage {
    fn render_only_finished(
        &self,
        count: usize,
        p: &ModalPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        h_flex()
            .w_full()
            .py(at(10.0))
            .px(at(6.0))
            .gap(at(9.0))
            .border_b_1()
            .border_color(hsla(p.hairline))
            .text_size(at(ROW_TEXT))
            .child(
                div()
                    .text_color(hsla(p.foreground))
                    .font_weight(FontWeight::MEDIUM)
                    .child("All caught up"),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(hsla(p.muted))
                    .child(finished_to_see(count)),
            )
            .child(
                small_button(
                    "inbox-only-finished",
                    Some("titlebar/player-play.svg"),
                    LOOK_AT_FINISHED,
                    false,
                    p,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.with_app(cx, |app, cx| {
                        app.start_inbox_run(InboxRunKind::Finished, None, cx)
                    });
                })),
            )
            .into_any_element()
    }

    /// The list that has the page to itself, laid out for the whole page also while less of it
    /// shows.
    fn render_alone(
        &mut self,
        split: &SplitFrame,
        p: &ModalPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let rows = self.page_rows(cx);
        let list = rows.list.clone();
        if !split.moving() {
            self.note_rows(&rows);
        }
        self.step_folds(&rows, cx);
        let place = self.split.rows(Side::Alone, split, &self.scroll);
        let mut column = v_flex()
            .w_full()
            .max_w(at(LIST_WIDTH))
            .mx_auto()
            .px(at(12.0))
            .py(at(4.0));
        if let Some(line) = list.offline_line() {
            column = column.child(
                h_flex()
                    .w_full()
                    .py(at(10.0))
                    .px(at(6.0))
                    .gap(at(9.0))
                    .border_b_1()
                    .border_color(hsla(p.hairline))
                    .text_size(at(13.0))
                    .text_color(hsla(p.muted))
                    .child(icon_at("titlebar/device-desktop.svg", 15.0, p.muted))
                    .child(div().min_w_0().child(masked_string(line))),
            );
        }
        // With nothing else left, the one that goes through what finished is offered on top.
        if rows.to_catch_up == 0 && rows.finished > 0 {
            column = column.child(self.render_only_finished(rows.finished, p, cx));
        }
        let foot = (self.render_foot(p, cx)).map(|foot| place.row("foot", (0.0, 0.0), foot));
        let (urgent, shown, suggestions) = (&rows.urgent, &rows.projects, &rows.suggestions);
        let empty = list.shown().next().is_none();
        let under = !suggestions.is_empty() || foot.is_some();
        if !urgent.is_empty() {
            let line_under = !shown.is_empty() || under;
            let group = Group::Urgent;
            let rows = self.render_group(&list, group, urgent, line_under, &place, p, cx);
            column = column.child(rows);
        }
        for (at, project) in shown.iter().enumerate() {
            let line_under = at + 1 < shown.len() || under;
            column = column.child(self.render_project(project, line_under, &place, p, cx));
        }
        if !suggestions.is_empty() {
            let (group, line_under) = (Group::Suggestions, foot.is_some());
            let rows = self.render_group(&list, group, suggestions, line_under, &place, p, cx);
            column = column.child(rows);
        }
        // The offline line already says why nothing shows.
        if empty && list.offline.is_empty() {
            column = column.child(render_empty(&list, p));
        }
        let column = div()
            .when(split.moving(), |page| page.w(at(self.page_width())))
            .when(!split.moving(), |page| page.w_full())
            .child(column.children(foot));
        div()
            .relative()
            .size_full()
            .child(
                div()
                    .id("inbox-scroll")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .child(place.content(column)),
            )
            .child(app_vertical_scrollbar(&self.scroll))
            .into_any_element()
    }
}

impl Render for InboxPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette(cx);
        let bounds = record_menu_owner(&self.page_bounds);
        let page = v_flex()
            .id("inbox-page")
            .relative()
            .size_full()
            .when(self.in_flow.is_none(), |page| {
                page.bg(workspace_column_background())
            })
            .font_family(crate::ui_fonts::UI_FONT)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_prepaint(bounds);
        // The app's own Find is bound everywhere and comes before any key listener, so an open Live page
        // answers it here, below the root (as Files does, native_docs/render.rs).
        #[cfg(not(ghostex_web))]
        let page = page.on_action(cx.listener(
            |inbox, _: &crate::app::actions::FindInFocusedTerminal, _, cx| {
                if !inbox.find_in_live_page(cx) {
                    cx.propagate();
                }
            },
        ));
        let run = self.run(cx);
        let floating = run.clone().filter(|_| self.run_floats(cx));
        let run = run.filter(|_| floating.is_none());
        let full = run.as_ref().is_some_and(|run| self.is_full_page(run));
        if self.look().is_bare() != full {
            self.look_mut().stand_bare(full);
            self.full_page_changed(cx);
        }
        let split = self.step_split(run.as_ref(), cx);
        self.sync_catch_up_look(window, cx);
        self.note_focused_row(window, cx);
        let card = floating
            .as_ref()
            .map(|run| self.render_floating_notice(run, &p, window, cx));
        if run.is_none() && floating.is_none() {
            self.note_no_run(!split.moving(), window, cx);
        }
        #[cfg(not(ghostex_web))]
        let page = {
            self.keep_pages_ahead(window, cx);
            page.children(self.pages_being_opened())
        };
        let alone = (run.is_none() || split.moving()).then(|| self.render_alone(&split, &p, cx));
        let top = self.render_top(run.as_ref().map(|run| run.phase), split.comes, &p, cx);
        let there = match (split.moving(), run.is_some()) {
            (true, _) => 1.0 - split.pane.opened,
            (false, going) => f32::from(u8::from(!going)),
        };
        let bar = self.render_list_bar(there, &p, cx);
        let undo = run
            .is_none()
            .then(|| self.render_done(&p, window, cx))
            .flatten();
        let Some(shown) = run.clone().or_else(|| self.split.leaving().cloned()) else {
            return page
                .child(top)
                .children(bar)
                .child(div().flex_1().min_h_0().w_full().children(alone))
                .children(undo)
                .when(card.is_some(), |page| {
                    page.capture_any_mouse_up(cx.listener(Self::keep_run_keys))
                })
                .children(card);
        };
        let body = self.render_run(&shown, run.is_none(), &split, alone, &p, window, cx);
        if full {
            let page = page
                .child(self.run_backdrop(1.0, &p))
                .capture_any_mouse_up(cx.listener(Self::keep_run_keys));
            return self.render_full_page(page, top, body, &p, cx);
        }
        let shown = match split.moving() {
            true => split.pane.opened,
            false => 1.0,
        };
        page.child(self.run_backdrop(shown, &p))
            .when(run.is_some(), |page| {
                page.capture_any_mouse_up(cx.listener(Self::keep_run_keys))
            })
            .child(top)
            .children(bar)
            .child(body)
            .children(undo)
            .children(card)
    }
}
