//! Which rows of the sidebar are open as panes in Ghostex Flow, and the mark they carry.
//!
//! Classic fills the rows of its other panes (`SidebarAppearance::visible`), from the store's list
//! of what is on screen. A strip holds more than is on screen, so Flow says here what it has open
//! (islands/open_rows.rs).

use std::collections::HashSet;

use gpui::{AnyElement, IntoElement, ParentElement, Styled, div, px};

use super::appearance::SidebarAppearance;
use super::model::{NativeSidebarGroup, NativeSidebarSession};
use crate::GhostexGpuiApp;
use crate::app::helpers::*;

/// The rows with a pane in the strips, by the sidebar's ids. Empty in Classic.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct OpenInFlow {
    /// In the order of the panes.
    pub(crate) rows: Vec<String>,
    /// The coordinators above them, which stand in for them while folded.
    pub(crate) above: HashSet<String>,
    /// The projects they are in, which stand in for them while folded.
    pub(crate) projects: HashSet<String>,
}

/// PICTURES ONLY (W1674): the four ways on the Live page. Goes once one is picked.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Look {
    Today,
    Box,
    Bar,
    Names,
    Group,
}

pub(crate) fn look() -> Look {
    let named = std::env::var("GHOSTEX_OPEN_LOOK_FILE").ok();
    let named = named.and_then(|file| std::fs::read_to_string(file).ok());
    match named.as_deref().map(str::trim) {
        Some("box") => Look::Box,
        Some("bar") => Look::Bar,
        Some("names") => Look::Names,
        Some("group") => Look::Group,
        _ => Look::Today,
    }
}

impl OpenInFlow {
    fn has(&self, row: &str) -> bool {
        self.rows.iter().any(|open| open == row)
    }
}

impl GhostexGpuiApp {
    /// Whether this row's chat has a pane, or one below it that it hides while folded.
    pub(crate) fn sidebar_row_open(&self, session: &NativeSidebarSession) -> bool {
        let open = &self.native_sidebar.open_in_flow;
        open.has(&session.session_id)
            || super::threads::coordinator_fold_state(session) == Some(true)
                && open.above.contains(&session.session_id)
    }

    /// Whether a folded project hides a chat that has a pane.
    pub(crate) fn sidebar_project_hides_open(&self, group: &NativeSidebarGroup) -> bool {
        let open = &self.native_sidebar.open_in_flow;
        let holds = open.projects.contains(&group.group_id);
        group.collapsed && (holds || group.sessions.iter().any(|row| open.has(&row.session_id)))
    }

    /// PICTURES ONLY (W1674): the open chats once more, on top of the list.
    pub(crate) fn render_open_in_flow_group(
        &self,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> Option<AnyElement> {
        let open = &self.native_sidebar.open_in_flow;
        let content = self.native_sidebar.listed().cloned();
        let content = content.filter(|_| look() == Look::Group && !open.rows.is_empty())?;
        let scale = appearance.scale;
        let mut rows = Vec::new();
        for id in &open.rows {
            let found = content.groups.iter().find_map(|group| {
                let row = group.sessions.iter().find(|row| row.session_id == *id)?;
                Some((group, row))
            });
            let Some((group, row)) = found else { continue };
            rows.push(self.render_native_sidebar_session(
                group,
                row,
                super::threads::TreeAnchor::below_row(super::session_list::SESSION_HEIGHT),
                super::sessions::SessionRowPlace::UnifiedThread,
                &content.hud,
                appearance,
                cx,
            ));
        }
        let heading = div()
            .h(px(26.0 * scale))
            .pl(px(8.0 * scale))
            .flex()
            .items_center()
            .font_weight(gpui::FontWeight::LIGHT)
            .text_color(chrome_color(0xd8d8d8, 0x292929).opacity(0.34))
            .child("Open");
        Some(
            div()
                .pl(px(18.0 * scale))
                .mr(px(5.0 * scale))
                .mb(px(14.0 * scale))
                .child(heading)
                .children(rows)
                .into_any_element(),
        )
    }
}

/// The fill of a row that is open and not the one in front, quieter than that one's.
pub(super) fn open_fill(appearance: &SidebarAppearance, hovered: bool) -> gpui::Hsla {
    let ink = gpui::Hsla::from(chrome_ink());
    let least = if appearance.light { 0.045 } else { 0.055 };
    ink.opacity(if hovered { least + 0.03 } else { least })
}

/// Its hairline, so the box can be told from the plain wash of a row under the pointer.
pub(super) fn open_outline(appearance: &SidebarAppearance) -> AnyElement {
    div()
        .absolute()
        .inset_0()
        .rounded(px(super::appearance::SIDEBAR_ROW_RADIUS * appearance.scale))
        .border_1()
        .border_color(gpui::Hsla::from(chrome_ink()).opacity(if appearance.light {
            0.10
        } else {
            0.07
        }))
        .into_any_element()
}

/// The bar at the row's left edge: full ink on the row in front, half on the other open ones.
pub(super) fn open_bar(appearance: &SidebarAppearance, in_front: bool) -> AnyElement {
    let scale = appearance.scale;
    let ink = gpui::Hsla::from(chrome_ink());
    div()
        .absolute()
        .left(px(0.0))
        .top(px(7.0 * scale))
        .w(px(2.5 * scale))
        .h(px(16.0 * scale))
        .rounded(px(1.25 * scale))
        .bg(ink.opacity(if in_front { 0.95 } else { 0.42 }))
        .into_any_element()
}

/// The name's ink while names tell what is open.
pub(super) fn open_name(appearance: &SidebarAppearance, open: bool) -> gpui::Hsla {
    match open {
        true => chrome_color(0xf2f2f2, 0x0a0a0a).into(),
        false => appearance.foreground.blend(appearance.muted.opacity(0.85)),
    }
}
