//! Main-computer Media Gen storage: config JSON, SQLite gallery + daily spend ledger,
//! generated media files, and fast PNG thumbnails for Desktop, Web, and Phone galleries.

use std::collections::BTreeMap;
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use chrono::{Datelike as _, Local, TimeZone as _};
use rusqlite::{params, Connection};

use crate::paths::GxserverPaths;

use ghostex_gx_protocol::media_sound::SoundType;
use ghostex_gx_protocol::sound_file;

use super::types::{MediaConfig, MediaGeneration, MediaKind, MediaProviderId};

const THUMB_MAX_EDGE: u32 = 480;

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub fn media_root(paths: &GxserverPaths) -> PathBuf {
    paths.root_dir.join("media")
}

pub fn config_path(paths: &GxserverPaths) -> PathBuf {
    media_root(paths).join("config.json")
}

pub fn default_files_dir(paths: &GxserverPaths) -> PathBuf {
    media_root(paths).join("files")
}

pub fn thumbs_dir(paths: &GxserverPaths) -> PathBuf {
    media_root(paths).join("thumbs")
}

pub fn gallery_db_path(paths: &GxserverPaths) -> PathBuf {
    media_root(paths).join("gallery.sqlite3")
}

pub fn effective_files_dir(paths: &GxserverPaths, config: &MediaConfig) -> PathBuf {
    config
        .output_dir
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(expand_tilde)
        .unwrap_or_else(|| default_files_dir(paths))
}

fn expand_tilde(raw: &str) -> PathBuf {
    if let Some(rest) = raw.strip_prefix("~/") {
        if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
            return PathBuf::from(home).join(rest);
        }
    }
    PathBuf::from(raw)
}

pub fn load_config(paths: &GxserverPaths) -> MediaConfig {
    fs::read_to_string(config_path(paths))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

pub fn save_config(paths: &GxserverPaths, config: &MediaConfig) -> Result<(), String> {
    let path = config_path(paths);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("Couldn't create media folder: {e}"))?;
    }
    let temp = path.with_extension("json.tmp");
    let body = serde_json::to_vec_pretty(config)
        .map_err(|e| format!("Couldn't serialize Media Gen config: {e}"))?;
    fs::write(&temp, body).map_err(|e| format!("Couldn't write Media Gen config: {e}"))?;
    fs::rename(&temp, &path).map_err(|e| format!("Couldn't save Media Gen config: {e}"))
}

fn open_db(paths: &GxserverPaths) -> Result<Connection, String> {
    let db_path = gallery_db_path(paths);
    if let Some(parent) = db_path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("Couldn't create media directory: {e}"))?;
    }
    let conn = Connection::open(&db_path)
        .map_err(|e| format!("Couldn't open Media Gen gallery database: {e}"))?;
    conn.busy_timeout(std::time::Duration::from_secs(5))
        .map_err(|e| e.to_string())?;
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS media_generations (
            id TEXT PRIMARY KEY,
            kind TEXT NOT NULL,
            prompt TEXT NOT NULL,
            provider TEXT NOT NULL,
            model TEXT NOT NULL,
            fallback_from TEXT,
            status TEXT NOT NULL,
            error TEXT,
            file_name TEXT,
            file_path TEXT,
            mime_type TEXT,
            has_thumb INTEGER NOT NULL DEFAULT 0,
            bytes_len INTEGER NOT NULL DEFAULT 0,
            width INTEGER,
            height INTEGER,
            duration_secs INTEGER,
            resolution TEXT,
            est_cost_usd REAL NOT NULL DEFAULT 0.0,
            actual_cost_usd REAL,
            included_in_plan INTEGER NOT NULL DEFAULT 0,
            origin_computer TEXT NOT NULL DEFAULT '',
            origin_server_id TEXT NOT NULL DEFAULT '',
            project_id TEXT,
            session_id TEXT,
            created_at_ms INTEGER NOT NULL,
            completed_at_ms INTEGER
        );
        CREATE INDEX IF NOT EXISTS idx_media_created ON media_generations(created_at_ms DESC);
        CREATE INDEX IF NOT EXISTS idx_media_kind ON media_generations(kind);
        CREATE TABLE IF NOT EXISTS media_deleted_spend (
            id TEXT PRIMARY KEY,
            provider TEXT NOT NULL,
            cost_usd REAL NOT NULL,
            created_at_ms INTEGER NOT NULL
        );",
    )
    .map_err(|e| format!("Couldn't initialize Media Gen gallery table: {e}"))?;
    add_sound_columns(&conn)?;
    Ok(conn)
}

