//! A release's own notice: its pictures with arrows, up to five lines of summary, and the full
//! changelog folded in under them. The What's New window shows it after an update, and the update
//! window before it.
//!
//! CDXC:Updates 2026-12-30 DECISION:
//! User, of the update window: "i want the update button to show the same notice we see in what's new not the full changelog this is to entice people to upgrade basically". So both windows draw this one view.
//!
//! SEE-ALSO: whats_new_modal.rs, update_available_modal.rs, whats_new/ (what it shows).

use super::native_modal_kit::*;
use crate::whats_new::{Picture, ReleaseNews};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Context, FontWeight, HighlightStyle, Image,
    InteractiveElement as _, IntoElement, ObjectFit, ParentElement as _, Pixels, Render,
    ScrollDelta, ScrollEvent, ScrollHandle, Size, StatefulInteractiveElement as _, Styled as _,
    StyledImage as _, StyledText, TouchPhase, Window, div, img, px,
};
use gpui_component::{h_flex, v_flex};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use web_time::Instant;

/// How far two fingers travel sideways before the picture changes, and how much more sideways than
/// up or down they must go: the same as a swipe between Spaces (native_sidebar/space_gesture.rs).
const SWIPE_DISTANCE: f32 = 44.0;
const SIDEWAYS_RATIO: f32 = 1.25;

/// One swipe's progress: it changes the picture once, however long it rolls on.
#[derive(Default)]
struct PictureSwipe {
    delta: f32,
    locked: bool,
    native_phases: bool,
    last_event: Option<Instant>,
}

const BLOCK_GAP: f32 = 14.0;
/// The pictures are taken at this shape (whats-new/README.md).
const PICTURE_SHAPE: f32 = 16.0 / 10.0;
/// The picture with its words gives way down to this, so the lines and the button under it stay in
/// view when the window says more around them (a command, a warning).
const GALLERY_LEAST: f32 = 260.0;
const ARROW: f32 = 36.0;

/// A picture that is here, with its words.
#[derive(Clone)]
pub(crate) struct BigPicture {
    pub(crate) about: Picture,
    pub(crate) image: Arc<Image>,
}

/// Fetches one picture of a version; called off the main thread.
pub(crate) type PictureLoader =
    Arc<dyn Fn(&str, &Picture) -> Result<Arc<Image>, String> + Send + Sync>;
/// Shows the pictures big, starting with the one at the index.
pub(crate) type ShowBig = Rc<dyn Fn(Vec<BigPicture>, usize, &mut App)>;

#[derive(Clone)]
enum Shot {
    Loading,
    Here(Arc<Image>),
    /// No internet, or not the picture this version knows: the window goes on without it.
    Missing,
}

pub(crate) struct ReleaseNotice {
    palette: ModalPalette,
    release: ReleaseNews,
    changelog: String,
    /// One for each of the release's pictures.
    shots: Vec<Shot>,
    /// The picture on top, as an index into `shots`.
    shown: usize,
    full: bool,
    /// All of the window's (or the `panel`'s) height that isn't this view's.
    around: Rc<Cell<f32>>,
    /// The size of the dialog this is in, when that is only a part of its window.
    panel: Option<Rc<Cell<Size<Pixels>>>>,
    show_big: ShowBig,
    scroll: ScrollHandle,
    swipe: PictureSwipe,
}

impl ReleaseNotice {
    /// `around` is all of the window's height but this view's; the window may change it.
    pub(crate) fn new(
        release: ReleaseNews,
        changelog: String,
        palette: ModalPalette,
        load: &PictureLoader,
        around: Rc<Cell<f32>>,
        show_big: ShowBig,
        cx: &mut Context<Self>,
    ) -> Self {
        let shots = vec![Shot::Loading; release.pictures.len()];
        for (index, picture) in release.pictures.iter().cloned().enumerate() {
            let (load, of) = (load.clone(), release.version.clone());
            let loading = cx.background_spawn(async move { load(&of, &picture) });
            cx.spawn(async move |this, cx| {
                let shot = match loading.await {
                    Ok(image) => Shot::Here(image),
                    Err(error) => {
                        eprintln!("What's New picture {index}: {error}");
                        Shot::Missing
                    }
                };
                let _ = this.update(cx, |this, cx| {
                    this.shots[index] = shot;
                    let there = this.there();
                    if !there.contains(&this.shown) {
                        this.shown = there.first().copied().unwrap_or(0);
                    }
                    cx.notify();
                });
            })
            .detach();
        }
        Self {
            palette,
            release,
            changelog,
            shots,
            shown: 0,
            full: false,
            around,
            panel: None,
            show_big,
            scroll: ScrollHandle::new(),
            swipe: PictureSwipe::default(),
        }
    }

