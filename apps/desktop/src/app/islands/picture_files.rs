//! The overview's pictures on this computer, so that the first one after a start is whole too
//! (CDXC:Islands 2026-12-30 in picture_live.rs).
//!
//! One small file for each island, in Ghostex's own cache folder: a line of JSON that says how it
//! was drawn, then a PNG. What is no island any more has no file. They are written while nothing
//! moves, one after the other.

use std::collections::HashSet;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use ghostex_islands_core::ContentId;
use gpui::{App, Context, Hsla, Pixels, RenderImage, Size, px, size};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use super::picture::{Looks, Stands, Unsaved};
use super::saved::{Contents, name_of};
use super::stage::IslandsStage;
use crate::GhostexGpuiApp;

/// How long the strip stands still before a picture is written.
const QUIET: Duration = Duration::from_secs(3);
const BETWEEN: Duration = Duration::from_millis(100);
/// Goes up when what a file says changes; older files are left out.
const VERSION: u32 = 1;
const MOST_PIXELS: u32 = 4096;

/// A picture as it is read from the graphics card: BGRA rows without gaps.
pub(super) struct Shot {
    pub(super) sides: [u32; 2],
    pub(super) pixels: Vec<u8>,
    /// The size its chat was laid out for.
    pub(super) size: Size<Pixels>,
    pub(super) sharp_to: f32,
    pub(super) stands: Stands,
    pub(super) looks: Looks,
}

#[derive(Serialize, Deserialize)]
struct Head {
    version: u32,
    size: [f32; 2],
    sharp_to: f32,
    stands: u8,
    ink: [f32; 4],
    background: [f32; 4],
}

struct Read {
    image: Arc<RenderImage>,
    size: Size<Pixels>,
    sharp_to: f32,
    stands: Stands,
    looks: Looks,
}

/// The files there may be. It is held while one is written or they are cleared, so that a picture
/// that is just being written does not outlive its island.
static WANTED: Mutex<Option<Wanted>> = Mutex::new(None);
/// Counts what is asked for: the tasks that clear may run in another order than they were made in.
static TURN: AtomicU64 = AtomicU64::new(0);

struct Wanted {
    turn: u64,
    names: HashSet<String>,
}

fn folder() -> PathBuf {
    let paths = crate::shared_settings::ghostex_storage_paths();
    paths.cache_dir.join("overview-pictures")
}

/// Says nothing of the project or chat it is of.
fn file_name(id: ContentId, contents: &Contents) -> Option<String> {
    let name = name_of(id, contents)?.to_string();
    let hash = Sha256::digest(name.as_bytes());
    Some(hash.iter().map(|byte| format!("{byte:02x}")).collect())
}

fn color_to(color: Hsla) -> [f32; 4] {
    [color.h, color.s, color.l, color.a]
}

fn color_from([h, s, l, a]: [f32; 4]) -> Hsla {
    Hsla { h, s, l, a }
}

fn write(folder: &Path, name: &str, shot: Shot) -> anyhow::Result<()> {
    let head = Head {
        version: VERSION,
        size: [shot.size.width.as_f32(), shot.size.height.as_f32()],
        sharp_to: shot.sharp_to,
        stands: match shot.stands {
            Stands::AtItsEnd => 0,
            Stands::AtItsTop => 1,
            Stands::AsWide => 2,
        },
        ink: color_to(shot.looks.ink),
        background: color_to(shot.looks.background),
    };
    let mut pixels = shot.pixels;
    for pixel in pixels.chunks_exact_mut(4) {
        pixel.swap(0, 2);
        pixel[3] = 255;
    }
    let [width, height] = shot.sides;
    let picture = image::RgbaImage::from_raw(width, height, pixels);
    let picture = picture.ok_or_else(|| anyhow::anyhow!("its pixels are not {width}x{height}"))?;
    let picture = image::DynamicImage::ImageRgba8(picture).into_rgb8();
    let mut bytes = serde_json::to_vec(&head)?;
    bytes.push(b'\n');
    let mut png = std::io::Cursor::new(Vec::new());
    picture.write_to(&mut png, image::ImageFormat::Png)?;
    bytes.extend(png.into_inner());

    let wanted = WANTED.lock().unwrap_or_else(PoisonError::into_inner);
    let may_be = |wanted: &Wanted| wanted.names.contains(name);
    if !wanted.as_ref().is_some_and(may_be) {
        return Ok(());
    }
    let mut made = std::fs::DirBuilder::new();
    let mut options = std::fs::OpenOptions::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _};
        made.mode(0o700);
        options.mode(0o600);
    }
    made.recursive(true).create(folder)?;
    let new = folder.join(format!("{name}.new"));
    options.write(true).create(true).truncate(true);
    let written = options
        .open(&new)
        .and_then(|mut file| file.write_all(&bytes));
    let written = written.and_then(|()| std::fs::rename(&new, folder.join(name)));
    if written.is_err() {
        let _ = std::fs::remove_file(&new);
    }
    Ok(written?)
}

