//! The community themes catalog and its pictures: fetched from the Ghostex extensions repository's
//! `store` release, checked, and kept on disk.
//!
//! CDXC:Theming 2026-11-29 DECISION:
//! User, on the community themes page: community themes are "a new entry kind 'theme' in a new catalog file (older Ghostex never sees it)", their "artwork and picture are checked against the entry hash like any extension download", and merged themes "show on everyone's next catalog refresh, with no app update". The catalog is `catalog-themes.json` beside the extension catalogs, which no extension store reads. Each entry carries its settings in the catalog itself and names its picture and its artwork as files of the same release with their SHA-256 and size. A file is read into memory with a hard stop one byte past the size the catalog names, refused when its length or hash differs or it does not read as a picture within the pixel limits, and only then written under a temporary name and moved into place. A kept file is used only when it is a plain file of exactly that size (never a link), and is hashed again each time. The last catalog that read is kept, per address, for when GitHub can't be reached. `GHOSTEX_COMMUNITY_THEMES_CATALOG_URL` points the catalog somewhere else (a test server's local files).
//!
//! CDXC:Theming 2026-11-29 WHY:
//! The security review of PR 878 set the rest. One entry can never take the list down: each is read on its own, and a panic while reading one leaves out that entry only. Limits sit near real use (`MAX_THEMES`, `MAX_PREVIEW_BYTES`, `MAX_ARTWORK_BYTES` and the pixel limits below; the first themes' pictures are 240 by 140 and 1 to 3 KB, their artworks 2560 by 1440 and 130 to 320 KB), because a small file can declare a huge picture and the app decodes what it is handed. Picture bytes are held only for a caller that asked for them, up to `INLINE_BUDGET_BYTES` a call. Pictures the catalog no longer names are removed when a catalog is fetched. A file GitHub answers but does not have (a 404 while a release is being republished) is that theme's own miss; only a request that never connected counts as offline and stops the other downloads.
//! SEE-ALSO: community_rules.rs (what an entry may set), community.rs (list and apply), Ghostex-extensions `tooling/build-catalog.mjs` (writes the catalog) and `tooling/validate-themes.mjs` (the same size limits), server/src/extensions/catalog.rs (the extension catalogs).

use std::collections::HashSet;
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};

use serde_json::{Map, Value};
use sha2::{Digest as _, Sha256};

use super::community_rules;

const DEFAULT_CATALOG_URL: &str =
    "https://github.com/maddada/Ghostex-extensions/releases/download/store/catalog-themes.json";
const CATALOG_LIMIT_BYTES: u64 = 2 * 1024 * 1024;
/// The most themes one catalog may list; the rest are not read.
const MAX_THEMES: usize = 300;
/// How long a fetched catalog answers before the next call fetches it again.
const CATALOG_FRESH_FOR: Duration = Duration::from_secs(60 * 60);

/// The largest card picture and artwork a catalog entry may name (Ghostex-extensions
/// `tooling/validate-themes.mjs` holds submissions to the same sizes).
const MAX_PREVIEW_BYTES: u64 = 128 * 1024;
const MAX_ARTWORK_BYTES: u64 = 2 * 1024 * 1024;
/// The longest side and the most pixels of a card picture (1280 by 720 fits).
const MAX_PREVIEW_SIDE: u32 = 1280;
const MAX_PREVIEW_PIXELS: u64 = 1_000_000;
/// The longest side and the most pixels of an artwork (4096 by 2304 fits; 4096 by 4096 does not).
const MAX_ARTWORK_SIDE: u32 = 4096;
const MAX_ARTWORK_PIXELS: u64 = 12_000_000;
/// The most picture bytes one list call hands back inline; past it a card comes without its
/// bytes and the client asks for that picture on its own (`communityPreview`).
const INLINE_BUDGET_BYTES: u64 = 8 * 1024 * 1024;
/// How long one list call spends downloading pictures it does not have yet. Past it the cards
/// still missing one come without it, and the next call carries on from there, so a first visit
/// to a large catalog answers within the client's wait instead of failing it.
const PREVIEWS_TIME_BUDGET: Duration = Duration::from_secs(6);
/// How long the catalog itself may take. With `PREVIEWS_TIME_BUDGET` after it, a list call answers
/// inside the 15 seconds a client waits even when the host hangs.
const CATALOG_TIMEOUT: Duration = Duration::from_secs(8);
/// A file in the pictures folder younger than this is left alone by the cleanup: a download in
/// progress (`.partial-*`), or a picture a call was just handed (`ensure_file` marks it as used),
/// which another call's fresh catalog may no longer name.
const IN_USE_GRACE: Duration = Duration::from_secs(10 * 60);

