//! The What's New window: a release's pictures, up to five lines of summary, the full changelog
//! folded in under them, and the way out for whom the release doesn't work as the last line.
//!
//! CDXC:Updates 2026-12-30 DECISION:
//! User, of its place and size: "It should be a little bit less wide so we see more text. The height of it needs to match the default height of a live page ... The same center placement in the middle of the main window". So it is as high as a page (`VisualPage` in app/model/app_modal_kind.rs) and as wide as the update window.
//!
//! SEE-ALSO: whats_new/mod.rs (what it shows), app/whats_new_lifecycle.rs (the button and what opens it), app/whats_new_picture.rs (a picture made big), src/bin/native_modal_demo/whats_new.rs (preview).

use super::native_modal_kit::*;
use crate::whats_new::{News, Picture};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Context, FocusHandle, FontWeight, HighlightStyle, Image,
    InteractiveElement as _, IntoElement, KeyDownEvent, ObjectFit, ParentElement as _, Render,
    ScrollHandle, StatefulInteractiveElement as _, Styled as _, StyledImage as _, StyledText,
    Window, div, img, px,
};
use gpui_component::{h_flex, v_flex};
use std::rc::Rc;
use std::sync::Arc;

pub(crate) const WHATS_NEW_MODAL_WIDTH: f32 = 640.0;
/// The height a page opens at.
pub(crate) const WHATS_NEW_MODAL_HEIGHT: f32 = 820.0;
/// A release with only fixes: its changelog is the window, no longer than it needs to be.
const FIXES_MAX_HEIGHT: f32 = 560.0;
const TITLE_HEIGHT: f32 = 19.5;
/// All of the window but its scrolling part.
const AROUND: f32 = MODAL_WINDOW_PADDING * 2.0
    + TITLE_HEIGHT
    + MODAL_SECTION_GAP * 2.0
    + MODAL_FOOTER_BUTTON_HEIGHT;
const BLOCK_GAP: f32 = 14.0;
/// The pictures are taken at this shape (whats-new/README.md).
const PICTURE_SHAPE: f32 = 16.0 / 10.0;
const ARROW: f32 = 36.0;

pub(crate) enum WhatsNewCommand {
    Close,
    /// Shows `pictures` big, starting with the one at `index`.
    ShowBig {
        pictures: Vec<BigPicture>,
        index: usize,
    },
    /// The last line's button, on a computer that can go back.
    Downgrade,
    /// The last line's button elsewhere.
    Report,
}

/// A picture that is here, with its words.
#[derive(Clone)]
pub(crate) struct BigPicture {
    pub(crate) about: Picture,
    pub(crate) image: Arc<Image>,
}

pub(crate) type WhatsNewHost = Rc<dyn Fn(WhatsNewCommand, &mut App)>;
/// Fetches one picture of a version; called off the main thread.
pub(crate) type PictureLoader =
    Arc<dyn Fn(&str, &Picture) -> Result<Arc<Image>, String> + Send + Sync>;

#[derive(Clone)]
enum Shot {
    Loading,
    Here(Arc<Image>),
    /// No internet, or not the picture this version knows: the window goes on without it.
    Missing,
}

pub(crate) struct WhatsNewModalWindow {
    host: WhatsNewHost,
    palette: ModalPalette,
    version: String,
    news: News,
    /// One for each of the release's pictures.
    shots: Vec<Shot>,
    /// The picture on top, as an index into `shots`.
    shown: usize,
    full: bool,
    /// This computer can go back to an older version from here.
    downgrades: bool,
    scroll: ScrollHandle,
    fit: ModalFit,
    focus_handle: FocusHandle,
}

