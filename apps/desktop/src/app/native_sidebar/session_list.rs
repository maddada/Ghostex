use std::rc::Rc;
use std::sync::Arc;

use gpui::{AnyElement, Bounds, IntoElement, Styled, canvas, point, px, size};

use super::{
    appearance::SidebarAppearance,
    model::{NativeSidebarGroup, NativeSidebarSession},
    session_hover::SessionHoverProbes,
};
use crate::GhostexGpuiApp;

/// CDXC:Sidebar 2026-11-21 DECISION:
/// User: the sidebar's gaps, buttons and text like another app's sidebar (spacing and sizes only).
/// Its rows are 31pt apart at the same text size as ours, so a row is 30pt plus the 1pt spacing
/// (it was 34pt). Section headings and the gaps between groups follow (sections.rs).
pub(super) const SESSION_HEIGHT: f32 = 30.0;
/// Each line under a card's title (its worktree's branch, its links): the 16px line and 2px
/// under it; line 1 stays exactly as tall as every other card's.
pub(super) const EXTRA_LINE_HEIGHT: f32 = 18.0;
/// Between two session rows.
///
/// CDXC:Sidebar 2026-11-21 DECISION:
/// User: 2px more gap between the session rows, the rows and their highlight keeping their height,
/// so rows are 33pt apart (30pt plus 3pt) instead of 31pt.
pub(super) const SESSION_SPACING: f32 = 3.0;
/// Horizontal gap between the list edge and a session card's rounded body.
pub(super) const SESSION_INSET_X: f32 = 3.0;

/// A card's height before scaling: taller by a line for each line it draws under its title
/// (`native_session_extra_lines`, link_chips.rs).
pub(super) fn session_card_height(_session: &NativeSidebarSession, extra_lines: u8) -> f32 {
    SESSION_HEIGHT + EXTRA_LINE_HEIGHT * f32::from(extra_lines)
}

