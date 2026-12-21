//! Why a component download failed, so the setting it belongs to can say so (the Language row,
//! the Extensions page). The reason's words and the wire codes are
//! `ghostex_gx_protocol::download_failure`.

use std::fmt;

pub(crate) use ghostex_gx_protocol::download_failure::DownloadFailureReason;
use ghostex_gx_protocol::download_failure::DOWNLOAD_FAILURE_DETAILS_MARK;

/// A failed download: the kind, and the raw error (what the log and Details show).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DownloadError {
    pub(crate) reason: DownloadFailureReason,
    pub(crate) message: String,
}

impl DownloadError {
    pub(crate) fn new(reason: DownloadFailureReason, message: impl Into<String>) -> Self {
        Self {
            reason,
            message: message.into(),
        }
    }

    pub(crate) fn other(message: impl Into<String>) -> Self {
        Self::new(DownloadFailureReason::Other, message)
    }

    /// `Couldn't download <what>.` plus the reason's sentence, then the raw error after
    /// [`DOWNLOAD_FAILURE_DETAILS_MARK`], for an answer that carries only one message.
    pub(crate) fn plain_with_details(&self, what: &str) -> String {
        format!(
            "Couldn't download {what}. {}{DOWNLOAD_FAILURE_DETAILS_MARK}{}",
            self.reason.sentence(),
            self.message
        )
    }
}

impl fmt::Display for DownloadError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl From<DownloadError> for String {
    fn from(error: DownloadError) -> Self {
        error.message
    }
}

/// The reason a request failed before or while it was answered.
pub(crate) fn reason_for_request(error: &ureq::Error) -> DownloadFailureReason {
    use std::io::ErrorKind;
    match error {
        ureq::Error::StatusCode(401 | 403 | 407 | 451) => DownloadFailureReason::Blocked,
        ureq::Error::StatusCode(_) => DownloadFailureReason::Server,
        ureq::Error::Tls(_) | ureq::Error::Rustls(_) => DownloadFailureReason::Blocked,
        ureq::Error::ConnectProxyFailed(_) => DownloadFailureReason::Offline,
        error if crate::http_agent::never_connected(error) => DownloadFailureReason::Offline,
        ureq::Error::Io(io)
            if matches!(
                io.kind(),
                ErrorKind::ConnectionReset | ErrorKind::ConnectionAborted
            ) =>
        {
            DownloadFailureReason::Blocked
        }
        ureq::Error::Timeout(_) | ureq::Error::Io(_) => DownloadFailureReason::Server,
        _ => DownloadFailureReason::Other,
    }
}
