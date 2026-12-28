//! The Themes view inside the Themes pop-up (theme_editor/): the same library, Artwork and folded
//! groups Settings > Themes draws, by the same code, narrow and in one scrolling column. A setting
//! added to one of those groups is in both places. What is only here: the accent dots, Terminal
//! colours as a group, a colour role as one short line whose Pick Color dialog holds its opacity,
//! Undo, and the way back to the theme's own values.
//!
//! CDXC:Theming 2026-12-28 DECISION:
//! User: "please add all the themeing settings to the themes pop up including dither ascii etc". The pop-up shows every look setting Settings > Themes has: the themes with Community and Your themes, the artwork with its Style, Black and white, Strength, Dimming and Blur, transparency, and all colours. It is drawn by this view instead of a second, shorter list of its own, which had fallen behind (it had no Style, Black and white, tints or community themes).
//!
//! CDXC:Theming 2026-12-28 WHY:
//! Undo compares the settings a look is made of before and after each change, instead of each control recording itself: a theme gxserver applies, a slider drag and a Go back are then all one step without any of them knowing about Undo.
use super::super::super::super::native_modal_kit::hsla;
use super::super::super::catalog::settings_catalog;
use super::super::super::fields::{
    FieldStates, SliderSaver, centered_tint_picker_overlay, settings_icon, tooltip_text,
};
use super::super::super::model::SettingsTabId;
use super::super::super::page::PageBlock;
use super::super::super::palette::SettingsPalette;
use super::super::super::store::{SettingsStore, SettingsValues};
use super::community::CommunityTheme;
use super::prompt_gallery::{applied_theme, gallery_themes};
use super::role_defaults::role_default;
use super::roles::{
    SliderReads, field_key, fold_rows, hex_of, role_opacity_slider, save_role_opacity, saved_role,
    with_role,
};
use super::user_themes::{BEFORE_TRYING_KEY, is_current, same_value, saved_themes, theme_keys};
use super::{ThemeCx, ThemeTab, custom_tint_key};
use ghostex_settings_catalog::setups;
use ghostex_settings_catalog::theme_roles::{RoleValue, THEME_ROLES_SETTING, format_role_value};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, ClickEvent, Context, Entity, InteractiveElement as _,
    IntoElement, ParentElement as _, ScrollHandle, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, div, px,
};
use gpui_component::{h_flex, v_flex};
use serde_json::{Map, Value};
use std::rc::Rc;
use std::time::Duration;
use web_time::Instant;

/// Changes this close together are one Undo step: a slider drag, or a theme's settings arriving.
const ONE_STEP: Duration = Duration::from_millis(900);
const MAX_STEPS: usize = 25;
/// A change of more settings than this is a whole theme, which joins the step it arrives in.
const WHOLE_THEME: usize = 5;

/// Look settings no theme names, so going back to a theme's own values puts them on their default.
const NOT_NAMED_BY_THEMES: &[&str] = &[
    "windowGlassBlurRadius",
    "windowGlassMenuBlurRadius",
    "windowGlassWindowsBlur",
    "windowGlassImagePlacement",
];

/// The settings of the Themes page that are not part of the look.
const NOT_A_LOOK_SETTING: &str = "popUpSeconds";

const ACCENT_DOTS: [&str; 8] = [
    "#86d3f8", "#7cb8f7", "#d8664f", "#7ecdc5", "#a7c080", "#d8a657", "#d69bb5", "#bd93f9",
];

/// A theme a card applies, by where it comes from.
#[derive(Clone, PartialEq, Eq)]
pub(super) enum ThemeSource {
    BuiltIn(String),
    Community(String),
    Saved(String),
}

/// What the pop-up keeps beside the page's own state.
pub(super) struct PopUp {
    scroll: ScrollHandle,
    undo: LookUndo,
    /// The theme last picked or found applied, per setup (dark, light): Reset goes back to it.
    base: [Option<ThemeSource>; 2],
}

/// The look's settings before each change, newest last.
struct LookUndo {
    keys: Vec<String>,
    seen: SettingsValues,
    steps: Vec<Map<String, Value>>,
    changed_at: Option<Instant>,
}

