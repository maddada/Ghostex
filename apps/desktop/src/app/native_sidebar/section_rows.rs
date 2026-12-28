//! A heading's rows, put together once per list instead of once per picture.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Weak};

use super::model::{
    NativeSidebarGroup, NativeSidebarSection, NativeSidebarSession, NativeSidebarSnapshot,
};
use super::session_list::{SESSION_SPACING, session_card_height};
use super::threads::{OlderThreadsRow, older_threads_row, thread_depth};
use crate::GhostexGpuiApp;

/// Rows drawn as one virtualized list.
#[derive(Clone)]
pub(super) struct SessionRun {
    pub(super) sessions: Rc<[Arc<NativeSidebarSession>]>,
    /// Each card's height, unscaled.
    pub(super) heights: Rc<[f32]>,
    /// Each row's top in unscaled pixels, plus the list's total height as the last entry.
    pub(super) tops: Rc<[f32]>,
    /// The rows whose height follows more than the list: the lines under their title come and go
    /// with the selection and the settings (link_chips.rs `native_session_extra_lines`).
    can_grow: Rc<[usize]>,
}

impl SessionRun {
    pub(super) fn new(sessions: Vec<Arc<NativeSidebarSession>>, app: &GhostexGpuiApp) -> Self {
        let can_grow = sessions
            .iter()
            .enumerate()
            .filter(|(_, session)| super::link_chips::can_have_extra_lines(session))
            .map(|(index, _)| index)
            .collect();
        let heights = vec![session_card_height_of_one_line(); sessions.len()];
        Self {
            sessions: sessions.into(),
            tops: tops(&heights),
            heights: heights.into(),
            can_grow,
        }
        .measured(app)
    }

    /// With the heights of this moment.
    fn measured(mut self, app: &GhostexGpuiApp) -> Self {
        let height = |index: &usize| {
            let session = &self.sessions[*index];
            session_card_height(session, app.native_session_extra_lines(session))
        };
        let moved: Vec<(usize, f32)> = self
            .can_grow
            .iter()
            .map(|index| (*index, height(index)))
            .filter(|(index, height)| self.heights[*index] != *height)
            .collect();
        if !moved.is_empty() {
            let mut heights = self.heights.to_vec();
            for (index, height) in moved {
                heights[index] = height;
            }
            self.tops = tops(&heights);
            self.heights = heights.into();
        }
        self
    }
}

fn session_card_height_of_one_line() -> f32 {
    super::session_list::SESSION_HEIGHT
}

fn tops(heights: &[f32]) -> Rc<[f32]> {
    let mut y = 0.0;
    let mut tops = Vec::with_capacity(heights.len() + 1);
    for height in heights {
        tops.push(y);
        y += height + SESSION_SPACING;
    }
    tops.push(y);
    tops.into()
}

/// What stands under a heading, top to bottom.
#[derive(Clone)]
pub(super) enum SectionPart {
    Rows(SessionRun),
    /// After the last row of an expanded coordinator's tree.
    OlderThreads(OlderThreadsRow),
}

/// The rows between two "N older threads" rows stay one virtualized list.
pub(super) fn section_parts(
    sessions: Vec<Arc<NativeSidebarSession>>,
    app: &GhostexGpuiApp,
) -> Vec<SectionPart> {
    let mut parts = Vec::new();
    let mut run = Vec::new();
    let mut open: Vec<OlderThreadsRow> = Vec::new();
    let close = |row, run: &mut Vec<Arc<NativeSidebarSession>>, parts: &mut Vec<SectionPart>| {
        if !run.is_empty() {
            parts.push(SectionPart::Rows(SessionRun::new(std::mem::take(run), app)));
        }
        parts.push(SectionPart::OlderThreads(row));
    };
    for session in sessions {
        if !open.is_empty() {
            let depth = thread_depth(&session);
            while let Some(row) = open.pop_if(|row| row.depth >= depth) {
                close(row, &mut run, &mut parts);
            }
        }
        if let Some(row) = older_threads_row(&session) {
            open.push(row);
        }
        run.push(session);
    }
    while let Some(row) = open.pop() {
        close(row, &mut run, &mut parts);
    }
    if !run.is_empty() || parts.is_empty() {
        parts.push(SectionPart::Rows(SessionRun::new(run, app)));
    }
    parts
}

/// The parts of the drawn list's headings.
///
/// CDXC:Sidebar 2026-12-28 WHY:
/// User, dragging a session in a project with hundreds of them: "it hitches", "just dargging a session in the sidebar should be smooth as butter". The sidebar is drawn anew for every picture of a drag and of a scroll, and each picture looked up, copied, measured and searched every session of the project to show about twenty of them. That is now done once for each list the store installs.
#[derive(Default)]
pub(crate) struct SectionRows(RefCell<Kept>);

#[derive(Default)]
struct Kept {
    /// Weak, so that a label renewed in place (gx_store/sidebar_list.rs) moves the list to a new address, which this then reads as another list, instead of copying it.
    list: Weak<NativeSidebarSnapshot>,
    parts: HashMap<*const NativeSidebarSection, Rc<[SectionPart]>>,
}

impl SectionRows {
    fn parts(
        &self,
        list: &Arc<NativeSidebarSnapshot>,
        section: &NativeSidebarSection,
        build: impl FnOnce() -> Vec<SectionPart>,
    ) -> Rc<[SectionPart]> {
        let mut kept = self.0.borrow_mut();
        if !std::ptr::eq(kept.list.as_ptr(), Arc::as_ptr(list)) {
            kept.list = Arc::downgrade(list);
            kept.parts.clear();
        }
        kept.parts
            .entry(std::ptr::from_ref(section))
            .or_insert_with(|| build().into())
            .clone()
    }
}

impl GhostexGpuiApp {
    /// What stands under `section`'s heading, whose rows are `ids` (a fold in motion still shows
    /// those it had).
    pub(super) fn native_section_parts(
        &self,
        group: &NativeSidebarGroup,
        section: &NativeSidebarSection,
        ids: &[String],
    ) -> Vec<SectionPart> {
        let build = || {
            let sessions: HashMap<&str, &Arc<NativeSidebarSession>> = group
                .sessions
                .iter()
                .map(|session| (session.session_id.as_str(), session))
                .collect();
            let rows = ids.iter().filter_map(|id| sessions.get(id.as_str()));
            section_parts(rows.map(|row| (*row).clone()).collect(), self)
        };
        // Only the installed list's own rows are kept: a Space on its way out draws another list.
        let list = self.native_sidebar.listed().filter(|list| {
            list.groups
                .as_ptr_range()
                .contains(&std::ptr::from_ref(group))
                && std::ptr::eq(ids, section.session_ids.as_slice())
        });
        let Some(list) = list else {
            return build();
        };
        let kept = self.native_sidebar.section_rows.parts(list, section, build);
        kept.iter()
            .map(|part| match part {
                SectionPart::Rows(run) => SectionPart::Rows(run.clone().measured(self)),
                SectionPart::OlderThreads(row) => SectionPart::OlderThreads(row.clone()),
            })
            .collect()
    }
}
