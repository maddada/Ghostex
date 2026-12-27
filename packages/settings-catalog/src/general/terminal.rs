use crate::data::*;
use crate::hotkey_label::hotkey_words;
use crate::json::{opt, Opt};
use crate::platform_text::{
    copy_on_select_description, copy_on_select_options, paste_previewable_images_description,
};
use crate::rows::{row, section, Section};
use crate::Platform;

/// Settings > Terminal's rows in front: what a terminal is on Windows, then the font, its size and
/// the cursor. Every section below folds into Customize the terminal.
///
/// CDXC:Settings 2026-12-27 DECISION:
/// User: "the big support we have for customizing the terminal can be a bit more hidden", then picked "one fold, for everyone": everything that shapes only the terminal is on this page, from Themes (Terminal colours), Text & Fonts (the Monospace font and Terminal text), Size & Zoom (the font size and the Commands pane's height), Window & Layout (the Commands pane's side) and Extensions (Terminal shaders). The Monospace font, the font size and the cursor style stay in front; the rest are one closed fold at the bottom, "Customize the terminal" (power_user_flags.rs). Keys, defaults and saved values did not change. A row about something else as well stayed where it is: the app-wide Scrollbars, the active pane outline, the work area's colours.
/// SEE-ALSO: power_user_flags.rs (`TERMINAL_FOLD_TITLE`), terminal_look.rs (the moved keys a theme, `ghostex theme` and Sync still carry), general/theme.rs (the pages they left).
pub(crate) fn terminal(platform: Platform) -> Section {
    let mut settings = Vec::new();
    if platform == Platform::Windows {
        settings.extend([
            row("windowsTerminalBackend", "Windows environment", "PowerShell (default) runs native Windows projects and agents. WSL runs Linux projects. Changing environments prompts you to restart Ghostex.")
                .options(&[opt("PowerShell (Native)", "powershell"), opt("WSL (Linux)", "wsl")]),
            row("windowsWslDistribution", "WSL distribution", "Optional exact distro name from `wsl.exe --list --verbose`; blank uses automatic WSL2 discovery."),
            row("windowsPowerShell7", "PowerShell 7", "New terminals use PowerShell 7 when it is installed (Program Files, your user folder, the Microsoft Store or PATH) and Windows PowerShell 5.1 until then. Install PowerShell 7 runs winget for you; terminals that are already open keep their shell."),
        ]);
    }
    settings.extend([
        row("terminalFontFamily", "Monospace font", "Font family for terminals, code in the Files view, diffs, code blocks and tool output in chat. Pick an installed monospace font, or type a Ghostty font-family name, then press Apply."),
        row("terminalFontSize", "Terminal font size", "The terminal text size in points. It follows Interface > Size & Zoom > Scale until you change it here, which turns on Scale areas separately and leaves the sidebar, chat and Files at the size they have. Cmd+= and Cmd+- in a terminal change it for that terminal only until it restarts. Default: 13."),
        row("terminalCursorStyle", "Cursor style", "Choose the cursor shape.").options(&[opt("Line", "bar"), opt("Block", "block"), opt("Underline", "underline")]),
    ]);
    section("terminal", "Terminal", settings)
}

/// The terminal's colours and background (from Themes) and its shaders (from Extensions).
pub(crate) fn terminal_colours() -> Section {
    let rows = vec![
        row("terminalColorScheme", "Terminal theme", "Follow the app theme by default, or override terminals with Light, Dark, or System.").options(SESSION_CHAT_THEME_OPTIONS),
        row("terminalGhosttyTheme", "Terminal palette in dark mode", "Uses the dark theme set in Ghostex's terminal config, or Ghostex Nord when none is set.").options(GHOSTTY_THEME_SETTING_OPTIONS),
        row("terminalGhosttyLightTheme", "Terminal palette in light mode", "Uses the light theme set in Ghostex's terminal config, or Ghostex Everforest Light when none is set.").options(&ghostty_themes_without_unmanaged()),
        row("terminalBackgroundMode", "Terminal background", "Only changes the terminal panes. Black / white is pure black in dark mode and pure white in light mode.").options(&[opt("Black / white", "pure"), opt("Follow theme", "theme"), opt("Custom color", "custom")]),
        row("terminalBackgroundModeLight", "Terminal background in light mode", "Only changes the terminal panes. Black / white is pure black in dark mode and pure white in light mode. Kept apart for the Light setup.").options(&[opt("Black / white", "pure"), opt("Follow theme", "theme"), opt("Custom color", "custom")]),
        row("workspaceBackgroundColor", "Terminal background color", "Custom terminal background, painted behind terminal text in dark and light mode."),
        row("workspaceBackgroundColorLight", "Terminal background color in light mode", "Custom terminal background, painted behind terminal text in dark and light mode. Kept apart for the Light setup."),
        row("terminalBackgroundOpacity", "Terminal background opacity (%)", "How much of the work area's glass tint terminals keep while transparency is on (Interface > Themes > Transparency). 100% matches the rest of the work area; lower shows more of what is behind the window. Off while transparency is off."),
        row("terminalBackgroundImage", "Terminal background image", "Absolute path to an image drawn behind terminal panes."),
        row("terminalBackgroundImageOpacity", "Background image opacity", "Blend the background image toward the terminal background color."),
        // CDXC:Extensions 2026-12-27 WHY: a switch of Settings > Extensions > Experimental until the terminal's look became one page (CDXC:Settings 2026-12-27 at [`terminal`]). macOS only (availability.rs), off by default, same key.
        row("terminalShadersEnabled", "Terminal shaders", "Apply the shaders from Ghostex's terminal config in order. They draw the background too, so Terminal background is hidden while this is on. Tested on Apple Silicon, not yet on Intel Macs. Turn off to restore ordinary rendering in the same sessions. Off by default."),
    ];
    section("terminalColours", "Colors", rows)
}

