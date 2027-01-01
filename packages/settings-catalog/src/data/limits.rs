pub const DEFAULT_CUSTOM_SIDEBAR_TITLEBAR_BACKGROUND_DARKNESS_PERCENT: f64 = 96.0;

pub const DEFAULT_CUSTOM_SIDEBAR_TITLEBAR_LIGHT_BACKGROUND_LIGHTNESS_PERCENT: f64 = 96.0;

pub const MAX_COMMANDS_PANEL_DEFAULT_HEIGHT_PX: f64 = 600.0;

/// How long a plain pop-up stays, in seconds (`popUpSeconds`), with Unsend's lowest and highest.
pub const DEFAULT_POP_UP_SECONDS: f64 = 8.0;
pub const MIN_POP_UP_SECONDS: f64 = 1.0;
pub const MAX_POP_UP_SECONDS: f64 = 60.0;

/// The Chat Status Line's text size in pixels before Chat zoom; the row's height follows it.
/// Lines in the chat box (`chatComposerMinLines`): one is the fewest and the default.
pub const DEFAULT_CHAT_COMPOSER_MIN_LINES: f64 = 1.0;
pub const MAX_CHAT_COMPOSER_MIN_LINES: f64 = 6.0;
pub const DEFAULT_CHAT_STATUS_LINE_FONT_SIZE_PX: f64 = 11.0;
pub const MIN_CHAT_STATUS_LINE_FONT_SIZE_PX: f64 = 9.0;
pub const MAX_CHAT_STATUS_LINE_FONT_SIZE_PX: f64 = 20.0;

pub const MAX_CUSTOM_SIDEBAR_TITLEBAR_BACKGROUND_DARKNESS_PERCENT: f64 = 100.0;

pub const MAX_CUSTOM_SIDEBAR_TITLEBAR_LIGHT_BACKGROUND_LIGHTNESS_PERCENT: f64 = 100.0;

pub const MAX_MARKED_HANDOVERS_HEADING_STRENGTH_PERCENT: f64 = 100.0;
pub const MAX_NOTIFICATION_SOUND_VOLUME_PERCENT: f64 = 100.0;
pub const MAX_SESSION_CHAT_TEXT_STRENGTH_PERCENT: f64 = 100.0;

pub const MAX_PROJECT_SWITCH_KEEP_ALIVE_MINUTES: f64 = 60.0;

pub const MAX_SESSION_CHAT_TRANSCRIPT_WIDTH_PERCENT: f64 = 100.0;

pub const MAX_SESSION_CHAT_ZOOM_PERCENT: f64 = 200.0;

pub const MAX_SIDEBAR_COLLAPSE_ANIMATION_DURATION_MS: f64 = 1000.0;

pub const MAX_SIDEBAR_DEFAULT_WIDTH_PX: f64 = 520.0;

pub const MAX_SIDEBAR_TOOLTIP_DELAY_MS: f64 = 2000.0;

pub const MAX_TERMINAL_PANE_PADDING_PX: f64 = 64.0;

pub const MAX_TERMINAL_VIEW_WIDTH_PERCENT: f64 = 100.0;

pub const MAX_WINDOW_GLASS_BLUR_RADIUS: f64 = 100.0;

pub const MAX_WINDOW_GLASS_LIVE_BRIGHTNESS: f64 = 100.0;

pub const MAX_WINDOW_GLASS_LIVE_SPEED: f64 = 2.0;

pub const MAX_WINDOW_GLASS_SIDEBAR_OPACITY_PERCENT: f64 = 100.0;

pub const MAX_WINDOW_GLASS_WORK_AREA_TINT_PERCENT: f64 = 100.0;

pub const MIN_COMMANDS_PANEL_DEFAULT_HEIGHT_PX: f64 = 40.0;

pub const MIN_CUSTOM_SIDEBAR_TITLEBAR_BACKGROUND_DARKNESS_PERCENT: f64 = 85.0;

pub const MIN_CUSTOM_SIDEBAR_TITLEBAR_LIGHT_BACKGROUND_LIGHTNESS_PERCENT: f64 = 60.0;

