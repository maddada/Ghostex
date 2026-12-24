//! Ghostex's own words in the language picked in Settings > Experience (`ghostex_i18n`).
//!
//! CDXC:Languages 2026-12-03 WHY:
//! The shared pieces that draw Ghostex's own words (Settings rows, sections, buttons and notes,
//! the modal kit's titles and buttons, menu rows, tooltips) translate what they are given, so a
//! page that passes its English words gets them translated without changing each call. Pieces
//! that show what a person or an agent wrote (chat text, session and project names, file names)
//! must never go through these: the English text is the lookup key, and a name that happened to
//! match one would change.
use gpui::SharedString;

/// `text` in the current language, or `text` itself when it has no translation.
pub(crate) fn tr_text(text: impl Into<SharedString>) -> SharedString {
    let text: SharedString = text.into();
    let text = match ghostex_i18n::language() {
        ghostex_i18n::Language::English => text,
        language => match ghostex_i18n::lookup(language, text.as_ref()) {
            Some(translated) => SharedString::new_static(translated),
            None => text,
        },
    };
    // A hotkey written in the text draws as its icons (settings-catalog key_icons.rs).
    if text.contains('+') {
        crate::hotkey_label::text_with_key_icons(&text).into()
    } else {
        text
    }
}

/// [`tr_text`] for an optional text.
pub(crate) fn tr_text_opt(text: Option<SharedString>) -> Option<SharedString> {
    text.map(tr_text)
}
