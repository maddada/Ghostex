//! Themes > Your themes, the library's third tab: looks the user saved, to switch between with one
//! click. The Save this look card names the look on screen and keeps every Themes setting it is
//! made of (`savedThemes`); each saved look is a card showing a little Ghostex window in its own
//! colours (sidebar, work area, accent, and its artwork when it has one); the ⋯ on its picture
//! opens Rename, Update to current look, Submit to Community themes (submit.rs) and Delete.
//! Switching to one is trying it, like any library card (library.rs, the trial bar).
//!
//! CDXC:Theming 2026-11-22 DECISION:
//! User (Q4473 note on the Themes reorganisation): "let the user save his current theme so he can return to it later and switch between themes; show a small preview for his themes: a low-fidelity Ghostex window in the theme's colours so he recognises it". A saved theme is a snapshot of the Themes page's own settings (the `theming` catalog section and the custom colours' depths), without the per-computer files a look does not own (the glass picture and videos, the terminal background image) and without Your themes itself. They are one `savedThemes` setting in the Appearance sync category, so they follow the user to their other computers; a Your image picture stays on the computer it was picked on (`windowArtImage` is left out of sync), so there a theme that uses it paints a solid window until a picture is chosen. Switching saves the snapshot in one settings save; nothing else on the page changes. There was no stored user theme before this (the theme editor and the agent-made looks write the settings directly), so this is the first schema: `[{ id, name, savedAt, settings: { <key>: <value> } }]`.
//! SEE-ALSO: packages/settings-catalog/src/general/theme.rs (`savedThemes`), packages/gx-core/src/settings_sync/settings_keys.rs (`APPEARANCE_LEFT_OUT`).
use super::super::super::super::native_modal_kit::*;
use super::super::super::catalog::settings_catalog;
use super::super::super::fields::{
    ButtonVariant, SizedButtonSize, SizedButtonVariant, settings_icon, settings_icon_button,
    settings_sized_button, settings_text_input,
};
use super::super::super::palette::SettingsPalette;
use super::super::super::store::SettingsValues;
use super::ThemeTab;
use super::library::LibraryTab;
use super::mini_window::theme_preview;
use super::prompt_gallery::gallery_themes;
use ghostex_settings_catalog::setups;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription,
    Window, anchored, deferred, div, px,
};
use gpui_component::input::{InputEvent, InputState};
use gpui_component::{h_flex, v_flex};
use serde_json::{Map, Value, json};

/// The setting the saved themes live in.
pub(super) const SAVED_THEMES_KEY: &str = "savedThemes";

/// The look from before the user tried themes in the library: `{ savedAt, settings }`, the same
/// settings a saved theme keeps. It has no row and stays on this computer.
///
/// CDXC:Theming 2026-12-06 DECISION:
/// User, on the Community themes Ship-it page (Q5542 note, 2026-11-30): "I don't like apply button on every theme there, make clicking once apply a theme but we need to save the user's theme fully first so he can go back to it". One click on a library card (built-in, community or one of Your themes) applies it. Before the first one, every setting a saved theme keeps is stored here; later clicks leave it alone, so it is always the look from before trying. Then the user picked the Trial bar under the cards (Q697, Themes page redesign): while it is kept, the bar says Trying <name> and "Your look, <its saved name>, is kept until you choose." with Go back (puts it back) and Keep <name> (forgets it); saving the look under Your themes forgets it too. Supersedes the 2026-11-30 Your theme card first in the grid and its Keep this theme on the applied line.
pub(super) const BEFORE_TRYING_KEY: &str = "themeBeforeTrying";

/// Themes page settings a saved theme leaves out: the files that belong to the computer, and the
/// saved themes themselves.
pub(super) const NOT_IN_A_THEME: &[&str] = &[
    SAVED_THEMES_KEY,
    "windowGlassImageDark",
    "windowGlassImageLight",
    "windowGlassVideoDark",
    "windowGlassVideoLight",
    "terminalBackgroundImage",
    "popUpSeconds",
];

/// Settings a look is made of that have no row of their own: the custom colours' depths, which
/// Colourfulness saves with the rows.
const WITHOUT_ROWS: &[&str] = &[
    "customSidebarTitlebarBackgroundDarknessPercent",
    "customSidebarTitlebarLightBackgroundLightnessPercent",
];

