//! `SettingsTextarea`: the shadcn textarea in the Settings skin (the input tone at 82%, a hairline
//! edge that turns to the focus border, 8px radius, 12px padding, 14/20 text), on GPUI-Kit's
//! `Textarea`. Like `SettingsInput`, it keeps its own buffer while focused so settings echoes never
//! repaint what the user is typing.
use super::super::super::native_modal_kit::*;
use super::super::palette::SettingsPalette;
use super::steady::{Off, locked_cover};
use super::{FieldStates, SettingsPage};
use gpui::Focusable as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, AvailableSpace, Bounds, Context, Element, ElementId, Entity,
    GlobalElementId, InspectorElementId, IntoElement, LayoutId, ParentElement as _, Pixels,
    SharedString, Size, Style, Styled as _, Window, div, px, relative, size,
};
use gpui_component::input::{InputEvent, Textarea, TextareaState};

pub(crate) struct TextareaFieldState {
    pub(crate) input: Entity<TextareaState>,
    /// The value last shown, to refresh the buffer when it changes elsewhere.
    shown: String,
}

impl FieldStates {
    /// The textarea `id`, created on first render with its change handler (`onChange` on every
    /// edit and on blur); the buffer follows `value` whenever the field is not focused.
    /// `rows` is `(min, max)` for the Kit's auto-grow (`field-sizing: content`).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn textarea_state<V: SettingsPage>(
        page: &mut V,
        id: &SharedString,
        value: &str,
        placeholder: Option<&str>,
        rows: (usize, usize),
        on_change: impl Fn(&mut V, String, &mut Window, &mut Context<V>) + 'static,
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> Entity<TextareaState> {
        if !page.field_states().textareas.contains_key(id) {
            let placeholder = placeholder.map(str::to_string);
            let input = cx.new(|cx| {
                let input = TextareaState::new(window, cx)
                    .auto_grow(rows.0.max(1), rows.1.max(rows.0.max(1)))
                    .default_value(value.to_string());
                match placeholder {
                    Some(placeholder) => input
                        .placeholder(crate::app::window::native_modal_kit::tr_text(placeholder)),
                    None => input,
                }
            });
            let subscription = cx.subscribe_in(
                &input,
                window,
                move |page: &mut V, input, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::Change | InputEvent::Blur) {
                        let text = input.read(cx).value().to_string();
                        on_change(page, text, window, cx);
                    }
                },
            );
            let states = page.field_states();
            states.subscriptions.push(subscription);
            states.textareas.insert(
                id.clone(),
                TextareaFieldState {
                    input,
                    shown: value.to_string(),
                },
            );
        }
        let state = page
            .field_states()
            .textareas
            .get_mut(id)
            .expect("textarea state");
        let input = state.input.clone();
        if state.shown != value {
            state.shown = value.to_string();
            let focused = input.read(cx).focus_handle(cx).is_focused(window);
            if !focused && input.read(cx).value().as_ref() != value {
                let value = value.to_string();
                input.update(cx, |input, cx| input.set_value(value, window, cx));
            }
        }
        input
    }
}

const PADDING: f32 = 12.0;
const TEXT_SIZE: f32 = 14.0;
const LINE_HEIGHT: f32 = 20.0;

/// How high [`settings_textarea`] is around `lines` lines, for its `min_height`.
pub(crate) fn textarea_height(lines: usize) -> f32 {
    lines as f32 * LINE_HEIGHT + 2.0 * (PADDING + 1.0)
}

/// The box of `state`, which grows up to `most` lines, with the room its text takes from the first
/// frame on.
pub(crate) fn with_room_for_text(
    state: &Entity<TextareaState>,
    most: usize,
    field: Textarea,
    cx: &App,
) -> AnyElement {
    if state.read(cx).text_bounds().is_some() {
        return field.into_any_element();
    }
    let cell = || div().col_start(1).row_start(1).min_w_0();
    let room = TextRoom {
        state: state.clone(),
        most,
    };
    div()
        .w_full()
        .grid()
        .grid_cols(1)
        .child(cell().child(room))
        .child(cell().child(field))
        .into_any_element()
}

/// Draws nothing and is as high as the text of `state`, in the text style it stands in. A box
/// counts its lines when it is drawn, so by itself its first frame has its least height.
struct TextRoom {
    state: Entity<TextareaState>,
    most: usize,
}

impl IntoElement for TextRoom {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for TextRoom {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        _: &mut App,
    ) -> (LayoutId, ()) {
        let text = window.text_style();
        let (font, font_size) = (text.font(), text.font_size.to_pixels(window.rem_size()));
        let line_height = window.line_height();
        let (state, most) = (self.state.clone(), self.most);
        let mut style = Style::default();
        style.size.width = relative(1.0).into();
        let room = window.request_measured_layout(style, move |known, available, _, cx| {
            let width = match available.width {
                AvailableSpace::Definite(width) => known.width.unwrap_or(width),
                _ => known.width.unwrap_or_default(),
            };
            if width <= px(0.0) {
                return Size::default();
            }
            let lines = state.update(cx, |state, cx| {
                state.prewrap(font.clone(), font_size, width, cx);
                state.display_map().wrap_row_count()
            });
            size(width, line_height * lines.min(most) as f32)
        });
        (room, ())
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
        window: &mut Window,
        _: &mut App,
    ) {
        // The box counts its lines while it is painted now, which draws nothing again by itself:
        // until something else did, the lower lines would be missing.
        window.request_animation_frame();
    }
}