/// A gallery from before sound has no columns for it. Only added, so an older Ghostex still reads it.
fn add_sound_columns(conn: &Connection) -> Result<(), String> {
    for column in ["sound_type", "voice"] {
        if conn
            .prepare(&format!("SELECT {column} FROM media_generations LIMIT 0"))
            .is_ok()
        {
            continue;
        }
        let added = conn.execute_batch(&format!(
            "ALTER TABLE media_generations ADD COLUMN {column} TEXT"
        ));
        match added {
            // Another call may have added it in between.
            Err(error) if !error.to_string().contains("duplicate column") => {
                return Err(format!(
                    "Couldn't prepare the Media Gen gallery for sound: {error}"
                ));
            }
            _ => {}
        }
    }
    Ok(())
}

/// Persists generated bytes into the main computer's files dir, extracts image dimensions and
/// creates a fast thumbnail PNG for image/edit outputs.
pub struct StoredMediaFile {
    pub file_name: String,
    pub file_path: PathBuf,
    pub mime_type: String,
    pub bytes_len: u64,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub has_thumb: bool,
}

pub fn extension_for_mime(mime: &str, kind: MediaKind) -> &'static str {
    let lower = mime.to_ascii_lowercase();
    if kind == MediaKind::Audio {
        return sound_file::extension_for_mime(&lower).unwrap_or("mp3");
    }
    if lower.contains("png") {
        "png"
    } else if lower.contains("jpeg") || lower.contains("jpg") {
        "jpg"
    } else if lower.contains("webp") {
        "webp"
    } else if lower.contains("gif") {
        "gif"
    } else if lower.contains("webm") {
        "webm"
    } else if lower.contains("mp4") || lower.contains("quicktime") || kind == MediaKind::Video {
        "mp4"
    } else {
        "png"
    }
}

pub fn store_output_bytes(
    paths: &GxserverPaths,
    config: &MediaConfig,
    id: &str,
    kind: MediaKind,
    mime_type: &str,
    bytes: &[u8],
) -> Result<StoredMediaFile, String> {
    let ext = extension_for_mime(mime_type, kind);
    let files_dir = effective_files_dir(paths, config);
    fs::create_dir_all(&files_dir)
        .map_err(|e| format!("Couldn't create Media Gen output folder: {e}"))?;
    let file_name = format!("{id}.{ext}");
    let file_path = files_dir.join(&file_name);
    fs::write(&file_path, bytes).map_err(|e| format!("Couldn't save generated media file: {e}"))?;

    let mut width = None;
    let mut height = None;
    let mut has_thumb = false;

    if matches!(kind, MediaKind::Image | MediaKind::Edit) {
        if let Ok(img) = image::load_from_memory(bytes) {
            width = Some(img.width());
            height = Some(img.height());
            let thumb = img.thumbnail(THUMB_MAX_EDGE, THUMB_MAX_EDGE);
            let tdir = thumbs_dir(paths);
            if fs::create_dir_all(&tdir).is_ok() {
                let mut buf = Cursor::new(Vec::new());
                if thumb.write_to(&mut buf, image::ImageFormat::Png).is_ok()
                    && fs::write(tdir.join(format!("{id}.png")), buf.into_inner()).is_ok()
                {
                    has_thumb = true;
                }
            }
        }
    }

    Ok(StoredMediaFile {
        file_name,
        file_path,
        mime_type: mime_type.to_string(),
        bytes_len: bytes.len() as u64,
        width,
        height,
        has_thumb,
    })
}

