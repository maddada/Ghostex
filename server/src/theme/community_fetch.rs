//! The community themes catalog and its pictures: fetched from the Ghostex extensions repository's
//! `store` release, checked, and kept on disk.
//!
//! CDXC:Theming 2026-11-29 DECISION:
//! User, on the community themes page: community themes are "a new entry kind 'theme' in a new catalog file (older Ghostex never sees it)", their "artwork and picture are checked against the entry hash like any extension download", and merged themes "show on everyone's next catalog refresh, with no app update". The catalog is `catalog-themes.json` beside the extension catalogs, which no extension store reads. Each entry carries its settings in the catalog itself and names its picture and its artwork as files of the same release with their SHA-256 and size; a file is streamed to a temporary name, refused when it is longer than the catalog says or its hash differs, read as a picture, and only then moved into place, and a kept file is hashed again each time it is handed out. The last catalog that read is kept for when GitHub can't be reached. `GHOSTEX_COMMUNITY_THEMES_CATALOG_URL` points the catalog somewhere else (a test server's local files).
//! SEE-ALSO: community_rules.rs (what an entry may set), community.rs (list and apply), Ghostex-extensions `tooling/build-catalog.mjs` (writes the catalog), server/src/extensions/catalog.rs (the extension catalogs).

use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{Map, Value};
use sha2::{Digest as _, Sha256};

use super::community_rules;

const DEFAULT_CATALOG_URL: &str =
    "https://github.com/maddada/Ghostex-extensions/releases/download/store/catalog-themes.json";
const CATALOG_CACHE_FILE: &str = "themes-catalog-cache.json";
const CATALOG_LIMIT_BYTES: u64 = 4 * 1024 * 1024;
const MAX_THEMES: usize = 2000;
/// How long a fetched catalog answers before the next call fetches it again.
const CATALOG_FRESH_FOR: Duration = Duration::from_secs(60 * 60);

/// The largest card picture and artwork a catalog entry may name (Ghostex-extensions
/// `tooling/validate-themes.mjs` holds submissions to the same sizes).
const MAX_PREVIEW_BYTES: u64 = 512 * 1024;
const MAX_ARTWORK_BYTES: u64 = 4 * 1024 * 1024;
/// The longest side of a card picture and of an artwork, in pixels.
const MAX_PREVIEW_SIDE: u32 = 4096;
const MAX_ARTWORK_SIDE: u32 = 16_384;

/// Why the catalog or one of its files is not here.
#[derive(Debug)]
pub(crate) enum FetchError {
    /// GitHub could not be reached (and nothing usable is kept).
    Offline(String),
    /// What arrived was refused: not the catalog's file, not a picture, not a catalog.
    Refused(String),
}

/// One file of a theme in the catalog's release.
#[derive(Clone, Debug)]
pub(crate) struct ThemeFile {
    /// The file's name in the release, beside the catalog.
    pub(crate) file: String,
    pub(crate) sha256: String,
    pub(crate) size_bytes: u64,
}

/// Which of a theme's files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FileKind {
    Preview,
    Artwork,
}

/// One community theme as the catalog lists it, already checked.
#[derive(Clone, Debug)]
pub(crate) struct CommunityTheme {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) description: String,
    pub(crate) author: String,
    pub(crate) version: String,
    pub(crate) credits: Option<String>,
    pub(crate) source_url: Option<String>,
    pub(crate) dark: bool,
    /// Its settings, as `ghostex theme set` takes them.
    pub(crate) settings: Vec<(String, String)>,
    pub(crate) preview: ThemeFile,
    pub(crate) artwork: Option<ThemeFile>,
}

/// The catalog as it was last read.
#[derive(Clone, Debug)]
pub(crate) struct Catalog {
    pub(crate) published_at: String,
    pub(crate) themes: Vec<CommunityTheme>,
    /// The address it was fetched from; its files are beside it.
    pub(crate) url: String,
    /// Fetched now, or the kept copy because GitHub could not be reached.
    pub(crate) from_cache: bool,
}

pub(crate) fn catalog_url() -> String {
    std::env::var("GHOSTEX_COMMUNITY_THEMES_CATALOG_URL")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| DEFAULT_CATALOG_URL.to_string())
}