/// How the terminal draws its text, from Text & Fonts, and the cursor's blink.
pub(crate) fn terminal_text() -> Section {
    let rows = vec![
        row("terminalFontWeight", "Font weight", "Set terminal text weight."),
        row("terminalBoldUsesHeavierFont", "Bold text uses a heavier font", "Draw bold terminal text in a heavier weight. Turn off to keep bold text at your normal font weight, so it stands out by color only. A font-style-bold or font-variation-bold line in Ghostex's terminal config takes priority."),
        row("terminalLineHeight", "Line height", "Adjust terminal row height."),
        row("terminalLetterSpacing", "Letter spacing", "Adjust spacing between glyphs."),
        row("terminalCursorStyleBlink", "Cursor blink", "Blink the terminal cursor."),
    ];
    section("terminalText", "Text and cursor", rows)
}

pub(crate) fn terminal_width() -> Section {
    let rows = vec![
        // CDXC:Settings 2026-10-29 DECISION (cleanup Q15, Q16, Q18): Background blur (Theme's Blur slider) and
        // Background Image Fit (the image always covers the pane) left this page; Show notification on
        // terminal bell moved to Notifications. Terminal width is one slider (100% is the full pane) with a
        // Match chat switch, and Padding is one slider that sets both axes.
        row(
            "terminalViewWidthMode",
            "Match chat width",
            "Use the full pane, match the chat transcript, or set an independent terminal width.",
        )
        .options(TERMINAL_VIEW_WIDTH_MODE_OPTIONS),
        row(
            "terminalViewWidthPercent",
            "Terminal width (%)",
            "Set the centered terminal body width as a percentage.",
        ),
        row(
            "terminalWidthApplyToCommandPaneTerminals",
            "Use this width in the Commands pane too",
            "Apply the narrower terminal width to command pane terminals too.",
        ),
        row(
            "terminalPaneHorizontalPaddingPx",
            "Padding",
            "Add left and right inner padding inside the terminal content area.",
        ),
        row(
            "terminalPaneVerticalPaddingPx",
            "Vertical padding (set with Padding)",
            "Add top and bottom inner padding inside the terminal content area.",
        ),
    ];
    section("terminalWidth", "Width and padding", rows)
}

/// The Commands pane: a terminal under or beside the work area.
///
/// CDXC:Settings 2026-11-11 DECISION in apps/desktop settings_modal/model.rs (`RailTier`, Q2511): the Commands pane rows moved here from Sidebar & Sessions; the pane is a terminal under or beside the work area, not part of the sidebar. Its side and height, on Window & Layout and Size & Zoom from 2026-11-19, came back on 2026-12-27 ([`terminal`]).
pub(crate) fn terminal_commands_pane() -> Section {
    let rows = vec![
        row("commandsPanelSide", "Commands pane side", "Dock the command pane below the workspace or to its right.").options(COMMANDS_PANEL_SIDE_OPTIONS),
        row("commandsPanelDefaultHeightPx", "Commands pane height on double-click", "Height used when opening the command pane and when double-clicking its top resize rail."),
        row("commandsPanelAutoMinimize", "Auto-minimize Commands pane", "Minimize the Commands pane this long after you move focus elsewhere and the pointer leaves it. Commands keep running. Off keeps the pane open."),
        row("commandsPanelAutoMinimizeDelaySeconds", "Minimize after (set with Auto-minimize Commands pane)", "How long the Commands pane stays open after focus and the pointer leave it.").num_options(COMMANDS_PANEL_AUTO_MINIMIZE_DELAY_OPTIONS),
    ];
    section("terminalCommandsPane", "Commands pane", rows)
}

