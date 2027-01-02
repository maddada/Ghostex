//! The Window transparency group of the Theme page, for the setup on show (Dark or Light): its
//! Off / On control, Show behind (Fully transparent or Wallpaper), Strength and Blur (the points
//! slider, or Windows' own blur choice); under More transparency options the wallpaper or video
//! position, the setup's two tints and Menu blur.
//! Live's gallery (`live_gallery`) shows under Themes' Artwork strip, where Live is picked
//! (artwork.rs).
//!
//! CDXC:Theming 2026-09-26 DECISION:
//! User: rename Automatic to "Dark only", and when it is picked hide every light-mode transparency control (the light tints, the light picture and the light video); their saved values stay for when Always is picked again.
//!
//! CDXC:Theming 2026-12-03 DECISION:
//! With the Dark and Light setups (settings catalog's setups.rs) the page edits one setup, so Transparency is Off or On for that setup (`windowGlass` keeps Off, Dark only, Always and the new Light only for the two together), Strength, the tints and the blurs are that setup's, and "Light mode: Same as dark / Its own" is gone: each setup always has its own.
use super::super::super::super::native_modal_kit::*;
use super::super::super::catalog::{SettingOption, module, settings_catalog};
use super::super::super::fields::{
    SizedButtonSize, SizedButtonVariant, SliderBinding, SliderSaver, reset_key, segmented_field,
    select_field, setting_row, settings_sized_button, slider_number_field,
    slider_number_field_with, tooltip_text,
};
use super::super::super::palette::SettingsPalette;
use super::super::super::store::{SettingsStore, post_store_message};
use super::colours::{
    STRENGTH_MAX, STRENGTH_MIN, STRENGTH_STEP, strength_from_settings_in, strength_patch_in,
};
use super::controls::{ICON_TRANSPARENCY, more_options_button, subhead};
use super::{MoreGroup, ThemeCx, ThemeTab, art, artwork, gallery, more_has_hit};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, ClickEvent, Context, Entity, InteractiveElement as _, IntoElement, ObjectFit,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    StyledImage as _, Window, div, img, px,
};
use gpui_component::{h_flex, v_flex};
use serde_json::json;
use std::rc::Rc;

/// The dark-mode glass keys and their light-mode twins, which Same for light and dark folds
/// into one (CDXC:Settings 2026-10-29 DECISION, cleanup Q19, in
/// packages/settings-catalog/src/general/theme.rs).
pub(crate) const GLASS_PAIRS: [(&str, &str); 5] = [
    ("windowGlassImageDark", "windowGlassImageLight"),
    ("windowGlassVideoDark", "windowGlassVideoLight"),
    ("windowGlassLiveStyleDark", "windowGlassLiveStyleLight"),
    (
        "windowGlassSidebarOpacityDark",
        "windowGlassSidebarOpacityLight",
    ),
    (
        "windowGlassWorkAreaTintDark",
        "windowGlassWorkAreaTintLight",
    ),
];

/// Where Strength sits on the page: in Window transparency, under an artwork, or under Animated.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum StrengthLocation {
    Transparency,
    UnderArt,
    UnderAnimated,
}

/// `shared_settings::window_glass_same_for_light_and_dark`, which the app's glass follows: the
/// saved switch, else on unless a pair was already set apart (both values saved and different).
/// Kept in step by hand; the preview binary has no `shared_settings`.
pub(crate) fn same_for_light_and_dark(values: &super::super::super::store::SettingsValues) -> bool {
    let object = values.map();
    if let Some(same) = object
        .get("windowGlassSameForLightAndDark")
        .and_then(serde_json::Value::as_bool)
    {
        return same;
    }
    GLASS_PAIRS.iter().all(
        |(dark, light)| match (object.get(*dark), object.get(*light)) {
            (None, None) => true,
            (dark, light) => dark == light,
        },
    )
}

/// Show behind's two small tiles: what the see-through window shows. Picture and Live left these
/// tiles on 2026-11-22 (Live is the last tile of Themes' Artwork; a saved Picture keeps working).
///
/// CDXC:Theming 2026-11-22 DECISION:
/// User (Q4470): "Rename the Desktop/Windows transparency option to Fully transparent" and make it and Wallpaper smaller. They are two small tiles in one row (a 34x24 swatch, the name and one short line) instead of four tall picture cards.
pub(crate) const SHOW_BEHIND: [(&str, &str, &str); 2] = [
    (
        "desktopAndWindows",
        "Fully transparent",
        "Everything behind, blurred",
    ),
    ("wallpaper", "Wallpaper", "Just your desktop picture"),
];

/// The keys the Window transparency card shows outside its More row.
const MAIN_KEYS: [&str; 4] = [
    "windowGlass",
    "windowGlassBlurRadius",
    "windowGlassWindowsBlur",
    "windowGlassSource",
];

/// One setup's Transparency: Off or On (`windowGlass` as the Settings store shows it for the
/// setup on show, opaque or frosted).
pub(crate) fn setup_transparency_choices() -> Vec<SettingOption> {
    [("Off", "opaque"), ("On", "frosted")]
        .iter()
        .map(|(label, value)| SettingOption {
            label: label.to_string(),
            value: value.to_string(),
        })
        .collect()
}

