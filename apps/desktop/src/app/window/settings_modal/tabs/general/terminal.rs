//! Settings > Terminal: in front the Windows environment rows, the Monospace font, its size and the
//! cursor style; in the page's fold, Customize the terminal, everything else that shapes a terminal
//! (CDXC:Settings 2026-12-27 DECISION in the settings catalog's general/terminal.rs). The rows that
//! came from Themes and General are drawn by that view (theme/terminal_page.rs).
use super::super::super::super::native_modal_kit::hsla;
use super::super::super::catalog::{SettingOption, module, settings_catalog};
use super::super::super::fields::toggle_field_with;
use super::super::super::fields::{
    ButtonVariant, SliderBinding, SliderSaver, card_inset, reset_key, select_field,
    settings_button, settings_section, slider_number_field_with, text_field, tooltip_text,
};
use super::super::super::page::PageBlock;
use super::super::super::palette::SettingsPalette;
use super::super::super::store::SettingsStore;
use super::{GeneralCx, GeneralTab, save};
use gpui::{
    AnyElement, App, ClickEvent, Context, Entity, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    px,
};
use gpui_component::{h_flex, v_flex};
use serde_json::{Map, Value, json};
use std::rc::Rc;

fn option(label: &str, value: &str) -> SettingOption {
    SettingOption {
        label: label.to_string(),
        value: value.to_string(),
    }
}

/// `normalizeWindowsWslDistribution`: no NULs or line breaks, trimmed, at most 128 characters.
fn normalize_wsl_distribution(text: &str) -> String {
    text.replace(['\0', '\r', '\n'], "")
        .trim()
        .chars()
        .take(128)
        .collect()
}

/// `applyRecommendedGhosttySettings` / `resetGhosttySettingsToDefault`: the visible terminal
/// controls change with the managed Ghostty config keys the app rewrites.
fn ghostty_preset(page: &mut GeneralTab, recommended: bool, cx: &mut Context<GeneralTab>) {
    let store = page.store.clone();
    store.update(cx, |store: &mut SettingsStore, cx| {
        let mut settings = store.settings().clone();
        let defaults = settings_catalog().defaults();
        let default = |key: &str| defaults.get(key).cloned().unwrap_or(Value::Null);
        let changes: Vec<(&str, Value)> = if recommended {
            vec![
                ("terminalCursorStyle", json!("bar")),
                ("terminalFontFamily", json!("JetBrains Mono")),
                ("terminalFontSize", json!(13)),
                ("terminalFontWeight", json!(400)),
                ("terminalLetterSpacing", json!(0)),
                ("terminalLineHeight", json!(1.2)),
                ("terminalMouseScrollMultiplierDiscrete", json!(1)),
                ("terminalMouseScrollMultiplierPrecision", json!(1)),
            ]
        } else {
            [
                "terminalCursorStyle",
                "terminalFontFamily",
                "terminalFontSize",
                "terminalFontWeight",
                "terminalLetterSpacing",
                "terminalLineHeight",
                "terminalMouseScrollMultiplierDiscrete",
                "terminalMouseScrollMultiplierPrecision",
                "terminalScrollToBottomWhenTyping",
                "terminalBoldUsesHeavierFont",
            ]
            .into_iter()
            .map(|key| (key, default(key)))
            .collect()
        };
        for (key, value) in changes {
            settings.insert(key.to_string(), value);
        }
        store.apply_settings(settings, "settings:bulk", cx);
        let action = if recommended {
            "applyRecommendedGhosttySettings"
        } else {
            "resetGhosttySettingsToDefault"
        };
        store.post_message(json!({ "type": action }), cx);
    });
}

fn post(page: &mut GeneralTab, message: Value, cx: &mut Context<GeneralTab>) {
    let store = page.store.clone();
    super::super::super::store::post_store_message(&store, message, cx);
}

/// One cell of the Terminal config grid: every column takes an equal share of the row, and the
/// button inside stretches to fill it.
fn grid_cell(child: AnyElement) -> AnyElement {
    v_flex()
        .flex_1()
        .flex_basis(px(0.0))
        .min_w_0()
        .child(child)
        .into_any_element()
}

