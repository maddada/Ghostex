use std::{fs, io::Read, io::Write, path::Path, time::Duration};

use uuid::Uuid;

use super::{
    validate_sha256, ExtensionCatalog, ExtensionCatalogSnapshot, ExtensionCatalogSource,
    ExtensionError, ExtensionResult,
};

/// CDXC:Extensions 2026-11-14 DECISION:
/// Coordinator's phase 2 brief, taking the phase 1 suggestion: sidebar extensions go in a separate catalog file that only this gxserver and newer read, so the stores of 11.7 and older (which reject the whole catalog over one entry they can't read) never see them. The extensions repo's `tooling/build-catalog.mjs` writes `catalog.json` without them and `catalog-v2.json` with every extension, both into the rolling `store` release. Until that release carries `catalog-v2.json`, the old `catalog.json` is read instead.
///
/// CDXC:Extensions 2026-11-19 DECISION:
/// Coordinator, after a review of the Work items change: an extension that draws nothing in the sidebar (Work items 0.3.1) fails `validate` in every gxserver from 11.8.0 to 11.11.0, and those read the whole catalog in one piece, so one such entry would drop `catalog-v2.json` for them and they would fall back to `catalog.json`, where Work items and Workbench vanish silently. Extensions that draw nothing are published only in `catalog-v3.json`, which this gxserver reads first; `catalog-v2.json` keeps the last version those gxservers can read, and `catalog.json` stays for 11.7 and older. `tooling/build-catalog.mjs` in the extensions repo writes all three.
///
/// CDXC:Extensions 2026-12-09 DECISION:
/// Coordinator (chat extensions, #1335): every gxserver before this one rejects a whole catalog file over one `kind: "script"` entry, so script extensions are published only in `catalog-v4.json`, which this gxserver reads first, falling back to v3, v2 and `catalog.json` while v4 is missing.
///
/// CDXC:Extensions 2026-12-30 DECISION:
/// Custom sidebar HTML pages (`sidebar.page`, `allowedHosts`, `spaces.read`, `inbox.read`, `usage.read`, `sessions.manage`) add fields to `deny_unknown_fields` manifest structs; older gxservers drop any catalog file containing them, so they publish in `catalog-v5.json`, falling back to v4, v3, v2 and `catalog.json` until v5 is published.
pub(crate) const DEFAULT_EXTENSIONS_CATALOG_URL: &str =
    "https://github.com/maddada/Ghostex-extensions/releases/download/store/catalog-v5.json";
/// The catalog of gxservers with script extensions but without custom sidebar pages (12.14 to 15.0.2).
const V4_EXTENSIONS_CATALOG_URL: &str =
    "https://github.com/maddada/Ghostex-extensions/releases/download/store/catalog-v4.json";
/// The catalog of the gxservers before script extensions (11.12 to 12.13): extensions that draw nothing.
const V3_EXTENSIONS_CATALOG_URL: &str =
    "https://github.com/maddada/Ghostex-extensions/releases/download/store/catalog-v3.json";
/// The catalog of 11.8.0 to 11.11.0: sidebar extensions, none that draws nothing.
const V2_EXTENSIONS_CATALOG_URL: &str =
    "https://github.com/maddada/Ghostex-extensions/releases/download/store/catalog-v2.json";
/// The catalog of 11.7 and older, without sidebar extensions.
const PREVIOUS_EXTENSIONS_CATALOG_URL: &str =
    "https://github.com/maddada/Ghostex-extensions/releases/download/store/catalog.json";
const CATALOG_CACHE_FILE: &str = "catalog-cache.json";
const CATALOG_LIMIT_BYTES: u64 = 16 * 1024 * 1024;

/// Where the official catalog's extensions live: `extensions/<id>` in the Ghostex-extensions repo.
const OFFICIAL_EXTENSIONS_SOURCE_BASE: &str =
    "https://github.com/maddada/Ghostex-extensions/tree/main/extensions";