    /// For a dialog drawn inside a larger window, which keeps its size in `panel`.
    pub(crate) fn in_panel(mut self, panel: Rc<Cell<Size<Pixels>>>) -> Self {
        self.panel = Some(panel);
        self
    }

    /// Two fingers (or a sideways wheel) over the picture: one picture on or back per swipe, as
    /// space_gesture.rs does for Spaces. Returns whether the event went sideways; a mostly
    /// up-or-down one is left to scroll the page.
    fn swipe_picture(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) -> bool {
        let swipe = &mut self.swipe;
        let now = Instant::now();
        if event.touch_phase == TouchPhase::Started {
            swipe.native_phases = true;
            swipe.delta = 0.0;
            swipe.locked = false;
        } else if !swipe.native_phases
            && swipe
                .last_event
                .is_none_or(|last| now.duration_since(last).as_millis() >= 64)
        {
            swipe.delta = 0.0;
            swipe.locked = false;
        }
        swipe.last_event = Some(now);
        let (x, y) = match event.delta {
            ScrollDelta::Pixels(delta) => (-f32::from(delta.x), -f32::from(delta.y)),
            ScrollDelta::Lines(delta) => (-delta.x * 16.0, -delta.y * 16.0),
        };
        if x.abs() < 2.0 || x.abs() <= y.abs() * SIDEWAYS_RATIO {
            return false;
        }
        if x.abs() < 6.0 || swipe.locked {
            return true;
        }
        if x.signum() != swipe.delta.signum() {
            swipe.delta = 0.0;
        }
        swipe.delta += x;
        if swipe.delta.abs() >= SWIPE_DISTANCE {
            swipe.locked = true;
            let by = swipe.delta.signum() as isize;
            self.step(by, cx);
        }
        true
    }

    /// The pictures that are here or still coming.
    fn there(&self) -> Vec<usize> {
        (0..self.shots.len())
            .filter(|index| !matches!(self.shots[*index], Shot::Missing))
            .collect()
    }

    /// One picture on or back, round and round.
    pub(crate) fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let there = self.there();
        if let Some(at) = there.iter().position(|index| *index == self.shown) {
            let next = (at as isize + by).rem_euclid(there.len() as isize);
            self.shown = there[next as usize];
            cx.notify();
        }
    }

    fn open_big(&mut self, cx: &mut Context<Self>) {
        let mut pictures = Vec::new();
        let mut index = None;
        for (at, (about, shot)) in self.release.pictures.iter().zip(&self.shots).enumerate() {
            if let Shot::Here(image) = shot {
                if at == self.shown {
                    index = Some(pictures.len());
                }
                pictures.push(BigPicture {
                    about: about.clone(),
                    image: image.clone(),
                });
            }
        }
        if let Some(index) = index {
            (self.show_big)(pictures, index, cx);
        }
    }

    pub(crate) fn toggle_full(&mut self, cx: &mut Context<Self>) {
        self.full = !self.full;
        if self.full {
            // Its button moves to the top, with the changelog under it.
            self.scroll.scroll_to_bottom();
        }
        cx.notify();
    }

    fn arrow(&self, by: isize, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        // Solid: the circle lies on a picture, not on the blurred window.
        let fill = hsla(p.solid_surface);
        let hovered = fill.blend(hsla(p.raised));
        let (id, label, icon) = if by < 0 {
            (
                "whats-new-previous",
                "Previous picture",
                "titlebar/chevron-left.svg",
            )
        } else {
            (
                "whats-new-next",
                "Next picture",
                "titlebar/chevron-right.svg",
            )
        };
        div()
            .absolute()
            .top_0()
            .bottom_0()
            .map(|this| match by < 0 {
                true => this.left(px(10.0)),
                false => this.right(px(10.0)),
            })
            .flex()
            .items_center()
            .child(
                div()
                    .id(id)
                    .role(gpui::Role::Button)
                    .aria_label(ghostex_i18n::tr(label).to_string())
                    .occlude()
                    .size(px(ARROW))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .bg(fill)
                    .border_1()
                    .border_color(hsla(p.hairline))
                    .cursor_pointer()
                    .hover(move |this| this.bg(hovered))
                    .on_press(cx, move |this, _, cx| this.step(by, cx))
                    .child(modal_icon(icon, 18.0, p.foreground)),
            )
            .into_any_element()
    }

    /// The picture with its arrows, and under it its words with "1 of 4" beside them.
    fn gallery(&self, width: f32, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self.palette;
        let there = self.there();
        let at = there.iter().position(|index| *index == self.shown)?;
        let about = self.release.pictures.get(self.shown)?;
        let many = there.len() > 1;
        let shot = div()
            .id("whats-new-picture")
            .size_full()
            .flex()
            .items_center()
            .justify_center();
        let shot = match &self.shots[self.shown] {
            Shot::Here(image) => shot
                .role(gpui::Role::Button)
                .aria_label(ghostex_i18n::tr_args(
                    "Make bigger: {picture}",
                    &[("picture", &about.title)],
                ))
                .cursor(gpui::CursorStyle::ZoomIn)
                .on_press(cx, |this, _, cx| this.open_big(cx))
                .child(
                    img(image.clone())
                        .size_full()
                        .object_fit(ObjectFit::Contain)
                        .rounded(px(MODAL_RADIUS_CONTROL)),
                ),
            _ => shot.child(modal_spinner(p.muted)),
        };
        let frame = div()
            .relative()
            .w_full()
            .h(px((width / PICTURE_SHAPE).round()))
            .min_h_0()
            .flex_shrink(1.0)
            .rounded(px(MODAL_RADIUS_CONTROL))
            .border_1()
            .border_color(hsla(p.hairline))
            .bg(hsla(p.panel))
            .overflow_hidden()
            .when(many, |this| {
                this.on_scroll(cx.listener(|this, event: &ScrollEvent, window, cx| {
                    if this.swipe_picture(event, cx) {
                        window.prevent_default();
                        cx.stop_propagation();
                    }
                }))
            })
            .child(shot)
            .when(many, |this| {
                this.child(self.arrow(-1, cx)).child(self.arrow(1, cx))
            });
        let words = h_flex()
            .w_full()
            .flex_shrink_0()
            .items_start()
            .gap(px(12.0))
            .text_size(px(UI_TEXT_BODY))
            .line_height(px(20.15))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(caption(about, hsla(p.muted))),
            )
            .when(many, |this| {
                this.child(
                    div()
                        .flex_shrink_0()
                        .text_color(hsla(p.muted))
                        .child(count(at, there.len())),
                )
            });
        Some(
            v_flex()
                .w_full()
                .min_h(px(GALLERY_LEAST))
                // The open changelog is longer than any window: it scrolls.
                .map(|this| match self.full {
                    true => this.flex_shrink_0(),
                    false => this.flex_shrink(1.0),
                })
                .gap(px(8.0))
                .child(frame)
                .child(words)
                .into_any_element(),
        )
    }
}

