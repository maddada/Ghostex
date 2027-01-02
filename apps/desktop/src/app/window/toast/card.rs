//! A toast's card: its surface, dot, two lines and the word at its end. The toast stack draws it,
//! and so do the places that keep a notice of their own standing (both Catch ups and the Inbox).

use super::*;

/// How tall a card with a title and a detail line is.
pub(crate) const TOAST_CARD_HEIGHT: f32 = 2.0
    + GPUI_APP_TOAST_VERTICAL_PADDING * 2.0
    + GPUI_APP_TOAST_TITLE_LINE_HEIGHT
    + GPUI_APP_TOAST_CONTENT_GAP
    + GPUI_APP_TOAST_DESCRIPTION_LINE_HEIGHT;

/// The empty card. `frosted` over an art theme's artwork. `compact` uses tighter sidebar padding
/// and corner radius (CDXC:AppModal 2026-12-30 DECISION).
pub(super) fn toast_surface(colors: &GpuiAppToastColors, light: bool, frosted: bool) -> gpui::Div {
    toast_surface_sized(colors, light, frosted, false)
}

pub(super) fn toast_surface_compact(
    colors: &GpuiAppToastColors,
    light: bool,
    frosted: bool,
) -> gpui::Div {
    toast_surface_sized(colors, light, frosted, true)
}

fn toast_radius(compact: bool) -> f32 {
    if compact { 9.0 } else { 10.0 }
}

fn toast_surface_sized(
    colors: &GpuiAppToastColors,
    light: bool,
    frosted: bool,
    compact: bool,
) -> gpui::Div {
    let radius = toast_radius(compact);
    let pad_x = if compact {
        10.0
    } else {
        GPUI_APP_TOAST_HORIZONTAL_PADDING
    };
    let pad_y = if compact {
        7.0
    } else {
        GPUI_APP_TOAST_VERTICAL_PADDING
    };
    let backdrop = frosted
        .then(|| floating_glass_backdrop(gpui::Corners::all(px(radius)), colors.background, light))
        .flatten();
    div()
        .relative()
        .w_full()
        .flex()
        .flex_col()
        .px(px(pad_x))
        .py(px(pad_y))
        .overflow_hidden()
        .rounded(px(radius))
        .border_1()
        .border_color(colors.border)
        .shadow(vec![gpui::BoxShadow {
            color: colors.shadow,
            offset: gpui::point(px(0.0), px(12.0)),
            blur_radius: px(30.0),
            spread_radius: px(0.0),
            inset: false,
        }])
        .when(backdrop.is_none(), |card| card.bg(colors.background))
        .children(backdrop)
        // Web pages under the card show their picture (element/page_cover.rs).
        .child(crate::app::element::page_cover())
}

/// The dot in the toned-down colour of the toast's kind, beside its title.
pub(super) fn toast_dot(level: GpuiAppToastLevel, light: bool) -> gpui::Div {
    div()
        .flex_shrink_0()
        .self_start()
        .mt(px((GPUI_APP_TOAST_TITLE_LINE_HEIGHT
            - GPUI_APP_TOAST_DOT_SIZE)
            / 2.0))
        .size(px(GPUI_APP_TOAST_DOT_SIZE))
        .rounded_full()
        .bg(level.dot_color(light))
}

/// One line, ending in ….
pub(super) fn one_line(line: gpui::Div) -> gpui::Div {
    line.overflow_hidden().whitespace_nowrap().text_ellipsis()
}

pub(super) fn toast_title_line(colors: &GpuiAppToastColors) -> gpui::Div {
    div()
        .text_size(px(13.0))
        .line_height(px(GPUI_APP_TOAST_TITLE_LINE_HEIGHT))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(colors.title)
}

pub(super) fn toast_detail_line(colors: &GpuiAppToastColors) -> gpui::Div {
    div()
        .w_full()
        .text_size(px(12.0))
        .line_height(px(GPUI_APP_TOAST_DESCRIPTION_LINE_HEIGHT))
        .text_color(colors.description)
}

