//! The desktop's `gx_chat/platform.rs` for a browser page: the page's clock and `crypto`.
//!
//! `std::time::SystemTime::now()` panics on wasm32, and the OS random source a native v4 UUID reads
//! is the page's `crypto` here.

/// Milliseconds since the Unix epoch.
pub(super) fn now_millis() -> i64 {
    js_sys::Date::now() as i64
}

/// Minutes east of UTC in this browser right now. `getTimezoneOffset` counts the other way.
pub(super) fn utc_offset_minutes() -> i32 {
    -(js_sys::Date::new_0().get_timezone_offset() as i32)
}

/// Sixteen bytes from `crypto.getRandomValues`.
pub(crate) fn random_bytes() -> [u8; 16] {
    let mut bytes = [0u8; 16];
    if let Some(crypto) = web_sys::window().and_then(|window| window.crypto().ok()) {
        let _ = crypto.get_random_values_with_u8_array(&mut bytes);
    }
    bytes
}

/// `crypto.randomUUID()`.
pub(super) fn uuid_v4() -> String {
    crate::app::helpers::gpui_random_uuid_string().unwrap_or_default()
}

/// The browser version has no code colours to get ready.
pub(super) fn prepare_code(_: &ghostex_gx_chat_core::ItemsSplice) {}

/// How this browser writes dates and times, for the chat's timestamps (GitHub #1417): the page's
/// own rendering of 22 November 2000, 13:00, read back for its order, separator and clock.
pub(super) fn clock_format() -> ghostex_gx_chat_core::ClockFormat {
    use ghostex_gx_chat_core::ClockFormat;
    let sample = js_sys::Date::new_with_year_month_day_hr_min_sec(2000, 10, 22, 13, 0, 0);
    let options = js_sys::Object::new();
    for (key, value) in [
        ("year", "numeric"),
        ("month", "2-digit"),
        ("day", "2-digit"),
    ] {
        let _ = js_sys::Reflect::set(&options, &key.into(), &value.into());
    }
    let date: String = sample.to_locale_date_string("default", &options).into();
    let time: String = sample.to_locale_time_string("default").into();
    // Rendered text back into a pattern the core reads: 2000 is the year, 11 the month, 22 the day.
    let date = date
        .replace("2000", "yyyy")
        .replace("11", "MM")
        .replace("22", "dd");
    let time = if time.contains("13") {
        "HH:mm"
    } else {
        "h:mm a"
    };
    ClockFormat::from_patterns(&date, time, ClockFormat::default())
}
