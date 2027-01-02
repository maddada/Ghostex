//! The What's New window: a release's notice (release_notice.rs), arrows to the versions before it,
//! and the way out for whom the release doesn't work as the last line.
//!
//! It draws inside the main window, always in its middle (CDXC:AppModal 2027-01-01 in
//! in_window_modal.rs).
//!
//! CDXC:Updates 2026-12-30 DECISION:
//! User, of its place and size: "It should be a little bit less wide so we see more text. The height of it needs to match the default height of a live page ... The same center placement in the middle of the main window". So it is as high as a page (`VisualPage` in app/model/app_modal_kind.rs) and as wide as the update window.
//!
//! CDXC:Updates 2026-12-30 DECISION:
//! User: "they should be able to click on dismiss on the what's new easily after the update", and "add arrows on the top right of this modal to go to next/previous so ppl can see all updates that happend". The left arrow goes to the version before, back to the first one there was.
//!
//! SEE-ALSO: whats_new/mod.rs (what it shows), app/whats_new_lifecycle.rs (what opens it), app/whats_new_picture.rs (a picture made big), src/bin/native_modal_demo/whats_new.rs (preview).

use super::native_modal_kit::*;
use super::release_notice::*;
use crate::whats_new::Page;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _,
    IntoElement, KeyDownEvent, ParentElement as _, Pixels, Render, Size,
    StatefulInteractiveElement as _, Styled as _, Window, div, px, size,
};
use gpui_component::{h_flex, v_flex};
use std::cell::Cell;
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
const VERSION_ARROW: f32 = 28.0;
/// Keeps the arrows clear of the X that shows in the window's corner.
const CORNER: f32 = 14.0;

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

pub(crate) type WhatsNewHost = Rc<dyn Fn(WhatsNewCommand, &mut App)>;
/// Fetches the pages of every version there was; called off the main thread.
pub(crate) type PagesLoader = Arc<dyn Fn() -> Result<Vec<Page>, String> + Send + Sync>;

pub(crate) struct WhatsNewModalWindow {
    host: WhatsNewHost,
    palette: ModalPalette,
    /// The update first, then the versions before it, newest first.
    pages: Vec<Page>,
    at: usize,
    /// The page's pictures and words; `None` for a version with only fixes.
    notice: Option<Entity<ReleaseNotice>>,
    load: PictureLoader,
    /// Gets the versions this build doesn't carry, once somebody nears the end.
    load_all: Option<PagesLoader>,
    /// This computer can go back to an older version from here.
    downgrades: bool,
    /// The most it may take of the window it is in.
    panel: Rc<Cell<Size<Pixels>>>,
    /// It keeps its full height also for a version with only fixes.
    steady: bool,
    focus_handle: FocusHandle,
}