/// The dot, the lines and the word at the end, side by side. `press` lies behind the lines when they
/// can be opened.
pub(super) fn toast_row(
    indicator: AnyElement,
    press: Option<AnyElement>,
    title: gpui::Div,
    detail: Option<gpui::Div>,
    action: Option<AnyElement>,
) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .gap(px(10.0))
        .child(indicator)
        .child(
            div().relative().flex_1().min_w_0().children(press).child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .gap(px(GPUI_APP_TOAST_CONTENT_GAP))
                    .child(title)
                    .children(detail),
            ),
        )
        .children(action)
}

/// The whole text of an open toast. What is taller than `most` scrolls.
fn open_lines(
    toast_id: &str,
    title: gpui::Div,
    detail: Option<gpui::Div>,
    most: gpui::Pixels,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(format!("ghostex-gpui-app-toast-text-{toast_id}"))
        .relative()
        .flex()
        .flex_col()
        .gap(px(GPUI_APP_TOAST_CONTENT_GAP))
        .max_h(most)
        .overflow_y_scroll()
        .child(title.flex_shrink_0())
        .children(detail.map(|detail| detail.flex_shrink_0()))
}

/// A [`toast_row`] that shows its whole text, `most` tall at most. What it shows closed stays in its
/// place, so it only grows downwards.
pub(super) fn open_toast_row(
    toast_id: &str,
    indicator: AnyElement,
    press: AnyElement,
    title: gpui::Div,
    detail: Option<gpui::Div>,
    action: Option<AnyElement>,
    most: gpui::Pixels,
) -> gpui::Div {
    let word = GPUI_APP_TOAST_TITLE_LINE_HEIGHT + 4.0;
    let mut lines = GPUI_APP_TOAST_TITLE_LINE_HEIGHT;
    if detail.is_some() {
        lines += GPUI_APP_TOAST_CONTENT_GAP + GPUI_APP_TOAST_DESCRIPTION_LINE_HEIGHT;
    }
    let closed = if action.is_some() {
        lines.max(word)
    } else {
        lines
    };
    div()
        .flex()
        .items_start()
        .gap(px(10.0))
        .child(indicator)
        .child(
            div()
                .relative()
                .flex_1()
                .min_w_0()
                .mt(px((closed - lines) / 2.0))
                .child(press)
                .child(open_lines(toast_id, title, detail, most)),
        )
        .children(action.map(|action| {
            div()
                .flex_shrink_0()
                .mt(px((closed - word) / 2.0))
                .child(action)
        }))
}

/// What a click on a toast's lines lands on: a faint shade behind them while the pointer or the
/// keyboard is there, half as strong as the one behind a [`toast_word`].
pub(super) fn text_press(id: String, light: bool) -> gpui::Stateful<gpui::Div> {
    let ink: Hsla = if light { gpui::black() } else { gpui::white() };
    let shade = ink.opacity(0.045);
    div()
        .id(id)
        .absolute()
        .top(px(-4.0))
        .bottom(px(-4.0))
        .left(px(-6.0))
        .right(px(-6.0))
        .rounded(px(7.0))
        .cursor_pointer()
        .hover(move |style| style.bg(shade))
        .focus(move |style| style.bg(shade))
}

const ARROW_ROOM: char = '\u{a0}';

/// `words` with room for a [`more_arrow`] after them. The spaces don't break, so the arrow never
/// stands alone on a line.
pub(super) fn more_room(words: &str) -> String {
    let room = std::iter::repeat_n(ARROW_ROOM, 5);
    words.chars().chain(room).collect()
}

/// The small arrow after a toast's cut `text`, in the room [`more_room`] left: down, and up while
/// the toast is open. A picture only, the click lands on [`text_press`].
pub(super) fn more_arrow(
    text: gpui::TextLayout,
    open: bool,
    colors: &GpuiAppToastColors,
) -> AnyElement {
    let ink = colors.title.opacity(0.8);
    gpui::canvas(
        |_, _, _| {},
        move |_, _, window, cx| {
            let words = text.text();
            let end = words.trim_end_matches(ARROW_ROOM).len();
            let Some(at) = text.position_for_index(end) else {
                return;
            };
            let size = px(12.0);
            let top = (text.line_height() - size) / 2.0 + px(1.0);
            let bounds = gpui::Bounds::new(at + gpui::point(px(3.0), top), gpui::size(size, size));
            let mut turn = gpui::TransformationMatrix::unit();
            if open {
                let middle = bounds.center().scale(window.scale_factor());
                turn = turn
                    .translate(middle)
                    .rotate(gpui::percentage(0.5).into())
                    .translate(middle.map(|side| side * -1.0));
            }
            let _ = window.paint_svg(
                bounds,
                "files-view/l-chevron-down-275.svg".into(),
                None,
                turn,
                ink,
                cx,
            );
        },
    )
    .absolute()
    .size_0()
    .into_any_element()
}