/// One saved theme.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct SavedTheme {
    pub(super) id: String,
    pub(super) name: String,
    saved_at: String,
    pub(super) settings: Map<String, Value>,
}

impl SavedTheme {
    /// When it was saved or last updated (RFC 3339).
    pub(super) fn saved_at(&self) -> &str {
        &self.saved_at
    }

    fn to_json(&self) -> Value {
        json!({
            "id": self.id,
            "name": self.name,
            "savedAt": self.saved_at,
            "settings": self.settings,
        })
    }
}

/// The saved themes, skipping any entry that does not read as one.
pub(super) fn saved_themes(values: &SettingsValues) -> Vec<SavedTheme> {
    values
        .value(SAVED_THEMES_KEY)
        .as_array()
        .map(|entries| {
            entries
                .iter()
                .filter_map(|entry| {
                    let text =
                        |key: &str| entry.get(key).and_then(Value::as_str).map(str::to_string);
                    Some(SavedTheme {
                        id: text("id").filter(|id| !id.is_empty())?,
                        name: text("name").unwrap_or_default(),
                        saved_at: text("savedAt").unwrap_or_default(),
                        settings: entry.get("settings")?.as_object()?.clone(),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The keys a saved theme keeps.
pub(super) fn theme_keys() -> Vec<String> {
    let mut keys: Vec<String> = settings_catalog()
        .general_section("theming")
        .map(|section| section.settings.iter().map(|row| row.key.clone()).collect())
        .unwrap_or_default();
    // The terminal's colours are on Settings > Terminal, and still part of a theme.
    keys.extend(
        ghostex_settings_catalog::terminal_look::TERMINAL_THEME_KEYS
            .iter()
            .map(|key| key.to_string()),
    );
    keys.retain(|key| !NOT_IN_A_THEME.contains(&key.as_str()));
    keys.extend(WITHOUT_ROWS.iter().map(|key| key.to_string()));
    keys
}

/// Every setting applying a theme can change: what a saved theme keeps, and what only the built-in
/// themes set (the active pane's outline, the gap between panes, the chat's text strength), in both
/// setups. Go back and Undo put all of it back.
pub(super) fn applied_keys() -> Vec<String> {
    let mut keys = theme_keys();
    let named = gallery_themes().into_iter().flat_map(|theme| {
        let backgrounds = theme
            .background_changes
            .values()
            .filter_map(Value::as_object)
            .flat_map(|changes| changes.keys().cloned())
            .collect::<Vec<_>>();
        theme
            .changes
            .keys()
            .cloned()
            .chain(backgrounds)
            .collect::<Vec<_>>()
    });
    let twins = setups::SETUP_SPLIT_KEYS
        .iter()
        .flat_map(|(dark, light)| [dark.to_string(), light.to_string()]);
    for key in named.chain(twins) {
        // `dark.<role>` is part of the theme colours.
        if !key.contains('.') && !NOT_IN_A_THEME.contains(&key.as_str()) && !keys.contains(&key) {
            keys.push(key);
        }
    }
    keys
}

/// The settings of the look on screen under `keys`.
fn snapshot(values: &SettingsValues, keys: Vec<String>) -> Map<String, Value> {
    keys.into_iter()
        .map(|key| {
            let value = values.value(&key);
            (key, value)
        })
        .filter(|(_, value)| !value.is_null())
        .collect()
}

/// The look kept from before trying themes, while it is not the look on screen.
pub(super) fn look_before_trying(values: &SettingsValues) -> Option<Map<String, Value>> {
    values
        .value(BEFORE_TRYING_KEY)
        .get("settings")
        .and_then(Value::as_object)
        .filter(|settings| !settings.is_empty())
        .filter(|settings| {
            !settings
                .iter()
                .all(|(key, saved)| same_value(saved, &values.value(key)))
        })
        .cloned()
}

/// Whether two saved values are the same (numbers by value, so 20, 20.0 and "20" match).
pub(super) fn same_value(a: &Value, b: &Value) -> bool {
    let number = |value: &Value| match value {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => text.trim().parse::<f64>().ok(),
        _ => None,
    };
    match (a, b) {
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len()
                && a.iter()
                    .all(|(key, value)| b.get(key).is_some_and(|other| same_value(value, other)))
        }
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same_value(a, b))
        }
        (Value::Number(_), _) | (_, Value::Number(_)) => match (number(a), number(b)) {
            (Some(a), Some(b)) => (a - b).abs() < 1e-9,
            _ => false,
        },
        _ => a == b,
    }
}

/// Whether the look on screen is saved theme `theme`.
pub(super) fn is_current(theme: &SavedTheme, values: &SettingsValues) -> bool {
    theme
        .settings
        .iter()
        .all(|(key, saved)| same_value(saved, &values.value(key)))
}

/// What Your themes is doing: naming a theme (a new one, or renaming `Some(id)`) and the saved
/// theme whose ⋯ menu is open.
#[derive(Default)]
pub(super) struct UserThemes {
    naming: Option<Option<String>>,
    name_input: Option<Entity<InputState>>,
    focus_name: bool,
    _name_subscription: Option<Subscription>,
    menu: Option<String>,
}

/// One row of a saved theme's ⋯ menu.
struct MenuRow {
    label: &'static str,
    icon: &'static str,
    danger: bool,
    separator_before: bool,
    enabled: bool,
    press: fn(&mut ThemeTab, &SavedTheme, bool, &mut Window, &mut Context<ThemeTab>),
}

impl ThemeTab {
    fn save_saved_themes(&mut self, themes: &[SavedTheme], cx: &mut Context<Self>) {
        let list: Vec<Value> = themes.iter().map(SavedTheme::to_json).collect();
        self.save(SAVED_THEMES_KEY, Value::Array(list), cx);
    }

    /// Opens the name field under the cards: for a new theme (`target` `None`, the Save this look
    /// card) or to rename one.
    pub(super) fn start_naming(
        &mut self,
        target: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let values = self.store.read(cx).raw_values();
        let themes = saved_themes(&values);
        let initial = match &target {
            Some(id) => themes
                .iter()
                .find(|theme| &theme.id == id)
                .map(|theme| theme.name.clone())
                .unwrap_or_default(),
            None => format!("My theme {}", themes.len() + 1),
        };
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(initial)
                .placeholder(crate::app::window::native_modal_kit::tr_text("Theme name"))
        });
        let subscription = cx.subscribe_in(
            &input,
            window,
            |page: &mut Self, _input, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    page.finish_naming(cx);
                }
            },
        );
        self.submit = Default::default();
        self.user_themes.menu = None;
        self.user_themes.naming = Some(target);
        self.user_themes.name_input = Some(input);
        self.user_themes._name_subscription = Some(subscription);
        self.user_themes.focus_name = true;
        cx.notify();
    }

    /// Whether the name field is open for a new theme (Save this look's card then steps aside).
    pub(super) fn naming_new_theme(&self) -> bool {
        self.user_themes.naming == Some(None)
    }

    /// The preview binary's states, on the Your themes tab: the name field of Save this look
    /// open, or the first saved theme's ⋯ menu.
    pub(super) fn preview_user_themes(
        &mut self,
        naming: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.library.tab = LibraryTab::Yours;
        if naming {
            self.start_naming(None, window, cx);
        } else {
            let values = self.store.read(cx).raw_values();
            self.user_themes.menu = saved_themes(&values).first().map(|theme| theme.id.clone());
        }
    }

    /// Shows the Your themes tab (the preview binary's `theme-submit`).
    pub(super) fn user_themes_manage(&mut self, _id: &str) {
        self.library.tab = LibraryTab::Yours;
    }

    pub(super) fn cancel_naming(&mut self, cx: &mut Context<Self>) {
        self.user_themes.naming = None;
        self.user_themes.name_input = None;
        self.user_themes._name_subscription = None;
        cx.notify();
    }

    /// Closes a saved theme's open ⋯ menu, the name field or the Submit form; false when none is
    /// open.
    pub(super) fn close_open_form(&mut self, cx: &mut Context<Self>) -> bool {
        if self.user_themes.menu.take().is_some() {
            cx.notify();
        } else if self.user_themes.naming.is_some() {
            self.cancel_naming(cx);
        } else if self.submit.theme().is_some() {
            self.close_submit(cx);
        } else {
            return false;
        }
        true
    }

    /// Save or Enter in the name field: saves the look on screen as a new theme, or the new name.
    fn finish_naming(&mut self, cx: &mut Context<Self>) {
        let Some(target) = self.user_themes.naming.clone() else {
            return;
        };
        let name = self
            .user_themes
            .name_input
            .as_ref()
            .map(|input| input.read(cx).value().trim().to_string())
            .unwrap_or_default();
        if name.is_empty() {
            return;
        }
        let values = self.store.read(cx).raw_values();
        let mut themes = saved_themes(&values);
        match target {
            Some(id) => {
                if let Some(theme) = themes.iter_mut().find(|theme| theme.id == id) {
                    theme.name = name;
                }
            }
            None => {
                let now = chrono::Utc::now();
                themes.push(SavedTheme {
                    id: format!("theme-{}", now.timestamp_millis()),
                    name,
                    saved_at: now.to_rfc3339(),
                    settings: snapshot(&values, theme_keys()),
                });
                self.forget_look_before_trying(cx);
            }
        }
        self.save_saved_themes(&themes, cx);
        self.cancel_naming(cx);
    }

    /// Switches to saved theme `id` in one save; like any library card, the look on screen is kept
    /// first, so the trial bar can put it back.
    pub(super) fn switch_to_saved_theme(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(patch) = self.saved_theme_patch(id, cx) else {
            return;
        };
        self.keep_look_before_trying(cx);
        self.save_look(patch, cx);
    }

    /// The settings saved theme `id` is made of, or `None` when it has none left to set.
    pub(super) fn saved_theme_patch(
        &self,
        id: &str,
        cx: &Context<Self>,
    ) -> Option<Map<String, Value>> {
        let values = self.store.read(cx).raw_values();
        let theme = saved_themes(&values)
            .into_iter()
            .find(|theme| theme.id == id)?;
        let keys = theme_keys();
        let patch: Map<String, Value> = theme
            .settings
            .iter()
            .filter(|(key, _)| keys.contains(key))
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        (!patch.is_empty()).then_some(patch)
    }

    /// Before a library card applies a theme: keeps the look on screen, unless the look from
    /// before trying is kept already.
    pub(super) fn keep_look_before_trying(&mut self, cx: &mut Context<Self>) {
        let values = self.store.read(cx).raw_values();
        if look_before_trying(&values).is_some() {
            return;
        }
        let kept = json!({
            "savedAt": chrono::Utc::now().to_rfc3339(),
            "settings": snapshot(&values, applied_keys()),
        });
        self.save(BEFORE_TRYING_KEY, kept, cx);
    }

    /// The trial bar's Go back: the look from before trying, in one save, and it is forgotten.
    pub(super) fn back_to_look_before_trying(&mut self, cx: &mut Context<Self>) {
        let values = self.store.read(cx).raw_values();
        let Some(kept) = look_before_trying(&values) else {
            return;
        };
        let keys = applied_keys();
        let mut patch: Map<String, Value> = kept
            .into_iter()
            .filter(|(key, _)| keys.contains(key))
            .collect();
        patch.insert(BEFORE_TRYING_KEY.into(), Value::Null);
        self.save_look(patch, cx);
    }

    /// The trial bar's Keep <name>: the look on screen is the user's, so the one from before
    /// trying goes.
    pub(super) fn forget_look_before_trying(&mut self, cx: &mut Context<Self>) {
        let values = self.store.read(cx).raw_values();
        if !values.value(BEFORE_TRYING_KEY).is_null() {
            self.save(BEFORE_TRYING_KEY, Value::Null, cx);
        }
    }

    fn update_saved_theme(&mut self, id: &str, cx: &mut Context<Self>) {
        let values = self.store.read(cx).raw_values();
        let mut themes = saved_themes(&values);
        if let Some(theme) = themes.iter_mut().find(|theme| theme.id == id) {
            theme.settings = snapshot(&values, theme_keys());
            theme.saved_at = chrono::Utc::now().to_rfc3339();
        }
        self.save_saved_themes(&themes, cx);
    }

    fn delete_saved_theme(&mut self, id: &str, cx: &mut Context<Self>) {
        let values = self.store.read(cx).raw_values();
        let themes: Vec<SavedTheme> = saved_themes(&values)
            .into_iter()
            .filter(|theme| theme.id != id)
            .collect();
        if self.submit.theme() == Some(id) {
            self.close_submit(cx);
        }
        self.save_saved_themes(&themes, cx);
    }

    /// A saved theme's card picture: the theme as a little Ghostex window in the setup on show
    /// (`light` or dark), over its backdrop, filling a picture `height` tall.
    pub(super) fn saved_theme_preview(
        &mut self,
        theme: &SavedTheme,
        values: &SettingsValues,
        light: bool,
        height: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut map = values.map().clone();
        map.extend(theme.settings.clone());
        let theme_values = SettingsValues::from_map(map);
        theme_preview(
            &theme_values,
            !light,
            &mut |id| self.artwork_thumbnail(id),
            height.max(48.0),
            0.0,
            cx,
        )
    }

    /// Whether saved theme `id`'s ⋯ menu is open (its ⋯ then stays on its picture).
    pub(super) fn saved_menu_open(&self, id: &str) -> bool {
        self.user_themes.menu.as_deref() == Some(id)
    }

    /// The ⋯ on a saved theme's picture and, while open, its menu: Rename, Update to current look,
    /// Submit to Community themes, then Delete, in rows like the sidebar's context menu.
    pub(super) fn saved_theme_menu(
        &mut self,
        p: &SettingsPalette,
        theme: &SavedTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open = self.saved_menu_open(&theme.id);
        let toggle_id = theme.id.clone();
        let button = click_shield(div().rounded(px(7.0)).bg(hsla(p.popup_background)).child(
            settings_icon_button(
                p,
                SharedString::from(format!("theme-saved-more-{}", theme.id)),
                "modals/settings/dots.svg",
                12.0,
                22.0,
                ButtonVariant::Outline,
                Some(ghostex_i18n::tr_args("{name} options", &[("name", &theme.name)]).into()),
                false,
                move |page: &mut Self, _window, cx| {
                    page.user_themes.menu = if page.saved_menu_open(&toggle_id)
                        || crate::app::window::menu_press::closed_by_this_press(&format!(
                            "saved-theme:{toggle_id}"
                        )) {
                        None
                    } else {
                        Some(toggle_id.clone())
                    };
                    cx.notify();
                },
                cx,
            ),
        ));
        let values = self.store.read(cx).raw_values();
        let current = is_current(theme, &values);
        let popup = open.then(|| {
            let rows = [
                MenuRow {
                    label: "Rename",
                    icon: "modals/settings/pencil.svg",
                    danger: false,
                    separator_before: false,
                    enabled: true,
                    press: |page, theme, _current, window, cx| {
                        page.start_naming(Some(theme.id.clone()), window, cx)
                    },
                },
                MenuRow {
                    label: "Update to current look",
                    icon: "modals/settings/refresh.svg",
                    danger: false,
                    separator_before: false,
                    // The look on screen is this theme already.
                    enabled: !current,
                    press: |page, theme, _current, _window, cx| {
                        page.update_saved_theme(&theme.id, cx)
                    },
                },
                MenuRow {
                    label: "Submit to Community themes\u{2026}",
                    icon: "modals/settings/users-group.svg",
                    danger: false,
                    separator_before: false,
                    enabled: true,
                    press: |page, theme, current, window, cx| {
                        page.cancel_naming(cx);
                        page.start_submit(theme, current, window, cx)
                    },
                },
                MenuRow {
                    label: "Delete",
                    icon: "modals/settings/trash.svg",
                    danger: true,
                    separator_before: true,
                    enabled: true,
                    press: |page, theme, _current, _window, cx| {
                        page.delete_saved_theme(&theme.id, cx)
                    },
                },
            ];
            let items = rows.into_iter().enumerate().map(|(index, row)| {
                let colour = if row.danger {
                    p.destructive
                } else {
                    p.foreground
                };
                let target = theme.clone();
                let press = row.press;
                div()
                    .w_full()
                    .when(row.separator_before, |this| {
                        this.mt(px(4.0))
                            .pt(px(4.0))
                            .border_t_1()
                            .border_color(hsla(p.hairline))
                    })
                    .child(
                        h_flex()
                            .id(SharedString::from(format!(
                                "theme-saved-menu-{}-{index}",
                                theme.id
                            )))
                            .role(gpui::Role::MenuItem)
                            .aria_label(SharedString::from(row.label))
                            .w_full()
                            .min_h(px(34.0))
                            .px(px(10.0))
                            .gap(px(8.0))
                            .items_center()
                            .rounded(px(6.0))
                            .text_size(px(13.0))
                            .text_color(hsla(colour))
                            .when(!row.enabled, |this| this.opacity(0.42))
                            .when(row.enabled, |this| {
                                this.cursor_pointer()
                                    .hover(move |this| this.bg(hsla(p.popup_hover)))
                                    .on_click(cx.listener(
                                        move |page, _: &gpui::ClickEvent, window, cx| {
                                            page.user_themes.menu = None;
                                            press(page, &target, current, window, cx);
                                            cx.notify();
                                        },
                                    ))
                            })
                            .child(settings_icon(row.icon, 16.0, colour).flex_shrink_0())
                            .child(
                                div()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .child(row.label),
                            ),
                    )
            });
            div().absolute().top_full().right_0().child(
                deferred(
                    anchored()
                        .anchor(gpui::Anchor::TopRight)
                        .snap_to_window_with_margin(px(8.0))
                        .child(
                            super::super::super::fields::settings_menu_panel(p, v_flex())
                                .id(SharedString::from(format!("theme-saved-menu-{}", theme.id)))
                                .occlude()
                                .mt(px(4.0))
                                .w(px(268.0))
                                .p(px(4.0))
                                .on_mouse_down_out(cx.listener(
                                    |page, _: &gpui::MouseDownEvent, _window, cx| {
                                        if let Some(id) = page.user_themes.menu.take() {
                                            crate::app::window::menu_press::note_menu_closed(
                                                format!("saved-theme:{id}"),
                                            );
                                        }
                                        cx.notify();
                                    },
                                ))
                                .children(items),
                        ),
                )
                .with_priority(1),
            )
        });
        div()
            .relative()
            .flex_shrink_0()
            .child(button)
            .children(popup)
            .into_any_element()
    }

    /// Under the library's cards: the name field while naming, or the Submit to Community themes
    /// form while one of Your themes is being submitted.
    pub(super) fn user_themes_under_grid(
        &mut self,
        p: &SettingsPalette,
        values: &SettingsValues,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.user_themes.focus_name
            && let Some(input) = &self.user_themes.name_input
        {
            self.user_themes.focus_name = false;
            let input = input.clone();
            input.update(cx, |input, cx| input.focus(window, cx));
        }
        let themes = saved_themes(values);
        match self.user_themes.naming.clone() {
            Some(None) => return Some(self.name_row(p, "Name this look".to_string(), window, cx)),
            Some(Some(id)) => {
                let name = themes
                    .iter()
                    .find(|theme| theme.id == id)
                    .map(|theme| theme.name.clone())
                    .unwrap_or_default();
                return Some(self.name_row(
                    p,
                    ghostex_i18n::tr_args("Rename {name}", &[("name", &name)]),
                    window,
                    cx,
                ));
            }
            None => {}
        }
        let id = self.submit.theme()?.to_string();
        let theme = themes.into_iter().find(|theme| theme.id == id)?;
        let current = is_current(&theme, values);
        Some(self.submit_rows(p, &theme, current, window, cx))
    }

    /// The name field with Save and Cancel.
    fn name_row(
        &mut self,
        p: &SettingsPalette,
        label: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(input) = self.user_themes.name_input.clone() else {
            return div().into_any_element();
        };
        h_flex()
            .w_full()
            .when(p.narrow, |row| row.flex_wrap())
            .gap(px(8.0))
            .items_center()
            .child(
                div()
                    .min_w_0()
                    .map(|label| match p.narrow {
                        true => label.w_full(),
                        false => label.max_w(px(220.0)),
                    })
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(px(12.5))
                    .line_height(px(17.0))
                    .text_color(hsla(p.muted))
                    .child(crate::app::window::native_modal_kit::tr_text(label)),
            )
            .child(settings_text_input(
                p,
                &input,
                // Narrow, Save and Cancel have to fit beside it.
                Some(if p.narrow { 200.0 } else { 240.0 }),
                false,
                window,
                cx,
            ))
            .child(settings_sized_button(
                p,
                "theme-user-name-save",
                "Save",
                None,
                None,
                SizedButtonVariant::Secondary,
                SizedButtonSize::Sm,
                false,
                None,
                |page: &mut Self, _window, cx| page.finish_naming(cx),
                cx,
            ))
            .child(settings_sized_button(
                p,
                "theme-user-name-cancel",
                "Cancel",
                None,
                None,
                SizedButtonVariant::Outline,
                SizedButtonSize::Sm,
                false,
                None,
                |page: &mut Self, _window, cx| page.cancel_naming(cx),
                cx,
            ))
            .into_any_element()
    }
}
