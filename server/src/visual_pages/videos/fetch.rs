//! Downloads a video a page links from the web, within the size limit, so it can be converted
//! and embedded.

use std::{io::Read, path::Path, time::Duration};

/// CDXC:SessionChat 2026-12-12 DECISION:
/// User (Live pages Q1410 "limit-2min"): a linked MP4 is downloaded only up to 50 MB; a larger one is not downloaded, and the page shows its thumbnail with a Play link instead.
pub(super) const DOWNLOAD_MAX_BYTES: u64 = 50 * 1024 * 1024;
const DOWNLOAD_TIME_LIMIT: Duration = Duration::from_secs(120);

pub(super) enum Fetched {
    /// Saved to the file given.
    Saved,
    /// Larger than [`DOWNLOAD_MAX_BYTES`].
    TooLarge,
    /// The server wants a sign-in, or answered with a web page instead of the file.
    NeedsSignIn,
    /// Anything else that went wrong.
    Failed,
}

/// Downloads `url` into `to`.
pub(super) fn download(url: &str, to: &Path) -> Fetched {
    let agent = crate::http_agent::build_agent(
        crate::http_agent::config()
            .http_status_as_error(false)
            .timeout_global(Some(DOWNLOAD_TIME_LIMIT))
            .build(),
    );
    let mut response = match agent.get(url).call() {
        Ok(response) => response,
        Err(_) => return Fetched::Failed,
    };
    let status = response.status().as_u16();
    if matches!(status, 401 | 403 | 407) {
        return Fetched::NeedsSignIn;
    }
    if !(200..300).contains(&status) {
        return Fetched::Failed;
    }
    let content_type = response
        .headers()
        .get("content-type")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if content_type.starts_with("text/html") || content_type.starts_with("application/xhtml") {
        return Fetched::NeedsSignIn;
    }
    let length = response
        .headers()
        .get("content-length")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.trim().parse::<u64>().ok());
    if length.is_some_and(|length| length > DOWNLOAD_MAX_BYTES) {
        return Fetched::TooLarge;
    }
    let Ok(mut file) = std::fs::File::create(to) else {
        return Fetched::Failed;
    };
    let mut reader = response.body_mut().as_reader().take(DOWNLOAD_MAX_BYTES + 1);
    match std::io::copy(&mut reader, &mut file) {
        Ok(copied) if copied > DOWNLOAD_MAX_BYTES => Fetched::TooLarge,
        Ok(_) => Fetched::Saved,
        Err(_) => Fetched::Failed,
    }
}