/// Each entry's `sourceUrl`: kept when it is an https address, dropped otherwise, and, for the
/// official repository's catalogs, the extension's folder there when the catalog has none.
///
/// CDXC:Extensions 2026-11-14 DECISION:
/// User: "for all community extensions we have to have a small github logo on their card that takes you to their folder in the github repo for ghostex-extensions". build-catalog.mjs writes `sourceUrl`; the published catalogs built before it get the same address here, so every Community card links its folder as soon as this Ghostex runs. A catalog from another address (GHOSTEX_EXTENSIONS_CATALOG_URL) gets a link only when it says where its source is.
fn fill_source_urls(catalog: &mut super::ExtensionCatalog, url: &str) {
    let official = url == DEFAULT_EXTENSIONS_CATALOG_URL
        || url == V4_EXTENSIONS_CATALOG_URL
        || url == V3_EXTENSIONS_CATALOG_URL
        || url == V2_EXTENSIONS_CATALOG_URL
        || url == PREVIOUS_EXTENSIONS_CATALOG_URL;
    for entry in &mut catalog.extensions {
        entry.source_url = entry
            .source_url
            .take()
            .filter(|source| url::Url::parse(source).is_ok_and(|parsed| parsed.scheme() == "https"))
            .or_else(|| {
                official
                    .then(|| format!("{OFFICIAL_EXTENSIONS_SOURCE_BASE}/{}", entry.manifest.name))
            });
    }
}

/// Official extensions taken out of the Store: an installed copy is uninstalled when gxserver
/// starts (its payload, Settings entry, panels, skill and data go), so none is left behind.
///
/// CDXC:Workarea 2026-09-22 DECISION:
/// User: remove the original Storybook extension and keep only the built-in view.
///
/// CDXC:Extensions 2026-11-19 DECISION:
/// User, after the Git extension's modal got stuck on screen: "anyways we dont need it". The Git
/// extension leaves the Store; the header's Commit/Git popover is Ghostex's own and stays.
///
/// CDXC:Extensions 2026-11-27 DECISION:
/// User, of the Claude Usage Community extension (Q5223): "let's remove this extesnion and it's
/// code, same for codex one, not needed, they just login with claude to get this to work without
/// needing the extension". Claude Usage and Codex Usage leave the Store and their source leaves
/// the Ghostex-extensions repo; an installed copy is uninstalled quietly at start (its pinned
/// header badge and popup go with it), so nobody who had one sees an error. The usage meters a
/// Claude or Codex sign-in gives (Settings > Accounts, the sidebar meter, the usage popup) are
/// Ghostex's own and stay.
///
/// CDXC:Canvas 2026-11-27 DECISION:
/// User (canvas page Q1 A): "a built-in Canvas view" replaces the Community Canvas extension,
/// which "leaves the catalog, the way Storybook did". It is not in this list: an installed copy
/// is removed only after its boards are written out as drawings (canvas_migration.rs), and keeps
/// working until then. The Store and installs drop it through `is_canvas_extension`.
///
/// CDXC:Extensions 2026-12-09 DECISION:
/// User (#1335): the `chat-bar` placement is retired and its code removed. Session Scratchpad was the only chat-bar extension and leaves the Store and the extensions repo with it.
pub(crate) const RETIRED_OFFICIAL_EXTENSIONS: [&str; 5] = [
    "storybook",
    "git",
    "claude-usage",
    "codex-usage",
    "session-scratchpad",
];

/// Whether the extension `id` by `author` is one of [`RETIRED_OFFICIAL_EXTENSIONS`]: Storybook
/// whoever made it (as before), the others only as Ghostex published them, so a user's own
/// extension that happens to use the id is left alone.
pub(crate) fn is_retired_official_extension(id: &str, author: &str) -> bool {
    id == "storybook" || (RETIRED_OFFICIAL_EXTENSIONS.contains(&id) && author.trim() == "Ghostex")
}

