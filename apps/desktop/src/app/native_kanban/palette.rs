//! The native Kanban's colours and type, taken from the native chat's appearance so the board and
//! the chat read as one app, with the chat's frosted treatment under window glass.
//!
//! CDXC:ProjectBoard 2026-11-10 WHY:
//! The board is the Beads view's Board layout and is muted to match its Tree (the pitch's 05-board): grey lane glyphs, mono priority tags and grey label chips instead of coloured lane dots, priority bars and label dots. The agent line's dot is grey: the board's link state says only whether the linked session is live, not whether its agent is working, so there is nothing yet to colour green.

use gpui::{Hsla, Window, rgb};

use crate::app::native_chat::appearance::ChatAppearance;
use crate::app::native_chat::chat_text_look::user_bubble_blue;
use crate::app::native_sidebar::status::{FAILED_COLOR, WORKING_COLOR};

/// The Beads cards amber in dark mode (`native_beads/cards.rs`).
const BEADS_AMBER_DARK: u32 = 0xe7b85b;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum KanbanCardStatusTone {
    Neutral,
    InProgress,
    Review,
    Blocked,
    Done,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct KanbanCardStatusSurface {
    pub(crate) bg: Hsla,
    pub(crate) hover: Hsla,
    pub(crate) border: Hsla,
}

#[derive(Clone)]
pub(crate) struct KanbanPalette {
    pub(crate) glass: bool,
    pub(crate) light: bool,
    pub(crate) font: String,
    /// The page fill; transparent under glass so the frosted work area shows through.
    pub(crate) page: Hsla,
    pub(crate) lane: Hsla,
    pub(crate) lane_drop: Hsla,
    pub(crate) card: Hsla,
    pub(crate) card_hover: Hsla,
    pub(crate) control: Hsla,
    pub(crate) control_hover: Hsla,
    pub(crate) panel: Hsla,
    pub(crate) border: Hsla,
    pub(crate) border_strong: Hsla,
    pub(crate) foreground: Hsla,
    pub(crate) primary: Hsla,
    pub(crate) muted: Hsla,
    pub(crate) faint: Hsla,
    pub(crate) accent: Hsla,
    pub(crate) danger: Hsla,
    pub(crate) button: Hsla,
    pub(crate) button_text: Hsla,
    status_neutral: Hsla,
    status_in_progress: Hsla,
    status_review: Hsla,
    status_blocked: Hsla,
    status_done: Hsla,
}

impl From<&KanbanPalette> for crate::app::window::native_modal_kit::MarkdownColors {
    fn from(p: &KanbanPalette) -> Self {
        Self {
            light: p.light,
            foreground: p.foreground,
            muted: p.muted,
            panel: p.card,
            hairline: p.border,
        }
    }
}

fn ink(light: bool, alpha: f32) -> Hsla {
    Hsla::from(rgb(if light { 0x000000 } else { 0xffffff })).opacity(alpha)
}

fn step(color: Hsla, light: bool, amount: f32) -> Hsla {
    Hsla {
        l: if light {
            (color.l - amount).max(0.0)
        } else {
            (color.l + amount).min(1.0)
        },
        ..color
    }
}

fn blend_rgba(base: Hsla, over: Hsla, share: f32) -> Hsla {
    let base = gpui::Rgba::from(base);
    let over = gpui::Rgba::from(over);
    let mix = |from: f32, to: f32| from + (to - from) * share;
    gpui::Rgba {
        r: mix(base.r, over.r),
        g: mix(base.g, over.g),
        b: mix(base.b, over.b),
        a: base.a,
    }
    .into()
}

impl KanbanPalette {
    pub(crate) fn current(window: &Window) -> Self {
        let glass = crate::app::helpers::window_glass_active_in(window);
        let chat = ChatAppearance::current(&serde_json::Value::Null);
        let light = chat.light;
        let (page, lane, card, control, panel, border) = if glass {
            (
                gpui::transparent_black(),
                ink(light, if light { 0.03 } else { 0.04 }),
                ink(light, if light { 0.04 } else { 0.06 }),
                ink(light, if light { 0.04 } else { 0.06 }),
                ink(light, if light { 0.03 } else { 0.05 }),
                ink(light, 0.08),
            )
        } else {
            // Opaque, the lanes are the Settings window's surface and the cards, controls and
            // panels its raised panel (CDXC:DesignSystem 2026-12-14 on `SettingsBackdrop`).
            let settings = crate::app::helpers::SettingsBackdrop::current();
            (
                chat.background,
                settings.surface,
                settings.card,
                settings.card,
                settings.card,
                settings.line,
            )
        };
        // CDXC:DesignSystem 2026-12-09 DECISION: User picked "Hover: one 4% wash everywhere?" on
        // the UI consistency page: cards and controls hover one UI-scale wash above their rest
        // fill (they were 3 to 6% above it).
        let wash = crate::app::window::native_modal_kit::UI_HOVER_WASH_ALPHA;
        let card_hover = if glass {
            ink(light, if light { 0.04 + wash } else { 0.06 + wash })
        } else {
            step(card, light, wash)
        };
        let control_hover = if glass {
            ink(light, if light { 0.04 + wash } else { 0.06 + wash })
        } else {
            step(control, light, wash)
        };
        let (blue_hex, _) = user_bubble_blue(light);
        Self {
            glass,
            light,
            font: chat.font.clone(),
            page,
            lane,
            lane_drop: if glass {
                ink(light, if light { 0.06 } else { 0.08 })
            } else {
                step(lane, light, 0.03)
            },
            card,
            card_hover,
            control,
            control_hover,
            panel,
            // The Borders theme role, when set (helpers/theme_roles.rs).
            border: crate::app::helpers::theme_role_or("border", light, border),
            border_strong: ink(light, if light { 0.16 } else { 0.18 }),
            foreground: chat.foreground,
            primary: chat.primary,
            muted: chat.muted,
            faint: chat.muted.opacity(0.7),
            accent: chat.accent,
            danger: chat.error(),
            button: chat.control_primary,
            button_text: rgb(if light { 0xffffff } else { 0x0d0d0d }).into(),
            status_neutral: chat.muted,
            status_in_progress: rgb(blue_hex).into(),
            status_review: rgb(if light {
                WORKING_COLOR
            } else {
                BEADS_AMBER_DARK
            })
            .into(),
            status_blocked: if light {
                ChatAppearance::own_error(true)
            } else {
                rgb(FAILED_COLOR).into()
            },
            status_done: ChatAppearance::own_success(light),
        }
    }

    pub(crate) fn status_color(&self, tone: KanbanCardStatusTone) -> Hsla {
        match tone {
            KanbanCardStatusTone::Neutral => self.status_neutral,
            KanbanCardStatusTone::InProgress => self.status_in_progress,
            KanbanCardStatusTone::Review => self.status_review,
            KanbanCardStatusTone::Blocked => self.status_blocked,
            KanbanCardStatusTone::Done => self.status_done,
        }
    }

    pub(crate) fn status_tint(&self, tone: KanbanCardStatusTone) -> KanbanCardStatusSurface {
        if tone == KanbanCardStatusTone::Neutral {
            return KanbanCardStatusSurface {
                bg: self.card,
                hover: self.card_hover,
                border: self.border,
            };
        }
        let color = self.status_color(tone);
        if self.glass {
            KanbanCardStatusSurface {
                bg: color.opacity(if self.light { 0.09 } else { 0.12 }),
                hover: color.opacity(if self.light { 0.13 } else { 0.16 }),
                border: color.opacity(if self.light { 0.22 } else { 0.24 }),
            }
        } else {
            let bg = blend_rgba(self.card, color, if self.light { 0.07 } else { 0.09 });
            let hover = step(
                bg,
                self.light,
                crate::app::window::native_modal_kit::UI_HOVER_WASH_ALPHA,
            );
            let border = blend_rgba(self.border, color, if self.light { 0.22 } else { 0.20 });
            KanbanCardStatusSurface { bg, hover, border }
        }
    }
}