/// CDXC:Terminal 2026-10-14 DECISION:
/// User: "organise them better and give them equal widths", grouped by purpose, "each group laid out as an equal-width grid that fills the row, with short labels that fit at the Settings window's minimum width", all buttons filled, the docs link a quieter action. Row one is the config files (Ghostex's, the Ghostty app's, Import), row two the presets, and the docs link sits in the last cell so every button keeps the same width.
fn terminal_config_actions(p: &SettingsPalette, cx: &mut Context<GeneralTab>) -> AnyElement {
    let recommended_lines = settings_catalog()
        .string_list(
            module::GHOSTTY_CONFIG_ACTIONS,
            "GHOSTEX_RECOMMENDED_GHOSTTY_CONFIG_LINES",
            None,
        )
        .join("\n");
    let button = |id: &'static str,
                  label: &'static str,
                  tooltip: String,
                  message: &'static str,
                  cx: &mut Context<GeneralTab>| {
        grid_cell(
            v_flex()
                .id(SharedString::from(format!("{id}-tooltip")))
                .tooltip(tooltip_text(tooltip))
                .child(settings_button(
                    p,
                    id,
                    label,
                    None,
                    ButtonVariant::Outline,
                    false,
                    None,
                    move |page: &mut GeneralTab, _window, cx| match message {
                        "applyRecommendedGhosttySettings" => ghostty_preset(page, true, cx),
                        "resetGhosttySettingsToDefault" => ghostty_preset(page, false, cx),
                        message => post(page, json!({ "type": message }), cx),
                    },
                    cx,
                ))
                .into_any_element(),
        )
    };
    let docs_link = grid_cell(
        h_flex()
            .h_full()
            .justify_center()
            .child(
                div()
                    .id("ghostty-open-docs")
                    .cursor_pointer()
                    .text_size(px(13.0))
                    .text_color(hsla(p.muted))
                    .hover(|this| this.underline())
                    .on_click(cx.listener(|page, _: &ClickEvent, _window, cx| {
                        post(page, json!({ "type": "openGhosttySettingsDocs" }), cx)
                    }))
                    .child(ghostex_i18n::tr("Ghostty docs \u{2197}")),
            )
            .into_any_element(),
    );
    v_flex()
        .w_full()
        .gap(px(8.0))
        .child(
            h_flex()
                .w_full()
                .gap(px(8.0))
                .child(button(
                    "ghostex-open-terminal-config",
                    "Open Ghostex config",
                    "Ghostex's terminals read only this file.".to_string(),
                    "openGhostexTerminalConfigFile",
                    cx,
                ))
                .child(button(
                    "ghostty-open-config",
                    "Open Ghostty config",
                    "The Ghostty app's own config. Ghostex never changes it.".to_string(),
                    "openGhosttyConfigFile",
                    cx,
                ))
                .child(button(
                    "ghostty-import-config",
                    "Import from Ghostty",
                    "Copy your Ghostty fonts, line height and cursor into Ghostex. The theme and colors stay as they are.".to_string(),
                    "importGhosttyConfig",
                    cx,
                )),
        )
        .child(
            h_flex()
                .w_full()
                .gap(px(8.0))
                .child(button(
                    "ghostty-apply-recommended",
                    "Apply recommended",
                    recommended_lines,
                    "applyRecommendedGhosttySettings",
                    cx,
                ))
                .child(button(
                    "ghostty-reset-defaults",
                    "Reset to defaults",
                    "Put the terminal settings back to Ghostex's defaults.".to_string(),
                    "resetGhosttySettingsToDefault",
                    cx,
                ))
                .child(docs_link),
        )
        .into_any_element()
}

