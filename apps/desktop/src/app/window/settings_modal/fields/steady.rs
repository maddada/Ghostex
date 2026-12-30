//! What keeps a Settings page still while its answers come in: the room of what is still to come
//! ([`room_for`], [`unseen`]), quiet stand-ins of the same size ([`waiting_bar`],
//! [`waiting_card`]), and the last answers of this run of the app ([`keep_answer`],
//! [`last_answer`]), so a page that opens again starts with what it knew. What waits for this
//! visit's own answer is locked at once and dimmed only when that takes long ([`Wait`], [`Off`]).
//!
//! CDXC:Settings 2026-12-29 DECISION:
//! User, on the Agents page: "only thing for this one and other pages pls make sure if loading finishes stuff doesn't shift / i see big shift in the table here due to versions coming later". So nothing a Settings page has drawn moves when an answer arrives: its room is there from the first frame, the last known value stays until the new one replaces it in place, and what can't be measured ahead comes at the end of the page.
//!
//! CDXC:Settings 2026-12-30 DECISION:
//! User, on the first visit after the app's start: "the page is completely empty, and then it jumps. I don't like that. [...] We know half the things on the page. [...] For just the part that needs loading, just show me a skeleton on them. Make sure the skeleton that you show me matches the size of the final." So a page never begins with an empty card, a lone "Reading…" or a part that is missing: headings, labels, hints and everything the app knows by itself stand from the first frame, and only what an answer brings is a [`skeleton`], in the size of the real thing. A list whose length isn't known yet has as many [`skeleton_row`]s as it had the last time (`SettingsStore::skeleton_rows`, `remember_rows`).
use super::super::super::native_modal_kit::*;
use super::super::palette::SettingsPalette;
use super::super::store::SectionTracker;
use super::row::{
    CONTROL_HEIGHT, LIST_ITEM_DOT, LIST_ITEM_ICON, ROW_GAP, ROW_PADDING_X, tooltip_text,
};
use super::sized_button::{SizedButtonSize, SizedButtonVariant, settings_sized_button};
use gpui::{
    AnyElement, App, Bounds, Context, Div, Element, ElementId, Global, GlobalElementId,
    InspectorElementId, InteractiveElement as _, IntoElement, LayoutId, ParentElement as _, Pixels,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use gpui_component::{h_flex, v_flex};
use std::any::Any;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;
use web_time::Instant;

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
    let cell = |content: AnyElement| {
        let cell = div().col_start(1).row_start(1).min_w_0().flex();
        match side {
            // In a flex cell a text is never narrower than its one line, unless what holds it may be:
            // without that a text of two lines got the room of one.
            RoomSide::Start => (cell.items_start()).child(div().w_full().min_w_0().child(content)),
            RoomSide::End => cell.items_center().justify_end().child(content),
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
                .map(|(index, other)| cell(Unseen { index, of: other }.into_any_element())),
        )
        .children(shown.map(cell))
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

/// A quiet block in place of a control, a value or a picture that is still to come, exactly as large
/// as `of`, the real one with its likely content: laid out for real and never drawn, so the size is
/// right in every width and language. Nothing can be pressed.
pub(crate) fn skeleton(p: &SettingsPalette, of: impl IntoElement) -> Div {
    div()
        .relative()
        .min_w_0()
        .max_w_full()
        .child(unseen(of))
        .child(
            div()
                .absolute()
                .inset_0()
                .rounded(px(MODAL_RADIUS_CONTROL))
                .bg(hsla(p.foreground_alpha(0.07))),
        )
}

/// A quiet bar in place of a line or a few lines of words that are still to come, as high as `of`, the
/// likely ones, which are laid out for real and never drawn.
pub(crate) fn waiting_words(
    p: &SettingsPalette,
    of: impl IntoElement,
    width: f32,
    line_height: f32,
) -> Div {
    div().relative().w_full().min_w_0().child(unseen(of)).child(
        div()
            .absolute()
            .top_0()
            .left_0()
            .w_full()
            .child(waiting_bar(p, width, line_height)),
    )
}

/// The width of a name still to come, by its row's place, so a list doesn't look like a table.
const NAME_WIDTHS: [f32; 4] = [132.0, 96.0, 154.0, 112.0];

/// A quiet bar in place of the name of the row at `index`.
pub(crate) fn waiting_name(p: &SettingsPalette, index: usize, line_height: f32) -> Div {
    waiting_bar(p, NAME_WIDTHS[index % NAME_WIDTHS.len()], line_height)
}

/// A `settings_list_item` with an icon that is still to come: as high as `row`, the real one with
/// its likely content, with a quiet block for its icon, bars for its name and what stands under it,
/// and one for its control, each where the real one puts it.
pub(crate) fn skeleton_row(p: &SettingsPalette, index: usize, row: impl IntoElement) -> Div {
    let name = NAME_WIDTHS[index % NAME_WIDTHS.len()];
    let block = || div().flex_shrink_0().bg(hsla(p.foreground_alpha(0.07)));
    div().relative().w_full().child(unseen(row)).child(
        h_flex()
            .absolute()
            .inset_0()
            .items_center()
            .px(px(ROW_PADDING_X))
            .gap(px(ROW_GAP))
            .child(
                block()
                    .size(px(LIST_ITEM_ICON))
                    .rounded(px(MODAL_RADIUS_CONTROL)),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(4.0))
                    .child(waiting_bar(p, name, 18.9))
                    .child(waiting_bar(p, name + 72.0, 18.2)),
            )
            .child(
                block()
                    .w(px(64.0))
                    .h(px(24.0))
                    .rounded(px(MODAL_RADIUS_CONTROL)),
            ),
    )
}

/// [`skeleton_row`] for a `settings_list_item` without an icon: with room for its status `dot`, and
/// for its control when it has one.
pub(crate) fn skeleton_item(
    p: &SettingsPalette,
    index: usize,
    dot: bool,
    control: bool,
    row: impl IntoElement,
) -> Div {
    let name = NAME_WIDTHS[index % NAME_WIDTHS.len()];
    let block = || div().flex_shrink_0().bg(hsla(p.foreground_alpha(0.07)));
    let mut line = h_flex()
        .absolute()
        .inset_0()
        .items_center()
        .px(px(ROW_PADDING_X))
        .gap(px(ROW_GAP));
    if dot {
        line = line.child(block().size(px(LIST_ITEM_DOT)).rounded_full());
    }
    line = line.child(
        v_flex()
            .flex_1()
            .min_w_0()
            .gap(px(4.0))
            .child(waiting_bar(p, name, 18.9))
            .child(waiting_bar(p, name + 108.0, 18.2)),
    );
    if control {
        let button = block().w(px(96.0)).h(px(CONTROL_HEIGHT));
        line = line.child(button.rounded(px(MODAL_RADIUS_CONTROL)));
    }
    div().relative().w_full().child(unseen(row)).child(line)
}

/// Why the page being drawn couldn't be read, for its head ([`say_unread`]).
#[derive(Default)]
struct UnreadLine(Option<AnyElement>);

impl Global for UnreadLine {}

/// Why something couldn't be read, in one line with Try again beside it; all of it in the tooltip.
/// It is as high as a line of text, so it can take the place of one.
pub(crate) fn unread_line<V: 'static>(
    p: &SettingsPalette,
    id: &'static str,
    error: &str,
    reading_again: impl Into<Off>,
    try_again: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
    cx: &mut Context<V>,
) -> AnyElement {
    let error = SharedString::from(crate::app::screenshot_mode::masked_string(
        error.to_string(),
    ));
    let words = div()
        .id(id)
        .min_w_0()
        .truncate()
        .text_size(px(13.5))
        .line_height(px(19.0))
        .text_color(hsla(p.destructive))
        .tooltip(tooltip_text(error.clone()))
        .child(tr_text(error));
    let button = settings_sized_button(
        p,
        (id, 1usize),
        "Try again",
        Some("modals/settings/refresh.svg"),
        None,
        SizedButtonVariant::Outline,
        SizedButtonSize::Xs,
        reading_again,
        None,
        try_again,
        cx,
    );
    h_flex()
        .w_full()
        .min_w_0()
        .items_center()
        .gap(px(8.0))
        .child(words)
        // Higher than a line of text, but the line doesn't get higher by it.
        .child(div().flex_shrink_0().my(px(-4.0)).child(button))
        .into_any_element()
}

