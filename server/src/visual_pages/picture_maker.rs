//! gxserver makes a Live page's card picture itself: when the page is published, and when a card
//! asks for a picture that isn't there (never taken, or cleaned up after two weeks). One page at a
//! time, in the headless browser page checks use, which ends as soon as nothing is left to picture.
//!
//! CDXC:LivePages 2026-12-27 WHY:
//! User, of a card with only a file icon: "how come we stopped loading the preview here for these live pages pls?" Only a desktop app that drew the card could take the picture, so a page read in the Inbox, on the phone, in the web build or over a computer link stayed without one: 75 of the last 100 pages on that computer had none. gxserver is the one place every client asks. The desktop app still takes it where gxserver can't (no browser, native Windows) or failed, which `backgroundPicture` tells it (thumbnail.rs).
//! SEE-ALSO: server/src/ghostex_cli/visual_page_check/card_picture.rs (the picture), packages/gx-chat-core/src/transcript/page_thumbnails.rs (how a card waits for it).

use std::{
    collections::{HashMap, VecDeque},
    io::Cursor,
    sync::{Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use serde_json::{json, Value};

use crate::{
    ghostex_cli::visual_page_check::{can_picture_cards, card_pictures},
    logging::{GxserverLogInput, GxserverLogger, LogLevel},
    paths::GxserverPaths,
};

use super::{
    prepare::PAGE_CONTENT_SECURITY_POLICY,
    serve,
    store::{read_page, read_record},
    thumbnail::{self, THUMBNAIL_MAX_BYTES},
};

/// Pages waiting at most. Scrolling through a long chat asks for many: the oldest ask is dropped,
/// and its card asks again while it is on screen.
const WAITING_MAX: usize = 8;
/// How long a page that could not be pictured is left alone; doubled each time, up to the most. The
/// first wait is short: a very busy computer runs out of time on pages it pictures a minute later.
const FAILED_WAIT: Duration = Duration::from_secs(60);
const FAILED_WAIT_MAX: Duration = Duration::from_secs(6 * 60 * 60);
const FAILED_MAX: usize = 200;

struct Failure {
    at: Instant,
    times: u32,
}

impl Failure {
    fn waits(&self) -> bool {
        let wait = FAILED_WAIT * 2u32.pow(self.times.saturating_sub(1).min(9));
        self.at.elapsed() < wait.min(FAILED_WAIT_MAX)
    }
}

#[derive(Default)]
struct Maker {
    waiting: VecDeque<String>,
    running: Option<String>,
    /// The thread that takes them is there.
    working: bool,
    failed: Option<HashMap<String, Failure>>,
}

static MAKER: Mutex<Maker> = Mutex::new(Maker {
    waiting: VecDeque::new(),
    running: None,
    working: false,
    failed: None,
});

fn maker() -> MutexGuard<'static, Maker> {
    MAKER.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What became of an ask for a page's picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Asked {
    /// It is being made.
    Coming,
    /// gxserver tried and could not, and leaves it alone for a while.
    Failed,
    /// gxserver makes no pictures on this computer.
    Unable,
}

/// Asks for page `id`'s picture. The newest ask goes first: it is the card on screen.
pub(super) fn ask(paths: &GxserverPaths, id: &str) -> Asked {
    if !can_picture_cards() {
        return Asked::Unable;
    }
    let mut maker = maker();
    if maker.running.as_deref() == Some(id) {
        return Asked::Coming;
    }
    if maker
        .failed
        .as_ref()
        .and_then(|failed| failed.get(id))
        .is_some_and(Failure::waits)
    {
        return Asked::Failed;
    }
    maker.waiting.retain(|waiting| waiting != id);
    maker.waiting.push_front(id.to_string());
    maker.waiting.truncate(WAITING_MAX);
    if !maker.working {
        let paths = paths.clone();
        maker.working = std::thread::Builder::new()
            .name("gx-page-pictures".to_string())
            .spawn(move || work(&paths))
            .is_ok();
        if !maker.working {
            maker.waiting.clear();
            return Asked::Failed;
        }
    }
    Asked::Coming
}

/// What is known about page `id`'s picture, without asking for it.
pub(super) fn seen(id: &str) -> Asked {
    let maker = maker();
    if maker.running.as_deref() == Some(id) || maker.waiting.iter().any(|waiting| waiting == id) {
        Asked::Coming
    } else {
        Asked::Unable
    }
}

fn work(paths: &GxserverPaths) {
    loop {
        let id = {
            let mut maker = maker();
            let Some(id) = maker.waiting.pop_front() else {
                maker.working = false;
                return;
            };
            maker.running = Some(id.clone());
            id
        };
        // A panic in one page's picture must not leave the thread's mark behind it.
        let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| make(paths, &id)))
            .unwrap_or_else(|_| Err("Making the picture panicked.".to_string()));
        if let Err(error) = &made {
            log_failure(paths, &id, error);
        }
        let mut maker = maker();
        maker.running = None;
        let failed = maker.failed.get_or_insert_with(HashMap::new);
        if made.is_ok() {
            failed.remove(&id);
        } else {
            if failed.len() >= FAILED_MAX {
                failed.retain(|_, failure| failure.waits());
            }
            let times = failed.get(&id).map_or(0, |failure| failure.times) + 1;
            failed.insert(
                id,
                Failure {
                    at: Instant::now(),
                    times,
                },
            );
        }
    }
}

