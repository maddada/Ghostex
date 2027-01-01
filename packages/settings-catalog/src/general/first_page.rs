use crate::agents_in_terminal;
use crate::data::{LANGUAGE_OPTIONS, TIME_FORMAT_OPTIONS};
use crate::json::opt;
use crate::rows::{row, section, Section};

/// The General page's rows. The page keeps the id `experience` it had while it held the levels
/// Chill, Regular and Advanced, so saved navigation and `--tab experience` keep working.
pub(crate) fn general() -> Section {
    section(
        "experience",
        "General",
        vec![
            // CDXC:Languages 2026-12-03 DECISION: the user picked "A Language row in Settings" (Q5830, "settings only"): the first row of this page, and in its search, with no prompt offering a language.
            row("language", "Language", "The language of Ghostex's own menus and settings. Chats and what agents write stay as they are. Default: English.").options(LANGUAGE_OPTIONS),
            row("timeFormat", "Time format", "How Ghostex and your agents write the time of day, on all your computers and your phone.").options(TIME_FORMAT_OPTIONS),
            row(agents_in_terminal::KEY, agents_in_terminal::QUESTION, "Daily shows everything about agents that run in a terminal: Copilot, Amp and others that only run there, Switch to Terminal-based, and their settings. Rarely and Sometimes hide it, and idle chats that run in a terminal become native chats. Terminals themselves always stay.").options(&[
                opt("Rarely", "rarely"),
                opt("Sometimes", "sometimes"),
                opt("Daily", "daily"),
            ]),
        ],
    )
}
