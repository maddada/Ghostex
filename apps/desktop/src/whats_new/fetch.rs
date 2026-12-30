//! Files of a release, from its tag on GitHub. Every call blocks: make it off the main thread.

use std::io::Read as _;
use std::path::PathBuf;
use std::time::Duration;

use super::{Version, named};

const FILES_URL: &str = "https://raw.githubusercontent.com/maddada/Ghostex";
/// Reads them from the repository this folder (its `whats-new`) is in instead, for a release that
/// has no tag yet.
const WHATS_NEW_DIR_ENV: &str = "GHOSTEX_WHATS_NEW_DIR";
/// For what nobody waits for.
pub(super) const TIMEOUT: Duration = Duration::from_secs(30);
const CHANGELOG_MAX_BYTES: u64 = 8 * 1024 * 1024;

/// `path` in the repository as it was released with `version`; `None` if that has no such file.
pub(super) fn file(
    version: Version,
    path: &str,
    most: u64,
    timeout: Duration,
) -> Result<Option<Vec<u8>>, String> {
    if let Some(folder) = std::env::var_os(WHATS_NEW_DIR_ENV) {
        let repository = PathBuf::from(folder).join("..");
        return match std::fs::read(repository.join(path)) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.to_string()),
        };
    }
    let tls = ureq::tls::TlsConfig::builder()
        .root_certs(ureq::tls::RootCerts::PlatformVerifier)
        .build();
    let agent = ureq::Agent::new_with_config(
        ureq::Agent::config_builder()
            .timeout_global(Some(timeout))
            .tls_config(tls)
            .build(),
    );
    let url = format!("{FILES_URL}/v{}/{path}", named(version));
    let mut response = match agent.get(url).call() {
        Ok(response) => response,
        Err(ureq::Error::StatusCode(404)) => return Ok(None),
        Err(error) => return Err(error.to_string()),
    };
    let mut bytes = Vec::new();
    response
        .body_mut()
        .as_reader()
        .take(most + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() as u64 > most {
        return Err(format!("{path} is too large"));
    }
    Ok(Some(bytes))
}

/// The whole CHANGELOG.md `version` was released with.
pub(super) fn changelog(version: Version, timeout: Duration) -> Result<String, String> {
    let bytes = file(version, "CHANGELOG.md", CHANGELOG_MAX_BYTES, timeout)?
        .ok_or_else(|| format!("{} has no changelog", named(version)))?;
    let text = String::from_utf8(bytes).map_err(|error| error.to_string())?;
    Ok(text.replace("\r\n", "\n"))
}