/// Ghostex's own terminal config file and the Ghostty app's.
pub(crate) fn terminal_config() -> Section {
    let rows = vec![
        row("ghosttySettingsActions", "Ghostty settings actions", "Recommended terminal settings, Import from Ghostty (fonts and cursor, not the theme), the Ghostty app's config, Ghostex's own terminal config, Ghostty docs, and defaults.").options(&[opt("Open Ghostex config", "openGhostexTerminalConfigFile"), opt("Open Ghostty config", "openGhosttyConfigFile"), opt("Import from Ghostty", "importGhosttyConfig"), opt("Apply recommended", "applyRecommendedGhosttySettings"), opt("Reset to defaults", "resetGhosttySettingsToDefault"), opt("Ghostty docs", "openGhosttySettingsDocs")]),
    ];
    section("terminalConfig", "Config file", rows)
}

pub(crate) fn terminal_behavior(platform: Platform) -> Section {
    section(
        "terminalBehavior",
        "Behavior",
        vec![
            row(
                "terminalScrollbackLimitMb",
                "Scrollback limit",
                "Set scrollback memory per terminal surface.",
            ),
            row(
                "terminalCopyOnSelect",
                "Copy on select",
                copy_on_select_description(platform),
            )
            .options(copy_on_select_options(platform)),
            row(
                "terminalConfirmCloseSurface",
                "Confirm close",
                "Confirm before closing terminal surfaces.",
            )
            .options(GHOSTTY_CONFIRM_CLOSE_SURFACE_OPTIONS),
            row(
                "terminalClipboardTrimTrailingSpaces",
                "Trim trailing spaces on copy",
                "Trim trailing whitespace when copying terminal text.",
            ),
            row(
                "terminalClipboardPasteProtection",
                "Paste protection",
                "Ask before pasting text Ghostty considers unsafe.",
            ),
            row(
                "terminalPastePreviewableImages",
                "Paste images as preview links",
                paste_previewable_images_description(platform),
            ),
            row(
                "terminalMouseHideWhileTyping",
                "Hide mouse while typing",
                "Hide the pointer while typing in the terminal.",
            ),
            row(
                "terminalScrollbar",
                "Scrollbar",
                "System shows the terminal's scrollbar the way Interface > Window & Layout > Scrollbars says; Never hides it.",
            )
            .options(GHOSTTY_SCROLLBAR_OPTIONS),
            row("clickToWakeSleepingSessions", "Keep sleeping tabs asleep until clicked", "Select sleeping pane tabs without waking them until the empty pane is clicked."),
            row("showQuickModelPickerInTerminal", "Model picker in terminal view", format!("Show a model button in the terminal bar and open the model picker with its shortcut ({} by default) in agent terminal sessions. Turn off to use terminal bindings.", hotkey_words("alt+p", platform))),
            row("showSessionIdInTerminalPanes", "Show session id in terminal panes", "Show the provider session id in the top-right corner of terminal panes."),
            row("promptEditorBackend", format!("Editor for {} and $EDITOR prompts", hotkey_words("ctrl+g", platform)), format!("Choose which editor {} uses when a terminal prompt asks for $EDITOR.", hotkey_words("ctrl+g", platform))).options(PROMPT_EDITOR_BACKEND_OPTIONS),
        ],
    )
}

pub(crate) fn terminal_scrolling() -> Section {
    section(
        "terminalScrolling",
        "Scrolling",
        vec![
            row(
                "terminalMouseScrollMultiplierPrecision",
                "Trackpad scroll speed",
                "Trackpads and high-resolution scroll wheels. Ghostty default is 1.",
            ),
            row(
                "terminalMouseScrollMultiplierDiscrete",
                "Mouse wheel scroll speed",
                "Traditional notched mouse wheels. Ghostty default is 3.",
            ),
            row(
                "terminalScrollToBottomWhenTyping",
                "Scroll to bottom when typing",
                "Keep the prompt visible while typing.",
            ),
        ],
    )
}

/// `GHOSTTY_THEME_SETTING_OPTIONS` without "Use terminal config file": the light palette always names a theme.
fn ghostty_themes_without_unmanaged() -> Vec<Opt> {
    GHOSTTY_THEME_SETTING_OPTIONS
        .iter()
        .filter(|option| option.value != "__ghostex_ghostty_theme_unmanaged__")
        .copied()
        .collect()
}
