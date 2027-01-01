//! The card a published HTML page (`ghostex show`) gets in the transcript: a window bar with three
//! dots and the file name, a scaled-down picture of the page fading out at its bottom (with "Open
//! page" over it on hover), then the title, "Ghostex page · file.html", the Answered pill once
//! the reader sent the page's answers, and Open.
//!
//! The picture is taken by the desktop app from the page the first time the user opens it in the
//! floating page window (`app/visual_page_thumbnails.rs`), or, for a page published since
//! 2026-11-02, from a hidden browser as soon as its card is drawn in the chat on screen
//! (`app/visual_page_background_pictures.rs`). It is stored with the page in gxserver and read
//! through the chat core (`loadPageThumbnail`, answered as a `pageThumbnail` host action), so the web
//! build and the phone show the same one. Until it exists the window shows a plain placeholder: a
//! page icon and the file name.
//!
//! CDXC:SessionChat 2026-10-11 SEE-ALSO:
//! The user's decision is on server/src/visual_pages/thumbnail.rs. The asking rules are packages/gx-chat-core/src/transcript/page_thumbnails.rs; the measurements are packages/gx-chat-core/visual/page-card.json; the phone draws the same card in apps/mobile/app/src/chat/native/transcript/PageCard.tsx.

use super::{appearance::ChatAppearance, state::NativeChatView};
use crate::app::native_chat::cursor::ChatCursor as _;
use base64::Engine as _;
use ghostex_gx_chat_core::extras::page_menu::{self, PageAction};
use ghostex_gx_chat_core::visual as gxv;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Context, FontWeight, ImageFormat, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    StyledImage as _, div, img, px, svg,
};
use serde_json::{Value, json};
use std::{cell::RefCell, collections::HashMap, sync::Arc, time::Duration};

/// `packages/gx-chat-core/visual/page-card.json`.
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct PageCardVisual {
    radius: f32,
    bar_height: f32,
    dot_size: f32,
    dot_gap: f32,
    preview_height: f32,
    fade_height: f32,
    footer_padding_x: f32,
    footer_padding_y: f32,
    title_size: f32,
    detail_size: f32,
    thumbnail_width: f32,
    thumbnail_height: f32,
}

static VISUAL: std::sync::LazyLock<PageCardVisual> = std::sync::LazyLock::new(|| {
    serde_json::from_str(include_str!(
        "../../../../../packages/gx-chat-core/visual/page-card.json"
    ))
    .expect("shared page card")
});

const CARD_GROUP: &str = "chat-page-card";
/// The widest a waiting page of a coordinator's thread is, about 60% of the chat, beside the small
/// rows around it (gx-chat-core `transcript/inbox_deliveries.rs`).
const DELIVERED_WIDTH: f32 = 460.0;
/// How long after the card opens its page in the floating window it asks for the new picture.
const PICTURE_AFTER_OPEN: Duration = Duration::from_secs(4);

/// One page's picture as this view knows it.
#[derive(Default)]
struct Thumbnail {
    image: Option<Arc<gpui::Image>>,
    /// True when the stored PNG has a transparent background composited onto the card's backdrop.
    transparent: bool,
    /// The picture is the page's current one (or there will be none); nothing more to ask.
    settled: bool,
    /// A read is out, or the wait before the next one is running.
    asking: bool,
    /// The page's address, as the card that asked shows it.
    url: String,
    missing: MissingPicture,
}

/// What a card without a picture shows (the core's `missing`, gx-chat-core
/// transcript/page_thumbnails.rs).
#[derive(Clone, Copy, Default, PartialEq)]
enum MissingPicture {
    /// Nothing yet: the picture is on its way.
    #[default]
    Loading,
    /// The page icon: no picture to be had for now.
    None,
    /// The page was deleted.
    Gone,
}

/// The pictures of the transcript's page cards, by `(page_id, answered, light)` so switching theme
/// or answering a page fetches the matching picture cleanly.
#[derive(Default)]
pub(crate) struct PageThumbnails {
    entries: RefCell<HashMap<(String, bool, bool), Thumbnail>>,
}

impl PageThumbnails {
    /// Every picture, for a chat view that is going away (`images.rs`,
    /// `release_chat_images_with_view`).
    pub(super) fn take_pictures(&self) -> Vec<Arc<gpui::Image>> {
        self.entries
            .borrow_mut()
            .drain()
            .filter_map(|(_, thumbnail)| thumbnail.image)
            .collect()
    }
}

/// What a drawn page card's Open needs.
#[derive(Clone, PartialEq)]
struct TagPage {
    page_id: String,
    url: String,
    title: String,
    file: Option<String>,
}

/// The page cards this view drew, by each Q-tag they ask (upper case): `None` once two different
/// pages asked the same tag, which only the core can tell apart.
#[derive(Default)]
pub(crate) struct TagPages {
    by_tag: RefCell<HashMap<String, Option<TagPage>>>,
}

/// Whether the Work panel lists an ask named `tag` (gx-chat-core work_panel.rs `ask_row`, whose
/// rows carry `"ask"` and `"askRow": true`): its Q-tag pill focuses that row, not a page.
fn names_work_ask(value: &Value, tag: &str) -> bool {
    match value {
        Value::Object(map) => {
            (map.get("askRow") == Some(&Value::Bool(true))
                && map
                    .get("ask")
                    .and_then(Value::as_str)
                    .is_some_and(|ask| ask.eq_ignore_ascii_case(tag)))
                || map.values().any(|child| names_work_ask(child, tag))
        }
        Value::Array(items) => items.iter().any(|child| names_work_ask(child, tag)),
        _ => false,
    }
}

impl NativeChatView {
    /// Remembers a page card's tags as it is drawn, for `open_tag_page`.
    pub(super) fn remember_tag_page(&self, page: &gxv::PageRef) {
        let (Some(page_id), Some(tags)) = (page.page_id(), page.questions.as_ref()) else {
            return;
        };
        let seen = TagPage {
            page_id: page_id.to_string(),
            url: page.url.clone(),
            title: page.title.clone(),
            file: page.file.clone(),
        };
        let mut by_tag = self.visual.tag_pages.by_tag.borrow_mut();
        for tag in tags {
            let entry = by_tag
                .entry(tag.to_ascii_uppercase())
                .or_insert_with(|| Some(seen.clone()));
            match entry {
                Some(known) if known.page_id != seen.page_id => *entry = None,
                Some(_) => *entry = Some(seen.clone()),
                None => {}
            }
        }
    }

    /// A Q-tag pill's click that names a page card this view drew: the page opens at once, as the
    /// card's Open does, instead of after the core's answer. False leaves the click to the core.
    ///
    /// CDXC:SessionChat 2026-11-18 WHY:
    /// User: "when i click this Q4170 it doesn't open right away, takes a while to open", with the page's card right above the pill. The card's Open floats the page from the view, but the pill sent `openMarkdownLink` to the chat core and waited for its Open effect; on a long chat the core's queue was seconds deep (`gxChat.host.slowTurn` waited 15 to 27 s while a reply streamed), so the page came up late, while the window itself opens in about 150 ms (`gpui.visualPage.openTiming`). The view now opens the page itself when it drew exactly one page card asking that tag and the Work panel has no ask by it; anything else (a form, a page not drawn yet, a tag two pages ask, a work ask) still goes to the core's `jump_to_tag`.
    pub(super) fn open_tag_page(&mut self, tag: &str, cx: &mut Context<Self>) -> bool {
        if !super::visual_popup::FLOATING_PAGES {
            return false;
        }
        let Some(page) = self
            .visual
            .tag_pages
            .by_tag
            .borrow()
            .get(&tag.to_ascii_uppercase())
            .cloned()
            .flatten()
        else {
            return false;
        };
        if self.snapshot["withdrawnPages"][&page.page_id]["replaced"] == true
            || names_work_ask(&self.snapshot["coordinatorBoard"], tag)
        {
            return false;
        }
        self.open_page_card(page.url, page.title, page.file, Some(page.page_id), cx);
        true
    }