/// Why the catalog or one of its files is not here.
#[derive(Debug)]
pub(crate) enum FetchError {
    /// GitHub could not be reached at all: nothing else will download either.
    Offline(String),
    /// The server answered, but not with this file (a 404, a broken transfer): this file's own
    /// miss, worth another try later.
    Unavailable(String),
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

impl FileKind {
    fn role(self) -> &'static str {
        match self {
            FileKind::Preview => "preview",
            FileKind::Artwork => "artwork",
        }
    }

    /// The word a message names it by.
    fn noun(self) -> &'static str {
        match self {
            FileKind::Preview => "picture",
            FileKind::Artwork => "artwork",
        }
    }

    fn max_bytes(self) -> u64 {
        match self {
            FileKind::Preview => MAX_PREVIEW_BYTES,
            FileKind::Artwork => MAX_ARTWORK_BYTES,
        }
    }

    /// The longest side and the most pixels.
    fn max_picture(self) -> (u32, u64) {
        match self {
            FileKind::Preview => (MAX_PREVIEW_SIDE, MAX_PREVIEW_PIXELS),
            FileKind::Artwork => (MAX_ARTWORK_SIDE, MAX_ARTWORK_PIXELS),
        }
    }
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
/// so a changed file is a new one (the old one goes in `remove_unlisted_files`).
fn files_dir() -> PathBuf {
    super::art::art_dir().join("community")
}

/// The kept copy of the catalog fetched from `url`: one file per address, so a catalog fetched
/// from another address (a test server's, an override) never answers for this one.
fn cache_path(extensions_dir: &Path, url: &str) -> PathBuf {
    let address = hex::encode(Sha256::digest(url.as_bytes()));
    extensions_dir.join(format!(
        "themes-catalog-cache-{}.json",
        address.get(..12).unwrap_or(&address)
    ))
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
/// already seen left out. An entry whose reading panics is left out like one that does not read,
/// so no single entry can fail the list.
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
        let read = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| read_theme(entry)));
        if let Ok(Some(theme)) = read {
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

/// `address`'s body, at most `limit + 1` bytes of it. `what` names it in a message ("the
/// community themes", "the Nord artwork").
fn fetch_bytes(
    address: &str,
    limit: u64,
    timeout: Duration,
    what: &str,
) -> Result<Vec<u8>, FetchError> {
    let unavailable =
        |why: String| FetchError::Unavailable(format!("Could not load {what} ({why})."));
    let response = crate::http_agent::agent()
        .get(address)
        .config()
        .timeout_global(Some(timeout))
        .build()
        .call()
        .map_err(|error| {
            if crate::http_agent::never_connected(&error) {
                FetchError::Offline(format!("Could not reach GitHub to load {what}."))
            } else {
                unavailable(error.to_string())
            }
        })?;
    let mut bytes = Vec::new();
    response
        .into_body()
        .into_reader()
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| unavailable(error.to_string()))?;
    Ok(bytes)
}

