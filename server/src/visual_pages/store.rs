use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
    time::{SystemTime, UNIX_EPOCH},
};

use rand::TryRng;
use serde_json::json;

use super::gone::Why;

/// The largest prepared page gxserver stores, local images included.
pub(crate) const VISUAL_PAGE_MAX_BYTES: usize = 8 * 1024 * 1024;
/// Titles are card labels; anything longer is cut.
pub(super) const VISUAL_PAGE_TITLE_MAX_CHARS: usize = 200;
const VISUAL_PAGE_SESSION_REF_MAX_CHARS: usize = 200;
const VISUAL_PAGES_DIR_NAME: &str = "visual-pages";
/// Held while a page's record is read and rewritten, so two answers sent at once cannot both
/// pass the "not answered yet" check.
pub(super) static RECORD_WRITE_LOCK: Mutex<()> = Mutex::new(());

pub(super) fn visual_pages_dir(gxserver_state_dir: &Path) -> PathBuf {
    gxserver_state_dir.join(VISUAL_PAGES_DIR_NAME)
}

/// CDXC:ServerDaemon 2026-11-03 DECISION:
/// User chose: a published page is deleted 90 days after it was published, with its record and its card picture; its card in an old chat then no longer opens.
const PAGE_MAX_AGE: std::time::Duration =
    std::time::Duration::from_secs(90 * crate::storage_cleanup::DAY.as_secs());
/// CDXC:ServerDaemon 2026-12-16 DECISION (Q1711):
/// Retired/superseded pages (`retiredAt` present in `<id>.json`) are deleted 7 days after
/// retirement, and card preview thumbnails expire after 14 days (made again when the
/// page is reopened or its card is on screen, picture_maker.rs).
const RETIRED_PAGE_MAX_AGE: std::time::Duration =
    std::time::Duration::from_secs(7 * crate::storage_cleanup::DAY.as_secs());
const THUMBNAIL_MAX_AGE: std::time::Duration =
    std::time::Duration::from_secs(14 * crate::storage_cleanup::DAY.as_secs());
const THUMBNAIL_EXTENSIONS: [&str; 6] = [
    "png",
    "dark.png",
    "light.png",
    "webp",
    "dark.webp",
    "light.webp",
];
const ALL_PAGE_EXTENSIONS: [&str; 8] = [
    "html",
    "json",
    "png",
    "dark.png",
    "light.png",
    "webp",
    "dark.webp",
    "light.webp",
];

fn retired_past_limit(record_path: &Path, now: SystemTime) -> bool {
    let Ok(bytes) = fs::read(record_path) else {
        return false;
    };
    let Ok(record) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        return false;
    };
    let Some(raw) = record.get("retiredAt").and_then(serde_json::Value::as_str) else {
        return false;
    };
    let Ok(parsed) = chrono::DateTime::parse_from_rfc3339(raw) else {
        return false;
    };
    let Ok(millis) = u64::try_from(parsed.timestamp_millis()) else {
        return false;
    };
    let retired_at = UNIX_EPOCH + std::time::Duration::from_millis(millis);
    now.duration_since(retired_at)
        .is_ok_and(|age| age > RETIRED_PAGE_MAX_AGE)
}

fn thumbnail_page_id(file_name: &str) -> Option<&str> {
    THUMBNAIL_EXTENSIONS.iter().find_map(|ext| {
        file_name
            .strip_suffix(ext)
            .and_then(|rest| rest.strip_suffix('.'))
            .filter(|id| is_page_id(id))
    })
}

/// Hands every stored page's id and record to `each`: a one-time count (achievements/past.rs), and
/// the Library's look for pages it doesn't have (library/pages.rs).
pub(crate) fn each_page_record(
    gxserver_state_dir: &Path,
    mut each: impl FnMut(&str, &serde_json::Value),
) {
    let Ok(entries) = fs::read_dir(visual_pages_dir(gxserver_state_dir)) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(id) = name.strip_suffix(".json").filter(|id| is_page_id(id)) else {
            continue;
        };
        if let Some(record) = fs::read(entry.path())
            .ok()
            .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
        {
            if record.get("questionCard").is_none() || entry.path().with_extension("html").is_file()
            {
                each(id, &record);
            }
        }
    }
}

/// Deletes pages published more than [`PAGE_MAX_AGE`] ago (90 days), retired pages more than
/// [`RETIRED_PAGE_MAX_AGE`] after retirement (7 days), and preview thumbnails older than
/// [`THUMBNAIL_MAX_AGE`] (14 days) on surviving pages, plus orphaned thumbnails. The ids of the
/// deleted pages are added to `gone`.
pub(crate) fn prune_old_pages(
    gxserver_state_dir: &Path,
    now: std::time::SystemTime,
    gone: &mut Vec<String>,
) -> crate::storage_cleanup::Tally {
    use crate::storage_cleanup::{is_older, remove_file, Since, Tally, DAY};
    let dir = visual_pages_dir(gxserver_state_dir);
    let mut tally = Tally::default();
    let Ok(entries) = fs::read_dir(&dir) else {
        return tally;
    };
    let _guard = RECORD_WRITE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    super::gone::prune_notes(gxserver_state_dir, now);
    let mut publications = HashMap::new();
    let mut stray_thumbnails: Vec<(String, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if let Some(id) = name.strip_suffix(".html").filter(|id| is_page_id(id)) {
            publications.insert(id.to_string(), entry.path());
        } else if let Some(id) = name.strip_suffix(".json").filter(|id| is_page_id(id)) {
            // Buttons have only a record. For a page, use the HTML date as before.
            publications
                .entry(id.to_string())
                .or_insert_with(|| entry.path());
        } else if let Some(id) = thumbnail_page_id(&name) {
            stray_thumbnails.push((id.to_string(), entry.path()));
        }
    }
    let mut surviving_ids = std::collections::HashSet::new();
    for (id, page) in publications {
        if page.extension().is_some_and(|ext| ext == "json")
            && !read_record_uncached(gxserver_state_dir, &id)
                .is_some_and(|record| record.get("questionCard").is_some())
        {
            continue;
        }
        let old = fs::metadata(&page)
            .is_ok_and(|metadata| is_older(&metadata, Since::Modified, PAGE_MAX_AGE, now));
        let retired = retired_past_limit(&dir.join(format!("{id}.json")), now);
        if old || retired {
            let why = if retired { Why::Retired } else { Why::Age };
            remove_page_files(gxserver_state_dir, &id, why, &mut tally);
            gone.push(id);
            continue;
        }
        surviving_ids.insert(id.clone());
        for extension in THUMBNAIL_EXTENSIONS {
            let path = dir.join(format!("{id}.{extension}"));
            if let Ok(metadata) = fs::symlink_metadata(&path) {
                if metadata.is_file()
                    && is_older(&metadata, Since::Modified, THUMBNAIL_MAX_AGE, now)
                {
                    remove_file(&path, &metadata, &mut tally);
                }
            }
        }
    }
    for (id, path) in stray_thumbnails {
        if surviving_ids.contains(&id) {
            continue;
        }
        if let Ok(metadata) = fs::symlink_metadata(&path) {
            if metadata.is_file() && is_older(&metadata, Since::Modified, DAY, now) {
                remove_file(&path, &metadata, &mut tally);
            }
        }
    }
    tally
}

/// Deletes one page's files and leaves its note (gone.rs). The caller holds [`RECORD_WRITE_LOCK`].
fn remove_page_files(
    gxserver_state_dir: &Path,
    id: &str,
    why: Why,
    tally: &mut crate::storage_cleanup::Tally,
) {
    let dir = &visual_pages_dir(gxserver_state_dir);
    super::gone::leave(gxserver_state_dir, id, why);
    for extension in ALL_PAGE_EXTENSIONS {
        let path = dir.join(format!("{id}.{extension}"));
        if let Ok(metadata) = fs::metadata(&path) {
            crate::storage_cleanup::remove_file(&path, &metadata, tally);
            if extension == "json" {
                invalidate_record_cache(&path);
                // The chats that list the page read their lists again.
                PAGE_RECORDS_GENERATION.fetch_add(1, std::sync::atomic::Ordering::Release);
                crate::session_chat_resources::invalidate_page(id);
            }
        }
    }
    if dir.join(format!("{id}.html")).exists() {
        super::gone::forget(gxserver_state_dir, id);
    }
}

