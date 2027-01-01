use crate::data::*;
use crate::json::opt;
use crate::rows::{row, section, Section};
use crate::Platform;

/// CDXC:Settings 2026-11-18 DECISION:
/// User (Q4153, after arranging the Interface tab on a page): "let's split interface into multiple tabs also please to make each one more focused", "themes / glass / colors need to be in 1 area. text and fonts need to be in separate page for sure", "close button on the right and frame the main area and other ones like that need to be in separate place", and (Q4154's note) "under a new section in the sidebar called interface". The one `theming` section is four, one per page of the rail's Interface group: Themes (keeps the `theming` id and the `theme` tab, so old deep links and searches land there), Text & Fonts, Size & Zoom and Window & Layout. Every setting keeps its key, default and behaviour; only the page it is on changed.
/// CDXC:Settings 2026-11-19 DECISION:
/// User, on Size & Zoom's "Sidebar size" row, whose Open searched Sidebar & Sessions for "Sidebar Interface Size" and found nothing: "why not just move the settings related to size here in interface instead of linking somewhere else? pls bring settings related to each area in interface to that page". Each Interface page holds its own settings and links nowhere: Sidebar width on double-click (from Sidebar & Sessions) and Commands pane height on double-click (from Terminal) are Size & Zoom's Panel sizes; the terminal's Font weight, Bold text uses a heavier font, Line height and Letter spacing (from Terminal) are Text & Fonts' Terminal text; Terminal background, its colour and image, the image opacity and Background opacity (from Terminal) join Themes' Terminal colours; Animations and Close side panel with its last tab (from Sidebar & Sessions) and Commands pane side (from Terminal) are Window & Layout's Panels. Each lives in one place; keys, defaults and behaviour are unchanged. Chat's Transcript width and Terminal's width and padding stay with the view they shape.
/// CDXC:Settings 2026-12-27 DECISION:
/// User: "the big support we have for customizing the terminal can be a bit more hidden", then picked "one fold, for everyone": what shapes only the terminal is on Settings > Terminal (general/terminal.rs), so the terminal rows of the 2026-11-19 list above (Terminal colours, Terminal text, the terminal font size, the Commands pane's side and height) left these pages, and the Monospace font with them. Text & Fonts and Size & Zoom each keep a small link row to it, which supersedes "links nowhere" for those two.
/// Since 2026-12-28 only Themes is left of the four pages; the other three sections are on General (CDXC:Settings in layout.rs).
/// SEE-ALSO: layout.rs (`GENERAL_GROUPS`), apps/desktop/src/app/window/settings_modal/model.rs (`RailTier::Interface`).
pub(crate) fn theming() -> Section {
    let rows = vec![
            row("sidebarTheme", "Ghostex uses", "Dark shows the Dark setup, Light the Light setup, and Auto follows your computer's light or dark mode.").options(SIDEBAR_THEME_SETTING_OPTIONS),
            row("darkThemePreset", "Dark mode colour", "The colour of the sidebar and window in dark mode: one of sixteen colour squares, or the + square for a custom colour.").options(DARK_THEME_PRESET_OPTIONS),
            row("customSidebarTitlebarBackgroundTintColor", "Custom dark mode tint", "The custom dark mode colour, chosen in the colour picker the + square opens."),
            row("lightThemePreset", "Light mode colour", "The colour of the sidebar and window in light mode: one of sixteen colour squares, or the + square for a custom colour.").options(LIGHT_THEME_PRESET_OPTIONS),
            row("customSidebarTitlebarLightBackgroundTintColor", "Custom light mode tint", "The custom light mode colour, chosen in the colour picker the + square opens."),
            row("themeSidebarContrast", "Sidebar colourfulness", "How much of the theme colour shows in the sidebar, from Subtle (deeper, nearly neutral) through Vivid (lighter, more colourful) to Full, which shows the colour you picked itself. Colourfulness sets the sidebar and work area together, and how deep a custom colour is."),
            row("themeSidebarContrastLight", "Sidebar colourfulness in light mode", "How much of the theme colour shows in the sidebar, from Subtle (deeper, nearly neutral) through Vivid (lighter, more colourful) to Full, which shows the colour you picked itself. Colourfulness sets the sidebar and work area together, and how deep a custom colour is. Kept apart for the Light setup."),
            row("themeWorkAreaContrast", "Work area colourfulness", "How much of the theme colour shows in the work area (chat, terminals and views), from Subtle to Full. Colourfulness sets the sidebar and work area together."),
            row("themeWorkAreaContrastLight", "Work area colourfulness in light mode", "How much of the theme colour shows in the work area (chat, terminals and views), from Subtle to Full. Colourfulness sets the sidebar and work area together. Kept apart for the Light setup."),
            row("windowArt", "Art behind the window", "The artwork painted behind the sidebar and the work area in dark mode, with the window solid so your desktop never shows through: any artwork from Artwork in Themes, or Your image, a picture you choose. An artwork downloads the first time it shows. None goes back to Window transparency.").options(WINDOW_ART_OPTIONS),
            row("windowArtLight", "Art behind the window in light mode", "The artwork a light theme paints behind the sidebar and the work area in light mode, with the window solid. None keeps light mode as Window transparency sets it.").options(WINDOW_ART_OPTIONS),
            row("windowArtDim", "Art dimming", "How much the artwork is darkened, in percent, so text over it stays easy to read."),
            row("windowArtDimLight", "Art dimming in light mode", "How much the artwork is darkened, in percent, so text over it stays easy to read. Kept apart for the Light setup."),
            row("windowArtBlur", "Art blur", "How soft the artwork looks, in points. 0 keeps it sharp."),
            row("windowArtBlurLight", "Art blur in light mode", "How soft the artwork looks, in points. 0 keeps it sharp. Kept apart for the Light setup."),
            row("windowArtStyle", "Art style", "How the artwork is drawn behind the window: Picture (the picture itself), ASCII (characters over a soft blurred copy of it) or Dither (halftone dots). ASCII and Dither rise from the bottom of the window and fade out toward the top, and a chat's text sits on a soft panel of the theme's colour.").options(WINDOW_ART_STYLE_OPTIONS),
            row("windowArtStyleLight", "Art style in light mode", "How the artwork is drawn behind the window: Picture (the picture itself), ASCII (characters over a soft blurred copy of it) or Dither (halftone dots). ASCII and Dither rise from the bottom of the window and fade out toward the top, and a chat's text sits on a soft panel of the theme's colour. Kept apart for the Light setup.").options(WINDOW_ART_STYLE_OPTIONS),
            row("windowArtMonochrome", "Black and white art", "Draw the artwork without its own colours: a Picture in greys, ASCII characters and Dither dots in the theme's text colour. Only the artwork changes; the theme colour laid over it keeps its colour. Off draws it in its own colours."),
            row("windowArtMonochromeLight", "Black and white art in light mode", "Draw the artwork without its own colours: a Picture in greys, ASCII characters and Dither dots in the theme's text colour. Only the artwork changes; the theme colour laid over it keeps its colour. Off draws it in its own colours. Kept apart for the Light setup."),
            row("windowArtImage", "Your image for dark mode", "The picture Your image paints behind the window in dark mode, as Ghostex keeps a copy of it on this computer. Pick it with Your image… at the end of Artwork in Themes. It stays on this computer when Settings sync."),
            row("windowArtImageLight", "Your image for light mode", "The picture Your image paints behind the window in light mode, as Ghostex keeps a copy of it on this computer. It stays on this computer when Settings sync."),
            row("savedThemes", "Your themes", "Looks you saved with the Save this look card under Your themes in Themes. Each keeps its colours, artwork and transparency, so one click switches back to it. They sync with Appearance; a Your image picture stays on the computer it was picked on."),
            row("windowGlass", "Transparency", "Let your desktop show through the window, on or off in the Dark setup and the Light setup apart: Off, Dark only, Light only or Always.").options(WINDOW_GLASS_OPTIONS),
            row("windowGlassSource", "Behind the glass", "Fully transparent (everything behind the window, blurred), your wallpaper, a picture you choose, or Animated: a calm animation in your theme colours or your own video.").options(WINDOW_GLASS_SOURCE_OPTIONS),
            // CDXC:Settings 2026-10-29 DECISION (cleanup Q19): one switch keeps the light-mode picture, video, Animated
            // background and tints the same as the dark-mode ones; off shows the light-mode rows again.
            row("windowGlassSameForLightAndDark", "Light mode", "Same as dark: light mode uses the dark-mode picture, video, Animated background and tints too. Its own: pick them for light mode separately."),
            row("windowGlassImagePlacement", "Picture position", "Where the wallpaper, custom picture or your own video sits behind the glass. Stays with the desktop can trail the window while you drag it.").options(WINDOW_GLASS_IMAGE_PLACEMENT_OPTIONS),
            row("windowGlassImageDark", "Picture for dark mode", "The picture the glass blurs in dark mode when Picture shows behind the glass."),
            row("windowGlassImageLight", "Picture for light mode", "The picture the glass blurs in light mode when Picture shows behind the glass."),
            row("windowGlassVideoDark", "Your video for dark mode", "The video file the glass plays in dark mode when Animated is set to Your video."),
            row("windowGlassVideoLight", "Your video for light mode", "The video file the glass plays in light mode when Animated is set to Your video."),
            row("windowGlassVideoOnlyOnPower", "Play only when plugged in", "Pause the animation or video while your computer runs on battery. It always pauses when Ghostex is in the background."),
            row("windowGlassLiveStyleDark", "Animated background for dark mode", "The animation, or your own video, the glass shows in dark mode when Animated shows behind the glass.").options(WINDOW_GLASS_LIVE_STYLE_OPTIONS).options(&[opt("Your video", "video")]),
            row("windowGlassLiveStyleLight", "Animated background for light mode", "The animation, or your own video, the glass shows in light mode when Animated shows behind the glass.").options(WINDOW_GLASS_LIVE_STYLE_OPTIONS).options(&[opt("Your video", "video")]),
            row("windowGlassLiveSpeed", "Animated background speed", "How fast the Animated background moves, from a quarter of its pace to twice as fast."),
            row("windowGlassLiveSpeedLight", "Animated background speed in light mode", "How fast the Animated background moves, from a quarter of its pace to twice as fast. Kept apart for the Light setup."),
            row("windowGlassLiveBrightness", "Animated background brightness", "How bright the Animated background glows behind the glass. Lower keeps it a subtle glow."),
            row("windowGlassLiveBrightnessLight", "Animated background brightness in light mode", "How bright the Animated background glows behind the glass. Lower keeps it a subtle glow. Kept apart for the Light setup."),
            row("windowGlassBlurRadius", "Blur", "How soft what shows behind the window looks, in points. 0 shows it sharp. On Windows and Linux, Fully transparent uses the system blur, so this sets the wallpaper, picture and video blur; on Windows, Blur on Windows picks that system blur."),
            row("windowGlassBlurRadiusLight", "Blur in light mode", "How soft what shows behind the window looks, in points. 0 shows it sharp. On Windows and Linux, Fully transparent uses the system blur, so this sets the wallpaper, picture and video blur; on Windows, Blur on Windows picks that system blur. Kept apart for the Light setup."),
            row("windowGlassWindowsBlur", "Blur on Windows", "How Windows blurs what shows behind the window while it is Fully transparent. Windows has no blur amount to set, so pick Acrylic (Windows' own frosted blur), Plain blur (the same blur without Windows' grey frost, so the tints can go fully clear; it takes more work to draw) or Off (sharp, the fastest).").options(WINDOW_GLASS_WINDOWS_BLUR_OPTIONS),
            row("windowGlassMenuBlurRadius", "Menu blur", "How soft what shows behind menus, panels, dialogs and tooltips looks, in points. Menus, panels and dialogs blur a quarter more than this number; tooltips use it as is. 0 shows it sharp."),
            row("windowGlassMenuBlurRadiusLight", "Menu blur in light mode", "How soft what shows behind menus, panels, dialogs and tooltips looks, in points. Menus, panels and dialogs blur a quarter more than this number; tooltips use it as is. 0 shows it sharp. Kept apart for the Light setup."),
            row("windowGlassSidebarOpacityDark", "Sidebar tint in dark mode", "How much of the desktop the sidebar hides in dark mode. Lower shows more of your desktop through it."),
            row("windowGlassWorkAreaTintDark", "Work area tint in dark mode", "How much of the desktop the work area hides in dark mode, set on its own so either area can be the darker one. Lower shows more of your desktop through it."),
            row("windowGlassSidebarOpacityLight", "Sidebar tint in light mode", "How much of the desktop the sidebar hides in light mode. Lower shows more of your desktop through it."),
            row("windowGlassWorkAreaTintLight", "Work area tint in light mode", "How much of the desktop the work area hides in light mode, set on its own so either area can be the darker one. Lower shows more of your desktop through it."),
            row("sessionChatTheme", "Chat theme", "Follow the app theme by default, or override chat with Light, Dark, or System.").options(SESSION_CHAT_THEME_OPTIONS),
            row("themeRoles", "Theme colours", "Borders, dividers, text, grey text, the accent, links, cards, controls, menus, selected and hovered rows, the focus ring, your messages, the chat box, code blocks and the status colours, each set apart for dark and light mode as an opacity (4%), a step off the window colour (base+4% or base+4%/80%) or a colour (#7dd3fc), with a colour picker and an opacity slider. Your messages, the chat box, cards and the accent come first under More theme colours. Empty keeps the theme's own; Reset puts it back. Agents change them with `ghostex theme set`."),
            // CDXC:Settings 2026-12-28 DECISION:
            // User, on GitHub issue #2886: "build it somewhere in interface but bottom of power user flags pls / let him pick time in seconds as he likes like we do for unsend (same look". So it is the last row of the Power User Flags of Interface's first page, with Unsend's seconds field. It sets plain pop-ups only: Undo, Unsend and others with a time of their own keep it (`GpuiAppToast::shown_ms` in the desktop's window/toast.rs), and it is no part of a theme (`NOT_IN_A_THEME` in the desktop's user_themes.rs).
            row("popUpSeconds", "Pop-ups stay for", "How many seconds a pop-up message stays before it goes away, from 1 to 60. It stays longer while you point at it. Pop-ups with Undo keep their own time."),
    ];
    section("theming", "Themes", rows)
}