/// The rows in front.
fn terminal_section(
    page: &mut GeneralTab,
    g: &GeneralCx,
    font_rows: Vec<AnyElement>,
    window: &mut Window,
    cx: &mut Context<GeneralTab>,
) -> Option<PageBlock> {
    if !g.search.subsection_visible("terminal") {
        return None;
    }
    let s = "terminal";
    let p = g.p;
    let mut rows: Vec<AnyElement> = Vec::new();
    if settings_catalog().flag(module::SEARCH_CATALOG, "IS_WINDOWS_HOST") {
        // `WindowsTerminalFields`.
        if g.visible(s, "windowsTerminalBackend") {
            let spec = g.spec(
                "windowsTerminalBackend",
                "Windows environment",
                "PowerShell is the default and runs native Windows projects and agents without WSL. WSL uses your Linux projects. Changing environments prompts you to restart Ghostex; existing sessions stay in their original environment.",
            );
            let options = vec![
                option("PowerShell (Native)", "powershell"),
                option("WSL (Linux)", "wsl"),
            ];
            let value = g.values.choice(
                "windowsTerminalBackend",
                &["powershell".to_string(), "wsl".to_string()],
            );
            rows.push(select_field(
                page,
                &p,
                "windowsTerminalBackend",
                spec,
                Some(reset_key::<GeneralTab>("windowsTerminalBackend")),
                &options,
                &value,
                None,
                |page: &mut GeneralTab, next, _window, cx| {
                    let next = if next == "powershell" {
                        "powershell"
                    } else {
                        "wsl"
                    };
                    save(page, "windowsTerminalBackend", json!(next), cx)
                },
                window,
                cx,
            ));
        }
        if g.values.string("windowsTerminalBackend") != "wsl" {
            rows.extend(page.powershell_row(g, cx));
        }
        if g.values.string("windowsTerminalBackend") == "wsl"
            && g.visible(s, "windowsWslDistribution")
        {
            let spec = g.spec(
                "windowsWslDistribution",
                "WSL distribution",
                "Leave blank to use an initialized WSL2 distribution, or enter its exact name from wsl.exe --list --verbose.",
            )
            .dependent();
            let value = g.values.string("windowsWslDistribution");
            rows.push(text_field(
                page,
                &p,
                "windowsWslDistribution",
                spec,
                Some(reset_key::<GeneralTab>("windowsWslDistribution")),
                &value,
                Some("Automatic"),
                Some(normalize_wsl_distribution),
                None,
                window,
                cx,
            ));
        }
    }
    rows.extend(font_rows);
    rows.extend(page.select(
        g,
        s,
        "terminalCursorStyle",
        "Cursor style",
        "Choose the cursor shape.",
        vec![
            option("Line", "bar"),
            option("Block", "block"),
            option("Underline", "underline"),
        ],
        None,
        false,
        window,
        cx,
    ));
    // No heading: it would repeat the page title (CDXC:Settings 2026-11-11 at fields/row.rs
    // `settings_section`).
    settings_section(&p, "", None, None, rows)
        .map(|section| PageBlock::section("terminal", section))
}

fn text_section(
    page: &mut GeneralTab,
    g: &GeneralCx,
    mut rows: Vec<AnyElement>,
    cx: &mut Context<GeneralTab>,
) -> Option<PageBlock> {
    let s = "terminalText";
    rows.extend(page.toggle(
        g,
        s,
        "terminalCursorStyleBlink",
        "Cursor blink",
        "Blink the terminal cursor.",
        false,
        cx,
    ));
    settings_section(&g.p, "Text and cursor", None, None, rows)
        .map(|section| PageBlock::section("terminalText", section))
}

