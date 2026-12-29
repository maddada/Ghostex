//! The Settings surface tokens (`.ghostex-settings-shadcn.settings-modal-dialog` in
//! packages/core-ui/styles.css (deleted 2026-11-06), the light block in styles/settings-light.css (deleted 2026-11-06) and the glass block
//! in styles/modals-glass.css (deleted 2026-11-06)), resolved from the app modal palette.
use super::super::native_modal_kit::*;
use gpui::{Rgba, rgb};

/// The face Settings is drawn in. The React modal asks for `--font-sans`
/// (`'Inter Variable', sans-serif`) and the modal host page never loads Inter Variable, so CEF
/// draws Settings, its dropdowns and its tooltips in Chromium's default sans-serif face: Arial on
/// Windows, Helvetica on macOS. Its `font-weight: 500` falls back to the regular face there, so the
/// medium labels (active rail rows, section titles) read regular. The Pick Color dialog is the
/// exception: portaled to the page body, it uses the system UI stack (`MODAL_UI_FONT`).
pub(crate) const SETTINGS_FONT: &str = if cfg!(target_os = "windows") {
    "Arial"
} else if cfg!(target_os = "macos") {
    "Helvetica"
} else {
    MODAL_UI_FONT
};

/// Settings is not tinted by the theme chrome like the `.gx-app-modal` dialogs: its dark surface
/// is the fixed `#0d0d0d` (CDXC:Settings 2026-09-09 DECISION in styles.css (deleted 2026-11-06)) and its light surface
/// the fixed `#f5f5f5`. Under window glass the frosted palette of the other native modals applies.
#[derive(Clone, Copy)]
pub(crate) struct SettingsPalette {
    /// The palette the shared kit controls draw with.
    pub(crate) modal: ModalPalette,
    pub(crate) light: bool,
    pub(crate) glass: bool,
    /// `--settings-surface`: the window.
    pub(crate) surface: Rgba,
    /// `--settings-raised`: the rail, cards, inputs and select triggers.
    pub(crate) raised: Rgba,
    /// `--settings-raised-hover`: hovered rows, the unchecked switch track, `--accent`.
    pub(crate) raised_hover: Rgba,
    /// `--settings-hairline` (also `--border` and `--input`).
    pub(crate) hairline: Rgba,
    pub(crate) foreground: Rgba,
    /// `--muted-foreground`.
    pub(crate) muted: Rgba,
    /// `--primary`: the slider range.
    pub(crate) primary: Rgba,
    pub(crate) destructive: Rgba,
    /// `--settings-accent`: the advanced-row arrow.
    pub(crate) settings_accent: Rgba,
    /// `--settings-focus-border-color`.
    pub(crate) focus_border: Rgba,
    /// `--settings-popup-background`, `--settings-popup-border`, `--settings-popup-selected`.
    pub(crate) popup_background: Rgba,
    pub(crate) popup_border: Rgba,
    pub(crate) popup_selected: Rgba,
    pub(crate) popup_selected_foreground: Rgba,
    /// `--accent` inside the portaled select popup (its hovered row).
    pub(crate) popup_hover: Rgba,
    /// `--ring`.
    pub(crate) ring: Rgba,
    /// The rows are drawn in the narrow Themes pop-up (theme_editor/): tighter sides, no icon
    /// tiles, shorter controls and no lines of explanation under headings.
    pub(crate) narrow: bool,
}

/// `--ghostex-accent` for the default tint: the sky accent the React modal host publishes before
/// the settings arrive.
const DEFAULT_GHOSTEX_ACCENT: u32 = 0x86d3f8;

impl From<&SettingsPalette> for MarkdownColors {
    fn from(p: &SettingsPalette) -> Self {
        Self {
            light: p.light,
            foreground: hsla(p.foreground),
            muted: hsla(p.muted),
            panel: hsla(p.raised),
            hairline: hsla(p.hairline),
        }
    }
}

impl SettingsPalette {
    pub(crate) fn resolve(modal: &ModalPalette) -> Self {
        let palette = Self::derive(modal).with_theme_roles();
        let palette = if crate::app::helpers::art_window_glass_ready() {
            palette.over_artwork()
        } else {
            palette
        };
        palette.with_sidebar_menu_popups()
    }

