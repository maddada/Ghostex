//! "Pick your main computer": the card that connects the computers a person has with each other.
//! The view only draws the rows it is given and reports the click; the app decides which computers
//! are on it and brings them in (native_sidebar/device_checks/main_card.rs, with the DECISION in
//! device_checks/mesh.rs). It holds no app types.
//!
//! CDXC:AppModal 2026-12-25 WHY:
//! The card can open by itself, so its keys are an approval's (CDXC:AppModal 2026-12-06 DECISION in
//! notice_modal.rs: "Approve only with Ctrl+Enter (Cmd+Enter on Mac)"): it opens on "Not now", and
//! Enter or Space alone presses nothing.
use super::{
    easy_fallback::{EasyPick, easy_fallback_row},
    import_chats_modal::checkbox,
    native_modal_kit::*,
};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Context, FocusHandle, FontWeight, InteractiveElement as _, IntoElement,
    KeyDownEvent, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, div, px,
};
use gpui_component::{h_flex, v_flex};
use std::{collections::HashMap, rc::Rc};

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
    /// The code its own card shows, to compare before Approve there.
    pub(crate) code: Option<String>,
    /// It can be the main one: one that stays out can't.
    pub(crate) can_be_main: bool,
    /// Whether it starts ticked; none for one that is in already or stays out.
    pub(crate) tick: Option<bool>,
    /// The line says what went wrong there.
    pub(crate) failed: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct MainComputerState {
    pub(crate) title: String,
    pub(crate) rows: Vec<MainComputerRow>,
    /// The computer picked for the user, when the card asks for the main one.
    pub(crate) suggested: Option<String>,
    /// One line under the list.
    pub(crate) note: Option<&'static str>,
    /// The last click didn't work everywhere.
    pub(crate) again: bool,
    /// "Fall back to Easy Connect" as it is now, or as the card suggests it.
    pub(crate) easy: EasyPick,
}

pub(crate) enum MainComputerCommand {
    /// The button, with the main computer when the card asks for it and the ticked ones.
    Connect {
        main: Option<String>,
        ticked: Vec<String>,
        easy: EasyPick,
    },
    /// "Not now", Escape or the corner close.
    NotNow,
}

pub(crate) type MainComputerHost = Rc<dyn Fn(MainComputerCommand, &mut App)>;

pub(crate) struct GpuiMainComputerModalWindow {
    palette: ModalPalette,
    host: MainComputerHost,
    state: MainComputerState,
    picked: Option<String>,
    /// The ticks the user changed.
    ticks: HashMap<String, bool>,
    easy: EasyPick,
    busy: bool,
    fit: ModalFit,
    focus_handle: FocusHandle,
    stay_focus: FocusHandle,
    go_focus: FocusHandle,
}

impl GpuiMainComputerModalWindow {
    pub(crate) fn new(
        palette: ModalPalette,
        host: MainComputerHost,
        state: MainComputerState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let stay_focus = cx.focus_handle().tab_stop(true);
        stay_focus.focus(window, cx);
        Self {
            palette,
            host,
            picked: state.suggested.clone(),
            easy: state.easy,
            state,
            ticks: HashMap::new(),
            busy: false,
            fit: ModalFit::new(),
            focus_handle: cx.focus_handle(),
            stay_focus,
            go_focus: cx.focus_handle().tab_stop(true),
        }
    }

    /// `row`'s tick, if it has one.
    fn tick(&self, row: &MainComputerRow) -> Option<bool> {
        let start = row.tick?;
        Some(self.ticks.get(&row.server).copied().unwrap_or(start))
    }

    fn comes(&self, row: &MainComputerRow) -> bool {
        row.can_be_main && self.tick(row) != Some(false)
    }

    /// The main computer as the card shows it: the pick, or another one while that isn't ticked.
    fn main(&self) -> Option<String> {
        let suggested = self.state.suggested.as_ref()?;
        let rows = || self.state.rows.iter().filter(|row| self.comes(row));
        let of = |server: &String| rows().find(|row| row.server == *server);
        self.picked
            .as_ref()
            .and_then(of)
            .or_else(|| of(suggested))
            .or_else(|| rows().next())
            .map(|row| row.server.clone())
    }

    fn ticked(&self) -> Vec<String> {
        let rows = self.state.rows.iter();
        rows.filter(|row| self.tick(row) == Some(true))
            .map(|row| row.server.clone())
            .collect()
    }

