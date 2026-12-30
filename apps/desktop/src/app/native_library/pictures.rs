//! The small pictures of the files in sight, asked of the computer that has them a few at a time
//! (`/api/readLibraryPictures`) and kept while they are near.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use gpui::{App, Context, RenderImage};
use serde_json::{Value, json};

use super::groups::Item;
use super::model::{LibraryPage, say};

/// Files per question. Few, so that the first ones show soon.
const AT_ONCE: usize = 12;
/// Questions on their way at a time.
const QUESTIONS: usize = 2;
/// The pictures kept; the ones drawn longest ago go first.
const KEEP: usize = 260;
/// A film's picture may take a few seconds to make.
const TIMEOUT: Duration = Duration::from_secs(60);

/// The computer's place, the row and the file's date: a changed file gets a new picture.
type Key = (usize, i64, i64);

#[derive(Default)]
struct Entry {
    image: Option<Arc<RenderImage>>,
    state: State,
    drawn: u64,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum State {
    #[default]
    Wanted,
    Asked,
    Done,
    /// The RPC failed; cleared when that computer answers again.
    Failed,
}

#[derive(Default)]
pub(super) struct Pictures {
    entries: HashMap<Key, Entry>,
    draws: u64,
    questions: usize,
}

fn has_picture(item: &Item) -> bool {
    use ghostex_paths::agents_folder::AgentsFolderKind;
    item.kind == "livePages"
        || matches!(
            AgentsFolderKind::of_file(&item.name),
            AgentsFolderKind::Pictures | AgentsFolderKind::Films
        )
}

impl Pictures {
    /// The picture of `item`, wanted from now on when it isn't here.
    pub(super) fn of(&mut self, item: &Item) -> Option<Arc<RenderImage>> {
        if !has_picture(item) || crate::app::screenshot_mode::screenshot_mode_on() {
            return None;
        }
        self.draws += 1;
        let entry = self
            .entries
            .entry((item.on, item.id, item.modified_ms))
            .or_default();
        entry.drawn = self.draws;
        entry.image.clone()
    }

    /// The picture of `item`, if it is here already.
    #[cfg(not(ghostex_web))]
    pub(super) fn have(&self, item: &Item) -> Option<Arc<RenderImage>> {
        self.entries
            .get(&(item.on, item.id, item.modified_ms))
            .and_then(|entry| entry.image.clone())
    }

    pub(super) fn forget(&mut self, cx: &mut App) {
        drop_images(std::mem::take(&mut self.entries).into_values(), cx);
    }

    /// Drops failed entries for `on` once that computer answers again, so the next draw retries.
    pub(super) fn retry_failed(&mut self, on: usize) {
        self.entries
            .retain(|key, entry| !(key.0 == on && entry.state == State::Failed));
    }

    fn over(&mut self) -> Vec<Entry> {
        let mut held: Vec<(u64, Key)> = (self.entries.iter())
            .filter(|(_, entry)| matches!(entry.state, State::Done | State::Failed))
            .map(|(key, entry)| (entry.drawn, *key))
            .collect();
        let over = held.len().saturating_sub(KEEP);
        held.sort_unstable();
        held.into_iter()
            .take(over)
            .filter_map(|(_, key)| self.entries.remove(&key))
            .collect()
    }
}

fn drop_images(entries: impl Iterator<Item = Entry>, cx: &mut App) {
    let images: Vec<_> = entries.filter_map(|entry| entry.image).collect();
    // Once no window is being drawn: the one that is would keep its copy.
    cx.defer(move |cx| {
        for image in images {
            cx.drop_image(image, None);
        }
    });
}

impl LibraryPage {
    /// Asks for the wanted pictures of one computer, those drawn last first.
    pub(super) fn ask_for_pictures(&mut self, cx: &mut Context<Self>) {
        while self.pictures.questions < QUESTIONS {
            let mut wanted: Vec<(u64, Key)> = (self.pictures.entries.iter())
                .filter(|(_, entry)| entry.state == State::Wanted)
                .map(|(key, entry)| (entry.drawn, *key))
                .collect();
            // What is far from sight by now is let go.
            wanted.sort_unstable_by(|a, b| b.cmp(a));
            for (_, key) in wanted.iter().skip(KEEP / 2) {
                self.pictures.entries.remove(key);
            }
            let Some((_, (on, ..))) = wanted.first().copied() else {
                return;
            };
            let mut keys: Vec<Key> = (wanted.into_iter())
                .map(|(_, key)| key)
                .filter(|key| key.0 == on)
                .take(AT_ONCE)
                .collect();
            keys.reverse();
            for key in &keys {
                if let Some(entry) = self.pictures.entries.get_mut(key) {
                    entry.state = State::Asked;
                }
            }
            let Some(machine) = self.computers.get(on).map(|computer| computer.id.clone()) else {
                return;
            };
            self.pictures.questions += 1;
            let ids: Vec<i64> = keys.iter().map(|(_, id, _)| *id).collect();
            cx.spawn(async move |this, cx| {
                let params = json!({ "ids": ids });
                let endpoint = "/api/readLibraryPictures";
                let answer = say(&this, &machine, endpoint, params, TIMEOUT, cx).await;
                let images = match answer {
                    Ok(answer) => Some(
                        cx.background_executor()
                            .spawn(async move {
                                (ids.iter())
                                    .map(|id| decode(&answer["pictures"][id.to_string()]))
                                    .collect::<Vec<_>>()
                            })
                            .await,
                    ),
                    Err(_) => None,
                };
                let _ = this.update(cx, |page, cx| {
                    page.pictures.questions -= 1;
                    let had_answer = images.is_some();
                    match images {
                        Some(images) => {
                            for (key, image) in keys.iter().zip(images) {
                                if let Some(entry) = page.pictures.entries.get_mut(key) {
                                    entry.image = image;
                                    entry.state = State::Done;
                                }
                            }
                        }
                        None => {
                            for key in &keys {
                                if let Some(entry) = page.pictures.entries.get_mut(key) {
                                    entry.state = State::Failed;
                                }
                            }
                        }
                    }
                    let gone = page.pictures.over();
                    drop_images(gone.into_iter(), cx);
                    page.ask_for_pictures(cx);
                    if had_answer {
                        cx.notify();
                    }
                });
            })
            .detach();
        }
    }
}

/// The pixels GPUI draws.
fn decode(picture: &Value) -> Option<Arc<RenderImage>> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(picture["base64"].as_str()?)
        .ok()?;
    let mut pixels = image::load_from_memory(&bytes).ok()?.into_rgba8();
    for pixel in pixels.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(pixels)])))
}
