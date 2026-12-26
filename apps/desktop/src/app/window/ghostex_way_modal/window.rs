//! "How Ghostex works": the explainer that opens once onboarding closes (app/onboarding_wrap_up.rs),
//! drawn in GPUI. The examples in hero.rs and sections.rs never submit real prompts.
//!
//! CDXC:Onboarding 2026-12-12 DECISION:
//! Q24: the user picked Moonwater, with a short chat bubble for each screenshot and a guided
//! explanation of regular threads and the recommended one coordinator per project. Each part
//! fades in as it comes into view, including the steps, pictures and last button.
//! CDXC:Onboarding 2026-12-12 DECISION:
//! User, on the HTML Live page that opened after setup: "please make the pop up you show to explain how ghostex works not have all the buttons at the top there just should have an x button when i hover near the top of it please", and "please build this page using gpui not using html and make it really nice looking and explains ghostex well". So it is a native app modal, not a Live page: no ⋯, pin or minimize; the app modal frame's round X shows only while the pointer is in its top 80px or on the X (window/modal_window_frame.rs), and Escape closes it. Supersedes the 2026-12-09 Live page (server/src/ghostex_way_page.rs), which gxserver still serves to older apps.
//! SEE-ALSO: apps/desktop/src/app/onboarding_wrap_up.rs (opens it), apps/desktop/src/bin/native_modal_demo/ghostex_way.rs (preview).
use super::super::native_modal_kit::words::tr_text;
use super::super::native_modal_kit::*;
use super::super::settings_modal::tabs::theme::prompt_gallery::artwork_thumbnail_bytes;
use super::hero::{Colors, EXAMPLES};
use gpui::{
    Animation, AnimationExt as _, AnyElement, App, Context, FocusHandle, Image, ImageFormat,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement, Render, ScrollHandle,
    SharedString, StatefulInteractiveElement as _, Styled, Task, Window, div, px,
};
use gpui_component::ElementExt as _;
use std::rc::Rc;
use std::time::Duration;
use std::{cell::RefCell, collections::HashSet, sync::Arc};

pub(crate) const GHOSTEX_WAY_MODAL_WIDTH: f32 = 1000.0;
pub(crate) const GHOSTEX_WAY_MODAL_HEIGHT: f32 = 760.0;

/// The entrance: each piece fades in and rises this far, one after another.
///
/// CDXC:Onboarding 2026-12-12 DECISION:
/// User, on How Ghostex works: "i also want it to animate nicely please". It opens with a short staggered entrance: the hero's label, title, line, chat box and suggestions, then the rest, each fading in as it rises 12px (480ms, ease-out, 60ms apart, about 0.8s in all), and the corner X fades in and out (`ModalCornerCloseFade`). Every control works from the first frame. Reduce Motion, and Panel animations set to None, open it still: no entrance and no typing.
const ENTRANCE_RISE: f32 = 12.0;
const ENTRANCE_PIECE: Duration = Duration::from_millis(480);
const ENTRANCE_STAGGER: Duration = Duration::from_millis(60);

/// What the explainer asks the host to do.
pub(crate) enum GhostexWayCommand {
    /// Start using Ghostex, Escape or the corner X.
    Close,
}

pub(crate) type GhostexWayHost = Rc<dyn Fn(GhostexWayCommand, &mut App)>;