/// Puts an [`unread_line`] in the room of the grey line under the page's title for this frame, so a
/// read that fails late moves nothing. Everything the read would have brought stays a [`skeleton`].
/// Call it while the page is drawn. On a page opened from a row, and on Accounts, which draw their
/// own title, it stands under that title.
pub(crate) fn say_unread(line: AnyElement, cx: &mut App) {
    cx.default_global::<UnreadLine>().0 = Some(line);
}

/// What [`say_unread`] left for the page that is drawn now.
pub(crate) fn take_unread(cx: &mut App) -> Option<AnyElement> {
    cx.has_global::<UnreadLine>()
        .then(|| cx.global_mut::<UnreadLine>().0.take())
        .flatten()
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

/// A link or a search result opened the page at a section it may not draw yet, and the page forgets
/// a link to one it doesn't draw: `linked` holds it until everything is `known`.
pub(crate) fn hold_link(
    tracker: &RefCell<SectionTracker>,
    linked: &mut Option<String>,
    known: bool,
) {
    let mut tracker = tracker.borrow_mut();
    if !known {
        *linked = tracker.pending_scroll.take().or(linked.take());
    } else if let Some(linked) = linked.take() {
        tracker.pending_scroll.get_or_insert(linked);
    }
}

/// How long a control that waits looks as always.
pub(crate) const LATE_AFTER: Duration = Duration::from_millis(300);

/// Whether a control is off. The shared controls take it, or a plain yes or no.
///
/// CDXC:Settings 2026-12-30 WHY: this visit's own answer is usually there before anyone can click, and a control dimmed for that moment only blinked. So one that waits for it is locked at once and dimmed when the answer takes longer than [`LATE_AFTER`]. One that is off for another reason (busy, not available) is dimmed from its first frame, or it would blink the other way.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Off {
    #[default]
    No,
    /// Locked, and drawn as always.
    Waits,
    /// Locked and dimmed.
    Yes,
}

