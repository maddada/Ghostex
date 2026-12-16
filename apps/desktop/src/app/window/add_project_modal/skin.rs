//! The Add Project picker's colours and small chrome pieces. Its tokens are the shadcn ones the React `CommandDialog`
//! resolves (`--border`, `--input`, `--muted`) plus the `.add-project-modal` overrides in
//! packages/core-ui/styles/modals.css (deleted 2026-11-06) and modals-light.css (deleted 2026-11-06), measured from the Storybook story.
use super::super::native_modal_kit::*;
use gpui::prelude::FluentBuilder as _;
use gpui::{AnyElement, Div, IntoElement, ParentElement as _, Rgba, Styled, div, point, px, rgb};
use gpui_component::h_flex;

#[derive(Clone, Copy)]
pub(super) struct AddProjectSkin {
    pub(super) p: ModalPalette,
    /// `--border`: hairlines and the review cards.
    pub(super) border: Rgba,
    /// `--input`: the branch field and the checkboxes.
    pub(super) input: Rgba,
    /// `--muted`: the highlighted row, key caps and hovered ghost buttons.
    pub(super) muted_fill: Rgba,
    /// `.add-project-modal [data-slot='input-group']`.
    pub(super) bar_background: Rgba,
    pub(super) bar_border: Rgba,
    pub(super) bar_focus_border: Rgba,
    /// `--destructive` as the dialog resolves it (red-400 dark, red-700 light).
    pub(super) destructive: Rgba,
    /// `--ring`.
    pub(super) ring: Rgba,
}

impl AddProjectSkin {
    pub(super) fn resolve(p: ModalPalette) -> Self {
        let (border, input, muted_fill, destructive) = if p.light {
            (
                modal_rgba(0x000000, 0.14),
                modal_rgba(0x000000, 0.16),
                rgb(0xf1f1f1),
                rgb(0xb91c1c),
            )
        } else {
            (
                modal_rgba(0xffffff, 0.11),
                modal_rgba(0xffffff, 0.15),
                rgb(0x2a2a2a),
                rgb(0xff6467),
            )
        };
        let (bar_background, bar_border, bar_focus_border) = if p.light {
            (
                rgb(0xf5f5f5),
                modal_rgba(0x000000, 0.16),
                modal_rgba(0x000000, 0.16),
            )
        } else {
            (
                rgb(0x161616),
                modal_rgba(0xffffff, 0.08),
                modal_rgba(0xffffff, 0.28),
            )
        };
        let skin = Self {
            p,
            border,
            input,
            muted_fill,
            bar_background,
            bar_border,
            bar_focus_border,
            destructive,
            ring: rgb(0x737373),
        };
        /*
        CDXC:Theming 2026-09-27 DECISION: User: "yes pls make all those that could be glass glass".
        Under window glass the dialog is a frosted surface, so the path bar and the highlighted
        row take the kit's ink washes instead of solid slabs: the bar sits one step above the
        surface (the React glass sheet's +3% `--app-dropdown-background`), its submit button one
        more (`raised`), and the highlight is the accent wash.
        */
        if p.glass {
            return Self {
                muted_fill: p.accent,
                bar_background: p.panel,
                bar_border: p.hairline,
                ..skin
            };
        }
        skin
    }

    pub(super) fn fg(&self) -> Rgba {
        self.p.foreground
    }

    pub(super) fn muted(&self) -> Rgba {
        self.p.muted
    }

    /// `text-muted-foreground/<alpha>`.
    pub(super) fn muted_at(&self, alpha: f32) -> Rgba {
        css_fade(self.p.muted, alpha)
    }

    /// `border-border/<alpha>`.
    pub(super) fn border_at(&self, alpha: f32) -> Rgba {
        css_fade(self.border, alpha)
    }

    /// `bg-muted/<alpha>`.
    pub(super) fn muted_fill_at(&self, alpha: f32) -> Rgba {
        css_fade(self.muted_fill, alpha)
    }