type Piece = (&'static str, usize);

pub(crate) struct GpuiGhostexWayModalWindow {
    host: GhostexWayHost,
    pub(super) colors: Colors,
    // Leave the thumbnail underneath until GPUI has decoded the full image.
    pub(super) artwork: Vec<Arc<Image>>,
    // Walkthrough pictures loaded from gxserver so desktop and server do not embed them twice.
    pub(super) pictures: std::collections::HashMap<&'static str, Arc<Image>>,
    focus_handle: FocusHandle,
    scroll: ScrollHandle,
    pub(super) example: usize,
    pub(super) prompt: SharedString,
    pub(super) shown: usize,
    typing: Option<Task<()>>,
    pub(super) motion: bool,
    revealed: Rc<RefCell<HashSet<Piece>>>,
}

impl GpuiGhostexWayModalWindow {
    pub(crate) fn new<
        F: Future<Output = Option<Vec<u8>>> + 'static,
        P: Future<Output = Option<Vec<u8>>> + 'static,
    >(
        palette: ModalPalette,
        host: GhostexWayHost,
        motion: bool,
        load: impl FnOnce(&'static str) -> F,
        load_picture: impl Fn(&'static str) -> P,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);
        // Show the gallery thumbnail immediately, including offline. Only gxserver downloads
        // full theme artwork. Opening the guide never changes the user's selected theme.
        let id = if palette.light {
            "morning-tide"
        } else {
            "moonwater"
        };
        let artwork = artwork_thumbnail_bytes(id)
            .into_iter()
            .map(|bytes| Arc::new(Image::from_bytes(ImageFormat::Webp, bytes.to_vec())))
            .collect();
        let full = load(id);
        cx.spawn(async move |this, cx| {
            if let Some(bytes) = full.await {
                let image = Arc::new(Image::from_bytes(ImageFormat::Webp, bytes));
                let _ = this.update(cx, |this, cx| {
                    this.artwork.push(image);
                    cx.notify();
                });
            }
        })
        .detach();
        for name in ["delegate", "page-bank", "inbox", "phones"] {
            let fetched = load_picture(name);
            cx.spawn(async move |this, cx| {
                if let Some(bytes) = fetched.await {
                    let image = Arc::new(Image::from_bytes(ImageFormat::Webp, bytes));
                    let _ = this.update(cx, |this, cx| {
                        this.pictures.insert(name, image);
                        cx.notify();
                    });
                }
            })
            .detach();
        }
        let mut view = Self {
            host,
            colors: Colors::new(palette.light),
            artwork,
            pictures: std::collections::HashMap::new(),
            focus_handle,
            scroll: ScrollHandle::new(),
            example: 0,
            prompt: SharedString::default(),
            shown: 0,
            typing: None,
            motion,
            revealed: Default::default(),
        };
        view.play(0, Duration::from_millis(320), cx);
        view
    }

    // A GPUI animation starts at layout even for children far below the scroll viewport.
    // Mount it only after the first visible prepaint. Keep the real child laid out throughout
    // so fast scrolling, keyboard input and the scrollbar don't depend on a timer.
    pub(super) fn enter<E>(&self, id: Piece, order: u32, piece: E) -> AnyElement
    where
        E: IntoElement + Styled + ParentElement + 'static,
    {
        if !self.motion {
            return piece.into_any_element();
        }
        if !self.revealed.borrow().contains(&id) {
            let revealed = self.revealed.clone();
            return piece
                .relative()
                .opacity(0.)
                .on_prepaint(move |bounds, window, _| {
                    if bounds.top() < window.viewport_size().height && bounds.bottom() > px(0.) {
                        revealed.borrow_mut().insert(id);
                        window.request_animation_frame();
                    }
                })
                .into_any_element();
        }
        let delay = ENTRANCE_STAGGER * order;
        let total = delay + ENTRANCE_PIECE;
        let start = delay.as_secs_f32() / total.as_secs_f32();
        let ease = gpui::ease_out_quint();
        piece
            .relative()
            .with_animation(id, Animation::new(total), move |piece, delta| {
                let t = ((delta - start) / (1.0 - start)).clamp(0.0, 1.0);
                let shown = ease(t);
                piece.top(px(ENTRANCE_RISE * (1.0 - shown))).opacity(shown)
            })
            .into_any_element()
    }

    // Dropping the previous task cancels it, even when a chip is pressed during the entrance.
    pub(super) fn play(&mut self, index: usize, delay: Duration, cx: &mut Context<Self>) {
        self.example = index;
        self.prompt = tr_text(EXAMPLES[index].prompt);
        let prompt = self.prompt.clone();
        self.shown = if self.motion { 0 } else { prompt.len() };
        self.typing = self.motion.then(|| {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(delay).await;
                for (offset, ch) in prompt.char_indices() {
                    if this
                        .update(cx, |this, cx| {
                            this.shown = offset + ch.len_utf8();
                            cx.notify();
                        })
                        .is_err()
                    {
                        break;
                    }
                    cx.background_executor()
                        .timer(Duration::from_millis(26))
                        .await;
                }
            })
        });
        cx.notify();
    }

    pub(super) fn complete(&mut self, cx: &mut Context<Self>) {
        self.typing = None;
        self.shown = self.prompt.len();
        cx.notify();
    }

    /// The preview's `scroll-<points>` state: starts scrolled down that far.
    #[allow(dead_code)]
    pub(crate) fn preview_scroll_to(&mut self, y: f32, cx: &mut Context<Self>) {
        self.scroll.set_offset(gpui::point(px(0.0), px(-y)));
        cx.notify();
    }

    pub(super) fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.remove_window();
        (self.host)(GhostexWayCommand::Close, cx);
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // Never bind bare Enter: this window takes focus on open and could catch a chat submit.
        if event.keystroke.key.as_str() == "escape" {
            self.close(window, cx);
            cx.stop_propagation();
        }
    }
}

impl Render for GpuiGhostexWayModalWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let width = f32::from(window.viewport_size().width);
        let column = div()
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .child(self.render_hero(width, cx))
            .child(self.render_walkthrough(width))
            .child(self.render_finish(cx));
        div()
            .id("ghostex-gpui-ghostex-way")
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(hsla(self.colors.base))
            .font_family(MODAL_UI_FONT)
            .text_size(px(14.0))
            .line_height(px(20.0))
            .text_color(hsla(self.colors.text))
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .child(
                div()
                    .id("ghostex-way-scroll")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .child(column),
            )
            .child(modal_edge_scrollbar(&self.scroll))
    }
}

impl ModalCornerClose for GpuiGhostexWayModalWindow {
    fn close_from_corner(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close(window, cx);
    }
}
