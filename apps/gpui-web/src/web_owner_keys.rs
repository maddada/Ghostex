//! The two names Settings > Permissions calls from the desktop's `ghostex_owner_keys` crate. Turning on Skip permissions asks the system for Touch ID, Windows Hello or the password first; a browser page cannot ask for either, so here the confirmation always fails with a sentence and the level stays as it was.

/// Why the confirmation did not happen.
pub(crate) enum KeyError {
    #[allow(dead_code)]
    Cancelled,
    NoPresenceInBrowser,
}

impl std::fmt::Display for KeyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            KeyError::Cancelled => f.write_str("cancelled"),
            KeyError::NoPresenceInBrowser => f.write_str(
                "a browser page can't ask for your fingerprint or password; turn it on in the app",
            ),
        }
    }
}

pub(crate) fn confirm_presence(_reason: &str) -> Result<(), KeyError> {
    Err(KeyError::NoPresenceInBrowser)
}