fn log_failure(paths: &GxserverPaths, id: &str, error: &str) {
    let _ = GxserverLogger::new(paths.clone()).log(GxserverLogInput {
        level: LogLevel::Warn,
        event: "visualPages.pictureFailed".to_string(),
        server_id: None,
        request_id: None,
        client: None,
        duration_ms: None,
        error: Some(error.to_string()),
        details: Some(json!({ "pageId": id })),
    });
}

/// Pictures the page and stores it. An error only when the page could not be pictured, not when
/// there is nothing to picture any more or no browser free.
fn make(paths: &GxserverPaths, id: &str) -> Result<(), String> {
    let dir = &paths.root_dir;
    let broadcasting = || crate::session_chat_notice::screenshot_mode_on_at(paths);
    let (Some(record), Some(page)) = (read_record(dir, id), read_page(dir, id)) else {
        return Ok(());
    };
    if broadcasting() || !thumbnail::wants_picture(dir, id, &record) {
        return Ok(());
    }
    let answered = thumbnail::is_answered(&record);
    // As the reader sees it, answers included, but not what they typed and have not sent.
    let mut shown = record;
    if let Some(fields) = shown.as_object_mut() {
        fields.remove("draft");
    }
    let page = serve::render(
        page,
        Some(&shown),
        false,
        PAGE_CONTENT_SECURITY_POLICY,
        None,
    );
    let Ok(html) = String::from_utf8(page) else {
        return Err("The page is not text.".to_string());
    };
    let pictures = match card_pictures(&html) {
        Ok(Some(pictures)) => pictures,
        // Its card asks again.
        Ok(None) => return Ok(()),
        Err(error) => return Err(error.to_string()),
    };
    // Broadcast mode may have come on meanwhile, and this is the page unmasked.
    if broadcasting() {
        return Ok(());
    }
    // A page with one look has the same picture for both.
    let light = pictures.light.as_ref().unwrap_or(&pictures.dark);
    let put = |theme, png: &[u8], primary| {
        small_enough(png).is_some_and(|png| {
            let seen_through = pictures.transparent;
            thumbnail::store(dir, id, &png, Some(theme), seen_through, primary, answered).is_ok()
        })
    };
    if put("dark", &pictures.dark, true) && put("light", light, false) {
        Ok(())
    } else {
        Err("The picture could not be stored.".to_string())
    }
}

/// The picture as a PNG no larger than a stored one may be.
fn small_enough(png: &[u8]) -> Option<Vec<u8>> {
    if png.len() <= THUMBNAIL_MAX_BYTES {
        return Some(png.to_vec());
    }
    let full = image::load_from_memory_with_format(png, image::ImageFormat::Png).ok()?;
    [0.85_f32, 0.72, 0.6, 0.5, 0.35]
        .into_iter()
        .find_map(|scale| {
            let side = |pixels: u32| (pixels as f32 * scale).round() as u32;
            let smaller = full.resize_exact(
                side(full.width()),
                side(full.height()),
                image::imageops::FilterType::Lanczos3,
            );
            let mut out = Cursor::new(Vec::new());
            smaller.write_to(&mut out, image::ImageFormat::Png).ok()?;
            Some(out.into_inner()).filter(|png| png.len() <= THUMBNAIL_MAX_BYTES)
        })
}

/// A page was just published: its picture is ready before its card is looked at.
pub(super) fn published(paths: &GxserverPaths, id: &str) {
    if read_record(&paths.root_dir, id)
        .is_some_and(|record: Value| record["pictureInBackground"] == true)
    {
        ask(paths, id);
    }
}
