//! The colours, fonts and sizes of the chat's body text: your messages, an agent's thinking and its
//! reply, at the Text strength and Show thinking in grey settings (Text strength alone sets how
//! bright a reply reads; Grey thinking only greys the thinking).
//!
//! The file depends only on gpui, serde_json and the chat core, so Settings includes it as its own
//! module for the preview on the Interface page (`settings_modal/tabs/theme/chat_preview.rs`): the
//! Settings page also builds into the standalone modal demo, which has no chat renderer to call
//! into. The transcript draws from these same answers, so the preview cannot drift from it.
//!
//! SEE-ALSO: apps/desktop/src/app/native_chat/appearance.rs (`thinking_lane`, `reply_lane`),
//! apps/mobile/app/src/chat/native/transcript/theme.ts (`strengthenedText`).
use gpui::{Hsla, rgb};
use std::sync::LazyLock;

/// Default chat body font: `.SystemUIFont` on Linux (so CJK fallback resolves cleanly through
/// the system font stack instead of falling back from pure-Latin DM Sans), and `DM Sans` on
/// macOS and Windows.
#[cfg(target_os = "linux")]
pub(crate) const CHAT_BODY_FONT: &str = ".SystemUIFont";
#[cfg(not(target_os = "linux"))]
pub(crate) const CHAT_BODY_FONT: &str = "DM Sans";
pub(crate) const CHAT_MONO_FONT: &str = "JetBrainsMono Nerd Font";

pub(crate) const PROSE_SIZE: f32 = 14.0;
pub(crate) const PROSE_LINE_HEIGHT: f32 = 22.75;

/// The user's message bubble, before the zoom.
pub(crate) const USER_BUBBLE_RADIUS: f32 = crate::app::window::native_modal_kit::UI_RADIUS_CHAT;
pub(crate) const USER_BUBBLE_PADDING: f32 = 12.0;

/// How far the bubble's fill steps off the chat background: toward white in dark mode, toward black
/// in light mode.
pub(crate) const INPUT_STEP_DARK: f32 = 0.03;
pub(crate) const INPUT_STEP_LIGHT: f32 = 0.032;

/// Your bubble's blue (`ChatAppearance::user_message`, the Settings chat preview): lighter over a
/// dark chat so it reads as blue, not navy.
const USER_BUBBLE_BLUE_DARK: u32 = 0x4a90d9;
const USER_BUBBLE_BLUE_LIGHT: u32 = 0x3b82f6;
/// How much of that blue lies over the chat background.
const USER_BUBBLE_SHARE_DARK: f32 = 0.30;
const USER_BUBBLE_SHARE_LIGHT: f32 = 0.12;

/// Your bubble's blue and how much of it covers the chat background, in one appearance.
pub(crate) fn user_bubble_blue(light: bool) -> (u32, f32) {
    if light {
        (USER_BUBBLE_BLUE_LIGHT, USER_BUBBLE_SHARE_LIGHT)
    } else {
        (USER_BUBBLE_BLUE_DARK, USER_BUBBLE_SHARE_DARK)
    }
}

/// The gap below an agent's thinking, before the zoom.
pub(crate) const THINKING_GAP: f32 = 13.0;

/// Inline code's sideways padding and corner radius come from the shared Markdown appearance too.
fn inline_code_visual() -> &'static serde_json::Value {
    static VISUAL: LazyLock<serde_json::Value> = LazyLock::new(|| {
        let visual: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../../packages/gx-chat-core/visual/markdown-visual.json"
        ))
        .expect("shared Markdown appearance");
        visual["inlineCode"].clone()
    });
    &VISUAL
}

fn inline_code_number(name: &str) -> f32 {
    inline_code_visual()[name]
        .as_f64()
        .unwrap_or_else(|| panic!("inline code's {name}")) as f32
}

/// The chat's drawing scale at Default chat zoom `percent`.
pub(crate) fn zoom_scale(percent: f32) -> f32 {
    percent / 100.0
}

/// Inline code's sideways padding, before the zoom.
pub(crate) fn inline_code_padding_x() -> f32 {
    inline_code_number("paddingX")
}

/// Inline code's corner radius, before the zoom.
pub(crate) fn inline_code_radius() -> f32 {
    inline_code_number("radius")
}

/// Inline code's size as a share of the prose around it.
pub(crate) fn inline_code_font_scale() -> f32 {
    inline_code_number("fontScale")
}

/// Inline code's fill.
pub(crate) fn inline_code_fill(light: bool) -> Hsla {
    rgb(if light { 0xefeff0 } else { 0x272727 }).into()
}

/// The theme roles that recolour the chat's body text and your message (Text, Grey text and Your
/// messages; packages/settings-catalog/src/theme_roles.rs), each `None` while the role keeps the
/// chat's own colour. `ChatAppearance::with_theme_roles` and the Settings preview both read them
/// here, so the preview shows what the chat draws.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct ChatTextRoles {
    pub(crate) text: Option<Hsla>,
    pub(crate) muted_text: Option<Hsla>,
    pub(crate) user_message: Option<Hsla>,
}

impl ChatTextRoles {
    /// The roles `role` answers: a role's colour in this appearance, or `None` when it is not set.
    pub(crate) fn read(role: impl Fn(&str) -> Option<Hsla>) -> Self {
        Self {
            text: role("text"),
            muted_text: role("mutedText"),
            user_message: role("userMessage"),
        }
    }
}

/// The chat's text colours in one appearance.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ChatTextColors {
    pub(crate) foreground: Hsla,
    pub(crate) primary: Hsla,
    pub(crate) prose: Hsla,
    pub(crate) muted: Hsla,
    pub(crate) light: bool,
}

