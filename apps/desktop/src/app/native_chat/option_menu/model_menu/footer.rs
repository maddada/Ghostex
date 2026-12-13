//! Single-line sizing for each group of footer buttons.

use super::style::BUTTON_GAP;
use crate::app::native_chat::appearance::ChatAppearance;
use gpui::{TextRun, Window, px};
use serde_json::Value;

pub(super) const BUTTON_PADDING: f32 = 4.0;
pub(super) const VALUE_GAP: f32 = 4.0;
pub(super) const ICON_SIZE: f32 = 14.0;

/// CDXC:SessionChat 2026-12-13 DECISION:
/// Q1587, Q1589: keep the four controls on one row, use a map for Plan and show values when
/// they fit. Fold the switch labels together, then Context, and keep Reasoning as long as possible.
/// The full value remains in the tooltip and accessible name. Phone: ModelMenuTray.tsx.
pub(super) fn compact_buttons(
    settings: &[Value],
    appearance: &ChatAppearance,
    window: &Window,
) -> Vec<bool> {
    let scale = appearance.scale;
    let measure = |value: &str| {
        let run = TextRun {
            len: value.len(),
            font: gpui::font(appearance.font.clone()),
            ..Default::default()
        };
        f32::from(
            window
                .text_system()
                .shape_line(value.to_owned().into(), px(12.0 * scale), &[run], None)
                .width,
        )
        .ceil()
            / scale
    };
    // Actual card width less the border, tray padding and gaps between buttons.
    let available = (f32::from(window.viewport_size().width) - 2.0) / scale
        - 8.0
        - BUTTON_GAP * settings.len().saturating_sub(1) as f32;
    let mut used = 0.0;
    let mut labels = Vec::with_capacity(settings.len());
    for setting in settings {
        let icon = setting["icon"].as_str();
        let label = setting["label"].as_str().unwrap_or_default();
        let value = setting["valueLabel"].as_str().unwrap_or_default();
        used += 2.0 * BUTTON_PADDING
            + match icon {
                Some("reasoning" | "context" | "fast" | "plan" | "account") => ICON_SIZE,
                _ => measure(label),
            };
        let width = if value.is_empty() {
            0.0
        } else {
            VALUE_GAP + measure(value)
        };
        used += width;
        labels.push((icon, width));
    }
    let mut compact = vec![false; settings.len()];
    for group in [&["fast", "plan"][..], &["context"], &["reasoning"]] {
        if used <= available {
            break;
        }
        for (index, (icon, width)) in labels.iter().enumerate() {
            if icon.is_some_and(|name| group.contains(&name)) {
                used -= width;
                compact[index] = true;
            }
        }
    }
    compact
}
