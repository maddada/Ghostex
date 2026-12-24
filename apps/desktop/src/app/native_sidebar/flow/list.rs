//! The rows on screen. Only those are built, as in Classic's lists (session_list.rs), so a list of
//! a thousand chats costs what a short one does.

use std::sync::Arc;

use ghostex_gx_core::flow_lanes::FlowRow;
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, Bounds, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement,
    Styled, canvas, div, fill, point, px, rgb, size,
};
use gpui_component::ElementExt as _;
use serde_json::Value;

use super::drag::LaidRow;
use super::layout::{Clip, FlowLayout};
use super::state::{FlowView, LANE_ROW, PAGE_ROW, row_id};
use crate::GhostexGpuiApp;
use crate::app::native_sidebar::appearance::{SIDEBAR_ROW_RADIUS, SidebarAppearance};
use crate::app::native_sidebar::drag::SidebarDrag;
use crate::app::native_sidebar::focus_order::{SpanRows, UnbuiltSpan, session_stop_key};
use crate::app::native_sidebar::row_drag::LANDS_COLOR;
use crate::app::native_sidebar::session_hover::SessionHoverProbes;
use crate::app::native_sidebar::session_list::{SESSION_HEIGHT, SESSION_INSET_X, SESSION_SPACING};
use crate::app::native_sidebar::sessions::SessionRowPlace;
use crate::app::native_sidebar::threads::TreeAnchor;

