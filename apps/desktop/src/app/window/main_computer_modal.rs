//! "Pick your main computer": the card that connects the computers a person has with each other.
//! The view only draws the rows it is given and reports the click; the app decides which computers
//! are on it and brings them in (native_sidebar/device_checks/main_card.rs, with the DECISION in
//! device_checks/mesh.rs). It holds no app types.
use super::native_modal_kit::*;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Context, FocusHandle, FontWeight, InteractiveElement as _, IntoElement,
    KeyDownEvent, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, div, px,
};
use gpui_component::{h_flex, v_flex};
use std::rc::Rc;

pub(crate) const MAIN_COMPUTER_MODAL_WIDTH: f32 = 440.0;
/// First-frame height only; the window is resized to the measured layout on the first prepaint.
pub(crate) const MAIN_COMPUTER_MODAL_INITIAL_HEIGHT: f32 = 320.0;

/// One computer on the card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MainComputerRow {
    /// Its gxserver's id.
    pub(crate) server: String,
    pub(crate) name: String,
    pub(crate) line: String,
    /// It can be the main one: one that stays out can't.
    pub(crate) can_be_main: bool,
    /// The line says what went wrong there.
    pub(crate) failed: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct MainComputerState {
    pub(crate) title: String,
    pub(crate) rows: Vec<MainComputerRow>,
    /// The computer picked for the user, when the card asks for the main one.
    pub(crate) suggested: Option<String>,
    pub(crate) go: String,
}

pub(crate) enum MainComputerCommand {
    /// The button, with the main computer when the card asks for it.
    Connect { main: Option<String> },
    /// "Not now", Escape or the corner close.
    NotNow,
}

pub(crate) type MainComputerHost = Rc<dyn Fn(MainComputerCommand, &mut App)>;

pub(crate) struct GpuiMainComputerModalWindow {
    palette: ModalPalette,
    host: MainComputerHost,
    state: MainComputerState,
    picked: Option<String>,
    busy: bool,
    fit: ModalFit,
    focus_handle: FocusHandle,
}

impl GpuiMainComputerModalWindow {
    pub(crate) fn new(
        palette: ModalPalette,
        host: MainComputerHost,
        state: MainComputerState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);
        Self {
            palette,
            host,
            picked: state.suggested.clone(),
            state,
            busy: false,
            fit: ModalFit::new(),
            focus_handle,
        }
    }

    /// What is on the card now, and whether it is still at work. The user's own pick stays.
    pub(crate) fn set_state(
        &mut self,
        state: MainComputerState,
        busy: bool,
        cx: &mut Context<Self>,
    ) {
        let still = |picked: &String| {
            let mut rows = state.rows.iter();
            rows.any(|row| row.can_be_main && row.server == *picked)
        };
        self.picked = self
            .picked
            .take()
            .filter(still)
            .filter(|_| state.suggested.is_some())
            .or_else(|| state.suggested.clone());
        self.state = state;
        self.busy = busy;
        // A line may be one or two rows high now.
        self.fit.refit();
        cx.notify();
    }

    fn connect(&mut self, cx: &mut Context<Self>) {
        if !std::mem::replace(&mut self.busy, true) {
            let main = self.picked.clone();
            (self.host)(MainComputerCommand::Connect { main }, cx);
            cx.notify();
        }
    }

    fn not_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.remove_window();
        (self.host)(MainComputerCommand::NotNow, cx);
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "enter" => self.connect(cx),
            "escape" => self.not_now(window, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn row(&self, index: usize, row: &MainComputerRow, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let asks = self.state.suggested.is_some();
        let picked = asks && self.picked.as_ref() == Some(&row.server);
        let suggested = asks && self.state.suggested.as_ref() == Some(&row.server);
        let may_pick = asks && row.can_be_main && !self.busy;
        let ink = |weight: f32| css_mix(p.foreground, weight, p.surface);
        let server = row.server.clone();
        h_flex()
            .id(("main-computer-row", index))
            .w_full()
            .min_h(px(54.0))
            .px(px(14.0))
            .py(px(8.0))
            .gap(px(12.0))
            .items_center()
            .when(index > 0, |v| v.border_t_1().border_color(hsla(p.hairline)))
            .when(asks, |v| {
                v.role(gpui::Role::RadioButton)
                    .aria_label(SharedString::from(row.name.clone()))
                    .aria_toggled(a11y_toggled(picked))
            })
            .when(may_pick, |v| {
                v.cursor_pointer()
                    .hover(|v| v.bg(hsla(p.raised)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.picked = Some(server.clone());
                        cx.notify();
                    }))
            })
            .when(asks, |v| {
                v.child(
                    div()
                        .flex_none()
                        .size(px(16.0))
                        .rounded_full()
                        .when(!row.can_be_main, |dot| dot.invisible())
                        .when(picked, |dot| {
                            dot.border_4().border_color(hsla(p.foreground))
                        })
                        .when(!picked, |dot| dot.border_1().border_color(hsla(ink(0.35)))),
                )
            })
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .child(SharedString::from(row.name.clone())),
                    )
                    .child(
                        div()
                            .text_size(px(12.5))
                            .line_height(px(17.0))
                            .text_color(hsla(if row.failed { p.destructive } else { p.muted }))
                            .child(crate::app::screenshot_mode::masked_string(row.line.clone())),
                    ),
            )
            .when(suggested, |v| {
                v.child(
                    div()
                        .flex_none()
                        .px(px(8.0))
                        .py(px(2.0))
                        .rounded_full()
                        .bg(hsla(p.raised))
                        .text_size(px(12.0))
                        .line_height(px(16.0))
                        .text_color(hsla(p.muted))
                        .child("Suggested"),
                )
            })
            .into_any_element()
    }
}

impl Render for GpuiMainComputerModalWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let rows: Vec<AnyElement> = self
            .state
            .rows
            .clone()
            .iter()
            .enumerate()
            .map(|(index, row)| self.row(index, row, cx))
            .collect();
        let list = v_flex()
            .id("main-computer-rows")
            .when(self.state.suggested.is_some(), |v| {
                v.role(gpui::Role::RadioGroup)
                    .aria_label("Your main computer")
            })
            .w_full()
            .rounded(px(MODAL_RADIUS_SECTION))
            .border_1()
            .border_color(hsla(p.hairline))
            .overflow_hidden()
            .children(rows)
            .into_any_element();
        let header = modal_header(
            &p,
            self.state.title.clone(),
            Some(SharedString::from(
                "All your computers can then use each other.",
            )),
        );
        let go = if self.busy {
            "Connecting…".to_string()
        } else {
            self.state.go.clone()
        };
        let footer = modal_footer(vec![
            modal_action_button(
                &p,
                "main-computer-not-now",
                "Not now",
                None,
                ModalButtonTone::Neutral,
                false,
                |this: &mut Self, window, cx| this.not_now(window, cx),
                cx,
            ),
            modal_action_button(
                &p,
                "main-computer-connect",
                go,
                None,
                ModalButtonTone::Primary,
                self.busy,
                |this: &mut Self, _, cx| this.connect(cx),
                cx,
            ),
        ]);
        modal_shell(
            &p,
            "ghostex-gpui-main-computer-modal",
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

impl ModalCornerClose for GpuiMainComputerModalWindow {
    fn close_from_corner(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.not_now(window, cx);
    }
}