fn read(file: &Path) -> Option<Read> {
    let bytes = std::fs::read(file).ok()?;
    let line = bytes.iter().position(|byte| *byte == b'\n')?;
    let head = serde_json::from_slice::<Head>(&bytes[..line]).ok()?;
    let sound = head.size.iter().all(|side| (1.0..1e5).contains(side));
    if head.version != VERSION || !sound || !(head.sharp_to > 0.0 && head.sharp_to <= 1.0) {
        return None;
    }
    let format = image::ImageFormat::Png;
    let mut reader =
        image::ImageReader::with_format(std::io::Cursor::new(&bytes[line + 1..]), format);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MOST_PIXELS);
    limits.max_image_height = Some(MOST_PIXELS);
    reader.limits(limits);
    let mut pixels = reader.decode().ok()?.into_rgba8();
    for pixel in pixels.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Some(Read {
        image: Arc::new(RenderImage::new(vec![image::Frame::new(pixels)])),
        size: size(px(head.size[0]), px(head.size[1])),
        sharp_to: head.sharp_to,
        stands: match head.stands {
            0 => Stands::AtItsEnd,
            1 => Stands::AtItsTop,
            _ => Stands::AsWide,
        },
        looks: Looks {
            broadcast: false,
            ink: color_from(head.ink),
            background: color_from(head.background),
        },
    })
}

/// Deletes every file that is of no island in `names`, unless a later `turn` has said which.
fn clear_but(folder: &Path, turn: u64, names: HashSet<String>) {
    let mut wanted = WANTED.lock().unwrap_or_else(PoisonError::into_inner);
    let done = |wanted: &Wanted| wanted.turn > turn || wanted.names == names;
    if wanted.as_ref().is_some_and(done) {
        if let Some(wanted) = wanted.as_mut() {
            wanted.turn = wanted.turn.max(turn);
        }
        return;
    }
    for file in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let kept = file
            .file_name()
            .to_str()
            .is_some_and(|name| names.contains(name));
        if !kept && let Err(error) = std::fs::remove_file(file.path()) {
            log::warn!("a picture of a closed island stays on the disk: {error:#}");
        }
    }
    *wanted = Some(Wanted { turn, names });
}

enum Next {
    /// The strip moves, or the overview is open.
    Later,
    Write(String, Shot),
    Skip,
    Done,
}

impl IslandsStage {
    /// Writes the new pictures once the strip stands still.
    pub(super) fn save_pictures_soon(&self, cx: &mut Context<Self>) {
        let mut pictures = self.pictures.borrow_mut();
        if std::mem::take(&mut pictures.read_again) {
            let app = self.app.clone();
            cx.defer(move |cx| {
                let _ = app.update(cx, |app, cx| app.read_island_pictures(cx));
            });
        }
        if pictures.saving.is_some() || !pictures.has_unsaved() {
            return;
        }
        pictures.saving = Some(cx.spawn(async move |stage, cx| {
            let mut wait = QUIET;
            loop {
                cx.background_executor().timer(wait).await;
                let next = stage.update(cx, |stage, cx| stage.next_picture_to_save(cx));
                wait = match next {
                    Ok(Next::Later) => QUIET,
                    Ok(Next::Skip) => BETWEEN,
                    Ok(Next::Write(name, shot)) => {
                        let written = cx
                            .background_executor()
                            .spawn(async move { write(&folder(), &name, shot) });
                        if let Err(error) = written.await {
                            log::warn!("a picture of an island was not saved: {error:#}");
                        }
                        BETWEEN
                    }
                    Ok(Next::Done) | Err(_) => break,
                };
            }
        }));
    }

    fn next_picture_to_save(&self, cx: &App) -> Next {
        if !self.at_rest() || self.scene.away_from_lane() {
            return Next::Later;
        }
        let mut pictures = self.pictures.borrow_mut();
        let Some(Unsaved { id, file }) = pictures.next_unsaved() else {
            pictures.saving = None;
            return Next::Done;
        };
        let app = self.app.upgrade();
        let name = app.and_then(|app| file_name(id, &app.read(cx).islands.contents));
        match (name, file) {
            (Some(name), Some(file)) => Next::Write(name, file),
            _ => Next::Skip,
        }
    }
}

