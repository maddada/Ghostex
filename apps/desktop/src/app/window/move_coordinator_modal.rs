//! "Move Ghostex PM to": the window behind Coordinator > Move Coordinator…, where the user picks
//! the computer. The view draws the rows it is given and reports the click; which computers can
//! take the coordinator, and the move itself, are the host's (gx_store/coordinator_move.rs). It
//! holds no app types.
//!
//! CDXC:Coordinators 2026-12-29 DECISION:
//! User: "should be just Move Coordinator... then u pick how to move it in the modal (to new pc or
//! where to move it to, i think we just need move to another pc that's it)", and "Yes, like this"
//! on the drawing (Q3590): the computers as a list with their state, one line for what moves and
//! one for what stays. So it is a list and not the shared computer dropdown (2026-12-27): it says
//! of every computer whether it can take the coordinator. Its workers "stay and we say this in the
//! notice" (Q3589).
use super::native_modal_kit::*;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Context, FocusHandle, FontWeight, InteractiveElement as _, IntoElement,
    KeyDownEvent, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, div, px,
};
use gpui_component::{h_flex, v_flex};
use std::rc::Rc;

pub(crate) const MOVE_COORDINATOR_MODAL_WIDTH: f32 = 440.0;
/// First-frame height only; the window is resized to the measured layout on the first prepaint.
pub(crate) const MOVE_COORDINATOR_MODAL_INITIAL_HEIGHT: f32 = 340.0;
/// The list scrolls above about five computers.
const LIST_MAX_HEIGHT: f32 = 290.0;

/// One computer of the list.
#[derive(Clone)]
pub(crate) struct MoveCoordinatorRow {
    pub(crate) machine_id: String,
    pub(crate) name: String,
    pub(crate) icon: ComputerGlyph,
    /// Its state, or why it can't take the coordinator.
    pub(crate) line: String,
    pub(crate) usable: bool,
}

#[derive(Clone, Default)]
pub(crate) struct MoveCoordinatorState {
    pub(crate) coordinator: String,
    pub(crate) rows: Vec<MoveCoordinatorRow>,
    pub(crate) moves: String,
    pub(crate) stays: String,
    /// What the move ends, such as a turn its agent is in.
    pub(crate) stops: Option<String>,
    /// The coordinator is on its way.
    pub(crate) busy: bool,
    /// The other computer has it and is away: what starting it here all the same would mean.
    pub(crate) start_here: Option<String>,
    pub(crate) error: Option<String>,
}

pub(crate) enum MoveCoordinatorCommand {
    /// `stop` when the window said what the move ends.
    Move {
        machine_id: String,
        stop: bool,
    },
    /// The other computer won't come back.
    StartHere,
    Cancel,
}

pub(crate) type MoveCoordinatorHost = Rc<dyn Fn(MoveCoordinatorCommand, &mut App)>;

pub(crate) struct GpuiMoveCoordinatorModalWindow {
    palette: ModalPalette,
    host: MoveCoordinatorHost,
    state: MoveCoordinatorState,
    picked: Option<String>,
    fit: ModalFit,
    focus_handle: FocusHandle,
}

impl GpuiMoveCoordinatorModalWindow {
    pub(crate) fn new(
        palette: ModalPalette,
        host: MoveCoordinatorHost,
        state: MoveCoordinatorState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);
        Self {
            palette,
            host,
            state,
            picked: None,
            fit: ModalFit::new(),
            focus_handle,
        }
    }

    pub(crate) fn set_state(&mut self, state: MoveCoordinatorState, cx: &mut Context<Self>) {
        self.state = state;
        self.fit.refit();
        cx.notify();
    }

    /// The user's pick while that computer can still take it, otherwise the only one that can.
    fn target(&self) -> Option<&MoveCoordinatorRow> {
        let mut usable = self.state.rows.iter().filter(|row| row.usable);
        if let Some(picked) = &self.picked {
            return usable.find(|row| row.machine_id == *picked);
        }
        usable.next().filter(|_| usable.next().is_none())
    }

    fn go(&mut self, cx: &mut Context<Self>) {
        if self.state.busy || self.state.start_here.is_some() {
            return;
        }
        let Some(machine_id) = self.target().map(|row| row.machine_id.clone()) else {
            return;
        };
        self.state.busy = true;
        self.state.error = None;
        let stop = self.state.stops.is_some();
        (self.host)(MoveCoordinatorCommand::Move { machine_id, stop }, cx);
        cx.notify();
    }

    /// The other computer won't come back. Only a click on its own button says so.
    fn start_here(&mut self, cx: &mut Context<Self>) {
        if self.state.start_here.take().is_some() {
            (self.host)(MoveCoordinatorCommand::StartHere, cx);
            cx.notify();
        }
    }

    /// Closing the window while the coordinator is on its way doesn't stop the move.
    fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.remove_window();
        (self.host)(MoveCoordinatorCommand::Cancel, cx);
    }

    /// Up and Down walk the computers that can take it.
    fn step(&mut self, down: bool, cx: &mut Context<Self>) {
        if self.state.busy {
            return;
        }
        let usable: Vec<&String> = (self.state.rows.iter())
            .filter(|row| row.usable)
            .map(|row| &row.machine_id)
            .collect();
        if usable.is_empty() {
            return;
        }
        let at = self
            .target()
            .and_then(|target| usable.iter().position(|id| **id == target.machine_id));
        let next = match (at, down) {
            (None, true) => 0,
            (None, false) => usable.len() - 1,
            (Some(at), true) => (at + 1) % usable.len(),
            (Some(at), false) => (at + usable.len() - 1) % usable.len(),
        };
        self.picked = Some(usable[next].clone());
        cx.notify();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "escape" => self.cancel(window, cx),
            "enter" if !event.is_held => self.go(cx),
            "down" => self.step(true, cx),
            "up" => self.step(false, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn row(&self, index: usize, row: &MoveCoordinatorRow, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let picked = self
            .target()
            .is_some_and(|target| target.machine_id == row.machine_id);
        let machine_id = row.machine_id.clone();
        h_flex()
            .id(("move-coordinator-row", index))
            .role(gpui::Role::RadioButton)
            .aria_label(SharedString::from(row.name.clone()))
            .aria_toggled(a11y_toggled(picked))
            .w_full()
            .min_h(px(54.0))
            .px(px(14.0))
            .py(px(8.0))
            .gap(px(12.0))
            .items_center()
            .when(index > 0, |v| v.border_t_1().border_color(hsla(p.hairline)))
            .when(!row.usable, |v| v.opacity(0.6))
            .when(row.usable && !self.state.busy, |v| {
                v.cursor_pointer()
                    .hover(|v| v.bg(hsla(p.raised)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.picked = Some(machine_id.clone());
                        cx.notify();
                    }))
            })
            .child(
                div()
                    .flex_none()
                    .size(px(16.0))
                    .rounded_full()
                    .when(picked, |dot| {
                        dot.border_4().border_color(hsla(p.foreground))
                    })
                    .when(!picked, |dot| {
                        dot.border_1()
                            .border_color(hsla(css_mix(p.foreground, 0.35, p.surface)))
                    }),
            )
            .child(
                row.icon
                    .element_in(16.0, 1.0, hsla(p.muted), MODAL_MONO_FONT),
            )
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
                            .text_color(hsla(p.muted))
                            .child(row.line.clone()),
                    ),
            )
            .into_any_element()
    }

    /// "Moves" or "Stays here", with what does.
    fn fact(&self, label: &'static str, what: String) -> AnyElement {
        let p = self.palette;
        h_flex()
            .w_full()
            .items_start()
            .gap(px(16.0))
            .text_size(px(13.0))
            .line_height(px(18.0))
            .child(div().flex_none().w(px(76.0)).child(tr_text(label)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_color(hsla(p.muted))
                    .child(what),
            )
            .into_any_element()
    }
}

impl Render for GpuiMoveCoordinatorModalWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let rows: Vec<AnyElement> = (self.state.rows.iter().enumerate())
            .map(|(index, row)| self.row(index, row, cx))
            .collect();
        let list = v_flex()
            .id("move-coordinator-rows")
            .role(gpui::Role::RadioGroup)
            .aria_label("Computer")
            .w_full()
            .max_h(px(LIST_MAX_HEIGHT))
            .overflow_y_scroll()
            .rounded(px(MODAL_RADIUS_SECTION))
            .border_1()
            .border_color(hsla(p.hairline))
            .children(rows);
        let mut body = v_flex().w_full().gap(px(14.0));
        body = if self.state.rows.is_empty() {
            body.child(modal_hint(&p, "There is no other computer yet."))
        } else {
            body.child(list)
        };
        body = body.child(
            v_flex()
                .w_full()
                .gap(px(8.0))
                .child(self.fact("Moves", self.state.moves.clone()))
                .child(self.fact("Stays here", self.state.stays.clone())),
        );
        if let Some(stops) = self.state.stops.clone() {
            body = body.child(modal_hint(&p, stops));
        }
        if let Some(error) = self.state.error.clone() {
            body = body.child(modal_error(&p, error));
        }
        if let Some(line) = self.state.start_here.clone() {
            // Away from Move and Cancel, which the user may be about to press when this appears.
            body = body.child(
                v_flex()
                    .w_full()
                    .items_start()
                    .gap(px(8.0))
                    .child(modal_hint(&p, line))
                    .child(modal_action_button(
                        &p,
                        "move-coordinator-start-here",
                        "Start it here",
                        None,
                        ModalButtonTone::Neutral,
                        false,
                        |this: &mut Self, _, cx| this.start_here(cx),
                        cx,
                    )),
            );
        }
        let go = match (self.state.busy, self.state.stops.is_some()) {
            (true, _) => "Moving…",
            (false, true) => "Stop and move",
            (false, false) => "Move",
        };
        let footer = modal_footer(vec![
            modal_action_button(
                &p,
                "move-coordinator-cancel",
                if self.state.busy { "Close" } else { "Cancel" },
                None,
                ModalButtonTone::Neutral,
                false,
                |this: &mut Self, window, cx| this.cancel(window, cx),
                cx,
            ),
            modal_action_button(
                &p,
                "move-coordinator-go",
                go,
                None,
                ModalButtonTone::Primary,
                self.state.busy || self.state.start_here.is_some() || self.target().is_none(),
                |this: &mut Self, _, cx| this.go(cx),
                cx,
            ),
        ]);
        let title = ghostex_i18n::tr_args("Move {name} to", &[("name", &self.state.coordinator)]);
        modal_shell(
            &p,
            "ghostex-gpui-move-coordinator-modal",
            &self.focus_handle,
            &self.fit,
            Self::on_key_down,
            vec![
                modal_header(&p, title, None::<SharedString>),
                body.into_any_element(),
            ],
            footer,
            None,
            cx,
        )
    }
}

impl ModalCornerClose for GpuiMoveCoordinatorModalWindow {
    fn close_from_corner(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel(window, cx);
    }
}