/// The one Transparency control: Off, Dark only, Always (`windowGlass` opaque, auto, frosted).
pub(crate) fn transparency_choices() -> Vec<SettingOption> {
    [
        ("Off", "opaque"),
        ("Dark only", "auto"),
        ("Always", "frosted"),
    ]
    .iter()
    .map(|(label, value)| SettingOption {
        label: label.to_string(),
        value: value.to_string(),
    })
    .collect()
}

/// CDXC:Theming 2026-09-27 DECISION:
/// User answered "Build now" to Wallpaper, Picture and Live on Windows, so Glass shows offers them on macOS and Windows, and the Linux rollout of the same day offers them on Linux. The user's own video stays off Windows: the Windows backdrop has no video player. Supersedes the 2026-09-25 rule that kept Glass shows macOS-only.
/// `windowGlassVideoAvailable`: the user's own video plays behind the glass on macOS and Linux;
/// the Windows backdrop has no video player.
fn video_available() -> bool {
    cfg!(target_os = "macos") || cfg!(target_os = "linux")
}

/// CDXC:Theming 2026-09-25 DECISION:
/// User: "let's enable transparency on windows please also if possible. like it works on mac exactly." The glass controls show on macOS and Windows (and Linux since 2026-09-27), and on Windows turning glass on took effect at the next launch until 2026-11-02, when it became live (CDXC:Theming 2026-11-02 on `live_glass_window_creation_background` in apps/desktop/src/app/helpers/window_glass.rs).
/// `windowGlassStatusNote`: why the window stays opaque when the system's own switch blocks glass.
fn status_note(blocked: bool) -> &'static str {
    let windows = cfg!(target_os = "windows");
    match (blocked, windows) {
        (false, _) => "",
        (true, true) => {
            "Transparency effects is off in Windows Settings > Personalization > Colors, so the window stays opaque until you turn it on there."
        }
        // CDXC:Theming 2026-11-14 SEE-ALSO: `desktop_withholds_blur` in app/helpers/window_glass.rs.
        (true, false) if cfg!(target_os = "linux") => LINUX_NO_BLUR_NOTE,
        (true, false) => {
            "Reduce transparency is on in System Settings > Accessibility > Display, so the window stays opaque until you turn it off."
        }
    }
}

/// Why the window is solid on a Linux desktop that does not blur, and how to get glass.
pub(in super::super) const LINUX_NO_BLUR_NOTE: &str = "Your desktop is not blurring windows, so Ghostex keeps this window solid. On Omarchy, turn on Glassy Windows (Omarchy menu > Appearance > Windows > Window Opacity), or pick a picture or video to show behind the glass.";

/// What Blur says on Windows while Desktop and windows shows behind the glass.
const WINDOWS_BLUR_DESCRIPTION: &str = "Windows draws this blur itself and has no amount to set. Acrylic is Windows' own frosted blur. Plain blur is the same blur without Windows' grey frost, so the tints can go fully clear; it takes more work to draw. Off shows what is behind sharp and is the fastest.";

/// What Blur says there on Windows 10, where Ghostex draws the glass itself (`draws_own_glass` in
/// gpui_windows window.rs holds the decision).
const WINDOWS_10_BLUR_DESCRIPTION: &str = "Windows 10's own blur makes windows lag behind the mouse, so Ghostex shows your blurred desktop picture instead. Acrylic and Plain blur look the same there. Off shows what is behind sharp.";

/// Whether Windows 10's blur is stood in for by the blurred wallpaper.
fn draws_own_glass() -> bool {
    #[cfg(target_os = "windows")]
    return gpui_windows::draws_own_glass();
    #[cfg(not(target_os = "windows"))]
    false
}

/// What the Windows blur choice says on this Windows.
fn windows_blur_description() -> &'static str {
    if draws_own_glass() {
        WINDOWS_10_BLUR_DESCRIPTION
    } else {
        WINDOWS_BLUR_DESCRIPTION
    }
}

/// Whether Blur is the Windows blur choice (`windowGlassWindowsBlur`; the decision is on
/// `WINDOW_GLASS_WINDOWS_BLUR` in app/helpers/window_glass.rs): on Windows, while Desktop and
/// windows shows behind the glass.
pub(in super::super) fn windows_blur_shown(
    values: &super::super::super::store::SettingsValues,
) -> bool {
    values.string("windowGlassSource") == "desktopAndWindows"
        && !ghostex_settings_catalog::availability::row_hidden(
            ghostex_settings_catalog::Platform::current(),
            "windowGlassWindowsBlur",
            |key| Some(values.string(key)),
        )
}