    /// The one fill every button in this dialog takes, in both appearances, with its label in
    /// `button_text`: a solid near-black that reads as a button on the light dialog and on the
    /// dark path bar alike, lighter on hover and again while pressed.
    ///
    /// CDXC:AddProject 2026-10-14 DECISION:
    /// User: "I want the buttons in the Add Project dialog to not be white; they should be a darker background color", then: the buttons' background should be the same colour in light and dark mode, darker still than the dark-mode fill, with a bit heavier text, and an icon on Create & Add. Every Add Project button (the path bar's actions, the clone review's footer, Setup Required / Install) is this solid #262626 with #f5f5f5 text, one font weight heavier than before. This supersedes the 2026-10-02 white bar buttons; the bar's actions still share one look.
    ///
    /// CDXC:Theming 2026-11-20: a near-black button is a black slab on the glass window and on the
    /// light dialog, so under glass the buttons take the dialog's control wash (`raised`, a step
    /// stronger on hover and press), and in light mode with glass off the app's light neutral
    /// filled button (`neutral_button_fills`, an ink wash that reads on the white dialog and the
    /// #f5f5f5 path bar alike), with the dialog's foreground as the label. Supersedes the #262626
    /// of CDXC:AddProject 2026-10-14 there; dark with glass off keeps it.
    pub(super) fn button_fills(&self) -> ButtonFills {
        if self.p.glass {
            let ink = if self.p.light { 0x000000 } else { 0xffffff };
            return ButtonFills {
                rest: self.p.raised,
                hover: self.p.raised_hover,
                pressed: css_mix(rgb(ink), 0.06, self.p.raised_hover),
            };
        }
        if self.p.light {
            return neutral_button_fills(true);
        }
        ButtonFills {
            rest: rgb(0x262626),
            hover: rgb(0x303030),
            pressed: rgb(0x3a3a3a),
        }
    }

    /// The label colour on `button_fills`: the dialog's foreground in light mode (on the light
    /// wash, CDXC:Theming 2026-11-20), #f5f5f5 in dark.
    pub(super) fn button_text(&self) -> Rgba {
        if self.p.light {
            self.p.foreground
        } else {
            rgb(0xf5f5f5)
        }
    }

    /// A fill for a control that can carry a ring, on the clone-options panel. gpui paints a box
    /// shadow under the element, so a translucent fill would let the ring colour through; on the
    /// opaque dialog the fill is composited onto the panel colour instead. Under window glass the
    /// fill stays translucent and the ring draws no halo (`ring_halo`).
    pub(super) fn on_options_panel(&self, fill: Rgba) -> Rgba {
        if self.p.glass {
            return fill;
        }
        over(fill, over(self.muted_fill_at(0.1), self.p.solid_surface))
    }

    /// The 3px ring halo of `color` at 20%, or none under window glass (see `on_options_panel`).
    pub(super) fn ring_halo(&self, color: Rgba) -> Vec<gpui::BoxShadow> {
        if self.p.glass {
            return Vec::new();
        }
        vec![gpui::BoxShadow {
            color: hsla(css_fade(color, 0.2)),
            offset: point(px(0.0), px(0.0)),
            blur_radius: px(0.0),
            spread_radius: px(3.0),
            inset: false,
        }]
    }

    /// The shadcn focus ring: `border-ring` plus a 3px `ring-ring/20` halo.
    pub(super) fn focus_ring<E: Styled>(&self, element: E, focused: bool) -> E {
        if !focused {
            return element;
        }
        element
            .border_color(hsla(self.ring))
            .shadow(self.ring_halo(self.ring))
    }
}

/// `top` composited over the opaque `bottom`.
pub(super) fn over(top: Rgba, bottom: Rgba) -> Rgba {
    css_mix(Rgba { a: 1.0, ..top }, top.a, Rgba { a: 1.0, ..bottom })
}

/// The persistent error region: `border-destructive/40 bg-destructive/10`, 8px radius, a 14px
/// alert icon and the message.
pub(super) fn error_region(skin: &AddProjectSkin, message: &str) -> Div {
    h_flex()
        .items_start()
        .gap(px(8.0))
        .px(px(12.0))
        .py(px(8.0))
        .rounded(px(8.0))
        .border_1()
        .border_color(hsla(css_fade(skin.destructive, 0.4)))
        .bg(hsla(css_fade(skin.destructive, 0.1)))
        .text_size(px(14.0))
        .line_height(px(20.0))
        .text_color(hsla(skin.destructive))
        .child(div().flex_shrink_0().mt(px(3.0)).child(modal_icon(
            super::window::ICON_ALERT,
            14.0,
            skin.destructive,
        )))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(crate::app::screenshot_mode::masked_string(message)),
        )
}

/// The dialog's square shadcn checkbox (`rounded-none`): 16px, `--input` border, the primary
/// fill with a 14px check when checked.
pub(super) fn square_checkbox(skin: &AddProjectSkin, checked: bool, focused: bool) -> AnyElement {
    let p = skin.p;
    let base = div()
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .size(px(16.0))
        .border_1()
        .border_color(hsla(if checked { p.primary } else { skin.input }))
        .when(!checked && focused, |this| {
            this.bg(hsla(skin.on_options_panel(css_fade(skin.input, 0.0))))
        })
        .when(checked, |this| {
            this.bg(hsla(p.primary)).child(modal_icon(
                super::window::ICON_CHECK,
                14.0,
                p.primary_foreground,
            ))
        });
    skin.focus_ring(base, focused).into_any_element()
}