/// General's app font, and the two chat text rows of its Power User Flags (CDXC:Settings 2026-12-28 in
/// layout.rs). The section keeps its page's id, and a search for the page's name still finds it
/// (`section_search_keywords`).
pub(crate) fn text_fonts() -> Section {
    let rows = vec![
            row("sessionChatFontFamily", "App font", "Pick one of the fonts installed on this computer for the whole app: sidebar, chat, menus, dialogs and Settings, then press Apply. App default keeps Ghostex's own fonts. Terminals and code use the Monospace font."),
            row("sessionChatTextStrengthPercent", "Text strength", "How strong agents' replies and your messages read in chat, on the computer and the phone. 0% is the standard colour; 100% is full white in dark mode and full black in light mode. Muted text, links, code blocks and status colours stay as they are."),
            row("sessionChatMutedThinking", "Show thinking in grey", "Show the agent's thinking in grey, so it reads apart from the agent's replies."),
    ];
    section("textFonts", "Text and size", rows)
}

/// General's Scale and More size options (CDXC:Settings 2026-12-28 in layout.rs).
pub(crate) fn size_zoom(platform: Platform) -> Section {
    let mut rows = vec![
            // CDXC:Settings 2026-11-05 DECISION: User (issue #425): one Interface scale section with Scale and a Scale areas separately switch that reveals the Sidebar, Chat and Files sliders (Terminal's is on the Terminal page since 2026-12-27; interface_scale.rs has the full decision).
            row("interfaceScalePercent", "Scale (%)", "Scale the sidebar, every chat, files open in the Files view and the terminal text together, from 70% to 200%. Menus, dialogs, panels and headers follow it. Web pages keep their own zoom. Cmd+= and Cmd+- (Ctrl on Windows and Linux) change it from anywhere, and Cmd+0 sets 100%. Default: 100%."),
            row("interfaceScaleAreasSeparately", "Scale areas separately", "Give the sidebar, chat, Files and terminal text their own sizes instead of one Scale. Cmd+= and Cmd+- then change only the area you are in. The terminal's own size is on the Terminal page. Default: off, or on when you had already changed one of those sizes."),
            row("agentManagerZoomPercent", "Sidebar zoom (%)", "Scale the sidebar, from 50% to 200%, when Scale areas separately is on."),
            row("sessionChatZoomPercent", "Chat zoom (%)", "Scale every desktop chat, including messages and the prompt composer, from 70% to 200% in 5% steps, when Scale areas separately is on. The top bar of Flow's panes and the notifications list follow it. Cmd+= and Cmd+- in a chat change it too, and Cmd+0 sets 100%. Default: 100%."),
            row("filesZoomPercent", "Files zoom (%)", "Scale the text of a file open in the Files view (Markdown, text and code, with its line numbers) and the Changes diff, from 70% to 200% in 5% steps, when Scale areas separately is on. Cmd+= and Cmd+- (Ctrl on Windows and Linux) in an open file change it too, and Cmd+0 sets 100%. Default: 100%."),
    ];
    if platform == Platform::Linux {
        // CDXC:PlatformSupport 2026-11-08 DECISION: User (issue #503): a Linux-only Display scale row (interface_scale.rs has the full decision).
        // Last of the size rows, as Q4153 arranged it.
        rows.push(
            row("linuxDisplayScale", "Display scale", "How big the whole app is drawn: the header, menus, dialogs and web pages too. Automatic follows your desktop's display scale, also when it changes while Ghostex runs; pick a fixed one if Ghostex gets it wrong (a fixed one takes effect when Ghostex restarts). Scale applies on top. Default: Automatic.").options(crate::interface_scale::LINUX_DISPLAY_SCALE_OPTIONS),
        );
    }
    // Panel sizes, a group of its own (CDXC:Settings 2026-11-19 at [`theming`]).
    rows.push(row(
        "sidebarDefaultWidthPx",
        "Sidebar width on double-click",
        "Width restored when double-clicking the sidebar resize handle.",
    ));
    section("sizeZoom", "Text and size", rows)
}

