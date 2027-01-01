//! The page's rows by the group they stand in, and what the row above the list says of all of them. Read once
//! per list and not on every frame of a scroll, which draws the whole page again.

use std::collections::HashMap;
use std::rc::Rc;

use ghostex_gx_core::InboxList;
use gpui::{
    AnyElement, Context, IntoElement as _, ParentElement as _, SharedString, Styled as _, div,
};
use gpui_component::v_flex;
use serde_json::Value;

use super::menus::all_menu;
use super::motion::{Rows, row_name};
use super::page::{InboxPage, ListedProject, ListedRow, row_key};
use super::parts::at;
use super::rows::{ROW, TITLE_AT};
use crate::app::element::{RowHeights, RowKinds, rows_on_screen};
use crate::app::native_chat::zoom::chat_scale;
use crate::app::window::native_modal_kit::ModalPalette;

/// Rows that stand under each other.
#[derive(Default)]
pub(super) struct RowRun {
    rows: Vec<ListedRow>,
    keys: Vec<String>,
    names: Rc<[SharedString]>,
}

impl RowRun {
    fn new(rows: Vec<ListedRow>) -> Rc<Self> {
        let keys: Vec<String> = (rows.iter())
            .map(|row| row_key(row.project.get(), row.get()))
            .collect();
        let names = keys.iter().map(|key| row_name(key)).collect();
        Rc::new(Self { rows, keys, names })
    }

    pub(super) fn len(&self) -> usize {
        self.rows.len()
    }

    pub(super) fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// Each row's key and its offer.
    pub(super) fn prints(&self) -> impl Iterator<Item = (String, String)> {
        (self.keys.iter().zip(&self.rows)).map(|(key, row)| {
            let offer = row.get()["offer"].as_str().unwrap_or_default();
            (key.clone(), offer.to_string())
        })
    }
}

pub(super) struct ProjectRows {
    pub(super) listed: ListedProject,
    pub(super) key: String,
    /// The pings that wait for the user, of those under its own line.
    pub(super) pending: usize,
    /// Its pings but the ones under Urgent, then what is for review.
    pub(super) open: Rc<RowRun>,
    pub(super) finished: Rc<RowRun>,
}

pub(super) struct PageRows {
    pub(super) list: Rc<InboxList>,
    /// What an agent has stopped for, of every project.
    pub(super) urgent: Rc<RowRun>,
    /// The projects with a row of their own.
    pub(super) projects: Vec<Rc<ProjectRows>>,
    pub(super) suggestions: Rc<RowRun>,
    pub(super) snoozed: Rc<RowRun>,
    pub(super) summary: String,
    pub(super) to_catch_up: usize,
    pub(super) finished: usize,
    /// The ⋯ above the list.
    pub(super) all_menu: Vec<Value>,
    /// Every section the list shows, by the name its fold goes by (folds.rs).
    pub(super) sections: Vec<String>,
}

