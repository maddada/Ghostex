//! The language variables the programs in Ghostex's terminals read.
//!
//! CDXC:Terminal 2026-12-26 WHY: macOS opens an app without `LANG`, and a shell without it takes
//! text for plain ASCII. The linked Ghostty library used to set `LANG` and `LANGUAGE` from the
//! system's language when the app started it. That library is gone, so the app does what
//! `ensureLocale` in Ghostty's `src/os/locale.zig` does.

use std::ffi::c_char;

use objc2_core_foundation::{
    CFArray, CFLocale, CFLocaleKey, CFRetained, CFString, kCFLocaleCountryCode,
    kCFLocaleLanguageCode,
};

/// Called on the main thread before the app starts any other.
pub(crate) fn set_language_variables() {
    if std::env::var_os("LANG").is_none_or(|language| language.is_empty())
        && let Some(locale) = system_locale()
    {
        // SAFETY: no other thread reads the environment yet.
        unsafe {
            std::env::set_var("LANG", locale);
            if let Some(languages) = preferred_languages() {
                std::env::set_var("LANGUAGE", languages);
            }
        }
    }
    if use_language(c"") {
        return;
    }
    // A `LANG` this system doesn't know: its own default, then US English.
    // SAFETY: as above.
    unsafe { std::env::remove_var("LANG") };
    if !use_language(c"") && use_language(c"en_US.UTF-8") {
        // SAFETY: as above.
        unsafe { std::env::set_var("LANG", "en_US.UTF-8") };
    }
}

/// Whether the C library took the language; `""` reads it from the environment.
fn use_language(name: &std::ffi::CStr) -> bool {
    // SAFETY: the name is a C string, and the answer is only compared with null.
    let taken: *mut c_char = unsafe { libc::setlocale(libc::LC_ALL, name.as_ptr()) };
    !taken.is_null()
}

fn system_locale() -> Option<String> {
    let locale = CFLocale::current()?;
    let part = |key: Option<&CFLocaleKey>| {
        Some(locale.value(key)?.downcast::<CFString>().ok()?.to_string())
    };
    // SAFETY: both are constants of the system's CoreFoundation.
    let (language, country) = unsafe { (kCFLocaleLanguageCode, kCFLocaleCountryCode) };
    Some(format!("{}_{}.UTF-8", part(language)?, part(country)?))
}

/// The languages picked in System Settings, most wanted first, as `LANGUAGE` lists them.
fn preferred_languages() -> Option<String> {
    let languages = CFLocale::preferred_languages()?;
    // SAFETY: CoreFoundation documents the array as one of strings.
    let languages: CFRetained<CFArray<CFString>> = unsafe { CFRetained::cast_unchecked(languages) };
    let languages = languages
        .iter()
        .map(|language| format!("{}.UTF-8", posix_language(&language.to_string())))
        .collect::<Vec<_>>();
    (!languages.is_empty()).then(|| languages.join(":"))
}

/// Apple writes `pt-BR` and `zh-Hans-CN`; the variable takes `pt_BR` and `zh_CN`.
fn posix_language(name: &str) -> String {
    let parts = name.split('-').collect::<Vec<_>>();
    match parts.as_slice() {
        ["zh", "Hans", "SG"] => "zh_SG".to_string(),
        ["zh", "Hans", ..] => "zh_CN".to_string(),
        ["zh", "Hant", region @ ("HK" | "MO")] => format!("zh_{region}"),
        ["zh", "Hant", ..] => "zh_TW".to_string(),
        [language, .., region] if region.len() < 4 => format!("{language}_{region}"),
        [language, ..] => language.to_string(),
        [] => name.to_string(),
    }
}