    /// A page card's Open: where Settings > Chat > Open Ghostex pages in says on a host that floats
    /// pages, else where the chat opens every web link. Every card goes to the host's setting
    /// whatever the block's `"open"` says (CDXC:SessionChat DECISION in
    /// app/visual_page_modal_lifecycle.rs).
    pub(super) fn open_page_card(
        &mut self,
        url: String,
        title: String,
        file: Option<String>,
        page_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let floating = super::visual_popup::FLOATING_PAGES;
        // The floating window pictures a page that has no picture yet once it has loaded
        // (app/visual_page_thumbnails.rs); ask for it again a moment after opening.
        if let (true, Some(page_id)) = (floating, page_id.clone()) {
            let timer = cx.background_executor().timer(PICTURE_AFTER_OPEN);
            cx.spawn(async move |this, cx| {
                timer.await;
                let _ = this.update(cx, |this, cx| {
                    let light = ChatAppearance::current(&this.snapshot).light;
                    let theme = if light { "light" } else { "dark" };
                    this.invoke(
                        json!({"type": "loadPageThumbnail", "pageId": page_id, "theme": theme, "fresh": true}),
                        cx,
                    )
                });
            })
            .detach();
        }
        if floating {
            // Floated from the view, so the core never sees the open: tell it, and a page that
            // waits only to be looked at counts as seen (gx-chat-core `questions/later.rs`
            // `seen_on_open`; the core leaves any other page alone).
            if let Some(page_id) = page_id.as_deref().filter(|id| !id.is_empty()) {
                self.invoke(json!({"type": "pageOpened", "pageId": page_id}), cx);
            }
            cx.emit(super::state::NativeChatEvent::Host(json!({
                "type": "open",
                "modal": "visualPage",
                "url": url,
                "title": title,
                "file": file,
            })));
        } else {
            self.invoke(
                json!({"type":"openMarkdownLink","href":url,"external":false}),
                cx,
            )
        }
    }

