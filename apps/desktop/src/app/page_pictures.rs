//! The small pictures of Live pages in a list: the search's page rows and the Live pages place
//! (native_live_pages/). Each is asked of the computer that has the page, in the size it is drawn,
//! and kept while the list is open. The GPUI web build compiles this file too.
//!
//! SEE-ALSO: server/src/visual_pages/thumbnail.rs (`/api/readVisualPageThumbnail`),
//! native_chat/page_card.rs (the picture of a page's card in a chat, which is asked for by its core).

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use gpui::{
    AnyElement, App, AsyncApp, Context, EntityId, IntoElement as _, RenderImage, WeakEntity,
};
use gpui::{ParentElement as _, Styled as _, div, px};
use serde_json::{Value, json};

use crate::GhostexGpuiApp;
use crate::app::gx_store::gx_rpc;

/// What a picture is drawn in, twice as wide as there for a sharp screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum PictureSize {
    /// A row of the search.
    Row,
    /// A card of the Live pages place.
    Card,
}

impl PictureSize {
    fn width(self) -> u32 {
        match self {
            Self::Row => 128,
            Self::Card => 480,
        }
    }

    /// How many of this size are kept; the ones drawn longest ago go first.
    fn keep(self) -> usize {
        match self {
            Self::Row => 200,
            Self::Card => 90,
        }
    }
}

/// How often a page whose picture is being made is asked again, and how often in all.
const COMING: Duration = Duration::from_secs(3);
const ASKS: usize = 5;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Key {
    machine: String,
    page: String,
    size: PictureSize,
    light: bool,
}

#[derive(Default)]
struct Entry {
    image: Option<Arc<RenderImage>>,
    /// The views that wait for it.
    waiting: Vec<EntityId>,
    drawn: u64,
}

#[derive(Default)]
struct Pictures {
    app: Option<WeakEntity<GhostexGpuiApp>>,
    entries: HashMap<Key, Entry>,
    draws: u64,
}

thread_local! {
    static PICTURES: RefCell<Pictures> = RefCell::default();
}

/// The app, which knows how to reach the other computers.
pub(crate) fn ask_through(app: WeakEntity<GhostexGpuiApp>) {
    PICTURES.with_borrow_mut(|pictures| pictures.app = Some(app));
}

/// The picture of a page of `machine` (empty for this computer), asked for when it is first drawn;
/// the view draws again once it is there. `None` in Broadcast mode (CDXC:ScreenshotMode 2026-12-16
/// in native_chat/page_card.rs).
pub(crate) fn picture<V: 'static>(
    machine: &str,
    page: &str,
    size: PictureSize,
    light: bool,
    cx: &mut Context<V>,
) -> Option<Arc<RenderImage>> {
    if page.is_empty() || crate::app::screenshot_mode::screenshot_mode_on() {
        return None;
    }
    let key = Key {
        machine: machine.to_string(),
        page: page.to_string(),
        size,
        light,
    };
    let view = cx.entity_id();
    let ask = PICTURES.with_borrow_mut(|pictures| {
        pictures.draws += 1;
        let drawn = pictures.draws;
        if let Some(entry) = pictures.entries.get_mut(&key) {
            entry.drawn = drawn;
            if entry.image.is_none() && !entry.waiting.is_empty() && !entry.waiting.contains(&view)
            {
                entry.waiting.push(view);
            }
            return Err(entry.image.clone());
        }
        let entry = Entry {
            waiting: vec![view],
            drawn,
            ..Entry::default()
        };
        pictures.entries.insert(key.clone(), entry);
        Ok(pictures.app.clone())
    });
    let app = match ask {
        Err(image) => return image,
        Ok(app) => app,
    };
    cx.spawn(async move |_, cx| {
        let image = ask_for(&key, app, cx).await;
        cx.update(|cx| landed(&key, image, cx));
    })
    .detach();
    None
}

/// Lets go of the pictures of a list that closed.
pub(crate) fn forget(size: PictureSize, cx: &mut App) {
    let gone = PICTURES.with_borrow_mut(|pictures| {
        let entries = std::mem::take(&mut pictures.entries);
        let (gone, kept) = entries.into_iter().partition(|(key, _)| key.size == size);
        pictures.entries = kept;
        let gone: HashMap<Key, Entry> = gone;
        gone
    });
    drop_images(gone.into_values(), cx);
}

