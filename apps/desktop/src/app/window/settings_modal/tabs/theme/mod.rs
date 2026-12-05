//! The rail's Interface pages (packages/core-ui/settings-modal/tabs/theme.tsx (deleted 2026-10-01) and theme-simple-controls.tsx (deleted 2026-10-01)):
//! Themes (Themes, Colours, Glass, Chat colours, Fine-tune colours, Terminal colours), Text & Fonts,
//! Size & Zoom and Window & Layout, one view drawing the page it was made for. Each page's rows are
//! one General catalog section (`theming`, `textFonts`, `sizeZoom`, `windowLayout`), so the same
//! search finds them.
//!
//! CDXC:Theming 2026-10-16 DECISION:
//! User: "doesn't look so good … can we please make this look nicer? … don't copy everything", then picked direction A (Calm rows) of the mockups in docs/2026-10-16/theme-page. Supersedes the 2026-09-25 layout. The Theme page's rows carry an icon tile (this page only; other pages keep their rows). Appearance is three preview cards (System, Light, Dark). Each group is one card whose rare rows fold under a More row: Colours (Dark mode colour and Light mode colour as two rows of squares, Colourfulness; More: the sidebar and work area set apart, the active pane outline), Transparency (one Off / Dark only / Always control replacing Enable transparency and Use transparency, Strength, Blur, Behind the glass with its pictures or Live gallery; More: picture position, Live speed and brightness, play only when plugged in, the four tints, menu blur) and Chat and terminal (the two themes; More: the terminal palettes), then Related on General. The three-way choices keep the existing row control ("same as what we have now dont change this") and Blur stays as it was ("dont change this"). Custom colour is a "+" square after the squares that opens the Pick Color dialog right at it; no rows open under the colour row (2026-10-17, User: "very bad to have the same colors twice here why??? pls fix no need for these 2 rows that appear when i click on the + option in the colors pls"). The custom colour's depth has no control of its own: Colourfulness sets it (2026-10-17, the user's pick: "Remove it: Colourfulness alone sets how deep the custom colour is"). The squares are "smaller and simpler": 20px, one flat colour, today's ring drawn thinner. A search hit inside a group's More opens it. The page itself is split into four since 2026-11-18 (CDXC:Settings in model.rs): Appearance and the presets lead Themes, the active pane outline moved to Window & Layout, the terminal palettes show without a More row, Theme colours is Fine-tune colours with every row under its More row, and Related on General is gone (its two links sat in Size & Zoom and Terminal colours until 2026-11-19, when the settings they opened moved onto these pages: CDXC:Settings in the settings catalog's general/theme.rs).
pub(crate) mod art;
pub(crate) mod artwork;
mod chat_colours;
mod chat_preview;
pub(crate) mod colours;
mod community;
mod controls;
mod font;
pub(crate) mod gallery;
mod interface_scale;
mod library;
mod panels;
pub(crate) mod presets;
pub(crate) mod prompt_gallery;
pub(crate) mod role_defaults;
pub(crate) mod roles;
mod submit;
pub(crate) mod swatches;
mod terminal_background;
mod terminal_text;
pub(crate) mod transparency;
mod user_themes;

use super::super::super::native_modal_kit::*;
use super::super::catalog::{SettingOption, module, settings_catalog};
use super::super::fields::{
    ButtonVariant, DropdownState, FieldStates, RowSpec, SettingsPage, SliderSaver,
    bool_segmented_key, open_tint_picker, reset_key, searchable_select_field, segmented_field,
    select_field, setting_row, settings_icon_button, settings_section, toggle_field,
    toggle_field_with, trigger_tint_picker,
};
use super::super::model::SettingsTabId;
use super::super::page::{PageBlock, settings_page};
use super::super::palette::SettingsPalette;
use super::super::rail::{rail_pages, render_no_matches};
use super::super::store::{SettingsStore, SettingsStoreEvent, SettingsValues};
use colours::{
    COLOURFULNESS_LAST_POSITION, area_colourfulness_patch, colourfulness_display_step,
    colourfulness_patch, colourfulness_points, colourfulness_step_index, preset_label,
    preset_options, preview_colours, swatch_paint,
};
use controls::{
    ICON_APPEARANCE, ICON_CHAT, ICON_COLOURFULNESS, ICON_DARK, ICON_LIGHT, ICON_TERMINAL,
    SWATCH_GAP, colourfulness_preview, colourfulness_slider, custom_swatch, more_options_button,
    swatch,
};
use gpui::{
    AnyElement, AnyView, App, AppContext as _, Context, Entity, IntoElement, ParentElement as _,
    Render, RenderImage, SharedString, Styled as _, Window, WindowAppearance, canvas, div, px,
};
use gpui_component::h_flex;
use serde_json::{Map, Value, json};
use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use swatches::swatch_colour;

/// `GHOSTTY_THEME_UNMANAGED_VALUE`.
const GHOSTTY_THEME_UNMANAGED_VALUE: &str = "__ghostex_ghostty_theme_unmanaged__";

/// A group with its own More options (`ThemeMoreOptionsGroup`).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum MoreGroup {
    Colours,
    Transparency,
    ThemeColours,
    /// Size & Zoom's More size options: Scale areas separately and what it shows.
    Size,
}

impl MoreGroup {
    fn index(self) -> usize {
        match self {
            MoreGroup::Colours => 0,
            MoreGroup::Transparency => 1,
            MoreGroup::ThemeColours => 2,
            MoreGroup::Size => 3,
        }
    }

    /// `THEME_MORE_OPTIONS_KEYS`: the rows inside the group's More options, so a search hit on one
    /// of them opens it.
    fn keys(self) -> &'static [&'static str] {
        match self {
            MoreGroup::Colours => &["themeSidebarContrast", "themeWorkAreaContrast"],
            MoreGroup::Transparency => &[
                "windowGlassSameForLightAndDark",
                "windowGlassImagePlacement",
                "windowGlassSidebarOpacityDark",
                "windowGlassWorkAreaTintDark",
                "windowGlassSidebarOpacityLight",
                "windowGlassWorkAreaTintLight",
                "windowGlassMenuBlurRadius",
            ],
            MoreGroup::ThemeColours => &["themeRoles"],
            MoreGroup::Size => &[
                "interfaceScaleAreasSeparately",
                "agentManagerZoomPercent",
                "sessionChatZoomPercent",
                "filesZoomPercent",
                "terminalFontSize",
                "linuxDisplayScale",
            ],
        }
    }
}

thread_local! {
    /// `rememberedThemeMoreOptionsOpen`: each group's More options stays as it was left for the rest
    /// of this app run.
    ///
    /// CDXC:Settings 2026-11-25 DECISION:
    /// User: "in the themes page in settings pls always collapse the more colors thing by defualt when i open settings unless that in the current session of the app i had expanded them then they we remember this accross just the current session (cuz maybe someone expanded it cuz he's owrking on a theme dont want to keep closing it on them". More colour options and More theme colours start closed in every app run, and More theme colours no longer opens by itself while one of its colours is set (its summary still says how many are). Opening or closing one is kept here, in memory only, for every Settings window of this run until the app quits; nothing is saved. A search hit inside a fold still shows its rows, and an action that points at the rows (Change them after an agent-made look) still opens it.
    static REMEMBERED_MORE_OPEN: Cell<[bool; 4]> = const { Cell::new([false; 4]) };
}

