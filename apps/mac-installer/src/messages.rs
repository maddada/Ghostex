//! Every message the installer shows. A title says what happened, then at most two sentences say what to do (AGENTS.md, "Card and notice wording").

pub struct Message {
    pub title: String,
    pub body: String,
    /// The first button is the default one (Return).
    pub buttons: Vec<String>,
}

fn message(title: impl Into<String>, body: impl Into<String>, buttons: &[&str]) -> Message {
    Message {
        title: title.into(),
        body: body.into(),
        buttons: buttons.iter().map(|button| button.to_string()).collect(),
    }
}

pub fn installing(version: &str) -> (String, String) {
    (
        format!("Installing Ghostex {version}"),
        "This takes a few seconds.".to_string(),
    )
}

/// `installed_for_everyone`: this account can't replace the Ghostex that is in Applications already.
pub fn needs_administrator(installed_for_everyone: bool) -> Message {
    let body = if installed_for_everyone {
        "This account can't replace the Ghostex in Applications. You can install a copy for this account only."
    } else {
        "This account can't add apps to Applications. You can install Ghostex for this account only."
    };
    message(
        "Applications is locked",
        body,
        &["Install for me only", "Cancel"],
    )
}

pub fn newer_installed(installed: &str, new: &str) -> Message {
    Message {
        title: "A newer Ghostex is installed".to_string(),
        body: format!("This computer has Ghostex {installed}. This installer has {new}."),
        buttons: vec![format!("Keep {installed}"), format!("Install {new}")],
    }
}

pub fn ghostex_is_open() -> Message {
    message(
        "Ghostex is open",
        "It closes for a moment and opens again when the new version is in place.",
        &["Close and install", "Cancel"],
    )
}

pub fn ghostex_still_open() -> Message {
    message(
        "Ghostex is still open",
        "Quit Ghostex yourself, then try again.",
        &["Try again", "Cancel"],
    )
}

pub fn not_enough_space(needed_bytes: u64) -> Message {
    message(
        "Not enough free space",
        format!(
            "Ghostex needs about {} MB. Free some space, then open the installer again.",
            needed_bytes.div_ceil(10_000_000) * 10
        ),
        &["OK", "Details"],
    )
}

pub fn download_damaged() -> Message {
    message(
        "The download is damaged",
        "Download Ghostex again, then open the new installer.",
        &["OK", "Details"],
    )
}

pub fn not_installed() -> Message {
    message(
        "Ghostex was not installed",
        "Nothing was changed on this computer. Open the installer again, and restart the computer first if it keeps happening.",
        &["OK", "Details"],
    )
}

pub fn could_not_replace() -> Message {
    message(
        "Ghostex could not be replaced",
        "Drag the old Ghostex from Applications to the Trash, then open the installer again.",
        &["OK", "Details"],
    )
}

pub fn installed_but_not_opened(folder: &str) -> Message {
    message(
        "Ghostex is installed",
        format!("macOS didn't open it. Open Ghostex from {folder}."),
        &["OK", "Details"],
    )
}

pub fn details(reason: &str) -> Message {
    message("Details", reason, &["OK"])
}