impl WhatsNewModalWindow {
    pub(crate) fn new(
        version: String,
        news: News,
        palette: ModalPalette,
        load: PictureLoader,
        host: WhatsNewHost,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);
        let (of, pictures) = match &news.release {
            Some(release) => (release.version.clone(), release.pictures.clone()),
            None => Default::default(),
        };
        let shots = vec![Shot::Loading; pictures.len()];
        for (index, picture) in pictures.into_iter().enumerate() {
            let (load, of) = (load.clone(), of.clone());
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
            host,
            palette,
            version,
            fit: match news.release {
                Some(_) => ModalFit::fixed(),
                None => ModalFit::new(),
            },
            news,
            shots,
            shown: 0,
            full: false,
            downgrades: false,
            scroll: ScrollHandle::new(),
            focus_handle,
        }
    }

    /// With Downgrade as the last line's button.
    pub(crate) fn with_downgrade(mut self, downgrades: bool) -> Self {
        self.downgrades = downgrades;
        self
    }

    /// The pictures that are here or still coming.
    fn there(&self) -> Vec<usize> {
        (0..self.shots.len())
            .filter(|index| !matches!(self.shots[*index], Shot::Missing))
            .collect()
    }

    /// One picture on or back, round and round.
    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let there = self.there();
        if let Some(at) = there.iter().position(|index| *index == self.shown) {
            let next = (at as isize + by).rem_euclid(there.len() as isize);
            self.shown = there[next as usize];
            cx.notify();
        }
    }

    fn show_big(&mut self, cx: &mut Context<Self>) {
        let Some(release) = &self.news.release else {
            return;
        };
        let mut pictures = Vec::new();
        let mut index = None;
        for (at, (about, shot)) in release.pictures.iter().zip(&self.shots).enumerate() {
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
            (self.host)(WhatsNewCommand::ShowBig { pictures, index }, cx);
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

    fn close_and_send(
        &mut self,
        command: WhatsNewCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.remove_window();
        (self.host)(command, cx);
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.modifiers.modified() {
            return;
        }
        match event.keystroke.key.as_str() {
            "escape" => self.close_and_send(WhatsNewCommand::Close, window, cx),
            "left" => self.step(-1, cx),
            "right" => self.step(1, cx),
            _ => return,
        }
        cx.stop_propagation();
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
        let about = self.news.release.as_ref()?.pictures.get(self.shown)?;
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
                .on_press(cx, |this, _, cx| this.show_big(cx))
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
            .rounded(px(MODAL_RADIUS_CONTROL))
            .border_1()
            .border_color(hsla(p.hairline))
            .bg(hsla(p.panel))
            .overflow_hidden()
            .child(shot)
            .when(many, |this| {
                this.child(self.arrow(-1, cx)).child(self.arrow(1, cx))
            });
        let words = h_flex()
            .w_full()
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
                .flex_shrink_0()
                .gap(px(8.0))
                .child(frame)
                .child(words)
                .into_any_element(),
        )
    }

    /// The scrolling part of a release with pictures or a summary.
    fn body(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let viewport = window.viewport_size();
        let room = f32::from(viewport.height) - AROUND;
        let width = f32::from(viewport.width) - MODAL_WINDOW_PADDING * 2.0;
        let summary: String = self
            .news
            .release
            .iter()
            .flat_map(|release| &release.summary)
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
            MarkdownBox::new("whats-new-changelog", self.news.changelog.clone(), &p)
                .scrolls_within((room - MODAL_FOOTER_BUTTON_HEIGHT - BLOCK_GAP).max(160.0))
        });
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(
                v_flex()
                    .id("whats-new-scroll")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .gap(px(BLOCK_GAP))
                    .children(gallery)
                    .when(!summary.is_empty(), |this| {
                        this.child(MarkdownBox::new("whats-new-summary", summary, &p))
                    })
                    .child(h_flex().w_full().flex_shrink_0().child(full))
                    .children(changelog),
            )
            .child(modal_edge_scrollbar(&self.scroll))
            .into_any_element()
    }

    fn footer(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        h_flex()
            .w_full()
            .flex_shrink_0()
            .justify_between()
            .child(modal_hint(&p, "Facing issues?").text_size(px(UI_TEXT_BODY)))
            .child(modal_natural_action_button(
                &p,
                "whats-new-report",
                match self.downgrades {
                    true => "Downgrade…",
                    false => "Report a bug",
                },
                ModalButtonTone::Neutral,
                |this: &mut Self, window, cx| {
                    let command = match this.downgrades {
                        true => WhatsNewCommand::Downgrade,
                        false => WhatsNewCommand::Report,
                    };
                    this.close_and_send(command, window, cx)
                },
                cx,
            ))
            .into_any_element()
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

impl Render for WhatsNewModalWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let title = ghostex_i18n::tr_args("What's new in {version}", &[("version", &self.version)]);
        let body = if self.news.release.is_some() {
            self.body(window, cx)
        } else {
            let words = match self.news.changelog.is_empty() {
                true => {
                    ghostex_i18n::tr("This update includes improvements and fixes for Ghostex.")
                        .to_string()
                }
                false => self.news.changelog.clone(),
            };
            MarkdownBox::new("whats-new-fixes", words, &p)
                .scrolls_within(FIXES_MAX_HEIGHT)
                .into_any_element()
        };
        let footer = self.footer(cx);
        modal_shell(
            &p,
            "ghostex-gpui-whats-new-modal",
            &self.focus_handle,
            &self.fit,
            Self::on_key_down,
            vec![modal_header(&p, title, None::<String>), body],
            footer,
            None,
            cx,
        )
    }
}

impl ModalCornerClose for WhatsNewModalWindow {
    fn close_from_corner(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_and_send(WhatsNewCommand::Close, window, cx);
    }
}