impl GhostexGpuiApp {
    fn island_picture_names(&self, cx: &App) -> Vec<(ContentId, String)> {
        let Some(stage) = &self.islands.stage else {
            return Vec::new();
        };
        let islands = stage
            .read(cx)
            .scene
            .lanes
            .all()
            .flat_map(|lane| lane.tiles());
        let islands = islands.map(|tile| tile.content().id);
        let named = |id| Some((id, file_name(id, &self.islands.contents)?));
        islands.filter_map(named).collect()
    }

    /// Pictures are kept of what is an island, and of nothing else.
    pub(super) fn keep_island_pictures(&self, cx: &App) {
        let Some(stage) = &self.islands.stage else {
            return;
        };
        let named = self.island_picture_names(cx);
        let islands = named.iter().map(|(id, _)| *id).collect();
        stage.read(cx).pictures.borrow_mut().keep(&islands);
        let names = named.into_iter().map(|(_, name)| name).collect();
        let turn = TURN.fetch_add(1, Ordering::Relaxed);
        cx.background_executor()
            .spawn(async move { clear_but(&folder(), turn, names) })
            .detach();
    }

    /// Reads the pictures of the last time, for the first overview.
    pub(super) fn read_island_pictures(&self, cx: &mut Context<Self>) {
        let named = self.island_picture_names(cx);
        let read = cx.background_executor().spawn(async move {
            let folder = folder();
            let read = |(id, name): (ContentId, String)| Some((id, read(&folder.join(name))?));
            named.into_iter().filter_map(read).collect::<Vec<_>>()
        });
        cx.spawn(async move |app, cx| {
            let pictures = read.await;
            let _ = app.update(cx, |app, cx| {
                let stage = app.islands.stage.as_ref().filter(|_| app.islands_on());
                let Some(stage) = stage.filter(|_| !pictures.is_empty()) else {
                    return;
                };
                stage.update(cx, |stage, cx| {
                    let mut kept = stage.pictures.borrow_mut();
                    for (id, read) in pictures {
                        let picture = (read.image, read.size, read.sharp_to);
                        kept.came(id, picture, read.stands, &read.looks);
                    }
                    drop(kept);
                    if stage.scene.away_from_lane() {
                        cx.notify();
                    }
                });
            });
        })
        .detach();
    }

    /// Classic took the strip's place: they are read again when it comes back.
    pub(super) fn forget_island_pictures(&self, cx: &mut Context<Self>) {
        if let Some(stage) = self.islands.stage.clone() {
            stage.update(cx, |stage, cx| stage.pictures.borrow_mut().clear(cx));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_comes_back_as_it_was_and_goes_with_its_island() {
        let folder = std::env::temp_dir().join(format!("overview-pictures-{}", std::process::id()));
        let folder = folder.as_path();
        let shot = || Shot {
            sides: [2, 1],
            pixels: vec![1, 2, 3, 255, 4, 5, 6, 255],
            size: size(px(800.0), px(400.0)),
            sharp_to: 0.25,
            stands: Stands::AtItsTop,
            looks: Looks {
                broadcast: false,
                ink: gpui::white(),
                background: gpui::hsla(0.61, 0.2, 0.123, 1.0),
            },
        };
        clear_but(folder, 1, HashSet::from(["open".to_string()]));
        write(folder, "open", shot()).expect("written");
        write(folder, "closed", shot()).expect("left out");
        assert!(!folder.join("closed").exists());

        let back = read(&folder.join("open")).expect("read");
        assert_eq!(back.image.as_bytes(0), Some(&shot().pixels[..]));
        assert_eq!((back.size, back.sharp_to), (shot().size, 0.25));
        assert!(back.stands == Stands::AtItsTop && back.looks == shot().looks);

        clear_but(folder, 3, HashSet::new());
        assert_eq!(std::fs::read_dir(folder).expect("there").count(), 0);
        // An older wish that comes late does not bring its picture back.
        clear_but(folder, 2, HashSet::from(["open".to_string()]));
        write(folder, "open", shot()).expect("left out");
        assert_eq!(std::fs::read_dir(folder).expect("there").count(), 0);
        std::fs::remove_dir(folder).expect("removed");
    }
}