/// Where the catalog's pictures are kept: `<id>-<first 8 of the hash>-<preview|artwork>.<format>`,
/// so a changed file is a new one.
fn files_dir() -> PathBuf {
    super::art::art_dir().join("community")
}

fn one_line(value: Option<&Value>, max_chars: usize) -> Option<String> {
    let text = value?.as_str()?.trim();
    (!text.is_empty() && text.chars().count() <= max_chars && !text.chars().any(char::is_control))
        .then(|| text.to_string())
}

fn is_theme_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 60
        && !id.starts_with('-')
        && !id.ends_with('-')
        && !id.contains("--")
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// A picture's file name in the release: one plain name, no folder.
fn is_release_file_name(name: &str) -> bool {
    let lowered = name.to_ascii_lowercase();
    !name.is_empty()
        && name.len() <= 160
        && !name.starts_with('.')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        && [".webp", ".png", ".jpg", ".jpeg"]
            .iter()
            .any(|extension| lowered.ends_with(extension))
}

fn theme_file(value: Option<&Value>, max_bytes: u64) -> Option<ThemeFile> {
    let value = value?.as_object()?;
    let file = value.get("file")?.as_str()?.to_string();
    let sha256 = value.get("sha256")?.as_str()?.to_ascii_lowercase();
    let size_bytes = value.get("sizeBytes")?.as_u64()?;
    (is_release_file_name(&file)
        && sha256.len() == 64
        && sha256.chars().all(|digit| digit.is_ascii_hexdigit())
        && size_bytes > 0
        && size_bytes <= max_bytes)
        .then_some(ThemeFile {
            file,
            sha256,
            size_bytes,
        })
}

/// One catalog entry as a theme, or `None` when this Ghostex can't read it (a setting it does
/// not offer, a value it does not take, a field out of bounds): such an entry is left out.
fn read_theme(entry: &Value) -> Option<CommunityTheme> {
    let entry = entry.as_object()?;
    if entry.get("kind")?.as_str()? != "theme" {
        return None;
    }
    let id = entry.get("name")?.as_str()?.to_string();
    if !is_theme_id(&id) {
        return None;
    }
    let theme = entry.get("theme")?.as_object()?;
    let dark = match theme.get("mode")?.as_str()? {
        "dark" => true,
        "light" => false,
        _ => return None,
    };
    let settings: &Map<String, Value> = theme.get("settings")?.as_object()?;
    let settings = community_rules::checked_settings(settings, dark).ok()?;
    let artwork = match theme.get("artwork") {
        None | Some(Value::Null) => None,
        Some(artwork) => Some(theme_file(Some(artwork), MAX_ARTWORK_BYTES)?),
    };
    // Its own artwork is the one it ships; it may not also name one of Ghostex's.
    if artwork.is_some()
        && settings
            .iter()
            .any(|(key, _)| key == community_rules::art_key(dark))
    {
        return None;
    }
    Some(CommunityTheme {
        name: one_line(entry.get("title"), 60)?,
        description: one_line(entry.get("description"), 200)?,
        author: one_line(entry.get("author"), 60)?,
        version: one_line(entry.get("version"), 40)?,
        credits: one_line(entry.get("credits"), 200),
        source_url: entry
            .get("sourceUrl")
            .and_then(Value::as_str)
            .filter(|source| {
                source.len() <= 300
                    && url::Url::parse(source).is_ok_and(|parsed| parsed.scheme() == "https")
            })
            .map(str::to_string),
        preview: theme_file(theme.get("preview"), MAX_PREVIEW_BYTES)?,
        id,
        dark,
        settings,
        artwork,
    })
}

