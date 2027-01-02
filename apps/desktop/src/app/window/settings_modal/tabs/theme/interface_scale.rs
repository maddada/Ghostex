//! The size rows of General's Text and size (general_page.rs): one Scale for the sidebar, the chat, Files and the terminal
//! text, and under More size options Scale areas separately, which
//! swaps Scale for a slider per area (the terminal's is Settings > Terminal's Terminal font size, a
//! link row here since CDXC:Settings 2026-12-27) (CDXC:Settings 2026-11-05 DECISION in the settings catalog's
//! `interface_scale.rs`), and on Linux the Display scale (Q4153, CDXC:Settings 2026-11-18 in
//! model.rs).
use super::super::super::catalog::{module, settings_catalog};
use super::super::super::fields::{
    ButtonVariant, PageAction, RowSpec, SliderBinding, SliderSaver, reset_key, setting_row,
    settings_button, slider_number_field, slider_number_field_with, toggle_field_with,
};
use super::super::super::model::SettingsTabId;
use super::super::super::store::SettingsStore;
#[cfg(all(target_os = "linux", not(ghostex_web)))]
use super::super::super::{catalog::SettingOption, fields::select_field};
use super::controls::more_options_button;
use super::{MoreGroup, ThemeCx, ThemeTab};
use ghostex_settings_catalog::interface_scale::{
    INTERFACE_SCALE_SETTING, MAX_INTERFACE_SCALE_PERCENT, MIN_INTERFACE_SCALE_PERCENT,
    SCALE_AREAS_SEPARATELY_SETTING, SCALED_AREA_SETTINGS, SIDEBAR_ZOOM_RANGE,
    TERMINAL_FONT_SIZE_RANGE, TERMINAL_FONT_SIZE_SETTING, area_value_on_screen,
    interface_scale_percent, scale_areas_separately, separate_areas_patch,
    terminal_font_size_patch,
};
use gpui::{AnyElement, App, Context, Entity, Window};
use serde_json::{Map, json};
use std::rc::Rc;

const SIDEBAR_ZOOM_KEY: &str = "agentManagerZoomPercent";
const CHAT_ZOOM_KEY: &str = "sessionChatZoomPercent";
const FILES_ZOOM_KEY: &str = crate::ui_fonts::FILES_ZOOM_SETTING;
/// The terminal font size slider's step, in points.
const TERMINAL_FONT_SIZE_STEP: f64 = 0.5;