    /// CDXC:Settings 2026-12-10 DECISION:
    /// User picked "Sidebar menu surface" on the Settings dropdowns page (Q1226): every dropdown, picker and ⋯ menu in Settings takes the sidebar's right-click menu colours (its fill with the Menus theme role, its hairline, its 4% hover wash, the wash twice on the chosen row), drawn solid, with the blurred artwork under it on an art theme (`fields::menu_surface`). Supersedes the lifted grey at 96% (`lifted_menu_fill`) that read too bright on dark themes and let the labels behind show through.
    fn with_sidebar_menu_popups(mut self) -> Self {
        use crate::app::helpers::{
            titlebar_popup_menu_background, titlebar_popup_menu_border_color,
            titlebar_popup_menu_foreground, titlebar_popup_menu_hover_color,
        };
        let fill = Rgba::from(titlebar_popup_menu_background());
        let hover = Rgba::from(titlebar_popup_menu_hover_color());
        self.popup_background = Rgba { a: 1.0, ..fill };
        self.popup_border = Rgba::from(titlebar_popup_menu_border_color());
        self.popup_hover = hover;
        self.popup_selected = Rgba {
            a: (hover.a * 2.0).min(1.0),
            ..hover
        };
        self.popup_selected_foreground = Rgba::from(titlebar_popup_menu_foreground());
        self
    }

    /// The frosted glass a window drawn in this palette puts first in its root (`relative`), under
    /// everything else: `Some` only over an art theme's artwork, where [`Self::over_artwork`] makes
    /// `surface` fully clear. Every window that resolves this palette and fills its root with
    /// `surface` (Settings, GBot Settings, the theme editor) must draw it.
    ///
    /// CDXC:Settings 2026-11-29 WHY:
    /// GBot Settings and the theme editor took the clear surface without this glass, so on Linux (issue 801, X11 with Transparency off) the window behind showed through their text.
    ///
    /// CDXC:Settings 2026-12-05 DECISION:
    /// User, of Settings turning light grey when the artwork Style is Picture: "when i select 'picture' instead of dither or ascii the settings window becomes lighter color i dont like that please fix." The glass and its palette came only with an ASCII or Dither artwork, so over a Picture Settings fell back to the see-through glass palette and showed the compositor's blur of the window behind it. Every artwork style now gets this glass, with the artwork dimmed as the main window dims it (`art_window_glass_backdrop`), so Picture reads as dark as Dither at the same Strength and Dimming.
    pub(crate) fn window_backdrop(&self) -> Option<gpui::AnyElement> {
        crate::app::helpers::art_window_glass_backdrop(gpui::Corners::default(), self.light)
    }

    /// Settings over an art theme's artwork: the window is the dark frosted glass
    /// the sidebar card uses (`art_window_glass_backdrop`, drawn by the window in shell.rs), and the
    /// rail, the section cards and the inputs are faint washes of the ink with hairline edges over
    /// it, instead of grey slabs.
    ///
    /// CDXC:Settings 2026-11-25 DECISION:
    /// User, of Settings while an art theme shows: "next the settings page make it like them respective add some bhlurs and all also make it look clean spacing and all accorning to our rest of the redesigns". Over an artwork Settings takes the frosted glass of the chat box and the floating sidebar, with see-through cards (4.5% ink, 3.5% in light mode), hovers (8%) and hairlines (8%); menus keep their own fills. Without an artwork it is unchanged.
    fn over_artwork(mut self) -> Self {
        let ink = |alpha: f32| {
            let value = if self.light { 0.0 } else { 1.0 };
            Rgba {
                r: value,
                g: value,
                b: value,
                a: alpha,
            }
        };
        self.surface = ink(0.0);
        self.raised = ink(if self.light { 0.035 } else { 0.045 });
        self.raised_hover = ink(0.08);
        self.hairline = ink(0.08);
        self
    }

