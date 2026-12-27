// C1 wave-1 deferred split: apps/desktop/src/app/helpers/agents_hub.rs (~3.4k
// lines) further divided into responsibility-scoped submodules (pure move,
// no logic changes). This file holds the workspace-tab agent icon/status
// visuals, the loading spinner paint helper, and the first-prompt-title
// blocking overlay. See docs/2026-08-22/repo-restructure/SPLITS.md C1.

use std::time::{SystemTime, UNIX_EPOCH};

use gpui::{
    AnyElement, Bounds, FontWeight, Hsla, InteractiveElement as _, IntoElement, ParentElement as _,
    Pixels, Styled as _, Window, div, px, rgb,
};
use gpui_component::v_flex;

use crate::app::helpers::chrome_color;
use crate::*;

pub(crate) fn paint_agent_gui_loading_spinner(bounds: Bounds<Pixels>, window: &mut Window) {
    let center_x = bounds.left().as_f32() + bounds.size.width.as_f32() / 2.0;
    let center_y = bounds.top().as_f32() + bounds.size.height.as_f32() / 2.0;
    let radius = 7.0;
    let elapsed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f32();
    let start_angle = elapsed * std::f32::consts::TAU * 1.35;
    let sweep = std::f32::consts::PI * 1.35;
    let end_angle = start_angle + sweep;
    let radii = gpui::point(px(radius), px(radius));
    let mut path = gpui::PathBuilder::stroke(px(1.6));
    path.move_to(gpui::point(
        px(center_x + radius * start_angle.cos()),
        px(center_y + radius * start_angle.sin()),
    ));
    path.arc_to(
        radii,
        px(0.0),
        sweep > std::f32::consts::PI,
        true,
        gpui::point(
            px(center_x + radius * end_angle.cos()),
            px(center_y + radius * end_angle.sin()),
        ),
    );
    if let Ok(path) = path.build() {
        window.paint_path(path, rgb(0xffffff).opacity(0.72));
    }
}

/// CDXC:Theming 2026-09-16 DECISION:
/// User: Agents tab split and merge drop areas should use light gray in light mode.
pub(crate) fn agents_drop_feedback_border_color() -> Hsla {
    chrome_color(0xffffff, 0x71717a).opacity(0.42).into()
}

pub(crate) fn agents_drop_group_feedback_color() -> Hsla {
    chrome_color(0xffffff, 0x000000).opacity(0.08).into()
}

pub(crate) fn agents_drop_split_feedback_color() -> Hsla {
    chrome_color(0xffffff, 0x000000).opacity(0.12).into()
}

/// What the two functions below take for a coordinator in place of its agent's key, so a list of
/// sessions marks it with the coordinator icon, as the sidebar does.
pub(crate) const COORDINATOR_AGENT_ICON: &str = "coordinator";

pub(crate) fn workspace_tab_agent_icon_path(agent_icon: &str) -> Option<&'static str> {
    match agent_icon {
        // `COORDINATOR_AGENT_ICON`, spelled out: the web build copies this function without the
        // constant, and the bare name would then match every agent.
        "coordinator" => Some(ghostex_gx_core::protocol::coordinator_icon::COORDINATOR_ICON_PATH),
        "amp-cli" => Some("agent-icons/amp-cli.svg"),
        "antigravity-cli" => Some("agent-icons/antigravity-cli.svg"),
        "browser" => Some("agent-icons/browser.svg"),
        "claude" => Some("agent-icons/claude.svg"),
        // An orange cloud (CDXC:ClaudeCloud 2026-10-29 in gx-core sidebar_menu/agent_logos.rs).
        "claude-cloud" => Some("agent-icons/claude-cloud.svg"),
        "codebuddy" => Some("agent-icons/codebuddy.svg"),
        "command-code" => Some("agent-icons/command-code.svg"),
        "cursor-cli" => Some("agent-icons/cursor-cli.svg"),
        "codex" => Some("agent-icons/codex.svg"),
        "copilot" => Some("agent-icons/copilot.svg"),
        "mastra" => Some("agent-icons/mastra.svg"),
        "neon" => Some("agent-icons/neon.svg"),
        "zcode" => Some("agent-icons/zcode.svg"),
        "devin" => Some("agent-icons/devin.svg"),
        "dsh" => Some("agent-icons/dsh.svg"),
        "empryo" => Some("agent-icons/empryo.svg"),
        "factory-droid" => Some("agent-icons/factory-droid.svg"),
        "freebuff" => Some("agent-icons/freebuff.svg"),
        "fx" => Some("agent-icons/fx.svg"),
        "acp" => Some("agent-icons/acp.svg"),
        "grok-build" => Some("agent-icons/grok-build.svg"),
        "hermes-agent" => Some("agent-icons/hermes-agent.svg"),
        "kimi" => Some("agent-icons/kimi.svg"),
        "kiro" => Some("agent-icons/kiro.svg"),
        "muse" => Some("agent-icons/muse.svg"),
        "omp" => Some("agent-icons/omp.svg"),
        "openclaude" => Some("agent-icons/openclaude.svg"),
        "opencode" => Some("agent-icons/opencode.svg"),
        "pi" => Some("agent-icons/pi.svg"),
        "qoder" => Some("agent-icons/qoder.svg"),
        "rovo-dev" => Some("agent-icons/rovo-dev.svg"),
        _ => None,
    }
}