/// The Windows blur choice as a segmented row; Settings > Terminal's Background blur shows it too.
pub(in super::super) fn windows_blur_field<V: super::super::super::fields::SettingsPage>(
    p: &SettingsPalette,
    spec: super::super::super::fields::RowSpec,
    values: &super::super::super::store::SettingsValues,
    on_reset: Option<super::super::super::fields::PageAction<V>>,
    on_select: impl Fn(&mut V, String, &mut Window, &mut Context<V>) + Clone + 'static,
    cx: &mut Context<V>,
) -> AnyElement {
    let options = settings_catalog().options(module::SETTINGS, "WINDOW_GLASS_WINDOWS_BLUR_OPTIONS");
    let allowed: Vec<String> = options.iter().map(|option| option.value.clone()).collect();
    let selected = values.choice("windowGlassWindowsBlur", &allowed);
    segmented_field(
        p,
        "windowGlassWindowsBlur",
        spec,
        on_reset,
        &options,
        Some(selected.as_str()),
        None,
        on_select,
        cx,
    )
}

/// The Live gallery's cards per row: five small posters, so the gallery under Artwork stays about
/// as tall as two strip rows.
const LIVE_COLUMNS: usize = 5;
/// The same in the narrow Themes pop-up.
const LIVE_COLUMNS_NARROW: usize = 3;

fn number(name: &str) -> f64 {
    settings_catalog().number(module::SETTINGS, name)
}

/// `styleLabel`.
fn style_label(style: &str) -> String {
    if style == "video" {
        return "Your video".to_string();
    }
    settings_catalog()
        .options(module::SETTINGS, "WINDOW_GLASS_LIVE_STYLE_OPTIONS")
        .into_iter()
        .find(|option| option.value == style)
        .map(|option| option.label)
        .unwrap_or_else(|| style.to_string())
}

/// The last `/` segment, as the React page names a chosen file.
fn file_name(path: &str) -> String {
    path.rsplit('/')
        .next()
        .filter(|name| !name.is_empty())
        .unwrap_or(path)
        .to_string()
}

fn card_background(p: &SettingsPalette) -> gpui::Hsla {
    hsla(p.foreground_alpha(0.03))
}

impl ThemeTab {
    fn art_image(
        &mut self,
        key: &str,
        make: impl FnOnce() -> Option<std::sync::Arc<gpui::RenderImage>>,
    ) -> Option<std::sync::Arc<gpui::RenderImage>> {
        if let Some(image) = self.images.get(key) {
            return Some(image.clone());
        }
        let image = make()?;
        self.images.insert(key.to_string(), image.clone());
        Some(image)
    }

    pub(super) fn post_picker(&mut self, kind: &str, light: bool, cx: &mut Context<Self>) {
        if kind == "pickWindowGlassVideoFile" {
            self.video_error = None;
        }
        post_store_message(
            &self.store,
            json!({ "appearance": if light { "light" } else { "dark" }, "type": kind }),
            cx,
        );
        cx.notify();
    }