/// The catalog `bytes` hold: schema 1, each entry read on its own, a second entry with an id
/// already seen left out.
fn parse_catalog(bytes: &[u8]) -> Result<(String, Vec<CommunityTheme>), String> {
    let raw: Value = serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
    if raw.get("schemaVersion").and_then(Value::as_u64) != Some(1) {
        return Err("it is not a themes catalog this Ghostex reads".to_string());
    }
    let entries = raw
        .get("themes")
        .and_then(Value::as_array)
        .ok_or_else(|| "it lists no themes".to_string())?;
    let mut themes: Vec<CommunityTheme> = Vec::new();
    for entry in entries.iter().take(MAX_THEMES) {
        if let Some(theme) = read_theme(entry) {
            if !themes.iter().any(|seen| seen.id == theme.id) {
                themes.push(theme);
            }
        }
    }
    let published_at = one_line(raw.get("publishedAt"), 40).unwrap_or_default();
    Ok((published_at, themes))
}

fn http_url(address: &str) -> Result<url::Url, String> {
    let parsed = url::Url::parse(address).map_err(|error| error.to_string())?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err("the address must use HTTP or HTTPS".to_string());
    }
    Ok(parsed)
}

fn fetch_catalog_bytes(address: &str) -> Result<Vec<u8>, FetchError> {
    http_url(address).map_err(|error| {
        FetchError::Refused(format!(
            "The community themes address is not usable: {error}."
        ))
    })?;
    let response = crate::http_agent::agent()
        .get(address)
        .config()
        .timeout_global(Some(Duration::from_secs(30)))
        .build()
        .call()
        .map_err(|error| {
            if crate::http_agent::never_connected(&error) {
                FetchError::Offline(
                    "Could not reach GitHub to load the community themes.".to_string(),
                )
            } else {
                FetchError::Offline(format!("The community themes could not be loaded: {error}"))
            }
        })?;
    let mut bytes = Vec::new();
    response
        .into_body()
        .into_reader()
        .take(CATALOG_LIMIT_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| {
            FetchError::Offline(format!("The community themes could not be loaded: {error}"))
        })?;
    if bytes.len() as u64 > CATALOG_LIMIT_BYTES {
        return Err(FetchError::Refused(
            "The community themes list is larger than Ghostex accepts.".to_string(),
        ));
    }
    Ok(bytes)
}

fn write_atomically(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let folder = path.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(folder)?;
    let partial = folder.join(format!(
        ".partial-{}-{}",
        std::process::id(),
        crate::components::unique()
    ));
    let written = (|| {
        let mut file = std::fs::File::create(&partial)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        std::fs::rename(&partial, path)
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&partial);
    }
    written
}

struct Kept {
    at: Instant,
    catalog: Catalog,
}

static LAST_CATALOG: Mutex<Option<Kept>> = Mutex::new(None);

fn remember(catalog: &Catalog) {
    if let Ok(mut last) = LAST_CATALOG.lock() {
        *last = Some(Kept {
            at: Instant::now(),
            catalog: catalog.clone(),
        });
    }
}

fn remembered(max_age: Option<Duration>, url: &str) -> Option<Catalog> {
    let last = LAST_CATALOG.lock().ok()?;
    let kept = last.as_ref()?;
    (kept.catalog.url == url && max_age.is_none_or(|age| kept.at.elapsed() < age))
        .then(|| kept.catalog.clone())
}

fn read_cache(extensions_dir: &Path, url: &str) -> Option<Catalog> {
    let bytes = std::fs::read(extensions_dir.join(CATALOG_CACHE_FILE)).ok()?;
    let (published_at, themes) = parse_catalog(&bytes).ok()?;
    Some(Catalog {
        published_at,
        themes,
        url: url.to_string(),
        from_cache: true,
    })
}

/// The catalog: the one fetched within the last hour unless `refresh`, else fetched now, else the
/// last one that read (kept in `extensions_dir`). Blocking: run it off the async runtime.
pub(crate) fn catalog(extensions_dir: &Path, refresh: bool) -> Result<Catalog, FetchError> {
    let url = catalog_url();
    if !refresh {
        if let Some(catalog) = remembered(Some(CATALOG_FRESH_FOR), &url) {
            return Ok(catalog);
        }
    }
    let fetched = fetch_catalog_bytes(&url).and_then(|bytes| {
        let (published_at, themes) = parse_catalog(&bytes).map_err(|error| {
            FetchError::Refused(format!("The community themes list was refused: {error}."))
        })?;
        Ok((bytes, published_at, themes))
    });
    match fetched {
        Ok((bytes, published_at, themes)) => {
            // Kept for offline starts; a failed write only costs that.
            let _ = write_atomically(&extensions_dir.join(CATALOG_CACHE_FILE), &bytes);
            let catalog = Catalog {
                published_at,
                themes,
                url,
                from_cache: false,
            };
            remember(&catalog);
            Ok(catalog)
        }
        Err(failure) => remembered(None, &url)
            .map(|mut catalog| {
                catalog.from_cache = true;
                catalog
            })
            .or_else(|| read_cache(extensions_dir, &url))
            .ok_or(failure),
    }
}