pub(crate) fn workspace_tab_agent_svg_size(agent_icon: &str) -> f32 {
    match agent_icon {
        "amp-cli" => 12.0,
        "codex" | "copilot" | "pi" => 10.5,
        "claude" => 11.0,
        // The cloud is wide and short, so it takes more of its box to read at a logo's weight.
        "claude-cloud" => 13.0,
        _ => 11.5,
    }
}

pub(crate) fn workspace_tab_agent_icon_accent_color(agent_icon: &str) -> u32 {
    match agent_icon {
        "amp-cli" => 0xffffff,
        "antigravity-cli" => 0x749bff,
        "browser" => 0x82b7ff,
        "claude" => 0xd97757,
        "claude-cloud" => 0xd67556,
        "codebuddy" => 0x72d6ff,
        "command-code" => 0x22d3ee,
        "cursor-cli" => 0xedecec,
        "codex" => 0xffffff,
        "copilot" => 0xffffff,
        "mastra" => 0xffffff,
        "neon" => 0x37c38f,
        "zcode" => {
            if crate::app::helpers::titlebar::CHROME_LIGHT_APPEARANCE
                .load(std::sync::atomic::Ordering::Relaxed)
            {
                0x000000
            } else {
                0xffffff
            }
        }
        "devin" => 0x3ea6ff,
        "empryo" => 0x1fa31d,
        "factory-droid" => 0xff7a1a,
        "grok-build" => 0xffffff,
        "hermes-agent" => 0xf3c46b,
        "kimi" => 0x7b6cf6,
        "kiro" => 0xa6e3ff,
        "muse" => 0x0082fb,
        "omp" => 0xc8ff62,
        "openclaude" => 0xf0a68a,
        "opencode" => 0x6d96c0,
        "pi" => 0xc8ff62,
        "qoder" => 0xa991ff,
        "rovo-dev" => 0x4fc3a1,
        _ => 0xffffff,
    }
}

/// The same agent glyph on a chrome surface rather than a workspace tab: several agents' accent is
/// white or near-white, which is invisible on a light popup or page, so those two turn to ink.
pub(crate) fn chrome_agent_icon_color(agent_icon: &str) -> gpui::Rgba {
    let accent = workspace_tab_agent_icon_accent_color(agent_icon);
    match accent {
        0xffffff | 0xedecec => chrome_color(accent, 0x262626),
        _ => rgb(accent),
    }
}

/// Blocking pane overlay shown while gxserver generates a session's
/// first-prompt title, ported from the managed AppKit pane overlay.
///
/// CDXC:SessionTitles 2026-07-26:
/// While Ghostex generates a session title the terminal pane shows a centered
/// dimming overlay with white medium-weight status text and a smaller dim
/// Escape hint. The overlay is a normal absolutely-positioned child of the
/// body it covers, and it occludes pointer input for exactly that rectangle so
/// clicks cannot reach the suppressed terminal underneath. Keyboard input stays
/// with the terminal element, which consumes everything except Escape until
/// generation finishes or is cancelled.
pub(crate) fn render_agents_first_prompt_title_overlay(
    pane_id: WorkspacePaneId,
    session_id: TerminalSessionId,
) -> AnyElement {
    // CDXC:Theming 2026-11-20 (helpers/chrome_palette.rs): under window glass the dimming is a
    // veil of the work area's colour instead of black, and the text the theme's ink so it still
    // reads on a light veil. Glass off, unchanged.
    let ink: gpui::Hsla = if crate::app::helpers::window_glass_active() {
        crate::app::helpers::chrome_ink().into()
    } else {
        rgb(0xffffff).into()
    };
    v_flex()
        .id(format!(
            "ghostex-gpui-terminal-first-prompt-title-overlay-{}-{}",
            pane_id.0, session_id.0
        ))
        .occlude()
        .absolute()
        .inset_0()
        .items_center()
        .justify_center()
        .bg(crate::app::helpers::glass_veil(
            rgb(0x000000).opacity(0.58).into(),
        ))
        .child(
            div()
                .text_size(px(17.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(ink.opacity(0.96))
                .child("Generating title"),
        )
        .child(
            div()
                .mt(px(5.0))
                .text_size(px(12.0))
                .font_weight(FontWeight::NORMAL)
                .text_color(ink.opacity(0.58))
                .child("(ESC to Cancel)"),
        )
        .into_any_element()
}
