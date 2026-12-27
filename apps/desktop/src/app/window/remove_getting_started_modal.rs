//! "Remove Getting started?": the last thing a new user reads about working with Ghostex. Each tip
//! has a ghost of its own, from the badges the Getting started card hands out.
//! SEE-ALSO: apps/desktop/src/app/native_sidebar/getting_started/remove.rs (opens it).
use super::native_modal_kit::{words::tr_text, *};
use gpui::{
    App, Context, FocusHandle, FontWeight, Image, ImageFormat, IntoElement, KeyDownEvent,
    ParentElement as _, Render, Styled as _, Window, div, img, px,
};
use std::rc::Rc;
use std::sync::Arc;

pub(crate) const REMOVE_GETTING_STARTED_MODAL_WIDTH: f32 = 520.0;
/// First-frame height only; the window is resized to the measured layout on the first prepaint.
pub(crate) const REMOVE_GETTING_STARTED_MODAL_INITIAL_HEIGHT: f32 = 632.0;

/// Hears whether to remove the card, after the window is gone.
pub(crate) type RemoveGettingStartedHost = Rc<dyn Fn(bool, &mut App)>;

macro_rules! ghost {
    ($name:literal) => {
        include_bytes!(concat!("../../../assets/achievements/", $name, ".svg"))
    };
}

const CAPTAIN: &[u8] = ghost!("captain-on-deck");

/// What a new user should remember.
///
/// CDXC:Achievements 2026-12-28 DECISION:
/// User (Q3227): "One coordinator for everything" is wrong, it reads as one coordinator for all projects: "You can run one to a few coordinators per project to do all of the work, so you don't need to have a lot of threads ... It should be per project or per area of a project". And the worker threads are left to the coordinator to manage, not "Leave its chats to it". On the model tip (Q3260): "Sol, Opus, or Neon <- better".
const TIPS: [(&[u8], &str, &str); 5] = [
    (
        ghost!("chain-of-command"),
        "One or a few coordinators per project",
        "They do all the work there, so you don’t need a lot of threads.",
    ),
    (
        ghost!("next-in-line"),
        "Coordinators manage the worker threads",
        "They start them and check their work, so you don’t have to.",
    ),
    (
        ghost!("for-your-eyes"),
        "Check your Inbox",
        "Everything that needs you waits there.",
    ),
    (
        ghost!("show-me"),
        "Ask for a Live page",
        "It shows you a plan, a design or a result.",
    ),
    (
        ghost!("ship-it"),
        "Use a strong model for coordinators",
        "Sol, Opus, or Neon, for example.",
    ),
];

fn picture(bytes: &'static [u8], size: f32) -> gpui::Img {
    img(Arc::new(Image::from_bytes(
        ImageFormat::Svg,
        bytes.to_vec(),
    )))
    .size(px(size))
    .flex_none()
}

pub(crate) struct GpuiRemoveGettingStartedModalWindow {
    host: RemoveGettingStartedHost,
    palette: ModalPalette,
    fit: ModalFit,
    focus_handle: FocusHandle,
}

impl GpuiRemoveGettingStartedModalWindow {
    pub(crate) fn new(
        palette: ModalPalette,
        host: RemoveGettingStartedHost,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);
        Self {
            host,
            palette,
            fit: ModalFit::new(),
            focus_handle,
        }
    }

    fn answer(&mut self, remove: bool, window: &mut Window, cx: &mut Context<Self>) {
        window.remove_window();
        (self.host)(remove, cx);
    }

    /// Enter presses the main button, so it keeps the card, as Escape does.
    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(event.keystroke.key.as_str(), "enter" | "escape") {
            self.answer(false, window, cx);
            cx.stop_propagation();
        }
    }
}

impl Render for GpuiRemoveGettingStartedModalWindow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let header = div()
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .text_center()
            .child(picture(CAPTAIN, 92.))
            .child(
                div()
                    .mt(px(14.))
                    .text_size(px(22.))
                    .line_height(px(28.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr_text("Remove Getting started?")),
            )
            .child(
                div()
                    .mt(px(4.))
                    .text_color(hsla(p.muted))
                    .child(tr_text("Five tips before it goes.")),
            )
            .into_any_element();
        let rows = TIPS.iter().map(|(ghost, title, about)| {
            div()
                .w_full()
                .flex()
                .items_center()
                .gap(px(14.))
                .px(px(12.))
                .py(px(10.))
                .rounded(px(12.))
                .bg(hsla(p.panel))
                .child(picture(ghost, 46.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(tr_text(*title)),
                        )
                        .child(
                            div()
                                .text_size(px(13.))
                                .line_height(px(18.))
                                .text_color(hsla(p.muted))
                                .child(tr_text(*about)),
                        ),
                )
        });
        let list = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(6.))
            .children(rows)
            .into_any_element();
        let footer = modal_footer(vec![
            modal_action_button(
                &p,
                "remove-getting-started-remove",
                "Remove",
                None,
                ModalButtonTone::Danger,
                false,
                |this: &mut Self, window, cx| this.answer(true, window, cx),
                cx,
            ),
            modal_action_button(
                &p,
                "remove-getting-started-keep",
                "Keep it",
                None,
                ModalButtonTone::Primary,
                false,
                |this: &mut Self, window, cx| this.answer(false, window, cx),
                cx,
            ),
        ]);
        modal_shell(
            &p,
            "ghostex-gpui-remove-getting-started",
            &self.focus_handle,
            &self.fit,
            Self::on_key_down,
            vec![header, list],
            footer,
            None,
            cx,
        )
    }
}

impl ModalCornerClose for GpuiRemoveGettingStartedModalWindow {
    fn close_from_corner(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.answer(false, window, cx);
    }
}