/// One of the rail's Interface pages (Themes, Text & Fonts, Size & Zoom, Window & Layout): the same
/// view, drawing the groups of page `page` (CDXC:Settings 2026-11-18 in model.rs).
pub(crate) fn theme_tab_view(
    store: &Entity<SettingsStore>,
    page: SettingsTabId,
    window: &mut Window,
    cx: &mut App,
) -> AnyView {
    cx.new(|cx| ThemeTab::new(store.clone(), page, window, cx))
        .into()
}

/// CDXC:Settings 2026-11-08 WHY:
/// At a narrow Settings window (640 base) the Colours rows broke: a row keeps its control on the
/// right at up to 60% of the width without shrinking it, and the sixteen squares (436pt) or the
/// Colourfulness slider (about 400pt) did not fit beside the label and its readout, so "Light mode
/// colour" wrapped one letter per line and the squares overlapped it. Below these card widths the
/// row puts its control under the label (the Appearance row's layout); the squares also wrap if
/// even that is too narrow. The widths are the label, readout, icon tile, padding and control at
/// their longest ("Midnight · follows dark mode").
const COLOUR_ROW_SIDE_BY_SIDE: f32 = 880.0;
const COLOURFULNESS_ROW_SIDE_BY_SIDE: f32 = 640.0;

pub(crate) struct ThemeTab {
    pub(super) store: Entity<SettingsStore>,
    /// Which Interface page this view draws.
    page: SettingsTabId,
    fields: FieldStates,
    /// Which appearance the Colourfulness preview shows while Appearance is System (the window's
    /// own, or light for the preview binary's `theme-light-scheme`).
    pub(super) scheme_dark: bool,
    /// `splitAreas`: More colour options sets the sidebar and work area apart.
    split_areas: bool,
    more_open: [bool; 4],
    /// Why the last picked glass video was refused, and for which appearance.
    pub(super) video_error: Option<(bool, String)>,
    pub(super) images: HashMap<String, Arc<RenderImage>>,
    pub(super) posters: HashMap<String, Arc<gpui::Image>>,
    palette_dark_dropdown: DropdownState,
    palette_light_dropdown: DropdownState,
    font_dropdown: DropdownState,
    pending_font: Option<String>,
    monospace_font_dropdown: DropdownState,
    pending_monospace_font: Option<String>,
    /// The themes library: its tab, filter and search (library.rs).
    library: library::ThemeLibrary,
    /// The Community tab's catalog, Apply and Undo (community.rs).
    community: community::Community,
    /// Submit to Community themes' form (submit.rs).
    submit: submit::SubmitForm,
    /// The agent-made looks: the one being applied or undone, and the last one applied
    /// (prompt_gallery.rs).
    prompt_gallery: prompt_gallery::PromptGallery,
    /// Your themes: naming, the … actions and Undo of the last switch (user_themes.rs).
    user_themes: user_themes::UserThemes,
    /// The Colours card's width at the last paint, so rows too narrow for their label and control
    /// side by side put the control under the label (`stacks`).
    row_width: Rc<Cell<f32>>,
}

fn palette_dark_dropdown(page: &mut ThemeTab) -> &mut DropdownState {
    &mut page.palette_dark_dropdown
}

fn palette_light_dropdown(page: &mut ThemeTab) -> &mut DropdownState {
    &mut page.palette_light_dropdown
}

