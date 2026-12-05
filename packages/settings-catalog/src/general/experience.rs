use crate::data::LANGUAGE_OPTIONS;
use crate::json::opt;
use crate::rows::{row, section, Section};

/// The Experience page's rows: the whole app's preset, then one per area. None has a settings key:
/// each writes the settings its preset names (`crate::experience`).
pub(crate) fn experience() -> Section {
    let presets = [
        opt("Chill", "chill"),
        opt("Regular", "regular"),
        opt("Advanced", "advanced"),
        opt("Custom", "custom"),
    ];
    section(
        "experience",
        "Experience",
        vec![
            // CDXC:Languages 2026-12-03 DECISION: the user picked "A Language row in Settings" (Q5830, "settings only"): the first row of Settings > Experience, and in its search, with no prompt offering a language.
            row("language", "Language", "The language of Ghostex's own menus and settings. Chats and what agents write stay as they are. Default: English.").options(LANGUAGE_OPTIONS),
            row("experiencePreset", "Experience", "Pick how much the chat box, chat, sidebar and Settings show. Chill: minimal chat box in Auto mode, one-line status while agents work, and a clean sidebar with names only. Regular: mode picker and Maximize in the chat box, live tool calls, and full sidebar icons without extra clutter. Advanced: everything in Regular, plus last-active times on sessions and all Power User Flags in Settings. Click a card to preview before applying. Each area below follows it; change one and it says Custom.").options(&presets),
            row("experienceChatBox", "Chat box", "Chill: the field, the model, the effort, •••, attach, the mic and Send. Regular adds the mode and Maximize chat box; the terminal is in •••. Advanced adds the terminal button and the context ring.").options(&presets),
            row("experienceChat", "Chat", "Chill: Quiet View keeps the running turn as one line with its time and names only reports. Regular and Advanced: Quiet View with the last turn open.").options(&presets),
            row("experienceSessionsList", "Sessions list", "Chill is the Sidebar's Minimal preset (no project icons, times or git numbers), Regular its Recommended, Advanced its Detailed (with last-active times).").options(&presets),
        ],
    )
}
