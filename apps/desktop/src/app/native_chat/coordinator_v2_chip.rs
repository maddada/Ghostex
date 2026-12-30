//! A v1 coordinator's "Coordinator v2 is out!" chip at the left of the strip above the chat box.
//! A click opens the "Meet Coordinators v2" modal, whose button runs the one-step upgrade; while
//! an upgrade waits for idle the chip reads "Queued for v2" and a click cancels it.

use gpui::{
    AnyElement, Context, FontWeight, Hsla, InteractiveElement as _, IntoElement as _,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, div, px, svg,
};
use serde_json::json;

use super::{appearance::ChatAppearance, cursor::ChatCursor as _, state::NativeChatView};

/// The chip's colour: the theme's accent, or a warm gold when that accent is blue or grey.
///
/// CDXC:Coordinators 2026-12-09 DECISION:
/// User (W163, 12.15.0): the "Upgrade to v2" button becomes "Coordinator v2 is out!" in the bar above the chat box (project, branch, Resources, Boost), not the bottom row, "with a nice, noticeable but not overly strong colour from the theme (no blue)". Clicking it opens the modal that explains v2's benefits, which has the button to migrate; that modal never shows on its own. Supersedes the 2026-12-07 toolbar button and startup notice.
/// SEE-ALSO: apps/desktop/src/app/window/coordinators_v2_intro_modal.rs, apps/desktop/src/app/session_chat/coordinator_v2_upgrade.rs, apps/gpui-web/src/app/web_host/coordinator_v2_offer.rs.
fn chip_tone(p: &ChatAppearance) -> Hsla {
    let accent = p.accent;
    let blue = (0.47..=0.74).contains(&accent.h);
    let (h, s) = if blue || accent.s < 0.15 {
        (0.11, 0.7)
    } else {
        (accent.h, accent.s.clamp(0.45, 0.75))
    };
    gpui::hsla(h, s, if p.light { 0.36 } else { 0.72 }, 1.0)
}

impl NativeChatView {
    /// Whether the strip shows the chip: a v1 coordinator offered the move to v2.
    pub(super) fn coordinator_v2_chip_shown(&self) -> bool {
        self.snapshot["coordinatorV2"]["eligible"] == true && !self.collab_guest()
    }

    pub(super) fn coordinator_v2_chip(
        &self,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.coordinator_v2_chip_shown() {
            return None;
        }
        let v2 = &self.snapshot["coordinatorV2"];
        let s = p.scale;
        let queued = v2["queued"] == true;
        let busy_coordinator = v2["busyCoordinator"] == true;
        let busy_threads = v2["busyThreadCount"].as_u64().unwrap_or(0) as usize;
        let busy = v2["idle"] != true;
        let waiting_on = if busy_coordinator || busy_threads > 0 {
            super::toolbar::busy_wait_phrase(busy_coordinator, busy_threads)
        } else {
            "active work".to_string()
        };
        let tone = chip_tone(p);
        let (icon, label, tooltip_text, ink, fill, edge) = if queued {
            (
                "titlebar/clock.svg",
                "Queued for v2",
                format!(
                    "Waiting for {waiting_on} to finish, then moving to Coordinator v2. Click to cancel."
                ),
                p.foreground,
                p.foreground.opacity(0.06),
                p.foreground.opacity(0.16),
            )
        } else {
            (
                ghostex_gx_core::protocol::coordinator_icon::COORDINATOR_ICON_PATH,
                "Coordinator v2 is out!",
                "New coordinators start on v2. This one keeps working as it is. Click to see what's new or migrate it.".to_string(),
                tone,
                tone.opacity(if p.light { 0.1 } else { 0.14 }),
                tone.opacity(0.4),
            )
        };
        let hover = if queued {
            p.foreground.opacity(0.1)
        } else {
            tone.opacity(if p.light { 0.16 } else { 0.22 })
        };
        Some(
            div()
                .id("chat-coordinator-v2-chip")
                .role(gpui::Role::Button)
                .aria_label(label)
                .flex()
                .items_center()
                .flex_shrink_0()
                .h(px(super::chat_pills::PILL_HEIGHT * s))
                .gap(px(5.0 * s))
                .px(px(9.0 * s))
                .rounded(px(super::chat_pills::PILL_RADIUS * s))
                .border(px(s))
                .border_color(edge)
                .bg(fill)
                .text_size(px(12.5 * s))
                .line_height(px(19.0 * s))
                .font_weight(FontWeight::MEDIUM)
                .whitespace_nowrap()
                .text_color(ink)
                .chat_cursor_pointer()
                .hover(move |style| style.bg(hover))
                .tooltip(move |window, cx| {
                    crate::app::native_sidebar::tooltips::compact_card_tooltip(
                        tooltip_text.clone(),
                        280.0,
                        window,
                        cx,
                    )
                })
                .child(
                    svg()
                        .path(icon)
                        .size(px(13.0 * s))
                        .flex_shrink_0()
                        .text_color(ink.opacity(0.9)),
                )
                .children(self.band_label(
                    super::pills_strip::SQUEEZE_CHIPS,
                    label,
                    FontWeight::MEDIUM,
                    12.5,
                    p,
                    cx,
                ))
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    if queued {
                        this.host("convertCoordinatorToV2", json!({ "cancel": true }), cx);
                    } else {
                        let busy_note = busy.then(|| {
                            format!("Busy right now ({waiting_on}), so the move waits until it goes idle.")
                        });
                        this.host(
                            "openCoordinatorV2Intro",
                            json!({ "busyNote": busy_note }),
                            cx,
                        );
                    }
                }))
                .into_any_element(),
        )
    }
}