/// A toast's action: the word alone, washed on hover. It goes in [`behind_divider`].
pub(super) fn toast_word(
    id: impl Into<gpui::ElementId>,
    label: impl Into<gpui::SharedString>,
    colors: &GpuiAppToastColors,
    light: bool,
) -> gpui::Stateful<gpui::Div> {
    let ink: Hsla = if light { gpui::black() } else { gpui::white() };
    div()
        .id(id)
        .h(px(GPUI_APP_TOAST_TITLE_LINE_HEIGHT + 4.0))
        .px(px(6.0))
        .flex()
        .items_center()
        .gap(px(6.0))
        .rounded(px(6.0))
        .hover(move |style| style.bg(ink.opacity(0.08)))
        .active(move |style| style.bg(ink.opacity(0.14)))
        .cursor_pointer()
        .text_size(px(12.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(colors.title)
        .whitespace_nowrap()
        .child(label.into())
}

/// A [`toast_word`] that can't be pressed any more, in the same place.
pub(super) fn toast_word_over(label: String, colors: &GpuiAppToastColors) -> gpui::Div {
    div()
        .h(px(GPUI_APP_TOAST_TITLE_LINE_HEIGHT + 4.0))
        .px(px(6.0))
        .flex()
        .items_center()
        .text_size(px(12.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(colors.description.opacity(0.6))
        .whitespace_nowrap()
        .child(label)
}

pub(super) fn behind_divider(word: impl IntoElement, colors: &GpuiAppToastColors) -> AnyElement {
    div()
        .flex_shrink_0()
        .flex()
        .items_center()
        .pl(px(6.0))
        .border_l_1()
        .border_color(colors.divider)
        .child(word)
        .into_any_element()
}

/// Undo in a sidebar toast: an icon button, which `sidebar_toast_left_column` puts in the dot's
/// place.
pub(super) fn toast_undo_icon_button(
    id: impl Into<gpui::ElementId>,
    colors: &GpuiAppToastColors,
    light: bool,
) -> gpui::Stateful<gpui::Div> {
    let ink: Hsla = if light { gpui::black() } else { gpui::white() };
    div()
        .id(id)
        .size(px(20.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(5.0))
        .bg(ink.opacity(0.06))
        .hover(move |style| style.bg(ink.opacity(0.14)))
        .active(move |style| style.bg(ink.opacity(0.20)))
        .cursor_pointer()
        .child(
            gpui::svg()
                .path("titlebar/arrow-back-up.svg")
                .size(px(13.0))
                .text_color(colors.title.opacity(0.9)),
        )
}

/// Left column for a compact sidebar toast: the status dot, and in its place the Undo icon button
/// while the toast is `hovered`. The unseen button stays in the tree for screen readers, and nothing
/// moves when it shows.
///
/// CDXC:AppModal 2026-12-30 DECISION:
/// User, of the button that always stood below the dot: "only show the undo icon button if I hover over". Then on the Live page "Sidebar Undo toast: a bar instead of the circle" they picked "In the green dot's place". Supersedes the same day's "let's move it to be just icon button below the green dot there".
pub(super) fn sidebar_toast_left_column(
    indicator: AnyElement,
    undo_icon: Option<AnyElement>,
    hovered: bool,
) -> AnyElement {
    let Some(undo_icon) = undo_icon else {
        return indicator;
    };
    let shown = |shown: bool| if shown { 1.0 } else { 0.0 };
    div()
        .relative()
        .flex_shrink_0()
        .self_start()
        .w(px(20.0))
        .h(px(GPUI_APP_TOAST_TITLE_LINE_HEIGHT))
        .flex()
        .justify_center()
        .child(div().flex().opacity(shown(!hovered)).child(indicator))
        .child(
            div()
                .absolute()
                .top(px(-1.0))
                .left_0()
                .opacity(shown(hovered))
                .child(undo_icon),
        )
        .into_any_element()
}

/// How long the Undo on a toast's card is still there, along the card's bottom edge.
pub(super) fn toast_countdown(clock: &UndoClock, light: bool, compact: bool) -> AnyElement {
    let ink: Hsla = if light { gpui::black() } else { gpui::white() };
    clock.bar(px(toast_radius(compact) - 1.0), ink)
}

/// Compact sidebar toast row: left column (dot, or Undo in its place) and the lines, with `press`
/// behind them when they can be opened. An open one has `most`, how tall it gets.
///
/// CDXC:AppModal 2026-12-30 DECISION:
/// User: "Make the toast never longer than 2. If I click on the toast, it expands, but we need to indicate this when I hover, or even without hovering. We need to indicate that this can expand so I can click on it to expand it." The same day they turned down a button for it on the other toasts and picked a small arrow after the text there (`GpuiAppToastWindow::set_open`), so these have that arrow too, not a bordered button on the right.
pub(super) fn sidebar_toast_row(
    toast_id: &str,
    left: AnyElement,
    press: Option<AnyElement>,
    title: gpui::Div,
    detail: Option<gpui::Div>,
    most: Option<gpui::Pixels>,
) -> gpui::Div {
    let lines = match most {
        Some(most) => open_lines(toast_id, title, detail, most).into_any_element(),
        None => title.into_any_element(),
    };
    div().flex().items_start().gap(px(8.0)).child(left).child(
        (div().relative().flex_1().min_w_0())
            .children(press)
            .child(div().relative().child(lines)),
    )
}

/// A notice that stands where it is drawn, as wide as a toast or as its place leaves it: what was
/// done, to what, and Undo with its key when `undo` is given. `frosted` over an art theme's artwork
/// (`floating_glass_active`).
///
/// CDXC:AppModal 2026-12-26 DECISION:
/// User, of the line over Catch up's buttons: "I really hate this toast that you have here. I want it to look like the one we have in the rest of the app, but it should be always there." So it is a toast's own card, without the × and the time that end one.
///
/// CDXC:AppModal 2026-12-28 DECISION:
/// User, of the strip that was kept empty for it over Catch up's buttons: "I don't like how we have uh empty area here ... I think we can move the undo to be somewhere here instead", at the bottom of the list on the left. So in both Catch ups it floats there over the rows (`standing_toast_corner`), the card has the strip's room, and nothing moves when it comes.
pub(crate) fn standing_toast(
    id: &'static str,
    title: &str,
    detail: &str,
    undo: Option<StandingUndo>,
    frosted: bool,
) -> AnyElement {
    let light = chrome_uses_light_appearance();
    let colors = GpuiAppToastColors::resolve(light);
    let words = |words: &str| crate::app::screenshot_mode::masked_string(words.to_string());
    let clock = undo.as_ref().and_then(|undo| undo.clock.clone());
    let undo = undo.map(|undo| {
        let word = toast_word(id, "Undo", &colors, light)
            .role(gpui::Role::Button)
            .aria_label("Undo")
            .children(undo.key)
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                (undo.press)(window, cx);
            });
        behind_divider(word, &colors)
    });
    let title = one_line(toast_title_line(&colors)).child(words(&ghostex_i18n::tr_sent(title)));
    let detail =
        (!detail.is_empty()).then(|| one_line(toast_detail_line(&colors)).child(words(detail)));
    toast_surface(&colors, light, frosted)
        .when(detail.is_some(), |card| card.min_h(px(TOAST_CARD_HEIGHT)))
        .justify_center()
        .max_w(px(GPUI_APP_TOAST_WIDTH))
        .occlude()
        .child(toast_row(
            toast_dot(GpuiAppToastLevel::Success, light).into_any_element(),
            None,
            title,
            detail,
            undo,
        ))
        .children(clock.map(|clock| toast_countdown(&clock, light, false)))
        .into_any_element()
}

/// A [`standing_toast`]'s card that is one button, with an × that is always there: it stays until
/// it is clicked or closed. `title` is one line, and `detail` under it when there is one.
pub(crate) struct PressableToast {
    pub(crate) id: &'static str,
    pub(crate) title: String,
    pub(crate) detail: Option<String>,
    /// The whole of it, for a title that was cut, and what a click does.
    pub(crate) tooltip: String,
    pub(crate) close: &'static str,
    pub(crate) frosted: bool,
    pub(crate) press: Box<dyn Fn(&mut Window, &mut gpui::App)>,
    pub(crate) on_close: Box<dyn Fn(&mut Window, &mut gpui::App)>,
}

pub(crate) fn pressable_toast(toast: PressableToast) -> gpui::Stateful<gpui::Div> {
    let light = chrome_uses_light_appearance();
    let colors = GpuiAppToastColors::resolve(light);
    let ink: Hsla = if light { gpui::black() } else { gpui::white() };
    let words = |words: String| crate::app::screenshot_mode::masked_string(words);
    let (press, on_close) = (toast.press, toast.on_close);
    let close = div()
        .id("close")
        .role(gpui::Role::Button)
        .aria_label(toast.close)
        .flex_shrink_0()
        .size(px(20.0))
        .mr(px(-4.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.0))
        .cursor_pointer()
        .hover(move |style| style.bg(ink.opacity(0.1)))
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            on_close(window, cx);
        })
        .child(titlebar_svg_icon(
            "titlebar/x.svg",
            11.0,
            colors.description,
        ))
        .into_any_element();
    let title = one_line(toast_title_line(&colors)).child(words(toast.title));
    let detail = toast
        .detail
        .map(|detail| one_line(toast_detail_line(&colors)).child(words(detail)));
    let tooltip = toast.tooltip;
    toast_surface(&colors, light, toast.frosted)
        .id(toast.id)
        .role(gpui::Role::Button)
        .aria_label(tooltip.clone())
        .occlude()
        .cursor_pointer()
        .hover(move |card| card.border_color(ink.opacity(0.28)))
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            press(window, cx);
        })
        .tooltip(move |window, cx| {
            crate::app::screenshot_mode::tooltip(tooltip.clone()).build(window, cx)
        })
        .child(toast_row(
            toast_dot(GpuiAppToastLevel::Info, light).into_any_element(),
            None,
            title,
            detail,
            Some(close),
        ))
}