pub fn save_generation(paths: &GxserverPaths, item: &MediaGeneration) -> Result<(), String> {
    let conn = open_db(paths)?;
    conn.execute(
        "INSERT OR REPLACE INTO media_generations (
            id, kind, prompt, provider, model, fallback_from, status, error,
            file_name, file_path, mime_type, has_thumb, bytes_len,
            width, height, duration_secs, resolution,
            est_cost_usd, actual_cost_usd, included_in_plan,
            origin_computer, origin_server_id, project_id, session_id,
            created_at_ms, completed_at_ms, sound_type, voice
        ) VALUES (
            ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8,
            ?9, ?10, ?11, ?12, ?13,
            ?14, ?15, ?16, ?17,
            ?18, ?19, ?20,
            ?21, ?22, ?23, ?24,
            ?25, ?26, ?27, ?28
        )",
        params![
            item.id,
            item.kind.id(),
            item.prompt,
            item.provider.id(),
            item.model,
            item.fallback_from,
            item.status,
            item.error,
            item.file_name,
            item.file_path,
            item.mime_type,
            if item.has_thumb { 1i64 } else { 0i64 },
            item.bytes_len as i64,
            item.width.map(i64::from),
            item.height.map(i64::from),
            item.duration_secs.map(i64::from),
            item.resolution,
            item.est_cost_usd,
            item.actual_cost_usd,
            if item.included_in_plan { 1i64 } else { 0i64 },
            item.origin_computer,
            item.origin_server_id,
            item.project_id,
            item.session_id,
            item.created_at_ms as i64,
            item.completed_at_ms.map(|v| v as i64),
            item.sound_type.map(SoundType::id),
            item.voice,
        ],
    )
    .map_err(|e| format!("Couldn't save generation record: {e}"))?;
    if item.status == "completed" {
        crate::library::note_media(&item.id);
    }
    Ok(())
}

fn row_to_generation(row: &rusqlite::Row<'_>) -> rusqlite::Result<MediaGeneration> {
    let kind_str: String = row.get(1)?;
    let prov_str: String = row.get(3)?;
    Ok(MediaGeneration {
        id: row.get(0)?,
        kind: MediaKind::from_str_id(&kind_str).unwrap_or(MediaKind::Image),
        prompt: row.get(2)?,
        provider: MediaProviderId::from_str_id(&prov_str).unwrap_or(MediaProviderId::Openrouter),
        model: row.get(4)?,
        fallback_from: row.get(5)?,
        status: row.get(6)?,
        error: row.get(7)?,
        file_name: row.get(8)?,
        file_path: row.get(9)?,
        mime_type: row.get(10)?,
        has_thumb: row.get::<_, i64>(11)? != 0,
        bytes_len: row.get::<_, i64>(12)?.max(0) as u64,
        width: row.get::<_, Option<i64>>(13)?.map(|v| v as u32),
        height: row.get::<_, Option<i64>>(14)?.map(|v| v as u32),
        duration_secs: row.get::<_, Option<i64>>(15)?.map(|v| v as u32),
        resolution: row.get(16)?,
        est_cost_usd: row.get(17)?,
        actual_cost_usd: row.get(18)?,
        included_in_plan: row.get::<_, i64>(19)? != 0,
        origin_computer: row.get(20)?,
        origin_server_id: row.get(21)?,
        project_id: row.get(22)?,
        session_id: row.get(23)?,
        created_at_ms: row.get::<_, i64>(24)?.max(0) as u64,
        completed_at_ms: row.get::<_, Option<i64>>(25)?.map(|v| v.max(0) as u64),
        sound_type: row
            .get::<_, Option<String>>(26)?
            .and_then(|raw| SoundType::from_str_id(&raw)),
        voice: row.get(27)?,
    })
}

const SELECT_COLS: &str = "SELECT
    id, kind, prompt, provider, model, fallback_from, status, error,
    file_name, file_path, mime_type, has_thumb, bytes_len,
    width, height, duration_secs, resolution,
    est_cost_usd, actual_cost_usd, included_in_plan,
    origin_computer, origin_server_id, project_id, session_id,
    created_at_ms, completed_at_ms, sound_type, voice
  FROM media_generations";

