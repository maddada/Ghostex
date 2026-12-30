//! The board as a list beside the chat: its place, header, groups and rows.

use super::work_cards::DOCK_LIST_PAD;
use super::*;
use ghostex_gx_chat_core::extras::work_panel::{self, AGENT_FOLD};

impl NativeChatView {
    /// The docked board is on screen (its pill reads as pressed).
    pub(in crate::app::native_chat) fn coordinator_board_docked(&self) -> bool {
        self.board.docked
    }

    /// Decides this frame's dock; called before anything measures the transcript's width.
    pub(in crate::app::native_chat) fn sync_coordinator_board(
        &mut self,
        p: &ChatAppearance,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(focus) = self.board.focus.as_mut().filter(|focus| focus.open) {
            focus.open = false;
            self.open_board_for_focus(p, window, cx);
        }
        // A card menu outlives neither its card nor its board (its frosted window would stay up).
        let menu_lost = self.board.menu.as_ref().is_some_and(|menu| {
            self.board_menu_row(&menu.key).is_none()
                // The docked board, or the floating board or the columns, which are the chat's
                // menu windows (opened from their switch they carry no menu-toggle record).
                || !(self.board.open || self.option_menu.is_some())
        });
        if menu_lost {
            self.close_board_card_menu(cx);
        }
        self.sync_board_width(p);
        let fits = self.board_fits(p);
        let docked = self.board.open
            && fits
            && (self.board_value().is_some() || self.awaits_first_document())
            && self.maximized_window.is_none();
        if !docked {
            // Its edge is not drawn any more, so nothing would hear the end of a drag.
            self.board.width_drag = None;
        }
        if self.board.docked != docked {
            self.board.docked = docked;
            // The Inbox goes to the other place, where no pointer holds it yet (inbox_hold.rs).
            self.board.inbox_hold = None;
            self.list.remeasure();
            // As for Session details (`sync_session_details`): only the user's own opening and
            // closing slides.
            if self.board.drawn_open == Some(self.board.open) {
                self.board.motion.reset();
            }
        }
        self.board.drawn_open = Some(self.board.open);
        self.note_work_button(cx);
        if self.pane_hidden || fits != self.board.fits {
            self.board.fits = fits;
            self.board.motion.reset();
        }
        let frame = self.board.motion.sample(
            docked,
            self.board_width() * p.scale,
            0.0,
            cx.reduce_motion(),
            web_time::Instant::now(),
        );
        if frame.animating {
            window.request_animation_frame();
        }
    }

    /// The docked column, or `None` while the board is not docked.
    pub(in crate::app::native_chat) fn render_coordinator_board_dock(
        &mut self,
        p: &ChatAppearance,
        _cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let frame = self.board.motion.frame();
        self.board.dock_drawn_width = 0.0;
        if !self.board.docked && frame.extent <= 0.0 {
            return None;
        }
        if self.board_value().is_none() && !self.awaits_first_document() {
            return None;
        }
        let s = p.scale;
        self.board.dock_drawn_width = if frame.animating {
            frame.extent.max(0.0)
        } else {
            self.board_width() * s
        };
        let column = div()
            .flex_shrink_0()
            .w(px(self.board_width() * s))
            .h_full()
            .min_h_0()
            .child(gpui::AnyView::from(self.board_dock_host.clone()))
            .into_any_element();
        Some(if frame.animating {
            crate::app::panel_motion::clip_panel_horizontally(frame, true, column)
                .into_any_element()
        } else {
            column
        })
    }