impl ThemeTab {
    fn new(
        store: Entity<SettingsStore>,
        page: SettingsTabId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&store, |page: &mut Self, _, cx| {
            if page.page == SettingsTabId::Theme {
                page.community_settings_changed(cx);
            }
            cx.notify()
        })
        .detach();
        chat_preview::register_preview_fonts(cx);
        cx.subscribe(
            &store,
            |page: &mut Self, store, event: &SettingsStoreEvent, cx| {
                let SettingsStoreEvent::HostPayload(kind) = event;
                if kind == "windowGlassVideoFilePicked" {
                    let payload = store
                        .read(cx)
                        .host_payload(kind)
                        .cloned()
                        .unwrap_or_default();
                    let light = payload.get("appearance").and_then(Value::as_str) == Some("light");
                    page.video_error = payload
                        .get("error")
                        .and_then(Value::as_str)
                        .filter(|error| !error.is_empty())
                        .map(|error| (light, error.to_string()));
                    cx.notify();
                }
            },
        )
        .detach();
        let values = store.read(cx).values();
        // `initialThemeScheme`: what System shows, the window's own appearance; a set Appearance
        // wins over it while rendering (`preview_scheme_dark`).
        let scheme_dark = !matches!(
            window.appearance(),
            WindowAppearance::Light | WindowAppearance::VibrantLight
        );
        let sidebar = values.f64("themeSidebarContrast");
        let split_areas = sidebar != values.f64("themeWorkAreaContrast")
            || colours::colourfulness_step_for_points(sidebar).is_none();
        let separately =
            ghostex_settings_catalog::interface_scale::scale_areas_separately(values.map());
        let mut page = Self {
            store,
            page,
            fields: FieldStates::default(),
            scheme_dark,
            split_areas,
            more_open: REMEMBERED_MORE_OPEN.with(Cell::get),
            video_error: None,
            images: HashMap::new(),
            posters: HashMap::new(),
            // : the palette lists stop at 320px.
            palette_dark_dropdown: DropdownState::with_max_height(320.0),
            palette_light_dropdown: DropdownState::with_max_height(320.0),
            font_dropdown: DropdownState::default(),
            pending_font: None,
            monospace_font_dropdown: DropdownState::default(),
            pending_monospace_font: None,
            library: library::ThemeLibrary::default(),
            community: community::Community::default(),
            submit: submit::SubmitForm::default(),
            prompt_gallery: prompt_gallery::PromptGallery::default(),
            user_themes: user_themes::UserThemes::default(),
            row_width: Rc::new(Cell::new(f32::INFINITY)),
        };
        // More size options opens by itself while the areas are sized apart, so their sliders show.
        if separately {
            page.more_open[MoreGroup::Size.index()] = true;
        }
        if page.page == SettingsTabId::Theme {
            page.load_codex_account(cx);
            // From gxserver's copy: the applied line and Applied need it before the tab opens.
            page.load_community(false, cx);
        }
        page.apply_preview_state(window, cx);
        page
    }

    /// The preview binary's `theme-*` states open the groups they show.
    fn apply_preview_state(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let state = self
            .store
            .read(cx)
            .request()
            .preview_state
            .clone()
            .unwrap_or_default();
        if state == "theme-more"
            || state.starts_with("theme-glass")
            || state == "theme-custom"
            || state == "theme-colours"
        {
            self.more_open = [true; 4];
        }
        // The preview binary's `theme-role-picker` opens Your messages' Pick Color dialog.
        if state == "theme-role-picker" {
            let values = self.store.read(cx).values();
            let roles = values.value("themeRoles");
            let base = ghostex_settings_catalog::theme_colours::work_area_background_for_variant(
                values.map(),
                false,
            );
            let hex = roles["dark"]["userMessage"]
                .as_str()
                .and_then(|raw| ghostex_settings_catalog::theme_roles::parse_role_value(raw).ok())
                .map(|value| {
                    let [r, g, b, _] = value.rgba_on_base(false, base);
                    let byte = |channel: f32| (channel * 255.0).round() as u8;
                    format!("#{:02x}{:02x}{:02x}", byte(r), byte(g), byte(b))
                })
                .unwrap_or_else(|| "#808080".to_string());
            self.open_role_picker("userMessage", false, &hex, None, window, cx);
        }
        if state == "theme-light-scheme" {
            self.scheme_dark = false;
        }
        // The preview binary's `theme-community…` states open the Community tab, and
        // `theme-submit` opens Submit to Community themes for the first saved theme (library.rs,
        // submit.rs).
        if state.starts_with("theme-community") {
            self.preview_library_community(cx);
        }
        if state == "theme-submit" {
            self.preview_submit(window, cx);
        }
        // The preview binary's `theme-yours-naming` and `theme-yours-managing` (user_themes.rs).
        if state == "theme-yours-naming" || state == "theme-yours-managing" {
            self.preview_user_themes(state == "theme-yours-naming", window, cx);
        }
        // The preview binary's `theme-custom-picker` opens the dark "+" square's Pick Color dialog.
        if state == "theme-custom-picker" {
            let tint = self.store.read(cx).values().string(custom_tint_key(true));
            open_tint_picker(self, custom_tint_key(true), &tint, window, cx);
        }
        if state.starts_with("theme-glass") {
            let store = self.store.clone();
            store.update(cx, |store, cx| {
                store.scroll_to_section(SettingsTabId::Theme, "transparency", cx)
            });
        }
    }

    fn more_shown(
        &self,
        group: MoreGroup,
        searching: bool,
        visible: &dyn Fn(&str) -> bool,
    ) -> bool {
        self.more_open[group.index()] || more_has_hit(group, searching, visible)
    }

    fn set_more_open(&mut self, group: MoreGroup, open: bool, cx: &mut Context<Self>) {
        self.more_open[group.index()] = open;
        let remembered = self.more_open;
        REMEMBERED_MORE_OPEN.with(|cell| cell.set(remembered));
        cx.notify();
    }

    pub(super) fn save(&mut self, key: &str, value: Value, cx: &mut Context<Self>) {
        let store = self.store.clone();
        store.update(cx, |store, cx| store.update_setting(key, value, cx));
    }

    pub(super) fn save_patch(&mut self, patch: Map<String, Value>, cx: &mut Context<Self>) {
        let store = self.store.clone();
        store.update(cx, |store, cx| {
            store.apply_patch(patch, "settings:control", cx)
        });
    }

    /// Saves a whole look (a saved theme, the look from before trying) as it is, both setups under
    /// their own keys, not into the shown setup (`SettingsStore::setup_patch`).
    pub(super) fn save_look(&mut self, patch: Map<String, Value>, cx: &mut Context<Self>) {
        let store = self.store.clone();
        store.update(cx, |store, cx| {
            store.apply_patch(patch, "settings:look", cx)
        });
    }

    /// A colour for one setup's window (`dark` for the Dark setup). The other setup keeps its own
    /// colour (CDXC:Theming 2026-12-03 in the settings catalog's setups.rs): it no longer follows.
    fn select_preset(&mut self, dark: bool, preset: String, cx: &mut Context<Self>) {
        let key = if dark {
            "darkThemePreset"
        } else {
            "lightThemePreset"
        };
        let mut patch = Map::new();
        patch.insert(key.to_string(), json!(preset));
        self.save_patch(patch, cx);
    }
}

/// The tint key of one mode's custom colour.
fn custom_tint_key(dark: bool) -> &'static str {
    if dark {
        "customSidebarTitlebarBackgroundTintColor"
    } else {
        "customSidebarTitlebarLightBackgroundTintColor"
    }
}

/// `moreHasHit`: while searching, a hit on a row inside the group's More options opens it.
fn more_has_hit(group: MoreGroup, searching: bool, visible: &dyn Fn(&str) -> bool) -> bool {
    searching && group.keys().iter().any(|key| visible(key))
}

impl SettingsPage for ThemeTab {
    fn settings_store(&self) -> &Entity<SettingsStore> {
        &self.store
    }

    fn field_states(&mut self) -> &mut FieldStates {
        &mut self.fields
    }
}

/// What every Theme group reads while it renders.
#[derive(Clone)]
pub(super) struct ThemeCx {
    pub(super) p: SettingsPalette,
    pub(super) values: SettingsValues,
    pub(super) searching: bool,
    visible: Rc<dyn Fn(&str) -> bool>,
    /// This pass draws the page's Power User Flags (the fold at its bottom) instead of its body
    /// (CDXC:Settings 2026-11-27 in search.rs).
    pub(super) flags_pass: bool,
    /// The anchors the page body drew, so a section the fold repeats is titled "More … settings".
    shown_above_fold: Vec<String>,
    /// `hud.windowGlassBlockedBySystem`: the system's own transparency switch keeps the window opaque.
    pub(super) glass_blocked: bool,
    /// `nativeFilePickerAvailable`: the host can open file dialogs (`hud.appIconPickerUnavailable` is off).
    pub(super) native_picker: bool,
}

impl ThemeCx {
    pub(super) fn visible(&self, key: &str) -> bool {
        (self.visible)(key)
    }

    /// A section's title in this pass: inside the Power User Flags fold a section the page body
    /// already shows is "More <title> settings", as on the General pages (`GeneralCx::section_title`).
    pub(super) fn section_title(&self, anchor: &str, title: &str) -> String {
        if self.flags_pass && self.shown_above_fold.iter().any(|shown| shown == anchor) {
            format!("More {title} settings")
        } else {
            title.to_string()
        }
    }

    /// `getSettingModificationProps(key)` with the asterisk after the label.
    pub(super) fn spec_plain(&self, key: &str, label: &str, description: &str) -> RowSpec {
        RowSpec::new(label.to_string())
            .description(description.to_string())
            .keyed(&self.values, key)
            .marker_after_label()
    }

    /// `getSettingModificationProps(key)`.
    pub(super) fn spec(&self, key: &str, label: &str, description: &str) -> RowSpec {
        RowSpec::new(label.to_string())
            .description(description.to_string())
            .keyed(&self.values, key)
            .marker_after_label()
    }
}