/// "Title. What it shows."
pub(crate) fn caption(about: &Picture, muted: gpui::Hsla) -> StyledText {
    let title = format!("{}.", about.title.trim_end_matches('.'));
    let words = format!("{title} {}", about.text);
    let words = words.trim_end().to_string();
    let strong = HighlightStyle {
        font_weight: Some(FontWeight::SEMIBOLD),
        ..Default::default()
    };
    let quiet = HighlightStyle {
        color: Some(muted),
        ..Default::default()
    };
    let end = words.len();
    let mut styles = vec![(0..title.len(), strong)];
    if title.len() < end {
        styles.push((title.len()..end, quiet));
    }
    StyledText::new(words).with_highlights(styles)
}

/// "1 of 4"
pub(crate) fn count(at: usize, of: usize) -> String {
    ghostex_i18n::tr_args(
        "{number} of {count}",
        &[
            ("number", &(at + 1).to_string()),
            ("count", &of.to_string()),
        ],
    )
}

impl Render for ReleaseNotice {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let place = self
            .panel
            .as_ref()
            .map_or_else(|| window.viewport_size(), |panel| panel.get());
        let room = f32::from(place.height) - self.around.get();
        let width = f32::from(place.width) - MODAL_WINDOW_PADDING * 2.0;
        let summary: String = self
            .release
            .summary
            .iter()
            .map(|line| format!("- {line}\n"))
            .collect();
        let gallery = self.gallery(width, cx);
        let full = modal_natural_action_button(
            &p,
            "whats-new-full-changelog",
            if self.full {
                "Hide the full changelog"
            } else {
                "Full changelog"
            },
            ModalButtonTone::Neutral,
            |this: &mut Self, _, cx| this.toggle_full(cx),
            cx,
        );
        // It takes all the room under its button, so the button is on top when it is open.
        let changelog = self.full.then(|| {
            MarkdownBox::new("whats-new-changelog", self.changelog.clone(), &p)
                .scrolls_within((room - MODAL_FOOTER_BUTTON_HEIGHT - BLOCK_GAP).max(160.0))
        });
        div()
            .relative()
            .size_full()
            .child(
                v_flex()
                    .id("whats-new-scroll")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .gap(px(BLOCK_GAP))
                    .children(gallery)
                    .when(!summary.is_empty(), |this| {
                        let summary = MarkdownBox::new("whats-new-summary", summary, &p);
                        this.child(div().w_full().flex_shrink_0().child(summary))
                    })
                    .child(h_flex().w_full().flex_shrink_0().child(full))
                    .children(changelog),
            )
            .child(modal_edge_scrollbar(&self.scroll))
    }
}