fn drop_images(entries: impl Iterator<Item = Entry>, cx: &mut App) {
    let images: Vec<_> = entries.filter_map(|entry| entry.image).collect();
    if images.is_empty() {
        return;
    }
    // Once no window is being drawn: the one that is would keep its copy.
    cx.defer(move |cx| {
        for image in images {
            cx.drop_image(image, None);
        }
    });
}

fn landed(key: &Key, image: Option<Arc<RenderImage>>, cx: &mut App) {
    let (waiting, gone) = PICTURES.with_borrow_mut(|pictures| {
        // Forgotten meanwhile: the list closed.
        let Some(entry) = pictures.entries.get_mut(key) else {
            return (Vec::new(), Vec::new());
        };
        entry.image = image;
        let waiting = std::mem::take(&mut entry.waiting);
        (waiting, pictures.over(key.size))
    });
    for view in waiting {
        cx.notify(view);
    }
    drop_images(gone.into_iter(), cx);
}

impl Pictures {
    /// Takes out what is past the number kept.
    fn over(&mut self, size: PictureSize) -> Vec<Entry> {
        let mut held: Vec<(u64, Key)> = (self.entries.iter())
            .filter(|(key, entry)| key.size == size && entry.waiting.is_empty())
            .map(|(key, entry)| (entry.drawn, key.clone()))
            .collect();
        let over = held.len().saturating_sub(size.keep());
        if over == 0 {
            return Vec::new();
        }
        held.sort_by_key(|(drawn, _)| *drawn);
        held.into_iter()
            .take(over)
            .filter_map(|(_, key)| self.entries.remove(&key))
            .collect()
    }
}

async fn ask_for(
    key: &Key,
    app: Option<WeakEntity<GhostexGpuiApp>>,
    cx: &mut AsyncApp,
) -> Option<Arc<RenderImage>> {
    let params = json!({
        "acceptWebp": true,
        "pageId": key.page,
        "theme": if key.light { "light" } else { "dark" },
        "width": key.size.width(),
        "withPicture": true,
    });
    for ask in 0..ASKS {
        if ask > 0 {
            cx.background_executor().timer(COMING).await;
        }
        let remote = if key.machine.is_empty() {
            None
        } else {
            let machine = key.machine.clone();
            let target = app.as_ref()?.update(cx, |app, _| {
                app.gpui_remote_gxserver_request_target(&machine)
            });
            Some(target.ok().flatten()?)
        };
        let answer = gx_rpc(remote, "/api/readVisualPageThumbnail", params.clone())
            .await
            .ok()?;
        if let Some(picture) = answer["png"].as_str() {
            let (picture, width) = (picture.to_string(), key.size.width());
            return cx
                .background_executor()
                .spawn(async move { decode(&picture, width) })
                .await;
        }
        if answer["pictureComing"] != Value::Bool(true) {
            return None;
        }
    }
    None
}

/// The pixels GPUI draws. An older Ghostex sends the picture as wide as it is stored.
fn decode(picture: &str, width: u32) -> Option<Arc<RenderImage>> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(picture)
        .ok()?;
    let mut picture = image::load_from_memory(&bytes).ok()?;
    if picture.width() > width {
        let height = (picture.height() * width / picture.width()).max(1);
        picture = picture.resize_exact(width, height, image::imageops::FilterType::Triangle);
    }
    let mut pixels = picture.into_rgba8();
    for pixel in pixels.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(pixels)])))
}

/// The play sign over the picture of a page that has a video on it; its parent is `relative`.
pub(crate) fn play_sign(size: f32) -> AnyElement {
    div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .size(px(size))
                .rounded_full()
                .bg(gpui::black().opacity(0.62))
                .child(
                    gpui::svg()
                        .path("titlebar/player-play.svg")
                        .size(px(size * 0.6))
                        .text_color(gpui::white()),
                ),
        )
        .into_any_element()
}
