use crate::GhostexGpuiApp;
use ghostex_gx_core::{OrderKind, SessionPlaceLands};
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, Bounds, Context, DragMoveEvent, InteractiveElement, IntoElement, ParentElement,
    Pixels, Point, Render, Styled, Window, div, px,
};
use serde_json::{Value, json};

#[derive(Clone)]
pub(crate) struct SidebarDrag {
    pub(crate) kind: &'static str,
    pub(crate) id: String,
    pub(crate) title: String,
    pub(crate) scale: f32,
    pub(crate) preview: SidebarDragPreview,
    /// Set while the pointer is over a pane that refuses this drag
    /// (`session_pane_placement.rs`); shared by the drag's value and its preview, which fades.
    pub(crate) refused: std::rc::Rc<std::cell::Cell<bool>>,
    /// What a drop here does, in words under the dragged row; shared like `refused`.
    pub(crate) hint: std::rc::Rc<std::cell::RefCell<Option<gpui::SharedString>>>,
    /// A session row that only drags onto the Agents panes: the sidebar takes no drop of it (no
    /// reorder line, no move), because the row has no place in this computer's list to move to
    /// (a session of another machine's project).
    pub(crate) panes_only: bool,
    /// The selected rows that go along, the dragged one among them, in the list's order; empty
    /// when it goes alone (selection_drag.rs).
    pub(crate) selection: std::rc::Rc<[String]>,
}

/// How strongly the dragged row shows while it is over a pane that cannot take it.
const REFUSED_PREVIEW_OPACITY: f32 = 0.45;

#[derive(Clone)]
pub(crate) enum SidebarDragPreview {
    Space(super::space_drag::SpaceDragPreview),
    Row(super::row_drag::RowDragPreview),
}

impl Render for SidebarDrag {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let hint = self.hint.borrow().clone();
        let preview = match &self.preview {
            SidebarDragPreview::Space(space) => space.render(self.scale, window),
            SidebarDragPreview::Row(row) => row.render(&self.title, hint.is_some(), window),
        };
        let refused = self.refused.get();
        div()
            .when(refused, |wrapper| wrapper.opacity(REFUSED_PREVIEW_OPACITY))
            .child(preview)
            .children(hint.map(|hint| super::row_drag::drop_hint(hint, self.scale)))
    }
}

/// How much of a header, at its top and at its bottom, means the place beside it for a chat.
const HEADER_EDGE: f32 = 0.25;

/// The space under a project's or a lane's block, and under a Group's (`block_gap`).
pub(super) const GROUP_GAP: &str = "group-gap";
pub(super) const COLLECTION_GAP: &str = "collection-gap";

/// The space of `height` that a block leaves under it, where a chat is dropped to stand on its own.
/// It starts in the padding under the block's last row, so it is drawn over the block's own content.
/// The block is `relative`.
pub(super) fn block_gap(
    kind: &'static str,
    id: &str,
    height: f32,
    scale: f32,
    cx: &mut Context<GhostexGpuiApp>,
) -> AnyElement {
    div()
        .absolute()
        .left_0()
        .right_0()
        .bottom(px(-height * scale))
        .h(px((height + 4.0) * scale))
        .child(
            div()
                .size_full()
                .sidebar_drop_target(kind, id.to_string(), None, cx),
        )
        .into_any_element()
}

impl GhostexGpuiApp {
    pub(crate) fn update_native_sidebar_drop(
        &mut self,
        event: &DragMoveEvent<SidebarDrag>,
        target_kind: &str,
        target_id: &str,
        group_id: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        // GPUI tells every row of every move, and only a Space's tile wants to know that the
        // pointer is elsewhere (`hold_over_space`).
        if target_kind != "space" && !event.bounds.contains(&event.event.position) {
            return;
        }
        let source = event.drag(cx).clone();
        self.resolve_native_sidebar_drop(
            &source,
            event.event.position,
            event.bounds,
            target_kind,
            target_id,
            group_id,
            cx,
        );
    }