/// Deletes the pages `ids` (space.rs, which decides that they may go), and answers which are gone.
pub(super) fn delete_pages(
    gxserver_state_dir: &Path,
    ids: &[&str],
) -> (
    std::collections::HashSet<String>,
    crate::storage_cleanup::Tally,
) {
    let dir = visual_pages_dir(gxserver_state_dir);
    let mut tally = crate::storage_cleanup::Tally::default();
    let _guard = RECORD_WRITE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut gone = std::collections::HashSet::new();
    for id in ids.iter().filter(|id| is_page_id(id)) {
        remove_page_files(gxserver_state_dir, id, Why::Space, &mut tally);
        if !dir.join(format!("{id}.html")).exists() {
            gone.insert((*id).to_string());
        }
    }
    (gone, tally)
}

/// Deletes a page nobody was shown: what it was written for did not happen.
pub(crate) fn discard_page(gxserver_state_dir: &Path, id: &str) {
    let dir = visual_pages_dir(gxserver_state_dir);
    let record = dir.join(format!("{id}.json"));
    let _ = fs::remove_file(dir.join(format!("{id}.html")));
    let _ = fs::remove_file(&record);
    invalidate_record_cache(&record);
}

/// 128 random bits from the operating system's generator, as 32 lowercase hex characters.
pub(super) fn new_page_id() -> String {
    let mut bytes = [0u8; 16];
    rand::rngs::SysRng
        .try_fill_bytes(&mut bytes)
        .expect("the operating system's random generator failed");
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub(crate) fn is_page_id(id: &str) -> bool {
    id.len() == 32
        && id
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

pub(super) fn clip_chars(text: &str, max_chars: usize) -> String {
    text.chars().take(max_chars).collect()
}

/// Writes `<id>.html` and its `<id>.json` record and returns the new id. `source` is the HTML file
/// the page was prepared from, whose path and modification time the record keeps for Refresh.
pub(super) fn write_page(
    gxserver_state_dir: &Path,
    title: &str,
    html: &str,
    session_ref: Option<&str>,
    source: Option<&Path>,
) -> std::io::Result<String> {
    write_page_marked(gxserver_state_dir, title, html, session_ref, source, &[])
}

/// [`write_page`] with `marks` on the record from its first write, so no reader ever sees the page
/// without them (a page made for a cover's link is never taken for one `ghostex show` published).
pub(super) fn write_page_marked(
    gxserver_state_dir: &Path,
    title: &str,
    html: &str,
    session_ref: Option<&str>,
    source: Option<&Path>,
    marks: &[(&str, serde_json::Value)],
) -> std::io::Result<String> {
    write_publication(
        gxserver_state_dir,
        title,
        Some(html),
        session_ref,
        source,
        marks,
    )
}

/// A buttons-only publication keeps its replacement record without a page to open.
pub(super) fn write_publication(
    gxserver_state_dir: &Path,
    title: &str,
    html: Option<&str>,
    session_ref: Option<&str>,
    source: Option<&Path>,
    marks: &[(&str, serde_json::Value)],
) -> std::io::Result<String> {
    let dir = visual_pages_dir(gxserver_state_dir);
    fs::create_dir_all(&dir)?;
    let id = new_page_id();
    // A page published from now on may be pictured for its card before anyone opens it; pages
    // published before had no such mark and never are (`thumbnail.rs`).
    let html_path = dir.join(format!("{id}.html"));
    if let Some(html) = html {
        fs::write(&html_path, html)?;
    }
    let mut record = json!({
        "title": title,
        "createdAt": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        "pictureInBackground": html.is_some(),
        "sessionRef": session_ref
            .map(|value| clip_chars(value, VISUAL_PAGE_SESSION_REF_MAX_CHARS)),
    });
    if let Some(html) = html {
        if let Some((len, secs, nanos)) = html_fingerprint(&html_path) {
            let parsed_questions = super::questions::parse_questions(html);
            record["indexedQuestionTags"] = json!(super::questions::tags_of(&parsed_questions));
            record["indexedHtmlLen"] = json!(len);
            record["indexedHtmlMtimeSecs"] = json!(secs);
            record["indexedHtmlMtimeNanos"] = json!(nanos);
        }
    }
    if let Some(source) = source {
        record["sourcePath"] = json!(source.to_string_lossy());
        record["sourceModifiedMs"] = json!(source_modified_ms(source));
    }
    for (key, value) in marks {
        record[*key] = value.clone();
    }
    let record_file = dir.join(format!("{id}.json"));
    let written = fs::write(
        &record_file,
        serde_json::to_vec_pretty(&record).unwrap_or_default(),
    );
    if let Err(error) = written {
        let _ = fs::remove_file(&record_file);
        let _ = fs::remove_file(&html_path);
        return Err(error);
    }
    store_record_cache(&record_file, Arc::new(record));
    Ok(id)
}

/// Stores a page that came with its chat from another computer (moved.rs) under its own id.
pub(super) fn write_moved_page(
    gxserver_state_dir: &Path,
    id: &str,
    mut record: serde_json::Value,
    html: &str,
) -> std::io::Result<()> {
    let change_request_ms = record
        .get("changeRequest")
        .and_then(serde_json::Value::as_object)
        .map(|cr| {
            cr.get("requestedAtMs")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(0)
        });
    {
        let _guard = RECORD_WRITE_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let dir = visual_pages_dir(gxserver_state_dir);
        fs::create_dir_all(&dir)?;
        let html_path = dir.join(format!("{id}.html"));
        fs::write(&html_path, html)?;
        if let Some((len, secs, nanos)) = html_fingerprint(&html_path) {
            let parsed_questions = super::questions::parse_questions(html);
            record["indexedQuestionTags"] = json!(super::questions::tags_of(&parsed_questions));
            record["indexedHtmlLen"] = json!(len);
            record["indexedHtmlMtimeSecs"] = json!(secs);
            record["indexedHtmlMtimeNanos"] = json!(nanos);
        }
        write_record(gxserver_state_dir, id, &record)?;
        super::gone::forget(gxserver_state_dir, id);
        // Windows syncs only a file that is open for writing.
        let mut open = fs::File::options();
        for path in [html_path, record_path(gxserver_state_dir, id)] {
            open.write(true).open(path)?.sync_all()?;
        }
        // And their names, which Windows keeps safe by itself.
        #[cfg(not(windows))]
        fs::File::open(&dir)?.sync_all()?;
    }
    if let Some(req_ms) = change_request_ms {
        super::user_actions::note_active_change_request(gxserver_state_dir, id, req_ms);
    }
    Ok(())
}

/// Exact file fingerprint (`len`, modification time seconds + subsec nanos) tying
/// `indexedQuestionTags` in `<id>.json` to the exact `<id>.html` version on disk.
fn html_fingerprint(path: &Path) -> Option<(u64, u64, u32)> {
    let metadata = fs::metadata(path).ok()?;
    let modified = metadata.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
    Some((metadata.len(), modified.as_secs(), modified.subsec_nanos()))
}

/// When the file at `path` was last changed, in milliseconds since the epoch.
pub(super) fn source_modified_ms(path: &Path) -> Option<u64> {
    let modified = fs::metadata(path).ok()?.modified().ok()?;
    let millis = modified.duration_since(UNIX_EPOCH).ok()?.as_millis();
    u64::try_from(millis).ok()
}

/// Replaces a published page's HTML with its file prepared again (`source.rs`), keeping its id,
/// and notes the file's time on the record. The page's picture is marked out of date so the
/// desktop takes a new one the next time it shows the page.
pub(super) fn replace_page_html(
    gxserver_state_dir: &Path,
    id: &str,
    html: &str,
    source_modified_ms: Option<u64>,
) -> Result<(), StoreAnswersError> {
    let _guard = RECORD_WRITE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut record = read_record(gxserver_state_dir, id).ok_or(StoreAnswersError::NotFound)?;
    let path = visual_pages_dir(gxserver_state_dir).join(format!("{id}.html"));
    let stored = fs::read_to_string(&path).unwrap_or_default();
    let html = &super::question_numbers::keep_question_numbers(&stored, html);
    let html = &super::section_numbers::keep_section_numbers(&stored, html);
    let temporary = path.with_extension("html.tmp");
    fs::write(&temporary, html)
        .and_then(|()| fs::rename(&temporary, &path))
        .map_err(StoreAnswersError::Io)?;
    if let Some((len, secs, nanos)) = html_fingerprint(&path) {
        let parsed_questions = super::questions::parse_questions(html);
        record["indexedQuestionTags"] = json!(super::questions::tags_of(&parsed_questions));
        record["indexedHtmlLen"] = json!(len);
        record["indexedHtmlMtimeSecs"] = json!(secs);
        record["indexedHtmlMtimeNanos"] = json!(nanos);
    } else if let Some(obj) = record.as_object_mut() {
        obj.remove("indexedQuestionTags");
        obj.remove("indexedHtmlLen");
        obj.remove("indexedHtmlMtimeSecs");
        obj.remove("indexedHtmlMtimeNanos");
    }
    record["sourceModifiedMs"] = json!(source_modified_ms);
    record["refreshedAt"] =
        json!(chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
    record["thumbnailOutdated"] = json!(true);
    write_record(gxserver_state_dir, id, &record).map_err(StoreAnswersError::Io)
}

/// Question tags indexed onto `<id>.json` at publish/refresh time (`W748 P1`).
/// Only trusted when `<id>.html` exists and matches the exact recorded `(len, mtime)` fingerprint
/// and every array entry is a valid non-empty string; otherwise returns `None` so callers fall
/// back to reading `<id>.html` (including returning `ReadFailed` when `<id>.html` is missing).
pub(super) fn indexed_question_tags(
    gxserver_state_dir: &Path,
    id: &str,
    record: &serde_json::Value,
) -> Option<Vec<String>> {
    if !is_page_id(id) {
        return None;
    }
    let html_path = visual_pages_dir(gxserver_state_dir).join(format!("{id}.html"));
    let (len, secs, nanos) = html_fingerprint(&html_path)?;
    if record
        .get("indexedHtmlLen")
        .and_then(serde_json::Value::as_u64)
        != Some(len)
        || record
            .get("indexedHtmlMtimeSecs")
            .and_then(serde_json::Value::as_u64)
            != Some(secs)
        || record
            .get("indexedHtmlMtimeNanos")
            .and_then(serde_json::Value::as_u64)
            != Some(u64::from(nanos))
    {
        return None;
    }
    let array = record.get("indexedQuestionTags")?.as_array()?;
    let mut tags = Vec::with_capacity(array.len());
    for entry in array {
        let tag = entry.as_str()?.trim();
        if tag.is_empty() {
            return None;
        }
        tags.push(tag.to_string());
    }
    Some(tags)
}

pub(super) fn read_page(gxserver_state_dir: &Path, id: &str) -> Option<Vec<u8>> {
    if !is_page_id(id) {
        return None;
    }
    fs::read(visual_pages_dir(gxserver_state_dir).join(format!("{id}.html"))).ok()
}

fn record_path(gxserver_state_dir: &Path, id: &str) -> PathBuf {
    visual_pages_dir(gxserver_state_dir).join(format!("{id}.json"))
}

struct CachedSamePage {
    len: u64,
    modified_a: Option<SystemTime>,
    modified_b: Option<SystemTime>,
    used: u64,
    same: bool,
}

#[derive(Default)]
struct SamePageCache {
    entries: HashMap<(PathBuf, PathBuf), CachedSamePage>,
    clock: u64,
}

const SAME_PAGE_CACHE_LIMIT: usize = 1024;

fn same_page_cache() -> &'static Mutex<SamePageCache> {
    static CACHE: OnceLock<Mutex<SamePageCache>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

/// Whether two stored pages hold the very same HTML.
pub(crate) fn same_page_content(gxserver_state_dir: &Path, a: &str, b: &str) -> bool {
    if !is_page_id(a) || !is_page_id(b) {
        return false;
    }
    let dir = visual_pages_dir(gxserver_state_dir);
    let path_a = dir.join(format!("{a}.html"));
    if a.eq_ignore_ascii_case(b) {
        return fs::metadata(&path_a).is_ok();
    }
    let path_b = dir.join(format!("{b}.html"));
    let (Ok(meta_a), Ok(meta_b)) = (fs::metadata(&path_a), fs::metadata(&path_b)) else {
        return false;
    };
    let len = meta_a.len();
    if meta_b.len() != len {
        return false;
    }
    let (key, modified_a, modified_b) = if path_a <= path_b {
        (
            (path_a, path_b),
            meta_a.modified().ok(),
            meta_b.modified().ok(),
        )
    } else {
        (
            (path_b, path_a),
            meta_b.modified().ok(),
            meta_a.modified().ok(),
        )
    };
    if let Ok(mut cache) = same_page_cache().lock() {
        cache.clock += 1;
        let clock = cache.clock;
        if let Some(entry) = cache.entries.get_mut(&key) {
            if entry.len == len && entry.modified_a == modified_a && entry.modified_b == modified_b
            {
                entry.used = clock;
                return entry.same;
            }
        }
    }
    // Read after the stat: a file replaced in between is newer than the stamp kept with it, so the
    // next call compares it again rather than keeping an old result.
    let same = fs::read(&key.0)
        .ok()
        .is_some_and(|page| fs::read(&key.1).ok() == Some(page));
    if let Ok(mut cache) = same_page_cache().lock() {
        cache.clock += 1;
        let used = cache.clock;
        if cache.entries.len() >= SAME_PAGE_CACHE_LIMIT && !cache.entries.contains_key(&key) {
            if let Some(oldest) = cache
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.used)
                .map(|(k, _)| k.clone())
            {
                cache.entries.remove(&oldest);
            }
        }
        cache.entries.insert(
            key,
            CachedSamePage {
                len,
                modified_a,
                modified_b,
                used,
                same,
            },
        );
    }
    same
}

/// Whether a page with this id is stored here, checked before a route that takes a body reads it.
pub(crate) fn page_exists(gxserver_state_dir: &Path, id: &str) -> bool {
    is_page_id(id) && record_path(gxserver_state_dir, id).is_file()
}

struct CachedRecord {
    len: u64,
    modified: Option<SystemTime>,
    used: u64,
    record: Arc<serde_json::Value>,
}

#[derive(Default)]
struct RecordCache {
    entries: HashMap<PathBuf, CachedRecord>,
    clock: u64,
}

const RECORD_CACHE_LIMIT: usize = 1024;

fn record_cache() -> &'static Mutex<RecordCache> {
    static CACHE: OnceLock<Mutex<RecordCache>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

fn invalidate_record_cache(path: &Path) {
    if let Ok(mut cache) = record_cache().lock() {
        cache.entries.remove(path);
    }
}

fn store_record_cache(path: &Path, record: Arc<serde_json::Value>) {
    let Ok(metadata) = fs::metadata(path) else {
        invalidate_record_cache(path);
        return;
    };
    let (len, modified) = (metadata.len(), metadata.modified().ok());
    if let Ok(mut cache) = record_cache().lock() {
        cache.clock += 1;
        let used = cache.clock;
        if cache.entries.len() >= RECORD_CACHE_LIMIT && !cache.entries.contains_key(path) {
            if let Some(oldest) = cache
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.used)
                .map(|(key, _)| key.clone())
            {
                cache.entries.remove(&oldest);
            }
        }
        cache.entries.insert(
            path.to_path_buf(),
            CachedRecord {
                len,
                modified,
                used,
                record,
            },
        );
    }
}

/// Whether the page `id` has no file or no record any more (deleted with its age or its
/// retirement, `prune_old_pages`), so its address only says it is gone. One that cannot be read
/// right now is not gone, nor is one whose whole folder is missing.
pub(crate) fn is_page_gone(gxserver_state_dir: &Path, id: &str) -> bool {
    let dir = visual_pages_dir(gxserver_state_dir);
    let missing = |extension: &str| {
        matches!(
            dir.join(format!("{id}.{extension}")).try_exists(),
            Ok(false)
        )
    };
    is_page_id(id) && (missing("html") || missing("json")) && dir.is_dir()
}

pub(super) enum RecordRead {
    Found(Arc<serde_json::Value>),
    Missing,
    ReadFailed,
}

/// Cached read of `<id>.json`, validated against the file's length and modification time so
/// unchanged polls (such as `/api/readVisualPageSource`) avoid re-reading and re-parsing JSON,
/// while distinguishing absent records from transient read/parse failures.
pub(super) fn read_record_shared_checked(gxserver_state_dir: &Path, id: &str) -> RecordRead {
    if !is_page_id(id) {
        return RecordRead::Missing;
    }
    let path = record_path(gxserver_state_dir, id);
    let metadata = match fs::metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            invalidate_record_cache(&path);
            return RecordRead::Missing;
        }
        Err(_) => return RecordRead::ReadFailed,
    };
    let (len, modified) = (metadata.len(), metadata.modified().ok());
    if let Ok(mut cache) = record_cache().lock() {
        cache.clock += 1;
        let clock = cache.clock;
        if let Some(entry) = cache.entries.get_mut(&path) {
            if entry.len == len && entry.modified == modified {
                entry.used = clock;
                return RecordRead::Found(with_moved_owner(Arc::clone(&entry.record)));
            }
        }
    }
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            invalidate_record_cache(&path);
            return RecordRead::Missing;
        }
        Err(_) => return RecordRead::ReadFailed,
    };
    let Ok(parsed) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        return RecordRead::ReadFailed;
    };
    let record = Arc::new(parsed);
    if let Ok(mut cache) = record_cache().lock() {
        if cache.entries.len() >= RECORD_CACHE_LIMIT && !cache.entries.contains_key(&path) {
            if let Some(oldest) = cache
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.used)
                .map(|(key, _)| key.clone())
            {
                cache.entries.remove(&oldest);
            }
        }
        let used = cache.clock;
        cache.entries.insert(
            path,
            CachedRecord {
                len,
                modified,
                used,
                record: Arc::clone(&record),
            },
        );
    }
    RecordRead::Found(with_moved_owner(record))
}

