//! Which theme each setup is made from, for the pop-up's Reset to <theme>, and Reset itself.
//!
//! A look doesn't say which theme it came from, so the pop-up works it out: the theme whose values
//! the look has, else the one it still shares most of its colours with. Once known it is kept while
//! single settings change, moves on when another theme arrives, and comes back with Undo and Go
//! back. While it isn't known, Reset is off.
use super::super::super::catalog::settings_catalog;
use super::super::super::store::SettingsValues;
use super::ThemeTab;
use super::artwork::art_key;
use super::look_undo::{LookChange, ONE_STEP};
use super::mini_window::gallery_theme_values;
use super::prompt_gallery::{applied_theme, gallery_themes, same_role};
use super::user_themes::{is_current, same_value, saved_themes, theme_keys};
use ghostex_settings_catalog::DEFAULT_LOOK_ID;
use ghostex_settings_catalog::setups;
use ghostex_settings_catalog::theme_roles::THEME_ROLES_SETTING;
use gpui::Context;
use serde_json::{Map, Value};

/// A theme a card applies, by where it comes from.
#[derive(Clone, PartialEq, Eq)]
pub(super) enum ThemeSource {
    BuiltIn(String),
    Community(String),
    Saved(String),
}

/// The theme the Dark setup and the Light setup are made from, where it is known.
pub(super) type SetupThemes = [Option<ThemeSource>; 2];

/// A theme asked for by a card or Reset, until its settings are here.
struct Asked {
    slot: usize,
    theme: ThemeSource,
    /// What Reset saves once the theme is applied.
    then: Map<String, Value>,
    arrived: bool,
}

#[derive(Default)]
pub(super) struct BaseThemes {
    known: SetupThemes,
    asked: Option<Asked>,
    /// Counts the themes asked for, so a late timer doesn't settle the next one.
    asks: u64,
    /// `known` from before trying themes, for Go back.
    before_trying: Option<SetupThemes>,
    /// The look no theme was found for, so it isn't looked for on every frame.
    not_found_for: Option<(SettingsValues, bool)>,
}

impl BaseThemes {
    pub(super) fn known(&self) -> &SetupThemes {
        &self.known
    }

    pub(super) fn look_changed(&mut self, change: LookChange) {
        match change {
            LookChange::Nothing | LookChange::Tweaked => {}
            LookChange::TrialStarted => {
                self.before_trying = Some(self.known.clone());
            }
            LookChange::TrialKept => self.before_trying = None,
            LookChange::WentBack => self.known = self.before_trying.take().unwrap_or_default(),
            LookChange::WholeTheme(keys) => match &mut self.asked {
                Some(asked) => {
                    asked.arrived = true;
                    self.known[asked.slot] = Some(asked.theme.clone());
                }
                // From elsewhere (an agent, the phone, another window): found again by its values.
                None => {
                    for light in [false, true] {
                        if keys
                            .iter()
                            .any(|key| setups::setup_of_key(key) == Some(light))
                        {
                            self.known[usize::from(light)] = None;
                        }
                    }
                }
            },
        }
    }

    /// Undo put back a step's settings: the themes of that time with them.
    pub(super) fn undone(&mut self, themes: SetupThemes) {
        self.known = themes;
        self.asked = None;
    }
}

/// Settings of the pop-up that Reset leaves alone: a choice about the computer, the pictures the
/// user picked, a custom colour the theme doesn't show, and what is put back in its own way.
const RESET_LEAVES: &[&str] = &[
    "sidebarTheme",
    "windowGlass",
    THEME_ROLES_SETTING,
    "windowGlassSameForLightAndDark",
    "windowGlassVideoOnlyOnPower",
    "windowArtImage",
    "windowArtImageLight",
    "customSidebarTitlebarBackgroundTintColor",
    "customSidebarTitlebarLightBackgroundTintColor",
    "customSidebarTitlebarBackgroundDarknessPercent",
    "customSidebarTitlebarLightBackgroundLightnessPercent",
];

/// Beside its colours, what a theme is recognised by.
const RECOGNISED_BY: &[&str] = &[
    "darkThemePreset",
    "lightThemePreset",
    "customSidebarTitlebarBackgroundTintColor",
    "customSidebarTitlebarLightBackgroundTintColor",
    "windowArt",
    "windowArtLight",
    "terminalGhosttyTheme",
    "terminalGhosttyLightTheme",
];