/// The catalog Ghostex already has, without the network: the last one fetched, else the kept
/// copy, else none.
pub(crate) fn catalog_on_hand(extensions_dir: &Path) -> Option<Catalog> {
    let url = catalog_url();
    remembered(None, &url).or_else(|| {
        let catalog = read_cache(extensions_dir, &url)?;
        // Remembered as stale, so the next list still fetches.
        if let Ok(mut last) = LAST_CATALOG.lock() {
            *last = Some(Kept {
                at: Instant::now()
                    .checked_sub(CATALOG_FRESH_FOR)
                    .unwrap_or_else(Instant::now),
                catalog: catalog.clone(),
            });
        }
        Some(catalog)
    })
}

impl CommunityTheme {
    pub(crate) fn file(&self, kind: FileKind) -> Option<&ThemeFile> {
        match kind {
            FileKind::Preview => Some(&self.preview),
            FileKind::Artwork => self.artwork.as_ref(),
        }
    }
}

fn extension_of(file: &ThemeFile) -> &'static str {
    let lowered = file.file.to_ascii_lowercase();
    if lowered.ends_with(".png") {
        "png"
    } else if lowered.ends_with(".jpg") || lowered.ends_with(".jpeg") {
        "jpg"
    } else {
        "webp"
    }
}

/// Where `theme`'s file of `kind` is kept, whether or not it is there yet.
fn kept_path(theme: &CommunityTheme, file: &ThemeFile, kind: FileKind) -> PathBuf {
    let role = match kind {
        FileKind::Preview => "preview",
        FileKind::Artwork => "artwork",
    };
    files_dir().join(format!(
        "{}-{}-{role}.{}",
        theme.id,
        &file.sha256[..8],
        extension_of(file)
    ))
}

/// The file's address: its name beside the catalog.
pub(crate) fn file_url(catalog_url: &str, file: &ThemeFile) -> Result<String, String> {
    if !is_release_file_name(&file.file) {
        return Err("its file name is not a plain name".to_string());
    }
    let joined = http_url(catalog_url)?
        .join(&file.file)
        .map_err(|error| error.to_string())?;
    http_url(joined.as_str()).map(|url| url.to_string())
}

/// Whether `bytes` are exactly the file the catalog names.
fn matches_catalog(bytes: &[u8], file: &ThemeFile) -> bool {
    bytes.len() as u64 == file.size_bytes && hex::encode(Sha256::digest(bytes)) == file.sha256
}

/// Whether `bytes` read as a WebP, PNG or JPEG picture no larger than `max_side` on a side.
fn is_picture(bytes: &[u8], max_side: u32) -> bool {
    let Ok(format) = image::guess_format(bytes) else {
        return false;
    };
    if !matches!(
        format,
        image::ImageFormat::WebP | image::ImageFormat::Png | image::ImageFormat::Jpeg
    ) {
        return false;
    }
    image::ImageReader::with_format(std::io::Cursor::new(bytes), format)
        .into_dimensions()
        .is_ok_and(|(width, height)| width > 0 && height > 0 && width.max(height) <= max_side)
}