impl LookUndo {
    fn new(seen: SettingsValues) -> Self {
        // The rows name a setting kept once per setup by its dark key; its light-mode twin is as
        // much part of the look.
        let mut keys = theme_keys();
        for (dark, light) in setups::SETUP_SPLIT_KEYS {
            for key in [dark, light] {
                if !keys.iter().any(|known| known == key) {
                    keys.push(key.to_string());
                }
            }
        }
        keys.push(BEFORE_TRYING_KEY.to_string());
        Self {
            keys,
            seen,
            steps: Vec::new(),
            changed_at: None,
        }
    }

    /// The settings are `now`: keeps what the look's settings were, as a step of its own or with
    /// the one still going on.
    fn note(&mut self, now: SettingsValues) {
        if now.is(&self.seen) {
            return;
        }
        let before: Map<String, Value> = self
            .keys
            .iter()
            .filter_map(|key| {
                let old = self.seen.value(key);
                (!same_value(&old, &now.value(key))).then(|| (key.clone(), old))
            })
            .collect();
        if before.len() == 1 && before.contains_key(BEFORE_TRYING_KEY) {
            // The look was kept because a theme is about to be applied: the theme's own settings
            // follow and take this along in their step. Keep <name> alone changes nothing to undo.
            if now.value(BEFORE_TRYING_KEY).is_null() {
                self.seen = now;
            }
            return;
        }
        self.seen = now;
        if before.is_empty() {
            return;
        }
        let recent = self
            .changed_at
            .replace(Instant::now())
            .is_some_and(|at| at.elapsed() < ONE_STEP);
        match self.steps.last_mut() {
            Some(step)
                if recent
                    && (before.len() > WHOLE_THEME
                        || before.keys().all(|key| step.contains_key(key))) =>
            {
                for (key, value) in before {
                    step.entry(key).or_insert(value);
                }
            }
            _ => {
                if self.steps.len() == MAX_STEPS {
                    self.steps.remove(0);
                }
                self.steps.push(before);
            }
        }
    }

    /// The newest step that still changes something.
    fn take(&mut self) -> Option<Map<String, Value>> {
        self.changed_at = None;
        while let Some(step) = self.steps.pop() {
            if step
                .iter()
                .any(|(key, value)| !same_value(value, &self.seen.value(key)))
            {
                return Some(step);
            }
        }
        None
    }
}

/// The Themes view for the pop-up.
pub(crate) fn theme_pop_up_view(
    store: &Entity<SettingsStore>,
    window: &mut Window,
    cx: &mut App,
) -> Entity<ThemeTab> {
    let raw = store.read(cx).raw_values();
    cx.new(|cx| {
        let mut page = ThemeTab::new(store.clone(), SettingsTabId::Theme, window, cx);
        page.pop_up = Some(PopUp {
            scroll: ScrollHandle::new(),
            undo: LookUndo::new(raw),
            base: [None, None],
        });
        page
    })
}

impl ThemeTab {
    /// The settings changed (the store's observer): the pop-up's Undo takes note.
    pub(super) fn note_look_change(&mut self, cx: &mut Context<Self>) {
        let raw = self.store.read(cx).raw_values();
        if let Some(pop_up) = self.pop_up.as_mut() {
            pop_up.undo.note(raw);
        }
    }

    pub(crate) fn can_undo_look(&self) -> bool {
        self.pop_up
            .as_ref()
            .is_some_and(|pop_up| !pop_up.undo.steps.is_empty())
    }

    /// Puts back what the last change replaced.
    pub(crate) fn undo_look(&mut self, cx: &mut Context<Self>) {
        let Some(step) = self.pop_up.as_mut().and_then(|pop_up| pop_up.undo.take()) else {
            cx.notify();
            return;
        };
        self.save_look(step, cx);
        let raw = self.store.read(cx).raw_values();
        if let Some(pop_up) = self.pop_up.as_mut() {
            pop_up.undo.seen = raw;
            // The theme on screen may be another one now: found again for Reset.
            pop_up.base = [None, None];
        }
        cx.notify();
    }