fn side(light: bool) -> &'static str {
    if light { "light" } else { "dark" }
}

/// How many of the colours and other marks a theme really sets in the `light` or dark setup the look has,
/// and how many there are.
fn likeness(wanted: &Map<String, Value>, look: &SettingsValues, light: bool) -> (usize, usize) {
    let (mut same, mut all) = (0, 0);
    let mut count = |matches: bool| {
        all += 1;
        same += usize::from(matches);
    };
    for key in RECOGNISED_BY {
        if setups::setup_of_key(key) != Some(light) {
            continue;
        }
        if let Some(value) = wanted.get(*key).and_then(Value::as_str) {
            count(look.string(key).eq_ignore_ascii_case(value));
        }
    }
    let roles = look.value(THEME_ROLES_SETTING);
    if let Some(wanted) = wanted
        .get(THEME_ROLES_SETTING)
        .and_then(|roles| roles.get(side(light)))
        .and_then(Value::as_object)
    {
        // A colour a theme leaves at its default says nothing: an untouched look has those too.
        for (role, value) in wanted.iter().filter(|(_, value)| *value != "default") {
            let saved = roles
                .get(side(light))
                .and_then(|roles| roles.get(role))
                .and_then(Value::as_str);
            count(same_role(saved, value.as_str().unwrap_or_default()));
        }
    }
    (same, all)
}

/// `themeRoles` of `look` with the `light` or dark colours replaced by `colours`.
fn roles_with_side(look: &SettingsValues, light: bool, colours: Option<Value>) -> Value {
    let mut roles = match look.value(THEME_ROLES_SETTING) {
        Value::Object(roles) => roles,
        _ => Map::new(),
    };
    match colours {
        Some(colours) => roles.insert(side(light).to_string(), colours),
        None => roles.remove(side(light)),
    };
    Value::Object(roles)
}

/// What a whole look's `settings` (both setups) set in the `light` or dark one. The other setup and
/// what Ghostex uses (Dark, Light or Auto) stay.
fn for_setup(
    settings: &Map<String, Value>,
    look: &SettingsValues,
    light: bool,
) -> Map<String, Value> {
    settings
        .iter()
        .filter(|(key, _)| *key != "sidebarTheme" && setups::setup_of_key(key) != Some(!light))
        .map(|(key, value)| {
            let value = match key.as_str() {
                "windowGlass" => {
                    let on = setups::window_glass_on(value.as_str(), light);
                    setups::window_glass_with(look.map(), light, on).into()
                }
                THEME_ROLES_SETTING => {
                    roles_with_side(look, light, value.get(side(light)).cloned())
                }
                _ => value.clone(),
            };
            (key.clone(), value)
        })
        .collect()
}

/// The Light setup as a new install has it: Default there, whose own changes are the Dark setup's.
fn light_default(look: &SettingsValues) -> Map<String, Value> {
    let catalog = settings_catalog();
    let shipped: Map<String, Value> = setups::SETUP_SPLIT_KEYS
        .iter()
        .chain(setups::SETUP_PAIRED_KEYS)
        .map(|(_, light)| *light)
        .chain(["windowGlass", THEME_ROLES_SETTING])
        // The picture and video a user chose stay chosen, as when any theme is applied.
        .filter(|key| {
            !matches!(
                *key,
                "windowGlassImageLight" | "windowGlassVideoLight" | "windowArtImageLight"
            )
        })
        .filter_map(|key| Some((key.to_string(), catalog.reset_value(key)?)))
        .collect();
    for_setup(&shipped, look, true)
}

impl ThemeTab {
    /// A card asked for `theme` in the setup on show. It counts once it is applied.
    pub(super) fn theme_asked(&mut self, theme: ThemeSource, cx: &mut Context<Self>) {
        self.ask(theme, Map::new(), cx);
    }

