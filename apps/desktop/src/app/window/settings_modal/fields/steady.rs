//! What keeps a Settings page still while its answers come in: the room of what is still to come
//! ([`room_for`], [`unseen`]), quiet stand-ins of the same size ([`waiting_bar`],
//! [`waiting_card`]), and the last answers of this run of the app ([`keep_answer`],
//! [`last_answer`]), so a page that opens again starts with what it knew.
//!
//! CDXC:Settings 2026-12-29 DECISION:
//! User, on the Agents page: "only thing for this one and other pages pls make sure if loading finishes stuff doesn't shift / i see big shift in the table here due to versions coming later". So nothing a Settings page has drawn moves when an answer arrives: its room is there from the first frame, the last known value stays until the new one replaces it in place, and what can't be measured ahead comes at the end of the page.
use super::super::super::native_modal_kit::*;
use super::super::palette::SettingsPalette;
use gpui::{
    AnyElement, App, Bounds, Div, Element, ElementId, GlobalElementId, InspectorElementId,
    IntoElement, LayoutId, ParentElement as _, Pixels, Styled as _, Window, div, px,
};
use gpui_component::h_flex;
use std::any::Any;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// Where a [`room_for`] puts what it shows when its room is larger.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum RoomSide {
    /// Top left: a line of text.
    Start,
    /// At the right end and centred in the height: a value or a button.
    End,
}

/// Shows `shown` in the room of the largest of it and `others`, the other things that can stand
/// here: the texts or buttons an answer may bring. The room is right in every width and language,
/// because the others are laid out for real and only never drawn. With `shown` empty the place
/// stays empty.
pub(crate) fn room_for(side: RoomSide, shown: Option<AnyElement>, others: Vec<AnyElement>) -> Div {
    let cell = || {
        let cell = div().col_start(1).row_start(1).min_w_0().flex();
        match side {
            RoomSide::Start => cell.items_start(),
            RoomSide::End => cell.items_center().justify_end(),
        }
    };
    div()
        .grid()
        .grid_cols(1)
        .min_w_0()
        .max_w_full()
        .children(
            others
                .into_iter()
                .enumerate()
                .map(|(index, other)| cell().child(Unseen { index, of: other })),
        )
        .children(shown.map(|shown| cell().child(shown)))
}

/// Takes the room of `element` and draws nothing: no click, no Tab stop, nothing for a screen
/// reader.
pub(crate) fn unseen(element: impl IntoElement) -> AnyElement {
    Unseen {
        index: 0,
        of: element.into_any_element(),
    }
    .into_any_element()
}

/// A quiet bar in place of words that are still to come, as high as their line.
pub(crate) fn waiting_bar(p: &SettingsPalette, width: f32, line_height: f32) -> Div {
    h_flex()
        .h(px(line_height))
        .w(px(width))
        .max_w_full()
        .items_center()
        .child(
            div()
                .w_full()
                .h(px((line_height * 0.5).round()))
                .rounded(px(3.0))
                .bg(hsla(p.foreground_alpha(0.07))),
        )
}

/// An empty card with exactly the size of `card`, the real one with likely or last known content.
/// A section's heading stays outside, so it can be read meanwhile.
pub(crate) fn waiting_card(p: &SettingsPalette, card: impl IntoElement) -> Div {
    div().relative().w_full().child(unseen(card)).child(
        div()
            .absolute()
            .inset_0()
            .rounded(px(MODAL_RADIUS_SECTION))
            .border_1()
            .border_color(hsla(p.hairline))
            .bg(hsla(p.raised)),
    )
}

type AnswerKey = (&'static str, Option<String>, String);

thread_local! {
    static LAST_ANSWERS: RefCell<HashMap<AnswerKey, Rc<dyn Any>>> = RefCell::default();
}

/// A test begins like a fresh start of the app, also when it shares its thread with others.
#[cfg(all(test, feature = "modal-demo-snapshot"))]
pub(crate) fn forget_answers() {
    LAST_ANSWERS.with(|answers| answers.borrow_mut().clear());
}

/// Remembers an answer of a page while the app runs, also after Settings closed. `computer` is the
/// picked one's id, `None` for this computer; `key` says which of the page's answers it is (with a
/// project's or account's id in it where each has its own).
///
/// It is only for drawing: a click still acts on a fresh answer. Never a password, key or token.
pub(crate) fn keep_answer<T: Clone + 'static>(
    page: &'static str,
    computer: Option<&str>,
    key: &str,
    answer: T,
) {
    let key = (page, computer.map(str::to_string), key.to_string());
    LAST_ANSWERS.with(|answers| answers.borrow_mut().insert(key, Rc::new(answer)));
}

/// What [`keep_answer`] remembered last, if it was a `T`.
pub(crate) fn last_answer<T: Clone + 'static>(
    page: &'static str,
    computer: Option<&str>,
    key: &str,
) -> Option<T> {
    let key = (page, computer.map(str::to_string), key.to_string());
    LAST_ANSWERS.with(|answers| answers.borrow().get(&key)?.downcast_ref::<T>().cloned())
}

/// See [`unseen`].
struct Unseen {
    /// Its place among the others of one [`room_for`].
    index: usize,
    of: AnyElement,
}

impl IntoElement for Unseen {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for Unseen {
    type RequestLayoutState = ();
    type PrepaintState = ();

    /// Ids of its own for what is inside: the drawn twin has the same ones.
    fn id(&self) -> Option<ElementId> {
        Some(("unseen", self.index).into())
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.of.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut Window,
        _: &mut App,
    ) {
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        _: &mut Window,
        _: &mut App,
    ) {
    }
}