    /// The theme roles over the derived colours (helpers/theme_roles.rs). Under glass, raised
    /// surfaces keep their translucent ink washes (`frosted_dialog_washes`) and dropdowns keep
    /// `lifted_menu_fill` so an opaque `control` role (`base+10%/80%`) never stacks over the
    /// frosted window into an opaque slab.
    fn with_theme_roles(mut self) -> Self {
        use crate::app::helpers::{theme_accent_rgba, theme_role_or_rgba};
        let light = self.light;
        self.hairline = theme_role_or_rgba("border", light, self.hairline);
        self.popup_border = theme_role_or_rgba("border", light, self.popup_border);
        self.muted = theme_role_or_rgba("mutedText", light, self.muted);
        self.foreground = theme_role_or_rgba("text", light, self.foreground);
        if !self.glass {
            self.raised = self.modal.panel;
            self.raised_hover = self.modal.raised;
            self.popup_hover = theme_role_or_rgba("hover", light, self.popup_hover);
            self.popup_background = theme_role_or_rgba("menu", light, self.popup_background);
        }
        self.settings_accent = theme_accent_rgba(light);
        self.focus_border = theme_role_or_rgba("focusRing", light, self.focus_border);
        self.ring = theme_role_or_rgba("focusRing", light, self.ring);
        self.destructive = theme_role_or_rgba("danger", light, self.destructive);
        self.popup_selected = theme_role_or_rgba("selection", light, self.popup_selected);
        self
    }

    fn derive(modal: &ModalPalette) -> Self {
        let modal = *modal;
        let foreground = modal.foreground;
        let ink = rgb(if modal.light { 0x000000 } else { 0xffffff });
        if modal.glass {
            let popup = modal.lifted_menu_fill();
            return Self {
                modal,
                light: modal.light,
                glass: true,
                surface: modal.surface,
                raised: modal.raised,
                raised_hover: modal.raised_hover,
                hairline: modal.hairline,
                foreground,
                muted: modal.muted,
                primary: modal.primary,
                destructive: modal.destructive,
                settings_accent: modal.primary,
                focus_border: css_mix(foreground, 0.58, modal.hairline),
                popup_background: popup,
                popup_border: modal.hairline,
                popup_selected: css_mix(ink, 0.14, popup),
                popup_selected_foreground: foreground,
                popup_hover: css_mix(ink, 0.085, popup),
                ring: modal.focus_border,
                narrow: false,
            };
        }
        // Glass off: use the theme's own opaque elevated surface (`modal.solid_surface`) and
        // stepped panels/controls rather than fixed #0d0d0d / #f5f5f5 slabs.
        let popup = modal.menu_background;
        Self {
            modal,
            light: modal.light,
            glass: false,
            surface: modal.solid_surface,
            raised: modal.panel,
            raised_hover: modal.raised,
            hairline: modal.hairline,
            foreground,
            muted: modal.muted,
            primary: modal.primary,
            destructive: modal.destructive,
            settings_accent: modal.primary,
            focus_border: css_mix(foreground, 0.58, modal.hairline),
            popup_background: popup,
            popup_border: modal.menu_border,
            popup_selected: modal.card_selected_background(),
            popup_selected_foreground: foreground,
            popup_hover: modal.raised_hover,
            ring: modal.focus_border,
            narrow: false,
        }
    }

    /// This palette for rows drawn in the narrow Themes pop-up ([`Self::narrow`]).
    pub(crate) fn for_pop_up(self) -> Self {
        Self {
            narrow: true,
            ..self
        }
    }

    /// `color-mix(in srgb, var(--foreground) <weight>, transparent)`.
    pub(crate) fn foreground_alpha(&self, weight: f32) -> Rgba {
        css_fade(self.foreground, weight)
    }

    /// A picked card's fill, as in the dialogs (`ModalPalette::card_picked_fill`, CDXC:DesignSystem
    /// 2026-12-09): no outline, a clear fill.
    pub(crate) fn card_picked_fill(&self) -> Rgba {
        css_mix(self.foreground, 0.12, self.raised)
    }

    /// The fill of a setting's warning card (fields/row_card.rs): one step off the card it sits in.
    pub(crate) fn row_card_fill(&self) -> Rgba {
        css_mix(self.foreground, 0.035, self.raised)
    }

