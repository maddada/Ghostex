//! The chat box's shared metrics (`packages/gx-chat-core/visual/composer-animation.json`): its line
//! height and row gap, and the timing and curve the pill strip and the chat's folds move with.
//! The box itself changes height at once.

use serde::Deserialize;
use std::sync::LazyLock;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ComposerAnimationMetrics {
    pub duration_ms: f32,
    pub easing: [f32; 4],
    pub line_height_px: f32,
    pub row_gap_px: f32,
}

pub(super) static METRICS: LazyLock<ComposerAnimationMetrics> = LazyLock::new(|| {
    serde_json::from_str(include_str!(
        "../../../../../packages/gx-chat-core/visual/composer-animation.json"
    ))
    .expect("shared composer animation metrics")
});

/// CSS `cubic-bezier(x1, y1, x2, y2)` at `t`: solve x(u) = t, then read y(u).
pub(super) fn eased(easing: &[f32; 4], t: f32) -> f32 {
    let curve = |a: f32, b: f32, u: f32| {
        let v = 1.0 - u;
        3.0 * a * v * v * u + 3.0 * b * v * u * u + u * u * u
    };
    let slope = |a: f32, b: f32, u: f32| {
        let v = 1.0 - u;
        3.0 * a * (v * v - 2.0 * v * u) + 3.0 * b * (2.0 * v * u - u * u) + 3.0 * u * u
    };
    let mut u = t.clamp(0.0, 1.0);
    for _ in 0..6 {
        let derivative = slope(easing[0], easing[2], u);
        if derivative.abs() < 1e-5 {
            break;
        }
        u = (u - (curve(easing[0], easing[2], u) - t) / derivative).clamp(0.0, 1.0);
    }
    curve(easing[1], easing[3], u)
}