pub(crate) fn catalog_url() -> String {
    std::env::var("GHOSTEX_EXTENSIONS_CATALOG_URL")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| DEFAULT_EXTENSIONS_CATALOG_URL.to_string())
}

pub(crate) fn fetch_catalog(extensions_dir: &Path) -> ExtensionResult<ExtensionCatalogSnapshot> {
    let mut url = catalog_url();
    let mut fetched = fetch_remote_catalog(&url);
    // The official address falls back catalog by catalog, newest first, until one can be read.
    if url == DEFAULT_EXTENSIONS_CATALOG_URL {
        for older in [
            V4_EXTENSIONS_CATALOG_URL,
            V3_EXTENSIONS_CATALOG_URL,
            V2_EXTENSIONS_CATALOG_URL,
            PREVIOUS_EXTENSIONS_CATALOG_URL,
        ] {
            if fetched.is_ok() {
                break;
            }
            url = older.to_string();
            fetched = fetch_remote_catalog(&url);
        }
    }
    match fetched {
        Ok(mut catalog) => {
            fill_source_urls(&mut catalog, &url);
            write_catalog_cache(extensions_dir, &catalog)?;
            Ok(ExtensionCatalogSnapshot {
                catalog,
                source: ExtensionCatalogSource::Remote,
                url,
            })
        }
        Err(remote_error) => {
            let cache_path = extensions_dir.join(CATALOG_CACHE_FILE);
            let bytes = fs::read(&cache_path).map_err(|cache_error| {
                ExtensionError::internal(format!(
                    "Could not fetch extension catalog from {url}: {remote_error}. No last-good cache was available at {}: {cache_error}",
                    cache_path.display()
                ))
            })?;
            let mut catalog = parse_catalog(&bytes).map_err(|cache_error| {
                ExtensionError::internal(format!(
                    "Could not fetch extension catalog from {url}: {remote_error}. The last-good cache at {} is invalid: {cache_error}",
                    cache_path.display()
                ))
            })?;
            fill_source_urls(&mut catalog, &url);
            Ok(ExtensionCatalogSnapshot {
                catalog,
                source: ExtensionCatalogSource::Cache,
                url,
            })
        }
    }
}

/// What the last [`fetch_catalog`] that worked brought, without asking the network.
pub(crate) fn cached_catalog(extensions_dir: &Path) -> ExtensionResult<ExtensionCatalogSnapshot> {
    let bytes = fs::read(extensions_dir.join(CATALOG_CACHE_FILE)).map_err(|error| {
        ExtensionError::not_found(format!("No extension catalog was read yet: {error}"))
    })?;
    let mut catalog = parse_catalog(&bytes)?;
    let url = catalog_url();
    fill_source_urls(&mut catalog, &url);
    Ok(ExtensionCatalogSnapshot {
        catalog,
        source: ExtensionCatalogSource::Cache,
        url,
    })
}

pub(crate) fn catalog_zip_url(catalog_url: &str, zip_path: &str) -> ExtensionResult<String> {
    let zip_path = Path::new(zip_path);
    if zip_path.as_os_str().is_empty()
        || zip_path.is_absolute()
        || zip_path.components().any(|component| {
            matches!(
                component,
                std::path::Component::ParentDir
                    | std::path::Component::RootDir
                    | std::path::Component::Prefix(_)
            )
        })
    {
        return Err(ExtensionError::bad_request(
            "Extension catalog zip path must stay inside the catalog release.",
        ));
    }
    let base = url::Url::parse(catalog_url).map_err(|error| {
        ExtensionError::bad_request(format!("Invalid extension catalog URL: {error}"))
    })?;
    let zip_path = zip_path.to_str().ok_or_else(|| {
        ExtensionError::bad_request("Extension catalog zip path is not valid UTF-8.")
    })?;
    let resolved = base.join(zip_path).map_err(|error| {
        ExtensionError::bad_request(format!("Invalid extension zip URL: {error}"))
    })?;
    if !matches!(resolved.scheme(), "http" | "https") {
        return Err(ExtensionError::bad_request(
            "Extension zip URL must use HTTP or HTTPS.",
        ));
    }
    Ok(resolved.to_string())
}

