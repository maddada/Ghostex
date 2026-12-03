//! The app's own words in other languages: the languages Ghostex offers, the one in use, and the
//! lookup from an English string to its translation.
//!
//! The English text is the key (`locales/<code>.json` maps English to the translation), so a call
//! site passes the words it shows today and anything without a translation stays in English. Only
//! Ghostex's own words go through [`tr`]: never agent output, chat text, file names or anything else
//! a person or an agent wrote.
//!
//! CDXC:Languages 2026-12-03 DECISION:
//! The user named the languages (Q3, 2026-11-28): Indonesian, Russian, Chinese (Simplified),
//! Japanese, French, German, Portuguese (Brazil), Spanish, Polish and Turkish, with no right-to-left
//! languages for now ("No rtl ui (Arabic and Hebrew no need for now) for now that's a whole other
//! can of worms"). Chats and agent output stay as they are.
//!
//! CDXC:Languages 2026-12-03 DECISION:
//! The user picked "English until you pick one" (Q5831) over following the system's language:
//! Ghostex starts in English whatever the computer's language is, and changes only when the
//! Language row in Settings > Experience says so ("settings only", Q5830: no prompt offers a
//! language). So [`Language::from_setting`] never looks at the system.
use std::collections::HashMap;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::OnceLock;

/// The settings key the language is saved under (a code from [`Language::code`]).
pub const SETTING_KEY: &str = "language";

/// A language Ghostex's own words can show in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Language {
    English = 0,
    Indonesian,
    Russian,
    ChineseSimplified,
    Japanese,
    French,
    German,
    PortugueseBrazil,
    Spanish,
    Polish,
    Turkish,
}

impl Language {
    /// English first, then the rest in the order the user named them.
    pub const ALL: [Language; 11] = [
        Language::English,
        Language::Indonesian,
        Language::Russian,
        Language::ChineseSimplified,
        Language::Japanese,
        Language::French,
        Language::German,
        Language::PortugueseBrazil,
        Language::Spanish,
        Language::Polish,
        Language::Turkish,
    ];

    /// The code saved in Settings and used for the locale file's name (BCP 47).
    pub fn code(self) -> &'static str {
        match self {
            Language::English => "en",
            Language::Indonesian => "id",
            Language::Russian => "ru",
            Language::ChineseSimplified => "zh-CN",
            Language::Japanese => "ja",
            Language::French => "fr",
            Language::German => "de",
            Language::PortugueseBrazil => "pt-BR",
            Language::Spanish => "es",
            Language::Polish => "pl",
            Language::Turkish => "tr",
        }
    }

    /// The language's name in itself, as the Language row lists it (never translated).
    pub fn native_name(self) -> &'static str {
        match self {
            Language::English => "English",
            Language::Indonesian => "Bahasa Indonesia",
            Language::Russian => "Русский",
            Language::ChineseSimplified => "简体中文",
            Language::Japanese => "日本語",
            Language::French => "Français",
            Language::German => "Deutsch",
            Language::PortugueseBrazil => "Português (Brasil)",
            Language::Spanish => "Español",
            Language::Polish => "Polski",
            Language::Turkish => "Türkçe",
        }
    }

    pub fn from_code(code: &str) -> Option<Language> {
        Language::ALL
            .into_iter()
            .find(|language| language.code().eq_ignore_ascii_case(code))
    }

    /// The saved setting's language: English when it is missing or unknown.
    pub fn from_setting(value: Option<&str>) -> Language {
        value
            .and_then(Language::from_code)
            .unwrap_or(Language::English)
    }

    fn from_index(index: u8) -> Language {
        Language::ALL
            .get(index as usize)
            .copied()
            .unwrap_or(Language::English)
    }

    /// The locale file's text (English has none: its words are the keys).
    fn source(self) -> Option<&'static str> {
        Some(match self {
            Language::English => return None,
            Language::Indonesian => include_str!("../locales/id.json"),
            Language::Russian => include_str!("../locales/ru.json"),
            Language::ChineseSimplified => include_str!("../locales/zh-CN.json"),
            Language::Japanese => include_str!("../locales/ja.json"),
            Language::French => include_str!("../locales/fr.json"),
            Language::German => include_str!("../locales/de.json"),
            Language::PortugueseBrazil => include_str!("../locales/pt-BR.json"),
            Language::Spanish => include_str!("../locales/es.json"),
            Language::Polish => include_str!("../locales/pl.json"),
            Language::Turkish => include_str!("../locales/tr.json"),
        })
    }
}

static CURRENT: AtomicU8 = AtomicU8::new(Language::English as u8);

type Table = HashMap<&'static str, &'static str>;
static TABLES: [OnceLock<Table>; 11] = [const { OnceLock::new() }; 11];

/// The language Ghostex's words show in now.
pub fn language() -> Language {
    Language::from_index(CURRENT.load(Ordering::Relaxed))
}

/// Switches the language; true when it changed (the caller redraws its windows).
pub fn set_language(language: Language) -> bool {
    CURRENT.swap(language as u8, Ordering::Relaxed) != language as u8
}

/// Switches to the language a settings object saves under [`SETTING_KEY`].
pub fn set_language_from_setting(value: Option<&str>) -> bool {
    set_language(Language::from_setting(value))
}

fn table(language: Language) -> Option<&'static Table> {
    let source = language.source()?;
    Some(TABLES[language as usize].get_or_init(|| parse(source)))
}

fn parse(source: &'static str) -> Table {
    let Ok(serde_json::Value::Object(map)) = serde_json::from_str::<serde_json::Value>(source)
    else {
        return Table::new();
    };
    map.into_iter()
        .filter_map(|(english, translated)| {
            let translated = translated.as_str()?.trim();
            if translated.is_empty() {
                return None;
            }
            let english: &'static str = Box::leak(english.into_boxed_str());
            let translated: &'static str = Box::leak(translated.to_owned().into_boxed_str());
            Some((english, translated))
        })
        .collect()
}

/// The translation of `english` in `language`, if it has one.
pub fn lookup(language: Language, english: &str) -> Option<&'static str> {
    table(language)?.get(english).copied()
}

/// `english` in the current language, or `english` itself when it has no translation.
pub fn tr(english: &str) -> &str {
    if english.is_empty() {
        return english;
    }
    let language = language();
    if language == Language::English {
        return english;
    }
    lookup(language, english).unwrap_or(english)
}

/// The current language's text for a template with `{name}` places, filled from `args`:
/// `tr_args("{count} new", &[("count", "3")])`. The template is the key, so the translation
/// keeps the same places in whatever order its language needs.
pub fn tr_args(template: &str, args: &[(&str, &str)]) -> String {
    let mut text = tr(template).to_owned();
    for (name, value) in args {
        text = text.replace(&format!("{{{name}}}"), value);
    }
    text
}

/// Whether `english` has a translation in the current language (search matches it too).
pub fn is_translated(english: &str) -> bool {
    let language = language();
    language != Language::English && lookup(language, english).is_some()
}
