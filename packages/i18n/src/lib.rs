//! The app's own words in other languages: the languages Ghostex offers, the one in use, and the
//! lookup from an English string to its translation.
//!
//! A call site passes the English words it shows today; [`tr`] looks them up by their short id
//! ([`string_id`]) in the current language's file and anything without a line there stays in
//! English. Only Ghostex's own words go through [`tr`]: never agent output, chat text, file names
//! or anything else a person or an agent wrote.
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
//! Language row in Settings > General says so ("settings only", Q5830: no prompt offers a
//! language). So [`Language::from_setting`] never looks at the system.
//!
//! CDXC:Languages 2026-12-03 DECISION:
//! User: "i think there strings for different langs would take space so i want to make those
//! download when selected or when updated if possible and not part of the actual app". Their picks
//! (the app-size page): "Each translation keyed by: short id", "Where the computer language files
//! live: components repo (the existing on-demand components repository, signed like
//! CEF/code-server)", "Language row while downloading: status line", "Phone: download its language
//! too (not bundled)", and "English stays built in". So no translation is compiled in: each
//! language is the signed on-demand component `language-<code>` (one `strings.json` keyed by
//! [`string_key`]), gxserver downloads and checks it (server/src/languages.rs) and the app installs
//! it here with [`install_table`]. Until then, and for any line the file lacks, the words stay in
//! English. The readable sources stay in `locales/<code>.json` (English to translation) for the
//! translators; tooling/i18n/build-language-files.mjs turns them into the published files.
pub mod clock;
mod sent;

use std::collections::HashMap;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{PoisonError, RwLock};

pub use sent::{tr_sent, tr_sent_with};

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

    /// The on-demand component this language's file is published as (`language-de`), in the
    /// components repository and the app's sealed `on-demand-resources.json`. English has none.
    pub fn component_name(self) -> Option<String> {
        (self != Language::English).then(|| format!("{COMPONENT_PREFIX}{}", self.code()))
    }
}

/// The on-demand components holding the language files are named this plus the code.
pub const COMPONENT_PREFIX: &str = "language-";
/// The file inside a language component's archive: `{"<short id>": "<translation>"}`.
pub const FILE_NAME: &str = "strings.json";

static CURRENT: AtomicU8 = AtomicU8::new(Language::English as u8);

/// A language file in use: its version (the component version, named by the file's contents)
/// and its lines by short id.
struct Table {
    version: String,
    lines: HashMap<u32, &'static str>,
}

static TABLES: [RwLock<Option<Table>>; 11] = [const { RwLock::new(None) }; 11];

/// The language Ghostex's words show in now.
pub fn language() -> Language {
    Language::from_index(CURRENT.load(Ordering::Relaxed))
}

/// Switches the language; true when it changed (the caller redraws its windows). Its words show
/// in English until its file is installed ([`install_table`]).
pub fn set_language(language: Language) -> bool {
    CURRENT.swap(language as u8, Ordering::Relaxed) != language as u8
}

/// Switches to the language a settings object saves under [`SETTING_KEY`].
pub fn set_language_from_setting(value: Option<&str>) -> bool {
    set_language(Language::from_setting(value))
}

/// A sentence's short id: FNV-1a (32 bits) over its UTF-8 English text. The language files key
/// their lines by it (written as [`string_key`]); the phone computes the same id
/// (apps/mobile/app/src/i18n/stringId.ts) and tooling/i18n/build-language-files.mjs refuses two
/// sentences with the same one.
pub const fn string_id(english: &str) -> u32 {
    let bytes = english.as_bytes();
    let mut hash: u32 = 0x811c_9dc5;
    let mut index = 0;
    while index < bytes.len() {
        hash ^= bytes[index] as u32;
        hash = hash.wrapping_mul(0x0100_0193);
        index += 1;
    }
    hash
}

/// [`string_id`] as the language files write it: 8 lowercase hex digits (`"9f3a61c2"`).
pub fn string_key(english: &str) -> String {
    format!("{:08x}", string_id(english))
}

/// Puts a downloaded language file in use: `source` is its `strings.json`, `version` its
/// component version. Installing the version already in use changes nothing (false); a new
/// version replaces the old one, whose lines stay readable by anything still holding them.
pub fn install_table(language: Language, version: &str, source: &str) -> Result<bool, String> {
    if language == Language::English {
        return Ok(false);
    }
    if installed_version(language).as_deref() == Some(version) {
        return Ok(false);
    }
    let lines = parse(source)?;
    let mut slot = TABLES[language as usize]
        .write()
        .unwrap_or_else(PoisonError::into_inner);
    *slot = Some(Table {
        version: version.to_string(),
        lines,
    });
    Ok(true)
}

/// The version of `language`'s file in use, if one is installed.
pub fn installed_version(language: Language) -> Option<String> {
    TABLES[language as usize]
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .map(|table| table.version.clone())
}

fn parse(source: &str) -> Result<HashMap<u32, &'static str>, String> {
    let serde_json::Value::Object(map) = serde_json::from_str::<serde_json::Value>(source)
        .map_err(|error| format!("The language file is unreadable: {error}"))?
    else {
        return Err("The language file holds no lines.".to_string());
    };
    Ok(map
        .into_iter()
        .filter_map(|(key, translated)| {
            let id = u32::from_str_radix(&key, 16)
                .ok()
                .filter(|_| key.len() == 8)?;
            let translated = translated.as_str()?.trim();
            if translated.is_empty() {
                return None;
            }
            // A table lives as long as the app (a new version is a few hundred KB, once per
            // download), so `tr` hands out plain `&str`s like the English it was given.
            let translated: &'static str = Box::leak(translated.to_owned().into_boxed_str());
            Some((id, translated))
        })
        .collect())
}

/// The translation of `english` in `language`, if it has one.
pub fn lookup(language: Language, english: &str) -> Option<&'static str> {
    TABLES[language as usize]
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()?
        .lines
        .get(&string_id(english))
        .copied()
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
