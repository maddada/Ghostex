//! What stands where a part of Ghostex that comes on first use (packages/first-use) is waited for.
use super::scale::ui_focus_ring;
use gpui::prelude::*;
use gpui::{AnimationExt as _, AnyElement, App, Hsla, SharedString, Window, div, px};

/// How a part someone waits for is doing. `says` is shown on hover and read by screen readers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PartMark {
    pub(crate) says: String,
    pub(crate) failed: bool,
}

impl PartMark {
    /// What stands where a diagram goes from the moment its part is here until it is drawn.
    pub(crate) fn drawing() -> Self {
        Self {
            says: ghostex_i18n::tr("Drawing the diagram").to_string(),
            failed: false,
        }
    }
}

/// On the element of a mark, for the views that send Enter and Space somewhere else.
const KEY_CONTEXT: &str = "PartMark";

/// Whether the keyboard is on a mark. Enter and Space press it then: the chat doesn't put them into
/// its message box, nor the window into a terminal.
pub(crate) fn part_mark_has_keyboard(window: &Window) -> bool {
    window
        .context_stack()
        .iter()
        .any(|context| context.contains(KEY_CONTEXT))
}

/// CDXC:FirstUseParts 2026-12-28 DECISION:
/// User, of the lines that said "Downloading the diagram tool" and how far it was: "we should please say "loading" not "downloading" for all these unless if fails to load then we can say the message u show now", "we show loading spinner when u hover it tells u what going on we don't show actual full text on screen its bad", "for fail we can show red i icon to indicate issue that when u hover says the issue basically".
/// So everywhere a part is waited for draws this and no words: a spinner while it loads, a red i when it didn't come. A press on the red i tries again.
pub(crate) fn part_mark(
    id: impl Into<SharedString>,
    mark: &PartMark,
    size: f32,
    ink: Hsla,
    red: Hsla,
    again: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    let id: SharedString = id.into();
    let says = SharedString::from(match mark.says.strip_suffix("try again.") {
        _ if !mark.failed => mark.says.clone(),
        // Only an English sentence ends so; a translated one gets its own second sentence below.
        Some(sentence) => format!("{sentence}click to try again."),
        None => format!("{} {}", mark.says, ghostex_i18n::tr("Click to try again.")),
    });
    let tip = says.clone();
    let ring = if mark.failed { red } else { ink };
    let place = div()
        .id(id.clone())
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .size(px(size + 10.0))
        .rounded(px(6.0))
        .key_context(KEY_CONTEXT)
        // The spinner is a stop for the Tab key too: after Enter on the red i the keyboard stays here,
        // and a screen reader says how far the part is.
        .tab_index(0)
        .focus_visible(move |this| this.shadow(ui_focus_ring(ring.into())))
        .aria_label(says)
        .tooltip(move |window, cx| {
            crate::app::screenshot_mode::tooltip(tip.clone()).build(window, cx)
        });
    if mark.failed {
        return place
            .role(gpui::Role::Button)
            .cursor_pointer()
            .hover(move |this| this.bg(red.opacity(0.14)))
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                again(window, cx);
            })
            .child(
                gpui::svg()
                    .path("titlebar/info-circle.svg")
                    .flex_none()
                    .size(px(size))
                    .text_color(red),
            )
            .into_any_element();
    }
    place
        .role(gpui::Role::Status)
        .child(
            gpui::svg()
                .path("titlebar/loader2.svg")
                .flex_none()
                .size(px(size))
                .text_color(ink)
                .with_animation(
                    SharedString::from(format!("{id}-turning")),
                    gpui::Animation::new(std::time::Duration::from_millis(900))
                        .repeat()
                        .with_max_fps(crate::app::helpers::INDICATOR_MAX_FPS),
                    |svg, delta| {
                        svg.with_transformation(gpui::Transformation::rotate(gpui::radians(
                            delta * std::f32::consts::TAU,
                        )))
                    },
                ),
        )
        .into_any_element()
}