    /// The page's picture, asking the core for it the first time the card is drawn and again,
    /// while the card is still drawn, each time the core said to wait.
    pub(super) fn page_thumbnail(
        &self,
        page_id: &str,
        url: &str,
        answered: bool,
        light: bool,
        cx: &Context<Self>,
    ) -> Option<(Arc<gpui::Image>, bool)> {
        // CDXC:ScreenshotMode 2026-12-16 WHY: a card's picture was taken from the page unmasked
        // and is stored on gxserver, so while Broadcast mode is on no picture is drawn (or asked
        // for) and none is taken (app/visual_page_thumbnails.rs); the card shows as it does
        // before its first picture, and its pictures come back when Broadcast mode turns off.
        if crate::app::screenshot_mode::screenshot_mode_on() {
            return None;
        }
        let key = (page_id.to_string(), answered, light);
        let mut entries = self.visual.page_thumbnails.entries.borrow_mut();
        // Keep the same-theme preview in place during the post-answer refresh.
        let previous = answered
            .then(|| {
                entries
                    .get(&(page_id.to_string(), false, light))
                    .and_then(|old| old.image.clone().map(|image| (image, old.transparent)))
            })
            .flatten();
        let entry = entries.entry(key).or_default();
        if entry.url.is_empty() {
            entry.url = url.to_string();
        }
        if !entry.settled && !entry.asking {
            entry.asking = true;
            let page_id = page_id.to_string();
            let theme = if light { "light" } else { "dark" };
            // Asked on the next turn of the loop, because this runs while the row is rendering.
            cx.spawn(async move |this, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.invoke(
                        json!({"type": "loadPageThumbnail", "pageId": page_id, "theme": theme}),
                        cx,
                    )
                });
            })
            .detach();
        }
        entry
            .image
            .as_ref()
            .map(|image| (image.clone(), entry.transparent))
            .or(previous)
    }

    /// What the card of a page without a picture shows; call after `page_thumbnail`.
    fn missing_picture(
        &self,
        page_id: Option<&str>,
        answered: bool,
        light: bool,
    ) -> MissingPicture {
        // Broadcast mode hides the pictures there are, so none is on its way.
        if crate::app::screenshot_mode::screenshot_mode_on() {
            return MissingPicture::None;
        }
        page_id.map_or(MissingPicture::None, |id| {
            self.visual
                .page_thumbnails
                .entries
                .borrow()
                .get(&(id.to_string(), answered, light))
                .map_or(MissingPicture::Loading, |entry| entry.missing)
        })
    }

    /// The core's `pageThumbnail` answer (`{pageId, png, settled, retryInMs, theme, transparent}`).
    pub(super) fn receive_page_thumbnail(&mut self, params: &Value, cx: &mut Context<Self>) {
        let page_id = params["pageId"].as_str().unwrap_or_default().to_string();
        if page_id.is_empty() {
            return;
        }
        let format_hint = params["format"].as_str();
        let image = params["png"]
            .as_str()
            .and_then(|png| base64::engine::general_purpose::STANDARD.decode(png).ok())
            .map(|bytes| {
                let is_webp = format_hint == Some("webp")
                    || (bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP");
                let format = if is_webp {
                    ImageFormat::Webp
                } else {
                    ImageFormat::Png
                };
                Arc::new(gpui::Image::from_bytes(format, bytes))
            });
        let settled = params["settled"].as_bool().unwrap_or(true);
        let retry = params["retryInMs"].as_u64();
        let missing = match params["missing"].as_str() {
            Some("loading") => MissingPicture::Loading,
            Some("gone") => MissingPicture::Gone,
            _ => MissingPicture::None,
        };
        let response_light = match params["theme"].as_str() {
            Some("light") => Some(true),
            Some("dark") => Some(false),
            _ => None,
        };
        let transparent = params["transparent"].as_bool().unwrap_or(false);
        // The page has no picture and is new enough to be pictured unopened: the card that asked
        // is drawn, so the desktop pictures it in the background. Each answer offers it again (the
        // desktop takes each page once per run), so a page let go for now is offered again.
        let picture_unopened = super::visual_popup::FLOATING_PAGES
            && params["backgroundPicture"] == true
            && (image.is_none() || !transparent);
        let mut unopened_url = None;
        let mut replaced = Vec::new();
        {
            let mut entries = self.visual.page_thumbnails.entries.borrow_mut();
            for ((id, _, entry_light), entry) in entries.iter_mut() {
                if *id != page_id {
                    continue;
                }
                if let Some(target_light) = response_light
                    && *entry_light != target_light
                {
                    continue;
                }
                // A stale picture stays up until its replacement arrives.
                if let Some(image) = &image {
                    entry.transparent = transparent;
                    if let Some(old) = entry.image.replace(image.clone())
                        && old.id != image.id
                    {
                        replaced.push(old);
                    }
                }
                entry.settled = settled;
                entry.missing = missing;
                if picture_unopened && !entry.url.is_empty() {
                    unopened_url.get_or_insert_with(|| entry.url.clone());
                }
            }
        }
        if let Some(url) = unopened_url {
            cx.emit(super::state::NativeChatEvent::Host(json!({
                "type": "sessionChatHostAction",
                "action": "pictureUnopenedPage",
                "pageId": page_id.as_str(),
                "url": url,
            })));
        }
        // GPUI keeps a decoded copy of each picture it painted until it is told to let it go;
        // the notify below draws the card with its new picture first.
        self.release_page_pictures(replaced, cx);
        if let (false, Some(retry)) = (settled, retry) {
            // Waits, then lets the next draw of the card ask again: a card scrolled away asks
            // nothing until it is drawn.
            let timer = cx.background_executor().timer(Duration::from_millis(retry));
            cx.spawn(async move |this, cx| {
                timer.await;
                let _ = this.update(cx, |this, cx| {
                    let mut entries = this.visual.page_thumbnails.entries.borrow_mut();
                    for ((id, _, entry_light), entry) in entries.iter_mut() {
                        if *id == page_id
                            && response_light.is_none_or(|target| *entry_light == target)
                        {
                            entry.asking = false;
                        }
                    }
                    drop(entries);
                    cx.notify();
                });
            })
            .detach();
        }
        cx.notify();
    }

    /// A published HTML page: the window preview card, opened by the chat's own link handling (or
    /// in the floating page window when the block asks for it).
    ///
    /// CDXC:SessionChat 2026-10-06 WHY: The page's address is a random capability URL on gxserver that tells the reader nothing, so the card names the file the agent published instead (`file`, printed by `ghostex show`); a block without one just says it is an interactive page.
    /// `real_title` is the page's title in its message's real twin while Broadcast mode masked it:
    /// Copy reference and Reference in chat name the page by it.
    pub(super) fn visual_page_card(
        &self,
        key: &str,
        page: gxv::PageRef,
        real_title: Option<String>,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let v = &*VISUAL;
        let chat = cx.weak_entity();
        let page_id = page.page_id().map(str::to_string);
        // The reader already sent this page's answers (`answeredPages`, page_answers.rs).
        let answered = page_id.as_deref().is_some_and(|page_id| {
            self.snapshot["answeredPages"]
                .as_array()
                .is_some_and(|ids| ids.iter().any(|id| id == page_id))
        });
        // When, for the words left of Answered (gx-chat-core page_answers.rs `answered_times`).
        let answered_at = page_id
            .as_deref()
            .filter(|_| answered && !self.delivered_row)
            .and_then(|page_id| self.page_time("pageAnsweredAt", page_id));
        // An unfinished page's card says when it was sent, unless the line over it does.
        let sent_at = page_id
            .as_deref()
            .filter(|_| !answered && !self.delivered_row)
            .and_then(|page_id| self.page_time("pageSentAt", page_id));
        // Answered, with the reader's answers card right under it, which names the page and opens
        // it again (Q2995).
        if answered
            && page_id
                .as_deref()
                .is_some_and(|id| self.answers_right_below(id))
        {
            return div().into_any_element();
        }
        let open_questions = page_id
            .as_deref()
            .and_then(|id| self.snapshot["pageOpenQuestions"][id].as_u64())
            .unwrap_or(0) as usize;
        // Its questions a later block withdrew, some or all (`withdrawnPages`, the core's
        // open_questions.rs): the card says so where an answered page says Answered.
        let mut fully_withdrawn = false;
        let mut is_user_withdrawn = false;
        let mut is_updating = false;
        let mut replaced_by: Option<(String, String, Option<String>)> = None;
        let withdrawn = page_id
            .as_deref()
            .filter(|_| !answered)
            .map(|page_id| &self.snapshot["withdrawnPages"][page_id])
            .filter(|entry| entry.is_object())
            .map(|entry| {
                let tags: Vec<&str> = entry["tags"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .collect();
                let total = entry["total"].as_u64().unwrap_or(0) as usize;
                // A newer `ghostex show` of the same file replaced it (the core's
                // `Asker::replaced`); the newest card is the page.
                if entry["replaced"] == true {
                    if let Some(target) = entry["replacedBy"].as_object() {
                        let new_url = target
                            .get("url")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string();
                        if !new_url.is_empty() {
                            let new_title = target
                                .get("title")
                                .and_then(Value::as_str)
                                .filter(|s| !s.is_empty())
                                .unwrap_or("Updated page")
                                .to_string();
                            let new_id = target
                                .get("id")
                                .and_then(Value::as_str)
                                .filter(|s| !s.is_empty())
                                .map(str::to_string);
                            replaced_by = Some((new_url, new_title, new_id));
                        }
                    }
                    (
                        "Replaced".to_string(),
                        "Replaced by a newer version of this page".to_string(),
                    )
                } else if entry["withdrawnByUser"] == true || entry["retired"] == true {
                    fully_withdrawn = true;
                    is_user_withdrawn = true;
                    (
                        "Withdrawn".to_string(),
                        "Withdrawn, no answer needed".to_string(),
                    )
                } else if entry["updating"] == true {
                    is_updating = true;
                    let target = entry["updatingTarget"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .map(|t| format!("Updating: {t} is revising this page"))
                        .unwrap_or_else(|| {
                            "The agent is preparing an updated version of this page".to_string()
                        });
                    ("Updating".to_string(), target)
                } else if tags.len() >= total {
                    fully_withdrawn = true;
                    (
                        "Withdrawn".to_string(),
                        "Withdrawn, no answer needed".to_string(),
                    )
                } else {
                    (
                        format!("{} of {total} withdrawn", tags.len()),
                        format!("{}: withdrawn, no answer needed", tags.join(", ")),
                    )
                }
            });
        // Where the page sits in the ? pill's list: a page still waiting offers Snooze, a
        // snoozed one says so on the button that brings it back (gx-chat-core questions/later.rs).
        let waiting = page_id
            .as_deref()
            .filter(|_| !answered)
            .and_then(|page_id| self.question_section_of(page_id))
            .filter(|section| section == "unanswered" || section == "later");
        // `laterQuestions` too: the list leaves rows out while a filter is on.
        let later = !answered
            && (waiting.as_deref() == Some("later")
                || page_id.as_deref().is_some_and(|page_id| {
                    self.snapshot["laterQuestions"]
                        .as_array()
                        .is_some_and(|ids| ids.iter().any(|id| id == page_id))
                }));
        let waiting = waiting.or_else(|| later.then(|| "later".to_string()));
        // Removed from Chat Resources without an answer (gx-chat-core questions/later.rs): the card
        // says Canceled where a withdrawn page says Withdrawn.
        let canceled = page_id
            .as_deref()
            .filter(|_| !answered)
            .and_then(|page_id| self.question_section_of(page_id))
            // A seen-only page cleared from the Inbox lists as `seen` (gx-chat-core `SEEN_STATUS`).
            .is_some_and(|section| section == "canceled" || section == "seen");
        // A page that waited only to be looked at and was cleared from the dock (Mark all read,
        // Dismiss) reads Seen, as one marked seen on the page does (gx-chat-core
        // questions/later.rs `mark_seen`).
        let seen_only = page.awaits_seen && page.questions.is_none();
        // A page its agent retired is on that removed list too, but reads Replaced or Withdrawn
        // (`withdrawnPages`, gx-chat-core transcript/document.rs).
        let replaced = page_id
            .as_deref()
            .is_some_and(|id| self.snapshot["withdrawnPages"][id]["replaced"] == true);
        let withdrawn = if replaced || is_user_withdrawn || is_updating {
            withdrawn
        } else if canceled && seen_only {
            Some(("Seen".to_string(), "Seen, no answer needed".to_string()))
        } else if canceled {
            Some((
                "Canceled".to_string(),
                "Canceled, no answer needed".to_string(),
            ))
        } else {
            withdrawn
        };
        // CDXC:SessionChat 2026-12-12 DECISION:
        // Answered, Seen and other finished Live pages take one row. A partial withdrawal or
        // active Updating state leaves the card open. Summary can still fold pending cards.
        let resolved = answered || (canceled && !is_updating) || replaced || fully_withdrawn;
        let waiting = waiting.filter(|_| !resolved);
        let later = later && !resolved;
        // A thread's page the reader is done with is the small row every other delivery is
        // (gx-chat-core `transcript/inbox_deliveries.rs`).
        let seen = canceled && seen_only;
        if self.delivered_row && (answered || (seen && !replaced && !is_user_withdrawn)) {
            let menu = self.page_menu_rows(
                page_id.as_deref(),
                &page.url,
                &crate::app::screenshot_mode::real_piece(&page.title, real_title.as_deref()),
                &page.title,
                false,
                false,
                seen,
            );
            let delivery = super::inbox_delivery_card::Delivery {
                key: key.to_string(),
                icon: "titlebar/file.svg",
                tooltip: if answered {
                    "Pings \u{b7} Live page"
                } else {
                    "Finished \u{b7} Live page"
                }
                .to_string(),
                title: page.title.clone(),
                time: self.delivered_time.clone(),
                picture: page_id
                    .as_deref()
                    .and_then(|id| self.page_thumbnail(id, &page.url, answered, p.light, cx))
                    .map(|(image, _)| (image, v.thumbnail_width / v.thumbnail_height)),
                happened: if answered {
                    "You answered"
                } else {
                    "You looked at it"
                }
                .to_string(),
                menu,
            };
            return self.inbox_card(
                delivery,
                move |chat, _, cx| {
                    chat.open_page_card(
                        page.url.clone(),
                        page.title.clone(),
                        page.file.clone(),
                        page_id.clone(),
                        cx,
                    )
                },
                p,
                cx,
            );
        }
        let collapsible = p.collapse_page_cards && !resolved;
        let fold_key = format!("page-card:{key}");
        let expanded = !collapsible || self.is_expanded(&fold_key, false);
        if !expanded {
            return self.collapsed_visual_page_card(
                key,
                fold_key,
                page,
                real_title,
                page_id,
                answered,
                open_questions,
                waiting.is_some(),
                sent_at,
                p,
                cx,
            );
        }
        let picture = page_id
            .as_deref()
            .and_then(|page_id| self.page_thumbnail(page_id, &page.url, answered, p.light, cx));
        let missing = self.missing_picture(page_id.as_deref(), answered, p.light);
        let detail = match &page.file {
            Some(file) => format!("Live page · {file}"),
            None => "Live page".to_string(),
        };
        let file = page.file.clone();
        // A page that waited only to be looked at says Seen once marked so (CDXC:SessionChat
        // 2026-11-11 DECISION in server/src/visual_pages/publish.rs).
        let done_label = if page.awaits_seen && page.questions.is_none() {
            "Seen"
        } else {
            "Answered"
        };
        let gxv::PageRef { title, url, .. } = page;
        let other_browser_url = url.clone();
        #[cfg(not(ghostex_web))]
        let is_shared = page_id
            .as_deref()
            .is_some_and(crate::app::window::share_link_popover::is_page_shared);
        #[cfg(ghostex_web)]
        let is_shared = false;
        let bar_label = file.clone().unwrap_or_else(|| title.clone());
        let page_title = title.clone();
        let aria = format!("Open page {title}");
        let opened_page = page_id.clone();
        let open = move |cx: &mut App| {
            let url = url.clone();
            let opened_page = opened_page.clone();
            let _ = chat.update(cx, |chat, cx| {
                chat.open_page_card(url, page_title.clone(), file.clone(), opened_page, cx)
            });
        };
        let open_card = open.clone();
        let replaced_chat = cx.weak_entity();
        let window_bg = p.card_row;
        let bar_hover = super::cards::card_hover_fill(p);
        let collapse_key = fold_key.clone();
        let collapse_btn_key = fold_key;
        let starred = page_id.as_deref().is_some_and(|page_id| {
            self.snapshot["starredPages"]
                .as_array()
                .is_some_and(|ids| ids.iter().any(|id| id == page_id))
        });
        // The ⋯ menu's rows, which a right-click anywhere on the card opens too.
        let menu_rows = self.page_menu_rows(
            page_id.as_deref(),
            &other_browser_url,
            &crate::app::screenshot_mode::real_piece(&title, real_title.as_deref()),
            &title,
            waiting.is_some(),
            // Its button on the card has the lengths until it is snoozed; from then on they are here.
            later,
            canceled && !replaced && !is_user_withdrawn,
        );
        let card_menu_rows = menu_rows.clone();
        let compact_picture = resolved.then(|| match &picture {
            Some((image, _)) => img(image.clone())
                .w(px(48.0 * s))
                .h(px(30.0 * s))
                .flex_shrink_0()
                .rounded(px(4.0 * s))
                .into_any_element(),
            None => svg()
                .path("titlebar/file-type-html.svg")
                .size(px(18.0 * s))
                .flex_shrink_0()
                .text_color(p.muted)
                .into_any_element(),
        });
        // CDXC:SessionChat 2026-12-15 DECISION:
        // User, of the one-row finished cards: "i dont liek how the 3 dots shift the open and answered buttons ... show them only on hover for desktop", then picked "B: dots over title end on hover" on the Keep Inbox row buttons aligned page (Q1607). The row keeps no space for the ⋯: Open stays on the card's right edge like a waiting card's Open, and while the pointer is over the card the ⋯ appears at the end of the title, which ends short of it (the user's "fades out under it": a glass card is see-through, so the title is cut, never painted over). GPUI applies hover styles only when painting, so the view keeps the hovered card (`hovered_page_card`) to lay the title out again. Supersedes the ⋯ after Open.
        //
        // CDXC:LivePages 2026-12-26 DECISION:
        // User, of the ⋯ on an answered page's card: "if we show 3 dots on hover on the answered page (long press on mobile) so i can do the actions that we have for it in finished", and "same for unanswered we ned to show this same hting the ones that make sense on hover in 3 dots that appears to the left of the time basically". So a waiting card has the ⋯ in the same place, before its time, and no longer always in its window bar. Supersedes the place, not the menu, of the 2026-12-09 decision ("please move the share/export/favorite buttons to be in a 3 button menu on the top right of the card in the chat"): the footer still keeps Open and the state chips, and a starred page its small yellow star.
        let hover_menu = self.hover_menu_button(key, &menu_rows, p, cx);
        let bar = div()
            .flex()
            .items_center()
            .gap(px(10.0 * s))
            .h(px(v.bar_height * s))
            .px(px(12.0 * s))
            .bg(p.card_panel)
            .border_b(px(1.0))
            .border_color(p.border)
            .child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .gap(px(v.dot_gap * s))
                    .children((0..3).map(|_| {
                        div()
                            .size(px(v.dot_size * s))
                            .rounded_full()
                            .bg(p.muted.opacity(0.3))
                    })),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_center()
                    .text_size(px(11.5 * s))
                    .text_color(p.muted)
                    .child(bar_label),
            )
            // Balances the dots so the name sits in the middle of the bar, and holds the page's
            // star (gx-chat-core questions/later.rs `starred_page_ids`) and, in Summary view, the
            // collapse button at its right end.
            .child(
                div()
                    .flex_shrink_0()
                    .min_w(px((v.dot_size * 3.0 + v.dot_gap * 2.0) * s))
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(2.0 * s))
                    .when(page_id.is_some(), |this| {
                        this.when(starred, |this| this.child(starred_mark(p)))
                    })
                    .when(collapsible, |this| {
                        let key = key.to_string();
                        let fold_key = collapse_btn_key.clone();
                        this.child(collapse_button(
                            &key,
                            fold_key,
                            self.current_disclosure_row(),
                            p,
                            cx,
                        ))
                    }),
            );
        let bar: AnyElement = if collapsible {
            let disclosure_row = self.current_disclosure_row();
            bar.id(SharedString::from(format!("visual-page-bar:{key}")))
                .role(gpui::Role::Button)
                .aria_label("Collapse page preview")
                .chat_cursor_pointer()
                .hover(move |style| style.bg(bar_hover))
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.toggle_disclosure(&collapse_key, disclosure_row, cx);
                }))
                .into_any_element()
        } else {
            bar.into_any_element()
        };
        // Under window glass, keep the preview area transparent so it blends directly with the
        // card's own translucent surface (`window_bg`) with no separate dark/light slab. When
        // glass is off (solid theme or gpui-web), match the card's own surface (`window_bg`).
        let preview_bg = if p.window_glass {
            gpui::transparent_black()
        } else {
            window_bg
        };
        let has_picture = picture.is_some();
        let preview = div()
            .relative()
            .w_full()
            .h(px(v.preview_height * s))
            .overflow_hidden()
            .bg(preview_bg)
            .when(p.window_glass, |this| {
                this.border_b(px(1.0)).border_color(p.border)
            })
            .map(|this| match picture {
                // As wide as the card, cut at the bottom: the top of the page is what it opens on.
                // Wrapped in a plain `div` with `aspect_ratio` so GPUI/Taffy computes height from
                // the card width (`width / 1.6`) rather than the 2x PNG's intrinsic 1000px height.
                Some((picture, _transparent)) => this.child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .w_full()
                        .aspect_ratio(v.thumbnail_width / v.thumbnail_height)
                        .child(img(picture).size_full().object_fit(gpui::ObjectFit::Fill)),
                ),
                // The card's bar and lower line name the page already, so only the icon.
                None => this
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(missing == MissingPicture::None, |this| {
                        this.child(
                            svg()
                                .path("titlebar/file-type-html.svg")
                                .size(px(22.0 * s))
                                .text_color(p.muted),
                        )
                    })
                    .when(missing == MissingPicture::Gone, |this| {
                        this.child(
                            div()
                                .text_size(px(v.detail_size * s))
                                .text_color(p.muted)
                                .child("This page was deleted"),
                        )
                    }),
            })
            // On opaque themes (glass off), fade the preview cleanly into the card's solid footer;
            // on window glass, avoid painting a dark/opaque fade band over the translucent surface.
            .when(has_picture && !p.window_glass, |this| {
                this.child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .bottom_0()
                        .h(px(v.fade_height * s))
                        .bg(gpui::linear_gradient(
                            180.0,
                            gpui::linear_color_stop(window_bg.opacity(0.0), 0.0),
                            gpui::linear_color_stop(window_bg, 1.0),
                        )),
                )
            })
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(p.background.opacity(0.45))
                    .opacity(0.0)
                    .group_hover(CARD_GROUP, |style| style.opacity(1.0))
                    .child(primary_button("Open page", p)),
            );
        let footer = div()
            .flex()
            .items_center()
            .gap(px(if resolved { 8.0 } else { 12.0 } * s))
            .px(px(v.footer_padding_x * s))
            .py(px(if resolved { 7.0 } else { v.footer_padding_y } * s))
            // On a narrow chat the picture gives way before the title does.
            .children(compact_picture.map(|picture| {
                div()
                    .min_w_0()
                    .flex_shrink(1.0)
                    .overflow_hidden()
                    .child(picture)
            }))
            .when(resolved && starred, |this| this.child(starred_mark(p)))
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(px(if resolved { 96.0 * s } else { 0.0 }))
                    .child(
                        div()
                            .truncate()
                            .text_size(px(v.title_size * s))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.foreground)
                            .child(title),
                    )
                    .when(!resolved, |this| {
                        this.child(
                            div()
                                .truncate()
                                .text_size(px(v.detail_size * s))
                                .text_color(p.muted)
                                .child(detail),
                        )
                    }),
            )
            .children(hover_menu)
            .children(
                sent_at
                    .filter(|_| !resolved)
                    .map(|time| page_time_label(format!("visual-page-sent-at:{key}"), time, p)),
            )
            .when_some(withdrawn, |this, (label, hint)| {
                let hint = SharedString::from(hint);
                this.child(
                    div()
                        .id(SharedString::from(format!("page-withdrawn:{key}")))
                        .flex()
                        .items_center()
                        .flex_shrink_0()
                        .px(px(8.0 * s))
                        .py(px(2.0 * s))
                        .rounded_full()
                        .bg(p.muted.opacity(0.14))
                        .text_size(px(11.0 * s))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.muted)
                        .role(gpui::Role::Status)
                        .aria_label(hint.clone())
                        .tooltip(move |window, cx| {
                            crate::app::screenshot_mode::tooltip(hint.clone()).build(window, cx)
                        })
                        .child(label),
                )
            })
            .when_some(replaced_by, |this, (new_url, new_title, new_id)| {
                let (rest, hover) = if p.light { (0.07, 0.11) } else { (0.10, 0.15) };
                let hover_fill = p.foreground.opacity(hover);
                let chat = replaced_chat.clone();
                this.child(
                    div()
                        .id(SharedString::from(format!("visual-page-new-version:{key}")))
                        .role(gpui::Role::Button)
                        .aria_label("Open new version")
                        .flex_shrink_0()
                        .h(px(28.0 * s))
                        .px(px(11.0 * s))
                        .flex()
                        .items_center()
                        .rounded(px(8.0 * s))
                        .bg(p.foreground.opacity(rest))
                        .text_color(p.foreground)
                        .text_size(px(12.5 * s))
                        .font_weight(FontWeight::MEDIUM)
                        .chat_cursor_pointer()
                        .hover(move |style| style.bg(hover_fill))
                        .child("Open new version")
                        .on_click(move |_, _, cx| {
                            cx.stop_propagation();
                            let _ = chat.update(cx, |chat, cx| {
                                chat.open_page_card(
                                    new_url.clone(),
                                    new_title.clone(),
                                    None,
                                    new_id.clone(),
                                    cx,
                                )
                            });
                        }),
                )
            })
            .when_some(waiting.zip(page_id.clone()), |this, (_, page_id)| {
                let snoozed = later.then(|| self.snoozed_word(&page_id));
                this.child(snooze_button(key, &page_id, snoozed, p, cx))
            })
            .children(
                answered_at
                    .map(|time| page_time_label(format!("visual-page-answered-at:{key}"), time, p)),
            )
            .when(answered, |this| {
                let good = super::page_answers::answered_color(p);
                this.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.0 * s))
                        .flex_shrink_0()
                        .px(px(8.0 * s))
                        .py(px(2.0 * s))
                        .rounded_full()
                        .bg(good.opacity(0.14))
                        .text_size(px(11.0 * s))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(good)
                        .child(
                            svg()
                                .path("titlebar/check.svg")
                                .size(px(11.0 * s))
                                .text_color(good),
                        )
                        .child(done_label),
                )
            })
            .when(is_shared, |this| {
                let good = super::page_answers::answered_color(p);
                this.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.0 * s))
                        .flex_shrink_0()
                        .px(px(8.0 * s))
                        .py(px(2.0 * s))
                        .rounded_full()
                        .bg(good.opacity(0.14))
                        .text_size(px(11.0 * s))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(good)
                        .child(
                            svg()
                                .path("titlebar/world.svg")
                                .size(px(11.0 * s))
                                .text_color(good),
                        )
                        .child("Shared"),
                )
            })
            .child(
                div()
                    .id(SharedString::from(format!("visual-page-open:{key}")))
                    .flex_shrink_0()
                    .role(gpui::Role::Button)
                    .aria_label("Open")
                    .chat_cursor_pointer()
                    // The card behind it opens the page too; one press opens it once.
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        open(cx)
                    })
                    .child(primary_button("Open", p)),
            );
        div()
            .id(SharedString::from(format!("visual-page:{key}")))
            .group(CARD_GROUP)
            .flex()
            .flex_col()
            .w_full()
            .when(self.delivered_row, |card| {
                card.max_w(px(DELIVERED_WIDTH * s))
            })
            .min_w_0()
            .overflow_hidden()
            .bg(window_bg)
            .border_1()
            .border_color(p.border)
            .rounded(px(v.radius * s))
            .role(gpui::Role::Button)
            .aria_label(aria)
            .chat_cursor_pointer()
            .hover(|style| style.border_color(p.muted.opacity(0.6)))
            .on_click(move |_, _, cx| open_card(cx))
            .when(!card_menu_rows.is_empty(), |this| {
                this.on_hover(self.page_card_hover(key, cx))
            })
            .when(!card_menu_rows.is_empty(), |this| {
                this.on_mouse_down(
                    gpui::MouseButton::Right,
                    cx.listener(move |chat, event: &gpui::MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        chat.show_page_card_menu(
                            card_menu_rows.clone(),
                            event.position,
                            window,
                            cx,
                        );
                    }),
                )
            })
            .when(!resolved, |this| this.child(bar).child(preview))
            .child(footer)
            .into_any_element()
    }

    /// A Live page collapsed to one compact row in Summary view: page icon tile, title,
    /// open-questions pill (if any), and Open button. Clicking the row expands the full preview
    /// card; clicking Open opens the page directly.
    #[allow(clippy::too_many_arguments)]
    fn collapsed_visual_page_card(
        &self,
        key: &str,
        fold_key: String,
        page: gxv::PageRef,
        real_title: Option<String>,
        page_id: Option<String>,
        answered: bool,
        open_questions: usize,
        waiting: bool,
        sent_at: Option<(String, String)>,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let shape = &*super::cards::SINGLE_LINE_CARD;
        let chat = cx.weak_entity();
        let gxv::PageRef {
            title, url, file, ..
        } = page;
        let page_title = title.clone();
        let expand_aria = format!("Expand page {title}");
        let menu_rows = self.page_menu_rows(
            page_id.as_deref(),
            &url,
            &crate::app::screenshot_mode::real_piece(&title, real_title.as_deref()),
            &title,
            waiting,
            true,
            false,
        );
        let opened_page = page_id.clone();
        let open = move |cx: &mut App| {
            let url = url.clone();
            let opened_page = opened_page.clone();
            let _ = chat.update(cx, |chat, cx| {
                chat.open_page_card(url, page_title.clone(), file.clone(), opened_page, cx)
            });
        };
        let mut tile = shape.tile("titlebar/file-type-html.svg", p);
        if open_questions > 0 {
            tile = tile.child(shape.ask_badge(p));
        } else if answered {
            tile = tile.child(shape.check_badge(p));
        }
        let mut head = div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap(px(super::cards::TITLE_ROW_GAP * s))
            .w_full()
            .min_w_0()
            .h(px(shape.header_height(s)))
            .px(px(shape.padding_x * s))
            .child(tile)
            .child(
                shape
                    .title(div().flex_1().min_w_0().truncate(), p)
                    .text_color(p.foreground)
                    .child(title),
            );
        if open_questions > 0 {
            let label = if open_questions == 1 {
                "1 open question".to_string()
            } else {
                format!("{open_questions} open questions")
            };
            head = head.child(shape.pill(None, Some(label), super::ask_card::ask_color(p), p));
        }
        head = head
            .children(self.hover_menu_button(key, &menu_rows, p, cx))
            .children(
                sent_at.map(|time| page_time_label(format!("visual-page-sent-at:{key}"), time, p)),
            );
        head = head.child(
            div()
                .id(SharedString::from(format!("visual-page-open:{key}")))
                .flex_shrink_0()
                .role(gpui::Role::Button)
                .aria_label("Open")
                .chat_cursor_pointer()
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    open(cx)
                })
                .child(primary_button("Open", p)),
        );
        let head = super::ask_card::single_line_press_head(
            head,
            SharedString::from(format!("visual-page:{key}")),
            "Expand page",
            false,
            p,
        )
        .aria_label(expand_aria)
        .on_click({
            let row = self.current_disclosure_row();
            cx.listener(move |this, _, _, cx| {
                this.toggle_disclosure(&fold_key, row, cx);
            })
        })
        .when(!menu_rows.is_empty(), |this| {
            this.on_hover(self.page_card_hover(key, cx)).on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(move |chat, event: &gpui::MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    chat.show_page_card_menu(menu_rows.clone(), event.position, window, cx);
                }),
            )
        });
        shape
            .shell(div().w_full().min_w_0().overflow_hidden(), p)
            .child(head)
            .into_any_element()
    }
}