impl GhostexGpuiApp {
    /// CDXC:Sidebar 2026-09-17 WHY:
    /// Spinner frames rebuilt and laid out every expanded session, including offscreen rows, starving scroll input.
    /// Keep the full list height in the existing scroll container but construct rows only inside its paint mask.
    /// Resolve reveal requests from logical row bounds so offscreen sessions remain reachable.
    ///
    /// CDXC:WorkMode 2026-10-09 WHY:
    /// A work-mode card with links is taller than the others, so each row's top is a running sum
    /// of the heights above it and the visible range is found by searching those tops; every other
    /// list is unchanged, since all its rows are still `SESSION_HEIGHT`.
    pub(super) fn render_native_session_list(
        &self,
        group: &NativeSidebarGroup,
        sessions: Vec<Arc<NativeSidebarSession>>,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let snapshot = self.native_sidebar.listed().cloned();
        let group_id = group.group_id.clone();
        let hint_rows = self.native_sidebar.hint_rows.clone();
        let appearance = appearance.clone();
        let scale = appearance.scale;
        let sessions: Rc<[Arc<NativeSidebarSession>]> = sessions.into();
        let card_heights: Rc<[f32]> = sessions
            .iter()
            .map(|session| session_card_height(session, self.native_session_extra_lines(session)))
            .collect();
        // Each row's top in unscaled pixels, plus the list's total height as the last entry.
        let mut tops: Vec<f32> = Vec::with_capacity(sessions.len() + 1);
        let mut y = 0.0;
        for height in card_heights.iter() {
            tops.push(y);
            y += height + SESSION_SPACING;
        }
        tops.push(y);
        let tops: Rc<[f32]> = tops.into();
        let height = px(y * scale);
        let view = cx.entity();
        let hover_view = view.clone();
        canvas(
            move |bounds, window, cx| {
                let top_of = |index: usize| px(tops[index] * scale);
                let card_of = |index: usize| px(card_heights[index] * scale);
                let mut rows = 'rows: {
                    let Some(snapshot) = snapshot else {
                        break 'rows Vec::new();
                    };
                    let Some(group) = snapshot
                        .groups
                        .iter()
                        .find(|group| group.group_id == group_id)
                    else {
                        break 'rows Vec::new();
                    };
                    let mask = window.content_mask().bounds.intersect(&bounds);
                    view.update(cx, |app, cx| {
                        if let Some(request) = &app.native_sidebar.pending_reveal
                            && let Some(index) = sessions
                                .iter()
                                .position(|session| session.session_id == request.session_id)
                        {
                            let id = request.session_id.clone();
                            app.reveal_native_session_bounds(
                                &id,
                                Bounds::new(
                                    bounds.origin + point(px(0.0), top_of(index)),
                                    size(bounds.size.width, card_of(index)),
                                ),
                                scale,
                                window,
                                cx,
                            );
                        }
                        let built = if mask.size.width <= px(0.0) || mask.size.height <= px(0.0) {
                            0..0
                        } else {
                            let mask_top = f32::from(mask.top() - bounds.top()) / scale;
                            let mask_bottom = f32::from(mask.bottom() - bounds.top()) / scale;
                            let row_tops = &tops[..sessions.len()];
                            // The last row starting at or above the mask's top, and every row that
                            // starts above its bottom.
                            let first = row_tops
                                .partition_point(|top| *top <= mask_top)
                                .saturating_sub(1);
                            let end = row_tops.partition_point(|top| *top < mask_bottom);
                            first..end
                        };
                        // The rows left unbuilt are still in the sidebar's focus order: Tab, Shift+Tab
                        // and the arrow keys scroll to them (focus_order.rs). The focused row is built
                        // wherever it is, so it keeps its focus while it is scrolled out of view.
                        let kept = app
                            .native_sidebar
                            .focus_stops
                            .focused_session_row()
                            .and_then(|id| {
                                sessions
                                    .iter()
                                    .position(|session| *session.session_id == *id)
                            })
                            .filter(|index| !built.contains(index));
                        app.native_sidebar.focus_stops.record_unbuilt_span(
                            super::focus_order::UnbuiltSpan {
                                origin: bounds.origin,
                                width: bounds.size.width,
                                scale,
                                tops: tops.clone(),
                                heights: card_heights.clone(),
                                sessions: sessions.clone(),
                                built: built.clone(),
                                kept,
                            },
                        );
                        // In list order, so the kept row's tab stop sits between its neighbours'.
                        let mut indices: Vec<usize> = built.clone().chain(kept).collect();
                        indices.sort_unstable();
                        indices
                            .into_iter()
                            .map(|index| {
                                (
                                    index,
                                    app.render_native_sidebar_session(
                                        group,
                                        &sessions[index],
                                        super::threads::TreeAnchor::below_row(
                                            index.checked_sub(1).map_or(SESSION_HEIGHT, |above| {
                                                card_heights[above]
                                            }),
                                        ),
                                        super::sessions::SessionRowPlace::ProjectList,
                                        &snapshot.hud,
                                        &appearance,
                                        cx,
                                    ),
                                )
                            })
                            .collect::<Vec<_>>()
                    })
                };
                let inset = px(SESSION_INSET_X * scale);
                for (index, _) in &rows {
                    let place = Bounds::new(
                        bounds.origin + point(inset, top_of(*index)),
                        size(bounds.size.width - inset * 2.0, card_of(*index)),
                    );
                    hint_rows.note(&sessions[*index].session_id, place);
                }
                let hover = SessionHoverProbes::insert(
                    sessions,
                    rows.iter().map(|(index, _)| {
                        (
                            *index,
                            Bounds::new(
                                bounds.origin + point(inset, top_of(*index)),
                                size(bounds.size.width - inset * 2.0, card_of(*index)),
                            ),
                        )
                    }),
                    window,
                );
                for (index, row) in &mut rows {
                    row.layout_as_root(
                        size(
                            bounds.size.width,
                            card_of(*index) + px(SESSION_SPACING * scale),
                        )
                        .into(),
                        window,
                        cx,
                    );
                    row.prepaint_at(bounds.origin + point(px(0.0), top_of(*index)), window, cx);
                }
                (rows, hover)
            },
            move |_, (rows, hover), window, cx| {
                for (_, mut row) in rows {
                    row.paint(window, cx);
                }
                hover.track(hover_view, window, cx);
            },
        )
        .w_full()
        .h(height)
        .flex_shrink_0()
        .into_any_element()
    }
}