pub const MIN_MARKED_HANDOVERS_HEADING_STRENGTH_PERCENT: f64 = 0.0;
pub const MIN_NOTIFICATION_SOUND_VOLUME_PERCENT: f64 = 0.0;
pub const MIN_SESSION_CHAT_TEXT_STRENGTH_PERCENT: f64 = 0.0;

pub const MIN_PROJECT_SWITCH_KEEP_ALIVE_MINUTES: f64 = 0.0;

pub const MIN_SESSION_CHAT_TRANSCRIPT_WIDTH_PERCENT: f64 = 50.0;

/// CDXC:SessionChat 2026-09-13 DECISION:
/// User: Settings > Chat offers a default chat zoom from 70% to 200% in 5% steps.
pub const MIN_SESSION_CHAT_ZOOM_PERCENT: f64 = 70.0;

pub const MIN_SIDEBAR_COLLAPSE_ANIMATION_DURATION_MS: f64 = 0.0;

pub const MIN_SIDEBAR_DEFAULT_WIDTH_PX: f64 = 150.0;

pub const MIN_SIDEBAR_TOOLTIP_DELAY_MS: f64 = 0.0;

pub const MIN_TERMINAL_PANE_PADDING_PX: f64 = 0.0;

pub const MIN_TERMINAL_VIEW_WIDTH_PERCENT: f64 = 50.0;

pub const MIN_WINDOW_GLASS_BLUR_RADIUS: f64 = 0.0;

pub const MIN_WINDOW_GLASS_LIVE_BRIGHTNESS: f64 = 10.0;

pub const MIN_WINDOW_GLASS_LIVE_SPEED: f64 = 0.25;

/// CDXC:Theming 2026-09-26 DECISION:
/// User: "i feel we're limiting the ability of the user to set things to be more transparent even in advanced mode please fix this i want to be able to set fully opaque or transparent there as i wish". The sidebar and work area tint sliders both run the full 0-100%; this supersedes the 40% floor the sidebar tint kept for text contrast.
pub const MIN_WINDOW_GLASS_SIDEBAR_OPACITY_PERCENT: f64 = 0.0;

pub const MIN_WINDOW_GLASS_WORK_AREA_TINT_PERCENT: f64 = 0.0;

pub const MARKED_HANDOVERS_HEADING_STRENGTH_PERCENT_STEP: f64 = 10.0;
pub const NOTIFICATION_SOUND_VOLUME_PERCENT_STEP: f64 = 1.0;
pub const SESSION_CHAT_TEXT_STRENGTH_PERCENT_STEP: f64 = 10.0;

pub const SESSION_CHAT_TRANSCRIPT_WIDTH_PERCENT_STEP: f64 = 5.0;

pub const SESSION_CHAT_ZOOM_PERCENT_STEP: f64 = 5.0;

pub const SESSION_TITLE_GENERATION_PROMPT_PLACEHOLDER: &str = "<title generation prompt>";

pub const SIDEBAR_COLLAPSE_ANIMATION_DURATION_STEP_MS: f64 = 100.0;

pub const SIDEBAR_TOOLTIP_DELAY_STEP_MS: f64 = 100.0;

pub const TERMINAL_VIEW_WIDTH_PERCENT_STEP: f64 = 5.0;

/// The Agents view zoom range (`agentManagerZoomPercent`).
pub const MIN_AGENT_MANAGER_ZOOM_PERCENT: f64 = 50.0;
pub const MAX_AGENT_MANAGER_ZOOM_PERCENT: f64 = 200.0;

/// `windowArtDim`: percent black over the artwork of an art theme.
pub const MIN_WINDOW_ART_DIM: f64 = 0.0;
pub const MAX_WINDOW_ART_DIM: f64 = 90.0;
/// `windowArtBlur`: how soft the artwork is, in points.
pub const MIN_WINDOW_ART_BLUR: f64 = 0.0;
pub const MAX_WINDOW_ART_BLUR: f64 = 40.0;