impl ThemeTab {
    pub(super) fn interface_scale_rows(
        &mut self,
        t: &ThemeCx,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        // None of them is a Power User Flag.
        if t.flags_pass {
            return Vec::new();
        }
        // A search hit on any of the rows shows them all as they stand, so a search for
        // "chat zoom" with the areas together lands on Scale and the switch, not on a slider that
        // would do nothing.
        if t.searching
            && !SCALED_AREA_SETTINGS
                .iter()
                .chain(
                    [
                        INTERFACE_SCALE_SETTING,
                        SCALE_AREAS_SEPARATELY_SETTING,
                        ghostex_settings_catalog::interface_scale::LINUX_DISPLAY_SCALE_SETTING,
                    ]
                    .iter(),
                )
                .any(|key| t.visible(key))
        {
            return Vec::new();
        }
        let p = t.p;
        let number = |name: &str| settings_catalog().number(module::SETTINGS, name);
        let chat_zoom_step = number("SESSION_CHAT_ZOOM_PERCENT_STEP");
        let separately = scale_areas_separately(t.values.map());
        let mut rows = Vec::new();
        if !separately {
            rows.push(slider_number_field(
                self,
                &p,
                t.spec(
                    INTERFACE_SCALE_SETTING,
                    "Scale (%)",
                    "The size of the sidebar, chats, files and terminal text, from 70% to 200%. Menus, dialogs, panels and headers follow it. Web pages keep their own zoom. Zoom In and Zoom Out change it from anywhere, and Reset Zoom sets 100%.",
                ),
                Some(reset_key::<Self>(INTERFACE_SCALE_SETTING)),
                SliderBinding {
                    key: INTERFACE_SCALE_SETTING,
                    min: MIN_INTERFACE_SCALE_PERCENT,
                    max: MAX_INTERFACE_SCALE_PERCENT,
                    step: chat_zoom_step,
                },
                interface_scale_percent(t.values.map()),
                window,
                cx,
            ));
        }
        // More size options opens by itself when the areas are sized apart, so their sliders show:
        // at the first drawing, and after the Terminal page's font size turned it on.
        if separately && !self.areas_were_separate {
            self.more_open[MoreGroup::Size.index()] = true;
        }
        self.areas_were_separate = separately;
        let shown = self.more_shown(MoreGroup::Size, t.searching, &|key| t.visible(key));
        if !t.searching {
            let open = self.more_open[MoreGroup::Size.index()];
            rows.push(more_options_button(
                &p,
                "theme-more-size",
                "More size options",
                "Scale the sidebar, chat, Files and terminal text apart",
                None,
                shown,
                move |page, _window, cx| page.set_more_open(MoreGroup::Size, !open, cx),
                cx,
            ));
        }
        if !shown {
            return rows;
        }
        rows.push(toggle_field_with(
            &p,
            SCALE_AREAS_SEPARATELY_SETTING,
            t.spec(
                SCALE_AREAS_SEPARATELY_SETTING,
                "Scale areas separately",
                "Give the sidebar, chat, Files and terminal text their own sizes. Zoom In and Zoom Out then change only the area you are in.",
            ),
            separately,
            Some(reset_key::<Self>(SCALE_AREAS_SEPARATELY_SETTING)),
            |page: &mut Self, on, _window, cx| {
                // On, each area starts at the size Scale gave it, so nothing jumps.
                let patch = if on {
                    separate_areas_patch(page.store.read(cx).values().map())
                } else {
                    Map::from_iter([(SCALE_AREAS_SEPARATELY_SETTING.to_string(), json!(false))])
                };
                page.save_patch(patch, cx);
            },
            cx,
        ));
        if separately {
            let areas = [
                (
                    SIDEBAR_ZOOM_KEY,
                    "Sidebar zoom (%)",
                    "The size of the sidebar.",
                    SIDEBAR_ZOOM_RANGE.0,
                    SIDEBAR_ZOOM_RANGE.1,
                    chat_zoom_step,
                ),
                (
                    CHAT_ZOOM_KEY,
                    "Chat zoom (%)",
                    "The size of every chat, including messages and the prompt composer. Zoom In and Zoom Out in a chat change it too.",
                    number("MIN_SESSION_CHAT_ZOOM_PERCENT"),
                    number("MAX_SESSION_CHAT_ZOOM_PERCENT"),
                    chat_zoom_step,
                ),
                (
                    FILES_ZOOM_KEY,
                    "Files zoom (%)",
                    "The size of the text of a file open in the Files view, with its line numbers, and the Changes diff. Zoom In and Zoom Out in an open file change it too, and Reset Zoom sets 100%.",
                    number("MIN_SESSION_CHAT_ZOOM_PERCENT"),
                    number("MAX_SESSION_CHAT_ZOOM_PERCENT"),
                    chat_zoom_step,
                ),
            ];
            for (key, label, description, min, max, step) in areas {
                rows.push(slider_number_field(
                    self,
                    &p,
                    t.spec(key, label, description).dependent(),
                    Some(reset_key::<Self>(key)),
                    SliderBinding {
                        key,
                        min,
                        max,
                        step,
                    },
                    t.values.f64(key),
                    window,
                    cx,
                ));
            }
            // Not a setting of this page: a search finds the row itself on Terminal.
            if !t.searching {
                rows.push(terminal_font_size_link(t, cx));
            }
        }
        #[cfg(all(target_os = "linux", not(ghostex_web)))]
        rows.push(display_scale_field(self, t, window, cx));
        rows
    }

