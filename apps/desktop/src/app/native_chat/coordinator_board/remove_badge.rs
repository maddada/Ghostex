//! A card's × badge, which moves it to Removed.

use super::*;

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
}
