//! The app's language files: gxserver downloads the one the Language setting names, checks it, and
//! hands it to the desktop and the browser build (`/api/languages`).
//!
//! Each language is the on-demand component `language-<code>` (platform `any`), sealed into the
//! app's `on-demand-resources.json` and published to the components repository by
//! .github/workflows/release-gpui-languages.yml (tooling/i18n/build-language-files.mjs). Its archive
//! holds one `strings.json`, the lines keyed by short id (packages/i18n `string_key`). It is checked
//! like every component (size, SHA-256 and Ghostex's signature, crate::components) and installed in
//! `<components>/language-<code>/<version>/any/`.
//!
//! CDXC:Languages 2026-12-03 DECISION:
//! User: "i think there strings for different langs would take space so i want to make those
//! download when selected or when updated if possible and not part of the actual app". Picks:
//! "Where the computer language files live: components repo (the existing on-demand components
//! repository, signed like CEF/code-server)", "Language row while downloading: status line",
//! "English stays built in". From the app-size page: on pick, download that one file, check it,
//! save it, switch, English until then. On an app update a language whose words changed has a new
//! version (the file is named by its contents) and downloads in the background at the first
//! start, while the old file stays in use; nothing downloads when nothing changed. Offline or
//! failed: English (or the previous version), retried at the next start and on Try again. The CLI
//! (`ghostex settings set language ja`) and the browser build use the same download, because the
//! settings watch (server/shared_settings_watch.rs) calls [`settings_read`] whoever wrote the
//! setting. Old versions are removed once a new one is in place, like old components.
//!
//! A local build (no sealed manifest) carries its own copy of the files in
//! `Web/languages/<code>/strings.json` (apps/desktop/scripts/build-macos-app.sh), used only when
//! the app has no sealed record for that language.

use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

use ghostex_i18n::{Language, FILE_NAME};
use serde_json::{json, Map, Value};

use crate::components::{self, DownloadError, SealedComponent, ANY_PLATFORM};

pub(crate) const LANGUAGES_ENDPOINT: &str = "/api/languages";

#[derive(Clone, Debug, PartialEq, Eq)]
enum Phase {
    Idle,
    Downloading { done: u64, total: u64 },
    Failed(DownloadError),
}

struct Downloads {
    phases: [Phase; 11],
}

static DOWNLOADS: Mutex<Downloads> = Mutex::new(Downloads {
    phases: [const { Phase::Idle }; 11],
});

fn downloads() -> std::sync::MutexGuard<'static, Downloads> {
    DOWNLOADS.lock().unwrap_or_else(PoisonError::into_inner)
}

fn set_phase(language: Language, phase: Phase) {
    downloads().phases[language as usize] = phase;
}

fn phase(language: Language) -> Phase {
    downloads().phases[language as usize].clone()
}

fn sealed(language: Language) -> Option<SealedComponent> {
    components::sealed_on(&language.component_name()?, ANY_PLATFORM)
}

fn version_dir(name: &str, version: &str) -> PathBuf {
    components::component_root(name)
        .join(version)
        .join(ANY_PLATFORM)
}

enum LanguageDirState {
    Intact,
    Missing,
    Damaged,
    Unreadable,
}

/// Checks a downloaded language folder: matches its recorded size/SHA-256 when a record is
/// present, or (for installs from before records existed) still parses as a JSON object.
/// Transient open/read errors return `Unreadable` rather than `Damaged` so we never delete a good
/// copy because of a short lock.
fn inspect_language_dir(dir: &std::path::Path) -> LanguageDirState {
    match components::integrity::verify_installed_dir(dir, false, true) {
        components::integrity::IntegrityOutcome::Intact => {
            if dir.join(FILE_NAME).is_file() {
                LanguageDirState::Intact
            } else {
                LanguageDirState::Damaged
            }
        }
        components::integrity::IntegrityOutcome::Damaged(_) => LanguageDirState::Damaged,
        components::integrity::IntegrityOutcome::Unreadable(_) => LanguageDirState::Unreadable,
        components::integrity::IntegrityOutcome::MissingRecord => {
            let file = dir.join(FILE_NAME);
            match components::integrity::retry_transient_io(|| std::fs::read_to_string(&file)) {
                Ok(text) => match serde_json::from_str::<Value>(&text) {
                    Ok(Value::Object(_)) => LanguageDirState::Intact,
                    _ => LanguageDirState::Damaged,
                },
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    LanguageDirState::Missing
                }
                Err(_) => LanguageDirState::Unreadable,
            }
        }
    }
}

fn language_dir_intact(dir: &std::path::Path) -> bool {
    matches!(inspect_language_dir(dir), LanguageDirState::Intact)
}

