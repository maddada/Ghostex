//! The short name a computer's Ghostex AI and Autopilot rows read: the one picked for it, else one
//! made from its full name.
//!
//! CDXC:RemoteMachines 2026-12-05 DECISION:
//! User: "Short computer names for Ghostex AI threads too please and let the user pick those names please". Each computer's Ghostex AI row and Autopilot row read its short name and keep the full name in their tooltip. The name is picked in Settings > Devices (desktop) or beside the computer's icon (phone) and kept by that computer's gxserver (`/api/setComputerShortName`, server/src/computer_icon.rs), so every desktop, web page and phone shows the same one. Unpicked, it is the full name without a trailing " (2)", ".local" or the owner's "Name's " ("Mohamad's MacBook Pro (2)" reads "MacBook Pro"). These are not the two-letter pills of 2026-11-06 (machine_short_names.rs), which no longer show.
//! SEE-ALSO: apps/mobile/app (the phone's copy of [`default_computer_short_name`]), apps/desktop/src/app/gx_store/computer_icons.rs (where the desktop reads each computer's pick).

/// The longest short name, in characters.
pub const COMPUTER_SHORT_NAME_MAX: usize = 24;

/// A short name as typed: trimmed and cut to [`COMPUTER_SHORT_NAME_MAX`] characters.
pub fn clean_computer_short_name(value: &str) -> String {
    value
        .trim()
        .chars()
        .take(COMPUTER_SHORT_NAME_MAX)
        .collect::<String>()
        .trim_end()
        .to_string()
}

/// Drops one trailing " (N)" (macOS's name for a second computer of the same name).
fn without_number_suffix(name: &str) -> Option<&str> {
    let inner = name.strip_suffix(')')?;
    let open = inner.rfind('(')?;
    let number = &inner[open + 1..];
    (!number.is_empty() && number.chars().all(|ch| ch.is_ascii_digit()))
        .then(|| inner[..open].trim_end())
}

/// The short name a computer called `name` reads when none was picked: `name` without a trailing
/// " (2)", a trailing ".local" or a leading owner's "Name's ", or `name` itself when that would
/// leave nothing.
pub fn default_computer_short_name(name: &str) -> String {
    let full = name.trim();
    let mut short = full;
    while let Some(next) = without_number_suffix(short) {
        short = next;
    }
    if let Some(next) = short.strip_suffix(".local") {
        short = next.trim_end();
    }
    if let Some((owner, rest)) = short.split_once(' ') {
        let rest = rest.trim();
        if (owner.ends_with("'s") || owner.ends_with("\u{2019}s")) && !rest.is_empty() {
            short = rest;
        }
    }
    let short = short.trim();
    if short.is_empty() {
        full.to_string()
    } else {
        short.to_string()
    }
}

/// The short name a computer called `name` reads: `picked` when one is, else the default.
pub fn computer_short_name(name: &str, picked: Option<&str>) -> String {
    picked
        .map(clean_computer_short_name)
        .filter(|picked| !picked.is_empty())
        .unwrap_or_else(|| default_computer_short_name(name))
}
