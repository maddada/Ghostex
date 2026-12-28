//! The board as columns over the chat.

use super::*;
use crate::app::window::native_modal_kit::sideways_room::sideways_scroller;

impl NativeChatView {
    /// A card's ×, floating over its top-right corner like a badge while the card is hovered (or
    /// armed): a first click arms it red, a second moves the card to Removed. It takes no room in
    /// the card. Removing only hides a card: a thread is not closed or resolved.
    ///
    /// CDXC:Coordinators 2026-11-05 DECISION:
    /// User: "make the card show the x button top right as floating on the top right corner of the
    /// cards not as taking space in the card itself". Supersedes the × at the end of the title line.
    pub(super) fn board_remove_badge(
        &self,
        row: &Value,
        hover_group: &gpui::SharedString,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let s = p.scale;
        let key = text(row, "key");
        let remove = row["remove"].clone();
        if !remove.is_object() {
            return None;
        }
        let armed = self.board.armed.as_deref() == Some(key.as_str());
        let red: gpui::Hsla = rgb(crate::app::native_sidebar::status::APPROVAL_COLOR).into();
        let label = if armed {
            "Click again to move it to Removed"
        } else {
            "Remove from the board"
        };
        Some(
            div()
                .id(gpui::SharedString::from(format!("chat-board-remove:{key}")))
                .role(gpui::Role::Button)
                .aria_label(label)
                .absolute()
                .top(px(-7.0 * s))
                .right(px(-7.0 * s))
                .size(px(crate::app::window::round_close_button::ROUND_CLOSE_BUTTON_SIZE * s))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .border(px(s))
                // The toast's light-gray × (window/toast.rs): see-through light gray with a darker
                // gray ×, a step stronger on hover; armed, a soft red.
                //
                // CDXC:Coordinators 2026-11-05 DECISION:
                // User, of the solid black circle: "too black the x button please fix!!!! ... i hate
                // black in transparent design looks bad".
                .border_color(if armed {
                    red.opacity(0.45)
                } else {
                    crate::app::window::toast::gpui_app_toast_close_button_border_color(p.light)
                })
                .bg(if armed {
                    gpui::Hsla::from(rgb(0xfde2e2)).opacity(0.88)
                } else {
                    crate::app::window::toast::gpui_app_toast_close_button_color(p.light)
                })
                .chat_cursor_pointer()
                .when(!armed, |button| {
                    button
                        .opacity(0.0)
                        .group_hover(hover_group.clone(), |style| style.opacity(1.0))
                })
                .tooltip(move |window, cx| {
                    crate::app::screenshot_mode::tooltip(label).build(window, cx)
                })
                .child(
                    div()
                        .size_full()
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(!armed, |inner| {
                            let light = p.light;
                            inner.hover(move |style| {
                                style.bg(
                                    crate::app::window::toast::gpui_app_toast_close_button_hover_color(
                                        light,
                                    ),
                                )
                            })
                        })
                        .child(
                            crate::app::window::round_close_button::round_close_x_icon(
                                s,
                                if armed {
                                    red
                                } else {
                                    crate::app::window::toast::gpui_app_toast_close_button_icon_color(
                                        p.light,
                                    )
                                },
                            ),
                        ),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    if this.board.armed.as_deref() == Some(key.as_str()) {
                        this.board.armed = None;
                        this.invoke(remove.clone(), cx);
                    } else {
                        this.board.armed = Some(key.clone());
                        let armed_key = key.clone();
                        cx.spawn(async move |this, cx| {
                            cx.background_executor().timer(REMOVE_ARMED_FOR).await;
                            let _ = this.update(cx, |this, cx| {
                                if this.board.armed.as_deref() == Some(armed_key.as_str()) {
                                    this.board.armed = None;
                                    cx.notify();
                                }
                            });
                        })
                        .detach();
                    }
                    cx.notify();
                }))
                .into_any_element(),
        )
    }

    /// The columns collapsed to their strip: the setting, or the switch's last click here. Finished
    /// today starts collapsed.
    fn board_collapsed_columns(&self) -> Vec<String> {
        if let Some(collapsed) = &self.board.collapsed_override {
            return collapsed.clone();
        }
        let settings = crate::shared_settings::shared_sidebar_settings_snapshot();
        match settings
            .object()
            .get(COLLAPSED_SETTING)
            .and_then(Value::as_str)
        {
            Some(list) => list
                .split(',')
                .map(str::trim)
                .filter(|id| !id.is_empty())
                .map(str::to_string)
                .collect(),
            None => vec!["done".to_string()],
        }
    }

    /// Collapses a column to its strip, or opens it again, and saves the choice.
    fn toggle_board_column(&mut self, group: &str, cx: &mut Context<Self>) {
        let mut collapsed = self.board_collapsed_columns();
        if let Some(at) = collapsed.iter().position(|id| id == group) {
            collapsed.remove(at);
        } else {
            collapsed.push(group.to_string());
        }
        self.host(
            "setCoordinatorBoardCollapsed",
            json!({ "columns": collapsed.join(",") }),
            cx,
        );
        self.board.collapsed_override = Some(collapsed);
        cx.notify();
    }

    /// The columns overlay: the header with its switch, then one column per group in the board's
    /// order, each scrolling on its own, or collapsed to its strip. Empty groups are left out.
    ///
    /// CDXC:Coordinators 2026-11-10 DECISION:
    /// User, of the opened Finished today lane floating over the others: "please make done show as
    /// a column not show floating. also please allow me to collapse not just done, i wanna be able
    /// to collapse other ones too so they appear like narrower and other swimlanes have more
    /// space. if too many open then allow horizontal scroll or grabbing on the bg and dragging to
    /// scroll". Every column collapses to the narrow strip Done had (its glyph and count, a click
    /// opens it) and opens in its place in the row; the open ones share the width, never under
    /// `COLUMN_MIN_WIDTH`, and the row scrolls sideways (trackpad, Shift and the wheel, or a drag
    /// on its background). Which are collapsed is the `coordinatorBoardCollapsedColumns` setting;
    /// Finished today starts collapsed. Supersedes 2026-11-05's Done lane over the right side.
    pub(in crate::app::native_chat) fn board_columns_body(
        &mut self,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.board_value()?;
        let snapshot = self.snapshot.clone();
        let board = &snapshot["coordinatorBoard"];
        let s = p.scale;
        let groups = board_rows(board, "groups");
        let collapsed = self.board_collapsed_columns();
        let is_collapsed = |group: &Value| collapsed.iter().any(|id| group["id"] == id.as_str());
        let strips = groups.iter().filter(|group| is_collapsed(group)).count() as f32;
        let open = groups.len() as f32 - strips;
        // Each open column's width, so its cards fit their chips to it: the overlay, less the
        // strips, shared out, never under `COLUMN_MIN_WIDTH` (the row then scrolls sideways).
        let column = if open > 0.0 {
            ((self.board_columns_size().0
                - 24.0
                - strips * (STRIP_WIDTH + 10.0)
                - 10.0 * (open - 1.0))
                / open)
                .max(COLUMN_MIN_WIDTH)
        } else {
            COLUMN_MIN_WIDTH
        };
        let scroll = self.board.columns_scroll.clone();
        let mut row = div()
            .id("chat-coordinator-board-columns-row")
            .size_full()
            .flex()
            .gap(px(10.0 * s))
            .pt(px(6.0 * s))
            .overflow_x_scroll()
            // A wheel turns the row only with Shift (the columns scroll up and down under it).
            .restrict_scroll_to_axis()
            .track_scroll(&scroll);
        // The Work panel's columns have List View at their top right (`board_header`); only an
        // older gxserver's Board keeps the switch, in its title row, so no column head holds one.
        let mut switch: Option<AnyElement> = None;
        for group in groups {
            row = row.child(if is_collapsed(group) {
                self.board_column_strip(group, p, cx)
            } else {
                self.board_column(group, column, switch.take(), p, cx)
            });
        }
        // Every column collapsed to its strip: the switch after them. With no group at all it is
        // on the "Nothing open" line (`board_header`).
        if let Some(switch) = switch.filter(|_| !groups.is_empty()) {
            row = row.child(
                div()
                    .flex_shrink_0()
                    .h(px(GROUP_HEIGHT * s))
                    .flex()
                    .items_center()
                    .child(switch),
            );
        }
        let wheel_scroll = scroll.clone();
        let down_scroll = scroll.clone();
        let move_scroll = scroll.clone();
        let row = row
            // Shift and a mouse wheel scroll sideways where the system leaves the wheel vertical.
            .on_scroll(move |event: &gpui::ScrollEvent, window, cx| {
                if !event.modifiers.shift {
                    return;
                }
                let delta = event.delta.pixel_delta(window.line_height());
                if delta.x != px(0.0) || delta.y == px(0.0) {
                    return;
                }
                let offset = wheel_scroll.offset();
                let max = wheel_scroll.max_offset().x;
                let x = (offset.x + delta.y).clamp(-max, px(0.0));
                wheel_scroll.set_offset(gpui::point(x, offset.y));
                cx.stop_propagation();
                window.refresh();
            })
            // A drag on the background between cards scrolls the row.
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |this, event: &gpui::MouseDownEvent, _, _| {
                    let pressed_card = std::mem::take(&mut this.board.card_pressed);
                    this.board.pan =
                        (!pressed_card).then(|| (event.position.x, down_scroll.offset().x));
                }),
            )
            .on_mouse_move(
                cx.listener(move |this, event: &gpui::MouseMoveEvent, window, _| {
                    let Some((from, start)) = this.board.pan else {
                        return;
                    };
                    if event.pressed_button != Some(gpui::MouseButton::Left) {
                        this.board.pan = None;
                        return;
                    }
                    let offset = move_scroll.offset();
                    let max = move_scroll.max_offset().x;
                    let x = (start + event.position.x - from).clamp(-max, px(0.0));
                    if x != offset.x {
                        move_scroll.set_offset(gpui::point(x, offset.y));
                        window.refresh();
                    }
                }),
            )
            .on_mouse_up(
                gpui::MouseButton::Left,
                cx.listener(|this, _, _, _| this.board.pan = None),
            )
            .on_mouse_up_out(
                gpui::MouseButton::Left,
                cx.listener(|this, _, _, _| this.board.pan = None),
            );
        Some(
            div()
                .id("chat-coordinator-board-columns")
                .role(gpui::Role::Group)
                .aria_label(self.board_title())
                .size_full()
                .min_h_0()
                .flex()
                .flex_col()
                .children(self.board_header(board, BoardPlace::Columns, p, cx))
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .child(row)
                        .child(sideways_scroller(&scroll)),
                )
                .into_any_element(),
        )
    }

    /// A collapsed column: a narrow muted strip with its group's glyph and count; a click opens
    /// it again.
    fn board_column_strip(
        &self,
        group: &Value,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let id = text(group, "id");
        let (icon, color) = group_look(&id);
        let icon_color: gpui::Hsla = color.map_or(p.muted, |color| rgb(color).into());
        let count = group["count"].as_u64().unwrap_or(0);
        let label = format!("Show {}", text(group, "title"));
        let tooltip = label.clone();
        let drop_fill = p_drop(p);
        let toggle = id.clone();
        let drop_group = id.clone();
        div()
            .id(gpui::SharedString::from(format!("chat-board-strip:{id}")))
            .role(gpui::Role::Button)
            .aria_label(format!("{label}, {count}"))
            .aria_expanded(false)
            .flex_shrink_0()
            .w(px(STRIP_WIDTH * s))
            .mb(px(8.0 * s))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(8.0 * s))
            .pt(px(12.0 * s))
            .rounded(px(10.0 * s))
            .border(px(s))
            .border_color(p.foreground.opacity(0.08))
            .bg(p.foreground.opacity(0.03))
            .opacity(0.75)
            .chat_cursor_pointer()
            .hover(|style| style.bg(p.foreground.opacity(0.08)).opacity(1.0))
            .tooltip(move |window, cx| {
                crate::app::screenshot_mode::tooltip(tooltip.clone()).build(window, cx)
            })
            .child(
                svg()
                    .path(icon)
                    .size(px(14.0 * s))
                    .text_color(icon_color.opacity(0.8)),
            )
            .child(
                div()
                    .text_size(px(CHIP_SIZE * s))
                    .text_color(p.card_muted)
                    // No number for a group holding only opened pages (gx-chat-core
                    // `coordinator_board`: shown, counted 0).
                    .child(if count == 0 {
                        String::new()
                    } else {
                        count.to_string()
                    }),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.toggle_board_column(&toggle, cx);
            }))
            .drag_over::<BoardCardDrag>(move |style, _, _, _| style.bg(drop_fill).opacity(1.0))
            .on_drop(cx.listener(move |this, drag: &BoardCardDrag, _, cx| {
                this.drop_board_card(drag, &drop_group, cx);
            }))
            .into_any_element()
    }

    /// One group's column: its title and count (and `switch`, on the first), then its rows as
    /// cards.
    fn board_column(
        &self,
        group: &Value,
        width: f32,
        switch: Option<AnyElement>,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let id = text(group, "id");
        let (icon, color) = group_look(&id);
        let icon_color: gpui::Hsla = color.map_or(p.muted, |color| rgb(color).into());
        let rows = board_rows(group, "columnRows");
        let not_shown = group["count"]
            .as_u64()
            .unwrap_or(0)
            .saturating_sub(rows.len() as u64);
        let scroll = self
            .board
            .column_scrolls
            .borrow_mut()
            .entry(id.clone())
            .or_default()
            .clone();
        let mut cards = div()
            .id(gpui::SharedString::from(format!(
                "chat-board-column-rows:{id}"
            )))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .restrict_scroll_to_axis()
            .track_scroll(&scroll)
            .flex()
            .flex_col()
            .gap(px(CARD_GAP * s))
            // Room for the × badge that floats over a card's top-right corner.
            .pt(px(BADGE_ROOM * s))
            .pr(px(BADGE_ROOM * s))
            .pb(px(8.0 * s));
        let inner = width - BADGE_ROOM - 2.0 * CARD_PAD - 2.0;
        for at in 0..rows.len() {
            let row = BoardRow::new(&self.snapshot, &id, "columnRows", at);
            cards = cards.child(
                div()
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(|this, _, _, _| this.board.card_pressed = true),
                    )
                    .child(self.board_card_in_view(row, inner, &scroll, p, cx)),
            );
        }
        if rows.is_empty() {
            cards = cards.child(
                div()
                    .px(px(4.0 * s))
                    .text_size(px(CHIP_SIZE * s))
                    .text_color(p.muted)
                    .child("Nothing here"),
            );
        }
        if not_shown > 0 {
            cards = cards.child(
                div()
                    .px(px(4.0 * s))
                    .text_size(px(CHIP_SIZE * s))
                    .text_color(p.muted)
                    .child(format!("{not_shown} older in ghostex coordinator board")),
            );
        }
        let drop_group = id.clone();
        let toggle = id.clone();
        let drop_fill = p_drop(p);
        div()
            .id(gpui::SharedString::from(format!("chat-board-column:{id}")))
            .flex_shrink_0()
            .w(px(width * s))
            .min_h_0()
            .flex()
            .flex_col()
            .gap(px(6.0 * s))
            .rounded(px(10.0 * s))
            .drag_over::<BoardCardDrag>(move |style, _, _, _| style.bg(drop_fill))
            .on_drop(cx.listener(move |this, drag: &BoardCardDrag, _, cx| {
                this.drop_board_card(drag, &drop_group, cx);
            }))
            .child(
                div()
                    .id(gpui::SharedString::from(format!(
                        "chat-board-column-head:{id}"
                    )))
                    .flex_shrink_0()
                    .h(px(GROUP_HEIGHT * s))
                    // The header collapses the column to its strip.
                    .chat_cursor_pointer()
                    .tooltip(|window, cx| {
                        crate::app::screenshot_mode::tooltip("Collapse").build(window, cx)
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_board_column(&toggle, cx);
                    }))
                    .flex()
                    .items_center()
                    .gap(px(6.0 * s))
                    .px(px(4.0 * s))
                    .text_size(px(TITLE_SIZE * s))
                    .child(
                        svg()
                            .path(icon)
                            .size(px(13.0 * s))
                            .flex_shrink_0()
                            .text_color(icon_color),
                    )
                    .child(div().text_color(p.foreground).child(text(group, "title")))
                    .child(div().flex_1().text_color(p.card_muted).child(
                        match group["count"].as_u64().unwrap_or(0) {
                            0 => String::new(),
                            count => count.to_string(),
                        },
                    ))
                    .children(switch)
                    .child(
                        svg()
                            .path("titlebar/chevron-left.svg")
                            .size(px(12.0 * s))
                            .flex_shrink_0()
                            .text_color(p.muted),
                    ),
            )
            .child(cards)
            .into_any_element()
    }
}