fn width_section(
    page: &mut GeneralTab,
    g: &GeneralCx,
    window: &mut Window,
    cx: &mut Context<GeneralTab>,
) -> Option<PageBlock> {
    let s = "terminalWidth";
    let p = g.p;
    let mut rows: Vec<AnyElement> = Vec::new();
    // CDXC:Settings 2026-10-29 DECISION (cleanup Q15): Terminal width is one slider (100% is the
    // full pane, so the Full choice is gone) and Match chat a switch; Padding is one slider that
    // sets both axes.
    // CDXC:Settings 2026-11-14 DECISION (AGENTS.md; Q3110, user: "fix all these too but make sure
    // ux makes sense after fix"): Match chat width comes first and Terminal width (%) shows only
    // while it is off, since the slider does nothing while the terminal matches the chat. Before,
    // the slider came first with Match chat width as its ↳ row.
    let width_mode = g.values.string("terminalViewWidthMode");
    let width_percent = if width_mode == "full" {
        100.0
    } else {
        g.values.f64("terminalViewWidthPercent")
    };
    if g.any_visible(s, &["terminalViewWidthPercent", "terminalViewWidthMode"]) {
        let match_chat = width_mode == "match-chat";
        rows.push(toggle_field_with(
            &p,
            "terminalViewWidthMode",
            g.spec(
                "terminalViewWidthMode",
                "Match chat width",
                "Make the terminal body the same width as the chat transcript. Off, Terminal width below sets it.",
            ),
            match_chat,
            Some(reset_key::<GeneralTab>("terminalViewWidthMode")),
            move |page: &mut GeneralTab, checked, _window, cx| {
                let mode = if checked {
                    "match-chat"
                } else if width_percent >= 100.0 {
                    "full"
                } else {
                    "custom"
                };
                save(page, "terminalViewWidthMode", json!(mode), cx)
            },
            cx,
        ));
        if !match_chat {
            let spec = g
                .spec(
                    "terminalViewWidthPercent",
                    "Terminal width (%)",
                    "The centered terminal body's width. 100% uses the whole pane; panes 1070px wide or narrower always stay full-width.",
                )
                .dependent()
                .modified(
                    g.values.is_modified("terminalViewWidthPercent")
                        || g.values.is_modified("terminalViewWidthMode"),
                );
            let reset = Rc::new(
                |page: &mut GeneralTab, _window: &mut Window, cx: &mut Context<GeneralTab>| {
                    let store = page.store.clone();
                    store.update(cx, |store, cx| {
                        store.reset_setting("terminalViewWidthPercent", cx);
                        store.reset_setting("terminalViewWidthMode", cx);
                    });
                },
            );
            let saver: SliderSaver = Rc::new(
                |store: &Entity<SettingsStore>, value: f64, commit: bool, cx: &mut App| {
                    let percent = value.round().clamp(50.0, 100.0) as i64;
                    store.update(cx, |store, cx| {
                        if !commit {
                            store.update_setting_debounced(
                                "terminalViewWidthPercent",
                                json!(percent),
                                cx,
                            );
                            return;
                        }
                        let mut patch = Map::new();
                        patch.insert("terminalViewWidthPercent".to_string(), json!(percent));
                        if store.values().string("terminalViewWidthMode") != "match-chat" {
                            patch.insert(
                                "terminalViewWidthMode".to_string(),
                                json!(if percent >= 100 { "full" } else { "custom" }),
                            );
                        }
                        store.apply_patch(patch, "settings:control", cx);
                    });
                },
            );
            rows.push(slider_number_field_with(
                page,
                &p,
                spec,
                Some(reset),
                SliderBinding {
                    key: "terminalViewWidthPercent",
                    min: g.number("MIN_TERMINAL_VIEW_WIDTH_PERCENT"),
                    max: g.number("MAX_TERMINAL_VIEW_WIDTH_PERCENT"),
                    step: g.number("TERMINAL_VIEW_WIDTH_PERCENT_STEP"),
                },
                width_percent,
                saver,
                window,
                cx,
            ));
        }
    }
    if width_mode != "full" {
        rows.extend(page.toggle(g, s, "terminalWidthApplyToCommandPaneTerminals", "Use this width in the Commands pane too", "Use the same centered width for terminals in the command pane. Padding remains shared across terminal types.", true, cx));
    }
    if g.any_visible(
        s,
        &[
            "terminalPaneHorizontalPaddingPx",
            "terminalPaneVerticalPaddingPx",
        ],
    ) {
        let spec = g
            .spec(
                "terminalPaneHorizontalPaddingPx",
                "Padding",
                "Inner padding around the terminal text, on every side.",
            )
            .modified(
                g.values.is_modified("terminalPaneHorizontalPaddingPx")
                    || g.values.is_modified("terminalPaneVerticalPaddingPx"),
            );
        let reset = Rc::new(
            |page: &mut GeneralTab, _window: &mut Window, cx: &mut Context<GeneralTab>| {
                let store = page.store.clone();
                store.update(cx, |store, cx| {
                    store.reset_setting("terminalPaneHorizontalPaddingPx", cx);
                    store.reset_setting("terminalPaneVerticalPaddingPx", cx);
                });
            },
        );
        let saver: SliderSaver = Rc::new(
            |store: &Entity<SettingsStore>, value: f64, commit: bool, cx: &mut App| {
                let padding = json!(value.round() as i64);
                store.update(cx, |store, cx| {
                    for key in [
                        "terminalPaneHorizontalPaddingPx",
                        "terminalPaneVerticalPaddingPx",
                    ] {
                        if commit {
                            store.update_setting(key, padding.clone(), cx);
                        } else {
                            store.update_setting_debounced(key, padding.clone(), cx);
                        }
                    }
                });
            },
        );
        rows.push(slider_number_field_with(
            page,
            &p,
            spec,
            Some(reset),
            SliderBinding {
                key: "terminalPaneHorizontalPaddingPx",
                min: g.number("MIN_TERMINAL_PANE_PADDING_PX"),
                max: g.number("MAX_TERMINAL_PANE_PADDING_PX"),
                step: 1.0,
            },
            g.values.f64("terminalPaneHorizontalPaddingPx"),
            saver,
            window,
            cx,
        ));
    }
    settings_section(&p, "Width and padding", None, None, rows)
        .map(|section| PageBlock::section("terminalWidth", section))
}

