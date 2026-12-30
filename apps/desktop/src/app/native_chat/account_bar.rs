//! The account button before the model pill: the agent's logo with a thin bar under it, filled by
//! the account's tightest limit (`optionLabels.accountBar`, gx-chat-core menus/account_bar.rs).
//!
//! SEE-ALSO: apps/mobile/app/src/chat/native/composer/AccountBar.tsx (the phone's).

use super::{
    appearance::ChatAppearance, mode_section::mode_color, option_menu::MenuSide,
    option_pills::agent_accent, state::NativeChatView,
};
use crate::app::native_chat::cursor::ChatCursor as _;
use crate::app::native_sidebar::{status::corner_dot, tooltips::compact_card_tooltip};
use crate::app::window::native_modal_kit::{LETTERED_MARK_SIZE, lettered_mark};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, Div, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, canvas, div, px, rgb, svg,
};
use serde_json::Value;
use std::{cell::Cell, rc::Rc};

/// The button's padding beside the logo, which its hover fill covers.
pub(super) const ACCOUNT_BUTTON_PADDING: f32 = 6.0;
pub(super) const ACCOUNT_BUTTON_WIDTH: f32 = LETTERED_MARK_SIZE + 2.0 * ACCOUNT_BUTTON_PADDING;
/// The round buttons' height, so the logo stays in the middle of the row and the bar has its room
/// under it.
const HEIGHT: f32 = 30.0;
const BAR_WIDTH: f32 = 22.0;
const BAR_HEIGHT: f32 = 2.5;
const BAR_BOTTOM: f32 = 2.0;
const TRIGGER: &str = "chat-account-bar";

/// The agent's logo with the account's letters on it, or the plain logo of a chat without a bound
/// account; `None` while the agent is not known. `group` is the control it sits on, whose hover
/// the sign-in dot's edge follows.
pub(super) fn account_mark(
    values: &Value,
    group: &'static str,
    appearance: &ChatAppearance,
) -> Option<Div> {
    let icon = values["agentIcon"].as_str()?;
    let scale = appearance.scale;
    let logo = svg()
        .path(format!("agent-icons/{icon}.svg"))
        .text_color(rgb(agent_accent(icon, appearance)));
    // CDXC:AgentProviders 2026-12-24 DECISION:
    // User: "we moved the number/letters outside of the icon and it's not nice. same in the bottom of sidebar".
    // Once the session is bound to an account, its letters sit on the logo: the logo
    // grows to 19.2px and dims to 0.3, the letters are centred on it in the account monospace,
    // semibold, muted except on Codex. A session without a bound account keeps the plain 14px
    // logo. Supersedes the letters beside the logo of 2026-12-23 (Q2389 A). The phone's
    // OptionPills.tsx draws the same.
    let mark = match values["accountIndicator"]
        .as_str()
        .filter(|letters| !letters.is_empty())
    {
        Some(letters) => lettered_mark(
            logo.size_full(),
            letters.to_owned(),
            if icon == "codex" {
                rgb(if appearance.light { 0x285b8c } else { 0x7db8fb }).into()
            } else {
                appearance.muted
            },
            super::fonts::CHAT_MONO,
            scale,
        ),
        None => div()
            .relative()
            .flex_shrink_0()
            .child(logo.size(px(14.0 * scale))),
    };
    // CDXC:AgentProviders 2026-11-21 DECISION:
    // User: an account with an issue gets "a small dot top right of the account's icon" instead of
    // its name turning yellow. It stays here after the calmer accounts list took it off the
    // sidebar's tiles (2026-12-23): here it means sending won't work. A session bound to an account that needs signing in on its
    // computer (Q4198 A; the tooltip says where) keeps the letters' usual colour and the mark
    // wears the Space tile's 4pt dot (native_sidebar/status.rs `corner_dot`) in Settings >
    // Accounts' Needs sign-in amber.
    Some(mark.when(values["accountSignInNote"].is_string(), |mark| {
        mark.child(corner_dot(
            rgb(if appearance.light { 0xb45309 } else { 0xfcd34d }).into(),
            scale,
            appearance.composer_background,
            Some((
                appearance.composer_background.blend(appearance.border),
                group.into(),
            )),
        ))
    }))
}

