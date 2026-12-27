//! What the Inbox page draws: its title with the counts and the Projects menu, every project's
//! rows, and the foot with what is queued, snoozed or muted. An answer's Undo sits over the foot of the
//! page while it can still be taken back.

use ghostex_gx_core::{InboxProject, InboxRunKind, InboxRunPhase};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use gpui_component::{ElementExt as _, h_flex, v_flex};
use serde_json::{Value, json};

use super::menus::{
    PROJECTS_MENU, all_menu, project_menu, projects_menu, section_of, suggestions_menu, urgent_menu,
};
use super::motion::{Rows, Side, SplitFrame, finished_name, head_name};
use super::page::{InboxPage, session_of};
use super::parts::{
    LOOK_AT_FINISHED, ROW_TEXT, at, clear_button, finished_to_see, icon_at, icon_button,
    small_button, suggestions_tile, urgent_tile,
};
use super::rows::{ages_width, text};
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
        self.in_flow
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
        let list = self.list(cx);
        let going = run.is_some();
        let owner = self.projects_button.clone();
        h_flex()
            .flex_shrink_0()
            .w_full()
            .h(self.top_height())
            .pl(at(16.0) + px(self.in_flow.map_or(0.0, |flow| flow.past_lights)))
            .pr(at(16.0))
            .gap(at(9.0))
            .border_b_1()
            .border_color(hsla(p.hairline))
            .child(icon_at("titlebar/inbox.svg", 16.0, p.muted))
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(at(14.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hsla(p.foreground))
                    .child("Inbox"),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(at(13.0))
                    .text_color(hsla(p.muted))
                    .when(self.page_width() >= SUMMARY_FROM, |line| {
                        line.child(list.summary())
                    }),
            )
            .children(
                (run.is_some())
                    .then(|| self.run(cx))
                    .flatten()
                    .and_then(|run| self.run_low_notice(&run, p, cx)),
            )
            .when(
                matches!(run, Some(InboxRunPhase::Start | InboxRunPhase::Item)),
                |bar| {
                    let clear = (self.run(cx)).and_then(|run| self.run_clear(&run, p, cx));
                    bar.children(clear)
                        .child(div().opacity(shown).child(self.run_stop(p, cx)))
                },
            )
            .children(
                Some(all_menu(&list))
                    .filter(|items| !going && !items.is_empty())
                    .map(|items| {
                        let owner = MenuOwner::default();
                        let record = record_menu_owner(&owner);
                        icon_button("inbox-all-more", "titlebar/dots.svg", "More", p)
                            .opacity(shown)
                            .on_prepaint(record)
                            .on_click(cx.listener(
                                move |this, event: &gpui::ClickEvent, window, cx| {
                                    let Some(bounds) = owner.get() else { return };
                                    this.show_menu(
                                        "inbox-all-more".to_string(),
                                        items.clone(),
                                        bounds,
                                        press_position(event),
                                        window,
                                        cx,
                                    );
                                },
                            ))
                    }),
            )
            .when(!going && list.to_catch_up() > 0, |bar| {
                bar.child(
                    small_button(
                        "inbox-catch-up-all",
                        Some("titlebar/player-play.svg"),
                        "Catch up",
                        false,
                        p,
                    )
                    .opacity(shown)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.with_app(cx, |app, cx| {
                            app.start_inbox_run(InboxRunKind::Main, None, cx)
                        });
                    })),
                )
            })
            .when(!going && !list.projects.is_empty(), |bar| {
                let items = projects_menu(&list);
                let record = record_menu_owner(&owner);
                bar.child(
                    small_button(
                        PROJECTS_MENU,
                        Some("titlebar/filter.svg"),
                        list.projects_label(),
                        true,
                        p,
                    )
                    .opacity(shown)
                    .on_prepaint(record)
                    .on_click(cx.listener(
                        move |this, event: &gpui::ClickEvent, window, cx| {
                            let Some(bounds) = this.projects_button.get() else {
                                return;
                            };
                            this.show_menu(
                                PROJECTS_MENU.to_string(),
                                items.clone(),
                                bounds,
                                press_position(event),
                                window,
                                cx,
                            );
                        },
                    )),
                )
            })
            .into_any_element()
    }

    fn render_project(
        &self,
        project: &InboxProject,
        urgent: bool,
        line_under: bool,
        place: &Rows,
        p: &ModalPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = project.key();
        // The rows an agent waits for stand in the Urgent group on top.
        let pings: Vec<&Value> = (project.pings.iter())
            .filter(|row| !(urgent && row["urgent"] == true))
            .collect();
        let pending = pings
            .iter()
            .filter(|row| row["kind"] != "savedAnswer")
            .count();
        let folded = self.folded.contains(&key);
        let unfolded = self.finished.contains(&key);
        let wash = ui_hover_wash(p.foreground);
        let group = SharedString::from(format!("inbox-project-{key}"));
        let (fold_key, finished_key) = (key.clone(), key.clone());
        let more: MenuOwner = MenuOwner::default();
        let record = record_menu_owner(&more);
        let (menu, menu_name) = (
            project_menu(&self.list(cx), project),
            format!("inbox-more-{key}"),
        );
        let menu_by_pointer = (menu.clone(), menu_name.clone());
        let head = h_flex()
            .id(group.clone())
            .group(group.clone())
            .w_full()
            .h(at(36.0))
            .pr(at(8.0))
            .rounded(at(8.0))
            .hover(move |head| head.bg(hsla(wash)))
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                    let at = gpui::Bounds::new(event.position, gpui::size(px(1.0), px(1.0)));
                    let (items, name) = menu_by_pointer.clone();
                    this.show_menu(name, items, at, None, window, cx);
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
                        if !this.folded.remove(&fold_key) {
                            this.folded.insert(fold_key.clone());
                        }
                        cx.notify();
                    })),
            )
            .children(self.snooze_all_button(
                format!("inbox-snooze-{key}").into(),
                &section_of(project),
                p,
                cx,
            ))
            .child(
                div()
                    .invisible()
                    .group_hover(group, |more| more.visible())
                    .child(
                        icon_button(
                            SharedString::from(menu_name.clone()),
                            "titlebar/dots.svg",
                            "More",
                            p,
                        )
                        .on_prepaint(record)
                        .on_click(cx.listener(
                            move |this, event: &gpui::ClickEvent, window, cx| {
                                let Some(bounds) = more.get() else { return };
                                this.show_menu(
                                    menu_name.clone(),
                                    menu.clone(),
                                    bounds,
                                    press_position(event),
                                    window,
                                    cx,
                                );
                            },
                        )),
                    ),
            );
        let mut column = v_flex()
            .w_full()
            .py(at(8.0))
            .when(line_under, |column| {
                column.border_b_1().border_color(hsla(p.hairline))
            })
            .child(place.row(head_name(Some(&key)), (54.0, 18.0), head));
        if folded {
            return column.into_any_element();
        }
        // CDXC:Inbox 2026-12-24 DECISION: User: "at first, we show the Review ones". What is for
        // review stands right under the pings, never folded away with the finished work.
        for row in pings.into_iter().chain(&project.review) {
            column = column.child(self.render_row(project, row, false, place, p, cx));
        }
        if !project.finished.is_empty() {
            let name = finished_name(&key);
            let within = key.clone();
            let clear = (project.machine.clone(), project.project_id.clone());
            column = column.child(
                place.row(
                    name,
                    (55.0, 17.0),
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
                    .child(div().flex_1())
                    .child(
                        icon_button(
                            SharedString::from(format!("inbox-finished-catch-up-{key}")),
                            "titlebar/player-play.svg",
                            "Go through what finished",
                            p,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            let within = Some(within.clone());
                            this.with_app(cx, move |app, cx| {
                                app.start_inbox_run(InboxRunKind::Finished, within, cx)
                            });
                        })),
                    )
                    .when(can_sweep(project, InboxSweep::ClearFinished), |line| {
                        let id = SharedString::from(format!("inbox-finished-clear-{key}"));
                        line.child(clear_button(id, p).on_click(cx.listener(
                            move |this, _, _, cx| {
                                cx.stop_propagation();
                                let project = Some(clear.clone());
                                this.with_app(cx, move |app, cx| {
                                    app.gx_store_sweep_inbox(InboxSweep::ClearFinished, project, cx)
                                });
                            },
                        )))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.finished.remove(&finished_key) {
                            this.finished.insert(finished_key.clone());
                        }
                        cx.notify();
                    })),
                ),
            );
            if unfolded {
                for row in &project.finished {
                    column = column.child(self.render_row(project, row, false, place, p, cx));
                }
            }
        }
        column.into_any_element()
    }

    /// A group of every project's rows: Urgent, what an agent has stopped for, or Suggestions.
    fn render_group(
        &self,
        group: Group,
        rows: &[(&InboxProject, &Value)],
        line_under: bool,
        place: &Rows,
        p: &ModalPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = group.key();
        let folded = self.folded.contains(key);
        let wash = ui_hover_wash(p.foreground);
        let menu = match group {
            Group::Urgent => urgent_menu(&self.list(cx)),
            Group::Suggestions => suggestions_menu(rows.iter().map(|(project, _)| *project)),
        };
        let snooze = matches!(group, Group::Urgent)
            .then(|| {
                let id = "inbox-urgent-snooze".into();
                self.snooze_all_button(id, &SnoozeSection::Urgent, p, cx)
            })
            .flatten();
        let hovered = SharedString::from(format!("inbox-group-hover-{key}"));
        let color = match group {
            Group::Urgent => gpui::rgb(QUESTION_COLOR),
            Group::Suggestions => p.muted,
        };
        let mut column = v_flex()
            .w_full()
            .py(at(8.0))
            .when(line_under, |column| {
                column.border_b_1().border_color(hsla(p.hairline))
            })
            .child(
                place.row(
                    group.head(),
                    (54.0, 18.0),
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
                                    head.child(count_badge(
                                        rows.len().to_string(),
                                        hsla(color),
                                        chat_scale(),
                                    ))
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if !this.folded.remove(key) {
                                        this.folded.insert(key.to_string());
                                    }
                                    cx.notify();
                                })),
                        )
                        .children(snooze)
                        .when(!menu.is_empty(), |head| {
                            let id = format!("inbox-{key}-more").into();
                            head.child(self.more_button(id, Some(hovered), menu, p, cx))
                        }),
                ),
            );
        if folded {
            return column.into_any_element();
        }
        for (project, row) in rows {
            column = column.child(self.render_row(project, row, true, place, p, cx));
        }
        column.into_any_element()
    }

    fn render_snoozed(
        &self,
        project: &InboxProject,
        row: &Value,
        p: &ModalPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let session = session_of(project, row);
        let item = row.clone();
        foot_row(p)
            .child(icon_at("titlebar/clock.svg", 15.0, p.muted))
            .child(foot_title(masked_string(text(row, "title")), p))
            .child(foot_note(masked_string(project.name.clone()), p))
            .child(foot_note(text(row, "back").to_string(), p))
            .when(row["unsnooze"].is_object(), |line| {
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

    /// One suggestion the reader queued, with Take back.
    fn render_queued(
        &self,
        project: &InboxProject,
        row: &Value,
        p: &ModalPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let session = session_of(project, row);
        let item = row.clone();
        let take_back = &row["answers"][0];
        let command = take_back["command"].clone();
        foot_row(p)
            .child(icon_at(
                crate::app::native_chat::suggestion_icon(row),
                15.0,
                p.muted,
            ))
            .child(foot_title(masked_string(text(row, "title")), p))
            .child(foot_note(masked_string(project.name.clone()), p))
            .child(
                small_button(
                    SharedString::from(format!(
                        "inbox-take-back-{}",
                        super::page::row_key(project, row)
                    )),
                    None,
                    text(take_back, "label").to_string(),
                    false,
                    p,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.answer(session.clone(), &item, command.clone(), None, cx)
                })),
            )
            .into_any_element()
    }

    /// Send now: every chat with something queued sends its own, through one of its rows.
    fn send_queued(&mut self, cx: &mut Context<Self>) {
        let list = self.list(cx);
        let mut sent = Vec::new();
        for (project, row) in list.queued() {
            let session = session_of(project, row);
            if !sent.contains(&session) {
                let command = row["answers"][1]["command"].clone();
                self.answer(session.clone(), row, command, None, cx);
                sent.push(session);
            }
        }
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
        foot_row(p)
            .child(self.project_tile(project, p, cx))
            .child(foot_title(masked_string(project.name.clone()), p))
            .when_some(project.computer.clone(), |line, computer| {
                line.child(foot_note(masked_string(computer), p))
            })
            .child(foot_note(waits, p))
            .child(
                small_button(
                    SharedString::from(format!("inbox-unmute-{}", project.key())),
                    None,
                    "Unmute",
                    false,
                    p,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    let (machine, project_id) = (machine.clone(), project_id.clone());
                    this.with_app(cx, move |app, cx| {
                        app.gx_store_choose_inbox_project(
                            machine,
                            json!({ "op": "mute", "projectId": project_id, "muted": false }),
                            cx,
                        )
                    });
                })),
            )
            .into_any_element()
    }

    fn render_foot(&self, p: &ModalPalette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let list = self.list(cx);
        let snoozed: Vec<_> = list.snoozed().collect();
        let muted: Vec<_> = list.muted().collect();
        let queued: Vec<_> = list.queued().collect();
        if snoozed.is_empty() && muted.is_empty() && queued.is_empty() {
            return None;
        }
        let mut column = v_flex().w_full().py(at(8.0));
        if let Some((_, first)) = queued.first() {
            let send_now = text(&first["answers"][1], "label").to_string();
            column = column.child(
                fold_line(
                    "inbox-queued",
                    p,
                    6.0,
                    "titlebar/playlist-add.svg",
                    p.muted,
                    "Queued".to_string(),
                    Some(queued.len()),
                    self.queued_open,
                )
                .child(div().flex_1())
                .child(
                    small_button("inbox-send-queued", None, send_now, false, p).on_click(
                        cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.send_queued(cx);
                        }),
                    ),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.queued_open = !this.queued_open;
                    cx.notify();
                })),
            );
            if self.queued_open {
                for (project, row) in queued {
                    column = column.child(self.render_queued(project, row, p, cx));
                }
            }
        }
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
                    self.snoozed_open,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.snoozed_open = !this.snoozed_open;
                    cx.notify();
                })),
            );
            if self.snoozed_open {
                for (project, row) in snoozed {
                    column = column.child(self.render_snoozed(project, row, p, cx));
                }
            }
        }
        if !muted.is_empty() {
            column = column.child(
                fold_line(
                    "inbox-muted",
                    p,
                    6.0,
                    "titlebar/volume-off.svg",
                    p.muted,
                    "Muted projects".to_string(),
                    Some(muted.len()),
                    self.muted_open,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.muted_open = !this.muted_open;
                    cx.notify();
                })),
            );
            if self.muted_open {
                for project in muted {
                    column = column.child(self.render_muted(project, p, cx));
                }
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
        let (what, title, can) = {
            let app = app.read(cx);
            let (held, can) = app.gx_store.inbox.held()?;
            let (what, title) = held.words.split_once(": ").unwrap_or((&held.words, ""));
            (what.to_string(), title.to_string(), can)
        };
        let undo = can.then(|| {
            let press = cx.listener(|this, _: &(), _, cx| {
                this.with_app(cx, |app, cx| app.gx_store_undo_inbox_answer(cx))
            });
            StandingUndo {
                key: None,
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
            Self::Urgent => "urgent",
            Self::Suggestions => "suggestions",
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
        .h(at(34.0))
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

fn foot_row(_: &ModalPalette) -> gpui::Div {
    h_flex()
        .w_full()
        .h(at(36.0))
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

fn render_empty(loaded: bool, p: &ModalPalette) -> AnyElement {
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
                .child(if loaded {
                    "All caught up"
                } else {
                    "Looking through your projects\u{2026}"
                }),
        )
        .when(loaded, |column| {
            column.child(
                div()
                    .text_size(at(13.0))
                    .text_color(hsla(p.muted))
                    .child("Nothing waits in the projects shown here."),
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
        let list = self.list(cx);
        if !split.moving() {
            self.note_rows(&list);
        }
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
        if list.to_catch_up() == 0 && list.finished() > 0 {
            column = column.child(self.render_only_finished(list.finished(), p, cx));
        }
        let foot = (self.render_foot(p, cx)).map(|foot| place.row("foot", (0.0, 0.0), foot));
        let urgent = list.urgent();
        let empty = list.shown().next().is_none();
        let suggestions = list.suggestions();
        let shown: Vec<_> = (list.shown())
            .filter(|project| {
                let grouped = |row: &Value| {
                    row["kind"] == "suggestion" || !urgent.is_empty() && row["urgent"] == true
                };
                project.rows().any(|row| !grouped(row))
            })
            .collect();
        // The rows that show: neither a folded project's or group's, nor finished ones put away.
        let open = |key: &str| !self.folded.contains(key);
        let grouped = [(Group::Urgent, &urgent), (Group::Suggestions, &suggestions)]
            .into_iter()
            .filter(|(group, _)| open(group.key()))
            .flat_map(|(_, rows)| rows.iter().map(|(_, row)| *row));
        let own = (shown.iter())
            .filter(|project| open(&project.key()))
            .flat_map(|project| {
                let finished = match self.finished.contains(&project.key()) {
                    true => project.finished.as_slice(),
                    false => &[],
                };
                project.pings.iter().chain(&project.review).chain(finished)
            })
            .filter(|row| urgent.is_empty() || row["urgent"] != true);
        self.ages_width = ages_width(grouped.chain(own), cx);
        let under = !suggestions.is_empty() || foot.is_some();
        if !urgent.is_empty() {
            let line_under = !shown.is_empty() || under;
            let group = Group::Urgent;
            column = column.child(self.render_group(group, &urgent, line_under, &place, p, cx));
        }
        for (at, project) in shown.iter().enumerate() {
            let line_under = at + 1 < shown.len() || under;
            let urgent = !urgent.is_empty();
            let project = self.render_project(project, urgent, line_under, &place, p, cx);
            column = column.child(project);
        }
        if !suggestions.is_empty() {
            let (group, line_under) = (Group::Suggestions, foot.is_some());
            let rows = self.render_group(group, &suggestions, line_under, &place, p, cx);
            column = column.child(rows);
        }
        // The offline line already says why nothing shows.
        if empty && list.offline.is_empty() {
            column = column.child(render_empty(list.loaded, p));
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
        let run = self.run(cx);
        let floating = run.clone().filter(|_| self.run_floats(cx));
        let run = run.filter(|_| floating.is_none());
        let split = self.step_split(run.as_ref(), cx);
        self.sync_catch_up_look(window, cx);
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
        let undo = run
            .is_none()
            .then(|| self.render_done(&p, window, cx))
            .flatten();
        let Some(shown) = run.clone().or_else(|| self.split.leaving().cloned()) else {
            return page
                .child(top)
                .child(div().flex_1().min_h_0().w_full().children(alone))
                .children(undo)
                .children(card);
        };
        let body = self.render_run(&shown, run.is_none(), &split, alone, &p, window, cx);
        let shown = match split.moving() {
            true => split.pane.opened,
            false => 1.0,
        };
        page.child(self.run_backdrop(shown, &p))
            .when(run.is_some(), |page| {
                page.capture_any_mouse_up(cx.listener(Self::keep_run_keys))
            })
            .child(top)
            .child(body)
            .children(undo)
            .children(card)
    }
}