    /// Settings > Terminal's Terminal font size: the size terminals draw at now, whether Scale or
    /// its own value sets it (CDXC:Settings 2026-12-27 at `terminal_font_size_patch` in the settings
    /// catalog's interface_scale.rs).
    pub(super) fn terminal_font_size_row(
        &mut self,
        t: &ThemeCx,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let key = TERMINAL_FONT_SIZE_SETTING;
        if !t.visible(key) {
            return None;
        }
        let separately = scale_areas_separately(t.values.map());
        let size = area_value_on_screen(t.values.map(), key).unwrap_or_else(|| t.values.f64(key));
        let mut spec = t
            .spec(
                key,
                "Terminal font size",
                "The terminal's text size in points. Zoom In and Zoom Out in a terminal change that terminal only, until it restarts.",
            )
            // A size Scale gives is nobody's change to undo.
            .modified(separately && t.values.is_modified(key));
        if !separately {
            spec = spec.subtitle(
                "Follows Scale in General until you change it. The sidebar, chat and Files keep their size.",
            );
        }
        let reset: PageAction<Self> = Rc::new(|page: &mut Self, _window, cx| {
            let default = settings_catalog()
                .defaults()
                .get(TERMINAL_FONT_SIZE_SETTING)
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(13.0);
            let patch = terminal_font_size_patch(page.store.read(cx).values().map(), default);
            page.save_patch(patch, cx);
        });
        let saver: SliderSaver = Rc::new(
            |store: &Entity<SettingsStore>, value: f64, commit: bool, cx: &mut App| {
                store.update(cx, |store, cx| {
                    let values = store.values();
                    let settings = values.map();
                    if scale_areas_separately(settings) {
                        if commit {
                            store.update_setting(TERMINAL_FONT_SIZE_SETTING, json!(value), cx);
                        } else {
                            store.update_setting_debounced(
                                TERMINAL_FONT_SIZE_SETTING,
                                json!(value),
                                cx,
                            );
                        }
                        return;
                    }
                    // Clicking into the number box and out again is no change, also when Scale's
                    // size sits between two steps.
                    let shown =
                        area_value_on_screen(settings, TERMINAL_FONT_SIZE_SETTING).map(|size| {
                            (size / TERMINAL_FONT_SIZE_STEP).round() * TERMINAL_FONT_SIZE_STEP
                        });
                    if shown.is_some_and(|shown| (shown - value).abs() < 0.001) {
                        return;
                    }
                    let patch = terminal_font_size_patch(settings, value);
                    store.apply_patch(patch, "settings:control", cx);
                });
            },
        );
        Some(slider_number_field_with(
            self,
            &t.p,
            spec,
            Some(reset),
            SliderBinding {
                key,
                min: TERMINAL_FONT_SIZE_RANGE.0,
                max: TERMINAL_FONT_SIZE_RANGE.1,
                step: TERMINAL_FONT_SIZE_STEP,
            },
            size,
            saver,
            window,
            cx,
        ))
    }
}

/// While the areas are sized apart, the terminal's place in the list: its size is on Terminal.
fn terminal_font_size_link(t: &ThemeCx, cx: &mut Context<ThemeTab>) -> AnyElement {
    let button = settings_button(
        &t.p,
        "terminal-font-size-link",
        "Open",
        None,
        ButtonVariant::Outline,
        false,
        None,
        |page: &mut ThemeTab, _window, cx| {
            let store = page.store.clone();
            store.update(cx, |store, cx| {
                store.scroll_to_section(SettingsTabId::Terminal, "terminal", cx);
            });
        },
        cx,
    );
    setting_row(
        &t.p,
        "terminal-font-size-link-row",
        RowSpec::new("Terminal font size")
            .description("The terminal's text size is set on the Terminal page, with its font.")
            .dependent(),
        None,
        button,
        cx,
    )
}