/// The record with the chats it names pointed at where they moved.
///
/// CDXC:LivePages 2026-12-25 WHY:
/// A page's file names its chat by its ref, which a move to another project changes. Read as stored, the moved chat no longer owned its own page: an open question turned "Withdrawn" and left the Inbox, and answers sent from it never reached the agent. The record is followed here, where every reader gets it, so pages of chats that moved before this fix count too, and the next write stores the new ref.
pub(super) fn with_moved_owner(record: Arc<serde_json::Value>) -> Arc<serde_json::Value> {
    const OWNERS: [&str; 4] = [
        "/sessionRef",
        "/replyToSessionRef",
        "/fromThread/globalRef",
        "/changeRequest/targetRef",
    ];
    let moved: Vec<(&str, String)> = OWNERS
        .into_iter()
        .filter_map(|at| {
            let owner = record.pointer(at)?.as_str()?;
            Some((at, crate::no_project::moved_refs::followed_ref(owner)?))
        })
        .collect();
    if moved.is_empty() {
        return record;
    }
    let mut followed = (*record).clone();
    for (at, owner) in moved {
        if let Some(value) = followed.pointer_mut(at) {
            *value = json!(owner);
        }
        if at == "/fromThread/globalRef" {
            if let (Some(project), Some(session)) =
                crate::agent_hooks::probing::parse_global_session_ref(&owner)
            {
                if let Some(from) = followed
                    .get_mut("fromThread")
                    .and_then(serde_json::Value::as_object_mut)
                {
                    from.insert("projectId".to_string(), json!(project));
                    from.insert("sessionId".to_string(), json!(session));
                }
            }
        }
    }
    Arc::new(followed)
}