    fn resolve_native_sidebar_drop(
        &mut self,
        source: &SidebarDrag,
        position: Point<Pixels>,
        bounds: Bounds<Pixels>,
        target_kind: &str,
        target_id: &str,
        group_id: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        if target_kind == "space" {
            self.hold_over_space(source, target_id, bounds.contains(&position), cx);
        }
        // CDXC:Sidebar 2026-09-17 WHY:
        // GPUI broadcasts drag moves even outside a target. Only the row under the pointer may choose the drop command; otherwise later rows overwrite it.
        if !bounds.contains(&position)
            || (!matches!(target_kind, "space" | "space-row")
                && !self.native_sidebar.scroll.bounds().contains(&position))
        {
            return;
        }
        if target_kind == "space-row" && source.kind != "space" {
            return;
        }
        *source.hint.borrow_mut() = None;
        if source.panes_only {
            self.set_native_sidebar_drop(None, cx);
            return;
        }
        // Under a block only a chat gets a place of its own; a project keeps the one aimed at last.
        if source.kind != "session" && matches!(target_kind, GROUP_GAP | COLLECTION_GAP) {
            return;
        }
        if source.kind == "space" && matches!(target_kind, "space" | "space-row") {
            let SidebarDragPreview::Space(space) = &source.preview else {
                return;
            };
            let command = space.drop_command(
                &source.id,
                target_kind,
                target_id,
                position,
                bounds,
                source.scale,
            );
            self.set_native_sidebar_drop(command, cx);
            return;
        }
        if source.kind == target_kind && source.id == target_id {
            self.set_native_sidebar_drop(None, cx);
            return;
        }
        let pointer_y = position.y;
        let after = if target_kind == "space" {
            position.x > bounds.center().x
        } else {
            position.y > bounds.center().y
        };
        let position = if after { "after" } else { "before" };
        // A pinned Unified card takes only another pinned card of its list (unified/pinned_drag.rs).
        if target_kind == super::unified::pinned_drag::PINNED_TARGET {
            let command = (source.kind == "session")
                .then(|| {
                    self.unified_pinned_drop_command(
                        &source.id,
                        target_id,
                        group_id.unwrap_or_default(),
                        position,
                    )
                })
                .flatten();
            self.set_native_sidebar_drop(command, cx);
            return;
        }
        if source.kind == "session" && !source.selection.is_empty() {
            let down = super::selection_drag::down_in(bounds, pointer_y);
            let command = self.native_sidebar_selection_command(source, |id| {
                self.native_sidebar_section_move_command(
                    id,
                    target_kind,
                    target_id,
                    group_id,
                    position,
                )
                .or_else(|| {
                    self.native_sidebar_session_move_command(
                        id,
                        target_kind,
                        target_id,
                        group_id,
                        position,
                        down,
                    )
                })
            });
            self.set_native_sidebar_session_drop(command, source, cx);
            return;
        }
        // A session aimed at another section of its project moves there (section_move.rs); a
        // section heading takes nothing else.
        if source.kind == "session"
            && matches!(target_kind, "section" | "session")
            && let Some(command) = self.native_sidebar_section_move_command(
                &source.id,
                target_kind,
                target_id,
                group_id,
                position,
            )
        {
            self.set_native_sidebar_session_drop(Some(command), source, cx);
            return;
        }
        // A project or collection over the rows under a project's header aims at the slot next to
        // that project (gx-core `project_body_drop_command`).
        if matches!(source.kind, "group" | "collection")
            && matches!(target_kind, "session" | "section" | "session-group")
        {
            let group_id = match target_kind {
                "session-group" => Some(target_id),
                _ => group_id,
            };
            let command = group_id
                .and_then(|group_id| {
                    self.gx_store_project_body_drop_command(source.kind, &source.id, group_id)
                })
                .and_then(|command| {
                    self.resolve_native_sidebar_drop_landing(command, |app, command| {
                        app.with_native_sidebar_project_drop_landing(command)
                    })
                });
            self.set_native_sidebar_drop(command, cx);
            return;
        }
        if target_kind == "section" && source.kind != "session" {
            self.set_native_sidebar_drop(None, cx);
            return;
        }
        if source.kind == "session" {
            let down = super::selection_drag::down_in(bounds, pointer_y);
            let command = self.native_sidebar_session_move_command(
                &source.id,
                target_kind,
                target_id,
                group_id,
                position,
                down,
            );
            self.set_native_sidebar_session_drop(command, source, cx);
            return;
        }
        // The empty list space under the last block: after the list's last row (gx-core
        // `project_list_end_drop_command`).
        if target_kind == "ungroup" && matches!(source.kind, "group" | "collection") {
            let command = self
                .gx_store_project_list_end_drop_command(source.kind, &source.id)
                .and_then(|command| {
                    self.resolve_native_sidebar_drop_landing(command, |app, command| {
                        app.with_native_sidebar_project_drop_landing(command)
                    })
                });
            self.set_native_sidebar_drop(command, cx);
            return;
        }
        let command = if target_kind == "space"
            && matches!(source.kind, "group" | "collection")
            // Home takes GBots and no projects (CDXC:Spaces 2026-12-24 in gx-core home_space.rs).
            && (target_id != ghostex_gx_core::HOME_SPACE_ID
                || self.native_sidebar.listed().is_some_and(|snapshot| {
                    let mut groups = snapshot.groups.iter();
                    groups.any(|it| it.group_id == source.id && it.is_gbot())
                }))
            // Bots belong to no Space (gx-core `assemble`), so a Space tile takes no bot.
            && !self
                .native_sidebar
                .snapshot
                .as_ref()
                .is_some_and(|snapshot| snapshot.bots_mode)
        {
            json!({"type": "moveToSpace", "sourceKind": source.kind, "sourceId": source.id, "spaceId": target_id})
        } else if source.kind == "group" && matches!(target_kind, "collection" | "ungroup") {
            json!({"type": "moveToCollection", "sourceKind": source.kind, "sourceId": source.id, "collectionId": if target_kind == "collection" { Some(target_id) } else { None }})
        } else if source.kind == "collection" && matches!(target_kind, "group" | "collection") {
            json!({"type": "moveCollection", "sourceId": source.id, "targetKind": target_kind, "targetId": target_id, "position": position})
        } else if source.kind == target_kind {
            match target_kind {
                "group" => {
                    json!({"type": "moveGroup", "groupId": source.id, "targetGroupId": target_id, "position": position})
                }
                _ => return,
            }
        } else {
            self.set_native_sidebar_drop(None, cx);
            return;
        };
        let command = if matches!(
            command["type"].as_str(),
            Some("moveGroup" | "moveCollection" | "moveToCollection")
        ) {
            self.resolve_native_sidebar_drop_landing(command, |app, command| {
                app.with_native_sidebar_project_drop_landing(command)
            })
        } else if command["type"] == "moveToSpace" {
            // The Space button lights up (`native_sidebar_space_drop_target`) only when the drop
            // changes the project's Space; the release still files it at the front as before.
            self.resolve_native_sidebar_drop_landing(command, |app, mut command| {
                command["changesSpace"] = json!(app.gx_store_move_to_space_changes_space(&command));
                Some(command)
            })
        } else {
            Some(command)
        };
        self.set_native_sidebar_drop(command, cx);
    }