    fn go(&self) -> String {
        if self.busy {
            return "Connecting…".to_owned();
        }
        if self.state.again {
            return "Try again".to_owned();
        }
        let rows = self.state.rows.iter();
        let count = rows.filter(|row| self.comes(row)).count();
        let all = (self.state.rows.iter()).all(|row| self.tick(row) != Some(false));
        let count = count.to_string();
        match count.as_str() {
            _ if self.state.suggested.is_none() || self.ticked().is_empty() => "Connect".to_owned(),
            "2" if all => "Connect both".to_owned(),
            _ if all => ghostex_i18n::tr_args("Connect all {count}", &[("count", &count)]),
            _ => ghostex_i18n::tr_args("Connect {count}", &[("count", &count)]),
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
        self.easy.read_again(state.easy);
        self.state = state;
        self.busy = busy;
        // A line may be one or two rows high now.
        self.fit.refit();
        cx.notify();
    }

    fn connect(&mut self, cx: &mut Context<Self>) {
        let (main, ticked) = (self.main(), self.ticked());
        if !ticked.is_empty() && !std::mem::replace(&mut self.busy, true) {
            let easy = self.easy;
            (self.host)(MainComputerCommand::Connect { main, ticked, easy }, cx);
            cx.notify();
        }
    }

    fn not_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.remove_window();
        (self.host)(MainComputerCommand::NotNow, cx);
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let modifiers = &event.keystroke.modifiers;
        let chord = modifiers.secondary(cx) && modifiers.number_of_modifiers() == 1;
        match event.keystroke.key.as_str() {
            "enter" if chord && !event.is_held => self.connect(cx),
            "escape" => self.not_now(window, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn row(&self, index: usize, row: &MainComputerRow, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let asks = self.state.suggested.is_some();
        let picked = asks && self.main().as_ref() == Some(&row.server);
        let tick = self.tick(row);
        let suggested = asks && self.state.suggested.as_ref() == Some(&row.server);
        let may_pick = asks && self.comes(row) && !self.busy;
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
            // Without a main computer to pick the whole row is its tick.
            .when_some(tick.filter(|_| !asks && !self.busy), |v, on| {
                let server = row.server.clone();
                v.cursor_pointer()
                    .hover(|v| v.bg(hsla(p.raised)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.ticks.insert(server.clone(), !on);
                        cx.notify();
                    }))
            })
            .when(asks, |v| {
                v.child(
                    div()
                        .flex_none()
                        .size(px(16.0))
                        .rounded_full()
                        .when(!self.comes(row), |dot| dot.invisible())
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
                            .child(crate::app::screenshot_mode::masked_string(
                                ghostex_i18n::tr(&row.line),
                            )),
                    ),
            )
            .children(row.code.as_deref().map(|code| {
                div()
                    .flex_none()
                    .child(own_ask_boxes(&p, code, CodeSize::Small))
            }))
            .when(suggested && self.comes(row), |v| {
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
                        .child(ghostex_i18n::tr("Suggested")),
                )
            })
            .children(tick.map(|on| {
                let server = row.server.clone();
                div()
                    .id(("main-computer-tick", index))
                    .role(gpui::Role::CheckBox)
                    .aria_label(ghostex_i18n::tr_args(
                        "Connect {name}",
                        &[("name", &row.name)],
                    ))
                    .aria_toggled(a11y_toggled(on))
                    .flex_none()
                    .p(px(6.0))
                    .mr(px(-6.0))
                    .child(checkbox(&p, on))
                    .when(self.busy, |v| v.opacity(0.5))
                    .when(!self.busy, |v| {
                        v.cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.ticks.insert(server.clone(), !on);
                                cx.stop_propagation();
                                cx.notify();
                            }))
                    })
            }))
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
        let note = self.state.note.map(|note| {
            div()
                .text_size(px(13.0))
                .line_height(px(18.0))
                .text_color(hsla(p.muted))
                .child(ghostex_i18n::tr(note))
                .into_any_element()
        });
        let easy = easy_fallback_row(
            &p,
            "main-computer-easy",
            self.easy.on,
            self.busy,
            |this: &mut Self, _| this.easy.flip(),
            cx,
        );
        // The window is fitted to a header and one body.
        let body = v_flex()
            .w_full()
            .gap(px(14.0))
            .child(list)
            .children(note)
            .child(easy)
            .into_any_element();
        let go = self.go();
        let rests = self.busy || self.ticked().is_empty();
        let footer = modal_footer(vec![
            modal_focusable_action_button(
                &p,
                "main-computer-not-now",
                "Not now",
                ModalButtonTone::Neutral,
                &self.stay_focus,
                false,
                false,
                |this: &mut Self, window, cx| this.not_now(window, cx),
                cx,
            ),
            if rests {
                modal_action_button(
                    &p,
                    "main-computer-connect",
                    go,
                    None,
                    ModalButtonTone::Primary,
                    true,
                    |_: &mut Self, _, _| {},
                    cx,
                )
            } else {
                modal_focusable_action_button(
                    &p,
                    "main-computer-connect",
                    go,
                    ModalButtonTone::Primary,
                    &self.go_focus,
                    false,
                    false,
                    |this: &mut Self, _, cx| this.connect(cx),
                    cx,
                )
            },
        ]);
        modal_shell(
            &p,
            "ghostex-gpui-main-computer-modal",
            &self.focus_handle,
            &self.fit,
            Self::on_key_down,
            vec![header, body],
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