fn behavior_section(
    page: &mut GeneralTab,
    g: &GeneralCx,
    window: &mut Window,
    cx: &mut Context<GeneralTab>,
) -> Option<PageBlock> {
    if !g.search.subsection_visible("terminalBehavior") {
        return None;
    }
    let s = "terminalBehavior";
    let catalog = settings_catalog();
    let mut rows: Vec<AnyElement> = Vec::new();
    rows.extend(page.slider(g, s, "terminalScrollbackLimitMb", "Scrollback limit", "Scrollback memory per terminal surface. Ghostty default is 10 MB and changes affect new terminals.", (1.0, 200.0, 1.0), false, window, cx));
    rows.extend(page.select(
        g,
        s,
        "terminalCopyOnSelect",
        "Copy on select",
        &catalog.text(module::SEARCH_CATALOG, "COPY_ON_SELECT_DESCRIPTION"),
        catalog.options(module::SEARCH_CATALOG, "COPY_ON_SELECT_OPTIONS"),
        None,
        false,
        window,
        cx,
    ));
    rows.extend(page.select(
        g,
        s,
        "terminalConfirmCloseSurface",
        "Confirm close",
        "Confirm before closing terminal surfaces.",
        g.options("GHOSTTY_CONFIRM_CLOSE_SURFACE_OPTIONS"),
        None,
        false,
        window,
        cx,
    ));
    rows.extend(page.toggle(
        g,
        s,
        "terminalClipboardTrimTrailingSpaces",
        "Trim trailing spaces on copy",
        "Trim trailing whitespace when copying terminal text.",
        false,
        cx,
    ));
    rows.extend(page.toggle(
        g,
        s,
        "terminalClipboardPasteProtection",
        "Paste protection",
        "Ask before pasting text Ghostty considers unsafe.",
        false,
        cx,
    ));
    rows.extend(page.toggle(
        g,
        s,
        "terminalPastePreviewableImages",
        "Paste images as preview links",
        &catalog.text(
            module::SEARCH_CATALOG,
            "PASTE_PREVIEWABLE_IMAGES_DESCRIPTION",
        ),
        false,
        cx,
    ));
    rows.extend(page.toggle(
        g,
        s,
        "terminalMouseHideWhileTyping",
        "Hide mouse while typing",
        "Hide the pointer while typing in the terminal.",
        false,
        cx,
    ));
    rows.extend(page.select(
        g,
        s,
        "terminalScrollbar",
        "Scrollbar",
        "System shows the terminal's scrollbar the way General > Power User Flags > Scrollbars says; Never hides it.",
        g.options("GHOSTTY_SCROLLBAR_OPTIONS"),
        None,
        false,
        window,
        cx,
    ));
    rows.extend(page.toggle(g, s, "clickToWakeSleepingSessions", "Keep sleeping tabs asleep until clicked", "Selecting a sleeping pane tab shows a black placeholder; click the pane body to wake the session.", false, cx));
    rows.extend(page.toggle(g, s, "showQuickModelPickerInTerminal", "Model picker in terminal view", "Show a model button in the terminal bar and open the model picker with its shortcut. Turn off to let the terminal handle that shortcut.", false, cx));
    rows.extend(page.toggle(
        g,
        s,
        "showSessionIdInTerminalPanes",
        "Show session id in the top right of each terminal pane",
        "Show the provider session id in the top-right corner of each terminal pane.",
        false,
        cx,
    ));
    if g.visible(s, "promptEditorBackend") {
        let ctrl_g = settings_catalog().hotkey_label("ctrl+g");
        rows.extend(page.select(
            g,
            s,
            "promptEditorBackend",
            &ghostex_i18n::tr_args("Editor for {key} and $EDITOR prompts", &[("key", &ctrl_g)]),
            &ghostex_i18n::tr_args("Choose which editor new terminals use when {key} asks the shell to edit prompt text.", &[("key", &ctrl_g)]),
            g.options("PROMPT_EDITOR_BACKEND_OPTIONS"),
            None,
            false,
            window,
            cx,
        ));
    }
    settings_section(
        &g.p,
        g.section_title("terminalBehavior", "Behavior"),
        None,
        None,
        rows,
    )
    .map(|section| PageBlock::section("terminalBehavior", section))
}