pub fn list_history(
    paths: &GxserverPaths,
    kind: Option<MediaKind>,
    search: Option<&str>,
    limit: usize,
    offset: usize,
) -> Result<Vec<MediaGeneration>, String> {
    let conn = open_db(paths)?;
    let limit = limit.clamp(1, 200) as i64;
    let offset = offset as i64;
    let search_clean = search.map(str::trim).filter(|s| !s.is_empty());

    let mut items = Vec::new();
    match (kind, search_clean) {
        (Some(k), Some(q)) => {
            let pattern = format!("%{}%", q.to_ascii_lowercase());
            let sql = format!(
                "{SELECT_COLS} WHERE kind = ?1 AND (lower(prompt) LIKE ?2 OR lower(model) LIKE ?2 OR lower(provider) LIKE ?2 OR lower(origin_computer) LIKE ?2) ORDER BY created_at_ms DESC LIMIT ?3 OFFSET ?4"
            );
            let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map(params![k.id(), pattern, limit, offset], row_to_generation)
                .map_err(|e| e.to_string())?;
            for r in rows.flatten() {
                items.push(r);
            }
        }
        (Some(k), None) => {
            let sql = format!(
                "{SELECT_COLS} WHERE kind = ?1 ORDER BY created_at_ms DESC LIMIT ?2 OFFSET ?3"
            );
            let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map(params![k.id(), limit, offset], row_to_generation)
                .map_err(|e| e.to_string())?;
            for r in rows.flatten() {
                items.push(r);
            }
        }
        (None, Some(q)) => {
            let pattern = format!("%{}%", q.to_ascii_lowercase());
            let sql = format!(
                "{SELECT_COLS} WHERE lower(prompt) LIKE ?1 OR lower(model) LIKE ?1 OR lower(provider) LIKE ?1 OR lower(origin_computer) LIKE ?1 ORDER BY created_at_ms DESC LIMIT ?2 OFFSET ?3"
            );
            let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map(params![pattern, limit, offset], row_to_generation)
                .map_err(|e| e.to_string())?;
            for r in rows.flatten() {
                items.push(r);
            }
        }
        (None, None) => {
            let sql = format!("{SELECT_COLS} ORDER BY created_at_ms DESC LIMIT ?1 OFFSET ?2");
            let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map(params![limit, offset], row_to_generation)
                .map_err(|e| e.to_string())?;
            for r in rows.flatten() {
                items.push(r);
            }
        }
    }
    Ok(items)
}

/// The ids of every finished result, newest first. Empty when nothing was ever made.
pub(crate) fn completed_ids(paths: &GxserverPaths) -> Result<Vec<String>, String> {
    if !gallery_db_path(paths).exists() {
        return Ok(Vec::new());
    }
    let conn = open_db(paths)?;
    let mut stmt = conn
        .prepare(
            "SELECT id FROM media_generations
             WHERE status = 'completed' AND file_path IS NOT NULL ORDER BY created_at_ms DESC",
        )
        .map_err(|e| e.to_string())?;
    let ids = stmt
        .query_map([], |row| row.get(0))
        .map_err(|e| e.to_string())?
        .flatten()
        .collect();
    Ok(ids)
}

pub fn get_generation(paths: &GxserverPaths, id: &str) -> Result<Option<MediaGeneration>, String> {
    let conn = open_db(paths)?;
    let sql = format!("{SELECT_COLS} WHERE id = ?1");
    let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
    let mut rows = stmt
        .query_map(params![id], row_to_generation)
        .map_err(|e| e.to_string())?;
    Ok(rows.next().and_then(Result::ok))
}

pub fn delete_generation(paths: &GxserverPaths, id: &str) -> Result<bool, String> {
    let existing = get_generation(paths, id)?;
    let Some(item) = existing else {
        return Ok(false);
    };
    if let Some(ref fp) = item.file_path {
        let _ = fs::remove_file(Path::new(fp));
    }
    let _ = fs::remove_file(thumbs_dir(paths).join(format!("{id}.png")));
    let conn = open_db(paths)?;
    let removed = (|| {
        let tx = conn.unchecked_transaction()?;
        // What it cost is still spent, today and this month, and still counts toward the limit.
        tx.execute(
            &format!(
                "INSERT OR REPLACE INTO media_deleted_spend (id, provider, cost_usd, created_at_ms)
                 SELECT id, provider, COALESCE(actual_cost_usd, est_cost_usd), created_at_ms
                 FROM media_generations WHERE id = ?1 AND {PAID}"
            ),
            params![id],
        )?;
        tx.execute("DELETE FROM media_generations WHERE id = ?1", params![id])?;
        tx.commit()
    })();
    removed.map_err(|e| format!("Couldn't delete generation record: {e}"))?;
    crate::library::note_media_deleted(id);
    Ok(true)
}

