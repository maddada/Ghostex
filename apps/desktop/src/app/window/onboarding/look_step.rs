//! Customize how Ghostex looks: the colour scheme (Auto, Light, Dark), the window (Solid, Glass),
//! the layout (Framed, Floating sidebar) and a row of the built-in themes, each drawn as the little
//! window Settings > Themes shows and applied the way its tile applies it.
//!
//! CDXC:Onboarding 2026-12-10 DECISION:
//! User, on the reference flow page (Step 2, keep): the reference's "Customize the look" screen comes back as the second screen, in Ghostex's own settings: `sidebarTheme` system / plain-light / dark-2, `windowGlass` opaque / frosted, `windowLayout` framedWorkArea / floatingSidebar, and the built-in themes of Settings > Themes. Every pick saves at once, so the app behind setup changes as you pick. Supersedes the 2026-12-09 "No theme picker in onboarding" and the "Change how Ghostex looks?" popup after setup (app/onboarding_wrap_up.rs), which is gone.
use super::super::native_modal_kit::words::tr_text;
use super::super::native_modal_kit::{
    ModalSegmentedItem, PressExt as _, bind_press, css_mix, hsla, modal_segmented_control,
    ui_focus_ring_inset,
};
use super::super::settings_modal::tabs::theme::mini_window::{gallery_theme_values, theme_preview};
use super::super::settings_modal::tabs::theme::prompt_gallery::{
    GalleryTheme, artwork_thumbnail_bytes, gallery_themes,
};
use super::{GpuiOnboardingWindow, OnboardingCommand, Screen, footer_row, ui};
use gpui::{
    AnyElement, Context, FontWeight, Image, ImageFormat, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, div, px,
};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;

/// How many themes the row offers (the rest are in Settings > Themes).
const THEME_COUNT: usize = 8;
const THEME_COLUMNS: usize = 4;
/// The gallery's Default look.
pub(super) const DEFAULT_THEME: &str = "default";
const PREVIEW_HEIGHT: f32 = 84.0;

const SCHEMES: [(&str, &str); 3] = [
    ("Auto", "system"),
    ("Light", "plain-light"),
    ("Dark", "dark-2"),
];
const GLASS: [(&str, &str); 2] = [("Solid", "opaque"), ("Glass", "frosted")];
const LAYOUTS: [(&str, &str); 2] = [
    ("Framed", "framedWorkArea"),
    ("Floating sidebar", "floatingSidebar"),
];

#[derive(Default)]
pub(crate) struct LookState {
    /// The theme picked on this screen.
    picked_theme: Option<String>,
    /// Artwork thumbnails, decoded once.
    pictures: HashMap<String, Arc<Image>>,
}

impl GpuiOnboardingWindow {
    fn pick_look(&mut self, key: &'static str, value: &'static str, cx: &mut Context<Self>) {
        self.update_one(key, Value::String(value.to_string()), cx);
    }

    fn pick_theme(&mut self, id: String, cx: &mut Context<Self>) {
        self.look.picked_theme = Some(id.clone());
        self.send(OnboardingCommand::ApplyTheme(id), cx);
        cx.notify();
    }

    /// The themes the row shows: in Light or Dark only that mode's, in Auto the first ones.
    /// Default (Ghostex's shipped colours, for either mode) leads every row, so a fresh install's
    /// look has a tile to highlight in Light too.
    fn look_themes(&self) -> Vec<GalleryTheme> {
        let scheme = self.settings.sidebar_theme.as_str();
        gallery_themes()
            .into_iter()
            .filter(|theme| {
                theme.id == DEFAULT_THEME
                    || match scheme {
                        "plain-light" => !theme.dark,
                        "system" => true,
                        _ => theme.dark,
                    }
            })
            .take(THEME_COUNT)
            .collect()
    }

