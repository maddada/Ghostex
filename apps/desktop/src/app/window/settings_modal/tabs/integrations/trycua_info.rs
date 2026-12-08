//! The info icon beside Fast Computer & Browser Use's name and the popup it opens on click.

use super::*;
use gpui::{Anchor, AnchoredPositionMode, MouseDownEvent, anchored, deferred, point};

/// What the info icon beside the Fast Computer & Browser Use name opens: what it does, how to
/// start it, and what it costs (the last line is drawn quieter).
///
/// CDXC:Extensions 2026-12-09 DECISION:
/// User, on the two paragraphs under the row's name: "this part is really ugly move this explanation to a pop up that appears when you click on a new info icon next to the name of this setting title". The row stays one line; an info icon beside the name opens this popup on click, and it replaces the row's hover-only info icon. Supersedes the 2026-12-08 Q839 decision that put the how-to and cost line on the card; the Computer use Boost's description still carries the cost line. Cua Driver reads the window (its accessibility tree, often with a screenshot) to choose and check its steps, while the two browser Boosts read pages as text, which is why they are named as the cheaper way for websites.
/// SEE-ALSO: packages/gx-chat-core/src/extras/boosts.rs (`computer-use`), packages/gx-chat-core/tips/new-chat-tips.json (`use-ghostex-computer-use-skill`).
const TRYCUA_HOW_TO_AND_COST: [&str; 3] = [
    "Trycua's open-source driver lets any agent use the apps on your computer: it looks at the screen, clicks and types.",
    "To use it, add the Computer use Boost to a chat message (or type * and pick it), then say what to do.",
    "It reads the screen, often with a screenshot, to check each step, so it uses many more tokens than usual. For a website, Browser use or Embedded Browser use reads the page as text and usually costs less.",
];

impl IntegrationsTab {
    /// The always-visible info icon after the row's repository link; a click opens or closes the
    /// popup. `next_step` is the line said before Install on a Mac (empty otherwise).
    pub(super) fn trycua_info_button(
        &mut self,
        p: &SettingsPalette,
        next_step: &'static str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open = self.trycua_info_open;
        let trigger = self.trycua_info_trigger.clone();
        let hover = p.popup_hover;
        let button = div()
            .id("integrations-trycua-info")
            .role(gpui::Role::Button)
            .aria_label(SharedString::from(format!("How {} works", trycua_name())))
            .flex_shrink_0()
            .size(px(20.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(6.0))
            .cursor_pointer()
            .when(open, |this| this.bg(hsla(hover)))
            .hover(move |this| this.bg(hsla(hover)))
            .on_click(cx.listener(|page, _: &ClickEvent, _window, cx| {
                page.trycua_info_open = !page.trycua_info_open;
                cx.notify();
            }))
            .child(settings_icon(
                ICON_INFO_CIRCLE,
                15.0,
                if open { p.foreground } else { p.muted },
            ));
        let popup = trigger
            .get()
            .filter(|_| open)
            .map(|bounds| self.trycua_info_popup(p, bounds, next_step, cx));
        div()
            .flex_shrink_0()
            .on_children_prepainted(capture_child_bounds(trigger, 0))
            .child(button)
            .children(popup)
            .into_any_element()
    }

    /// The popup under the icon, drawn inside the Settings window; a press anywhere else closes it.
    fn trycua_info_popup(
        &mut self,
        p: &SettingsPalette,
        trigger: Bounds<Pixels>,
        next_step: &'static str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let [what, how, cost] = TRYCUA_HOW_TO_AND_COST;
        let line = |text: &'static str, color: Rgba| {
            div()
                .text_size(px(13.0))
                .line_height(px(19.0))
                .text_color(hsla(color))
                .child(tr_text(text))
        };
        deferred(
            anchored()
                .position_mode(AnchoredPositionMode::Window)
                .anchor(Anchor::TopLeft)
                .position(point(
                    trigger.origin.x - px(12.0),
                    trigger.origin.y + trigger.size.height + px(6.0),
                ))
                .snap_to_window_with_margin(px(8.0))
                .child(
                    v_flex()
                        .id("integrations-trycua-info-popup")
                        .occlude()
                        .w(px(340.0))
                        .px(px(14.0))
                        .py(px(12.0))
                        .gap(px(8.0))
                        .rounded(px(MODAL_RADIUS_CONTROL))
                        .border_1()
                        .border_color(hsla(p.popup_border))
                        .bg(hsla(p.popup_background))
                        .shadow_md()
                        .font_family(MODAL_UI_FONT)
                        .on_mouse_down_out(cx.listener(
                            move |page, event: &MouseDownEvent, _window, cx| {
                                if trigger.contains(&event.position) {
                                    return;
                                }
                                page.trycua_info_open = false;
                                cx.notify();
                            },
                        ))
                        .child(line(what, p.foreground))
                        .when(!next_step.is_empty(), |this| {
                            this.child(line(next_step, p.foreground))
                        })
                        .child(line(how, p.foreground))
                        .child(line(cost, p.muted)),
                ),
        )
        .with_priority(1)
        .into_any_element()
    }
}