/// Cached read of `<id>.json`, validated against the file's length and modification time so
/// unchanged polls (such as `/api/readVisualPageSource`) avoid re-reading and re-parsing JSON.
pub(super) fn read_record_shared(
    gxserver_state_dir: &Path,
    id: &str,
) -> Option<Arc<serde_json::Value>> {
    match read_record_shared_checked(gxserver_state_dir, id) {
        RecordRead::Found(record) => Some(record),
        RecordRead::Missing | RecordRead::ReadFailed => None,
    }
}

/// A record read without the shared cache, for a pass over every page: the cache holds fewer
/// records than there are pages, so such a pass would push out the ones chats are showing.
pub(super) fn read_record_uncached(
    gxserver_state_dir: &Path,
    id: &str,
) -> Option<Arc<serde_json::Value>> {
    let bytes = fs::read(record_path(gxserver_state_dir, id)).ok()?;
    let record = serde_json::from_slice(&bytes).ok()?;
    Some(with_moved_owner(Arc::new(record)))
}

pub(super) fn read_record(gxserver_state_dir: &Path, id: &str) -> Option<serde_json::Value> {
    read_record_shared(gxserver_state_dir, id).map(|record| (*record).clone())
}

/// The file the page was published from, as `ghostex show` named it (`sourcePath` on its
/// record), or `None` for a page published from no file or before files were kept. Two pages with
/// the same one are versions of the same file (the starred pages,
/// server/src/session_chat_open_questions/starred_pages.rs `set_starred`).
pub(crate) fn page_source_path(gxserver_state_dir: &Path, id: &str) -> Option<String> {
    read_record_shared(gxserver_state_dir, id)?
        .get("sourcePath")
        .and_then(serde_json::Value::as_str)
        .filter(|path| !path.is_empty())
        .map(str::to_string)
}

/// The global session ref stored on `<id>.json` (`sessionRef`), when set.
pub(crate) fn page_session_ref(gxserver_state_dir: &Path, id: &str) -> Option<String> {
    read_record_shared(gxserver_state_dir, id)?
        .get("sessionRef")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

/// Metadata snapshot of one stored Live page for coordinator import (`coordinators/import.rs`).
#[derive(Clone, Debug)]
pub(crate) struct ImportPageRecord {
    pub(crate) id: String,
    pub(crate) title: String,
    pub(crate) created_at: String,
    pub(crate) session_ref: String,
    pub(crate) source_path: Option<String>,
    pub(crate) awaits_seen: bool,
    pub(crate) answered: bool,
    pub(crate) retired: bool,
    pub(crate) linked_from: Option<String>,
    pub(crate) reply_to_session_ref: Option<String>,
}

pub(crate) fn read_import_page_record(
    gxserver_state_dir: &Path,
    id: &str,
) -> Option<ImportPageRecord> {
    let record = read_record(gxserver_state_dir, id)?;
    let str_field = |key: &str| {
        record
            .get(key)
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_string)
    };
    let awaits_seen = record
        .get("awaitsSeen")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    Some(ImportPageRecord {
        id: id.to_string(),
        title: str_field("title").unwrap_or_else(|| "Untitled page".to_string()),
        created_at: str_field("createdAt").unwrap_or_default(),
        session_ref: str_field("sessionRef").unwrap_or_default(),
        source_path: str_field("sourcePath"),
        awaits_seen,
        answered: str_field("answeredAt").is_some(),
        retired: str_field("retiredAt").is_some(),
        linked_from: str_field("linkedFrom"),
        reply_to_session_ref: reply_session_ref(&record).map(str::to_string),
    })
}