    pub(super) fn render_coordinator_board_dock_body(
        &mut self,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let frame = self.board.motion.frame();
        if !self.board.docked && frame.extent <= 0.0 {
            return div().into_any_element();
        }
        if self.board_value().is_none() {
            return div().into_any_element();
        }
        let snapshot = self.snapshot.clone();
        let board = &snapshot["coordinatorBoard"];
        let p = ChatAppearance::current(&self.snapshot).on_window_glass(
            crate::app::helpers::window_glass_active_for(self.main_window),
        );
        let s = p.scale;
        // The Inbox comes first (work_cards/panel_inbox.rs), then the groups it does not list.
        let inbox = !board_has_title_row(board);
        let list_empty = !inbox || self.panel_inbox_empty();
        let sections = (inbox && !list_empty).then(|| self.panel_inbox(&p, cx));
        let groups_empty = docked_groups_empty(board);
        let opened = self.board.dock_opened.clone();
        let painted = self.board.panel_bounds.clone();
        let list = div()
            .id("chat-coordinator-board-dock-list")
            .size_full()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.board.scroll)
            .on_scroll(move |_, _, _| opened.scrolled_by_hand())
            .pt(px(if inbox { DOCK_LIST_PAD * s } else { 0.0 }))
            .pb(px(10.0 * s))
            .opacity(frame.opening_content_opacity() * frame.closing_content_opacity())
            .children(sections)
            .when(!list_empty && !groups_empty, |list| {
                list.child(
                    div()
                        .flex_shrink_0()
                        .h(px(1.0))
                        .mx(px(10.0 * s))
                        .my(px(6.0 * s))
                        .bg(p.border),
                )
            })
            .child(div().px(px(10.0 * s)).child(self.board_groups(
                board,
                BoardPlace::Docked,
                &self.board.scroll,
                &p,
                cx,
            )))
            .child(self.board.dock_opened.content_end(&self.board.scroll));
        div()
            .id("chat-coordinator-board-dock")
            .relative()
            .role(gpui::Role::Group)
            .aria_label(self.board_title())
            .size_full()
            .min_h_0()
            .flex()
            .flex_col()
            .border_l_1()
            .border_color(p.border)
            .when_some(
                (self.board.inbox_focus_handle.as_ref()).filter(|_| self.inbox_in_panel()),
                |column, handle| column.track_focus(handle),
            )
            // The column stands beside the chat's own element, whose keys (`composer_key_down`) never
            // hear the ones pressed in here.
            .capture_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                let on_rows = (this.board.inbox_focus_handle.as_ref())
                    .is_some_and(|handle| handle.is_focused(window));
                if on_rows && this.inbox_key_down(event, window, cx) {
                    cx.stop_propagation();
                    window.prevent_default();
                }
            }))
            .when_some(crate::app::helpers::art_reading_wash(), |column, wash| {
                column.bg(wash)
            })
            .when(self.under_workarea_header, |column| {
                column.pt(px(self.header_over_chat()))
            })
            .child(
                div()
                    .flex_shrink_0()
                    .px(px(10.0 * s))
                    .pt(px(8.0 * s))
                    .children(self.board_header(board, BoardPlace::Docked, &p, cx)),
            )
            .child(
                // While the pointer is on the list its Inbox rows hold their places (inbox_hold.rs).
                div()
                    .id("chat-coordinator-board-dock-hold")
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .when(inbox, |hold| {
                        hold.on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                            if !*hovered || this.inbox_in_panel() {
                                this.hold_inbox(*hovered, cx);
                            }
                        }))
                    })
                    .child(list)
                    .children(inbox.then(|| self.panel_inbox_new_pill(&p, cx)).flatten()),
            )
            .child(
                gpui::canvas(move |bounds, _, _| painted.set(bounds), |_, _, _, _| {})
                    .absolute()
                    .size_full(),
            )
            .child(self.board_width_edge(&p, cx))
            .into_any_element()
    }

    /// The floating card's content height, capped at most of the pane; its list scrolls.
    pub(in crate::app::native_chat) fn coordinator_board_menu_height(&self) -> Option<f32> {
        let board = self.board_value()?;
        let scale = ChatAppearance::current(&self.snapshot).scale;
        let pane = f32::from(self.bounds.get().size.height) / scale;
        let height = board_height_with(
            board,
            self.effective_board_group_open(AGENT_FOLD, &board["agentFold"]),
            |row| self.enrich_board_dock(row).0,
            |id, group| {
                let (rows, _, more, _) = self.effective_board_group_rows(id, group);
                (rows, more)
            },
        );
        Some(height.min((pane * 0.7).max(220.0)))
    }

    /// The floating card's body, drawn with this view's listeners.
    pub(in crate::app::native_chat) fn coordinator_board_menu_body(
        &mut self,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.board_value()?;
        let snapshot = self.snapshot.clone();
        let board = &snapshot["coordinatorBoard"];
        Some(
            div()
                .id("chat-coordinator-board-menu")
                .role(gpui::Role::Group)
                .aria_label(self.board_title())
                .size_full()
                .min_h_0()
                .flex()
                .flex_col()
                .children(self.board_header(board, BoardPlace::Floating, p, cx))
                .child(
                    div()
                        .id("chat-coordinator-board-menu-list")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .track_scroll(&self.board.menu_scroll)
                        // Room for the × badge over a card's top-right corner.
                        .px(px(10.0 * p.scale))
                        .pt(px(4.0 * p.scale))
                        .child(self.board_groups(
                            board,
                            BoardPlace::Floating,
                            &self.board.menu_scroll,
                            p,
                            cx,
                        )),
                )
                .into_any_element(),
        )
    }

    /// The board's top: the Work panel's top row (its Topic, and the × at the right end, with List
    /// View before it in the columns), and "Nothing open" (holding the list's view switch) when no
    /// group shows. Only an older gxserver's "Board", which no header button names, keeps its
    /// title row with the switch and the close button. The docked panel's top row is its Inbox's
    /// too: its name, its buttons, and the view switch (work_cards/panel_inbox.rs).
    ///
    /// CDXC:Coordinators 2026-12-07 DECISION:
    /// User: "please add a close button top right here" (the Work panel and Session details), and
    /// in the columns "add 2 buttons here right aligned ... [List View] [X (close button)]". The
    /// panel still has no icon or "Work" title (Q4867 B, 2026-11-25): the × and List View sit on
    /// the Topic's row. The list keeps its Columns switch at the end of the first group line;
    /// the columns lose theirs, since List View replaces it. Supersedes 2026-11-25's removal of
    /// the ×.
    pub(super) fn board_header(
        &self,
        board: &Value,
        place: BoardPlace,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let s = p.scale;
        if !board_has_title_row(board) {
            let columns = place == BoardPlace::Columns;
            let docked = place == BoardPlace::Docked;
            let mut trailing = Vec::new();
            if docked {
                trailing.extend(self.panel_inbox_buttons(p, cx));
                trailing.push(self.board_view_switch(place, p, cx));
            }
            if columns {
                trailing.push(self.board_list_view_button(p, cx));
            }
            trailing.push(self.panel_close_button(
                "chat-coordinator-board-close",
                p,
                cx,
                move |this, _, cx| this.close_work_panel_from_x(place, cx),
            ));
            let label = docked.then(|| self.panel_inbox_label(p));
            let topic = self.work_topic_row(board, label, trailing, p, cx);
            let empty = if docked {
                self.panel_inbox_empty() && docked_groups_empty(board)
            } else {
                board_groups_empty(board)
            };
            let nothing_open = empty.then(|| {
                div()
                    .flex_shrink_0()
                    .h(px(GROUP_HEIGHT * s))
                    .flex()
                    .items_center()
                    .gap(px(8.0 * s))
                    .px(px(4.0 * s))
                    .text_size(px(TITLE_SIZE * s))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(p.card_muted)
                            .child("Nothing open"),
                    )
                    .when(place == BoardPlace::Floating, |line| {
                        line.child(self.board_view_switch(place, p, cx))
                    })
            });
            if topic.is_none() && nothing_open.is_none() {
                return None;
            }
            return Some(
                div()
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .children(topic)
                    .children(nothing_open)
                    .into_any_element(),
            );
        }
        let columns = place == BoardPlace::Columns;
        let switch = self.board_view_switch(place, p, cx);
        let docked = place != BoardPlace::Floating;
        let close = docked.then(|| {
            div()
                .id("chat-coordinator-board-close")
                .role(gpui::Role::Button)
                .aria_label("Close the board")
                .flex_shrink_0()
                .size(px(20.0 * s))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(5.0 * s))
                .chat_cursor_pointer()
                .hover(|style| style.bg(p.foreground.opacity(0.06)))
                .child(
                    svg()
                        .path("titlebar/x.svg")
                        .size(px(12.0 * s))
                        .text_color(p.muted),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if columns {
                        this.close_pill_menu(cx);
                    } else {
                        this.board.open = false;
                    }
                    cx.notify();
                }))
                .into_any_element()
        });
        // Only the title: its groups count themselves below, so the header repeats no count. An
        // empty panel still says so.
        //
        // CDXC:Coordinators 2026-11-11 DECISION:
        // User, of the header reading "Work  18 in progress" over the "In progress 18" group:
        // "please remove this status here, no need". The dock's header and the Work pill keep
        // their counts.
        let note = if board["empty"] == true {
            "Nothing open"
        } else {
            ""
        };
        let row = div()
            .flex_shrink_0()
            .h(px(HEADER_HEIGHT * s))
            .flex()
            .items_center()
            .gap(px(8.0 * s))
            .px(px(4.0 * s))
            .text_size(px(TITLE_SIZE * s))
            .child(
                svg()
                    .path("titlebar/layout-board-split.svg")
                    .size(px(14.0 * s))
                    .flex_shrink_0()
                    .text_color(p.muted),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_color(p.foreground)
                    .child(self.board_title()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(p.card_muted)
                    .child(note),
            )
            .child(switch)
            .children(close);
        Some(
            div()
                .flex_shrink_0()
                .flex()
                .flex_col()
                .child(row)
                .children(self.work_topic_row(board, None, Vec::new(), p, cx))
                .into_any_element(),
        )
    }

    /// The × on the Work panel's top row: shuts the docked list, the floating card or the columns,
    /// as the header's Work button does.
    fn close_work_panel_from_x(&mut self, place: BoardPlace, cx: &mut Context<Self>) {
        match place {
            BoardPlace::Docked => self.board.open = false,
            // The card and the columns are menu windows: the click came from inside them.
            _ => self.close_pill_menu(cx),
        }
    }

    /// List View at the columns' top right, before the ×: back to the list.
    fn board_list_view_button(&self, p: &ChatAppearance, cx: &mut Context<Self>) -> AnyElement {
        let s = p.scale;
        div()
            .id("chat-coordinator-board-list-view")
            .role(gpui::Role::Button)
            .aria_label("List View")
            .flex_shrink_0()
            .h(px(24.0 * s))
            .px(px(8.0 * s))
            .flex()
            .items_center()
            .gap(px(5.0 * s))
            .rounded(px(6.0 * s))
            .border_1()
            .chat_filled(p.neutral_button_fills(), true)
            .text_size(px(12.5 * s))
            .text_color(p.foreground)
            .chat_cursor_pointer()
            .tooltip(|window, cx| {
                crate::app::screenshot_mode::tooltip("Show as a list beside the chat")
                    .build(window, cx)
            })
            .child(
                svg()
                    .path("titlebar/layout-sidebar-right-expand.svg")
                    .size(px(13.0 * s))
                    .text_color(p.muted),
            )
            .child("List View")
            .on_click(cx.listener(|this, _, window, cx| {
                cx.stop_propagation();
                this.switch_board_view(LIST_VIEW, window, cx);
            }))
            .into_any_element()
    }

    /// The switch to the other view: "Columns" in the list, "List" in the columns.
    fn board_view_switch(
        &self,
        place: BoardPlace,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let columns = place == BoardPlace::Columns;
        // A narrow docked panel's top row has room for the icon alone (width.rs).
        let worded = place != BoardPlace::Docked || self.board_width() >= 350.0;
        let (switch_label, switch_icon, switch_to) = if columns {
            (
                "Show as a list beside the chat",
                "titlebar/layout-sidebar-right-expand.svg",
                LIST_VIEW,
            )
        } else {
            (
                "Show as columns",
                "titlebar/layout-columns.svg",
                COLUMNS_VIEW,
            )
        };
        div()
            .id("chat-coordinator-board-switch")
            .role(gpui::Role::Button)
            .aria_label(switch_label)
            .flex_shrink_0()
            .h(px(20.0 * s))
            .flex()
            .items_center()
            .gap(px(4.0 * s))
            .px(px(5.0 * s))
            .rounded(px(5.0 * s))
            .text_size(px(CHIP_SIZE * s))
            .text_color(p.card_muted)
            .chat_cursor_pointer()
            .hover(|style| {
                style
                    .bg(p.foreground.opacity(0.06))
                    .text_color(p.foreground)
            })
            .tooltip(move |window, cx| {
                crate::app::screenshot_mode::tooltip(switch_label).build(window, cx)
            })
            .child(
                svg()
                    .path(switch_icon)
                    .size(px(13.0 * s))
                    .text_color(p.muted),
            )
            .when(worded, |switch| {
                switch.child(if columns { "List" } else { "Columns" })
            })
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.switch_board_view(switch_to, window, cx);
            }))
            .into_any_element()
    }

    /// Every group: its line (a click folds it), its rows and its "N more", the ones the user has
    /// no part in under one fold at the end (gx-chat-core `work_panel::AGENT_FOLD`, with the user's
    /// decision). The docked panel leaves out what its Inbox lists. In the floating card the view
    /// switch ends the first line (`board_header`).
    fn board_groups(
        &self,
        board: &Value,
        place: BoardPlace,
        scroll: &ScrollHandle,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let docked = place == BoardPlace::Docked;
        let mut switch =
            (!docked && !board_has_title_row(board)).then(|| self.board_view_switch(place, p, cx));
        let fold = &board["agentFold"];
        let dragging = cx.has_active_drag();
        let fold_open = dragging || self.effective_board_group_open(AGENT_FOLD, fold);
        let mut fold_drawn = false;
        let board_width = if docked {
            self.board_width()
        } else {
            BOARD_WIDTH
        };
        let mut list = div().flex().flex_col().w_full().min_w_0();
        // While a card is dragged, the groups it can land in show even when empty (an empty group
        // is otherwise left out: the 2026-11-05 decision in the core).
        let mut groups = std::borrow::Cow::Borrowed(board_rows(board, "groups"));
        if dragging {
            for (index, (id, title)) in DROP_GROUPS.iter().enumerate() {
                if groups.iter().any(|group| group["id"] == *id) {
                    continue;
                }
                let at = groups
                    .iter()
                    .position(|group| {
                        DROP_GROUPS
                            .iter()
                            .position(|(other, _)| group["id"] == *other)
                            .is_none_or(|other| other > index)
                    })
                    .unwrap_or(groups.len());
                groups.to_mut().insert(
                    at,
                    json!({"id": id, "title": title, "count": 0, "open": false, "rows": []}),
                );
            }
        }
        for group in groups.iter() {
            let id = text(group, "id");
            // Still a place to drop a card on.
            let in_inbox = docked && group["inInbox"] == true;
            if in_inbox && !dragging {
                continue;
            }
            let folded_away = fold.is_object() && work_panel::in_agent_fold(&id);
            if folded_away {
                if !std::mem::replace(&mut fold_drawn, true) {
                    list = list.child(self.agent_fold_line(fold, fold_open, switch.take(), p, cx));
                }
                if !fold_open {
                    continue;
                }
            }
            let open = !in_inbox && self.effective_board_group_open(&id, group);
            let count = group["count"].as_u64().unwrap_or(0);
            let (icon, color) = group_look(&id);
            let icon_color: gpui::Hsla = color.map_or(p.muted, |color| rgb(color).into());
            let toggle_id = id.clone();
            let toggle_core_open = group["open"] == true;
            let drop_group = id.clone();
            let drop_fill = p_drop(p);
            let group_focus = self
                .board
                .focus
                .as_ref()
                .filter(|focus| focus.group.as_deref() == Some(id.as_str()));
            let mut section = div()
                .id(gpui::SharedString::from(format!("chat-board-drop:{id}")))
                .relative()
                .flex()
                .flex_col()
                .rounded(px(10.0 * s))
                .when(folded_away, |section| section.ml(px(FOLD_INDENT * s)))
                .when_some(group_focus, |section, focus| {
                    section
                        .child(scroll_into_view(
                            scroll.clone(),
                            focus.tries.clone(),
                            0.0,
                            s,
                        ))
                        .child(group_blink_outline(&id, focus.seq, GROUP_BLINK_ROOM, p, s))
                })
                .drag_over::<BoardCardDrag>(move |style, _, _, _| style.bg(drop_fill))
                .on_drop(cx.listener(move |this, drag: &BoardCardDrag, _, cx| {
                    this.drop_board_card(drag, &drop_group, cx);
                }));
            section = section.child(
                div()
                    .id(gpui::SharedString::from(format!("chat-board-group:{id}")))
                    .role(gpui::Role::Button)
                    .aria_label(format!("{}, {count}", text(group, "title")))
                    .aria_expanded(open)
                    .h(px(GROUP_HEIGHT * s))
                    .flex()
                    .items_center()
                    .gap(px(8.0 * s))
                    .px(px(4.0 * s))
                    .rounded(px(6.0 * s))
                    .text_size(px(TITLE_SIZE * s))
                    .chat_cursor_pointer()
                    .hover(|style| style.bg(p.foreground.opacity(0.04)))
                    .child(
                        svg()
                            .path(if open {
                                "titlebar/chevron-down.svg"
                            } else {
                                "titlebar/chevron-right.svg"
                            })
                            .size(px(11.0 * s))
                            .flex_shrink_0()
                            .text_color(p.muted),
                    )
                    .child(
                        svg()
                            .path(icon)
                            .size(px(13.0 * s))
                            .flex_shrink_0()
                            .text_color(icon_color),
                    )
                    .child(div().text_color(p.foreground).child(text(group, "title")))
                    .child(div().text_color(p.card_muted).child(if count == 0 {
                        String::new()
                    } else {
                        count.to_string()
                    }))
                    // The view switch at the first line's end, when the board has no title row.
                    .when_some(switch.take(), |line, switch| {
                        line.child(div().flex_1()).child(switch)
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_optimistic_board_group(&toggle_id, toggle_core_open, cx);
                    })),
            );
            let mut cards = div()
                .flex()
                .flex_col()
                .gap(px(CARD_GAP * s))
                .pb(px(CARD_GAP * s));
            // The docked column's and the floating card's width, less the list's and the card's
            // padding.
            let indent = if folded_away { FOLD_INDENT } else { 0.0 };
            let inner = board_width - 2.0 * 10.0 - 2.0 * CARD_PAD - 2.0 - BADGE_ROOM - indent;
            let (shown_rows, from, more, not_shown) = if in_inbox {
                (&[][..], "rows", String::new(), 0)
            } else {
                self.effective_board_group_rows(&id, group)
            };
            for at in 0..shown_rows.len() {
                let row = BoardRow::new(&self.snapshot, &id, from, at);
                cards = cards.child(self.board_card_in_view(row, inner, scroll, p, cx));
            }
            list = list.child(section.child(cards));
            if !more.is_empty() {
                let more_id = id.clone();
                let core_expanded = text(group, "moreLabel") == "Show fewer";
                list = list.child(
                    div()
                        .id(gpui::SharedString::from(format!("chat-board-more:{id}")))
                        .role(gpui::Role::Button)
                        .h(px(MORE_HEIGHT * s))
                        .flex()
                        .items_center()
                        .gap(px(6.0 * s))
                        .pl(px((12.0 + indent) * s))
                        .text_size(px(CHIP_SIZE * s))
                        .text_color(p.card_muted)
                        .chat_cursor_pointer()
                        .hover(|style| style.text_color(p.foreground))
                        .child(more)
                        .when(not_shown > 0, |this| {
                            this.child(
                                div().text_color(p.muted).child(format!(
                                    "· {not_shown} older in ghostex coordinator board"
                                )),
                            )
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.toggle_optimistic_board_group_more(&more_id, core_expanded, cx);
                        })),
                );
            }
        }
        list.into_any_element()
    }

    /// The line of the fold at the end of the list: its name and how much is in it.
    fn agent_fold_line(
        &self,
        fold: &Value,
        open: bool,
        switch: Option<AnyElement>,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let core_open = fold["open"] == true;
        let count = fold["count"].as_u64().unwrap_or(0);
        let label = text(fold, "label");
        div()
            .id("chat-board-agent-fold")
            .role(gpui::Role::Button)
            .aria_label(format!("{label}, {count}"))
            .aria_expanded(open)
            .flex_shrink_0()
            .h(px(GROUP_HEIGHT * s))
            .flex()
            .items_center()
            .gap(px(8.0 * s))
            .px(px(4.0 * s))
            .rounded(px(6.0 * s))
            .text_size(px(TITLE_SIZE * s))
            .chat_cursor_pointer()
            .hover(|style| style.bg(p.foreground.opacity(0.04)))
            .child(
                svg()
                    .path(if open {
                        "titlebar/chevron-down.svg"
                    } else {
                        "titlebar/chevron-right.svg"
                    })
                    .size(px(11.0 * s))
                    .flex_shrink_0()
                    .text_color(p.muted),
            )
            .child(
                svg()
                    .path("titlebar/robot.svg")
                    .size(px(13.0 * s))
                    .flex_shrink_0()
                    .text_color(p.muted),
            )
            .child(div().text_color(p.card_muted).child(label))
            .child(div().text_color(p.card_muted).child(count.to_string()))
            .when_some(switch, |line, switch| {
                line.child(div().flex_1()).child(switch)
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.toggle_optimistic_board_group(AGENT_FOLD, core_open, cx);
            }))
            .into_any_element()
    }

    /// One link chip: its icon in the link's colour (a PR's by its checks, then its state), its
    /// label; a click opens its page.
    pub(super) fn board_tag(
        &self,
        tag: &Value,
        width: f32,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let kind = text(tag, "kind");
        // The user's own tag: the sidebar's glyph in the tag's colour (`userTag`).
        let user_color = hex_color(&text(tag, "color"));
        let tint = tone_color(&text(tag, "tone"));
        let color: gpui::Hsla = user_color
            .or(tint.map(|color| rgb(color).into()))
            .unwrap_or(p.card_muted);
        let user_icon = Some(text(tag, "icon"))
            .filter(|icon| !icon.is_empty())
            .map(|icon| format!("titlebar/{icon}.svg"));
        let command = tag["command"].clone();
        let clickable = command.is_object();
        let icon: Option<gpui::SharedString> = user_icon
            .map(Into::into)
            .or(chip_icon(&kind).map(Into::into));
        let label = text(tag, "label");
        let tip = match text(tag, "title") {
            title if title.is_empty() => label.clone(),
            title => title,
        };
        div()
            .id(gpui::SharedString::from(format!(
                "chat-board-tag:{kind}:{label}"
            )))
            .flex_shrink_0()
            .max_w(px(width * s))
            .min_w_0()
            .overflow_hidden()
            .flex()
            .items_center()
            .gap(px(5.0 * s))
            .h(px(22.0 * s))
            .px(px(7.0 * s))
            .rounded(px(11.0 * s))
            .border(px(s))
            .border_color(
                if (tint.is_some() && matches!(kind.as_str(), "release" | "usageLimit"))
                    || user_color.is_some()
                {
                    color.opacity(0.45)
                } else if kind == "overdue" {
                    p.foreground.opacity(0.22)
                } else {
                    p.foreground.opacity(0.1)
                },
            )
            .when(kind == "overdue", |pill| {
                pill.bg(p.foreground.opacity(0.06))
                    .font_weight(gpui::FontWeight::MEDIUM)
            })
            .text_size(px(CHIP_SIZE * s))
            .text_color(
                if matches!(kind.as_str(), "release" | "question" | "usageLimit") {
                    color
                } else if kind == "overdue" {
                    p.foreground
                } else {
                    p.card_muted
                },
            )
            .tooltip(move |window, cx| {
                crate::app::screenshot_mode::tooltip(tip.clone()).build(window, cx)
            })
            .when_some(icon, |this, icon| {
                this.child(
                    svg()
                        .path(icon)
                        .size(px(13.0 * s))
                        .flex_shrink_0()
                        .text_color(color),
                )
            })
            .child(div().min_w_0().truncate().child(label))
            .when(clickable, |this| {
                this.chat_cursor_pointer()
                    .hover(|style| {
                        style
                            .bg(p.foreground.opacity(0.08))
                            .text_color(p.foreground)
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.invoke_board_jump(command.clone(), cx);
                    }))
            })
            .into_any_element()
    }
}