impl NativeChatView {
    /// A page's time in `field` of the document (`pageAnsweredAt`, `pageSentAt`): its words and the
    /// full time.
    fn page_time(&self, field: &str, page_id: &str) -> Option<(String, String)> {
        let time = &self.snapshot[field][page_id];
        Some((
            time["label"].as_str()?.to_string(),
            time["title"].as_str()?.to_string(),
        ))
    }

    /// The card's ⋯, while the pointer is over the card.
    pub(super) fn hover_menu_button(
        &self,
        key: &str,
        rows: &[Value],
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        (!rows.is_empty() && self.hovered_page_card.as_deref() == Some(key))
            .then(|| page_menu_button(key, rows.to_vec(), p, cx))
    }

    /// Keeps which card the pointer is over (`hovered_page_card`).
    pub(super) fn page_card_hover(
        &self,
        key: &str,
        cx: &Context<Self>,
    ) -> Box<dyn Fn(&bool, &mut gpui::Window, &mut App) + 'static> {
        let key = key.to_string();
        Box::new(cx.listener(move |chat, hovered: &bool, _, cx| {
            let was = chat.hovered_page_card.as_deref() == Some(key.as_str());
            if *hovered && !was {
                chat.hovered_page_card = Some(key.clone());
                cx.notify();
            } else if !*hovered && was {
                chat.hovered_page_card = None;
                cx.notify();
            }
        }))
    }
}

