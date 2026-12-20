//! How the Storage page writes sizes, counts and times.

/// Disk sizes in decimal units, the way disks are sold and the system's own tools show them:
/// "9.1 GB" under ten, "143 GB" from ten up.
pub(crate) fn bytes(value: u64) -> String {
    const UNITS: [&str; 5] = ["KB", "MB", "GB", "TB", "PB"];
    if value < 1000 {
        return format!("{value} B");
    }
    let mut size = value as f64 / 1000.0;
    let mut unit = 0;
    while size >= 1000.0 && unit + 1 < UNITS.len() {
        size /= 1000.0;
        unit += 1;
    }
    if size < 10.0 {
        format!("{size:.1} {}", UNITS[unit])
    } else {
        format!("{size:.0} {}", UNITS[unit])
    }
}

/// A signed size ("Freed 58 GB"; a negative change reads as nothing freed).
pub(crate) fn freed(value: i64) -> String {
    bytes(value.max(0) as u64)
}

/// A file count: "212 files", "2.1M files".
pub(crate) fn files(value: u64) -> String {
    let count = if value >= 1_000_000 {
        format!("{:.1}M", value as f64 / 1_000_000.0)
    } else if value >= 10_000 {
        format!("{:.0}K", value as f64 / 1000.0)
    } else {
        value.to_string()
    };
    if value == 1 {
        "1 file".to_string()
    } else {
        format!("{count} files")
    }
}

/// Now, in Unix milliseconds.
pub(crate) fn now_ms() -> i64 {
    web_time::SystemTime::now()
        .duration_since(web_time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as i64)
        .unwrap_or_default()
}

/// "just now", "3 min ago", "2 h ago", "5 days ago".
pub(crate) fn ago(at_ms: i64) -> String {
    let seconds = ((now_ms() - at_ms) / 1000).max(0);
    match seconds {
        0..60 => "just now".to_string(),
        60..3600 => format!("{} min ago", seconds / 60),
        3600..86_400 => format!("{} h ago", seconds / 3600),
        _ => match seconds / 86_400 {
            1 => "1 day ago".to_string(),
            days => format!("{days} days ago"),
        },
    }
}

/// A scan's length: "14 s", "2 min".
pub(crate) fn elapsed(ms: u64) -> String {
    let seconds = ms / 1000;
    if seconds < 60 {
        format!("{} s", seconds.max(1))
    } else {
        format!("{} min", seconds / 60)
    }
}