/// Undo on a [`standing_toast`]: its key's cap, the time it has when it runs out, and what a press
/// does.
pub(crate) struct StandingUndo {
    pub(crate) key: Option<AnyElement>,
    pub(crate) clock: Option<UndoClock>,
    pub(crate) press: Box<dyn Fn(&mut Window, &mut gpui::App)>,
}

/// A [`standing_toast`] at the bottom left of its parent, over what is there: `left` and `right`
/// off its sides and `foot` off its bottom.
pub(crate) fn standing_toast_corner(
    left: f32,
    right: f32,
    foot: f32,
    toast: AnyElement,
) -> AnyElement {
    div()
        .absolute()
        .left_0()
        .bottom_0()
        .w_full()
        .max_w(px(left + GPUI_APP_TOAST_WIDTH + right))
        .pl(px(left))
        .pr(px(right))
        .pb(px(foot))
        .child(toast)
        .into_any_element()
}

/// The scrolled `list` that fills its parent. With a [`standing_toast`] `foot` over its bottom its
/// rows end behind that, so no half row is seen under it; none moves when it comes or goes.
pub(crate) fn list_behind_toast(list: gpui::Stateful<gpui::Div>, foot: Option<f32>) -> gpui::Div {
    let cut = px(foot.map_or(0.0, |foot| foot + 16.0));
    div()
        .absolute()
        .top_0()
        .left_0()
        .w_full()
        .bottom(cut)
        .overflow_hidden()
        .child(list.absolute().top_0().left_0().w_full().bottom(-cut))
}

/// The room a [`standing_toast`] has over a bar.
pub(crate) fn standing_toast_room(side: f32, toast: Option<AnyElement>) -> gpui::Div {
    div()
        .flex_shrink_0()
        .w_full()
        .h(px(TOAST_CARD_HEIGHT + 8.0))
        .pt(px(8.0))
        .px(px(side))
        .flex()
        .justify_center()
        .children(toast)
}