/// Repoints an active page's `<id>.json` `sessionRef` in place from `from_session_ref` to
/// `new_session_ref` (under `RECORD_WRITE_LOCK`) so `/visual/<id>`, drafts, scroll position, and
/// thumbnails stay intact while future answers/refreshes/digests route to the new coordinator.
pub(crate) fn repoint_page_session(
    gxserver_state_dir: &Path,
    id: &str,
    new_session_ref: &str,
    from_session_ref: &str,
) -> std::io::Result<bool> {
    let _guard = RECORD_WRITE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(mut record) = read_record(gxserver_state_dir, id) else {
        return Ok(false);
    };
    record["sessionRef"] = json!(new_session_ref);
    if !from_session_ref.is_empty() {
        record["importedFromSessionRef"] = json!(from_session_ref);
    }
    record["importedAt"] =
        json!(chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
    write_record(gxserver_state_dir, id, &record)?;
    Ok(true)
}

pub(super) enum StoreAnswersError {
    NotFound,
    /// The page already holds answers, sent at this time.
    AlreadyAnswered(String),
    Io(std::io::Error),
}

/// Stores the reader's answers on the page's record, once: the first submission wins, so a page
/// cannot type a stream of answers into the agent.
#[cfg(test)]
pub(super) fn store_answers(
    gxserver_state_dir: &Path,
    id: &str,
    answers: &serde_json::Value,
) -> Result<serde_json::Value, StoreAnswersError> {
    store_composed_answers(gxserver_state_dir, id, |_| Some((answers.clone(), None)))?
        .ok_or(StoreAnswersError::NotFound)
}

/// [`store_answers`] whose answers, and the job that hands them to the agent, `compose` makes from the record as it is
/// at that moment, so a card another device sent on its own a moment before is never sent twice
/// (cards.rs `take_rest`). `compose` may change the record too; nothing is stored, and the result is
/// `None`, when it gives none.
pub(super) fn store_composed_answers(
    gxserver_state_dir: &Path,
    id: &str,
    compose: impl FnOnce(
        &mut serde_json::Value,
    ) -> Option<(serde_json::Value, Option<super::delivery::Delivery>)>,
) -> Result<Option<serde_json::Value>, StoreAnswersError> {
    let _guard = RECORD_WRITE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    store_composed_answers_locked(gxserver_state_dir, id, compose)
}

/// [`store_composed_answers`] for answers that `sent_from`, the version `id` replaced, handed on:
/// that page is still open somewhere and shows them as sent. Both are written before anyone else
/// can read or change either, so a second try from there finds them sent.
pub(super) fn store_handed_on_answers(
    gxserver_state_dir: &Path,
    id: &str,
    sent_from: &str,
    compose: impl FnOnce(
        &mut serde_json::Value,
    ) -> Option<(serde_json::Value, Option<super::delivery::Delivery>)>,
) -> Result<Option<serde_json::Value>, StoreAnswersError> {
    let _guard = RECORD_WRITE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let stored = store_composed_answers_locked(gxserver_state_dir, id, compose)?;
    if let Some(record) = &stored {
        let answers = record["answers"].clone();
        let _ =
            store_composed_answers_locked(gxserver_state_dir, sent_from, |_| Some((answers, None)));
    }
    Ok(stored)
}

/// The write itself, with [`RECORD_WRITE_LOCK`] held by the caller.
fn store_composed_answers_locked(
    gxserver_state_dir: &Path,
    id: &str,
    compose: impl FnOnce(
        &mut serde_json::Value,
    ) -> Option<(serde_json::Value, Option<super::delivery::Delivery>)>,
) -> Result<Option<serde_json::Value>, StoreAnswersError> {
    let mut record = read_record(gxserver_state_dir, id).ok_or(StoreAnswersError::NotFound)?;
    if let Some(answered_at) = record.get("answeredAt").and_then(serde_json::Value::as_str) {
        return Err(StoreAnswersError::AlreadyAnswered(answered_at.to_string()));
    }
    let Some((answers, delivery)) = compose(&mut record) else {
        return Ok(None);
    };
    record["answers"] = answers;
    // `compose` gives the time itself when the page counts as answered as before (take_back.rs).
    if !record["answeredAt"].is_string() {
        record["answeredAt"] =
            json!(chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
    }
    // The answers replace the draft they were written from.
    if let Some(fields) = record.as_object_mut() {
        fields.remove("draft");
        fields.remove("draftEditedAt");
    }
    if let Some(delivery) = delivery {
        record["answerDeliveries"]["owner"] = json!(delivery);
    }
    write_answers_record(gxserver_state_dir, id, &record).map_err(StoreAnswersError::Io)?;
    Ok(Some(record))
}

/// Maximum number of outside visitor answer records stored per Live page.
const MAX_OUTSIDE_ANSWER_RECORDS: usize = 50;

/// Records answers submitted by an outside visitor through a shared Live page link, without
/// marking `answeredAt` on the page so the owner can still answer or override and multiple
/// outside visitors can each submit their own answers. Returns when they were stored, and whether
/// that was now: one sent again is not stored twice.
pub(super) fn store_outside_answers(
    gxserver_state_dir: &Path,
    id: &str,
    by: &str,
    answers: &serde_json::Value,
    delivery_id: &str,
    delivery: &super::delivery::Delivery,
) -> Result<(String, bool), StoreAnswersError> {
    let _guard = RECORD_WRITE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut record = read_record(gxserver_state_dir, id).ok_or(StoreAnswersError::NotFound)?;
    if let Some(previous) = record["outsideAnswers"].as_array().and_then(|entries| {
        entries
            .iter()
            .find(|entry| entry["deliveryId"].as_str() == Some(delivery_id))
    }) {
        let at = previous["answeredAt"].as_str().unwrap_or_default();
        return Ok((at.to_string(), false));
    }
    let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let entry = json!({
        "by": by,
        "deliveryId": delivery_id,
        "answeredAt": now,
        "answers": answers,
    });
    let Some(fields) = record.as_object_mut() else {
        return Err(StoreAnswersError::NotFound);
    };
    fields.entry("outsideAnswers").or_insert_with(|| json!([]));
    let Some(array) = record["outsideAnswers"].as_array() else {
        return Err(StoreAnswersError::NotFound);
    };
    if array.len() >= MAX_OUTSIDE_ANSWER_RECORDS {
        let drop_at = array
            .iter()
            .position(|entry| {
                let key = entry["deliveryId"].as_str().unwrap_or_default();
                record["answerDeliveries"][key].is_null()
            })
            .ok_or_else(|| {
                let message = "This page has too many answers waiting to be sent. Try again later.";
                StoreAnswersError::Io(std::io::Error::other(message))
            })?;
        if let Some(entries) = record["outsideAnswers"].as_array_mut() {
            entries.remove(drop_at);
        }
    }
    if let Some(entries) = record["outsideAnswers"].as_array_mut() {
        entries.push(entry);
    }
    record["answerDeliveries"][delivery_id] = json!(delivery);
    write_answers_record(gxserver_state_dir, id, &record).map_err(StoreAnswersError::Io)?;
    Ok((now, true))
}

/// Edits one job alongside the answers, under the same lock used by drafts and submissions.
pub(super) fn update_answer_delivery(
    root: &Path,
    page_id: &str,
    delivery_id: &str,
    update: impl FnOnce(&mut super::delivery::Delivery) -> bool,
) -> Result<Option<super::delivery::Delivery>, StoreAnswersError> {
    let _guard = RECORD_WRITE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut record = read_record(root, page_id).ok_or(StoreAnswersError::NotFound)?;
    let Some(jobs) = record["answerDeliveries"].as_object_mut() else {
        return Ok(None);
    };
    let Some(mut delivery) = jobs
        .get(delivery_id)
        .cloned()
        .and_then(|job| serde_json::from_value::<super::delivery::Delivery>(job).ok())
    else {
        return Ok(None);
    };
    if !update(&mut delivery) {
        return Ok(None);
    }
    if delivery.delivered {
        jobs.remove(delivery_id);
        if delivery_id == "owner" {
            record["queuedAt"] = json!(crate::presentation::now_iso());
        }
    } else {
        jobs.insert(delivery_id.to_string(), json!(delivery));
    }
    write_record(root, page_id, &record).map_err(StoreAnswersError::Io)?;
    Ok(Some(delivery))
}

/// On a page whose draft was once saved or cleared without `editedAt`: the reader did something there,
/// also when nothing else on the record shows it (draft_carry.rs `holds_own_edits`).
pub(super) const DRAFT_UNDATED: &str = "draftUndated";

/// Keeps what the reader has picked and written so far on the page's record, so closing and
/// reopening the page (or a restart) brings it back; `null` forgets it. A page that was answered
/// keeps its answers instead.
///
/// `edited_at` is when the reader made the edit the draft ends with (the page's clock, in ms),
/// kept as `draftEditedAt`. A draft from an earlier edit than the one stored is not written and
/// `Ok(false)` says so: an older save that lands late (a retry, the beacon of a page that went
/// away) never replaces newer text. A draft without one (an older page script, the phone's
/// pending draft) is written as before.
pub(super) fn store_draft(
    gxserver_state_dir: &Path,
    id: &str,
    draft: &serde_json::Value,
    edited_at: Option<u64>,
) -> Result<bool, StoreAnswersError> {
    let _guard = RECORD_WRITE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut record = read_record(gxserver_state_dir, id).ok_or(StoreAnswersError::NotFound)?;
    if let Some(answered_at) = record.get("answeredAt").and_then(serde_json::Value::as_str) {
        return Err(StoreAnswersError::AlreadyAnswered(answered_at.to_string()));
    }
    let stored_at = record
        .get("draftEditedAt")
        .and_then(serde_json::Value::as_u64);
    if let (Some(edited_at), Some(stored_at)) = (edited_at, stored_at) {
        if edited_at < stored_at {
            return Ok(false);
        }
    }
    let Some(fields) = record.as_object_mut() else {
        return Err(StoreAnswersError::NotFound);
    };
    if draft.is_null() {
        fields.remove("draft");
    } else {
        fields.insert("draft".to_string(), draft.clone());
    }
    match edited_at {
        Some(edited_at) => {
            fields.insert("draftEditedAt".to_string(), json!(edited_at));
        }
        None => {
            fields.remove("draftEditedAt");
            fields.insert(DRAFT_UNDATED.to_string(), json!(true));
        }
    }
    write_record(gxserver_state_dir, id, &record).map_err(StoreAnswersError::Io)?;
    Ok(true)
}

/// Keeps where the reader left the page (`scroll.rs`), in pixels from its top. An unchanged
/// position is not written again.
pub(super) fn store_scroll(
    gxserver_state_dir: &Path,
    id: &str,
    y: u64,
) -> Result<(), StoreAnswersError> {
    let _guard = RECORD_WRITE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut record = read_record(gxserver_state_dir, id).ok_or(StoreAnswersError::NotFound)?;
    if record.get("scrollY").and_then(serde_json::Value::as_u64) == Some(y) {
        return Ok(());
    }
    record["scrollY"] = json!(y);
    write_record(gxserver_state_dir, id, &record).map_err(StoreAnswersError::Io)
}

/// Whether the reader has had page `id` on screen and scrolled it ([`store_scroll`]). A page closed
/// before it knew its place may have saved 0, which proves nothing.
pub(crate) fn was_scrolled(gxserver_state_dir: &Path, id: &str) -> bool {
    read_record(gxserver_state_dir, id)
        .is_some_and(|record| record.get("scrollY").and_then(serde_json::Value::as_u64) > Some(0))
}

/// Notes on the record that the reader closed the old-layout notice (notice.rs). Closing it again
/// keeps the first time.
pub(super) fn dismiss_layout_notice(
    gxserver_state_dir: &Path,
    id: &str,
) -> Result<(), StoreAnswersError> {
    let _guard = RECORD_WRITE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut record = read_record(gxserver_state_dir, id).ok_or(StoreAnswersError::NotFound)?;
    if record.get("layoutNoticeDismissedAt").is_some() {
        return Ok(());
    }
    record["layoutNoticeDismissedAt"] =
        json!(chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
    write_record(gxserver_state_dir, id, &record).map_err(StoreAnswersError::Io)
}

/// Marks a page just published as waiting until the reader marks it seen (`awaitsSeen`,
/// publish.rs).
pub(super) fn note_awaits_seen(
    gxserver_state_dir: &Path,
    id: &str,
) -> Result<(), StoreAnswersError> {
    let _guard = RECORD_WRITE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut record = read_record(gxserver_state_dir, id).ok_or(StoreAnswersError::NotFound)?;
    record["awaitsSeen"] = json!(true);
    write_record(gxserver_state_dir, id, &record).map_err(StoreAnswersError::Io)
}

/// Marks a page that shows pictures or a video, which gives its row in the Inbox's Review a picture for an icon.
pub(super) fn note_has_pictures(
    gxserver_state_dir: &Path,
    id: &str,
) -> Result<(), StoreAnswersError> {
    let _guard = RECORD_WRITE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut record = read_record(gxserver_state_dir, id).ok_or(StoreAnswersError::NotFound)?;
    record["hasPictures"] = json!(true);
    write_record(gxserver_state_dir, id, &record).map_err(StoreAnswersError::Io)
}

/// Marks a page as fulfilling an explicit coming-page request (`start-thread --page`), preserved
/// across same-file and `--replaces` republishes so Inbox `Statuses` prioritizes it above auto
/// proof pages (CDXC:Coordinators 2026-12-09, W151 Q1059).
pub(super) fn note_requested_page(
    gxserver_state_dir: &Path,
    id: &str,
) -> Result<(), StoreAnswersError> {
    let _guard = RECORD_WRITE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut record = read_record(gxserver_state_dir, id).ok_or(StoreAnswersError::NotFound)?;
    record["requested"] = json!(true);
    write_record(gxserver_state_dir, id, &record).map_err(StoreAnswersError::Io)
}

/// Records what stored page `id` is for (`purpose`: request, approved-design, preview or report),
/// as its publishing agent declared it, so a Finished card linking it can say so
/// (coordinators/link_purpose.rs); `false` when the page is not stored. Older gxservers and clients
/// ignore the key.
pub(crate) fn note_page_purpose(
    gxserver_state_dir: &Path,
    id: &str,
    purpose: crate::coordinators::LinkPurpose,
) -> bool {
    let _guard = RECORD_WRITE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(mut record) = read_record(gxserver_state_dir, id) else {
        return false;
    };
    record["purpose"] = json!(purpose.as_str());
    write_record(gxserver_state_dir, id, &record).is_ok()
}

/// The declared purpose of stored page `id`, or `None` when none was declared.
pub(crate) fn page_purpose(
    gxserver_state_dir: &Path,
    id: &str,
) -> Option<crate::coordinators::LinkPurpose> {
    read_record_shared(gxserver_state_dir, id)?
        .get("purpose")
        .and_then(serde_json::Value::as_str)
        .and_then(crate::coordinators::LinkPurpose::parse)
}

/// Whether stored page `id` was marked as fulfilling an explicit coming-page request.
pub(super) fn is_requested_page(gxserver_state_dir: &Path, id: &str) -> bool {
    read_record(gxserver_state_dir, id)
        .is_some_and(|record| record.get("requested") == Some(&serde_json::Value::Bool(true)))
}

/// When stored page `id` was answered or marked read via its own footer (`answeredAt`, epoch ms).
pub(crate) fn page_answered_at_ms(gxserver_state_dir: &Path, id: &str) -> Option<i64> {
    let record = super::gone::record_or_note(gxserver_state_dir, id)?;
    let raw = record.get("answeredAt")?.as_str()?;
    chrono::DateTime::parse_from_rfc3339(raw)
        .ok()
        .map(|at| at.timestamp_millis())
}

/// The worker or thread session ref a page record answers to: `replyToSessionRef` when present,
/// falling back to `fromThread.globalRef` on non-status pages (`awaitsSeen != true`) so already-open
/// word-tagged or script-only worker pages still route back to the session that made them while
/// status pages keep their existing owner routing.
pub(super) fn reply_session_ref(record: &serde_json::Value) -> Option<&str> {
    record
        .get("replyToSessionRef")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|reference| !reference.is_empty())
        .or_else(|| {
            if record.get("awaitsSeen") == Some(&serde_json::Value::Bool(true)) {
                return None;
            }
            record
                .pointer("/fromThread/globalRef")
                .and_then(serde_json::Value::as_str)
                .map(str::trim)
                .filter(|reference| !reference.is_empty())
        })
}

/// Records additive worker-thread origin metadata on a page published directly into its parent
/// coordinator's Inbox (Coordinators v2). Older clients ignore both keys.
pub(super) fn note_thread_origin(
    gxserver_state_dir: &Path,
    id: &str,
    from_thread: serde_json::Value,
    reply_to_session_ref: Option<&str>,
) -> Result<(), StoreAnswersError> {
    let _guard = RECORD_WRITE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut record = read_record(gxserver_state_dir, id).ok_or(StoreAnswersError::NotFound)?;
    record["fromThread"] = from_thread;
    if let Some(reply_ref) = reply_to_session_ref.filter(|r| !r.trim().is_empty()) {
        record["replyToSessionRef"] = json!(reply_ref);
    }
    write_record(gxserver_state_dir, id, &record).map_err(StoreAnswersError::Io)
}

/// Returns the additive `fromThread` object stored on a direct worker-published Live page, when
/// present with a non-empty `title` (used by `session_chat_resources` so desktop and phone Statuses
/// rows show the originating worker thread's name).
pub(crate) fn page_from_thread(gxserver_state_dir: &Path, id: &str) -> Option<serde_json::Value> {
    let record = read_record(gxserver_state_dir, id)?;
    let from = record.get("fromThread")?.as_object()?;
    let title = from.get("title")?.as_str()?.trim();
    if title.is_empty() {
        return None;
    }
    Some(serde_json::Value::Object(from.clone()))
}

/// Replaces the record whole (written beside it, then renamed), so a reader never sees half.
static PAGE_RECORDS_GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// Monotonic generation bumped whenever any visual page record or answer record is written.
pub(crate) fn page_records_generation() -> u64 {
    PAGE_RECORDS_GENERATION.load(std::sync::atomic::Ordering::Acquire)
}

/// A chat moved, so what was worked out from the records' owners is worked out again.
pub(crate) fn note_page_owners_moved() {
    PAGE_RECORDS_GENERATION.fetch_add(1, std::sync::atomic::Ordering::Release);
}

fn write_record(
    gxserver_state_dir: &Path,
    id: &str,
    record: &serde_json::Value,
) -> std::io::Result<()> {
    let path = record_path(gxserver_state_dir, id);
    let temporary = path.with_extension("json.tmp");
    fs::write(
        &temporary,
        serde_json::to_vec_pretty(record).unwrap_or_default(),
    )
    .and_then(|()| fs::rename(&temporary, &path))?;
    store_record_cache(&path, Arc::new(record.clone()));
    super::take_back::note_written(gxserver_state_dir, id, record);
    PAGE_RECORDS_GENERATION.fetch_add(1, std::sync::atomic::Ordering::Release);
    Ok(())
}

/// A successful submission acknowledges that the answers and delivery job reached disk together.
fn write_answers_record(
    gxserver_state_dir: &Path,
    id: &str,
    record: &serde_json::Value,
) -> std::io::Result<()> {
    use std::io::Write;
    let path = record_path(gxserver_state_dir, id);
    let temporary = path.with_extension("json.tmp");
    let mut file = fs::File::create(&temporary)?;
    file.write_all(&serde_json::to_vec_pretty(record)?)?;
    file.sync_all()?;
    drop(file);
    fs::rename(&temporary, &path)?;
    #[cfg(unix)]
    fs::File::open(visual_pages_dir(gxserver_state_dir))?.sync_all()?;
    store_record_cache(&path, Arc::new(record.clone()));
    super::take_back::note_written(gxserver_state_dir, id, record);
    PAGE_RECORDS_GENERATION.fetch_add(1, std::sync::atomic::Ordering::Release);
    Ok(())
}

/// Notes on the record that a picture of the page was just stored (`thumbnail.rs`), and whether the
/// page was already answered when it was taken. Returns the updated record.
pub(super) fn note_thumbnail(
    gxserver_state_dir: &Path,
    id: &str,
    answered: bool,
    theme: Option<&str>,
    transparent: bool,
) -> Result<serde_json::Value, StoreAnswersError> {
    let _guard = RECORD_WRITE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut record = read_record(gxserver_state_dir, id).ok_or(StoreAnswersError::NotFound)?;
    record["thumbnailAt"] =
        json!(chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
    record["thumbnailAnswered"] = json!(answered);
    match theme {
        Some("dark") => record["thumbnailDarkTransparent"] = json!(transparent),
        Some("light") => record["thumbnailLightTransparent"] = json!(transparent),
        _ => {
            if let Some(fields) = record.as_object_mut() {
                fields.remove("thumbnailDarkTransparent");
                fields.remove("thumbnailLightTransparent");
            }
        }
    }
    if let Some(fields) = record.as_object_mut() {
        fields.remove("thumbnailOutdated");
    }
    write_record(gxserver_state_dir, id, &record).map_err(StoreAnswersError::Io)?;
    Ok(record)
}

/// Notes on the record how handing the answers to the agent went: queued (`queuedAt`) or why not.
pub(super) fn note_delivery(gxserver_state_dir: &Path, id: &str, error: Option<&str>) {
    let _guard = RECORD_WRITE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(mut record) = read_record(gxserver_state_dir, id) else {
        return;
    };
    let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    match error {
        None => record["queuedAt"] = json!(now),
        Some(error) => record["deliveryError"] = json!(clip_chars(error, 500)),
    }
    let _ = write_record(gxserver_state_dir, id, &record);
}

/// Changes one record under the write lock: `change` gets the record as it is on disk now and
/// returns whether it changed anything, in which case it is written back. `None` when the page has
/// no record or `change` left it as it was.
pub(super) fn update_record<R>(
    gxserver_state_dir: &Path,
    id: &str,
    change: impl FnOnce(&mut serde_json::Value) -> Option<R>,
) -> Option<R> {
    let _guard = RECORD_WRITE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut record = read_record(gxserver_state_dir, id)?;
    let result = change(&mut record)?;
    write_record(gxserver_state_dir, id, &record).ok()?;
    Some(result)
}

/// [`update_record`] whose change reached the disk before it returns, as answers do: for cards sent
/// on their own (cards.rs).
pub(super) fn update_answers_record<R>(
    gxserver_state_dir: &Path,
    id: &str,
    change: impl FnOnce(&mut serde_json::Value) -> Option<R>,
) -> Option<R> {
    let _guard = RECORD_WRITE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut record = read_record(gxserver_state_dir, id)?;
    let result = change(&mut record)?;
    write_answers_record(gxserver_state_dir, id, &record).ok()?;
    Some(result)
}

/// Notes on the record that its agent retired the page (`retire.rs`). Retiring it again keeps the
/// first time.
/// Rewrites page `id`'s record with `change`, which answers whether there is anything to write.
/// `true` when it was written.
pub(super) fn edit_record(
    gxserver_state_dir: &Path,
    id: &str,
    change: impl FnOnce(&mut serde_json::Value) -> bool,
) -> bool {
    let _guard = RECORD_WRITE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(mut record) = read_record(gxserver_state_dir, id) else {
        return false;
    };
    change(&mut record) && write_record(gxserver_state_dir, id, &record).is_ok()
}

pub(super) fn note_retired(gxserver_state_dir: &Path, id: &str) {
    let _guard = RECORD_WRITE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(mut record) = read_record(gxserver_state_dir, id) else {
        return;
    };
    if record.get("retiredAt").is_some() {
        return;
    }
    record["retiredAt"] =
        json!(chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
    let _ = write_record(gxserver_state_dir, id, &record);
}

/// Stable 64-bit FNV-1a key for a published page's `sourcePath` so pasted ` ```visual ` blocks
/// (`ghostex_cli/show.rs`) and unpasted resource-index entries agree on the same file.
pub(crate) fn source_key_of(source_path: &str) -> String {
    let hash = source_path
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        });
    format!("{hash:016x}")
}

pub(super) fn record_created_at(
    record: &serde_json::Value,
) -> Option<chrono::DateTime<chrono::Utc>> {
    record
        .get("createdAt")
        .and_then(serde_json::Value::as_str)
        .and_then(|raw| chrono::DateTime::parse_from_rfc3339(raw).ok())
        .map(|dt| dt.with_timezone(&chrono::Utc))
}

/// Whether `candidate_id`'s stored record is an unretired page published from `source` no later
/// than `newest` (with id tie-break on identical millisecond timestamps so overlapping publishes
/// from the same file never retire the newer page or both pages).
pub(super) fn is_earlier_from_source(
    gxserver_state_dir: &Path,
    candidate_id: &str,
    source: &str,
    newest: &str,
    newest_created: Option<chrono::DateTime<chrono::Utc>>,
) -> bool {
    if candidate_id == newest {
        return false;
    }
    read_record(gxserver_state_dir, candidate_id).is_some_and(|record| {
        if record.get("sourcePath").and_then(serde_json::Value::as_str) != Some(source)
            || record.get("retiredAt").is_some()
            || super::file_page::opened_from_file(&record)
            || super::file_page::linked_from(&record).is_some()
        {
            return false;
        }
        match (record_created_at(&record), newest_created) {
            (Some(cand), Some(new)) => cand < new || (cand == new && candidate_id < newest),
            _ => true,
        }
    })
}

/// The pages `ghostex show` published earlier from the file at `source` that are not retired yet,
/// leaving out `newest` (the page just published from it), any page created after `newest`, and
/// pages made by opening the file or for a cover's link (`file_page.rs`), which no chat shows as
/// cards.
pub(super) fn earlier_pages_from(
    gxserver_state_dir: &Path,
    source: &str,
    newest: &str,
) -> Vec<String> {
    let newest_created =
        read_record(gxserver_state_dir, newest).and_then(|r| record_created_at(&r));
    let Ok(entries) = fs::read_dir(visual_pages_dir(gxserver_state_dir)) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            name.strip_suffix(".json")
                .filter(|id| is_page_id(id) && *id != newest)
                .map(str::to_string)
        })
        .filter(|id| is_earlier_from_source(gxserver_state_dir, id, source, newest, newest_created))
        .collect()
}

