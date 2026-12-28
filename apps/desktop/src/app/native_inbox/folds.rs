//! Which of the page's sections are folded away, the button beside the top bar's ⋯ that folds them
//! all or opens them again, and the motion they fold with.
//!
//! CDXC:Inbox 2026-12-28 DECISION:
//! User, of the top bar: "to the right of the 3 dots i wanna see expand/collapse all button (just icon). Should work like the one for the projects in the sidebar". So it is the sidebar's own rule, words and icons (gx-core `fold_all.rs`): with any section open it folds them all, else it opens the ones that were open before. Sections fold with the sidebar's motion (fold_motion.rs), and stay as they were left when the page opens again. A project's finished work keeps its own fold, as a project's session groups do in the sidebar.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;

use ghostex_gx_core::{fold_all_look, toggle_fold_all};
use gpui::{AnyElement, Context, IntoElement as _, StatefulInteractiveElement as _, Styled as _};

use super::page::InboxPage;
use super::page_rows::PageRows;
use super::parts::icon_button;
use crate::app::window::native_modal_kit::ModalPalette;
use crate::fold_motion::{FoldMotion, render_fold};

pub(super) const URGENT: &str = "urgent";
pub(super) const SUGGESTIONS: &str = "suggestions";
pub(super) const SNOOZED: &str = "snoozed";
pub(super) const MUTED: &str = "muted";

/// The button's name and picture; a chat's own Inbox has the same button (native_chat/work_cards/fold_all.rs).
pub(crate) fn fold_all_picture(any_open: bool) -> (&'static str, &'static str) {
    let (label, icon) = fold_all_look(any_open);
    let picture = match icon {
        ghostex_gx_core::COLLAPSE_ALL_ICON => "titlebar/arrows-diagonal-minimize-2.svg",
        _ => "titlebar/arrows-diagonal.svg",
    };
    (label, picture)
}

/// The folds as the app keeps them while it runs: a page is made anew each time it opens.
pub(crate) type InboxFolds = Rc<RefCell<Folds>>;

pub(crate) struct Folds {
    /// The sections that are folded away: a project by `InboxProject::key`, the others by name.
    folded: BTreeSet<String>,
    /// The ones that were open when all were folded.
    previous: Vec<String>,
}

impl Default for Folds {
    fn default() -> Self {
        Self {
            folded: [SNOOZED, MUTED].map(str::to_string).into(),
            previous: Vec::new(),
        }
    }
}

pub(super) type FoldMotions = HashMap<String, FoldMotion>;

impl PageRows {
    /// Every section the list shows, in its order.
    pub(super) fn sections_by_name(&self) -> Vec<String> {
        let named = |shows: bool, name: &str| shows.then(|| name.to_string());
        let muted = self.list.muted().next().is_some() || !self.list.muted_spaces.is_empty();
        (named(!self.urgent.is_empty(), URGENT).into_iter())
            .chain(self.projects.iter().map(|project| project.key.clone()))
            .chain(named(!self.suggestions.is_empty(), SUGGESTIONS))
            .chain(named(!self.snoozed.is_empty(), SNOOZED))
            .chain(named(muted, MUTED))
            .collect()
    }
}

impl InboxPage {
    pub(super) fn is_folded(&self, section: &str) -> bool {
        self.folds.borrow().folded.contains(section)
    }

    pub(super) fn toggle_fold(&mut self, section: &str, cx: &mut Context<Self>) {
        let folded = &mut self.folds.borrow_mut().folded;
        if !folded.remove(section) {
            folded.insert(section.to_string());
        }
        cx.notify();
    }

    /// Sends every section's motion to where its fold is now, before the list is drawn.
    pub(super) fn step_folds(&mut self, rows: &PageRows, cx: &gpui::App) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let duration = app.read(cx).native_sidebar_fold_duration();
        let folds = self.folds.borrow();
        let mut motions = std::mem::take(&mut self.fold_motions);
        self.fold_motions = (rows.sections.iter())
            .map(|section| {
                let folded = folds.folded.contains(section);
                let motion = match motions.remove(section) {
                    Some(mut motion) => {
                        motion.fold_to(folded, duration);
                        motion
                    }
                    None => FoldMotion::settled(folded),
                };
                (section.clone(), motion)
            })
            .collect();
    }

    /// Whether anything of `section` is drawn under its line: it is open, or still closing.
    pub(super) fn shows_section(&self, section: &str) -> bool {
        match self.fold_motions.get(section) {
            Some(motion) => motion.present(),
            None => !self.is_folded(section),
        }
    }

    /// What is under a section's line, as far as its fold has come.
    pub(super) fn section_body(
        &self,
        section: &str,
        body: AnyElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let name = section.to_string();
        render_fold(
            cx.entity(),
            self.fold_motions.get(section),
            move |page: &mut Self| page.fold_motions.get_mut(&name),
            body,
        )
    }

    /// The top bar's button for all of them, while the list has any.
    pub(super) fn fold_all_button(
        &self,
        rows: &PageRows,
        shown: f32,
        p: &ModalPalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let sections = &rows.sections;
        if sections.is_empty() {
            return None;
        }
        let any_open = sections.iter().any(|section| !self.is_folded(section));
        let (label, icon) = fold_all_picture(any_open);
        let button = icon_button("inbox-fold-all", icon, label, p)
            .opacity(shown)
            .on_click(cx.listener(|this, _, _, cx| {
                let sections = this.page_rows(cx).sections.clone();
                let folds = &mut *this.folds.borrow_mut();
                toggle_fold_all(&mut folds.folded, sections, &mut folds.previous);
                cx.notify();
            }));
        Some(button.into_any_element())
    }
}
