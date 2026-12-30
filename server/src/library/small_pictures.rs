//! Small pictures for the thumbnails view, made once per file and kept in Ghostex's own cache.
//! The caller names rows of the list, never a path.

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use base64::Engine as _;
use ghostex_paths::agents_folder::AgentsFolderKind;
use image::{DynamicImage, ImageFormat, ImageReader};
use serde_json::{json, Map, Value};

use super::index::{Index, Item};
use crate::paths::GxserverPaths;

/// The longer side, in pixels: a card on a screen of double density.
const EDGE: u32 = 480;
/// Rows per question.
const MOST: usize = 48;
/// Made at the same time, for all callers together: pictures are large while they are open.
const AT_ONCE: usize = 3;
const LARGEST_FILE: u64 = 80 * 1024 * 1024;
const LARGEST_SIDE: u32 = 16_000;
const LARGEST_MEMORY: u64 = 512 * 1024 * 1024;

/// One question at a time makes pictures.
static MAKING: Mutex<()> = Mutex::new(());

/// `{ "<id>": { "mime", "base64", "width", "height" } }`; a row without a picture is left out.
/// BLOCKING.
pub(super) fn read(paths: &GxserverPaths, index: &Index, ids: &[i64]) -> Value {
    let items: Vec<Item> = ids
        .iter()
        .take(MOST)
        .filter_map(|id| index.item(*id))
        .collect();
    let _making = MAKING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let next = AtomicUsize::new(0);
    let made: Mutex<Vec<(i64, Small)>> = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..AT_ONCE.min(items.len()) {
            scope.spawn(|| {
                while let Some(item) = items.get(next.fetch_add(1, Ordering::Relaxed)) {
                    if let Some(small) = small(paths, item) {
                        if let Ok(mut made) = made.lock() {
                            made.push((item.id, small));
                        }
                    }
                }
            });
        }
    });
    let mut answer = Map::new();
    for (id, small) in made.into_inner().unwrap_or_default() {
        if let Some((width, height)) = small.size {
            let _ = index.set_size(id, width, height);
        }
        answer.insert(
            id.to_string(),
            json!({
                "mime": if small.bytes.starts_with(b"\x89PNG") { "image/png" } else { "image/jpeg" },
                "base64": base64::engine::general_purpose::STANDARD.encode(&small.bytes),
            }),
        );
    }
    Value::Object(answer)
}

struct Small {
    bytes: Vec<u8>,
    /// The file's own size, when it was read just now.
    size: Option<(u32, u32)>,
}

fn small(paths: &GxserverPaths, item: &Item) -> Option<Small> {
    let page = item.page_id.as_deref();
    // A page's stored picture is asked for each time: Broadcast mode hides it.
    let source = match page {
        Some(page) => crate::visual_pages::stored_picture(paths, page)?,
        None => item.path.clone(),
    };
    let real = std::fs::canonicalize(&source).ok()?;
    if page.is_none() && item.media_id.is_none() && crate::file_links::is_protected_place(&real) {
        return None;
    }
    let metadata = std::fs::metadata(&real).ok()?;
    if !metadata.is_file() {
        return None;
    }
    let modified = metadata
        .modified()
        .map(super::keep::millis)
        .unwrap_or_default();
    let kept = pictures_folder(paths).join(format!("{}-{modified}-{}", item.id, metadata.len()));
    if let Ok(bytes) = std::fs::read(&kept) {
        return Some(Small { bytes, size: None });
    }
    let film = AgentsFolderKind::of_file(&item.name) == AgentsFolderKind::Films;
    let (picture, size) = if film {
        (film_picture(paths, &real)?, None)
    } else if metadata.len() <= LARGEST_FILE {
        let picture = open(&real)?;
        let size = (picture.width(), picture.height());
        (picture, Some(size).filter(|_| page.is_none()))
    } else {
        return None;
    };
    let picture = if picture.width().max(picture.height()) > EDGE {
        picture.thumbnail(EDGE, EDGE)
    } else {
        picture
    };
    let bytes = encoded(&picture)?;
    keep(&kept, &bytes);
    Some(Small { bytes, size })
}

/// Opens a picture within limits. SVG is none of the formats read here: it could name other files
/// and addresses.
fn open(path: &Path) -> Option<DynamicImage> {
    let mut reader = ImageReader::open(path).ok()?.with_guessed_format().ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(LARGEST_SIDE);
    limits.max_image_height = Some(LARGEST_SIDE);
    limits.max_alloc = Some(LARGEST_MEMORY);
    reader.limits(limits);
    reader.decode().ok()
}

fn film_picture(paths: &GxserverPaths, film: &Path) -> Option<DynamicImage> {
    let folder = pictures_folder(paths);
    super::place::make_folder(&folder).ok()?;
    let frame = folder.join(format!("film-{}.jpg", uuid::Uuid::new_v4().simple()));
    let made = crate::visual_pages::film_picture(film, &frame);
    let picture = made.then(|| open(&frame)).flatten();
    let _ = std::fs::remove_file(&frame);
    picture
}

fn encoded(picture: &DynamicImage) -> Option<Vec<u8>> {
    let mut bytes = Cursor::new(Vec::new());
    let see_through =
        picture.color().has_alpha() && picture.to_rgba8().pixels().any(|pixel| pixel.0[3] < 255);
    if see_through {
        picture.write_to(&mut bytes, ImageFormat::Png).ok()?;
    } else {
        let encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 82);
        picture.to_rgb8().write_with_encoder(encoder).ok()?;
    }
    Some(bytes.into_inner())
}

fn pictures_folder(paths: &GxserverPaths) -> PathBuf {
    paths.app_cache_dir.join("library")
}

/// The small picture of a file the user deleted goes with it.
pub(super) fn forget(paths: &GxserverPaths, id: i64) {
    let of_it = format!("{id}-");
    for entry in std::fs::read_dir(pictures_folder(paths))
        .into_iter()
        .flatten()
        .flatten()
    {
        if entry.file_name().to_string_lossy().starts_with(&of_it) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Kept under its name only when whole.
fn keep(path: &Path, bytes: &[u8]) {
    let Some(folder) = path.parent() else {
        return;
    };
    let part = folder.join(format!("part-{}", uuid::Uuid::new_v4().simple()));
    let written = super::place::make_folder(folder)
        .and_then(|()| std::fs::write(&part, bytes))
        .and_then(|()| std::fs::rename(&part, path));
    if written.is_err() {
        let _ = std::fs::remove_file(&part);
    }
}