/// Like [`earlier_pages_from`], scoped to a known candidate list (e.g. one session's published
/// page ids) so a same-session republish can retire earlier copies synchronously without scanning
/// the whole `visual-pages/` directory.
pub(super) fn earlier_pages_among(
    gxserver_state_dir: &Path,
    candidates: &[String],
    source: &str,
    newest: &str,
) -> Vec<String> {
    let newest_created =
        read_record(gxserver_state_dir, newest).and_then(|r| record_created_at(&r));
    candidates
        .iter()
        .filter(|id| is_page_id(id))
        .filter(|id| is_earlier_from_source(gxserver_state_dir, id, source, newest, newest_created))
        .cloned()
        .collect()
}

/// Marks a page made by opening its file, which no session published (`file_page.rs`).
pub(super) fn mark_opened_from_file(gxserver_state_dir: &Path, id: &str) {
    let _guard = RECORD_WRITE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(mut record) = read_record(gxserver_state_dir, id) else {
        return;
    };
    record[super::file_page::OPENED_FROM_FILE_KEY] = json!(true);
    let _ = write_record(gxserver_state_dir, id, &record);
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "0123456789abcdef0123456789abcdef";

    fn page() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(visual_pages_dir(dir.path())).unwrap();
        write_record(dir.path(), ID, &json!({"title": "t"})).unwrap();
        dir
    }

    fn notes(dir: &Path) -> serde_json::Value {
        read_record(dir, ID).unwrap()["draft"]["notes"].clone()
    }

    #[test]
    fn a_draft_from_an_earlier_edit_never_replaces_a_later_one() {
        let dir = page();
        assert!(matches!(
            store_draft(dir.path(), ID, &json!({"notes": "long text"}), Some(2_000)),
            Ok(true)
        ));
        // The late retry or beacon of an older edit.
        assert!(matches!(
            store_draft(dir.path(), ID, &json!({"notes": "long"}), Some(1_000)),
            Ok(false)
        ));
        assert_eq!(notes(dir.path()), "long text");
        assert_eq!(read_record(dir.path(), ID).unwrap()["draftEditedAt"], 2_000);
        // The same edit again, and a later one, are kept.
        assert!(matches!(
            store_draft(dir.path(), ID, &json!({"notes": "long text"}), Some(2_000)),
            Ok(true)
        ));
        assert!(matches!(
            store_draft(
                dir.path(),
                ID,
                &json!({"notes": "long text, more"}),
                Some(3_000)
            ),
            Ok(true)
        ));
        assert_eq!(notes(dir.path()), "long text, more");
    }

    #[test]
    fn a_draft_without_an_edit_time_is_written_and_drops_the_old_time() {
        let dir = page();
        store_draft(dir.path(), ID, &json!({"notes": "a"}), Some(5_000)).ok();
        assert!(matches!(
            store_draft(dir.path(), ID, &json!({"notes": "from the phone"}), None),
            Ok(true)
        ));
        assert_eq!(notes(dir.path()), "from the phone");
        assert!(read_record(dir.path(), ID)
            .unwrap()
            .get("draftEditedAt")
            .is_none());
        assert!(matches!(
            store_draft(dir.path(), ID, &json!({"notes": "b"}), Some(1)),
            Ok(true)
        ));
    }

    #[test]
    fn answers_replace_the_draft_and_its_edit_time() {
        let dir = page();
        store_draft(dir.path(), ID, &json!({"notes": "a"}), Some(5_000)).ok();
        store_answers(dir.path(), ID, &json!({"q": "a"})).ok();
        let record = read_record(dir.path(), ID).unwrap();
        assert!(record.get("draft").is_none());
        assert!(record.get("draftEditedAt").is_none());
        assert!(matches!(
            store_draft(dir.path(), ID, &json!({"notes": "late"}), Some(9_000)),
            Err(StoreAnswersError::AlreadyAnswered(_))
        ));
    }

    #[test]
    fn indexed_question_tags_require_matching_html_fingerprint_and_valid_entries() {
        let dir = tempfile::tempdir().unwrap();
        let html = r#"<gx-questions><gx-question tag="Q1" title="Pick"><gx-choice value="a">A</gx-choice></gx-question></gx-questions>"#;
        let id = write_page(dir.path(), "Title", html, None, None).unwrap();
        let record = read_record(dir.path(), &id).unwrap();
        assert_eq!(
            indexed_question_tags(dir.path(), &id, &record),
            Some(vec!["Q1".to_string()])
        );

        // Malformed entry invalidates index and forces checked fallback.
        let mut malformed = record.clone();
        malformed["indexedQuestionTags"] = json!(["Q1", 42]);
        assert_eq!(indexed_question_tags(dir.path(), &id, &malformed), None);
        malformed["indexedQuestionTags"] = json!(["Q1", "  "]);
        assert_eq!(indexed_question_tags(dir.path(), &id, &malformed), None);

        // HTML modified out of band invalidates the stale index.
        let html_path = visual_pages_dir(dir.path()).join(format!("{id}.html"));
        fs::write(&html_path, format!("{html}<!-- changed -->")).unwrap();
        assert_eq!(indexed_question_tags(dir.path(), &id, &record), None);

        // Missing HTML returns None so checked readers surface ReadFailed.
        fs::remove_file(&html_path).unwrap();
        assert_eq!(indexed_question_tags(dir.path(), &id, &record), None);
    }
}