/// Reads the raw bytes & mime type of a gallery item (or its fast PNG thumbnail).
pub fn read_item_bytes(
    paths: &GxserverPaths,
    id: &str,
    thumb: bool,
) -> Result<(Vec<u8>, String, String), String> {
    let item = get_generation(paths, id)?
        .ok_or_else(|| format!("No Media Gen item found with id `{id}`."))?;
    if thumb && item.has_thumb {
        let tpath = thumbs_dir(paths).join(format!("{id}.png"));
        if let Ok(bytes) = fs::read(&tpath) {
            return Ok((bytes, "image/png".to_string(), format!("{id}-thumb.png")));
        }
    }
    if thumb && item.kind == MediaKind::Audio {
        // A phone from before sound asks for every card's picture; the whole sound is none.
        return Err("A sound has no picture.".to_string());
    }
    let path = item
        .file_path
        .as_deref()
        .map(PathBuf::from)
        .ok_or_else(|| "This generation has no saved file.".to_string())?;
    let bytes =
        fs::read(&path).map_err(|e| format!("Couldn't read saved file {}: {e}", path.display()))?;
    let mime = item
        .mime_type
        .unwrap_or_else(|| "application/octet-stream".to_string());
    let name = item.file_name.unwrap_or_else(|| format!("{id}.bin"));
    Ok((bytes, mime, name))
}

/// Counts what a picture, video or sound cost that could not be kept (its folder can't be written).
pub fn note_spend(
    paths: &GxserverPaths,
    id: &str,
    provider: MediaProviderId,
    cost_usd: f64,
) -> Result<(), String> {
    open_db(paths)?
        .execute(
            "INSERT OR REPLACE INTO media_deleted_spend (id, provider, cost_usd, created_at_ms)
         VALUES (?1, ?2, ?3, ?4)",
            params![id, provider.id(), cost_usd, now_ms()],
        )
        .map(|_| ())
        .map_err(|e| format!("Couldn't note what it cost: {e}"))
}

/// The rows that cost money: finished, and not made with a plan the user already pays for.
const PAID: &str = "status = 'completed' AND included_in_plan = 0";

/// What one service got from the user, in USD.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Spend {
    pub today: f64,
    pub month: f64,
}

/// When that day starts here. Where the clocks go forward at midnight, that is 1:00.
fn local_ms(year: i32, month: u32, day: u32) -> i64 {
    (0..3)
        .find_map(|hour| {
            Local
                .with_ymd_and_hms(year, month, day, hour, 0, 0)
                .earliest()
        })
        .map_or(0, |at| at.timestamp_millis().max(0))
}

fn tenths_of_cents(usd: f64) -> f64 {
    (usd * 10000.0).round() / 10000.0
}

/// What was spent per service since local midnight and since the 1st of this month, deleted
/// pictures included.
pub fn spend_by_provider(paths: &GxserverPaths) -> BTreeMap<String, Spend> {
    read_spend(paths).unwrap_or_default()
}

fn read_spend(paths: &GxserverPaths) -> Result<BTreeMap<String, Spend>, String> {
    let now = Local::now();
    let midnight = local_ms(now.year(), now.month(), now.day());
    let month = local_ms(now.year(), now.month(), 1);
    let conn = open_db(paths)?;
    let mut rows = conn
        .prepare(&format!(
            "SELECT provider, SUM(CASE WHEN at >= ?1 THEN cost ELSE 0.0 END), SUM(cost) FROM (
                     SELECT provider, created_at_ms AS at,
                            COALESCE(actual_cost_usd, est_cost_usd) AS cost
                     FROM media_generations WHERE {PAID}
                     UNION ALL
                     SELECT provider, created_at_ms, cost_usd FROM media_deleted_spend
                 ) WHERE at >= ?2 GROUP BY provider"
        ))
        .map_err(|e| e.to_string())?;
    let spent = rows
        .query_map(params![midnight, month], |row| {
            Ok((
                row.get::<_, String>(0)?,
                Spend {
                    today: tenths_of_cents(row.get(1)?),
                    month: tenths_of_cents(row.get(2)?),
                },
            ))
        })
        .map_err(|e| e.to_string())?;
    spent.collect::<Result<_, _>>().map_err(|e| e.to_string())
}