    /// What dropping one session here asks for, a move to another section of its project aside
    /// (section_move.rs). `down` is how far down the target the pointer is, from 0 to 1.
    fn native_sidebar_session_move_command(
        &self,
        session_id: &str,
        target_kind: &str,
        target_id: &str,
        group_id: Option<&str>,
        position: &str,
        down: f32,
    ) -> Option<Value> {
        match target_kind {
            // A heading of another group takes no section move from this row, but it is still
            // that group: the drop puts the chat with another project (gx-core
            // `check_session_place`) or moves it into its own project's other group, a session
            // group or the project's list (gx-core `heading_takes_row_into_group`).
            "section" => group_id.map(|group_id| {
                json!({"type": "moveSession", "sessionId": session_id, "groupId": group_id, "position": "before", "overHeading": true, "headingSection": target_id})
            }),
            "session" => Some(
                json!({"type": "moveSession", "sessionId": session_id, "groupId": group_id, "targetSessionId": target_id, "position": position}),
            ),
            "group" | "session-group" | "collection" => {
                let zone = (target_kind != "session-group")
                    .then(|| self.native_sidebar_edge_zone(target_kind, target_id, down))
                    .flatten();
                // Between the projects of a Group there is no line of its own to be had.
                (zone.is_some() || target_kind != "collection").then(|| {
                    json!({"type": "moveSession", "sessionId": session_id, "groupId": target_id, "position": "before", "zone": zone})
                })
            }
            GROUP_GAP | COLLECTION_GAP => Some(
                json!({"type": "moveSession", "sessionId": session_id, "groupId": target_id, "position": "after", "zone": ghostex_gx_core::SESSION_DROP_ZONE_BELOW}),
            ),
            // CDXC:Sidebar 2026-12-24 WHY:
            // The empty list space under the last block gives a chat a line of its own at the end of the list (the user's decision in gx-core sidebar_drag/session_place.rs). Until then it was the last block's, so a session dropped below an empty session group joined that one; its header takes it.
            "ungroup" => Some(
                json!({"type": "moveSession", "sessionId": session_id, "groupId": "", "position": "after", "zone": ghostex_gx_core::SESSION_DROP_ZONE_LIST_END}),
            ),
            _ => None,
        }
    }