impl ChatTextColors {
    pub(crate) fn for_variant(light: bool) -> Self {
        let color =
            |dark: u32, light_color: u32| rgb(if light { light_color } else { dark }).into();
        Self {
            foreground: color(0xfcfcfc, 0x27272a),
            primary: color(0xb4b8c0, 0x27272a),
            prose: color(0xb4b8c0, 0x4d4d50),
            muted: color(0x9e9e9e, 0x71717b),
            light,
        }
    }

    /// These colours under the theme roles: Text sets every body text colour, Grey text the muted one.
    pub(crate) fn with_roles(mut self, roles: ChatTextRoles) -> Self {
        if let Some(text) = roles.text {
            self.foreground = text;
            self.primary = text;
            self.prose = text;
        }
        if let Some(muted) = roles.muted_text {
            self.muted = muted;
        }
        self
    }

    /// A body text colour at Text strength `percent` (CDXC:SessionChat 2026-10-31 in
    /// packages/gx-chat-core/src/transcript/text_strength.rs).
    pub(crate) fn strengthened(&self, color: Hsla, percent: u8) -> Hsla {
        if percent == 0 {
            return color;
        }
        let base = gpui::Rgba::from(color);
        let [r, g, b] = ghostex_gx_chat_core::transcript::text_strength::strengthened_channels(
            [base.r, base.g, base.b],
            percent,
            self.light,
        );
        gpui::Rgba { r, g, b, a: base.a }.into()
    }

    /// A user message's text.
    pub(crate) fn user_prose(&self, percent: u8) -> Hsla {
        self.strengthened(self.primary, percent)
    }

    /// Your message's text under Your messages Band: a third of the way from the foreground to the
    /// bubble's text, so it reads brighter than the agent's prose.
    pub(crate) fn user_style_prose(&self, percent: u8) -> Hsla {
        let foreground = gpui::Rgba::from(self.foreground);
        let primary = gpui::Rgba::from(self.primary);
        let third = |from: f32, to: f32| from + (to - from) / 3.0;
        let color = gpui::Rgba {
            r: third(foreground.r, primary.r),
            g: third(foreground.g, primary.g),
            b: third(foreground.b, primary.b),
            a: foreground.a,
        };
        self.strengthened(color.into(), percent)
    }

    /// An agent's thinking: Text strength leaves it alone, so it stays apart from the reply. Light
    /// mode always mutes it; dark mode draws it like the answer unless Grey thinking is on.
    pub(crate) fn thinking(&self, muted_thinking: bool) -> Hsla {
        if muted_thinking || self.light {
            self.muted
        } else {
            self.primary
        }
    }

    /// An agent's reply before Text strength: the standard prose colour, whether or not Grey
    /// thinking is on.
    ///
    /// CDXC:SessionChat 2026-11-09 DECISION:
    /// User: "text strength slider in settings doesn't do anything for the agent replies please fix". With Show thinking in grey on, a reply used to start from the full foreground (#fcfcfc in dark mode), so the slider had nothing left to raise and did nothing for replies. A reply now always starts from the standard prose colour and Text strength alone takes it up to full white or black; Grey thinking only greys the thinking, so the two still read apart once the reply is raised.
    /// SEE-ALSO: apps/mobile/app/src/chat/native/transcript/MessageRow.tsx (`proseColor`).
    pub(crate) fn reply_base(&self) -> Hsla {
        self.prose
    }

    /// An agent's reply at Text strength `percent`.
    pub(crate) fn reply_prose(&self, percent: u8) -> Hsla {
        self.strengthened(self.reply_base(), percent)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_strength_raises_the_reply_and_your_message_but_never_thinking() {
        for light in [false, true] {
            let colors = ChatTextColors::for_variant(light);
            for muted in [false, true] {
                let thinking = colors.thinking(muted);
                assert_ne!(colors.reply_prose(100), thinking, "{light} {muted}");
                // Thinking's colour takes no strength to compute at all.
                assert_eq!(colors.thinking(muted), thinking);
            }
            assert_ne!(colors.user_prose(100), colors.user_prose(0));
            assert_ne!(colors.reply_prose(100), colors.reply_prose(0));
        }
    }

    #[test]
    fn full_strength_is_full_white_in_dark_mode_and_full_black_in_light_mode() {
        let dark = gpui::Rgba::from(ChatTextColors::for_variant(false).reply_prose(100));
        assert!(dark.r > 0.99 && dark.g > 0.99 && dark.b > 0.99);
        let light = gpui::Rgba::from(ChatTextColors::for_variant(true).reply_prose(100));
        assert!(light.r < 0.01 && light.g < 0.01 && light.b < 0.01);
    }

    #[test]
    fn grey_thinking_mutes_thinking_and_leaves_the_reply_to_text_strength() {
        let colors = ChatTextColors::for_variant(false);
        assert_eq!(colors.thinking(true), colors.muted);
        assert_eq!(colors.thinking(false), colors.primary);
        assert_eq!(colors.reply_base(), colors.prose);
    }

    #[test]
    fn inline_code_has_a_size_from_the_shared_appearance() {
        assert!(inline_code_font_scale() > 0.0);
        assert!(inline_code_padding_x() > 0.0);
        assert!(inline_code_radius() > 0.0);
    }

    #[test]
    fn the_zoom_is_the_percent_exactly() {
        assert_eq!(zoom_scale(100.0), 1.0);
        assert_eq!(zoom_scale(70.0), 0.7);
        assert_eq!(zoom_scale(200.0), 2.0);
    }
}