/// `APPEARANCE_CHOICES`: System, Light, Dark, labelled as `SIDEBAR_THEME_SETTING_OPTIONS` labels them.
fn appearance_choices() -> Vec<SettingOption> {
    let labels = settings_catalog().options(module::SETTINGS, "SIDEBAR_THEME_SETTING_OPTIONS");
    ["dark-2", "plain-light", "system"]
        .iter()
        .map(|value| SettingOption {
            label: labels
                .iter()
                .find(|option| option.value == *value)
                .map(|option| option.label.clone())
                .unwrap_or_else(|| value.to_string()),
            value: value.to_string(),
        })
        .collect()
}

impl ThemeTab {
    fn colours_section(
        &mut self,
        t: &ThemeCx,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let p = t.p;
        let values = &t.values;
        let visible_fn = t.visible.clone();
        let visible = |key: &str| visible_fn(key);
        let dark_colour_visible = [
            "darkThemePreset",
            "customSidebarTitlebarBackgroundTintColor",
        ]
        .iter()
        .any(|key| visible(key));
        let light_colour_visible = [
            "lightThemePreset",
            "customSidebarTitlebarLightBackgroundTintColor",
        ]
        .iter()
        .any(|key| visible(key));
        let colours_visible = dark_colour_visible
            || light_colour_visible
            || visible("themeSidebarContrast")
            || more_has_hit(MoreGroup::Colours, t.searching, &visible);
        if !colours_visible {
            return None;
        }
        let mut rows: Vec<AnyElement> = Vec::new();
        // Only the setup on show's colour (CDXC:Theming 2026-12-03 in setups.rs).
        let light = self.store.read(cx).setup_light();
        if (light && light_colour_visible) || (!light && dark_colour_visible) {
            rows.push(self.theme_colour_row(t, !light, window, cx));
        }
        if visible("themeSidebarContrast") || visible("themeWorkAreaContrast") {
            let step = colourfulness_step_index(values);
            let control = h_flex()
                .items_center()
                .gap(px(12.0))
                .child(match step {
                    Some(step) => {
                        let saver: SliderSaver = Rc::new(
                            |store: &Entity<SettingsStore>, value, _commit, cx: &mut App| {
                                let step =
                                    value.round().clamp(0.0, COLOURFULNESS_LAST_POSITION as f64)
                                        as usize;
                                store.update(cx, |store, cx| {
                                    if colourfulness_step_index(&store.values()) != Some(step) {
                                        store.apply_patch(
                                            colourfulness_patch(step),
                                            "settings:control",
                                            cx,
                                        );
                                    }
                                });
                            },
                        );
                        colourfulness_slider(
                            self,
                            &p,
                            "themeColourfulness",
                            step,
                            saver,
                            window,
                            cx,
                        )
                    }
                    None => div()
                        .text_size(px(13.0))
                        .line_height(px(18.57))
                        .text_color(hsla(p.muted))
                        .whitespace_nowrap()
                        .child(ghostex_i18n::tr("Set per area"))
                        .into_any_element(),
                })
                .child(colourfulness_preview(
                    &p,
                    preview_colours(values, !self.store.read(cx).setup_light()),
                ))
                .into_any_element();
            rows.push(setting_row(
                &p,
                "themeColourfulness",
                t.spec_plain(
                    "themeSidebarContrast",
                    "Colourfulness",
                    "How much of the colour shows in the sidebar and work area. Subtle is deeper and nearly neutral, Vivid lighter and more colourful, and Full is the colour you picked itself.",
                )
                .icon(ICON_COLOURFULNESS)
                .stacked(self.stacks(COLOURFULNESS_ROW_SIDE_BY_SIDE)),
                Some(reset_key::<Self>("themeSidebarContrast")),
                control,
                cx,
            ));
        }
        let shown = self.more_shown(MoreGroup::Colours, t.searching, &visible);
        if !t.searching {
            let open = self.more_open[MoreGroup::Colours.index()];
            rows.push(more_options_button(
                &p,
                "theme-more-colours",
                "More colour options",
                "The sidebar and work area apart",
                shown,
                move |page, _window, cx| page.set_more_open(MoreGroup::Colours, !open, cx),
                cx,
            ));
        }
        if shown {
            rows.extend(self.more_colour_rows(t, window, cx));
        }
        settings_section(&p, "Colours", None, None, rows).map(IntoElement::into_any_element)
    }

    /// The window frame rows of the Advanced fold: the window buttons the sidebar's collapse keeps,
    /// then the side the close buttons of dialogs and toasts sit on. macOS only; None elsewhere or
    /// when a search hides both.
    ///
    /// CDXC:Settings 2026-11-08 DECISION:
    /// User: "please also move this whole setting under a new advanced area in the interface page in settings". Both rows moved out of Colours into the page's collapsed Advanced fold (`ADVANCED_MAIN_SETTING_KEYS`), as About does with Experimental: a search shows the matching rows in this section in place and the fold stays out. Superseded 2026-11-18 (CDXC:Settings in model.rs, Q4153): the rows are the Window & Layout page's Window frame group, shown without a fold.
    fn window_frame_section(&mut self, t: &ThemeCx, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = t.p;
        let values = &t.values;
        let mut rows: Vec<AnyElement> = Vec::new();
        // CDXC:Workarea 2026-11-25 DECISION in helpers/work_area_frame.rs: every platform.
        if t.visible("windowLayout") {
            let options = settings_catalog().options(module::SETTINGS, "WINDOW_LAYOUT_OPTIONS");
            let allowed: Vec<String> = options.iter().map(|option| option.value.clone()).collect();
            rows.push(segmented_field(
                &p,
                "windowLayout",
                t.spec_plain(
                    "windowLayout",
                    "Layout",
                    "Floating sidebar draws the sidebar as a card floating over the work area, which runs to the window's edges. Framed work area draws the work area as the card beside the sidebar.",
                ),
                Some(reset_key::<Self>("windowLayout")),
                &options,
                Some(values.choice("windowLayout", &allowed).as_str()),
                None,
                |page: &mut Self, next, _window, cx| {
                    let store = page.store.clone();
                    store.update(cx, |store, cx| store.update_setting("windowLayout", json!(next), cx));
                },
                cx,
            ));
        }
        if cfg!(target_os = "macos") && t.visible("showWindowButtonsWhenSidebarCollapsed") {
            rows.push(toggle_field(
                self,
                &p,
                "showWindowButtonsWhenSidebarCollapsed",
                t.spec_plain(
                    "showWindowButtonsWhenSidebarCollapsed",
                    "Show the window buttons when the sidebar is collapsed",
                    "Keep the red, yellow and green window buttons in the window's top left while the sidebar is collapsed. Off hides them until you open the floating sidebar, which carries them in its top row. Full screen keeps its own title bar either way.",
                ),
                values.bool("showWindowButtonsWhenSidebarCollapsed"),
                cx,
            ));
        }
        // CDXC:AppModal 2026-11-10 DECISION in window/round_close_button.rs: dialogs and toasts
        // close from their top left on macOS; this row puts the X back on the right.
        if cfg!(target_os = "macos") && t.visible("closeButtonsOnRight") {
            rows.push(bool_segmented_key(
                &p,
                "closeButtonsOnRight",
                t.spec_plain(
                    "closeButtonsOnRight",
                    "Close buttons",
                    "Where the X that closes dialogs and pop-up messages sits. Left (the default) is where macOS puts a window's close button.",
                ),
                [("Left", false), ("Right", true)],
                values.bool("closeButtonsOnRight"),
                cx,
            ));
        }
        if t.visible(panels::SCROLLBARS_KEY) {
            rows.push(self.scrollbars_row(t, cx));
        }
        settings_section(
            &p,
            t.section_title("windowFrame", "Window frame"),
            None,
            None,
            rows,
        )
        .map(IntoElement::into_any_element)
    }