    /// A card applied `source` to the setup on show: Reset goes back to it from now on.
    pub(super) fn picked_theme(&mut self, source: ThemeSource, cx: &mut Context<Self>) {
        let light = self.store.read(cx).setup_light();
        if let Some(pop_up) = self.pop_up.as_mut() {
            pop_up.base[usize::from(light)] = Some(source);
        }
    }

    /// The theme the setup on show is made from, and its name: the one picked here, else the one
    /// the look matches, else the last one it matched, else Default.
    pub(crate) fn base_theme_name(&mut self, cx: &mut Context<Self>) -> String {
        self.base_theme(cx).1
    }

    fn base_theme(&mut self, cx: &mut Context<Self>) -> (ThemeSource, String) {
        let (raw, values, light) = {
            let store = self.store.read(cx);
            (store.raw_values(), store.values(), store.setup_light())
        };
        let slot = usize::from(light);
        let saved = saved_themes(&raw);
        let gallery = gallery_themes();
        let name_of = |source: &ThemeSource, community: &[CommunityTheme]| match source {
            ThemeSource::BuiltIn(id) => gallery
                .iter()
                .find(|theme| theme.id == *id)
                .map(|theme| theme.name.clone()),
            ThemeSource::Community(id) => community
                .iter()
                .find(|theme| theme.id == *id)
                .map(|theme| theme.name.clone()),
            ThemeSource::Saved(id) => saved
                .iter()
                .find(|theme| theme.id == *id)
                .map(|theme| theme.name.clone()),
        };
        let known = self
            .pop_up
            .as_ref()
            .and_then(|pop_up| pop_up.base[slot].clone());
        let picked = known
            .clone()
            .filter(|source| !matches!(source, ThemeSource::BuiltIn(_)));
        let found = picked
            .or_else(|| {
                saved
                    .iter()
                    .find(|theme| is_current(theme, &raw))
                    .map(|theme| ThemeSource::Saved(theme.id.clone()))
            })
            .or_else(|| {
                self.community
                    .applied_theme()
                    .filter(|_| known.is_none())
                    .map(|theme| ThemeSource::Community(theme.id.clone()))
            })
            .or_else(|| known.clone())
            .or_else(|| {
                applied_theme(&gallery, &values)
                    .filter(|(theme, _, _)| theme.dark != light)
                    .map(|(theme, _, _)| ThemeSource::BuiltIn(theme.id.clone()))
            });
        let named = found.and_then(|source| {
            let name = name_of(&source, self.community.themes())?;
            Some((source, name))
        });
        if let Some((source, name)) = named {
            // A built-in theme is only a guess until the community list is here.
            let settled = !matches!(source, ThemeSource::BuiltIn(_)) || self.community.is_read();
            if settled && let Some(pop_up) = self.pop_up.as_mut() {
                pop_up.base[slot] = Some(source.clone());
            }
            return (source, name);
        }
        let default = ThemeSource::BuiltIn(ghostex_settings_catalog::DEFAULT_LOOK_ID.to_string());
        let name = name_of(&default, &[]).unwrap_or_else(|| "Default".to_string());
        (default, name)
    }

    /// The footer's Reset: the setup on show back to its theme's own values.
    pub(crate) fn reset_to_base_theme(&mut self, cx: &mut Context<Self>) {
        let (source, _) = self.base_theme(cx);
        let store = self.store.clone();
        store.update(cx, |store, cx| {
            for key in NOT_NAMED_BY_THEMES {
                if store.is_modified(key) {
                    store.reset_setting(key, cx);
                }
            }
        });
        let light = self.store.read(cx).setup_light();
        match source {
            // Default as a theme is the Dark setup's; the light one is what a new install has.
            ThemeSource::BuiltIn(id)
                if light && id == ghostex_settings_catalog::DEFAULT_LOOK_ID =>
            {
                let patch = self.light_default_patch(cx);
                self.save_look(patch, cx);
            }
            ThemeSource::BuiltIn(id) => self.apply_gallery_theme(&id, cx),
            ThemeSource::Community(id) => self.apply_community_theme(&id, cx),
            ThemeSource::Saved(id) => {
                if let Some(patch) = self.saved_theme_patch(&id, cx) {
                    self.save_look(patch, cx);
                }
            }
        }
    }