fn fetch_remote_catalog(url: &str) -> ExtensionResult<ExtensionCatalog> {
    let parsed = url::Url::parse(url)
        .map_err(|error| ExtensionError::bad_request(format!("Invalid catalog URL: {error}")))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(ExtensionError::bad_request(
            "Extension catalog URL must use HTTP or HTTPS.",
        ));
    }
    let response = crate::http_agent::agent()
        .get(url)
        .config()
        .timeout_global(Some(Duration::from_secs(30)))
        .build()
        .call()
        .map_err(|error| {
            ExtensionError::internal(format!("Extension catalog request failed: {error}"))
        })?;
    let mut reader = response
        .into_body()
        .into_reader()
        .take(CATALOG_LIMIT_BYTES + 1);
    let mut bytes = Vec::new();
    reader.read_to_end(&mut bytes).map_err(|error| {
        ExtensionError::internal(format!(
            "Could not read extension catalog response: {error}"
        ))
    })?;
    if bytes.len() as u64 > CATALOG_LIMIT_BYTES {
        return Err(ExtensionError::bad_request(format!(
            "Extension catalog exceeds the {} byte limit.",
            CATALOG_LIMIT_BYTES
        )));
    }
    parse_catalog(&bytes)
}

/// CDXC:Extensions 2026-11-14 WHY:
/// The catalog used to be read in one piece, so one entry this build could not read (a newer `kind` such as `sidebar`, a newer permission) made the whole store fail. Entries are now read one by one and an unreadable one is left out, and (2026-11-19) so is one that reads but fails `validate`, and (2026-12-09) one with a bad sha256 or missing store metadata, or a repeated id: no single entry fails the catalog. gxservers up to 11.7 still read the catalog in one piece, so a `kind: "sidebar"` entry must not reach the catalog they fetch until those are gone (Ghostex-extensions `tooling/build-catalog.mjs`).
fn parse_catalog(bytes: &[u8]) -> ExtensionResult<ExtensionCatalog> {
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct RawCatalog {
        schema_version: u64,
        published_at: String,
        extensions: Vec<serde_json::Value>,
    }
    let raw: RawCatalog = serde_json::from_slice(bytes).map_err(|error| {
        ExtensionError::bad_request(format!("Extension catalog is not valid JSON: {error}"))
    })?;
    if raw.schema_version != 1 {
        return Err(ExtensionError::bad_request(format!(
            "Unsupported extension catalog schema version {}.",
            raw.schema_version
        )));
    }
    let mut catalog = ExtensionCatalog {
        schema_version: raw.schema_version,
        published_at: raw.published_at,
        extensions: raw
            .extensions
            .into_iter()
            .filter_map(|entry| serde_json::from_value(entry).ok())
            .collect(),
    };
    // An entry that reads but fails `validate` (a manifest shape a newer catalog uses) is left out
    // like one that does not read, so it never fails the whole catalog.
    catalog
        .extensions
        .retain(|entry| entry.manifest.validate(None, None).is_ok());
    // An entry with a bad hash or missing store metadata is left out too (2026-12-09), so no
    // single entry fails the file; a repeated id keeps the first entry.
    let mut ids = std::collections::BTreeSet::new();
    catalog.extensions.retain(|entry| {
        validate_sha256(&entry.sha256).is_ok()
            && !entry.zip.trim().is_empty()
            && !entry.readme.trim().is_empty()
            && !entry.changelog.trim().is_empty()
            && ids.insert(entry.manifest.name.clone())
    });
    catalog.extensions.retain(|entry| {
        !is_retired_official_extension(&entry.manifest.name, &entry.manifest.author)
            && !super::canvas_migration::is_canvas_extension(
                &entry.manifest.name,
                &entry.manifest.author,
            )
    });
    Ok(catalog)
}