    fn segment_row(
        &self,
        id: &'static str,
        label: &'static str,
        key: &'static str,
        options: &'static [(&'static str, &'static str)],
        current: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = self.palette;
        let items: Vec<ModalSegmentedItem> = options
            .iter()
            .map(|(label, _)| ModalSegmentedItem { icon: None, label })
            .collect();
        let selected = options
            .iter()
            .position(|(_, value)| *value == current)
            .unwrap_or(0);
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                div()
                    .text_size(px(13.0))
                    .line_height(px(18.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(hsla(p.muted))
                    .child(tr_text(label)),
            )
            .child(modal_segmented_control(
                &p,
                id,
                &items,
                selected,
                move |this: &mut Self, index, _, cx| {
                    if let Some((_, value)) = options.get(index) {
                        this.pick_look(key, value, cx);
                    }
                },
                cx,
            ))
            .into_any_element()
    }

    pub(super) fn render_look(&mut self, cx: &mut Context<Self>) -> (AnyElement, AnyElement) {
        let p = self.palette;
        let scheme = self.settings.sidebar_theme.clone();
        let glass = self.settings.window_glass.clone();
        let layout = self.settings.window_layout.clone();
        let controls = div()
            .w_full()
            .flex()
            .gap(px(14.0))
            .child(self.segment_row(
                "onboarding-look-scheme",
                "Colour scheme",
                "sidebarTheme",
                &SCHEMES,
                &scheme,
                cx,
            ))
            .child(self.segment_row(
                "onboarding-look-glass",
                "Window",
                "windowGlass",
                &GLASS,
                &glass,
                cx,
            ))
            .child(self.segment_row(
                "onboarding-look-layout",
                "Layout",
                "windowLayout",
                &LAYOUTS,
                &layout,
                cx,
            ));
        let ring = p.focus_border;
        let tiles: Vec<AnyElement> = self
            .look_themes()
            .into_iter()
            .map(|theme| {
                let current = self
                    .look
                    .picked_theme
                    .as_deref()
                    .or(self.settings.applied_theme.as_deref());
                let picked = current == Some(theme.id.as_str());
                let values = gallery_theme_values(&theme);
                let pictures = &mut self.look.pictures;
                let mut artwork = |id: &str| -> Option<Arc<Image>> {
                    if let Some(picture) = pictures.get(id) {
                        return Some(picture.clone());
                    }
                    let picture = Arc::new(Image::from_bytes(
                        ImageFormat::Webp,
                        artwork_thumbnail_bytes(id)?.to_vec(),
                    ));
                    pictures.insert(id.to_string(), picture.clone());
                    Some(picture)
                };
                // Default sets only the dark colours, so in Light its light look is the shipped one.
                let dark = if theme.id == DEFAULT_THEME {
                    scheme != "plain-light"
                } else {
                    theme.dark
                };
                let preview = theme_preview(&values, dark, &mut artwork, PREVIEW_HEIGHT, 8.0);
                let id = theme.id.clone();
                let hover = css_mix(p.foreground, 0.04, p.panel);
                div()
                    .id(SharedString::from(format!("onboarding-theme-{}", theme.id)))
                    .role(gpui::Role::RadioButton)
                    .aria_label(SharedString::from(theme.name.clone()))
                    .flex_1()
                    .min_w_0()
                    .p(px(6.0))
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .rounded(px(12.0))
                    .border_1()
                    .border_color(hsla(if picked { p.foreground } else { p.hairline }))
                    .bg(hsla(if picked {
                        p.card_picked_fill()
                    } else {
                        p.panel
                    }))
                    .cursor_pointer()
                    .hover(move |this| this.bg(hsla(hover)))
                    .focusable()
                    .tab_stop(true)
                    .focus_visible(move |this| this.shadow(ui_focus_ring_inset(ring)))
                    .on_bound_press(bind_press(cx, move |this: &mut Self, _, cx| {
                        this.pick_theme(id.clone(), cx)
                    }))
                    .child(div().w_full().h(px(PREVIEW_HEIGHT)).child(preview))
                    .child(
                        div()
                            .px(px(2.0))
                            .truncate()
                            .text_size(px(12.5))
                            .line_height(px(17.0))
                            .font_weight(FontWeight::MEDIUM)
                            .child(theme.name.clone()),
                    )
                    .into_any_element()
            })
            .collect();
        let mut rows = Vec::new();
        let mut tiles = tiles.into_iter().peekable();
        while tiles.peek().is_some() {
            let row: Vec<AnyElement> = tiles.by_ref().take(THEME_COLUMNS).collect();
            let empty = THEME_COLUMNS - row.len();
            rows.push(
                div()
                    .w_full()
                    .flex()
                    .gap(px(10.0))
                    .children(row)
                    .children((0..empty).map(|_| div().flex_1()))
                    .into_any_element(),
            );
        }
        let body = div()
            .size_full()
            .flex()
            .flex_col()
            .child(ui::title("Customize how Ghostex looks"))
            .child(
                ui::subtitle(
                    &p,
                    "Pick what feels right. You can change all of it in Settings > Themes.",
                )
                .mt(px(6.0)),
            )
            .child(div().mt(px(22.0)).child(controls))
            .child(
                div()
                    .mt(px(18.0))
                    .text_size(px(13.0))
                    .line_height(px(18.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(hsla(p.muted))
                    .child(tr_text("Theme")),
            )
            .child(
                div()
                    .mt(px(6.0))
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .children(rows),
            )
            .into_any_element();
        let back = ui::back_button(
            &p,
            "onboarding-look-back",
            bind_press(cx, |this: &mut Self, _, cx| this.back(cx)),
        );
        let next = ui::continue_button(
            &p,
            "onboarding-look-next",
            "Continue",
            false,
            false,
            bind_press(cx, |this: &mut Self, _, cx| this.go(Screen::Pick, cx)),
        );
        (body, footer_row(Some(back), vec![next]))
    }
}