/// When a page was answered or sent, muted, with the full time on hover.
fn page_time_label(id: String, (label, title): (String, String), p: &ChatAppearance) -> AnyElement {
    div()
        .id(SharedString::from(id))
        .flex_shrink_0()
        .whitespace_nowrap()
        .text_size(px(11.0 * p.scale))
        .text_color(p.muted)
        .tooltip(move |window, cx| {
            crate::app::screenshot_mode::tooltip(title.clone()).build(window, cx)
        })
        .child(label)
        .into_any_element()
}

/// The collapse chevron at the right end of an expanded page card's window bar in Summary view.
fn collapse_button(
    key: &str,
    fold_key: String,
    row: Option<super::row_details::RowRef>,
    p: &ChatAppearance,
    cx: &Context<NativeChatView>,
) -> AnyElement {
    let s = p.scale;
    let hover = p.foreground;
    div()
        .id(SharedString::from(format!("visual-page-collapse:{key}")))
        .role(gpui::Role::Button)
        .aria_label("Collapse page preview")
        .flex_shrink_0()
        .size(px(22.0 * s))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(5.0 * s))
        .chat_cursor_pointer()
        .hover(move |style| style.bg(hover.opacity(0.08)))
        .tooltip(|window, cx| {
            crate::app::screenshot_mode::tooltip("Collapse preview").build(window, cx)
        })
        .child(
            svg()
                .path("titlebar/chevron-up.svg")
                .size(px(14.0 * s))
                .text_color(p.muted),
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            this.toggle_disclosure(&fold_key, row, cx);
        }))
        .into_any_element()
}