    /// Ghostex uses: Dark, Light or Auto, the setup the app shows (`sidebarTheme`).
    ///
    /// CDXC:Theming 2026-12-03 DECISION:
    /// User: "user can pick either to use dark or light mode (or auto) also separately from configuring these 2." Q5955 picked its own small line at the top of Themes, apart from the setup the page edits; it replaces the 2026 System / Light / Dark preview cards.
    fn appearance_row(&mut self, t: &ThemeCx, cx: &mut Context<Self>) -> AnyElement {
        let p = t.p;
        let current = self.store.read(cx).appearance_mode();
        let options = appearance_choices();
        let selected = options
            .iter()
            .find(|option| option.value == current)
            .map_or("system", |option| option.value.as_str())
            .to_string();
        segmented_field(
            &p,
            "sidebarTheme",
            t.spec_plain(
                "sidebarTheme",
                "Ghostex uses",
                "Dark shows the Dark setup, Light the Light setup, and Auto follows your computer\u{2019}s light or dark mode.",
            )
            .icon(ICON_APPEARANCE),
            Some(reset_key::<Self>("sidebarTheme")),
            &options,
            Some(selected.as_str()),
            None,
            |page: &mut Self, next, _window, cx| page.save("sidebarTheme", json!(next), cx),
            cx,
        )
    }

    /// The Themes group's heading: the setup this page edits, and in Auto the round sun or moon
    /// button that flips to the other one.
    ///
    /// CDXC:Theming 2026-12-03 DECISION:
    /// User, of the Live page's Q5954 (B. One sun or moon button by the title): "We only need to show this switching between dark setup and light setup and all of this only when the user selects auto in the above... There's no reason for him to be selecting dark as his display mode and then have see the light setup." With Dark or Light the page is that setup only and has no button; in Auto it opens on the setup the computer wants and the button flips. Q5956: the setup Ghostex is not using shows while you edit it (`SettingsStore::flip_setup` previews it live) and goes back when you flip back or leave Themes.
    fn setup_heading(
        &mut self,
        p: &SettingsPalette,
        cx: &mut Context<Self>,
    ) -> (String, Option<SharedString>, Option<AnyElement>) {
        let store = self.store.read(cx);
        let light = store.setup_light();
        let auto = store.appearance_is_auto();
        let previewing = auto && light != crate::app::helpers::real_system_uses_light_appearance();
        let title = if light { "Light setup" } else { "Dark setup" };
        let description = if previewing {
            format!(
                "Showing your {} look while you change it. Ghostex goes back to your computer\u{2019}s {} mode when you flip back or leave Themes.",
                if light { "light" } else { "dark" },
                if light { "dark" } else { "light" },
            )
        } else if auto {
            format!(
                "Everything on this page is your {} look. Fonts and sizes are shared by both setups.",
                if light { "light" } else { "dark" },
            )
        } else {
            format!(
                "Ghostex uses {}, so everything on this page is your {} look. Fonts and sizes are shared by both setups.",
                if light { "Light" } else { "Dark" },
                if light { "light" } else { "dark" },
            )
        };
        let button = auto.then(|| {
            settings_icon_button(
                p,
                "theme-setup-flip",
                if light { ICON_DARK } else { ICON_LIGHT },
                14.0,
                30.0,
                ButtonVariant::Outline,
                Some(
                    if light {
                        "Switch to the Dark setup"
                    } else {
                        "Switch to the Light setup"
                    }
                    .into(),
                ),
                false,
                |page: &mut Self, _window, cx| {
                    let store = page.store.clone();
                    store.update(cx, |store, cx| store.flip_setup(cx));
                },
                cx,
            )
        });
        (title.to_string(), Some(description.into()), button)
    }

    /// Dark mode colour or Light mode colour: the sixteen squares and the "+" Custom square. The
    /// readout names the colour and says when it still follows the other mode.
    fn theme_colour_row(
        &mut self,
        t: &ThemeCx,
        dark: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = t.p;
        let values = &t.values;
        let key = if dark {
            "darkThemePreset"
        } else {
            "lightThemePreset"
        };
        let mode = if dark { "dark" } else { "light" };
        let selected = values.string(key);
        let step = colourfulness_display_step(values.f64("themeSidebarContrast"));
        let mut squares: Vec<AnyElement> = preset_options(dark)
            .into_iter()
            .filter(|(value, _)| value != "custom")
            .map(|(value, label)| {
                let colour = swatch_colour(&swatch_paint(dark, &value, step));
                let is_selected = value == selected;
                let preset = value.clone();
                swatch(
                    &p,
                    SharedString::from(format!("theme-colour-{mode}-{value}")),
                    label,
                    colour,
                    is_selected,
                    move |page, cx| page.select_preset(dark, preset.clone(), cx),
                    cx,
                )
            })
            .collect();
        let tint_key = custom_tint_key(dark);
        let tint = values.string(tint_key);
        let picker = trigger_tint_picker(self, &p, tint_key, &tint, window, cx);
        squares.push(custom_swatch(
            &p,
            SharedString::from(format!("theme-colour-{mode}-custom")),
            selected == "custom",
            picker,
            move |page, window, cx| page.pick_custom_colour(dark, window, cx),
            cx,
        ));
        let readout = if selected == "custom" {
            "Custom".to_string()
        } else {
            preset_label(dark, &selected)
        };
        let control = h_flex()
            .flex_wrap()
            .gap(px(SWATCH_GAP))
            .items_center()
            .children(squares)
            .into_any_element();
        let stacked = self.stacks(COLOUR_ROW_SIDE_BY_SIDE);
        let row = setting_row(
            &p,
            if dark {
                "themeColourDark"
            } else {
                "themeColourLight"
            },
            t.spec_plain(
                key,
                if dark {
                    "Dark mode colour"
                } else {
                    "Light mode colour"
                },
                if dark {
                    "The colour of the sidebar and window in the Dark setup. The + square picks any tint."
                } else {
                    "The colour of the sidebar and window in the Light setup. The + square picks any tint."
                },
            )
            .readout(readout)
            .icon(if dark { ICON_DARK } else { ICON_LIGHT })
            .stacked(stacked),
            Some(reset_key::<Self>(key)),
            control,
            cx,
        );
        self.measure_row(row, cx)
    }

    /// Whether a row needing `side_by_side` points for its label and control together stacks them.
    fn stacks(&self, side_by_side: f32) -> bool {
        self.row_width.get() < side_by_side
    }