    fn ask(&mut self, theme: ThemeSource, then: Map<String, Value>, cx: &mut Context<Self>) {
        let slot = usize::from(self.store.read(cx).setup_light());
        if let Some(pop_up) = self.pop_up.as_mut() {
            pop_up.base.asks += 1;
            pop_up.base.asked = Some(Asked {
                slot,
                theme,
                then,
                arrived: false,
            });
        }
    }

    /// The theme asked for was applied, or could not be.
    pub(super) fn theme_answered(&mut self, applied: bool, cx: &mut Context<Self>) {
        let Some(base) = self.pop_up.as_mut().map(|pop_up| &mut pop_up.base) else {
            return;
        };
        let Some(asked) = base.asked.as_mut() else {
            return;
        };
        let then = std::mem::take(&mut asked.then);
        if !applied {
            base.asked = None;
        } else if !then.is_empty() {
            self.save_look(then, cx);
        }
        // Its settings may still be on their way, and may be the ones already here.
        let ask = self.pop_up.as_ref().map(|pop_up| pop_up.base.asks);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(ONE_STEP).await;
            let _ = this.update(cx, |page, cx| {
                let Some(pop_up) = page.pop_up.as_mut() else {
                    return;
                };
                if Some(pop_up.base.asks) != ask {
                    return;
                }
                if let Some(asked) = pop_up.base.asked.take()
                    && !asked.arrived
                {
                    pop_up.base.known[asked.slot] = Some(asked.theme);
                }
                pop_up.undo.end_one_step();
                cx.notify();
            });
        })
        .detach();
    }

    fn theme_name(&self, theme: &ThemeSource, look: &SettingsValues) -> Option<String> {
        match theme {
            ThemeSource::BuiltIn(id) => gallery_themes()
                .into_iter()
                .find(|theme| theme.id == *id)
                .map(|theme| theme.name),
            ThemeSource::Community(id) => self
                .community
                .themes()
                .iter()
                .find(|theme| theme.id == *id)
                .map(|theme| theme.name.clone()),
            ThemeSource::Saved(id) => saved_themes(look)
                .into_iter()
                .find(|theme| theme.id == *id)
                .map(|theme| theme.name),
        }
    }

    /// The theme the setup on show is made from, and its name, once it is known.
    pub(crate) fn base_theme_name(&mut self, cx: &mut Context<Self>) -> Option<String> {
        self.base_theme(cx).map(|(_, name)| name)
    }

    fn base_theme(&mut self, cx: &mut Context<Self>) -> Option<(ThemeSource, String)> {
        let (look, values, light) = {
            let store = self.store.read(cx);
            (store.raw_values(), store.values(), store.setup_light())
        };
        let slot = usize::from(light);
        let read = self.community.is_read();
        let base = &self.pop_up.as_ref()?.base;
        if let Some(known) = base.known[slot].clone() {
            if let Some(name) = self.theme_name(&known, &look) {
                return Some((known, name));
            }
            // A community theme whose list isn't here has no name for now; any other is gone.
            if matches!(known, ThemeSource::Community(_)) && !self.community.is_ready() {
                return None;
            }
        }
        if base
            .not_found_for
            .as_ref()
            .is_some_and(|(asked, was_read)| asked.is(&look) && *was_read == read)
        {
            return None;
        }
        let found = self.find_base_theme(&look, &values, light);
        let named = found.and_then(|theme| {
            let name = self.theme_name(&theme, &look)?;
            Some((theme, name))
        });
        let base = &mut self.pop_up.as_mut()?.base;
        base.known[slot] = named.as_ref().map(|(theme, _)| theme.clone());
        base.not_found_for = named.is_none().then_some((look, read));
        named
    }

    fn find_base_theme(
        &self,
        look: &SettingsValues,
        values: &SettingsValues,
        light: bool,
    ) -> Option<ThemeSource> {
        if let Some(saved) = saved_themes(look)
            .into_iter()
            .find(|theme| is_current(theme, look))
        {
            return Some(ThemeSource::Saved(saved.id));
        }
        // A community look can also match a built-in theme: not before the list is here.
        if !self.community.is_read() {
            return None;
        }
        if let Some(theme) = self.community.applied_theme()
            && theme.dark != light
        {
            return Some(ThemeSource::Community(theme.id.clone()));
        }
        let gallery = gallery_themes();
        if let Some((theme, _, _)) = applied_theme(&gallery, values)
            && theme.dark != light
        {
            return Some(ThemeSource::BuiltIn(theme.id.clone()));
        }
        // Changed since it was applied: the theme it still has most of its marks from.
        let built_in = gallery
            .iter()
            .filter(|theme| theme.dark != light)
            .map(|theme| {
                let values = gallery_theme_values(theme);
                (
                    ThemeSource::BuiltIn(theme.id.clone()),
                    likeness(values.map(), look, light),
                )
            });
        let community = self
            .community
            .themes()
            .iter()
            .filter(|theme| theme.dark != light)
            .map(|theme| {
                (
                    ThemeSource::Community(theme.id.clone()),
                    likeness(theme.values.map(), look, light),
                )
            });
        let default = light.then(|| {
            (
                ThemeSource::BuiltIn(DEFAULT_LOOK_ID.to_string()),
                likeness(&light_default(look), look, light),
            )
        });
        let mut best: Option<(ThemeSource, (usize, usize))> = None;
        for (theme, (same, all)) in default.into_iter().chain(built_in).chain(community) {
            let better = best
                .as_ref()
                .is_none_or(|(_, (top, of))| (same * of, same) > (top * all, *top));
            if same * 2 > all && better {
                best = Some((theme, (same, all)));
            }
        }
        best.map(|(theme, _)| theme)
    }

    /// The footer's Reset: what the pop-up shows back to the theme's own values, and to the default
    /// where the theme names none. The other setup's own settings stay; a setting both setups share
    /// is one value, so it changes for both.
    pub(crate) fn reset_to_base_theme(&mut self, cx: &mut Context<Self>) {
        if self.prompt_gallery.busy.is_some() || self.community.busy.is_some() {
            return;
        }
        let Some((theme, _)) = self.base_theme(cx) else {
            return;
        };
        let (look, light) = {
            let store = self.store.read(cx);
            (store.raw_values(), store.setup_light())
        };
        // Saved here in one go, or by gxserver with the rest after it.
        let (own, by_gxserver) = match &theme {
            ThemeSource::BuiltIn(id) if light && id == DEFAULT_LOOK_ID => {
                (light_default(&look), false)
            }
            ThemeSource::BuiltIn(id) => {
                let Some(theme) = gallery_themes().into_iter().find(|theme| theme.id == *id) else {
                    return;
                };
                (gallery_theme_values(&theme).map().clone(), true)
            }
            ThemeSource::Community(id) => {
                let themes = self.community.themes();
                let Some(theme) = themes.iter().find(|theme| theme.id == *id) else {
                    return;
                };
                (theme.values.map().clone(), true)
            }
            ThemeSource::Saved(id) => {
                let Some(settings) = self.saved_theme_patch(id, cx) else {
                    return;
                };
                (for_setup(&settings, &look, light), false)
            }
        };
        // Both setups share what is behind the glass, and one with artwork doesn't show it.
        let art = own.get(art_key(!light)).and_then(Value::as_str);
        let glass_hidden = art.is_some_and(|art| art != "none");
        let catalog = settings_catalog();
        let mut rest: Map<String, Value> = theme_keys()
            .into_iter()
            .filter(|key| {
                setups::setup_of_key(key) != Some(!light)
                    && !own.contains_key(key)
                    && !RESET_LEAVES.contains(&key.as_str())
                    && !(glass_hidden && key == "windowGlassSource")
            })
            .filter_map(|key| {
                let default = catalog.reset_value(&key)?;
                (!same_value(&default, &look.value(&key))).then_some((key, default))
            })
            .collect();
        if let Some(pop_up) = self.pop_up.as_mut() {
            pop_up.undo.begin_one_step();
        }
        if !by_gxserver {
            rest.extend(own);
            self.ask(theme, Map::new(), cx);
            self.save_look(rest, cx);
            self.theme_answered(true, cx);
            return;
        }
        self.ask(theme.clone(), rest, cx);
        match &theme {
            ThemeSource::Community(id) => self.apply_community_theme(id, cx),
            ThemeSource::BuiltIn(id) | ThemeSource::Saved(id) => self.apply_gallery_theme(id, cx),
        }
    }
}