/// What ends a snooze, on a page's card, a form and a Chat Resources row, as in the Inbox
/// (CDXC:Snooze 2027-01-01 in gx-chat-core questions/later.rs).
pub(super) const BRING_BACK: &str = "Bring back";

/// The star yellow of a starred page (the settings' favourite star,
/// window/settings_modal/fields/tag_list.rs).
pub(super) const STAR_YELLOW: u32 = 0xf3cd5f;

/// The filled button the card opens its page with (also the hover label over the picture).
/// "Snooze" with its lengths on a page still waiting: the question form's quiet button
/// (`ask_soft_menu_button`), which keeps its press from opening the page behind it. On a snoozed one
/// (`snoozed`: its words) the same button is the mark, with a clock and an x, and brings it back: a
/// mark and a second button beside it left the title no room.
fn snooze_button(
    key: &str,
    page_id: &str,
    snoozed: Option<String>,
    p: &ChatAppearance,
    cx: &Context<NativeChatView>,
) -> AnyElement {
    let s = p.scale;
    let (rest, hover) = if p.light { (0.07, 0.11) } else { (0.10, 0.15) };
    let hover_fill = p.foreground.opacity(hover);
    let later = snoozed.is_some();
    let words = snoozed.unwrap_or_else(|| "Snooze".to_string());
    let label = if later {
        format!("{BRING_BACK}: {words}")
    } else {
        words.clone()
    };
    let glyph = |path: &'static str| svg().path(path).size(px(12.0 * s)).text_color(p.muted);
    let page_id = page_id.to_string();
    div()
        .id(SharedString::from(format!("visual-page-snooze:{key}")))
        .role(gpui::Role::Button)
        .aria_label(label)
        .flex_shrink_0()
        .h(px(28.0 * s))
        .px(px(11.0 * s))
        .flex()
        .items_center()
        .gap(px(5.0 * s))
        .rounded(px(8.0 * s))
        .bg(p.foreground.opacity(rest))
        .text_color(p.foreground)
        .text_size(px(12.5 * s))
        .font_weight(FontWeight::MEDIUM)
        .chat_cursor_pointer()
        .hover(move |style| style.bg(hover_fill))
        .when(later, |this| {
            this.child(glyph("titlebar/clock.svg"))
                .tooltip(|window, cx| {
                    crate::app::screenshot_mode::tooltip(BRING_BACK).build(window, cx)
                })
        })
        .child(words)
        .child(glyph(if later {
            "titlebar/x.svg"
        } else {
            "titlebar/chevron-down.svg"
        }))
        .on_click(
            cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                if later {
                    cx.stop_propagation();
                    this.invoke(
                        json!({"type": "questionForLater", "id": page_id, "later": false}),
                        cx,
                    );
                } else {
                    let rows = super::option_menu::question_snooze_rows(&page_id);
                    this.open_button_menu(rows, event, window, cx);
                }
            }),
        )
        .into_any_element()
}