/// The file in use for `language`: the sealed version's when it is there, else the newest other
/// downloaded version (an update's new file is still on its way), else a local build's own copy.
fn installed(language: Language) -> Option<(String, PathBuf)> {
    let name = language.component_name()?;
    let sealed = sealed(language);
    if let Some(sealed) = &sealed {
        let dir = version_dir(&name, &sealed.component_version);
        if language_dir_intact(&dir) {
            return Some((sealed.component_version.clone(), dir.join(FILE_NAME)));
        }
    }
    let newest = std::fs::read_dir(components::component_root(&name))
        .ok()
        .into_iter()
        .flat_map(|entries| entries.flatten())
        .filter_map(|entry| {
            let version = entry.file_name().to_string_lossy().to_string();
            if version.starts_with('.') {
                return None;
            }
            let dir = version_dir(&name, &version);
            if !language_dir_intact(&dir) {
                return None;
            }
            let file = dir.join(FILE_NAME);
            let modified = std::fs::metadata(&file).ok()?.modified().ok()?;
            Some((modified, version, file))
        })
        .max_by_key(|(modified, ..)| *modified)
        .map(|(_, version, file)| (version, file));
    if newest.is_some() {
        return newest;
    }
    if sealed.is_some() {
        return None;
    }
    let file =
        components::file_above_executable(&format!("languages/{}/{FILE_NAME}", language.code()))?;
    let text = std::fs::read(&file).ok()?;
    let digest = <sha2::Sha256 as sha2::Digest>::digest(&text);
    Some((format!("local-{}", &hex::encode(digest)[..12]), file))
}

fn check_staging(staging: &std::path::Path) -> Result<(), String> {
    let text = std::fs::read_to_string(staging.join(FILE_NAME))
        .map_err(|_| "The language download holds no language file.".to_string())?;
    match serde_json::from_str::<Value>(&text) {
        Ok(Value::Object(_)) => Ok(()),
        _ => Err("The language download's file is unreadable.".to_string()),
    }
}

/// Makes sure `language`'s current file is here, downloading it on a thread of its own when it is
/// not. A failed download is tried again only when `retry` (Try again), at the next start, or when
/// the language changes back to it.
pub(crate) fn ensure(language: Language, retry: bool) {
    let Some(name) = language.component_name() else {
        return;
    };
    let Some(sealed) = sealed(language) else {
        let message = installed(language).is_none().then(|| {
            format!(
                "This build of Ghostex has no {} language file.",
                language.native_name()
            )
        });
        set_phase(
            language,
            message.map_or(Phase::Idle, |message| {
                Phase::Failed(DownloadError::other(message))
            }),
        );
        return;
    };
    let destination = version_dir(&name, &sealed.component_version);
    match inspect_language_dir(&destination) {
        LanguageDirState::Intact => {
            components::prune_other_versions(&name, &destination);
            set_phase(language, Phase::Idle);
            return;
        }
        LanguageDirState::Unreadable => {
            return;
        }
        LanguageDirState::Damaged => {
            components::integrity::remove_owned_install(
                &components::component_root(&name),
                &sealed.component_version,
                ANY_PLATFORM,
            );
        }
        LanguageDirState::Missing => {}
    }
    {
        let mut downloads = downloads();
        let slot = &mut downloads.phases[language as usize];
        match slot {
            Phase::Downloading { .. } => return,
            Phase::Failed(_) if !retry => return,
            _ => {}
        }
        *slot = Phase::Downloading {
            done: 0,
            total: sealed.size_bytes,
        };
    }
    std::thread::spawn(move || {
        let result = components::download_and_install(
            &sealed,
            language.native_name(),
            &destination,
            &|done, total| set_phase(language, Phase::Downloading { done, total }),
            &|| {},
            &check_staging,
        );
        match result {
            Ok(()) => {
                components::prune_other_versions(&name, &destination);
                set_phase(language, Phase::Idle);
            }
            Err(error) => {
                eprintln!("[languages] {name} {}: {error}", sealed.component_version);
                set_phase(language, Phase::Failed(error));
            }
        }
    });
}

/// The settings watch read the settings (at start, and after any change): the Language they name
/// downloads if it is not here yet. `retry` (a new download proxy) tries a failed download again.
pub(crate) fn settings_read(settings: Option<&Value>, retry: bool) {
    static LAST: Mutex<Option<Language>> = Mutex::new(None);
    let language = Language::from_setting(
        settings
            .and_then(|settings| settings.get(ghostex_i18n::SETTING_KEY))
            .and_then(Value::as_str),
    );
    // Picking a language again tries its download again; any other settings change does not.
    let picked = LAST
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .replace(language)
        != Some(language);
    ensure(language, picked || retry);
}