    /// `color-mix(in srgb, var(--muted-foreground) 72%, var(--background))`: resting rail subsections.
    pub(crate) fn rail_dim(&self) -> Rgba {
        css_mix(self.muted, 0.72, self.surface)
    }

    /// `color-mix(in srgb, var(--muted-foreground) 82%, var(--foreground) 18%)`: the modified asterisk.
    pub(crate) fn modified_marker(&self) -> Rgba {
        css_mix(self.muted, 0.82, self.foreground)
    }

    /// The fill of a dialog drawn inside Settings over its backdrop: Settings' own surface. Over an
    /// art theme it is clear, and the dialog draws the Settings window's own frosted artwork behind
    /// itself (`fields::settings_dialog_surface`); otherwise it is the theme's opaque elevated
    /// surface, the colour Settings itself has without glass, so no page text reads through it.
    ///
    /// CDXC:Settings 2026-12-08 DECISION:
    /// User, of Playbook overrides drawn as a flat mid-grey slab over a Settings page washed light grey: "This is very ugly please fix the 2nd image colors to fit the rest of the settings please". Every dialog drawn inside Settings now looks like Settings itself: over an artwork it is the Settings window's frosted artwork (`art_window_glass_backdrop`), without one the theme's opaque surface, and its fields, chips, rows, buttons and edges take Settings' own tokens ([`Self::nested_dialog`]). The page behind still dims (Q1996 "dim page"), but with a dark scrim (`nested_glass::nested_backdrop`) instead of a veil of the lifted theme colour. Keeps 2026-11-03 (themed, never a black box) and 2026-11-11 (one look for every Settings dialog, blurred behind, no text reading through); supersedes 2026-11-08's theme-coloured veil and 2026-11-11's fill lifted toward white, which read as grey on grey.
    pub(crate) fn dialog_surface(&self) -> Rgba {
        let alpha = if crate::app::helpers::art_window_glass_ready() {
            0.0
        } else {
            1.0
        };
        Rgba {
            a: alpha,
            ..self.modal.solid_surface
        }
    }

    /// [`Self::dialog_surface`] kept opaque under glass: a popover or picker drawn over the page
    /// without hiding it.
    pub(crate) fn solid_dialog_surface(&self) -> Rgba {
        let base = Rgba {
            a: 1.0,
            ..self.modal.solid_surface
        };
        if self.light {
            css_mix(rgb(0xffffff), 0.6, base)
        } else {
            css_mix(rgb(0xffffff), 0.055, base)
        }
    }

    /// This palette for the body of a dialog drawn inside Settings: the dialog's surface
    /// ([`Self::dialog_surface`]) with Settings' own panels, hovers and hairlines for its inputs,
    /// chips and buttons (CDXC:Settings 2026-12-08 on [`Self::dialog_surface`]).
    pub(crate) fn nested_dialog(&self) -> Self {
        Self {
            surface: self.dialog_surface(),
            ..*self
        }
    }

    /// `color-mix(in srgb, var(--settings-raised) 82%, transparent)`: text inputs.
    pub(crate) fn input_background(&self) -> Rgba {
        css_fade(self.raised, 0.82)
    }

    /// The bright yellow of the Antigravity `--agent` warning dot in Settings > Agents: `#FACC15`
    /// on dark Settings, `#EAB308` on light so it still stands out against the field.
    ///
    /// CDXC:AgentProviders 2026-11-28 DECISION: the dot first used the theme's Warning role, which
    /// reads as a dim amber on the dark Settings background. The user picked "Brighter yellow", so
    /// the dot has its own fixed yellow and the theme's Warning colour elsewhere is unchanged.
    pub(crate) fn agent_flag_warning_yellow(&self) -> Rgba {
        if self.light {
            rgb(0xEAB308)
        } else {
            rgb(0xFACC15)
        }
    }

    /// `bg-input/90`: the slider track.
    pub(crate) fn slider_track(&self) -> Rgba {
        css_fade(self.hairline, 0.9)
    }
}