    /// The Light setup as a new install has it. The Dark setup and the shared settings stay.
    fn light_default_patch(&self, cx: &Context<Self>) -> Map<String, Value> {
        let raw = self.store.read(cx).raw_values();
        let catalog = settings_catalog();
        let mut patch: Map<String, Value> = setups::SETUP_SPLIT_KEYS
            .iter()
            .chain(setups::SETUP_PAIRED_KEYS)
            .map(|(_, light)| *light)
            // The picture and video a user chose stay chosen, as when any theme is applied.
            .filter(|key| {
                !matches!(
                    *key,
                    "windowGlassImageLight" | "windowGlassVideoLight" | "windowArtImageLight"
                )
            })
            .filter_map(|key| Some((key.to_string(), catalog.reset_value(key)?)))
            .collect();
        let on = setups::window_glass_on(
            catalog
                .reset_value("windowGlass")
                .as_ref()
                .and_then(Value::as_str),
            true,
        );
        patch.insert(
            "windowGlass".to_string(),
            setups::window_glass_with(raw.map(), true, on).into(),
        );
        let mut roles = match raw.value(THEME_ROLES_SETTING) {
            Value::Object(roles) => roles,
            _ => Map::new(),
        };
        if let Some(light) = catalog
            .reset_value(THEME_ROLES_SETTING)
            .and_then(|roles| roles.get("light").cloned())
        {
            roles.insert("light".to_string(), light);
        }
        patch.insert(THEME_ROLES_SETTING.to_string(), Value::Object(roles));
        patch
    }