/// The kept file of `theme`'s picture or artwork and its bytes, downloading it first when it is
/// not here or no longer matches the catalog. Blocking: run it off the async runtime.
pub(crate) fn ensure_file(
    catalog_url: &str,
    theme: &CommunityTheme,
    kind: FileKind,
) -> Result<(PathBuf, Vec<u8>), FetchError> {
    let what = match kind {
        FileKind::Preview => "picture",
        FileKind::Artwork => "artwork",
    };
    let refused =
        |why: &str| FetchError::Refused(format!("The {} {what} was refused: {why}.", theme.name));
    let file = theme
        .file(kind)
        .ok_or_else(|| FetchError::Refused(format!("{} has no {what}.", theme.name)))?;
    let (max_bytes, max_side) = match kind {
        FileKind::Preview => (MAX_PREVIEW_BYTES, MAX_PREVIEW_SIDE),
        FileKind::Artwork => (MAX_ARTWORK_BYTES, MAX_ARTWORK_SIDE),
    };
    if file.size_bytes > max_bytes {
        return Err(refused("it is larger than Ghostex accepts"));
    }
    let path = kept_path(theme, file, kind);
    if let Ok(bytes) = std::fs::read(&path) {
        if matches_catalog(&bytes, file) {
            return Ok((path, bytes));
        }
        let _ = std::fs::remove_file(&path);
    }
    let address = file_url(catalog_url, file).map_err(|why| refused(&why))?;
    let response = crate::http_agent::agent()
        .get(&address)
        .config()
        .timeout_global(Some(Duration::from_secs(match kind {
            FileKind::Preview => 20,
            FileKind::Artwork => 120,
        })))
        .build()
        .call()
        .map_err(|error| {
            if crate::http_agent::never_connected(&error) {
                FetchError::Offline(format!(
                    "Could not reach GitHub to download the {} {what}.",
                    theme.name
                ))
            } else {
                FetchError::Offline(format!(
                    "The {} {what} download failed: {error}",
                    theme.name
                ))
            }
        })?;
    // One byte past the size the catalog names is enough to know the file is not the one.
    let mut bytes = Vec::with_capacity(file.size_bytes as usize);
    response
        .into_body()
        .into_reader()
        .take(file.size_bytes + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| {
            FetchError::Offline(format!(
                "The {} {what} download failed: {error}",
                theme.name
            ))
        })?;
    if !matches_catalog(&bytes, file) {
        return Err(refused("it does not match the file the catalog lists"));
    }
    if !is_picture(&bytes, max_side) {
        return Err(refused("it is not a picture Ghostex can show"));
    }
    write_atomically(&path, &bytes)
        .map_err(|error| FetchError::Refused(format!("Could not keep the {what}: {error}.")))?;
    Ok((path, bytes))
}

/// Whether `theme`'s file of `kind` is kept already (by size; `ensure_file` checks the hash).
pub(crate) fn is_kept(theme: &CommunityTheme, kind: FileKind) -> bool {
    theme.file(kind).is_some_and(|file| {
        std::fs::metadata(kept_path(theme, file, kind))
            .is_ok_and(|meta| meta.len() == file.size_bytes)
    })
}

/// Every theme's card picture, downloading the missing ones a few at a time; `None` where one
/// could not be had. After the first one that can't reach GitHub the rest are not tried.
/// Blocking: run it off the async runtime.
pub(crate) fn ensure_previews(catalog: &Catalog) -> Vec<Option<(PathBuf, Vec<u8>)>> {
    use std::sync::atomic::{AtomicBool, Ordering};
    let offline = AtomicBool::new(false);
    let mut pictures = Vec::with_capacity(catalog.themes.len());
    for group in catalog.themes.chunks(8) {
        let fetched: Vec<Option<(PathBuf, Vec<u8>)>> = std::thread::scope(|scope| {
            let workers: Vec<_> = group
                .iter()
                .map(|theme| {
                    let offline = &offline;
                    scope.spawn(move || {
                        if offline.load(Ordering::Relaxed) && !is_kept(theme, FileKind::Preview) {
                            return None;
                        }
                        match ensure_file(&catalog.url, theme, FileKind::Preview) {
                            Ok(kept) => Some(kept),
                            Err(FetchError::Offline(_)) => {
                                offline.store(true, Ordering::Relaxed);
                                None
                            }
                            Err(FetchError::Refused(_)) => None,
                        }
                    })
                })
                .collect();
            workers
                .into_iter()
                .map(|worker| worker.join().ok().flatten())
                .collect()
        });
        pictures.extend(fetched);
    }
    pictures
}