fn fetch_catalog_bytes(address: &str) -> Result<Vec<u8>, FetchError> {
    http_url(address).map_err(|error| {
        FetchError::Refused(format!(
            "The community themes address is not usable: {error}."
        ))
    })?;
    let bytes = fetch_bytes(
        address,
        CATALOG_LIMIT_BYTES,
        CATALOG_TIMEOUT,
        "the community themes",
    )?;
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
    let path = cache_path(extensions_dir, url);
    let meta = std::fs::symlink_metadata(&path).ok()?;
    if !meta.is_file() || meta.len() > CATALOG_LIMIT_BYTES {
        return None;
    }
    let bytes = std::fs::read(&path).ok()?;
    let (published_at, themes) = parse_catalog(&bytes).ok()?;
    Some(Catalog {
        published_at,
        themes,
        url: url.to_string(),
        from_cache: true,
    })
}

/// The catalog: the one fetched within the last hour unless `refresh`, else fetched now, else the
/// last one that read from this address (kept in `extensions_dir`). Blocking: run it off the
/// async runtime.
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
            let _ = write_atomically(&cache_path(extensions_dir, &url), &bytes);
            let catalog = Catalog {
                published_at,
                themes,
                url,
                from_cache: false,
            };
            remove_unlisted_files(&catalog);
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

/// The name `theme`'s file of `kind` is kept under.
fn kept_name(theme: &CommunityTheme, file: &ThemeFile, kind: FileKind) -> String {
    format!(
        "{}-{}-{}.{}",
        theme.id,
        file.sha256.get(..8).unwrap_or(&file.sha256),
        kind.role(),
        extension_of(file)
    )
}

fn kept_path(theme: &CommunityTheme, file: &ThemeFile, kind: FileKind) -> PathBuf {
    files_dir().join(kept_name(theme, file, kind))
}

/// Removes every kept picture `catalog` does not name: a theme that left it, a picture or artwork
/// that was replaced. Called when a catalog was fetched, never for a kept copy. A link is removed
/// as a link. A file written or handed out in the last `IN_USE_GRACE` is left for a later fetch:
/// a download in progress, or a picture another call, still on the catalog before this one, is
/// about to read (an Apply copying its artwork, a card whose path was just answered).
fn remove_unlisted_files(catalog: &Catalog) {
    let listed: HashSet<String> = catalog
        .themes
        .iter()
        .flat_map(|theme| {
            [FileKind::Preview, FileKind::Artwork]
                .into_iter()
                .filter_map(move |kind| Some(kept_name(theme, theme.file(kind)?, kind)))
        })
        .collect();
    let Ok(entries) = std::fs::read_dir(files_dir()) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if listed.contains(&name) {
            continue;
        }
        let Ok(meta) = std::fs::symlink_metadata(entry.path()) else {
            continue;
        };
        if meta.is_dir() {
            continue;
        }
        let young = meta
            .modified()
            .ok()
            .and_then(|modified| SystemTime::now().duration_since(modified).ok())
            .is_none_or(|age| age < IN_USE_GRACE);
        if young {
            continue;
        }
        let _ = std::fs::remove_file(entry.path());
    }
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

/// Whether `bytes` read as a WebP, PNG or JPEG picture within `kind`'s side and pixel limits.
fn is_picture(bytes: &[u8], kind: FileKind) -> bool {
    let Ok(format) = image::guess_format(bytes) else {
        return false;
    };
    if !matches!(
        format,
        image::ImageFormat::WebP | image::ImageFormat::Png | image::ImageFormat::Jpeg
    ) {
        return false;
    }
    let (max_side, max_pixels) = kind.max_picture();
    image::ImageReader::with_format(std::io::Cursor::new(bytes), format)
        .into_dimensions()
        .is_ok_and(|(width, height)| {
            width > 0
                && height > 0
                && width.max(height) <= max_side
                && u64::from(width) * u64::from(height) <= max_pixels
        })
}