impl WhatsNewModalWindow {
    pub(crate) fn new(
        pages: Vec<Page>,
        palette: ModalPalette,
        load: PictureLoader,
        load_all: PagesLoader,
        host: WhatsNewHost,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);
        let mut this = Self {
            host,
            palette,
            pages,
            at: 0,
            notice: None,
            load,
            load_all: Some(load_all),
            downgrades: false,
            panel: Rc::new(Cell::new(window.viewport_size())),
            steady: false,
            focus_handle,
        };
        this.show(0, cx);
        this
    }

    /// With Downgrade as the last line's button.
    pub(crate) fn with_downgrade(mut self, downgrades: bool) -> Self {
        self.downgrades = downgrades;
        self
    }

    pub(crate) fn notice(&self) -> Option<&Entity<ReleaseNotice>> {
        self.notice.as_ref()
    }

    fn show(&mut self, at: usize, cx: &mut Context<Self>) {
        self.at = at;
        let Some(page) = self.pages.get(at) else {
            return;
        };
        let changelog = page.news.changelog.clone();
        self.notice = page.news.release.clone().map(|release| {
            let host = self.host.clone();
            let show_big: ShowBig = Rc::new(move |pictures, index, cx| {
                host(WhatsNewCommand::ShowBig { pictures, index }, cx)
            });
            let (palette, load) = (self.palette, self.load.clone());
            let (around, panel) = (Rc::new(Cell::new(AROUND)), self.panel.clone());
            cx.new(|cx| {
                ReleaseNotice::new(release, changelog, palette, &load, around, show_big, cx)
                    .in_panel(panel)
            })
        });
        cx.notify();
    }

    /// To the version before (`older`) or the one after.
    pub(crate) fn go(&mut self, older: bool, cx: &mut Context<Self>) {
        let to = match older {
            true => self.at + 1,
            false => self.at.wrapping_sub(1),
        };
        if to >= self.pages.len() {
            return;
        }
        // From here on it keeps one height, so the arrows stay under the pointer.
        self.steady = true;
        self.show(to, cx);
        if self.at + 3 >= self.pages.len() {
            self.get_all(cx);
        }
    }

    fn get_all(&mut self, cx: &mut Context<Self>) {
        let Some(load) = self.load_all.take() else {
            return;
        };
        let loading = {
            let load = load.clone();
            cx.background_spawn(async move { load() })
        };
        cx.spawn(async move |this, cx| {
            let pages = loading.await;
            let _ = this.update(cx, |this, cx| match pages {
                Ok(pages) => {
                    let last = this.pages.last().map(|page| page.version.clone());
                    let more = pages
                        .into_iter()
                        .skip_while(|page| Some(&page.version) != last.as_ref())
                        .skip(1);
                    this.pages.extend(more);
                    cx.notify();
                }
                Err(error) => {
                    eprintln!("What's New, older versions: {error}");
                    // The next step tries again.
                    this.load_all = Some(load);
                }
            });
        })
        .detach();
    }

    /// Whether it is no higher than its words: a version with only fixes, until an arrow is used.
    fn as_high_as_its_words(&self) -> bool {
        self.notice.is_none() && !self.steady
    }

    fn send(&mut self, command: WhatsNewCommand, cx: &mut Context<Self>) {
        (self.host)(command, cx);
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.modifiers.modified() {
            return;
        }
        let picture = |this: &Self, by: isize, cx: &mut Context<Self>| {
            if let Some(notice) = &this.notice {
                notice.update(cx, |notice, cx| notice.step(by, cx));
            }
        };
        match event.keystroke.key.as_str() {
            "escape" => self.send(WhatsNewCommand::Close, cx),
            "left" => picture(self, -1, cx),
            "right" => picture(self, 1, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    /// "What's new in 15.1.0" with the arrows to the other versions.
    fn header(&self, title: String, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let arrow = |older: bool, cx: &mut Context<Self>| {
            let (id, label, icon, on) = match older {
                true => (
                    "whats-new-older",
                    "Previous version",
                    "titlebar/chevron-left.svg",
                    self.at + 1 < self.pages.len(),
                ),
                false => (
                    "whats-new-newer",
                    "Next version",
                    "titlebar/chevron-right.svg",
                    self.at > 0,
                ),
            };
            let hovered = hsla(p.accent);
            div()
                .id(id)
                .role(gpui::Role::Button)
                .aria_label(ghostex_i18n::tr(label).to_string())
                .size(px(VERSION_ARROW))
                .flex()
                .flex_shrink_0()
                .items_center()
                .justify_center()
                .rounded(px(MODAL_RADIUS_CONTROL))
                .map(|this| match on {
                    true => this
                        .cursor_pointer()
                        .hover(move |this| this.bg(hovered))
                        .on_press(cx, move |this, _, cx| this.go(older, cx)),
                    false => this.opacity(0.3),
                })
                .child(modal_icon(icon, 16.0, p.foreground))
        };
        h_flex()
            .w_full()
            .h(px(TITLE_HEIGHT))
            .items_center()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(modal_header(&p, title, None::<String>)),
            )
            .when(self.pages.len() > 1, |this| {
                this.child(
                    h_flex()
                        .flex_shrink_0()
                        .mr(px(CORNER))
                        .child(arrow(true, cx))
                        .child(arrow(false, cx)),
                )
            })
            .into_any_element()
    }

    fn fixes(&self) -> AnyElement {
        let page = self.pages.get(self.at);
        let words = page.map(|page| page.news.changelog.as_str()).unwrap_or("");
        let words = match words.is_empty() {
            true => ghostex_i18n::tr("This update includes improvements and fixes for Ghostex.")
                .to_string(),
            false => words.to_string(),
        };
        let version = page.map(|page| page.version.as_str()).unwrap_or("");
        let text = |room| {
            MarkdownBox::new(format!("whats-new-fixes-{version}"), words, &self.palette)
                .scrolls_within(room)
        };
        let room = (f32::from(self.panel.get().height) - AROUND).max(160.0);
        match self.as_high_as_its_words() {
            true => text(room.min(FIXES_MAX_HEIGHT)).into_any_element(),
            false => div()
                .flex_1()
                .min_h_0()
                .w_full()
                .child(text(room))
                .into_any_element(),
        }
    }

    fn footer(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        h_flex()
            .w_full()
            .flex_shrink_0()
            .items_center()
            .gap(px(12.0))
            .child(modal_hint(&p, "Facing issues?").text_size(px(UI_TEXT_BODY)))
            .child(modal_natural_action_button(
                &p,
                "whats-new-report",
                match self.downgrades {
                    true => "Downgrade…",
                    false => "Report a bug",
                },
                ModalButtonTone::Neutral,
                |this: &mut Self, _, cx| {
                    let command = match this.downgrades {
                        true => WhatsNewCommand::Downgrade,
                        false => WhatsNewCommand::Report,
                    };
                    this.send(command, cx)
                },
                cx,
            ))
            .child(div().flex_1())
            .child(modal_natural_action_button(
                &p,
                "whats-new-dismiss",
                "Dismiss",
                ModalButtonTone::Primary,
                |this: &mut Self, _, cx| this.send(WhatsNewCommand::Close, cx),
                cx,
            ))
            .into_any_element()
    }
}

impl Render for WhatsNewModalWindow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let version = self.pages.get(self.at).map(|page| page.version.as_str());
        let title = ghostex_i18n::tr_args(
            "What's new in {version}",
            &[("version", version.unwrap_or_default())],
        );
        let header = self.header(title, cx);
        let body = match &self.notice {
            Some(notice) => div()
                .flex_1()
                .min_h_0()
                .w_full()
                .child(notice.clone())
                .into_any_element(),
            None => self.fixes(),
        };
        let footer = self.footer(cx);
        v_flex()
            .id("ghostex-gpui-whats-new-modal")
            .w_full()
            .when(!self.as_high_as_its_words(), |this| this.h_full())
            .overflow_hidden()
            .rounded(px(MODAL_RADIUS_SECTION))
            .bg(hsla(p.surface))
            .p(px(MODAL_WINDOW_PADDING))
            .gap(px(MODAL_SECTION_GAP))
            .font_family(MODAL_UI_FONT)
            .text_size(px(14.0))
            .line_height(px(20.0))
            .text_color(hsla(p.foreground))
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .child(header)
            .child(body)
            .child(footer)
    }
}

impl InWindowModal for WhatsNewModalWindow {
    fn take_room(&mut self, room: Size<Pixels>) -> (Pixels, Option<Pixels>) {
        let most = size(
            room.width.min(px(WHATS_NEW_MODAL_WIDTH)),
            room.height.min(px(WHATS_NEW_MODAL_HEIGHT)),
        );
        self.panel.set(most);
        let height = (!self.as_high_as_its_words()).then_some(most.height);
        (most.width, height)
    }
}

impl ModalCornerClose for WhatsNewModalWindow {
    fn close_from_corner(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.send(WhatsNewCommand::Close, cx);
    }
}