/// The Settings textarea skin. `min_height` is the React `min-h` (64px for the stock textarea,
/// taller where a page's class sets one); the field grows with its content up to `most` lines, the
/// same number as in [`FieldStates::textarea_state`].
#[allow(clippy::too_many_arguments)]
pub(crate) fn settings_textarea(
    p: &SettingsPalette,
    state: &Entity<TextareaState>,
    min_height: f32,
    most: usize,
    monospace: bool,
    disabled: impl Into<Off>,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let off = disabled.into();
    let focused = state.read(cx).focus_handle(cx).is_focused(window);
    div()
        .w_full()
        .min_w_0()
        .min_h(px(min_height))
        .px(px(PADDING))
        .py(px(PADDING))
        .rounded(px(MODAL_RADIUS_CONTROL))
        .border_1()
        .border_color(hsla(if focused { p.muted } else { p.hairline }))
        .bg(hsla(p.input_background()))
        .when(off.dimmed(), |this| this.opacity(0.5))
        .when(monospace, |this| this.font_family(MODAL_MONO_FONT))
        .text_size(px(TEXT_SIZE))
        .line_height(px(LINE_HEIGHT))
        .child(with_room_for_text(
            state,
            most,
            Textarea::new(state)
                .appearance(false)
                .bordered(false)
                .focus_bordered(false)
                .disabled(off.dimmed())
                .readonly(off.waits())
                .placeholder_color(hsla(p.muted))
                .caret_color(hsla(p.foreground))
                .w_full()
                .px(px(0.0))
                .py(px(0.0))
                .text_size(px(TEXT_SIZE))
                .line_height(px(LINE_HEIGHT))
                .text_color(hsla(p.foreground)),
            cx,
        ))
        .when(off.waits(), |this| this.relative().child(locked_cover()))
        .into_any_element()
}

#[cfg(all(test, feature = "modal-demo-snapshot"))]
mod tests {
    use super::*;
    use gpui::{Render, TestAppContext};
    use std::cell::Cell;
    use std::rc::Rc;

    struct Page {
        palette: SettingsPalette,
        text: Entity<TextareaState>,
        height: Rc<Cell<Pixels>>,
    }

    impl Render for Page {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let field = settings_textarea(
                &self.palette,
                &self.text,
                64.0,
                12,
                false,
                false,
                window,
                cx,
            );
            let height = self.height.clone();
            div()
                .w(px(320.0))
                .child(field)
                .on_children_prepainted(move |boxes, _, _| height.set(boxes[0].size.height))
        }
    }

    #[gpui::test]
    fn a_box_is_as_high_as_its_text_from_the_first_frame_on(cx: &mut TestAppContext) {
        cx.update(gpui_component::init);
        let (store, _host) = super::super::super::tabs::sync::tests::settings(cx);
        let palette = store.read_with(cx, |store, _| store.palette());
        let cx = cx.add_empty_window();
        let mut height = |text: &str| {
            let text = text.to_string();
            let seen = Rc::new(Cell::new(px(0.0)));
            let height = seen.clone();
            let page = cx.update(|window, cx| {
                let text = cx.new(|cx| {
                    let state = TextareaState::new(window, cx).auto_grow(2, 12);
                    state.default_value(text)
                });
                cx.new(|_| Page {
                    palette,
                    text,
                    height,
                })
            });
            let frames = [(); 3].map(|_| {
                let page = page.clone();
                let window = size(px(600.0), px(900.0));
                cx.draw(gpui::Point::default(), window, move |_, _| {
                    page.into_element()
                });
                let asks_again = cx.update(|window, cx| window.simulate_next_frame(cx));
                (seen.get(), asks_again)
            });
            // The first frame asks for the one that shows all lines, and no other does.
            assert_eq!(frames.map(|(_, asks_again)| asks_again), [1, 0, 0]);
            let frames = frames.map(|(height, _)| height);
            assert!(
                frames.iter().all(|height| *height == frames[2]),
                "{frames:?}"
            );
            f32::from(frames[2])
        };
        assert_eq!(height(""), textarea_height(2));
        assert_eq!(height("one"), textarea_height(2));
        assert_eq!(height("one\ntwo\nthree\n"), textarea_height(4));
        // One line in the text, several in the box.
        let wrapped = height(&"words that go on ".repeat(12));
        assert!(wrapped > textarea_height(2) && wrapped < textarea_height(12));
        assert_eq!(height(&"line\n".repeat(40)), textarea_height(12));
    }
}
