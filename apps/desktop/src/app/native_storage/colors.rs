//! The map's colours, after disktree's palette (`crates/disktree-app/src/palette.rs`,
//! https://github.com/tobi/disktree, MIT License, Copyright (c) 2026 Tobi Lütke): a tile's hue says
//! what kind of data it is, every hue at the same muted saturation and lightness so no block stands
//! out by accident, deeper tiles a little lighter so nesting reads without borders, and space that
//! can be won back drawn as a hatch over any hue, so "what is it" and "can it go" read apart.

use gpui::{Hsla, Rgba, hsla};

/// The kinds the scanner names (`ScanNode::category`), in legend order: (id, legend label).
pub(crate) const LEGEND: [(&str, &str); 8] = [
    ("code", "Code"),
    ("agentScratch", "Agent work"),
    ("toolchain", "Toolchains"),
    ("cache", "Cache"),
    ("git", "Git data"),
    ("synced", "Synced folders"),
    ("media", "Media"),
    ("documents", "Documents"),
];

/// The Age view's steps, newest first.
pub(crate) const AGES: [&str; 5] = [
    "This week",
    "This month",
    "Half a year",
    "This year",
    "Older",
];

/// Which of `AGES` something last changed at `modified_ms` is in.
pub(crate) fn age_bucket(modified_ms: i64, now_ms: i64) -> usize {
    match (now_ms - modified_ms).max(0) / 86_400_000 {
        0..7 => 0,
        7..30 => 1,
        30..182 => 2,
        182..365 => 3,
        _ => 4,
    }
}

/// The hue a category is drawn in and how much colour it carries.
fn hue(category: Option<&str>) -> (f32, f32) {
    match category {
        Some("code") => (0.605, 1.0),
        Some("agentScratch") => (0.065, 1.0),
        Some("toolchain") => (0.415, 1.0),
        Some("synced") => (0.535, 1.0),
        Some("git") => (0.955, 1.0),
        Some("media") => (0.745, 1.0),
        Some("cache") => (0.125, 0.95),
        Some("documents") => (0.6, 0.18),
        _ => (0.6, 0.08),
    }
}

/// Linear interpolation in RGB, so a colour stepping toward grey doesn't swing around the wheel.
pub(crate) fn mix(from: Hsla, to: Hsla, t: f32) -> Hsla {
    let t = t.clamp(0.0, 1.0);
    let (a, b): (Rgba, Rgba) = (from.into(), to.into());
    let lerp = |a: f32, b: f32| (b - a).mul_add(t, a);
    Hsla::from(Rgba {
        r: lerp(a.r, b.r),
        g: lerp(a.g, b.g),
        b: lerp(a.b, b.b),
        a: lerp(a.a, b.a),
    })
}

/// The colours one frame of the map uses.
#[derive(Clone, Copy)]
pub(crate) struct MapColors {
    light: bool,
    /// The surface fills are pulled toward, so each theme tints them.
    surface: Hsla,
    pub(crate) label: Hsla,
    pub(crate) label_dim: Hsla,
    pub(crate) hatch: Hsla,
    pub(crate) hover: Hsla,
    /// The outline of what is selected.
    pub(crate) picked: Hsla,
}

impl MapColors {
    pub(crate) fn new(light: bool, surface: Hsla, ink: Hsla) -> Self {
        Self {
            light,
            surface,
            label: ink.opacity(0.92),
            label_dim: ink.opacity(0.6),
            hatch: if light {
                ink.opacity(0.16)
            } else {
                ink.opacity(0.14)
            },
            hover: ink.opacity(0.6),
            picked: ink,
        }
    }

    /// A tile of `category`, `depth` levels into the view.
    pub(crate) fn category_fill(&self, category: Option<&str>, depth: u32) -> Hsla {
        let (h, chroma) = hue(category);
        let step = depth.min(4) as f32;
        let (s, l) = if self.light {
            (0.30 * chroma, step.mul_add(-0.03, 0.84))
        } else {
            (0.26 * chroma, step.mul_add(0.028, 0.215))
        };
        mix(hsla(h, s, l, 1.0), self.surface, 0.12)
    }

    /// The legend swatch and a top-level folder's strip: the category's saturated hue.
    pub(crate) fn category_accent(&self, category: Option<&str>) -> Hsla {
        let (h, chroma) = hue(category);
        if self.light {
            hsla(h, 0.45 * chroma, 0.46, 1.0)
        } else {
            hsla(h, 0.42 * chroma, 0.52, 1.0)
        }
    }

    /// Age view: a tile last changed at `modified_ms`.
    pub(crate) fn age_fill(&self, modified_ms: i64, now_ms: i64, depth: u32) -> Hsla {
        self.age_bucket_fill(age_bucket(modified_ms, now_ms), depth)
    }

    /// One of `AGES`: newest warm and saturated, oldest grey.
    pub(crate) fn age_bucket_fill(&self, bucket: usize, depth: u32) -> Hsla {
        let fade = bucket as f32 / 4.0;
        let step = depth.min(4) as f32;
        let (s, l) = if self.light {
            (
                (1.0 - fade).mul_add(0.36, 0.04),
                step.mul_add(-0.03, 0.74 + fade * 0.1),
            )
        } else {
            (
                (1.0 - fade).mul_add(0.34, 0.03),
                step.mul_add(0.028, 0.29 - fade * 0.09),
            )
        };
        mix(hsla(0.58, s, l, 1.0), self.surface, 0.1)
    }

    /// A tile filled with `fill` once it, or a folder it is in, is selected.
    pub(crate) fn picked_fill(&self, fill: Hsla) -> Hsla {
        mix(fill, self.label, 0.18)
    }
}