/// The address of the page's exported file (server/src/visual_pages/exported.rs): the page's own
/// address with `/export`, which the reader's browser downloads.
#[cfg_attr(not(ghostex_web), allow(dead_code))]
pub(crate) fn exported_page_url(url: &str) -> String {
    let end = url.find(['?', '#']).unwrap_or(url.len());
    format!("{}/export", url[..end].trim_end_matches('/'))
}

/// A Live page card's ⋯ menu command that the app runs, not the chat core: Share link and the
/// desktop's Export (`event` is the host message the old buttons sent).
pub(super) const PAGE_CARD_HOST_COMMAND: &str = "pageCardHost";

/// The toggle key of a page card's ⋯ menu (menu_toggle.rs).
const PAGE_MENU_TRIGGER: &str = "chat-page-card-more";

impl NativeChatView {
    /// A Live page card's ⋯ and right-click menu, in the page window's groups
    /// (window/visual_page_modal/more_menu_panel.rs): Your answer (Take back answer), Off my list (Dismiss while it
    /// waits, and with `snooze` Snooze, which the card's own button offers otherwise; Mark as unread once dismissed), Use elsewhere, then More with Star, Export page and
    /// Import answers. `reference_title` names the page in a copied reference; `title` is the one
    /// drawn. The page's theme stays in its window, which it acts on.
    /// SEE-ALSO: the phone's `pageMenuRows` (apps/mobile/app/src/chat/native/cards/CardMoreMenu.tsx).
    #[allow(clippy::too_many_arguments)]
    fn page_menu_rows(
        &self,
        page_id: Option<&str>,
        page_url: &str,
        reference_title: &str,
        title: &str,
        waiting: bool,
        snooze: bool,
        dismissed: bool,
    ) -> Vec<Value> {
        let Some(page_id) = page_id else {
            return other_browser_row(page_url).into_iter().collect();
        };
        let mut rows = Vec::new();
        // Over the headings: it belongs to none of them.
        if dismissed && !waiting {
            rows.push(json!({
                "label": "Mark as unread",
                "iconPath": "titlebar/arrow-back-up.svg",
                "command": {"type": "markInboxUnread", "pageId": page_id},
            }));
        }
        let answer = match self.snapshot["pageAnswer"][page_id].as_str() {
            Some("sent") => Some((PageAction::TakeBack, "takeBackAnswer")),
            Some("takenBack") => Some((PageAction::PutBack, "putAnswerBack")),
            _ => None,
        };
        if let Some((action, command)) = answer {
            rows.push(json!({"heading": true, "label": page_menu::ANSWER}));
            rows.push(json!({
                "label": action.label(),
                "iconPath": action.icon(),
                "command": {"type": command, "id": page_id},
            }));
        }
        if waiting {
            rows.push(json!({"heading": true, "label": "Off my list"}));
            if snooze {
                rows.push(json!({
                    "label": "Snooze",
                    "iconPath": "modals/settings/moon.svg",
                    "children": super::option_menu::question_snooze_rows(page_id),
                }));
            }
            rows.push(json!({
                "label": "Discard",
                "iconPath": "titlebar/x.svg",
                "command": {"type": "cancelQuestion", "id": page_id},
            }));
        }
        rows.push(json!({"heading": true, "label": "Use elsewhere"}));
        rows.extend(page_reference_rows(page_id, reference_title));
        #[cfg(not(ghostex_web))]
        rows.push(json!({
            "label": if crate::app::window::share_link_popover::is_page_shared(page_id) {
                "Manage shared link"
            } else {
                "Share link\u{2026}"
            },
            "iconPath": "titlebar/link.svg",
            "command": {"type": PAGE_CARD_HOST_COMMAND, "event": {
                "type": "shareVisualPage",
                "pageId": page_id,
                "title": title,
            }},
        }));
        #[cfg(ghostex_web)]
        let _ = title;
        rows.extend(other_browser_row(page_url));
        rows.push(json!({"separator": true}));
        let starred = self.snapshot["starredPages"]
            .as_array()
            .is_some_and(|ids| ids.iter().any(|id| id == page_id));
        // The desktop has its own gxserver build the file and saves it
        // (app/visual_page_modal_lifecycle.rs `export_visual_page_to_file`), which works for a page
        // on a computer with an older Ghostex; the web build hands the page's export address to
        // the browser. The file is one HTML page anyone can open and answer in a browser; its Send
        // gives the answers as JSON, which the chat box imports (CDXC:SessionChat 2026-11-13
        // DECISION in server/src/visual_pages/exported.rs).
        #[cfg(not(ghostex_web))]
        let export = json!({"type": PAGE_CARD_HOST_COMMAND, "event": {
            "type": "exportVisualPage",
            "url": page_url,
        }});
        #[cfg(ghostex_web)]
        let export = json!({
            "type": "openMarkdownLink",
            "href": exported_page_url(page_url),
            "external": true,
        });
        #[allow(unused_mut)]
        let mut more = vec![
            json!({
                "label": if starred { "Unstar page" } else { "Star page" },
                "iconPath": if starred { "titlebar/star-filled.svg" } else { "titlebar/star.svg" },
                "command": {"type": "pageStar", "id": page_id, "starred": !starred},
            }),
            json!({
                "label": "Export page",
                "iconPath": "titlebar/file-down.svg",
                "command": export,
            }),
        ];
        #[cfg(not(ghostex_web))]
        more.push(json!({
            "label": PageAction::SendToClaude.label(),
            "iconPath": PageAction::SendToClaude.icon(),
            "tooltip": PageAction::SendToClaude.hint(),
            "command": {"type": PAGE_CARD_HOST_COMMAND, "event": {
                "type": "sendVisualPageToClaude",
                "url": page_url,
            }},
        }));
        // The web build picks no file here: its chat box takes the answers file.
        #[cfg(not(ghostex_web))]
        more.push(json!({
            "label": "Import answers",
            "iconPath": "titlebar/file-up.svg",
            "command": {"type": PAGE_CARD_IMPORT_COMMAND},
        }));
        rows.push(json!({"label": "More", "iconPath": "titlebar/dots.svg", "children": more}));
        rows
    }
}

