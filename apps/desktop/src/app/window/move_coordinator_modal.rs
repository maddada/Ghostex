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
//!
//! CDXC:Coordinators 2026-12-30 DECISION:
//! User, on the page with this window (Q3690): "I want you to add a checkpoint checkbox here that
//! says "Move all workers to the other machine," and it just moves them". Off until ticked. Each
//! worker has a tick of its own then, says which of its background commands end, and one that can't
//! go says why instead.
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
/// And the one of the workers above about six.
const CREW_MAX_HEIGHT: f32 = 230.0;
const CHECK_ICON: &str = "modals/settings/check.svg";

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

/// One open worker of the coordinator on the computer it leaves.
#[derive(Clone)]
pub(crate) struct MoveCoordinatorWorker {
    pub(crate) id: String,
    pub(crate) title: String,
    /// What ends with its move, or why it stays.
    pub(crate) line: Option<String>,
    pub(crate) can_go: bool,
    pub(crate) ticked: bool,
}

/// "Move all workers to Studio PC".
#[derive(Clone, Default)]
pub(crate) struct MoveCoordinatorCrew {
    pub(crate) on: bool,
    /// The computers are being asked which workers can go.
    pub(crate) looking: bool,
    /// Why nobody knows, such as a lost connection.
    pub(crate) error: Option<String>,
    pub(crate) workers: Vec<MoveCoordinatorWorker>,
}

#[derive(Clone, Default)]
pub(crate) struct MoveCoordinatorState {
    pub(crate) coordinator: String,
    pub(crate) rows: Vec<MoveCoordinatorRow>,
    pub(crate) moves: String,
    pub(crate) stays: String,
    /// None when it has no open worker on the computer it leaves.
    pub(crate) crew: Option<MoveCoordinatorCrew>,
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
    /// The computer that is picked now, and whether the workers go along.
    Crew {
        machine_id: Option<String>,
        on: bool,
    },
    Worker {
        id: String,
        goes: bool,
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
        if self.state.busy || self.state.start_here.is_some() || self.waits_for_crew() {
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

    /// Its list isn't there yet, so nobody has seen who goes.
    fn waits_for_crew(&self) -> bool {
        (self.state.crew.as_ref()).is_some_and(|crew| crew.on && crew.looking)
    }

    /// Tells the host which computer is picked and whether the workers go along: who can go depends
    /// on both.
    fn say_crew(&mut self, on: bool, cx: &mut Context<Self>) {
        let machine_id = self.target().map(|row| row.machine_id.clone());
        (self.host)(MoveCoordinatorCommand::Crew { machine_id, on }, cx);
        cx.notify();
    }

    fn pick(&mut self, machine_id: String, cx: &mut Context<Self>) {
        self.picked = Some(machine_id);
        if let Some(on) = self.state.crew.as_ref().map(|crew| crew.on) {
            self.say_crew(on, cx);
        }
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
        let next = usable[next].clone();
        self.pick(next, cx);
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
                        this.pick(machine_id.clone(), cx);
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

    /// As in "Also send the crash report" (go_back_modal.rs).
    fn tick(&self, checked: bool) -> AnyElement {
        let p = self.palette;
        let (fill, check) = match p.light {
            true => (gpui::rgb(0x5c5c5c), gpui::rgb(0xffffff)),
            false => (p.primary, p.primary_foreground),
        };
        div()
            .flex_none()
            .size(px(16.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(5.0))
            .border_1()
            .border_color(hsla(if checked { fill } else { p.hairline }))
            .when(checked, |this| {
                this.bg(hsla(fill))
                    .child(modal_icon(CHECK_ICON, 13.0, check))
            })
            .into_any_element()
    }

    fn worker(
        &self,
        index: usize,
        worker: &MoveCoordinatorWorker,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = self.palette;
        let (id, goes) = (worker.id.clone(), !worker.ticked);
        h_flex()
            .id(("move-coordinator-worker", index))
            .w_full()
            .min_h(px(36.0))
            .px(px(14.0))
            .py(px(6.0))
            .gap(px(12.0))
            .items_center()
            .when(index > 0, |v| v.border_t_1().border_color(hsla(p.hairline)))
            .when(worker.can_go, |v| {
                v.role(gpui::Role::CheckBox)
                    .aria_label(SharedString::from(worker.title.clone()))
                    .aria_toggled(a11y_toggled(worker.ticked))
            })
            .when(worker.can_go && !self.state.busy, |v| {
                v.cursor_pointer()
                    .hover(|v| v.bg(hsla(p.raised)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let id = id.clone();
                        (this.host)(MoveCoordinatorCommand::Worker { id, goes }, cx);
                    }))
            })
            .child(match worker.can_go {
                true => self.tick(worker.ticked),
                false => div().flex_none().size(px(16.0)).into_any_element(),
            })
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(13.0))
                    .line_height(px(18.0))
                    .child(
                        div()
                            .truncate()
                            .when(!worker.can_go, |v| v.text_color(hsla(p.muted)))
                            .child(SharedString::from(worker.title.clone())),
                    )
                    .children(worker.line.clone().map(|line| {
                        div()
                            .text_size(px(12.5))
                            .line_height(px(17.0))
                            .text_color(hsla(p.muted))
                            .child(line)
                    })),
            )
            .into_any_element()
    }

    fn crew(&self, crew: &MoveCoordinatorCrew, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let on = crew.on;
        let label = match self.target() {
            Some(row) => {
                ghostex_i18n::tr_args("Move all workers to {computer}", &[("computer", &row.name)])
            }
            None => ghostex_i18n::tr("Move all workers to the other computer").to_string(),
        };
        let mut whole = v_flex().w_full().gap(px(10.0)).child(
            h_flex()
                .id("move-coordinator-crew")
                .role(gpui::Role::CheckBox)
                .aria_label(SharedString::from(label.clone()))
                .aria_toggled(a11y_toggled(on))
                .gap(px(8.0))
                .items_center()
                .when(!self.state.busy, |v| {
                    v.cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| this.say_crew(!on, cx)))
                })
                .child(self.tick(on))
                .child(div().text_size(px(13.0)).line_height(px(20.0)).child(label)),
        );
        if !on {
            return whole.into_any_element();
        }
        whole = whole.child(modal_hint(
            &p,
            "Running workers stop, go on there and are told. Their background commands end.",
        ));
        if let Some(error) = crew.error.clone() {
            return whole.child(modal_error(&p, error)).into_any_element();
        }
        if crew.looking {
            return whole
                .child(modal_hint(&p, "Checking which workers can go…"))
                .into_any_element();
        }
        let workers: Vec<AnyElement> = (crew.workers.iter().enumerate())
            .map(|(index, worker)| self.worker(index, worker, cx))
            .collect();
        whole
            .child(
                v_flex()
                    .id("move-coordinator-workers")
                    .w_full()
                    .max_h(px(CREW_MAX_HEIGHT))
                    .overflow_y_scroll()
                    .rounded(px(MODAL_RADIUS_SECTION))
                    .border_1()
                    .border_color(hsla(p.hairline))
                    .children(workers),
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
        if let Some(crew) = self.state.crew.clone() {
            body = body.child(self.crew(&crew, cx));
        }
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
                self.state.busy
                    || self.state.start_here.is_some()
                    || self.waits_for_crew()
                    || self.target().is_none(),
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