/// Settings > General > More size options > Display scale (Linux only): what Ghostex found at launch, and Automatic
/// or a fixed scale, which `linux_x11_scale::pin_gpui_x11_scale_factor` reads at the next launch
/// (CDXC:PlatformSupport 2026-11-08 DECISION in the settings catalog's `interface_scale.rs`).
#[cfg(all(target_os = "linux", not(ghostex_web)))]
fn display_scale_field(
    page: &mut ThemeTab,
    t: &ThemeCx,
    window: &mut Window,
    cx: &mut Context<ThemeTab>,
) -> AnyElement {
    use crate::linux_x11_scale::{ScaleSource, detected_scale};
    use ghostex_settings_catalog::interface_scale::{
        LINUX_DISPLAY_SCALE_OPTIONS, LINUX_DISPLAY_SCALE_SETTING,
    };

    let percent = |scale: f32| format!("{}%", (scale * 100.0).round() as i64);
    // X11 gives the whole app one scale, so the Settings window's is the app's.
    // Without Scale, which is drawn on top of it.
    let running = window.scale_factor() / window.zoom();
    let detected = detected_scale();
    let automatic = detected
        .and_then(|found| found.automatic)
        .unwrap_or(running);
    let found = match detected.map(|found| found.source) {
        Some(ScaleSource::XSettings) => ghostex_i18n::tr("from your desktop's display settings"),
        Some(ScaleSource::XResources) => ghostex_i18n::tr("from your desktop's Xft.dpi"),
        Some(ScaleSource::Hyprland) => ghostex_i18n::tr("from Hyprland"),
        Some(ScaleSource::Default) => {
            ghostex_i18n::tr("because your desktop didn't announce a scale")
        }
        Some(ScaleSource::Environment) | Some(ScaleSource::Gpui) | None => {
            ghostex_i18n::tr("from your X11 session")
        }
    };
    let mut description = if detected.is_some_and(|found| found.source == ScaleSource::Environment)
    {
        ghostex_i18n::tr_args(
            "Ghostex is drawn at {percent}, set by GPUI_X11_SCALE_FACTOR, which wins over this setting.",
            &[("percent", &percent(running))],
        )
    } else {
        format!(
            "{} {}",
            ghostex_i18n::tr_args(
                "Ghostex is drawn at {percent}.",
                &[("percent", &percent(running))]
            ),
            ghostex_i18n::tr_args(
                "Automatic uses {percent} {found}.",
                &[("percent", &percent(automatic)), ("found", found)]
            )
        )
    };
    description.push(' ');
    description.push_str(ghostex_i18n::tr(
        "This sizes the whole app, including the header, menus, dialogs and web pages; Scale applies on top. Automatic follows your desktop when its scale changes; a fixed scale takes effect when Ghostex restarts.",
    ));
    let options: Vec<SettingOption> = LINUX_DISPLAY_SCALE_OPTIONS
        .iter()
        .map(|option| SettingOption {
            label: if option.value == "auto" {
                ghostex_i18n::tr_args("Automatic ({percent})", &[("percent", &percent(automatic))])
            } else {
                option.label.to_string()
            },
            value: option.value.to_string(),
        })
        .collect();
    let allowed: Vec<String> = options.iter().map(|option| option.value.clone()).collect();
    select_field(
        page,
        &t.p,
        LINUX_DISPLAY_SCALE_SETTING,
        t.spec(LINUX_DISPLAY_SCALE_SETTING, "Display scale", &description),
        Some(reset_key::<ThemeTab>(LINUX_DISPLAY_SCALE_SETTING)),
        &options,
        &t.values.choice(LINUX_DISPLAY_SCALE_SETTING, &allowed),
        None,
        |page: &mut ThemeTab, next, _window, cx| {
            page.save(LINUX_DISPLAY_SCALE_SETTING, json!(next), cx)
        },
        window,
        cx,
    )
}