/// `language`'s download as the Language row shows it. `reason` (since 2026-12-10, see
/// `ghostex_gx_protocol::download_failure`) says why a failed one failed; `error` stays the raw
/// error, which a client shows only behind Details.
fn status(language: Language) -> Value {
    let installed = installed(language);
    let sealed = sealed(language);
    let (phase_name, done, total, error) = match phase(language) {
        Phase::Idle => ("idle", None, None, None),
        Phase::Downloading { done, total } => ("downloading", Some(done), Some(total), None),
        Phase::Failed(error) => ("failed", None, None, Some(error)),
    };
    let reason = error.as_ref().map(|error| error.reason.code());
    let error = error.map(|error| error.message);
    json!({
        "language": language.code(),
        "phase": phase_name,
        "doneBytes": done,
        "totalBytes": total,
        "sizeBytes": sealed.as_ref().map(|sealed| sealed.size_bytes),
        "error": error,
        "reason": reason,
        "version": installed.map(|(version, _)| version),
        "latestVersion": sealed.map(|sealed| sealed.component_version),
    })
}

fn table(language: Language) -> Result<Value, String> {
    let (version, file) = installed(language).ok_or_else(|| {
        format!(
            "The {} language file isn't downloaded yet.",
            language.native_name()
        )
    })?;
    let text = std::fs::read_to_string(&file).map_err(|error| error.to_string())?;
    let strings: Value =
        serde_json::from_str(&text).map_err(|_| "The language file is unreadable.".to_string())?;
    Ok(json!({ "language": language.code(), "version": version, "strings": strings }))
}

/// `/api/languages` `{op, language}`: `status`, `ensure` (start the download when the file is not
/// here; answers the status), `retry` (Try again) or `table` (`{language, version, strings}`).
pub(crate) fn handle_endpoint(params: &Map<String, Value>) -> Result<Value, String> {
    let code = params
        .get("language")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let language = Language::from_code(code)
        .filter(|language| *language != Language::English)
        .ok_or_else(|| format!("There is no language file for {code:?}."))?;
    match params.get("op").and_then(Value::as_str).unwrap_or("status") {
        "status" => Ok(status(language)),
        "ensure" => {
            ensure(language, false);
            Ok(status(language))
        }
        "retry" => {
            ensure(language, true);
            Ok(status(language))
        }
        "table" => table(language),
        other => Err(format!("Unknown op {other}.")),
    }
}

pub(crate) async fn handle_http(
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> crate::server::RoutedResponse {
    use axum::http::StatusCode;
    let params = crate::domain::read_domain_rpc_params(body).unwrap_or_default();
    let answer = tokio::task::spawn_blocking(move || handle_endpoint(&params))
        .await
        .unwrap_or_else(|_| Err("Reading the language file stopped.".to_string()));
    match answer {
        Ok(result) => crate::server::routed_json(
            Some(endpoint_path),
            StatusCode::OK,
            crate::protocol::rpc_success(request_id, result),
        ),
        Err(message) => crate::server::routed_json(
            Some(endpoint_path),
            StatusCode::BAD_REQUEST,
            crate::protocol::rpc_error("badRequest", message, Some(request_id)),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn half_written_or_empty_language_file_is_rejected_while_valid_pre_record_copy_stays_usable() {
        let dir = std::env::temp_dir().join(format!(
            "ghostex-lang-integrity-{}-{}",
            std::process::id(),
            components::unique()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        // Pre-15.0 valid strings.json without .ghostex-component-files.json stays usable.
        let valid = br#"{"open":"Oeffnen"}"#;
        std::fs::write(dir.join(FILE_NAME), valid).unwrap();
        assert!(language_dir_intact(&dir));

        // Pre-15.0 half-written or empty strings.json is caught as damaged.
        std::fs::write(dir.join(FILE_NAME), &valid[..valid.len() / 2]).unwrap();
        assert!(!language_dir_intact(&dir));
        std::fs::write(dir.join(FILE_NAME), b"").unwrap();
        assert!(!language_dir_intact(&dir));

        // With record written, same-size byte corruption is also caught.
        std::fs::write(dir.join(FILE_NAME), valid).unwrap();
        components::integrity::record_and_flush_staging(&dir).unwrap();
        assert!(language_dir_intact(&dir));
        let mut flipped = valid.to_vec();
        flipped[2] = b'X';
        std::fs::write(dir.join(FILE_NAME), &flipped).unwrap();
        assert!(!language_dir_intact(&dir));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