/// Total paid USD spent since local midnight today (plan-included calls count as $0).
pub fn today_spend_usd(paths: &GxserverPaths) -> f64 {
    today_spend(paths).unwrap_or(0.0)
}

/// [`today_spend_usd`] for the limits: `None` when it can't be read, which is not "nothing".
pub fn today_spend(paths: &GxserverPaths) -> Option<f64> {
    let spent = read_spend(paths).ok()?;
    Some(tenths_of_cents(
        spent
            .values()
            .map(|spend| spend.today)
            // Not `sum`: nothing spent would be -0.0, shown as "$-0.00".
            .fold(0.0, |all, usd| all + usd),
    ))
}

pub fn total_count(paths: &GxserverPaths) -> u64 {
    count(paths, "SELECT COUNT(*) FROM media_generations")
}

/// The pictures, videos and sounds that were made, without the tries that failed.
pub fn made_count(paths: &GxserverPaths) -> u64 {
    count(
        paths,
        "SELECT COUNT(*) FROM media_generations WHERE status = 'completed'",
    )
}

fn count(paths: &GxserverPaths, sql: &str) -> u64 {
    open_db(paths)
        .ok()
        .and_then(|conn| conn.query_row(sql, [], |row| row.get::<_, i64>(0)).ok())
        .map_or(0, |n| n.max(0) as u64)
}

/// Leaves a gallery nothing can open.
#[cfg(test)]
pub(super) fn break_gallery_for_test(paths: &GxserverPaths) {
    let gallery = gallery_db_path(paths);
    fs::remove_file(&gallery).expect("there was one");
    fs::create_dir(&gallery).expect("a folder in its place");
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The gallery as 14.3.0 leaves it, with a picture that cost money.
    #[test]
    fn a_gallery_from_14_3_0_opens_and_takes_a_sound() {
        let home = tempfile::tempdir().expect("a folder");
        let paths = crate::paths::get_gxserver_paths(Some(home.path().to_path_buf()));
        let gallery = gallery_db_path(&paths);
        fs::create_dir_all(gallery.parent().expect("a folder")).expect("made");
        let old = Connection::open(&gallery).expect("opened");
        old.execute_batch(
            "CREATE TABLE media_generations (
                id TEXT PRIMARY KEY, kind TEXT NOT NULL, prompt TEXT NOT NULL,
                provider TEXT NOT NULL, model TEXT NOT NULL, fallback_from TEXT,
                status TEXT NOT NULL, error TEXT, file_name TEXT, file_path TEXT, mime_type TEXT,
                has_thumb INTEGER NOT NULL DEFAULT 0, bytes_len INTEGER NOT NULL DEFAULT 0,
                width INTEGER, height INTEGER, duration_secs INTEGER, resolution TEXT,
                est_cost_usd REAL NOT NULL DEFAULT 0.0, actual_cost_usd REAL,
                included_in_plan INTEGER NOT NULL DEFAULT 0,
                origin_computer TEXT NOT NULL DEFAULT '', origin_server_id TEXT NOT NULL DEFAULT '',
                project_id TEXT, session_id TEXT, created_at_ms INTEGER NOT NULL,
                completed_at_ms INTEGER
            );",
        )
        .expect("the old table");
        old.execute(
            "INSERT INTO media_generations
                 (id, kind, prompt, provider, model, status, est_cost_usd, created_at_ms)
             VALUES ('mg-old', 'image', 'A fox', 'fal', 'fal-ai/flux/dev', 'completed', 0.5, ?1)",
            params![now_ms()],
        )
        .expect("a picture");
        drop(old);

        let picture = get_generation(&paths, "mg-old")
            .expect("readable")
            .expect("still there");
        assert_eq!((picture.sound_type, picture.voice.clone()), (None, None));
        assert_eq!(today_spend(&paths), Some(0.5));

        let mut sound = picture;
        sound.id = "mg-sound".to_string();
        sound.kind = MediaKind::Audio;
        sound.sound_type = Some(SoundType::Voice);
        sound.voice = Some("George".to_string());
        save_generation(&paths, &sound).expect("saved");
        let sound = get_generation(&paths, "mg-sound")
            .expect("readable")
            .expect("kept");
        assert_eq!(sound.voice.as_deref(), Some("George"));
        assert_eq!(made_count(&paths), 2);
        assert_eq!(today_spend(&paths), Some(1.0));
    }
}