fn write_catalog_cache(extensions_dir: &Path, catalog: &ExtensionCatalog) -> ExtensionResult<()> {
    fs::create_dir_all(extensions_dir).map_err(|error| {
        ExtensionError::internal(format!(
            "Could not create extensions directory {}: {error}",
            extensions_dir.display()
        ))
    })?;
    let bytes = serde_json::to_vec_pretty(catalog).map_err(|error| {
        ExtensionError::internal(format!(
            "Could not serialize extension catalog cache: {error}"
        ))
    })?;
    let destination = extensions_dir.join(CATALOG_CACHE_FILE);
    let temp_path = extensions_dir.join(format!(".catalog-cache-{}.tmp", Uuid::new_v4()));
    let write_result = (|| -> std::io::Result<()> {
        let mut file = fs::File::create(&temp_path)?;
        file.write_all(&bytes)?;
        file.write_all(b"\n")?;
        file.sync_all()?;
        fs::rename(&temp_path, &destination)
    })();
    if let Err(error) = write_result {
        let _ = fs::remove_file(&temp_path);
        return Err(ExtensionError::internal(format!(
            "Could not write extension catalog cache {}: {error}",
            destination.display()
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{cached_catalog, parse_catalog, write_catalog_cache};
    use serde_json::json;

    fn entry(manifest: serde_json::Value) -> serde_json::Value {
        let mut entry = manifest;
        entry.as_object_mut().unwrap().extend(
            json!({
                "zip": "x.zip",
                "sha256": "0".repeat(64),
                "readme": "# x",
                "changelog": "# x",
            })
            .as_object()
            .unwrap()
            .clone(),
        );
        entry
    }

    /// One entry that fails `validate` is left out; the catalog and its other entries stay.
    #[test]
    fn an_entry_that_fails_validate_is_left_out() {
        let good = json!({
            "name": "good", "title": "Good", "description": "Good.", "version": "1.0.0",
            "author": "A", "icon": "icon.svg", "categories": ["Productivity"],
            "kind": "sidebar", "sidebar": { "mode": { "title": "Good" } },
        });
        let bad = json!({
            "name": "bad", "title": "Bad", "description": "Bad.", "version": "1.0.0",
            "author": "A", "icon": "icon.svg", "categories": ["Productivity"],
            "kind": "sidebar",
        });
        let bytes = serde_json::to_vec(&json!({
            "schemaVersion": 1,
            "publishedAt": "2026-11-19T00:00:00Z",
            "extensions": [entry(good), entry(bad)],
        }))
        .unwrap();
        let catalog = parse_catalog(&bytes).unwrap();
        let names: Vec<_> = catalog
            .extensions
            .iter()
            .map(|e| e.manifest.name.as_str())
            .collect();
        assert_eq!(names, ["good"]);
    }

    #[test]
    fn the_last_catalog_is_known_without_the_network() {
        let dir = std::env::temp_dir().join(format!("ghostex-catalog-{}", uuid::Uuid::new_v4()));
        assert!(cached_catalog(&dir).is_err());
        let mut featured = entry(json!({
            "name": "good", "title": "Good", "description": "Good.", "version": "1.0.0",
            "author": "A", "icon": "icon.svg", "categories": ["Productivity"],
            "kind": "sidebar", "sidebar": { "mode": { "title": "Good" } },
        }));
        featured["featured"] = json!(1);
        let bytes = serde_json::to_vec(&json!({
            "schemaVersion": 1,
            "publishedAt": "2026-11-19T00:00:00Z",
            "extensions": [featured],
        }))
        .unwrap();
        write_catalog_cache(&dir, &parse_catalog(&bytes).unwrap()).unwrap();
        let known = cached_catalog(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(known.unwrap().catalog.extensions[0].featured, Some(1));
    }
}