    /// The Window transparency card (CDXC:Theming 2026-11-22 in artwork.rs): Transparency, what
    /// shows behind (Fully transparent or Wallpaper), Strength and Blur, then More options. While
    /// an artwork from Themes is painted it is one quiet line, since the window is solid then.
    pub(super) fn transparency_section(
        &mut self,
        t: &ThemeCx,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<super::customize::GroupBody> {
        let p = t.p;
        let values = t.values.clone();
        let visible_fn = t.visible.clone();
        let visible = |key: &str| visible_fn(key);
        if !(MAIN_KEYS.iter().any(|key| visible(key))
            || more_has_hit(MoreGroup::Transparency, t.searching, &visible))
        {
            return None;
        }
        let dark = !self.store.read(cx).setup_light();
        let mut rows: Vec<AnyElement> = Vec::new();
        if let Some(name) = artwork::painted_name(&values, dark)
            && !t.searching
        {
            rows.push(self.paused_row(&p, &name, dark, cx));
            // In Settings it stands in the Power User Flags fold, which the pop-up has not.
            if self.pop_up.is_some() {
                rows.extend(self.menu_blur_row(t, window, cx));
            }
            return super::customize::GroupBody::of(None, rows);
        }
        // The store shows `windowGlass` as the setup's own On (frosted) or Off (opaque), and saves
        // it into that setup only (`SettingsStore::setup_patch`).
        let glass = values.string("windowGlass");
        let glass_on = glass != "opaque";
        let source = values.string("windowGlassSource");
        let note = status_note(t.glass_blocked);
        // A search hit on a glass row while transparency is Off shows the control that turns it on.
        if visible("windowGlass") || (t.searching && !glass_on) {
            let options = setup_transparency_choices();
            rows.push(segmented_field(
                &p,
                "windowGlass",
                t.spec_plain(
                    "windowGlass",
                    "Transparency",
                    format!(
                        "{} {}",
                        ghostex_i18n::tr(if dark {
                            "Let your desktop show softly through the window in the Dark setup."
                        } else {
                            "Let your desktop show softly through the window in the Light setup."
                        }),
                        ghostex_i18n::tr(note)
                    )
                    .trim_end(),
                )
                .icon(ICON_TRANSPARENCY),
                Some(reset_key::<Self>("windowGlass")),
                &options,
                Some(glass.as_str()),
                None,
                |page: &mut Self, next, _window, cx| page.save("windowGlass", json!(next), cx),
                cx,
            ));
        }
        if glass_on && visible("windowGlassSource") {
            rows.push(self.show_behind_row(t, &source, cx));
        }
        // When Animated shows in this appearance, its Strength (and Blur for Your video) sit
        // directly under the Animated gallery above, so Window transparency doesn't repeat them.
        let animated_above = artwork::live_shows(&values, dark) && !t.searching;
        if glass_on && !animated_above && visible("windowGlass") {
            rows.push(self.strength_row(t, StrengthLocation::Transparency, window, cx));
        }
        let blur_hidden = ghostex_settings_catalog::availability::row_hidden(
            ghostex_settings_catalog::Platform::current(),
            "windowGlassBlurRadius",
            |key| Some(values.string(key)),
        );
        if glass_on && !animated_above && visible("windowGlassBlurRadius") && !blur_hidden {
            rows.push(slider_number_field(
                self,
                &p,
                t.spec_plain(
                    "windowGlassBlurRadius",
                    "Blur",
                    if cfg!(target_os = "macos") {
                        "How soft what shows behind the window looks, in points. 0 shows it sharp."
                    } else {
                        "How soft the wallpaper or video behind the window looks, in points. 0 shows it sharp. Fully transparent uses your system's own blur."
                    },
                )
                .dependent(),
                Some(reset_key::<Self>("windowGlassBlurRadius")),
                SliderBinding {
                    key: "windowGlassBlurRadius",
                    min: number("MIN_WINDOW_GLASS_BLUR_RADIUS"),
                    max: number("MAX_WINDOW_GLASS_BLUR_RADIUS"),
                    step: 1.0,
                },
                values.f64("windowGlassBlurRadius"),
                window,
                cx,
            ));
        }
        if glass_on && windows_blur_shown(&values) && visible("windowGlassWindowsBlur") {
            rows.push(windows_blur_field(
                &p,
                t.spec_plain("windowGlassWindowsBlur", "Blur", windows_blur_description())
                    .dependent(),
                &values,
                Some(reset_key::<Self>("windowGlassWindowsBlur")),
                |page: &mut Self, next, _window, cx| {
                    page.save("windowGlassWindowsBlur", json!(next), cx)
                },
                cx,
            ));
        }
        let shown = glass_on && self.more_shown(MoreGroup::Transparency, t.searching, &visible);
        if glass_on && !t.searching {
            let open = self.more_open[MoreGroup::Transparency.index()];
            rows.push(more_options_button(
                &p,
                "theme-more-transparency",
                "More transparency options",
                "Wallpaper position, sidebar and work area tints, menu blur",
                None,
                shown,
                move |page, _window, cx| page.set_more_open(MoreGroup::Transparency, !open, cx),
                cx,
            ));
        }
        if shown {
            rows.extend(self.more_transparency_rows(t, dark, window, cx));
        }
        super::customize::GroupBody::of(None, rows)
    }

    /// Strength: how much of what is behind (the desktop, Animated or the artwork) shows through
    /// the sidebar and the work area. Under Artwork or Animated it is indented like the controls
    /// beside it.
    pub(super) fn strength_row(
        &mut self,
        t: &ThemeCx,
        location: StrengthLocation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = t.p;
        let values = t.values.clone();
        // The setup on show's tints only (CDXC:Theming 2026-12-03 in setups.rs).
        let light = self.store.read(cx).setup_light();
        let (exact, nearest) = strength_from_settings_in(&values, light);
        let saver: SliderSaver = Rc::new(
            move |store: &Entity<SettingsStore>, value, _commit, cx: &mut App| {
                store.update(cx, |store, cx| {
                    let patch = strength_patch_in(value, &store.values(), light);
                    store.apply_patch(patch, "settings:control", cx)
                });
            },
        );
        let description = if exact.is_none() {
            "Tuned by hand under More transparency options; moving this sets the tints from the slider again, keeping the difference between the sidebar and the work area."
        } else if location == StrengthLocation::UnderArt {
            "Higher shows more of the artwork through the sidebar and the work area."
        } else if location == StrengthLocation::UnderAnimated {
            "Higher shows more of the animated background through the sidebar and the work area."
        } else if windows_blur_shown(&values)
            && values.string("windowGlassWindowsBlur") == "acrylic"
            && !draws_own_glass()
        {
            "Higher shows more of what is behind the window. Acrylic keeps Windows' own grey frost even at 100; Blur set to Plain blur or Off lets it go fully clear."
        } else {
            "Higher shows more of what is behind the window."
        };
        let sidebar_key = if light {
            "windowGlassSidebarOpacityLight"
        } else {
            "windowGlassSidebarOpacityDark"
        };
        let spec = t.spec_plain(sidebar_key, "Strength", description);
        // Under Transparency, Artwork or Animated alike it is a ↳ row of the control above it.
        let spec = spec.dependent();
        slider_number_field_with(
            self,
            &p,
            spec,
            Some(reset_key::<Self>(sidebar_key)),
            SliderBinding {
                key: "themeTransparencyStrength",
                min: STRENGTH_MIN,
                max: STRENGTH_MAX,
                step: STRENGTH_STEP,
            },
            nearest,
            saver,
            window,
            cx,
        )
    }

    /// The card while an artwork is painted: the window is solid, so transparency waits; Use
    /// transparency takes the artwork off in the appearance on screen.
    fn paused_row(
        &mut self,
        p: &SettingsPalette,
        name: &str,
        dark: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        h_flex()
            .w_full()
            .gap(px(16.0))
            .px(px(super::controls::card_inset_x(p)))
            .py(px(14.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(13.0))
                    .line_height(px(18.57))
                    .text_color(hsla(p.muted))
                    .child(if dark { ghostex_i18n::tr_args("{name} is behind the window in dark mode, so the window is solid and transparency is paused.", &[("name", &name)]) } else { ghostex_i18n::tr_args("{name} is behind the window in light mode, so the window is solid and transparency is paused.", &[("name", &name)]) }),
            )
            .child(settings_sized_button(
                p,
                "theme-transparency-resume",
                "Use transparency",
                None,
                None,
                SizedButtonVariant::Secondary,
                SizedButtonSize::Sm,
                false,
                None,
                move |page: &mut Self, _window, cx| page.pick_no_artwork(dark, cx),
                cx,
            ))
            .into_any_element()
    }

    /// Show behind: Fully transparent or Wallpaper as two small tiles. Live (picked in Themes'
    /// Artwork) and a picture saved before the 2026-11-22 reorganisation keep working; neither tile
    /// is picked then and the line says what shows.
    fn show_behind_row(&mut self, t: &ThemeCx, source: &str, cx: &mut Context<Self>) -> AnyElement {
        let p = t.p;
        let description = match source {
            "live" => {
                "Animated, picked in Artwork above, shows behind the glass now. Pick one of these to see through the window instead."
            }
            "customImage" => {
                "A picture you chose earlier shows behind the glass now. Pick one of these to see through the window instead, or put any picture behind the window with Your image\u{2026} in Artwork above."
            }
            "desktopAndWindows" if draws_own_glass() => WINDOWS_10_BLUR_DESCRIPTION,
            _ => "Everything behind the window, softly blurred, or just your desktop picture.",
        };
        let tiles: Vec<AnyElement> = SHOW_BEHIND
            .iter()
            .map(|(value, label, sub)| {
                let picked = *value == source;
                let image = self.art_image(&format!("source-{value}"), || art::source_art(value));
                let value = *value;
                let sub = if value == "desktopAndWindows" && draws_own_glass() {
                    "Your desktop picture, blurred"
                } else {
                    *sub
                };
                h_flex()
                    .id(SharedString::from(format!("theme-glass-source-{value}")))
                    .flex_1()
                    .min_w_0()
                    .max_w(px(230.0))
                    .gap(px(9.0))
                    .px(px(10.0))
                    .py(px(7.0))
                    .rounded(px(9.0))
                    .border_1()
                    .border_color(hsla(if picked {
                        p.foreground_alpha(0.85)
                    } else {
                        p.hairline
                    }))
                    .bg(card_background(&p))
                    .cursor_pointer()
                    .when(!picked, |this| {
                        let hover = p.foreground_alpha(0.3);
                        this.hover(move |this| this.border_color(hsla(hover)))
                    })
                    .on_click(cx.listener(move |page, _: &ClickEvent, _window, cx| {
                        page.save("windowGlassSource", json!(value), cx);
                    }))
                    .child(
                        div()
                            .relative()
                            .flex_shrink_0()
                            .w(px(34.0))
                            .h(px(24.0))
                            .rounded(px(5.0))
                            .overflow_hidden()
                            .when_some(image, |this, image| {
                                this.child(
                                    img(image)
                                        .absolute()
                                        .left_0()
                                        .top_0()
                                        .size_full()
                                        .object_fit(ObjectFit::Fill),
                                )
                            })
                            .when(value == "desktopAndWindows", |this| {
                                this.child(
                                    div()
                                        .absolute()
                                        .left(px(4.0))
                                        .top(px(4.0))
                                        .w(px(15.0))
                                        .h(px(11.0))
                                        .rounded(px(2.0))
                                        .bg(hsla(modal_rgba(0xffffff, 0.38))),
                                )
                            }),
                    )
                    .child(
                        v_flex()
                            .min_w_0()
                            .child(
                                div()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .text_size(px(12.0))
                                    .line_height(px(15.0))
                                    .text_color(hsla(p.foreground))
                                    .when(picked, |this| this.font_weight(gpui::FontWeight::MEDIUM))
                                    .child(*label),
                            )
                            .child(
                                div()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .text_size(px(11.0))
                                    .line_height(px(13.0))
                                    .text_color(hsla(p.muted))
                                    .child(sub),
                            ),
                    )
                    .into_any_element()
            })
            .collect();
        setting_row(
            &p,
            "windowGlassSource",
            t.spec_plain("windowGlassSource", "Show behind", description)
                .dependent()
                .wide(),
            Some(reset_key::<Self>("windowGlassSource")),
            h_flex()
                .w_full()
                .gap(px(8.0))
                .children(tiles)
                .into_any_element(),
            cx,
        )
    }

    fn more_transparency_rows(
        &mut self,
        t: &ThemeCx,
        dark: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let p = t.p;
        let values = t.values.clone();
        let source = values.string("windowGlassSource");
        let mut rows: Vec<AnyElement> = Vec::new();
        // Video position, Speed, Brightness and Play only when plugged in live directly under the
        // Animated gallery in Artwork above (artwork.rs); here only Wallpaper / legacy Picture has
        // a position to pick.
        let uses_placement = source == "wallpaper" || source == "customImage";
        if uses_placement && t.visible("windowGlassImagePlacement") {
            let options = settings_catalog()
                .options(module::SETTINGS, "WINDOW_GLASS_IMAGE_PLACEMENT_OPTIONS");
            let allowed: Vec<String> = options.iter().map(|option| option.value.clone()).collect();
            rows.push(select_field(
                self,
                &p,
                "windowGlassImagePlacement",
                t.spec(
                    "windowGlassImagePlacement",
                    if source == "wallpaper" {
                        "Wallpaper position"
                    } else {
                        "Picture position"
                    },
                    "Stays with the desktop can trail the window while you drag it.",
                )
                .dependent(),
                Some(reset_key::<Self>("windowGlassImagePlacement")),
                &options,
                &values.choice("windowGlassImagePlacement", &allowed),
                None,
                |page: &mut Self, next, _window, cx| {
                    page.save("windowGlassImagePlacement", json!(next), cx)
                },
                window,
                cx,
            ));
        }
        let sidebar_range = (
            number("MIN_WINDOW_GLASS_SIDEBAR_OPACITY_PERCENT"),
            number("MAX_WINDOW_GLASS_SIDEBAR_OPACITY_PERCENT"),
        );
        let work_range = (
            number("MIN_WINDOW_GLASS_WORK_AREA_TINT_PERCENT"),
            number("MAX_WINDOW_GLASS_WORK_AREA_TINT_PERCENT"),
        );
        let tints = [
            (
                "windowGlassSidebarOpacityDark",
                "Sidebar tint in dark mode",
                "How much of the desktop the sidebar hides in dark mode. Lower shows more of your desktop through it.",
                sidebar_range,
                false,
            ),
            (
                "windowGlassWorkAreaTintDark",
                "Work area tint in dark mode",
                "How much of the desktop the work area hides in dark mode, set on its own so either area can be the darker one. Lower shows more of your desktop through it.",
                work_range,
                false,
            ),
            (
                "windowGlassSidebarOpacityLight",
                "Sidebar tint in light mode",
                "How much of the desktop the sidebar hides in light mode. Lower shows more of your desktop through it.",
                sidebar_range,
                true,
            ),
            (
                "windowGlassWorkAreaTintLight",
                "Work area tint in light mode",
                "How much of the desktop the work area hides in light mode, set on its own so either area can be the darker one. Lower shows more of your desktop through it.",
                work_range,
                true,
            ),
        ];
        // The setup on show's two tints (CDXC:Theming 2026-12-03 in setups.rs).
        let shown_tints: Vec<_> = tints
            .into_iter()
            .filter(|(key, _, _, _, light)| *light != dark && t.visible(key))
            .collect();
        if !shown_tints.is_empty() {
            rows.push(subhead(&p, None, "Fine-tune the tints"));
        }
        for (key, label, description, range, _) in shown_tints {
            let (label, description) = (
                label
                    .replace(" in dark mode", "")
                    .replace(" in light mode", ""),
                description
                    .replace(" in dark mode", "")
                    .replace(" in light mode", ""),
            );
            rows.push(slider_number_field(
                self,
                &p,
                t.spec(key, &label, &description).dependent(),
                Some(reset_key::<Self>(key)),
                SliderBinding {
                    key,
                    min: range.0,
                    max: range.1,
                    step: 1.0,
                },
                values.f64(key),
                window,
                cx,
            ));
        }
        rows.extend(self.menu_blur_row(t, window, cx));
        rows
    }

    /// Menu blur (macOS), a Power User Flag.
    fn menu_blur_row(
        &mut self,
        t: &ThemeCx,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let p = t.p;
        // Windows and Linux menus use the system's own blur, which has no radius to set. A Power
        // User Flag (CDXC:Settings 2026-11-27): the body pass leaves it out and the page's fold
        // draws it alone (`menu_blur_section`).
        if cfg!(target_os = "macos") && t.visible("windowGlassMenuBlurRadius") {
            return Some(slider_number_field(
                self,
                &p,
                t.spec(
                    "windowGlassMenuBlurRadius",
                    "Menu blur",
                    "How soft what shows behind menus, panels, dialogs and tooltips looks, in points. Menus, panels and dialogs blur a quarter more than this number; tooltips use it as is. 0 shows it sharp. Applies to menus opened after the change.",
                ),
                Some(reset_key::<Self>("windowGlassMenuBlurRadius")),
                SliderBinding {
                    key: "windowGlassMenuBlurRadius",
                    min: number("MIN_WINDOW_GLASS_BLUR_RADIUS"),
                    max: number("MAX_WINDOW_GLASS_BLUR_RADIUS"),
                    step: 1.0,
                },
                t.values.f64("windowGlassMenuBlurRadius"),
                window,
                cx,
            ));
        }
        None
    }

    /// Themes' Power User Flags: Menu blur on its own (CDXC:Settings 2026-11-27 in search.rs).
    pub(super) fn menu_blur_section(
        &mut self,
        t: &ThemeCx,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let p = t.p;
        let rows: Vec<AnyElement> = self.menu_blur_row(t, window, cx).into_iter().collect();
        super::super::super::fields::settings_section(&p, "Menus", None, None, rows)
            .map(IntoElement::into_any_element)
    }

    /// Behind the glass: the four picture cards.

    pub(super) fn live_gallery(
        &mut self,
        p: &SettingsPalette,
        values: &super::super::super::store::SettingsValues,
        light: bool,
        can_choose_video: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // The setup on show's animation only (CDXC:Theming 2026-12-03 in setups.rs).
        let selected = values.string(if light {
            "windowGlassLiveStyleLight"
        } else {
            "windowGlassLiveStyleDark"
        });
        let video_key = if light {
            "windowGlassVideoLight"
        } else {
            "windowGlassVideoDark"
        };
        let style_key = if light {
            "windowGlassLiveStyleLight"
        } else {
            "windowGlassLiveStyleDark"
        };
        let video = values.string(video_key);
        let error = self
            .video_error
            .as_ref()
            .filter(|(error_light, _)| *error_light == light)
            .map(|(_, message)| message.clone());
        let head = h_flex()
            .w_full()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .child(
                div()
                    .text_size(px(13.0))
                    .line_height(px(18.57))
                    .text_color(hsla(p.foreground))
                    .child(format!(
                        "{}: {}",
                        ghostex_i18n::tr(if light { "Light setup" } else { "Dark setup" }),
                        ghostex_i18n::tr(&style_label(&selected))
                    )),
            )
            .child(
                div()
                    .text_size(px(12.0))
                    .line_height(px(17.14))
                    .text_color(hsla(p.muted))
                    .child(ghostex_i18n::tr(
                        "Animations are drawn in your theme colours.",
                    )),
            );
        let ring = p.ring;
        let hover_border = p.foreground_alpha(0.22);
        let mut cards: Vec<AnyElement> = settings_catalog()
            .options(module::SETTINGS, "WINDOW_GLASS_LIVE_STYLE_OPTIONS")
            .into_iter()
            .map(|option| {
                let poster_key =
                    format!("{}-{}", option.value, if light { "light" } else { "dark" });
                let poster = match self.posters.get(&poster_key) {
                    Some(poster) => Some(poster.clone()),
                    None => {
                        let poster = gallery::poster(&option.value, light);
                        if let Some(poster) = &poster {
                            self.posters.insert(poster_key, poster.clone());
                        }
                        poster
                    }
                };
                let is_selected = selected == option.value;
                let value = option.value.clone();
                live_card(
                    p,
                    SharedString::from(format!("glass-live-{}", option.value)),
                    option.label.clone(),
                    poster.map(|poster| {
                        img(poster)
                            .w_full()
                            .h_full()
                            .object_fit(ObjectFit::Cover)
                            .into_any_element()
                    }),
                    is_selected,
                    ring,
                    hover_border,
                    move |page: &mut Self, cx| page.save(style_key, json!(value.clone()), cx),
                    cx,
                )
            })
            .collect();
        if video_available() {
            let has_video = !video.is_empty();
            cards.push(live_card(
                p,
                "glass-live-video".into(),
                "Your video".to_string(),
                Some(video_poster(p)),
                selected == "video",
                ring,
                hover_border,
                move |page: &mut Self, cx| {
                    // `pickVideo`: pick the card, and open the dialog while no file is chosen yet.
                    page.save(style_key, json!("video"), cx);
                    if !has_video && can_choose_video {
                        page.post_picker("pickWindowGlassVideoFile", light, cx);
                    }
                },
                cx,
            ));
        }
        let columns = if p.narrow {
            LIVE_COLUMNS_NARROW
        } else {
            LIVE_COLUMNS
        };
        let mut grid_rows: Vec<AnyElement> = Vec::new();
        let mut cards = cards.into_iter().peekable();
        while cards.peek().is_some() {
            let mut row: Vec<AnyElement> = cards.by_ref().take(columns).collect();
            while row.len() < columns {
                row.push(div().flex_1().min_w_0().into_any_element());
            }
            grid_rows.push(
                h_flex()
                    .w_full()
                    .gap(px(8.0))
                    .children(row)
                    .into_any_element(),
            );
        }
        let mut gallery = v_flex()
            .w_full()
            .gap(px(12.0))
            .pt(px(4.0))
            .pb(px(8.0))
            .child(head)
            .child(v_flex().w_full().gap(px(8.0)).children(grid_rows));
        if video_available() && selected == "video" {
            gallery = gallery.child(self.video_slot(p, light, &video, error, can_choose_video, cx));
        }
        gallery.into_any_element()
    }

    /// The chosen video's file with Change… and Clear, or why the last pick was refused.
    fn video_slot(
        &mut self,
        p: &SettingsPalette,
        light: bool,
        video: &str,
        error: Option<String>,
        can_choose: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = if light {
            "windowGlassVideoLight"
        } else {
            "windowGlassVideoDark"
        };
        let has_video = !video.is_empty();
        let actions: AnyElement = if can_choose {
            let mut buttons = vec![settings_sized_button(
                p,
                "glass-live-video-choose",
                if has_video {
                    "Change…"
                } else {
                    "Choose file…"
                },
                None,
                None,
                SizedButtonVariant::Secondary,
                SizedButtonSize::Sm,
                false,
                None,
                move |page: &mut Self, _window, cx| {
                    page.post_picker("pickWindowGlassVideoFile", light, cx)
                },
                cx,
            )];
            if has_video {
                buttons.push(settings_sized_button(
                    p,
                    "glass-live-video-clear",
                    "Clear",
                    None,
                    None,
                    SizedButtonVariant::Outline,
                    SizedButtonSize::Sm,
                    false,
                    None,
                    move |page: &mut Self, _window, cx| page.save(key, json!(""), cx),
                    cx,
                ));
            }
            h_flex().gap(px(6.0)).children(buttons).into_any_element()
        } else {
            div()
                .text_size(px(12.0))
                .line_height(px(17.14))
                .text_color(hsla(p.muted))
                .child(ghostex_i18n::tr(
                    "Videos are chosen in the Ghostex desktop app.",
                ))
                .into_any_element()
        };
        h_flex()
            .w_full()
            .flex_wrap()
            .items_center()
            .gap_x(px(12.0))
            .gap_y(px(8.0))
            .px(px(12.0))
            .py(px(8.0))
            .rounded(px(10.0))
            .border_1()
            .border_color(hsla(p.hairline))
            .child(
                div()
                    .id("glass-live-video-file")
                    .flex_1()
                    .min_w(px(192.0))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(px(13.0))
                    .line_height(px(18.57))
                    .text_color(hsla(p.foreground))
                    .when(has_video, |this| {
                        this.tooltip(tooltip_text(video.to_string()))
                    })
                    .child(if has_video {
                        file_name(video)
                    } else {
                        ghostex_i18n::tr("No video chosen yet, so the glass shows the live blur.")
                            .to_string()
                    }),
            )
            .child(actions)
            .children(error.map(|error| {
                div()
                    .w_full()
                    .text_size(px(12.0))
                    .line_height(px(17.14))
                    .text_color(hsla(p.destructive))
                    .child(crate::app::screenshot_mode::masked_string(error))
            }))
            .into_any_element()
    }
}

/// One card of the Live grid: the 16:10 poster and the style's name, ringed when picked.
#[allow(clippy::too_many_arguments)]
fn live_card(
    p: &SettingsPalette,
    id: SharedString,
    label: String,
    poster: Option<AnyElement>,
    selected: bool,
    ring: gpui::Rgba,
    hover_border: gpui::Rgba,
    on_pick: impl Fn(&mut ThemeTab, &mut Context<ThemeTab>) + 'static,
    cx: &mut Context<ThemeTab>,
) -> AnyElement {
    let card = v_flex()
        .id(id)
        .w_full()
        .overflow_hidden()
        .rounded(px(10.0))
        .border_1()
        .border_color(hsla(if selected { ring } else { p.hairline }))
        .when(!selected, |this| {
            this.hover(move |this| this.border_color(hsla(hover_border)))
        })
        .on_click(cx.listener(move |page, _: &ClickEvent, _window, cx| on_pick(page, cx)))
        .child(
            div()
                .w_full()
                .aspect_ratio(16.0 / 10.0)
                .overflow_hidden()
                .children(poster),
        )
        .child(
            div()
                .pt(px(6.0))
                .px(px(8.0))
                .pb(px(7.0))
                .text_size(px(12.0))
                .line_height(px(17.14))
                .text_color(hsla(p.foreground))
                .child(crate::app::window::native_modal_kit::tr_text(label)),
        );
    // `box-shadow: 0 0 0 2px <ring 35%>` outside the card, drawn as a ring so it does not also
    // fill under the card's transparent name strip.
    div()
        .relative()
        .flex_1()
        .min_w_0()
        .when(selected, |this| {
            this.child(
                div()
                    .absolute()
                    .left(px(-2.0))
                    .top(px(-2.0))
                    .right(px(-2.0))
                    .bottom(px(-2.0))
                    .rounded(px(12.0))
                    .border_2()
                    .border_color(hsla(css_fade(ring, 0.35))),
            )
        })
        .child(card)
        .into_any_element()
}

/// "Your video": a play glyph on a quiet wash instead of a rendered poster.
fn video_poster(p: &SettingsPalette) -> AnyElement {
    div()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .bg(gpui::linear_gradient(
            150.0,
            gpui::linear_color_stop(hsla(p.foreground_alpha(0.10)), 0.0),
            gpui::linear_color_stop(hsla(p.foreground_alpha(0.03)), 1.0),
        ))
        // `.glass-live-video-glyph`: a CSS border triangle, 0.8rem wide and 1rem tall.
        .child(
            gpui::svg()
                .path("modals/settings/glass-live-play.svg")
                .ml(px(3.2))
                .w(px(12.8))
                .h(px(16.0))
                .text_color(hsla(p.foreground_alpha(0.55))),
        )
        .into_any_element()
}