impl GhostexGpuiApp {
    pub(in crate::app::native_sidebar) fn render_native_flow_list(
        &mut self,
        view: Arc<FlowView>,
        hud: &Value,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let scale = appearance.scale;
        let flow = &self.native_sidebar.flow;
        let layout = FlowLayout::new(&view, |fold| flow.moving(fold));
        let height = px(layout.height * scale);
        let app = cx.entity();
        let hover_app = app.clone();
        let hud = hud.clone();
        let appearance = appearance.clone();
        let rows = canvas(
            move |bounds, window, cx| {
                let mut built = app.update(cx, |app, cx| {
                    app.build_flow_rows(&view, &layout, bounds, &hud, &appearance, window, cx)
                });
                // Not in the update above: a row tells the app where it is as it is laid out.
                for (place, row) in &mut built.rows {
                    row.layout_as_root(place.size.into(), window, cx);
                    row.prepaint_at(place.origin, window, cx);
                }
                built
            },
            move |_, built, window, cx| {
                for mark in built.marks {
                    window.paint_quad(mark);
                }
                for (_, mut row) in built.rows {
                    row.paint(window, cx);
                }
                built.hover.track(hover_app, window, cx);
            },
        )
        .w_full()
        .h(height);
        let list = std::rc::Rc::new(std::cell::Cell::new(Bounds::default()));
        let drawn = list.clone();
        div()
            .id("native-flow-list")
            .role(gpui::Role::Tree)
            .aria_label("Lanes")
            .w_full()
            .flex_shrink_0()
            .on_prepaint(move |bounds, _, _| drawn.set(bounds))
            .child(rows)
            .on_drag_move::<SidebarDrag>(cx.listener(|app, event, _, cx| {
                app.move_flow_drag(event, cx);
            }))
            .on_drop::<SidebarDrag>(cx.listener(move |app, source, window, cx| {
                // Once more where it ends: a quick drag may have moved since the last look.
                app.aim_flow_drag(source, window.mouse_position(), list.get(), cx);
                app.finish_native_sidebar_drop(cx);
            }))
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn build_flow_rows(
        &mut self,
        view: &Arc<FlowView>,
        layout: &FlowLayout,
        bounds: Bounds<gpui::Pixels>,
        hud: &Value,
        appearance: &SidebarAppearance,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) -> BuiltRows {
        let scale = appearance.scale;
        let place = |index: usize| {
            Bounds::new(
                bounds.origin + point(px(0.0), px(layout.tops[index] * scale)),
                size(bounds.size.width, px(layout.heights[index] * scale)),
            )
        };
        self.reveal_flow_row(view, layout, &place, scale, window, cx);
        let mask = window.content_mask().bounds.intersect(&bounds);
        let shown = if mask.size.width <= px(0.0) || mask.size.height <= px(0.0) {
            Vec::new()
        } else {
            let above = |y: gpui::Pixels| f32::from(y - bounds.top()) / scale;
            layout.between(above(mask.top()), above(mask.bottom()))
        };
        // The row with the keyboard stays built while it is scrolled out of view.
        let kept = self
            .native_sidebar
            .focus_stops
            .focused_session_row()
            .map(|id| session_stop_key(&id))
            .and_then(|stop| {
                view.stops
                    .iter()
                    .position(|known| known.as_ref() == Some(&stop))
            })
            .filter(|index| !shown.contains(index));
        if !layout.is_moving() {
            self.native_sidebar
                .focus_stops
                .record_unbuilt_span(UnbuiltSpan {
                    origin: bounds.origin,
                    width: bounds.size.width,
                    scale,
                    tops: layout.tops.clone(),
                    heights: layout.heights.clone(),
                    rows: SpanRows::Named(view.stops.clone()),
                    built: match (shown.first(), shown.last()) {
                        (Some(first), Some(last)) => *first..*last + 1,
                        _ => 0..0,
                    },
                    kept,
                });
        }
        let mut indices: Vec<usize> = shown.iter().copied().chain(kept).collect();
        indices.sort_unstable();
        let inset = px(SESSION_INSET_X * scale);
        let probed = indices.iter().filter_map(|index| {
            let row = place(*index);
            let hit = Bounds::new(
                row.origin + point(inset, px(0.0)),
                size(row.size.width - inset * 2.0, row.size.height),
            );
            Some((row_id(&view.rows[*index])?, hit))
        });
        let probed: Vec<_> = probed.collect();
        let pointer = window.mouse_position();
        let pointed = probed.iter().find(|(_, row)| row.contains(&pointer));
        let pointed = self.native_sidebar.flow.pointed.replace(pointed.cloned());
        let left_its_place = pointed.is_some_and(|known| !probed.contains(&known));
        let has_tooltip = |id: &str| id.starts_with(PAGE_ROW) || id.starts_with(LANE_ROW);
        for (id, bounds) in probed.iter().filter(|(id, _)| has_tooltip(id)) {
            // How wide its tooltip is.
            let known = &mut self.native_sidebar.session_card_bounds;
            known.insert(id.clone(), *bounds);
        }
        for (index, row) in indices.iter().map(|index| (index, place(*index))) {
            // A notice about a lane's coordinator sits beside the lane.
            if let FlowRow::Lane(lane) = &view.rows[*index]
                && let Some(chat) = &lane.coordinator
            {
                let id = &chat.row.sidebar_session_id;
                crate::app::window::toast::note_sidebar_row(window, id, row);
                self.native_sidebar
                    .session_card_bounds
                    .insert(id.clone(), row);
            }
        }
        let owner = view.clone();
        let hover = SessionHoverProbes::insert_named(
            probed.into_iter(),
            move |id| {
                owner
                    .rows
                    .iter()
                    .any(|row| row_id(row).is_some_and(|own| own == id))
            },
            window,
        );
        *self.native_sidebar.flow.laid.borrow_mut() = match cx.has_active_drag() {
            true => shown
                .iter()
                .map(|index| {
                    let row = place(*index);
                    LaidRow {
                        index: *index,
                        top: row.top(),
                        bottom: row.bottom() + px(SESSION_SPACING * scale),
                    }
                })
                .collect(),
            false => Vec::new(),
        };
        let mut rows = Vec::with_capacity(indices.len());
        let mut counting = false;
        for index in indices {
            let anchor = index
                .checked_sub(1)
                .filter(|above| matches!(view.rows[*above], FlowRow::Chat(_)))
                .map_or(SESSION_HEIGHT, |above| layout.heights[above]);
            counting |= counts_time(&view.rows[index]);
            let row = self.render_flow_row(
                &view.rows[index],
                TreeAnchor::below_row(anchor),
                hud,
                appearance,
                cx,
            );
            let row = match layout.clip(index) {
                Some(clip) => clipped(row, layout, index, clip, scale),
                None => row,
            };
            let mut place = place(index);
            place.size.height += px(SESSION_SPACING * scale);
            rows.push((place, row));
        }
        self.trim_drawn_flow_chats(rows.len());
        self.keep_flow_timers_ticking(counting, cx);
        // A row that slides past under a resting pointer would leave its tooltip there, and so would
        // one that a scroll or a jump to another lane took away: its tooltip only sees the pointer
        // leave the place it was shown for (gpui-component's `request_hide_for`).
        if layout.is_moving() || left_its_place {
            gpui_component::Root::hide_tooltip(window, cx);
        }
        if layout.is_moving() {
            window.request_animation_frame();
            self.notify_native_sidebar(cx);
        }
        BuiltRows {
            marks: self.flow_drop_marks(view, layout, bounds, scale),
            rows,
            hover,
        }
    }

    fn render_flow_row(
        &self,
        row: &FlowRow,
        anchor: TreeAnchor,
        hud: &Value,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        match row {
            FlowRow::Lane(lane) => self.render_flow_lane_row(lane, appearance, cx),
            FlowRow::Heading(heading) => self.render_flow_heading_row(heading, appearance, cx),
            FlowRow::Older(older) => self.render_flow_older_row(older, appearance, cx),
            FlowRow::Page(page) => self.render_flow_page_row(page, hud, appearance, cx),
            FlowRow::Nothing => self.render_flow_nothing_row(appearance),
            FlowRow::Chat(chat) => match self.drawn_flow_chat(&chat.chat, &chat.nesting, 1) {
                Some((session, group)) => self.render_native_sidebar_session(
                    &group,
                    &session,
                    anchor,
                    SessionRowPlace::Flow,
                    hud,
                    appearance,
                    cx,
                ),
                None => div().into_any_element(),
            },
        }
    }

    /// Scrolls to the row the sidebar was asked to bring on screen, once nothing folds: a lane
    /// stands for its coordinator.
    fn reveal_flow_row(
        &mut self,
        view: &FlowView,
        layout: &FlowLayout,
        place: &impl Fn(usize) -> Bounds<gpui::Pixels>,
        scale: f32,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(request) = &self.native_sidebar.pending_reveal else {
            return;
        };
        if layout.is_moving() {
            return;
        }
        let id = request.session_id.clone();
        let is_it = |row: &FlowRow| match row {
            FlowRow::Chat(chat) => chat.chat.row.sidebar_session_id == id,
            FlowRow::Lane(lane) => lane
                .coordinator
                .as_ref()
                .is_some_and(|chat| chat.row.sidebar_session_id == id),
            _ => false,
        };
        if let Some(index) = view.rows.iter().position(is_it) {
            self.reveal_native_session_bounds(&id, place(index), scale, window, cx);
        }
    }

    fn flow_drop_marks(
        &self,
        view: &FlowView,
        layout: &FlowLayout,
        bounds: Bounds<gpui::Pixels>,
        scale: f32,
    ) -> Vec<gpui::PaintQuad> {
        let drop = self.flow_drop();
        let marks = view.drop_marks(drop.as_ref());
        let inset = px(SESSION_INSET_X * scale);
        let across = |top: f32, bottom: f32| {
            Bounds::new(
                bounds.origin + point(inset, px(top * scale)),
                size(bounds.size.width - inset * 2.0, px((bottom - top) * scale)),
            )
        };
        let lit = marks.lit.map(|rows| {
            let last = rows.end - 1;
            let bottom = layout.tops[last] + layout.heights[last];
            fill(across(layout.tops[rows.start], bottom), rgb(LANDS_COLOR))
                .corner_radii(px(SIDEBAR_ROW_RADIUS * scale))
        });
        let lit = lit.map(|mut lit| {
            lit.background = gpui::Hsla::from(rgb(LANDS_COLOR)).opacity(0.18).into();
            lit
        });
        let line = marks.line.map(|index| {
            // In the gap between two rows; inside the list above the first one, as in Classic.
            let y = match layout.tops.get(index) {
                Some(top) => (top - 3.0).max(0.0),
                None => layout.height - SESSION_SPACING,
            };
            fill(across(y, y + 2.0), rgb(LANDS_COLOR))
        });
        lit.into_iter().chain(line).collect()
    }

    /// Redraws once a second while a chat on screen counts its agent's time.
    fn keep_flow_timers_ticking(&mut self, counting: bool, cx: &mut gpui::Context<Self>) {
        if !counting {
            self.native_sidebar.flow.tick = None;
            return;
        }
        if self.native_sidebar.flow.tick.is_some() {
            return;
        }
        self.native_sidebar.flow.tick = Some(cx.spawn(async move |app, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_secs(1))
                .await;
            let _ = app.update(cx, |app, cx| {
                app.native_sidebar.flow.tick = None;
                // Not while the islands slide: the time can wait.
                if app.islands_sliding(cx) {
                    app.keep_flow_timers_ticking(true, cx);
                } else {
                    app.notify_native_sidebar(cx);
                }
            });
        }));
    }
}

struct BuiltRows {
    marks: Vec<gpui::PaintQuad>,
    rows: Vec<(Bounds<gpui::Pixels>, AnyElement)>,
    hover: SessionHoverProbes,
}

fn counts_time(row: &FlowRow) -> bool {
    matches!(row, FlowRow::Chat(chat) if chat.chat.row.timing.working_started_ms.is_some())
}

/// The part of a row its fold shows now.
fn clipped(
    row: AnyElement,
    layout: &FlowLayout,
    index: usize,
    clip: Clip,
    scale: f32,
) -> AnyElement {
    let whole = layout.heights[index] + SESSION_SPACING;
    let shown = (clip.bottom - layout.tops[index]).clamp(0.0, whole);
    div()
        .w_full()
        .h(px(shown * scale))
        .opacity(clip.opacity)
        .when(shown < whole, |part| part.overflow_hidden())
        .child(
            div()
                .w_full()
                .h(px(whole * scale))
                .flex_shrink_0()
                .child(row),
        )
        .into_any_element()
}