    /// The place above or below a header the pointer is at the edge of, `down` it from 0 to 1. Below
    /// an open one comes what it holds.
    fn native_sidebar_edge_zone(&self, kind: &str, id: &str, down: f32) -> Option<&'static str> {
        let listed = self.native_sidebar.listed()?;
        let folded = match kind {
            "collection" => {
                let mut collections = listed.collections.iter();
                collections.any(|known| known.collection_id == id && known.collapsed)
            }
            _ => {
                let mut groups = listed.groups.iter();
                groups.any(|group| group.group_id == id && group.collapsed)
            }
        };
        if down < HEADER_EDGE {
            return Some(ghostex_gx_core::SESSION_DROP_ZONE_ABOVE);
        }
        (folded && down > 1.0 - HEADER_EDGE).then_some(ghostex_gx_core::SESSION_DROP_ZONE_BELOW)
    }

    /// `land` for this target, or what it answered the last time the pointer was over it.
    fn resolve_native_sidebar_drop_landing(
        &mut self,
        command: Value,
        land: impl FnOnce(&mut Self, Value) -> Option<Value>,
    ) -> Option<Value> {
        if let Some((target, resolved)) = &self.native_sidebar.drop_memo
            && *target == command
        {
            return resolved.clone();
        }
        let resolved = land(self, command.clone());
        self.native_sidebar.drop_memo = Some((command, resolved.clone()));
        resolved
    }

    /// A project or collection drop with the place its row lands, from the same plan the drop
    /// performs (gx-core `sidebar_drag/project_drop.rs`); `None` for a drop that does nothing.
    fn with_native_sidebar_project_drop_landing(&mut self, command: Value) -> Option<Value> {
        let (mut command, landing) = self.gx_store_preview_project_drop(&command)?;
        if landing.unchanged {
            return None;
        }
        let row = |row: Option<ghostex_gx_core::ProjectDropRow>| {
            row.map(|row| json!({"kind": row.kind, "id": row.id}))
        };
        command["landing"] = json!({
            "collectionId": landing.collection_id,
            "after": row(landing.after),
            "before": row(landing.before),
        });
        Some(command)
    }

    /// Where a project or collection drop's line is drawn on this row's block: above the row the
    /// dropped one lands right before, or below the one it lands right after when it becomes the
    /// last among its siblings. `first` is the line above the list's first row.
    ///
    /// CDXC:Sidebar 2026-10-06 WHY:
    /// The line sits in the gap above the row it is drawn before, but the list's first row has no gap above it, so the scroll view clipped the line and a project dragged to the top of the list showed no line. That line is drawn on the first row's top edge instead.
    pub(crate) fn native_sidebar_project_drop_line(
        &self,
        kind: &str,
        id: &str,
    ) -> Option<&'static str> {
        let landing = self.native_sidebar.drop_command.as_ref()?.get("landing")?;
        let names = |row: &Value| row["kind"] == kind && row["id"] == id;
        if names(&landing["before"]) {
            let first = landing["after"].is_null() && landing["collectionId"].is_null();
            return Some(if first { "first" } else { "before" });
        }
        (landing["before"].is_null() && names(&landing["after"])).then_some("after")
    }

    /// A session drop and the line it draws, both from the store's one plan (gx-core
    /// `sidebar_drag/session_drop.rs`): the line goes where the row will land, and a drop that is
    /// refused or moves nothing keeps no command, so it draws nothing and releasing does nothing.
    fn set_native_sidebar_session_drop(
        &mut self,
        command: Option<Value>,
        source: &SidebarDrag,
        cx: &mut Context<Self>,
    ) {
        let command = command.and_then(|command| {
            self.resolve_native_sidebar_drop_landing(command, |app, command| {
                match command["type"] == super::selection_drag::SELECTION_COMMAND {
                    true => app.with_native_sidebar_selection_landing(command),
                    false => app.with_native_sidebar_session_drop_landing(command),
                }
            })
        });
        let own_line = command.as_ref();
        let own_line = own_line.is_some_and(|command| command["place"]["ownLine"] == true);
        let stays = command
            .as_ref()
            .and_then(|command| command["stays"].as_str());
        *source.hint.borrow_mut() = match stays {
            Some(stays) => Some(stays.to_owned().into()),
            None => own_line.then(|| match source.selection.is_empty() {
                true => ghostex_i18n::tr("Its own line").into(),
                false => "Lines of their own".into(),
            }),
        };
        self.set_native_sidebar_drop(command, cx);
    }

    fn with_native_sidebar_session_drop_landing(&mut self, mut command: Value) -> Option<Value> {
        {
            let session_id = command["sessionId"].as_str()?;
            let target = command["targetSessionId"].as_str();
            if self.is_native_sidebar_row_out_of_reach(session_id)
                || target.is_some_and(|id| self.is_native_sidebar_row_out_of_reach(id))
            {
                return None;
            }
            // The planned command, which may aim at a coordinator instead of the hovered thread,
            // is the one the drop performs.
            let drop = self.gx_store_plan_sidebar_session_drop(&command)?;
            // With another project the chat takes the place its section's order gives it, so the
            // header it goes to lights up (`native_sidebar_group_drop_target`); on its own it
            // stands where the line is, as a project does.
            if let Some(place) = &drop.place {
                let (place, landing) = self.native_sidebar_place_landing(place)?;
                command["place"] = place;
                if let Some(landing) = landing {
                    command["landing"] = landing;
                }
                return Some(command);
            }
            let landing = drop.landing?;
            if landing.unchanged {
                return None;
            }
            let landing = Self::native_sidebar_row_landing(&landing, &drop.messages);
            command = drop.command;
            command["landing"] = landing;
            Some(command)
        }
    }

    /// Whether the row's computer can't be reached, so that it takes part in no drop.
    pub(super) fn is_native_sidebar_row_out_of_reach(&self, session_id: &str) -> bool {
        self.native_sidebar.listed().is_some_and(|snapshot| {
            snapshot.groups.iter().any(|group| {
                group.sessions.iter().any(|session| {
                    session.session_id == session_id && group.is_out_of_reach(session)
                })
            })
        })
    }

    /// `place` and `landing` of a drop that gives chats another place: the header that lights up,
    /// or the line. `None` when the project's computer can't be reached.
    pub(super) fn native_sidebar_place_landing(
        &self,
        place: &ghostex_gx_core::SessionPlace,
    ) -> Option<(Value, Option<Value>)> {
        let own_line = json!({ "ownLine": true });
        Some(match &place.lands {
            SessionPlaceLands::On(group_id) => {
                let stale = self.native_sidebar.listed().is_some_and(|snapshot| {
                    let mut groups = snapshot.groups.iter();
                    groups.any(|group| group.is_stale && group.group_id == *group_id)
                });
                if stale {
                    return None;
                }
                (json!({ "groupId": group_id }), None)
            }
            SessionPlaceLands::Beside { item, below } => {
                let kind = match item.kind {
                    OrderKind::Collection => "collection",
                    OrderKind::Project => "group",
                };
                let side = if *below { "after" } else { "before" };
                let landing = json!({ side: { "kind": kind, "id": item.id } });
                (own_line, Some(landing))
            }
            SessionPlaceLands::Alone => (own_line, None),
        })
    }

    pub(super) fn native_sidebar_row_landing(
        landing: &ghostex_gx_core::DropLanding,
        messages: &[Value],
    ) -> Value {
        let joins_group = messages
            .iter()
            .any(|message| message["type"] == "moveSessionToGroup");
        json!({
            "groupId": landing.group_id,
            "section": landing.section,
            "afterSessionId": landing.after_session_id,
            "beforeSessionId": landing.before_session_id,
            "joinsGroup": joins_group,
        })
    }

    /// Where a session drop's line is drawn on this row: above the row the dropped one lands right
    /// before, or below the one it lands right after when it becomes the last of its section.
    pub(crate) fn native_sidebar_session_drop_line(
        &self,
        session_id: &str,
    ) -> Option<&'static str> {
        let landing = self.native_sidebar.drop_command.as_ref()?.get("landing")?;
        let before = landing["beforeSessionId"].as_str();
        if before == Some(session_id) {
            return Some("before");
        }
        (before.is_none() && landing["afterSessionId"].as_str() == Some(session_id))
            .then_some("after")
    }

    /// Whether a project or folder drag would move into this Space, or a chat held over it opens it,
    /// for its button's highlight.
    pub(crate) fn native_sidebar_space_drop_target(&self, space_id: &str) -> bool {
        self.native_sidebar
            .drop_command
            .as_ref()
            .is_some_and(|command| {
                command["type"] == "moveToSpace"
                    && command["spaceId"] == space_id
                    && command["changesSpace"] == true
            })
            || self.is_held_over_space(space_id)
    }

    /// Whether a session drag would move the row into this group from another one, for the
    /// header's highlight (drop_lines.rs).
    ///
    /// CDXC:Sidebar 2026-10-23 WHY:
    /// The drop line is drawn on session rows only, so a session aimed at an empty group (or at a collapsed one) showed nothing until it was released. The header lights up instead, like a section heading does for a section drop; it is read from the same plan as the line, so the two cannot disagree.
    pub(crate) fn native_sidebar_group_drop_target(&self, group_id: &str) -> bool {
        let Some(command) = self.native_sidebar.drop_command.as_ref() else {
            return false;
        };
        if let Some(place) = command.get("place") {
            return place["groupId"] == group_id;
        }
        command
            .get("landing")
            .is_some_and(|landing| landing["joinsGroup"] == true && landing["groupId"] == group_id)
    }

    /// CDXC:Sidebar 2026-09-22 WHY:
    /// The drop line is drawn in the gap between two rows, which is where a user aiming "between" them releases, and a release there is over no row, so no row's drop ran and the drag moved nothing while the line was still showing. The sidebar itself takes those releases and performs the drop the line shows; a row under the pointer still answers first. The line goes away once the pointer leaves the sidebar, so a release elsewhere drops nothing.
    pub(crate) fn clear_native_sidebar_drop_outside(
        &mut self,
        event: &DragMoveEvent<SidebarDrag>,
        cx: &mut Context<Self>,
    ) {
        if !event.bounds.contains(&event.event.position)
            && self.native_sidebar.drop_command.is_some()
        {
            *event.drag(cx).hint.borrow_mut() = None;
            self.set_native_sidebar_drop(None, cx);
        }
    }

    pub(crate) fn finish_native_sidebar_drop(&mut self, cx: &mut Context<Self>) {
        if let Some(mut command) = self.native_sidebar.drop_command.take() {
            // After the mouse handler: what is taken in first can need the window it runs in.
            let app = cx.weak_entity();
            cx.defer(move |cx| {
                let _ = app.update(cx, |app, cx| {
                    #[cfg(not(ghostex_web))]
                    app.gx_store_take_in_waiting(cx);
                    app.aim_drop_beside_closed_row(&mut command);
                    app.perform_native_sidebar_drop(command, cx);
                });
            });
        }
        // A row drag that crossed an Agents pane hid the pane surfaces for its drop zones; a drop
        // back in the sidebar is the release the window root never sees.
        self.finish_workspace_tab_drag(cx);
        cx.notify();
    }

    /// The row a drop aims at can have closed during the drag, which shows only once the drop has
    /// taken in what waited (gx_store/drag_rest.rs): a neighbour of the drop line takes its place.
    fn aim_drop_beside_closed_row(&self, command: &mut Value) {
        let listed = |id: &str| {
            ghostex_gx_core::SessionKey::parse_sidebar_session_id(id)
                .is_some_and(|key| self.gx_store.core.presentation().session(&key).is_some())
        };
        if command["targetSessionId"].as_str().is_none_or(listed) {
            return;
        }
        let beside = [("afterSessionId", "after"), ("beforeSessionId", "before")];
        let beside = beside.into_iter().find_map(|(key, position)| {
            let id = command["landing"][key].as_str().filter(|id| listed(id))?;
            Some((id.to_string(), position))
        });
        if let Some((id, position)) = beside {
            command["targetSessionId"] = json!(id);
            command["position"] = json!(position);
        }
    }

    fn perform_native_sidebar_drop(&mut self, command: Value, cx: &mut Context<Self>) {
        if command["type"] == super::selection_drag::SELECTION_COMMAND {
            self.finish_native_sidebar_selection_drop(&command, cx);
        } else if command.get("place").is_some() {
            self.gx_store_drop_chat_in_place(&command, cx);
        } else if Self::is_unified_pinned_drop(&command) {
            self.finish_unified_pinned_drop(&command, cx);
        } else if command["pinnedReorder"] == true {
            // A pinned row among the drawn Pinned rows (gx-core sidebar_drag/pinned_order.rs):
            // performed from the drop plan's own pin calls, like a section move.
            self.move_native_sidebar_session_to_section(&command, cx);
        } else if command["type"] == "moveSessionToSection" {
            self.move_native_sidebar_session_to_section(&command, cx);
        } else {
            self.dispatch_native_sidebar_ui(command, cx);
        }
        cx.notify();
    }

    pub(crate) fn native_sidebar_drop_position(&self, key: &str, id: &str) -> Option<&str> {
        let command = self.native_sidebar.drop_command.as_ref()?;
        (command.get(key)?.as_str()? == id)
            .then(|| command.get("position").and_then(Value::as_str))
            .flatten()
    }
}

