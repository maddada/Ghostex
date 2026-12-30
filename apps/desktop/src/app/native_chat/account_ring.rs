//! The account button before the model pill: the agent's logo in a circle filled by the account's
//! tightest limit (`optionLabels.accountRing`, gx-chat-core menus/account_ring.rs).
//!
//! SEE-ALSO: apps/mobile/app/src/chat/native/composer/AccountRing.tsx (the phone's).

use super::{
    appearance::ChatAppearance, option_menu::MenuSide, option_pills::agent_accent,
    session_details::ring_line, state::NativeChatView,
};
use crate::app::native_chat::cursor::ChatCursor as _;
use crate::app::native_sidebar::{status::corner_dot, tooltips::compact_card_tooltip};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, Div, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, canvas, div, px, rgb, svg,
};
use serde_json::Value;
use std::{cell::Cell, rc::Rc};

/// The circle's side: 19.2px of lettered logo, and room for the line round it.
pub(super) const ACCOUNT_RING_SIZE: f32 = 26.0;
const RING_LINE: f32 = 2.0;
const TRIGGER: &str = "chat-account-ring";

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
        Some(letters) => crate::app::window::native_modal_kit::lettered_mark(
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

/// Whether the logo is a button of its own before the pill.
pub(super) fn has_account_ring(values: &Value) -> bool {
    values["showModel"] == true
        && values["agentIcon"].is_string()
        && values["accountRing"].is_object()
}

impl NativeChatView {
    pub(super) fn render_account_ring(
        &self,
        values: &Value,
        appearance: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !has_account_ring(values) {
            return None;
        }
        let ring = &values["accountRing"];
        let scale = appearance.scale;
        let size = px(ACCOUNT_RING_SIZE * scale);
        let ink = match (ring["tone"].as_str(), appearance.light) {
            (Some("full"), false) => rgb(0xef4444).into(),
            (Some("full"), true) => rgb(0xdc2626).into(),
            (Some("warn"), false) => rgb(0xfacc15).into(),
            (Some("warn"), true) => rgb(0xca8a04).into(),
            _ => appearance.muted,
        };
        let label = ring["label"].as_str().unwrap_or_default();
        // Signed out, the reading is old news: the line says only that sending won't work.
        let detail = values["accountSignInNote"].as_str().unwrap_or(label);
        let tooltip = format!("Switch account\n{detail}");
        let bounds = Rc::new(Cell::new(gpui::Bounds::default()));
        let measured = bounds.clone();
        Some(
            div()
                .id(TRIGGER)
                .group(TRIGGER)
                .relative()
                .flex_shrink_0()
                .size(size)
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .role(gpui::Role::Button)
                .aria_label(format!("Switch account, {detail}"))
                .chat_cursor_pointer()
                .when(self.chat_menu_is_open(TRIGGER), |item| {
                    item.bg(appearance.border)
                })
                .hover(|style| style.bg(appearance.border))
                .tooltip(move |window, cx| compact_card_tooltip(tooltip.clone(), 260.0, window, cx))
                .child(div().absolute().inset(px(0.0)).child(ring_line(
                    ring["percent"].as_f64().unwrap_or(0.0) as f32,
                    appearance.muted.opacity(0.25),
                    ink,
                    size.as_f32(),
                    (ACCOUNT_RING_SIZE - RING_LINE) / 2.0 * scale,
                    RING_LINE * scale,
                )))
                .children(account_mark(values, TRIGGER, appearance))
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