/// Import answers on the card's menu, which the chat runs itself (composer_attach.rs).
pub(super) const PAGE_CARD_IMPORT_COMMAND: &str = "pageCardImport";

/// Copy reference and Reference in chat for a Live page: `[<label of its title>](page:<id>)` for
/// both (gx-chat-core `item_references::page_link`), the pill gxserver quotes for the agent (the
/// page's title, file and open questions, server/src/chat_item_quotes/page.rs). Empty when the id
/// is not one a `page:` link can carry. The phone's page ⋯ has the same pair (`pageMenuRows` in
/// CardMoreMenu.tsx).
///
/// CDXC:SessionChat 2026-12-13 DECISION:
/// User, on a Live page card's ⋯ menu: "i can't reference a page in the chat box and can't copy a reference here, pls add those". The card's menu gets the one pair of names every surface uses (CDXC:SessionChat 2026-11-25 in item_references.rs), which the 2026-12-09 move of the card's buttons into the ⋯ menu had left out on the desktop.
fn page_reference_rows(page_id: &str, title: &str) -> Vec<Value> {
    let Some(link) = ghostex_gx_chat_core::transcript::item_references::page_link(title, page_id)
    else {
        return Vec::new();
    };
    vec![
        json!({
            "label": "Copy reference",
            "iconPath": "titlebar/hash.svg",
            "command": {"type": "copyText", "text": link},
        }),
        json!({
            "label": "Reference in chat",
            "iconPath": "titlebar/quote.svg",
            "command": {"type": "appendToDraft", "text": link, "inline": true},
        }),
    ]
}

/// The one-time "open this page in the other browser" row of a page card's menu: Open in
/// External Browser while Settings > Browser > Open links in is the Internal Browser, Open in
/// Internal Browser while it is the System Default Browser. The desktop only: the web build is
/// already a browser.
///
/// CDXC:SessionChat 2026-12-12 DECISION:
/// Feedback #1577: "Right-clicking a Live page card in chat should offer a one-time way to open that HTML page in the other browser." Internal Browser set shows Open in External Browser (the system default browser); System Default Browser set shows Open in Internal Browser (the project's Ghostex Browser). The pick applies to that open only and never changes the setting. The row sits in the card's ⋯ menu and in the menu a right-click on the card opens.
#[cfg(not(ghostex_web))]
fn other_browser_row(page_url: &str) -> Option<Value> {
    if page_url.trim().is_empty() {
        return None;
    }
    let external =
        crate::shared_settings::shared_sidebar_settings_snapshot().web_links_open_in_app();
    Some(json!({
        "label": if external { "Open in External Browser" } else { "Open in Internal Browser" },
        "iconPath": if external { "titlebar/external-link.svg" } else { "titlebar/browser.svg" },
        "command": {"type": PAGE_CARD_HOST_COMMAND, "event": {
            "type": "openVisualPageInOtherBrowser",
            "url": page_url,
            "external": external,
        }},
    }))
}

#[cfg(ghostex_web)]
fn other_browser_row(_page_url: &str) -> Option<Value> {
    None
}

/// Open in Side Panel: the page in the project's Ghostex Browser for this open only (the host's
/// `openVisualPageInOtherBrowser`, as a page card's Open in Internal Browser). The desktop only.
#[cfg(not(ghostex_web))]
pub(super) fn side_panel_row(page_url: &str) -> Option<Value> {
    if page_url.trim().is_empty() {
        return None;
    }
    Some(json!({
        "label": "Open in Side Panel",
        "iconPath": "titlebar/browser.svg",
        "command": {"type": PAGE_CARD_HOST_COMMAND, "event": {
            "type": "openVisualPageInOtherBrowser",
            "url": page_url,
            "external": false,
        }},
    }))
}

#[cfg(ghostex_web)]
pub(super) fn side_panel_row(_page_url: &str) -> Option<Value> {
    None
}

/// The yellow star beside the ⋯ of a starred page: shows the state; Unstar is in the menu.
fn starred_mark(p: &ChatAppearance) -> AnyElement {
    let s = p.scale;
    svg()
        .path("titlebar/star-filled.svg")
        .size(px(13.0 * s))
        .flex_shrink_0()
        .text_color(gpui::Hsla::from(gpui::rgb(STAR_YELLOW)))
        .into_any_element()
}

/// The ⋯ at the right end of the card's window bar. Its press never opens the page behind it.
fn page_menu_button(
    key: &str,
    rows: Vec<Value>,
    p: &ChatAppearance,
    cx: &Context<NativeChatView>,
) -> AnyElement {
    let s = p.scale;
    let hover = p.foreground;
    div()
        .id(SharedString::from(format!("visual-page-more:{key}")))
        .role(gpui::Role::Button)
        .aria_label("More page actions")
        .flex_shrink_0()
        .size(px(22.0 * s))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(5.0 * s))
        .chat_cursor_pointer()
        .hover(move |style| style.bg(hover.opacity(0.08)))
        .tooltip(|window, cx| {
            crate::app::screenshot_mode::tooltip("More actions").build(window, cx)
        })
        .child(
            svg()
                .path("titlebar/dots.svg")
                .size(px(14.0 * s))
                .text_color(p.muted),
        )
        .on_click(
            cx.listener(move |chat, event: &gpui::ClickEvent, window, cx| {
                cx.stop_propagation();
                chat.menu_toggle.arm(PAGE_MENU_TRIGGER);
                chat.show_page_card_menu(rows.clone(), event.position(), window, cx);
            }),
        )
        .into_any_element()
}

impl NativeChatView {
    /// Shows a page card's menu at `at`, from its ⋯ or a right-click on the card.
    pub(super) fn show_page_card_menu(
        &mut self,
        rows: Vec<Value>,
        at: gpui::Point<gpui::Pixels>,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        // A chat drawn in one of its own windows (the floating chat) keeps the menu there.
        let in_main = self
            .open_main_window(cx)
            .is_none_or(|main| main == window.window_handle());
        if in_main {
            self.show_chat_menu_at(rows, at, 230.0, window, cx);
        } else {
            self.show_chat_menu_in_window_at(rows, at, 230.0, window, cx);
        }
    }
}

fn primary_button(label: &'static str, p: &ChatAppearance) -> AnyElement {
    let s = p.scale;
    div()
        .flex()
        .items_center()
        .gap(px(5.0 * s))
        .h(px(28.0 * s))
        .px(px(11.0 * s))
        .rounded(px(8.0 * s))
        .bg(p.control_primary)
        .text_size(px(12.5 * s))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(p.background)
        .child(label)
        .child(
            svg()
                .path("titlebar/arrow-up-right.svg")
                .size(px(13.0 * s))
                .text_color(p.background),
        )
        .into_any_element()
}