/// The window and panel rows of General's Power User Flags (CDXC:Settings 2026-12-28 in layout.rs).
pub(crate) fn window_layout() -> Section {
    let rows = vec![
            // CDXC:AppModal 2026-11-10 DECISION in apps/desktop/src/app/window/round_close_button.rs: on macOS the close X of dialogs and toasts sits at their top left; this macOS-only row puts it back on the right.
            row("closeButtonsOnRight", "Close buttons", "Where the X that closes dialogs and pop-up messages sits: Left or Right. Left (the default) is where macOS puts a window's close button."),
            row("scrollbars", "Scrollbars", "When scrollbars show in the chat, Settings, the sidebar, Quick Access, the Beads view and terminals. System follows your computer: always when Windows' Always show scrollbars, macOS's Show scroll bars: Always or GNOME's overlay scrolling being off asks for it, and otherwise like While scrolling. Always keeps them on screen; While scrolling shows them while a list moves or the pointer is on them.").options(SCROLLBARS_OPTIONS),
            row("showActivePaneOutline", "Show active pane outline", "Show an outline around the currently focused pane."),
            row("workspaceActivePaneBorderColor", "Active pane outline colour", "Color of the outline around the currently focused pane."),
            row("workspaceActivePaneBorderColorLight", "Active pane outline colour in light mode", "Color of the outline around the currently focused pane. Kept apart for the Light setup."),
            row("panelAnimationSpeed", "Animations", "Set how fast the sidebar, the side panel, the Agents Panel and the bottom or right panel slide open and closed: Off, Slow, Normal or Fast. Off also stops the sliding in Ghostex Flow. Reduce Motion in your computer settings always turns it off.").options(PANEL_ANIMATION_SPEED_OPTIONS),
            row("sidebarCollapseAnimationDurationMs", "Fold speed", "How many milliseconds sidebar sections, groups and projects take to fold open and closed. 0 turns it off. Animations sets it too."),
            row("closeSidePanelWithLastTab", "Close side panel with its last tab", "Close the side panel when you close its last tab, instead of showing the Open a view picker."),
            row("keepPageOpenWhenOpenedOutside", "Keep the page open in Ghostex too", "When you open a page or document outside Ghostex, leave it open here as well. Off closes it here."),
    ];
    section("windowLayout", "Window & Layout", rows)
}