pub(super) trait SidebarDropTarget:
    ParentElement + InteractiveElement + Styled + Sized
{
    fn sidebar_drop_target(
        self,
        kind: &'static str,
        id: String,
        group: Option<String>,
        cx: &mut Context<GhostexGpuiApp>,
    ) -> Self {
        let bounds = std::rc::Rc::new(std::cell::Cell::new(Bounds::default()));
        let painted_bounds = bounds.clone();
        let move_id = id.clone();
        let move_group = group.clone();
        self.relative()
            .child(
                gpui::canvas(
                    move |bounds, _, _| painted_bounds.set(bounds),
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .on_drag_move::<SidebarDrag>(cx.listener(move |app, event, _, cx| {
                app.update_native_sidebar_drop(event, kind, &move_id, move_group.as_deref(), cx);
            }))
            .on_drop::<SidebarDrag>(cx.listener(move |app, source, window, cx| {
                // Resolve again at release: a fast drag can cross its start threshold on the final move before mouse-up.
                app.native_sidebar.drop_command = None;
                app.native_sidebar.drop_memo = None;
                app.resolve_native_sidebar_drop(
                    source,
                    window.mouse_position(),
                    bounds.get(),
                    kind,
                    &id,
                    group.as_deref(),
                    cx,
                );
                app.finish_native_sidebar_drop(cx);
            }))
    }
}
impl<T: ParentElement + InteractiveElement + Styled> SidebarDropTarget for T {}