    /// The pop-up's body: the groups in one scrolling column, and the open Pick Color dialog over
    /// them.
    pub(super) fn render_pop_up(
        &mut self,
        t: ThemeCx,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = ThemeCx {
            p: t.p.for_pop_up(),
            searching: false,
            // Power User Flags have no fold here: their rows stand in the groups they belong to.
            visible: Rc::new(|key: &str| key != NOT_A_LOOK_SETTING),
            ..t
        };
        let p = t.p;
        let mut blocks: Vec<PageBlock> = Vec::new();
        let plain = |section: AnyElement| PageBlock::plain(section);
        blocks.extend(self.appearance_section(&t, cx).map(plain));
        blocks.extend(self.themes_section(&t, window, cx).map(plain));
        blocks.extend(self.artwork_section(&t, window, cx).map(plain));
        blocks.extend(self.customize_blocks(&t, window, cx));
        let overlay = self.pop_up_picker(&t, window, cx);
        let scroll = self
            .pop_up
            .as_ref()
            .map(|pop_up| pop_up.scroll.clone())
            .unwrap_or_default();
        div()
            .relative()
            .size_full()
            .child(
                div()
                    .id("theme-pop-up-scroll")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&scroll)
                    .child(
                        v_flex()
                            .w_full()
                            .px(px(12.0))
                            .pt(px(12.0))
                            .pb(px(16.0))
                            .children(blocks.into_iter().enumerate().map(|(index, block)| {
                                // The groups of Customize this look are one card: a negative
                                // margin there means "joined to the block above".
                                let gap = match block.margin_top {
                                    _ if index == 0 => 0.0,
                                    margin if margin <= -24.0 => 0.0,
                                    margin if margin < 0.0 => 10.0,
                                    _ => 18.0,
                                };
                                div()
                                    .w_full()
                                    .flex_shrink_0()
                                    .mt(px(gap))
                                    .text_color(hsla(p.foreground))
                                    .child(block.element)
                            })),
                    ),
            )
            .children(overlay)
            .into_any_element()
    }

    /// Accent, in the Colours group: eight dots, and + for any colour. A dot sets the accent and
    /// the keyboard focus ring together.
    pub(super) fn accent_row(&mut self, t: &ThemeCx, cx: &mut Context<Self>) -> AnyElement {
        let p = t.p;
        let light = self.store.read(cx).setup_light();
        let saved = t.values.value(THEME_ROLES_SETTING);
        let default = role_default(&saved, "accent", light);
        let current = saved_role(&saved, light, "accent")
            .or(default)
            .map(|value| hex_of(value, light, self.base_rgb(&t.values, light)))
            .unwrap_or_else(|| ACCENT_DOTS[0].to_string());
        let mut dots: Vec<AnyElement> = ACCENT_DOTS
            .iter()
            .map(|&hex| {
                let selected = current.eq_ignore_ascii_case(hex);
                accent_dot(&p, format!("theme-accent-{hex}"), selected)
                    .bg(super::super::super::fields::hex_rgba(hex))
                    .on_click(cx.listener(move |page, _: &ClickEvent, _window, cx| {
                        page.set_accent(hex, light, cx);
                    }))
                    .into_any_element()
            })
            .collect();
        dots.push(
            accent_dot(&p, "theme-accent-custom".to_string(), false)
                .border_dashed()
                .tooltip(tooltip_text("Pick any colour"))
                .on_click(cx.listener(move |page, _: &ClickEvent, window, cx| {
                    page.open_role_picker("accent", light, &current, default, window, cx);
                }))
                .child(settings_icon("modals/settings/plus.svg", 10.0, p.muted))
                .into_any_element(),
        );
        super::super::super::fields::setting_row(
            &p,
            "theme-accent",
            super::super::super::fields::RowSpec::new("Accent"),
            None,
            h_flex()
                .flex_wrap()
                .gap(px(7.0))
                .items_center()
                .children(dots)
                .into_any_element(),
            cx,
        )
    }

    fn set_accent(&mut self, hex: &str, light: bool, cx: &mut Context<Self>) {
        let current = self.store.read(cx).values().value(THEME_ROLES_SETTING);
        let next = with_role(&current, light, "accent", Some(hex.to_string()));
        let next = with_role(&next, light, "focusRing", Some(hex.to_string()));
        self.save(THEME_ROLES_SETTING, next, cx);
    }

    fn base_rgb(&self, values: &SettingsValues, light: bool) -> u32 {
        ghostex_settings_catalog::theme_colours::work_area_background_for_variant(
            values.map(),
            light,
        )
    }

    /// A colour role's control: its value and a swatch that opens the Pick Color dialog.
    pub(super) fn role_swatch_line(
        &mut self,
        t: &ThemeCx,
        role: &'static str,
        light: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = t.p;
        let saved = t.values.value(THEME_ROLES_SETTING);
        let base_rgb = self.base_rgb(&t.values, light);
        let value = saved_role(&saved, light, role);
        let default = role_default(&saved, role, light);
        let shown = value.or(default);
        let hex = shown.map_or_else(
            || "#808080".to_string(),
            |shown| hex_of(shown, light, base_rgb),
        );
        let fill = shown.map(|shown| {
            let [r, g, b, a] = shown.rgba_on_base(light, base_rgb);
            gpui::Hsla::from(gpui::Rgba { r, g, b, a })
        });
        h_flex()
            .gap(px(8.0))
            .items_center()
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(hsla(p.muted))
                    .whitespace_nowrap()
                    .child(shown.map(format_role_value).unwrap_or_default()),
            )
            .child(
                div()
                    .id(SharedString::from(format!("theme-pop-up-role-{role}")))
                    .flex_shrink_0()
                    .size(px(22.0))
                    .rounded(px(6.0))
                    .cursor_pointer()
                    .border_1()
                    .border_color(hsla(p.hairline))
                    .when(value.is_none(), |swatch| {
                        swatch
                            .border_dashed()
                            .border_color(hsla(p.foreground_alpha(0.4)))
                    })
                    .bg(hsla(p.surface))
                    .when_some(fill, |swatch, fill| {
                        swatch.child(div().size_full().rounded(px(5.0)).bg(fill))
                    })
                    .on_click(cx.listener(move |page, _: &ClickEvent, window, cx| {
                        page.open_role_picker(role, light, &hex, default, window, cx);
                    })),
            )
            .into_any_element()
    }

    /// The open Pick Color dialog (the custom colour's or a role's), centred over the pop-up
    /// instead of beside its square, where a narrow window would cut it off.
    fn pop_up_picker(
        &mut self,
        t: &ThemeCx,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let p = t.p;
        let light = self.store.read(cx).setup_light();
        let width = f32::from(window.viewport_size().width);
        let open = |fields: &FieldStates, key: &'static str| {
            fields
                .colors
                .get(key)
                .is_some_and(|state| state.picker.open)
        };
        let tint_key = custom_tint_key(!light);
        if open(&self.fields, tint_key) {
            let tint = t.values.string(tint_key);
            return centered_tint_picker_overlay(
                self, &p, tint_key, &tint, width, None, window, cx,
            );
        }
        let (role, _, _, reads) =
            fold_rows().find(|(role, ..)| open(&self.fields, field_key("colour", role, light)))?;
        let saved = t.values.value(THEME_ROLES_SETTING);
        let default = role_default(&saved, role, light);
        let shown = saved_role(&saved, light, role).or(default);
        let hex = shown.map_or_else(
            || "#808080".to_string(),
            |shown| hex_of(shown, light, self.base_rgb(&t.values, light)),
        );
        let opacity = shown.map(|shown| {
            self.role_opacity_line(&p, role, light, reads, shown, default, window, cx)
        });
        centered_tint_picker_overlay(
            self,
            &p,
            field_key("colour", role, light),
            &hex,
            width,
            opacity,
            window,
            cx,
        )
    }

    /// The opacity line of role `role`'s Pick Color dialog: the slider and readout of Settings'
    /// role rows, saving the same value (`#e6707a99`, or `8%` for an opacity).
    #[allow(clippy::too_many_arguments)]
    fn role_opacity_line(
        &mut self,
        p: &SettingsPalette,
        role: &'static str,
        light: bool,
        reads: SliderReads,
        shown: RoleValue,
        default: Option<RoleValue>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let saver: SliderSaver = Rc::new(move |store, percent, commit, cx| {
            store.update(cx, |store, cx| {
                save_role_opacity(store, light, role, reads, default, percent, commit, cx)
            });
        });
        let slider = role_opacity_slider(
            self,
            p,
            field_key("alpha", role, light),
            shown,
            reads,
            true,
            saver,
            window,
            cx,
        );
        h_flex()
            .w_full()
            .gap(px(8.0))
            .items_center()
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(12.0))
                    .text_color(hsla(p.muted))
                    .child(ghostex_i18n::tr(match reads {
                        SliderReads::SeeThrough => "See-through",
                        SliderReads::Opacity => "Opacity",
                    })),
            )
            .child(slider)
            .into_any_element()
    }

    /// The preview binary: opens every group and scrolls the column `y` points down.
    #[allow(dead_code)]
    pub(crate) fn show_for_demo(&mut self, open_groups: bool, y: f32, cx: &mut Context<Self>) {
        if open_groups {
            self.folds = [true; super::customize::FOLD_COUNT];
        }
        if let Some(pop_up) = &self.pop_up {
            pop_up.scroll.set_offset(gpui::point(px(0.0), px(-y)));
        }
        cx.notify();
    }

    /// The preview binary: the Pick Color dialog of `role`, or of the custom colour without one.
    #[allow(dead_code)]
    pub(crate) fn open_picker_for_demo(
        &mut self,
        role: Option<&'static str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (values, light) = {
            let store = self.store.read(cx);
            (store.values(), store.setup_light())
        };
        let Some(role) = role else {
            self.pick_custom_colour(!light, window, cx);
            return;
        };
        let saved = values.value(THEME_ROLES_SETTING);
        let default = role_default(&saved, role, light);
        let hex = saved_role(&saved, light, role).or(default).map_or_else(
            || "#808080".to_string(),
            |value| hex_of(value, light, self.base_rgb(&values, light)),
        );
        self.open_role_picker(role, light, &hex, default, window, cx);
    }
}

/// One accent dot, ringed while it is the accent.
fn accent_dot(p: &SettingsPalette, id: String, selected: bool) -> gpui::Stateful<gpui::Div> {
    div()
        .id(SharedString::from(id))
        .size(px(19.0))
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .border_color(hsla(if selected {
            p.foreground
        } else {
            p.foreground_alpha(0.25)
        }))
        .map(|dot| {
            if selected {
                dot.border_2()
            } else {
                dot.border_1()
            }
        })
}