impl PageRows {
    fn read(list: Rc<InboxList>) -> Self {
        let all: Vec<ListedProject> = ListedProject::all(&list).collect();
        let places: HashMap<*const Value, ListedRow> = (all.iter())
            .flat_map(ListedRow::all)
            .map(|row| (std::ptr::from_ref(row.get()), row))
            .collect();
        let place = |row: &Value| places.get(&std::ptr::from_ref(row)).cloned();
        let run = |rows: Vec<&Value>| RowRun::new(rows.into_iter().filter_map(place).collect());
        let urgent: Vec<&Value> = list.urgent().into_iter().map(|(_, row)| row).collect();
        // The rows an agent waits for stand in the Urgent group on top.
        let in_urgent = |row: &Value| !urgent.is_empty() && row["urgent"] == true;
        let projects = (all.iter())
            .filter(|listed| listed.get().is_shown())
            .filter_map(|listed| {
                let project = listed.get();
                let pings: Vec<&Value> = (project.pings.iter())
                    .filter(|row| !in_urgent(row))
                    .collect();
                let grouped = |row: &Value| row["kind"] == "suggestion" || in_urgent(row);
                let any = (pings.iter().copied())
                    .chain(&project.review)
                    .chain(&project.finished)
                    .any(|row| !grouped(row));
                any.then(|| {
                    let pending = (pings.iter())
                        .filter(|row| row["kind"] != "savedAnswer")
                        .count();
                    Rc::new(ProjectRows {
                        listed: listed.clone(),
                        key: project.key(),
                        pending,
                        // CDXC:Inbox 2026-12-24 DECISION: User: "at first, we show the Review
                        // ones". What is for review stands right under the pings, never folded
                        // away with the finished work.
                        open: run(pings.into_iter().chain(&project.review).collect()),
                        finished: run(project.finished.iter().collect()),
                    })
                })
            })
            .collect();
        let mut rows = Self {
            urgent: run(urgent.clone()),
            projects,
            suggestions: run(list.suggestions().into_iter().map(|(_, row)| row).collect()),
            snoozed: run(list.snoozed().map(|(_, row)| row).collect()),
            summary: list.summary(),
            to_catch_up: list.to_catch_up(),
            finished: list.finished(),
            all_menu: all_menu(&list),
            sections: Vec::new(),
            list,
        };
        rows.sections = rows.sections_by_name();
        rows
    }
}

impl InboxPage {
    /// The rows of the list as it is now.
    pub(super) fn page_rows(&self, cx: &gpui::App) -> Rc<PageRows> {
        let list = self.list(cx);
        let mut kept = self.rows.borrow_mut();
        match &*kept {
            Some(rows) if Rc::ptr_eq(&rows.list, &list) => rows.clone(),
            _ => kept.insert(Rc::new(PageRows::read(list))).clone(),
        }
    }

    /// The rows of `run` under each other, each built while it is on screen. `named` in a group of
    /// every project (Urgent, Suggestions), whose rows say which one they are from.
    pub(super) fn render_rows(
        &self,
        run: &Rc<RowRun>,
        named: bool,
        place: &Rows,
        p: &ModalPalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if run.is_empty() {
            return None;
        }
        // On the way to or from an item each row goes to a place of its own.
        if place.moving() {
            let rows = (0..run.len()).map(|at| {
                let key = run.keys[at].clone();
                // The one the keyboard is in keeps it out of sight too.
                let always = self.focused_row.as_ref() == Some(&key);
                let (listed, p) = (run.rows[at].clone(), *p);
                let name = (run.names[at].clone(), TITLE_AT, ROW);
                self.line(name, always, place, cx, move |page, cx| {
                    page.row_line(&listed, key, named, &p, cx)
                })
            });
            return Some(v_flex().w_full().children(rows).into_any_element());
        }
        let rows = self.rows_as_lines(run, p, cx, move |page, row, key, p, cx| {
            page.row_line(row, key, named, p, cx)
        });
        Some(place.lines(run.names.clone(), TITLE_AT, rows))
    }

    pub(super) fn rows_as_lines(
        &self,
        run: &Rc<RowRun>,
        p: &ModalPalette,
        cx: &mut Context<Self>,
        line: impl Fn(&mut Self, &ListedRow, String, &ModalPalette, &mut Context<Self>) -> AnyElement
        + 'static,
    ) -> AnyElement {
        // The one the keyboard is in keeps it out of sight too.
        let always = (self.focused_row.as_ref())
            .and_then(|focused| run.keys.iter().position(|key| key == focused));
        let (page, p, rows) = (cx.weak_entity(), *p, run.clone());
        rows_on_screen(
            RowKinds::alike(0, run.len()),
            &RowHeights::default(),
            chat_scale(),
            move |index, _, cx| {
                page.update(cx, |page, cx| {
                    line(page, &rows.rows[index], rows.keys[index].clone(), &p, cx)
                })
                .unwrap_or_else(|_| div().into_any_element())
            },
        )
        .tall(at(ROW))
        .always(always)
        .follows_focus(&self.scroll, &self.follows_focus)
        .into_any_element()
    }
}