fn scrolling_section(
    page: &mut GeneralTab,
    g: &GeneralCx,
    window: &mut Window,
    cx: &mut Context<GeneralTab>,
) -> Option<PageBlock> {
    if !g.search.subsection_visible("terminalScrolling") {
        return None;
    }
    let s = "terminalScrolling";
    let mut rows: Vec<AnyElement> = Vec::new();
    rows.extend(page.slider(
        g,
        s,
        "terminalMouseScrollMultiplierPrecision",
        "Trackpad scroll speed",
        "Trackpads and high-resolution scroll wheels. Ghostty default is 1.",
        (0.25, 8.0, 0.25),
        false,
        window,
        cx,
    ));
    rows.extend(page.slider(
        g,
        s,
        "terminalMouseScrollMultiplierDiscrete",
        "Mouse wheel scroll speed",
        "Traditional notched mouse wheels. Ghostty default is 3.",
        (0.25, 8.0, 0.25),
        false,
        window,
        cx,
    ));
    rows.extend(page.toggle(
        g,
        s,
        "terminalScrollToBottomWhenTyping",
        "Scroll to bottom when typing",
        "Keep the prompt visible while typing.",
        false,
        cx,
    ));
    settings_section(
        &g.p,
        g.section_title("terminalScrolling", "Scrolling"),
        None,
        None,
        rows,
    )
    .map(|section| PageBlock::section("terminalScrolling", section))
}

fn commands_pane_section(
    page: &mut GeneralTab,
    g: &GeneralCx,
    mut rows: Vec<AnyElement>,
    window: &mut Window,
    cx: &mut Context<GeneralTab>,
) -> Option<PageBlock> {
    let s = "terminalCommandsPane";
    rows.extend(super::commands_pane::commands_pane_rows(
        page, g, s, window, cx,
    ));
    settings_section(&g.p, "Commands pane", None, None, rows)
        .map(|section| PageBlock::section("terminalCommandsPane", section))
}

fn config_section(g: &GeneralCx, cx: &mut Context<GeneralTab>) -> Option<PageBlock> {
    if !g.visible("terminalConfig", "ghosttySettingsActions") {
        return None;
    }
    let actions = card_inset(terminal_config_actions(&g.p, cx));
    settings_section(&g.p, "Config file", None, None, vec![actions])
        .map(|section| PageBlock::section("terminalConfig", section))
}

pub(super) fn sections(
    page: &mut GeneralTab,
    g: &GeneralCx,
    window: &mut Window,
    cx: &mut Context<GeneralTab>,
) -> Vec<PageBlock> {
    let Some(view) = page.look_rows.clone() else {
        return Vec::new();
    };
    let look = view.update(cx, |view, cx| {
        view.terminal_page_rows(g.p, g.values.clone(), &g.search, window, cx)
    });
    let font_rows = look.font.into_iter().chain(look.font_size).collect();
    [
        terminal_section(page, g, font_rows, window, cx),
        look.colours,
        text_section(page, g, look.text, cx),
        width_section(page, g, window, cx),
        behavior_section(page, g, window, cx),
        scrolling_section(page, g, window, cx),
        commands_pane_section(page, g, look.commands_pane, window, cx),
        config_section(g, cx),
    ]
    .into_iter()
    .flatten()
    .collect()
}
