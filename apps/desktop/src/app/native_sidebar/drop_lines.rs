//! The line that shows where a drag lands between two rows, and the tint of the project header it
//! joins, drawn over the sidebar.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Bounds, ContentMask, Context, IntoElement, ParentElement as _, Pixels, Styled as _,
    Window, canvas, deferred, div, fill, point, px, rgb, size,
};
use serde_json::Value;

use crate::GhostexGpuiApp;

/// What a line can stand beside, or what a drop tints.
#[derive(Clone)]
pub(super) enum LineRow {
    Session(String),
    /// A project's or a session group's header, or the copy of it that stays at the top of the list.
    Header {
        group: String,
        pinned: bool,
    },
    /// A project's or a collection's whole block, by the kind its drag has.
    Block(&'static str, String),
    UnifiedCard(String),
}

struct Place {
    row: LineRow,
    bounds: Bounds<Pixels>,
    /// What shows of the list there.
    mask: ContentMask<Pixels>,
    scale: f32,
}

/// Where the rows are that a line can stand beside or a drop tints, noted by each picture of the
/// sidebar during a drag.
///
/// CDXC:Sidebar 2026-12-28 WHY:
/// The line moves to another row up to forty times a second while a row is dragged down the list. Each row drew its own line, so every move of it built and laid out the whole sidebar again, which took longer than a picture may take. Now the rows only note where they are, and the line is painted over the sidebar, whose last picture stays. The header a drop joins is tinted the same way: a drag over folded projects lights up and lets go of one after the other.
#[derive(Clone, Default)]
pub(crate) struct DropLines {
    places: Rc<RefCell<Vec<Place>>>,
    /// Where the project header that stays at the top of the list ends: rows go under it.
    header: Cell<Option<Pixels>>,
}

impl DropLines {
    /// The rows note themselves again as the sidebar is laid out.
    pub(super) fn begin_frame(&self) {
        self.places.borrow_mut().clear();
        self.header.set(None);
    }

    pub(super) fn note_header(&self, bottom: Pixels) {
        self.header.set(Some(bottom));
    }

    /// Notes the box this is a child of, which is `relative`. `left` and `right` are how far the
    /// line ends inside (positive) or outside (negative) its edges.
    pub(super) fn note(&self, row: LineRow, scale: f32, left: f32, right: f32) -> AnyElement {
        let places = self.places.clone();
        canvas(
            move |bounds, window, _| {
                places.borrow_mut().push(Place {
                    row,
                    bounds,
                    mask: window.content_mask(),
                    scale,
                });
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .bottom_0()
        .left(px(left * scale))
        .right(px(right * scale))
        .into_any_element()
    }
}

impl GhostexGpuiApp {
    /// The sidebar with the drop line and the tint over it.
    pub(super) fn under_native_drop_line(
        &self,
        sidebar: AnyElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let app = cx.entity();
        div()
            .relative()
            .size_full()
            .child(sidebar)
            .when(cx.has_active_drag(), |column| {
                let marks = canvas(
                    |_, _, _| {},
                    move |_, _, window, cx| app.read(cx).paint_native_drop_line(window),
                );
                // Over the header that stays at the top of the list too (5, sticky.rs).
                column.child(deferred(marks.absolute().inset_0()).with_priority(6))
            })
            .into_any_element()
    }

    fn paint_native_drop_line(&self, window: &mut Window) {
        if self.native_sidebar.drop_command.is_none() {
            return;
        }
        let lines = &self.native_sidebar.drop_lines;
        for place in lines.places.borrow().iter() {
            let mut mask = place.mask.clone();
            let stays_on_top = matches!(place.row, LineRow::Header { pinned: true, .. });
            if let Some(header) = lines.header.get().filter(|_| !stays_on_top) {
                let list = Bounds::from_corners(
                    point(mask.bounds.left(), header),
                    mask.bounds.bottom_right(),
                );
                mask.bounds = mask.bounds.intersect(&list);
            }
            let position = match &place.row {
                LineRow::Header { group, .. } => {
                    if self.native_sidebar_group_drop_target(group) {
                        let radius = px(super::appearance::SIDEBAR_ROW_RADIUS * place.scale);
                        let tint = fill(place.bounds, super::sections::drop_tint());
                        window.with_content_mask(Some(mask), |window| {
                            window.paint_quad(tint.corner_radii(radius));
                        });
                    }
                    continue;
                }
                LineRow::Session(id) => self.native_sidebar_session_drop_line(id),
                LineRow::Block(kind, id) => self.native_sidebar_project_drop_line(kind, id),
                LineRow::UnifiedCard(id) => self.unified_pinned_drop_line(id),
            };
            let Some(position) = position else {
                continue;
            };
            let row = place.bounds;
            let top = match position {
                "after" => row.bottom() + px(place.scale),
                "first" => row.top(),
                _ => row.top() - px(3.0 * place.scale),
            };
            let line = Bounds::new(
                point(row.left(), top),
                size(row.size.width, px(2.0 * place.scale)),
            );
            window.with_content_mask(Some(mask), |window| {
                window.paint_quad(fill(line, rgb(0x60a5fa)));
            });
        }
    }

    /// Takes what a release here would do. Only what the sidebar draws of it itself, the section,
    /// collection or Space it lights up, builds the sidebar again; the line and a project header's
    /// tint are drawn over it with the picture every move of a drag asks for.
    pub(super) fn set_native_sidebar_drop(
        &mut self,
        command: Option<Value>,
        cx: &mut Context<Self>,
    ) {
        let before = std::mem::replace(&mut self.native_sidebar.drop_command, command);
        if lit_by_drop(before.as_ref()) != lit_by_drop(self.native_sidebar.drop_command.as_ref()) {
            self.notify_native_sidebar(cx);
        }
    }
}

/// Everything the sidebar's own rows read of a drop: the section it lands in, the collection it
/// joins, and the Space it goes to or, for a Space, its new place.
fn lit_by_drop(command: Option<&Value>) -> [&Value; 7] {
    let command = command.unwrap_or(&Value::Null);
    let landing = &command["landing"];
    let when = |holds: bool, value| if holds { value } else { &Value::Null };
    let in_section = command["type"] == "moveSessionToSection"
        || command["type"] == super::selection_drag::SELECTION_COMMAND;
    [
        when(in_section, &landing["groupId"]),
        when(in_section, &landing["section"]),
        &command["collectionId"],
        &command["spaceId"],
        &command["changesSpace"],
        &command["targetSpaceId"],
        when(!command["targetSpaceId"].is_null(), &command["position"]),
    ]
}
