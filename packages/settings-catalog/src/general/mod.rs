//! The General pages' search rows (layout.rs), one function per section.
mod browser;
mod chat;
mod first_page;
mod sidebar;
mod system;
mod terminal;
mod theme;
mod tools;

use crate::rows::Section;
use crate::Platform;

pub fn sections(platform: Platform) -> Vec<Section> {
    vec![
        first_page::general(),
        tools::file_opening(),
        tools::grok_web(),
        browser::agents(),
        browser::links(),
        browser::pages(),
        browser::web_runtime(),
        browser::sign_ins(),
        browser::profiles(),
        tools::editor(),
        system::computer_startup(),
        system::memory_guard(),
        system::auto_sleep(),
        system::power(),
        sidebar::sidebar_look(),
        sidebar::session_cards(),
        sidebar::sidebar(),
        sidebar::spaces(),
        theme::theming(),
        theme::text_fonts(),
        theme::size_zoom(platform),
        theme::window_layout(),
        chat::chat(),
        chat::chat_box(),
        chat::chat_transcript(),
        chat::marked_handovers(),
        sidebar::sidebar_tags(),
        chat::sounds(),
        terminal::terminal(platform),
        terminal::terminal_colours(),
        terminal::terminal_text(),
        terminal::terminal_width(),
        terminal::terminal_behavior(platform),
        terminal::terminal_scrolling(),
        terminal::terminal_commands_pane(),
        terminal::terminal_config(),
        tools::terminal_dev_servers(),
        system::sleeping_sessions(),
    ]
}