/// Whether the chat's agent is one with accounts, whose logo has the button's room from the start.
pub(super) fn has_account_room(values: &Value) -> bool {
    values["showModel"] == true
        && values["agentIcon"].is_string()
        && values["accountBar"].is_object()
}

/// Whether the logo is a button of its own before the pill.
pub(super) fn has_account_button(values: &Value) -> bool {
    has_account_room(values) && values["accountBar"]["button"] == true
}

impl NativeChatView {
    pub(super) fn render_account_button(
        &self,
        values: &Value,
        appearance: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !has_account_button(values) {
            return None;
        }
        let bar = &values["accountBar"];
        let scale = appearance.scale;
        // CDXC:AgentProviders 2026-12-30 DECISION: User: "make the colors for yellow and red for the indicator line below the account icon in the chat box that we just added more faint please i dont want strong color (color should be like the one we have for skip permissions (red) and auto mode (yellow)". The bar takes the permission modes' own colours, not a copy of them.
        let ink = match bar["tone"].as_str() {
            Some("full") => mode_color("bypass", appearance.light).into(),
            Some("warn") => mode_color("auto", appearance.light).into(),
            _ => appearance.muted,
        };
        let title = bar["title"].as_str().unwrap_or("Accounts").to_owned();
        // Signed out, the reading is old news: the line says only that sending won't work.
        let detail = values["accountSignInNote"]
            .as_str()
            .or_else(|| bar["label"].as_str())
            .filter(|detail| !detail.is_empty());
        let tooltip = match detail {
            Some(detail) => format!("{title}\n{detail}"),
            None => title.clone(),
        };
        let aria = detail.map_or(title.clone(), |detail| format!("{title}, {detail}"));
        // A start of a percent is still a dot, so a little use never looks like none.
        let used = bar["percent"].as_f64().unwrap_or(0.0) as f32 / 100.0 * BAR_WIDTH;
        let used = if used > 0.0 {
            used.max(BAR_HEIGHT)
        } else {
            0.0
        };
        let bounds = Rc::new(Cell::new(gpui::Bounds::default()));
        let measured = bounds.clone();
        Some(
            div()
                .id(TRIGGER)
                .group(TRIGGER)
                .relative()
                .flex_shrink_0()
                .w(px(ACCOUNT_BUTTON_WIDTH * scale))
                .h(px(HEIGHT * scale))
                .rounded(px(8.0 * scale))
                .flex()
                .items_center()
                .justify_center()
                .role(gpui::Role::Button)
                .aria_label(aria)
                .chat_cursor_pointer()
                .when(self.chat_menu_is_open(TRIGGER), |item| {
                    item.bg(appearance.border)
                })
                .hover(|style| style.bg(appearance.border))
                .tooltip(move |window, cx| compact_card_tooltip(tooltip.clone(), 260.0, window, cx))
                .children(account_mark(values, TRIGGER, appearance))
                .when(bar["known"] == true, |item| {
                    item.child(
                        div()
                            .absolute()
                            .bottom(px(BAR_BOTTOM * scale))
                            .left(px((ACCOUNT_BUTTON_WIDTH - BAR_WIDTH) / 2.0 * scale))
                            .w(px(BAR_WIDTH * scale))
                            .h(px(BAR_HEIGHT * scale))
                            .rounded_full()
                            .bg(appearance.muted.opacity(0.25))
                            .child(div().h_full().w(px(used * scale)).rounded_full().bg(ink)),
                    )
                })
                .child(
                    canvas(move |bounds, _, _| measured.set(bounds), |_, _, _, _| {})
                        .absolute()
                        .inset(px(0.0)),
                )
                .on_click(
                    cx.listener(move |chat, event: &gpui::ClickEvent, window, cx| {
                        chat.menu_from_pill = !event.is_keyboard();
                        chat.show_account_panel_at(
                            TRIGGER,
                            bounds.get(),
                            Some(MenuSide::Left),
                            window,
                            cx,
                        );
                        chat.menu_from_pill = false;
                    }),
                )
                .into_any_element(),
        )
    }
}
