//! Why a download Ghostex makes for the owner failed (a language file, an extension), as gxserver
//! names it so every client can say it in plain words next to the setting it belongs to.
//!
//! CDXC:Languages 2026-12-10 DECISION: issue #1538 (a language pack that never arrived because
//! `NO_PROXY` named github.com left one line in a log and an English app). The user picked "build
//! the notice": a failed component download shows a short notice by the Language setting (and on
//! the Extensions page for extensions) saying it failed and why (offline, blocked, server error,
//! checksum), with Try again; the raw error only behind Details. gxserver decides the reason
//! (server/src/components/failure.rs), so the desktop, the web build and any later client read the
//! same answer.

/// The kind of failure, sent as `reason` (its [`DownloadFailureReason::code`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DownloadFailureReason {
    /// The request never reached the server: no network, the name did not resolve, nothing
    /// answered, or a proxy rule sent it somewhere it could not connect.
    Offline,
    /// It reached something that refused it: a TLS failure (a network that rewrites HTTPS) or a
    /// 401/403/407/451 answer from a proxy or firewall.
    Blocked,
    /// The server answered with an error, or the download stopped part way.
    Server,
    /// What arrived is not what this version of Ghostex sealed (size, SHA-256 or signature).
    Checksum,
    /// Anything else (the disk, unpacking).
    Other,
}

/// What a new client splits a download error message on: the plain words before it, the raw
/// error (shown only behind Details) after it. An older client shows the whole message.
pub const DOWNLOAD_FAILURE_DETAILS_MARK: &str = "\n\nDetails: ";

impl DownloadFailureReason {
    pub const fn code(self) -> &'static str {
        match self {
            Self::Offline => "offline",
            Self::Blocked => "blocked",
            Self::Server => "server",
            Self::Checksum => "checksum",
            Self::Other => "other",
        }
    }

    /// The reason `code` names; an unknown or missing one reads as [`Self::Other`].
    pub fn from_code(code: Option<&str>) -> Self {
        match code {
            Some("offline") => Self::Offline,
            Some("blocked") => Self::Blocked,
            Some("server") => Self::Server,
            Some("checksum") => Self::Checksum,
            _ => Self::Other,
        }
    }

    /// One plain sentence: why, and what to do about it (the card's second sentence).
    pub const fn sentence(self) -> &'static str {
        match self {
            Self::Offline => {
                "This computer couldn't reach the download server, so check your internet connection or Download proxy in Settings > Updates, and try again."
            }
            Self::Blocked => {
                "Something on your network blocked the download, such as a firewall or proxy, so check Download proxy in Settings > Updates and try again."
            }
            Self::Server => {
                "The download server answered with an error, which usually clears up in a few minutes."
            }
            Self::Checksum => {
                "The file that arrived didn't match what Ghostex expects, so it wasn't used; a proxy or network filter may have changed it."
            }
            Self::Other => "Open Details to see what went wrong, then try again.",
        }
    }

    /// [`Self::sentence`] where there is no Details to open.
    pub const fn sentence_without_details(self) -> &'static str {
        match self {
            Self::Other => "Check that this computer has free disk space, then try again.",
            _ => self.sentence(),
        }
    }
}

/// Splits a download error message into its plain words and its raw details (see
/// [`DOWNLOAD_FAILURE_DETAILS_MARK`]).
pub fn split_download_failure(message: &str) -> (&str, Option<&str>) {
    match message.split_once(DOWNLOAD_FAILURE_DETAILS_MARK) {
        Some((plain, details)) => (plain, Some(details)),
        None => (message, None),
    }
}