impl From<bool> for Off {
    fn from(off: bool) -> Self {
        if off { Self::Yes } else { Self::No }
    }
}

impl Off {
    /// Nothing can be done with the control.
    pub(crate) fn locked(self) -> bool {
        self != Self::No
    }

    /// It shows that.
    pub(crate) fn dimmed(self) -> bool {
        self == Self::Yes
    }

    pub(crate) fn waits(self) -> bool {
        self == Self::Waits
    }

    /// Off for both reasons: the one that dims it counts.
    pub(crate) fn or(self, other: impl Into<Self>) -> Self {
        self.max(other.into())
    }

    /// The press of a control that draws itself by [`Self::dimmed`] alone. While it waits, a press
    /// does nothing, also not on the row behind the control.
    pub(crate) fn press(self, press: BoundPress) -> BoundPress {
        if self.waits() {
            Rc::new(|_, app| app.stop_propagation())
        } else {
            press
        }
    }
}

/// Lies over a field that can't be used, so no click puts the text cursor in it.
pub(crate) fn locked_cover() -> Div {
    div().absolute().inset_0().occlude()
}

/// Since when a page waits for this visit's own answer: it was opened, or shows another computer
/// or project now.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Wait {
    since: Option<Instant>,
}

impl Wait {
    /// Begins now. The page is drawn once more when the wait is late, also when no answer comes.
    pub(crate) fn begin<V: 'static>(cx: &Context<V>) -> Self {
        let since = cx.background_executor().now();
        cx.spawn(async move |page, cx| {
            loop {
                let waited = cx.background_executor().now().duration_since(since);
                let left = LATE_AFTER.saturating_sub(waited);
                if left.is_zero() {
                    break;
                }
                cx.background_executor().timer(left).await;
            }
            let _ = page.update(cx, |_, cx| cx.notify());
        })
        .detach();
        Self { since: Some(since) }
    }

    /// What waits for the answer: free once it was `answered`, dimmed at once when it `failed`.
    pub(crate) fn off(self, answered: bool, failed: bool, cx: &App) -> Off {
        if answered {
            return Off::No;
        }
        let now = cx.background_executor().now();
        let late = (self.since).is_none_or(|since| now.duration_since(since) >= LATE_AFTER);
        if failed || late { Off::Yes } else { Off::Waits }
    }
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

#[cfg(all(test, feature = "modal-demo-snapshot"))]
mod tests {
    use super::*;
    use gpui::{AppContext as _, TestAppContext};
    use std::cell::Cell;

    struct Page {
        wait: Wait,
        answered: bool,
        failed: bool,
    }

    #[gpui::test]
    fn what_waits_is_locked_at_once_and_dimmed_when_late(cx: &mut TestAppContext) {
        let page = cx.new(|cx| Page {
            wait: Wait::begin(cx),
            answered: false,
            failed: false,
        });
        let draws = Rc::new(Cell::new(0));
        let drawn = draws.clone();
        let _again = cx.update(|cx| cx.observe(&page, move |_, _| drawn.set(drawn.get() + 1)));
        let off = |cx: &mut TestAppContext| {
            cx.run_until_parked();
            page.read_with(cx, |page, cx| page.wait.off(page.answered, page.failed, cx))
        };
        let pass = |ms, cx: &mut TestAppContext| {
            cx.executor().advance_clock(Duration::from_millis(ms));
        };
        assert_eq!(off(cx), Off::Waits);
        assert!(Off::Waits.locked() && !Off::Waits.dimmed());
        pass(290, cx);
        assert_eq!((off(cx), draws.get()), (Off::Waits, 0));

        // A failed read is dimmed at once, an answer frees it.
        page.update(cx, |page, _| page.failed = true);
        assert_eq!(off(cx), Off::Yes);
        page.update(cx, |page, _| (page.failed, page.answered) = (false, true));
        assert_eq!(off(cx), Off::No);

        // Late: the page is drawn again though nothing answered, once.
        page.update(cx, |page, _| page.answered = false);
        pass(20, cx);
        assert_eq!((off(cx), draws.get()), (Off::Yes, 1));
        pass(3_600_000, cx);
        assert_eq!((off(cx), draws.get()), (Off::Yes, 1));
        page.update(cx, |page, _| page.answered = true);
        assert_eq!(off(cx), Off::No);

        // What never began to wait doesn't pretend to.
        assert_eq!(
            cx.update(|cx| Wait::default().off(false, false, cx)),
            Off::Yes
        );
    }

    #[test]
    fn another_reason_dims_from_the_start() {
        assert_eq!(Off::from(true), Off::Yes);
        assert_eq!(Off::from(false), Off::No);
        assert_eq!(Off::Waits.or(true), Off::Yes);
        assert_eq!(Off::Waits.or(false), Off::Waits);
        assert_eq!(Off::No.or(Off::Waits), Off::Waits);
    }
}