/// The kept file at `path` when it is the catalog's: a plain file (never a link) of exactly the
/// size the catalog names, read no further than that, with the catalog's hash.
fn read_kept(path: &Path, file: &ThemeFile) -> Option<Vec<u8>> {
    let plain = |meta: &std::fs::Metadata| meta.is_file() && meta.len() == file.size_bytes;
    if !plain(&std::fs::symlink_metadata(path).ok()?) {
        return None;
    }
    let opened = std::fs::File::open(path).ok()?;
    if !plain(&opened.metadata().ok()?) {
        return None;
    }
    let mut bytes = Vec::with_capacity(file.size_bytes as usize);
    opened
        .take(file.size_bytes + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    matches_catalog(&bytes, file).then_some(bytes)
}

/// Marks kept file `path` as just handed out (its modified time, at most once a minute), so the
/// cleanup after another call's fresh catalog leaves it alone for `IN_USE_GRACE`.
fn mark_in_use(path: &Path) {
    let recent = std::fs::metadata(path)
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|modified| SystemTime::now().duration_since(modified).ok())
        .is_some_and(|age| age < Duration::from_secs(60));
    if !recent {
        if let Ok(file) = std::fs::File::options().write(true).open(path) {
            let _ = file.set_modified(SystemTime::now());
        }
    }
}

/// The kept file of `theme`'s picture or artwork and its bytes, downloading it first when it is
/// not here or no longer the catalog's; `until` caps the download (a list's picture budget).
/// Blocking: run it off the async runtime.
pub(crate) fn ensure_file(
    catalog_url: &str,
    theme: &CommunityTheme,
    kind: FileKind,
    until: Option<Instant>,
) -> Result<(PathBuf, Vec<u8>), FetchError> {
    let named = format!("{} {}", theme.name, kind.noun());
    let refused = |why: &str| FetchError::Refused(format!("The {named} was refused: {why}."));
    let file = theme
        .file(kind)
        .ok_or_else(|| FetchError::Refused(format!("{} has no {}.", theme.name, kind.noun())))?;
    if file.size_bytes > kind.max_bytes() {
        return Err(refused("it is larger than Ghostex accepts"));
    }
    let path = kept_path(theme, file, kind);
    if let Some(bytes) = read_kept(&path, file) {
        mark_in_use(&path);
        return Ok((path, bytes));
    }
    // Whatever sits there is not the catalog's file (a link, another size, other bytes).
    if std::fs::symlink_metadata(&path).is_ok_and(|meta| !meta.is_dir()) {
        let _ = std::fs::remove_file(&path);
    }
    let address = file_url(catalog_url, file).map_err(|why| refused(&why))?;
    let timeout = Duration::from_secs(match kind {
        FileKind::Preview => 20,
        FileKind::Artwork => 120,
    });
    // A caller with a deadline (a list's picture budget) gives the download what is left of it.
    let timeout = match until {
        Some(until) => {
            let left = until.saturating_duration_since(Instant::now());
            if left < Duration::from_millis(200) {
                return Err(FetchError::Unavailable(format!(
                    "There was no time left to load the {named}."
                )));
            }
            timeout.min(left)
        }
        None => timeout,
    };
    // One byte past the size the catalog names is enough to know the file is not the one.
    let bytes = fetch_bytes(&address, file.size_bytes, timeout, &format!("the {named}"))?;
    if !matches_catalog(&bytes, file) {
        return Err(refused("it does not match the file the catalog lists"));
    }
    if !is_picture(&bytes, kind) {
        return Err(refused("it is not a picture Ghostex can show"));
    }
    write_atomically(&path, &bytes)
        .map_err(|error| FetchError::Refused(format!("Could not keep the {named}: {error}.")))?;
    Ok((path, bytes))
}

/// How big a card's thumbnail of an artwork is: the widest card at twice its size.
const THUMBNAIL_WIDTH: u32 = 480;
const THUMBNAIL_HEIGHT: u32 = 270;