    /// `row` with its width recorded in `row_width`, redrawing the page when it changes.
    fn measure_row(&self, row: AnyElement, cx: &mut Context<Self>) -> AnyElement {
        let width = self.row_width.clone();
        let page = cx.entity_id();
        div()
            .relative()
            .w_full()
            .child(row)
            .child(
                canvas(
                    move |bounds, _, cx| {
                        let next = f32::from(bounds.size.width);
                        if (width.replace(next) - next).abs() > 0.5 {
                            cx.notify(page);
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .into_any_element()
    }

    /// The rows under More colour options.
    fn more_colour_rows(
        &mut self,
        t: &ThemeCx,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let p = t.p;
        let values = t.values.clone();
        let mut rows: Vec<AnyElement> = Vec::new();
        if t.visible("themeSidebarContrast") || t.visible("themeWorkAreaContrast") {
            rows.push(toggle_field_with(
                &p,
                "themeSplitAreas",
                t.spec_plain(
                    "themeWorkAreaContrast",
                    "Set the sidebar and work area separately",
                    "Off: one Colourfulness for both.",
                ),
                self.split_areas,
                Some(reset_key::<Self>("themeWorkAreaContrast")),
                |page: &mut Self, checked, _window, cx| {
                    page.split_areas = checked;
                    if !checked {
                        let sidebar = page.store.read(cx).values().f64("themeSidebarContrast");
                        page.save_patch(
                            colourfulness_patch(colourfulness_display_step(sidebar)),
                            cx,
                        );
                    }
                    cx.notify();
                },
                cx,
            ));
        }
        for (key, label, visible) in [
            (
                "themeSidebarContrast",
                "Sidebar colourfulness",
                self.split_areas && t.visible("themeSidebarContrast"),
            ),
            (
                "themeWorkAreaContrast",
                "Work area colourfulness",
                self.split_areas && t.visible("themeWorkAreaContrast"),
            ),
        ] {
            if !visible {
                continue;
            }
            let step = colourfulness_display_step(values.f64(key));
            let saver: SliderSaver = Rc::new(
                move |store: &Entity<SettingsStore>, value, _commit, cx: &mut App| {
                    let position =
                        value.round().clamp(0.0, COLOURFULNESS_LAST_POSITION as f64) as usize;
                    store.update(cx, |store, cx| {
                        if store.values().f64(key) != colourfulness_points(position) {
                            store.apply_patch(
                                area_colourfulness_patch(key, position),
                                "settings:control",
                                cx,
                            );
                        }
                    });
                },
            );
            let slider = colourfulness_slider(self, &p, key, step, saver, window, cx);
            rows.push(setting_row(
                &p,
                format!("{key}-step"),
                RowSpec::new(label)
                    .keyed(&values, key)
                    .dependent()
                    .marker_after_label(),
                Some(reset_key::<Self>(key)),
                slider,
                cx,
            ));
        }
        rows
    }

    /// Window & Layout's Panes: the active pane outline and its colour (in More colour options
    /// until 2026-11-18).
    fn panes_section(
        &mut self,
        t: &ThemeCx,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let p = t.p;
        let values = t.values.clone();
        let mut rows: Vec<AnyElement> = Vec::new();
        if t.visible("showActivePaneOutline") {
            rows.push(toggle_field(
                self,
                &p,
                "showActivePaneOutline",
                t.spec_plain(
                    "showActivePaneOutline",
                    "Show active pane outline",
                    "Show an outline around the currently focused pane.",
                ),
                values.bool("showActivePaneOutline"),
                cx,
            ));
        }
        if values.bool("showActivePaneOutline") && t.visible("workspaceActivePaneBorderColor") {
            rows.push(super::super::fields::web_color_picker_field(
                self,
                &p,
                "workspaceActivePaneBorderColor",
                t.spec_plain(
                    "workspaceActivePaneBorderColor",
                    "Active pane outline colour",
                    "Color of the outline around the currently focused pane.",
                )
                .dependent(),
                Some(reset_key::<Self>("workspaceActivePaneBorderColor")),
                &values.string("workspaceActivePaneBorderColor"),
                window,
                cx,
            ));
        }
        settings_section(&p, "Panes", None, None, rows).map(IntoElement::into_any_element)
    }

    /// The Theme editor launcher row at the top of Themes: closes Settings and opens the compact
    /// floating theme editor over the app so the user can see changes live (Q4386).
    fn theme_editor_row(&self, p: &SettingsPalette, cx: &mut Context<Self>) -> AnyElement {
        let open_button = super::super::fields::settings_sized_button(
            p,
            "theme-open-floating-editor",
            "Open",
            None,
            None,
            super::super::fields::SizedButtonVariant::Primary,
            super::super::fields::SizedButtonSize::Sm,
            false,
            None,
            |page: &mut Self, _window, cx| {
                let store = page.store.clone();
                store.update(cx, |store, cx| store.open_theme_editor(cx));
            },
            cx,
        );
        setting_row(
            p,
            "themeFloatingEditor",
            RowSpec::new("Theme editor")
                .description("Change the look in a small window while you see the app.")
                .icon(ICON_COLOURFULNESS),
            None,
            open_button,
            cx,
        )
    }

    /// Themes, titled as the setup on show (Dark setup or Light setup, `setup_heading`): Theme
    /// editor launcher, the themes library (library.rs), the applied look's line, Your themes,
    /// Artwork and Describe a look (prompt_gallery.rs).
    fn themes_section(
        &mut self,
        t: &ThemeCx,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let mut rows: Vec<AnyElement> = Vec::new();
        if !t.searching {
            rows.push(self.theme_editor_row(&t.p, cx));
        }
        let p = t.p;
        if !t.searching {
            rows.extend(self.theme_library(&p, &t.values, window, cx));
            rows.extend(self.library_applied_row(&p, &t.values, cx));
        }
        // Your themes and Artwork (CDXC:Theming 2026-11-22 in artwork.rs and user_themes.rs).
        if !t.searching || t.visible("savedThemes") {
            let values = t.values.clone();
            rows.extend(self.user_themes_rows(&p, &values, window, cx));
        }
        if !t.searching
            || [
                "windowArt",
                "windowArtLight",
                "windowArtDim",
                "windowArtBlur",
                "windowArtMonochrome",
                "windowArtStyle",
                "windowArtImage",
                "windowArtImageLight",
                "windowGlassLiveStyleDark",
                "windowGlassLiveStyleLight",
                "windowGlassLiveSpeed",
                "windowGlassLiveBrightness",
                "windowGlassVideoOnlyOnPower",
                "windowGlassVideoDark",
                "windowGlassVideoLight",
                "windowGlassImagePlacement",
            ]
            .iter()
            .any(|key| t.visible(key))
        {
            rows.extend(self.artwork_rows(t, window, cx));
        }
        if !t.searching {
            rows.push(self.design_theme_with_ai_row(&p, cx));
            rows.push(self.describe_look_row(&p, cx));
        }
        let (title, description, button) = self.setup_heading(&p, cx);
        settings_section(&t.p, title, description, button, rows).map(IntoElement::into_any_element)
    }

    /// Above Themes: Ghostex uses Dark, Light or Auto on its own (`appearance_row`).
    fn appearance_section(&mut self, t: &ThemeCx, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !t.visible("sidebarTheme") {
            return None;
        }
        let row = self.appearance_row(t, cx);
        settings_section(&t.p, "", None, None, vec![row]).map(IntoElement::into_any_element)
    }

    /// The "+" square: the custom colour for that mode, and its Pick Color dialog opened at the
    /// square on the saved tint.
    ///
    /// CDXC:Theming 2026-10-23 DECISION:
    /// After a report that a custom light mode colour was not used, the user asked whether a custom colour should be drawn as strongly as the presets: "Yes, same strength as presets". A custom light colour is drawn at the tinted light presets' depth (one point deeper than the depth Colourfulness saves, `CUSTOM_LIGHT_THEME_DEPTH_SHIFT` in helpers/titlebar/chrome_tints.rs), so it shows as strongly as a preset of the same hue. Supersedes the 2026-06-15 rule that drew it at the saved depth; the custom colour is still a calibrated tint chosen in the in-app picker, not a freeform background.
    fn pick_custom_colour(&mut self, dark: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.select_preset(dark, "custom".to_string(), cx);
        let tint_key = custom_tint_key(dark);
        let tint = self.store.read(cx).values().string(tint_key);
        open_tint_picker(self, tint_key, &tint, window, cx);
    }

    /// Chat theme or Terminal theme: Follow app, Light, Dark or System.
    pub(super) fn appearance_override_row(
        &mut self,
        t: &ThemeCx,
        key: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !t.visible(key) {
            return None;
        }
        let (label, description, icon) = if key == "sessionChatTheme" {
            (
                "Chat theme",
                "Follow the app theme, or choose a separate appearance for chat.",
                ICON_CHAT,
            )
        } else {
            (
                "Terminal theme",
                "Follow the app theme, or choose a separate appearance for terminals.",
                ICON_TERMINAL,
            )
        };
        let options = settings_catalog().options(module::SETTINGS, "SESSION_CHAT_THEME_OPTIONS");
        let allowed: Vec<String> = options.iter().map(|option| option.value.clone()).collect();
        let p = t.p;
        Some(select_field(
            self,
            &p,
            key,
            t.spec(key, label, description).icon(icon),
            Some(reset_key::<Self>(key)),
            &options,
            &t.values.choice(key, &allowed),
            None,
            move |page: &mut Self, next, _window, cx| page.save(key, json!(next), cx),
            window,
            cx,
        ))
    }

    /// Terminal colours: Terminal theme, the two terminal palettes, then the terminal's background
    /// (terminal_background.rs).
    fn terminal_colours_section(
        &mut self,
        t: &ThemeCx,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let p = t.p;
        let values = t.values.clone();
        let visible_fn = t.visible.clone();
        let visible = |key: &str| visible_fn(key);
        let mut rows: Vec<AnyElement> = Vec::new();
        rows.extend(self.appearance_override_row(t, "terminalColorScheme", window, cx));
        let base = settings_catalog().options(module::SETTINGS, "GHOSTTY_THEME_SETTING_OPTIONS");
        // `getGhosttyThemeSettingOptions`: a configured theme outside the bundled list stays listed.
        let with_current = |current: &str| {
            let mut options = base.clone();
            if !current.is_empty() && !options.iter().any(|option| option.value == current) {
                options.insert(
                    0,
                    SettingOption {
                        label: current.to_string(),
                        value: current.to_string(),
                    },
                );
            }
            options
        };
        // Only the setup on show's palette (CDXC:Theming 2026-12-03 in setups.rs).
        let light = self.store.read(cx).setup_light();
        if !light && visible("terminalGhosttyTheme") {
            let current = values.string("terminalGhosttyTheme");
            let options = with_current(&current);
            let shown_value = if current.is_empty() {
                GHOSTTY_THEME_UNMANAGED_VALUE.to_string()
            } else {
                current
            };
            rows.push(searchable_select_field(
                self,
                &p,
                "terminalGhosttyTheme",
                t.spec(
                    "terminalGhosttyTheme",
                    "Terminal palette",
                    "Uses the dark theme set in Ghostex's terminal config, or Ghostex Kanagawa Dragon when none is set.",
                ),
                Some(reset_key::<Self>("terminalGhosttyTheme")),
                &options,
                &shown_value,
                palette_dark_dropdown,
                |page: &mut Self, next, _window, cx| {
                    let value = if next == GHOSTTY_THEME_UNMANAGED_VALUE {
                        String::new()
                    } else {
                        next
                    };
                    page.save("terminalGhosttyTheme", json!(value), cx);
                },
                window,
                cx,
            ));
        }
        if light && visible("terminalGhosttyLightTheme") {
            let current = values.string("terminalGhosttyLightTheme");
            let options: Vec<SettingOption> = with_current(&current)
                .into_iter()
                .filter(|option| option.value != GHOSTTY_THEME_UNMANAGED_VALUE)
                .collect();
            rows.push(searchable_select_field(
                self,
                &p,
                "terminalGhosttyLightTheme",
                t.spec(
                    "terminalGhosttyLightTheme",
                    "Terminal palette",
                    "Uses the light theme set in Ghostex's terminal config, or GitHub Light when none is set.",
                ),
                Some(reset_key::<Self>("terminalGhosttyLightTheme")),
                &options,
                &current,
                palette_light_dropdown,
                |page: &mut Self, next, _window, cx| {
                    page.save("terminalGhosttyLightTheme", json!(next), cx)
                },
                window,
                cx,
            ));
        }
        rows.extend(self.terminal_background_rows(t, window, cx));
        settings_section(&p, "Terminal colours", None, None, rows)
            .map(IntoElement::into_any_element)
    }
}

/// The catalog section an Interface page renders (CDXC:Settings 2026-11-18 in the settings
/// catalog's general/theme.rs).
fn page_section(page: SettingsTabId) -> &'static str {
    match page {
        SettingsTabId::TextFonts => "textFonts",
        SettingsTabId::SizeZoom => "sizeZoom",
        SettingsTabId::WindowLayout => "windowLayout",
        _ => "theming",
    }
}

impl Render for ThemeTab {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (t, matching) = {
            let store = self.store.read(cx);
            let hud = store.hud().cloned().unwrap_or_default();
            let native_picker =
                hud.get("appIconPickerUnavailable").and_then(Value::as_bool) != Some(true);
            // `rowVisible(settingsSearch[section], key)` for this page's catalog section, looked up
            // once per render.
            let section_id = page_section(self.page);
            let theming_keys: HashMap<String, bool> = settings_catalog()
                .general_section(section_id)
                .map(|section| {
                    section
                        .settings
                        .iter()
                        .map(|row| {
                            (
                                row.key.clone(),
                                store.theme_row_visible(section_id, &row.key),
                            )
                        })
                        .collect()
                })
                .unwrap_or_default();
            let searching = store.is_searching();
            // CDXC:Settings 2026-11-27: while browsing, the page body draws the rows that are not
            // Power User Flags and the fold's pass the flags (`flags_visible`); a page whose flags
            // are hidden leaves them out of both and of the search (store.rs `hidden_keys`).
            let hidden = store.hidden_power_user_flags();
            let visible: Rc<dyn Fn(&str) -> bool> = Rc::new(move |key: &str| {
                if hidden.contains(&key) {
                    return false;
                }
                if searching {
                    // A hit on a light-mode twin row ("Dimming in light mode") shows the row the
                    // page draws for it (CDXC:Theming 2026-12-03 in setups.rs).
                    let twin = ghostex_settings_catalog::setups::setup_key(key, true);
                    return theming_keys.get(key).copied().unwrap_or(false)
                        || (twin != key && theming_keys.get(twin).copied().unwrap_or(false));
                }
                !ghostex_settings_catalog::is_power_user_flag(key)
            });
            let matching: Vec<SettingsTabId> = if searching {
                rail_pages(store).into_iter().map(|page| page.tab).collect()
            } else {
                Vec::new()
            };
            (
                ThemeCx {
                    p: store.palette(),
                    values: store.values(),
                    searching,
                    visible,
                    glass_blocked: hud
                        .get("windowGlassBlockedBySystem")
                        .and_then(Value::as_bool)
                        == Some(true),
                    native_picker,
                    flags_pass: false,
                    shown_above_fold: Vec::new(),
                },
                matching,
            )
        };
        let p = t.p;
        let tab = self.page;
        let mut blocks: Vec<PageBlock> = Vec::new();
        match tab {
            SettingsTabId::TextFonts => {
                let (fonts, text) = self.font_sections(&t, window, cx);
                blocks.extend(fonts.map(|section| PageBlock::section("fonts", section)));
                blocks.extend(
                    self.terminal_text_section(&t, window, cx)
                        .map(|section| PageBlock::section("terminalText", section)),
                );
                blocks.extend(text.map(|section| PageBlock::section("text", section)));
            }
            SettingsTabId::SizeZoom => {
                blocks.extend(
                    self.interface_scale_section(&t, window, cx)
                        .map(|section| PageBlock::section("size", section)),
                );
                blocks.extend(
                    self.panel_sizes_section(&t, window, cx)
                        .map(|section| PageBlock::section("panelSizes", section)),
                );
            }
            SettingsTabId::WindowLayout => {
                blocks.extend(
                    self.window_frame_section(&t, cx)
                        .map(|section| PageBlock::section("windowFrame", section)),
                );
                blocks.extend(
                    self.panes_section(&t, window, cx)
                        .map(|section| PageBlock::section("panes", section)),
                );
                blocks.extend(
                    self.panels_section(&t, window, cx)
                        .map(|section| PageBlock::section("panels", section)),
                );
            }
            _ => {
                // Q4153's order: Ghostex uses (CDXC:Theming 2026-12-03), Themes (the setup on
                // show: the looks, Describe a look), Colours, Glass, Chat colours, Fine-tune
                // colours, Terminal colours.
                blocks.extend(
                    self.appearance_section(&t, cx)
                        .map(|section| PageBlock::section("appearance", section)),
                );
                blocks.extend(
                    self.themes_section(&t, window, cx)
                        .map(|section| PageBlock::section("themes", section)),
                );
                blocks.extend(
                    self.colours_section(&t, window, cx)
                        .map(|section| PageBlock::section("theming", section)),
                );
                blocks.extend(
                    self.transparency_section(&t, window, cx)
                        .map(|section| PageBlock::section("transparency", section)),
                );
                blocks.extend(
                    self.chat_colours_section(&t, window, cx)
                        .map(|section| PageBlock::section("chatColours", section)),
                );
                blocks.extend(
                    self.theme_colours_section(&t, window, cx)
                        .map(|section| PageBlock::section("themeColours", section)),
                );
                blocks.extend(
                    self.terminal_colours_section(&t, window, cx)
                        .map(|section| PageBlock::section("terminalColours", section)),
                );
            }
        }
        // The Power User Flags of this page, in the fold at its bottom (CDXC:Settings 2026-11-27 in
        // search.rs). Only the sections that hold a flag are drawn again.
        if !t.searching {
            let hidden = self.store.read(cx).hidden_power_user_flags();
            let flags = ThemeCx {
                visible: Rc::new(move |key: &str| {
                    !hidden.contains(&key) && ghostex_settings_catalog::is_power_user_flag(key)
                }),
                flags_pass: true,
                shown_above_fold: blocks
                    .iter()
                    .filter_map(|block| block.anchor.clone())
                    .collect(),
                ..t.clone()
            };
            let mut flag_blocks: Vec<PageBlock> = Vec::new();
            match tab {
                SettingsTabId::TextFonts => {
                    let (_, text) = self.font_sections(&flags, window, cx);
                    flag_blocks.extend(
                        self.terminal_text_section(&flags, window, cx)
                            .map(|section| PageBlock::section("terminalTextFlags", section)),
                    );
                    flag_blocks.extend(text.map(|section| PageBlock::section("text", section)));
                }
                SettingsTabId::SizeZoom => {
                    flag_blocks.extend(
                        self.panel_sizes_section(&flags, window, cx)
                            .map(|section| PageBlock::section("panelSizes", section)),
                    );
                }
                SettingsTabId::WindowLayout => {
                    flag_blocks.extend(
                        self.window_frame_section(&flags, cx)
                            .map(|section| PageBlock::section("windowFrameFlags", section)),
                    );
                    flag_blocks.extend(
                        self.panels_section(&flags, window, cx)
                            .map(|section| PageBlock::section("panelsFlags", section)),
                    );
                }
                _ => {
                    flag_blocks.extend(
                        self.menu_blur_section(&flags, window, cx)
                            .map(|section| PageBlock::section("menuBlur", section)),
                    );
                }
            }
            super::super::fields::push_power_user_flags(
                &self.store,
                &p,
                tab,
                &mut blocks,
                flag_blocks,
                cx,
            );
        }
        // The preview binary's `pick-color` state (and a host without a system colour panel) opens
        // the terminal background's Pick Color dialog, once its row has drawn (terminal_background.rs).
        if tab == SettingsTabId::Theme
            && self.store.read(cx).request().open_color_picker.as_deref()
                == Some("workspaceBackgroundColor")
        {
            self.store
                .update(cx, |store, _| store.request_mut().open_color_picker = None);
            super::super::fields::open_picker(
                self,
                "workspaceBackgroundColor",
                "#121212",
                window,
                cx,
            );
        }
        if blocks.is_empty() && t.searching {
            let store = self.store.clone();
            blocks.push(PageBlock::plain(render_no_matches(
                &p,
                tab,
                &matching,
                move |tab, _window, cx| store.update(cx, |store, cx| store.set_active_tab(tab, cx)),
            )));
        }
        settings_page(&self.store, tab, &p, blocks, cx)
    }
}