/// A small JPEG of `theme`'s artwork for its card, made from the checked file (`ensure_file`, which
/// downloads it the first time). Blocking: run it off the async runtime.
pub(crate) fn artwork_thumbnail(
    catalog_url: &str,
    theme: &CommunityTheme,
) -> Result<Vec<u8>, FetchError> {
    let (_, bytes) = ensure_file(catalog_url, theme, FileKind::Artwork, None)?;
    let failed = |error: image::ImageError| {
        FetchError::Refused(format!(
            "The {} artwork could not be read: {error}.",
            theme.name
        ))
    };
    let picture = image::load_from_memory(&bytes).map_err(failed)?;
    let small = picture
        .thumbnail(THUMBNAIL_WIDTH, THUMBNAIL_HEIGHT)
        .into_rgb8();
    let mut out = std::io::Cursor::new(Vec::new());
    small
        .write_to(&mut out, image::ImageFormat::Jpeg)
        .map_err(failed)?;
    Ok(out.into_inner())
}

/// Whether `theme`'s file of `kind` is kept already (a plain file of the catalog's size;
/// `ensure_file` checks the hash).
pub(crate) fn is_kept(theme: &CommunityTheme, kind: FileKind) -> bool {
    theme.file(kind).is_some_and(|file| {
        std::fs::symlink_metadata(kept_path(theme, file, kind))
            .is_ok_and(|meta| meta.is_file() && meta.len() == file.size_bytes)
    })
}

/// One theme's card picture as a list answers it: its checked file, and its bytes when the caller
/// asked for them and the call's budget still had room.
pub(crate) struct Picture {
    pub(crate) path: PathBuf,
    pub(crate) bytes: Option<Vec<u8>>,
}

/// Every theme's card picture, checked, downloading only the ones that are missing or changed, a
/// few at a time; `None` where one could not be had. A picture GitHub does not have costs that
/// theme its picture; after one request that never connected, or once `PREVIEWS_TIME_BUDGET` is
/// spent, the pictures not here yet are not tried (the next call carries on) and a download
/// under way gets only what is left of it, so a host that hangs can't hold the call. Bytes are
/// kept only with `inline`, up to `INLINE_BUDGET_BYTES` for the call. Blocking: run it off the
/// async runtime.
pub(crate) fn ensure_previews(catalog: &Catalog, inline: bool) -> Vec<Option<Picture>> {
    let offline = AtomicBool::new(false);
    let deadline = Instant::now() + PREVIEWS_TIME_BUDGET;
    let budget = AtomicU64::new(if inline { INLINE_BUDGET_BYTES } else { 0 });
    let mut pictures = Vec::with_capacity(catalog.themes.len());
    for group in catalog.themes.chunks(8) {
        let fetched: Vec<Option<Picture>> = std::thread::scope(|scope| {
            let workers: Vec<_> = group
                .iter()
                .map(|theme| {
                    let (offline, budget) = (&offline, &budget);
                    scope.spawn(move || {
                        let no_downloads =
                            offline.load(Ordering::Relaxed) || Instant::now() > deadline;
                        if no_downloads && !is_kept(theme, FileKind::Preview) {
                            return None;
                        }
                        match ensure_file(&catalog.url, theme, FileKind::Preview, Some(deadline)) {
                            Ok((path, bytes)) => {
                                let size = bytes.len() as u64;
                                let fits = budget
                                    .try_update(Ordering::Relaxed, Ordering::Relaxed, |left| {
                                        left.checked_sub(size)
                                    })
                                    .is_ok();
                                Some(Picture {
                                    path,
                                    bytes: fits.then_some(bytes),
                                })
                            }
                            Err(FetchError::Offline(_)) => {
                                offline.store(true, Ordering::Relaxed);
                                None
                            }
                            Err(FetchError::Unavailable(_) | FetchError::Refused(_)) => None,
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
