//! The Snooze until window: the Snooze submenu's Pick a time… row opens it, and Snooze snoozes the
//! chat until the date and time picked there, like a preset.
//!
//! CDXC:Sessions 2026-12-03 DECISION:
//! User (28 Nov chat features page, Q5401; "Build now" on 3 Dec): "Snooze gets a Custom row with a
//! small date and time picker." The window holds the app's date picker and a time field, as Session
//! Automations' Specific time does (window/delayed_send_modal.rs), and says when the chat wakes
//! (options page Q5886, user's pick: "date and time"). It opens on tomorrow at 09:00, the Tomorrow preset's time,
//! and refuses a time that has passed (gxserver refuses one too, session_lifecycle/actions.rs).
//! SEE-ALSO: apps/desktop/src/app/snooze_until_modal_lifecycle.rs (open, the `snoozeSession` call),
//! packages/gx-core/src/sidebar_menu/session.rs (the row).
use super::native_modal_kit::*;
use chrono::{Datelike as _, Local, NaiveTime, TimeZone as _};
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _,
    IntoElement, KeyDownEvent, ParentElement as _, Render, Styled as _, Subscription, Window, div,
    px,
};
use gpui_component::date_picker::{DatePicker, DatePickerEvent, DatePickerState};
use gpui_component::input::{Enter, Escape, InputEvent, InputState};
use gpui_component::{h_flex, v_flex};
use std::rc::Rc;

pub(crate) const SNOOZE_UNTIL_MODAL_WIDTH: f32 = 440.0;
pub(crate) const SNOOZE_UNTIL_MODAL_INITIAL_HEIGHT: f32 = 260.0;

const TITLE: &str = "Snooze until";
const CANCEL: &str = "Cancel";
const SNOOZE: &str = "Snooze";
/// The Tomorrow preset's hour (gx-core sidebar_actions/snooze.rs `MORNING_WAKE_HOUR_MS`).
const MORNING: (u32, u32) = (9, 0);

pub(crate) enum SnoozeUntilModalCommand {
    /// Snooze until this instant, in milliseconds since 1970.
    Snooze {
        wake_ms: i64,
    },
    Cancel,
}

pub(crate) type SnoozeUntilModalHost = Rc<dyn Fn(SnoozeUntilModalCommand, &mut App)>;

pub(crate) struct SnoozeUntilModalConfig {
    pub(crate) session_title: Option<String>,
    pub(crate) palette: ModalPalette,
}

pub(crate) struct GpuiSnoozeUntilModalWindow {
    host: SnoozeUntilModalHost,
    palette: ModalPalette,
    session_title: Option<String>,
    date: Entity<DatePickerState>,
    time: Entity<InputState>,
    fit: ModalFit,
    focus_handle: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl GpuiSnoozeUntilModalWindow {
    pub(crate) fn new(
        config: SnoozeUntilModalConfig,
        host: SnoozeUntilModalHost,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let tomorrow = Local::now()
            .date_naive()
            .succ_opt()
            .unwrap_or_else(|| Local::now().date_naive());
        let date = cx.new(|cx| DatePickerState::new(window, cx).date_format("%a %-d %b %Y"));
        date.update(cx, |picker, cx| picker.set_date(tomorrow, window, cx));
        let time = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("HH:MM")
                .default_value(format!("{:02}:{:02}", MORNING.0, MORNING.1))
        });
        time.update(cx, |input, cx| input.focus(window, cx));
        let subscriptions = vec![
            cx.subscribe(&date, |_, _, _: &DatePickerEvent, cx| cx.notify()),
            cx.subscribe(&time, |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            }),
        ];
        Self {
            host,
            palette: config.palette,
            session_title: config.session_title,
            date,
            time,
            fit: ModalFit::fixed(),
            focus_handle: cx.focus_handle(),
            _subscriptions: subscriptions,
        }
    }

    /// The picked instant, while it is a real local time in the future.
    fn wake(&self, cx: &App) -> Option<chrono::DateTime<Local>> {
        let date = self.date.read(cx).date().start()?;
        let time = NaiveTime::parse_from_str(self.time.read(cx).value().trim(), "%H:%M").ok()?;
        let wake = Local.from_local_datetime(&date.and_time(time)).earliest()?;
        (wake > Local::now()).then_some(wake)
    }

    /// "Wakes Monday 7 December at 09:00", or what is wrong with the time.
    fn wake_line(&self, cx: &App) -> String {
        match self.wake(cx) {
            Some(wake) => {
                let today = Local::now().date_naive();
                let day = match (wake.date_naive() - today).num_days() {
                    0 => "today".to_string(),
                    1 => "tomorrow".to_string(),
                    _ if wake.year() == today.year() => wake.format("%A %-d %B").to_string(),
                    _ => wake.format("%A %-d %B %Y").to_string(),
                };
                format!("Wakes {day} at {}", wake.format("%H:%M"))
            }
            None => "Pick a date and a time (24-hour) that hasn't passed.".to_string(),
        }
    }

    fn close_window_and_send(
        &mut self,
        command: SnoozeUntilModalCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.remove_window();
        (self.host)(command, cx);
    }

    fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_window_and_send(SnoozeUntilModalCommand::Cancel, window, cx);
    }

    fn snooze(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(wake) = self.wake(cx) else {
            return;
        };
        let wake_ms = wake.timestamp_millis();
        self.close_window_and_send(SnoozeUntilModalCommand::Snooze { wake_ms }, window, cx);
    }

    fn on_enter_action(&mut self, _: &Enter, window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        self.snooze(window, cx);
    }

    fn on_escape_action(&mut self, _: &Escape, window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        self.cancel(window, cx);
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "escape" => self.cancel(window, cx),
            "enter" if !event.is_held => self.snooze(window, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn render_body(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let valid = self.wake(cx).is_some();
        v_flex()
            .w_full()
            .gap(px(12.0))
            .child(
                h_flex()
                    .w_full()
                    .gap(px(10.0))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(px(8.0))
                            .child(modal_section_title(&p, "Date"))
                            .child(DatePicker::new(&self.date)),
                    )
                    .child(
                        v_flex()
                            .w(px(120.0))
                            .flex_shrink_0()
                            .gap(px(8.0))
                            .child(modal_section_title(&p, "Time"))
                            .child(modal_text_input(&p, &self.time, false, window, cx)),
                    ),
            )
            .child(
                div()
                    .text_size(px(14.0))
                    .line_height(px(21.0))
                    .text_color(hsla(if valid { p.muted } else { p.foreground }))
                    .child(self.wake_line(cx)),
            )
            .into_any_element()
    }

    fn render_footer(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let cancel = modal_action_button(
            &p,
            "snooze-until-cancel",
            CANCEL,
            None,
            ModalButtonTone::Neutral,
            false,
            |this, window, cx| this.cancel(window, cx),
            cx,
        );
        let snooze = modal_action_button(
            &p,
            "snooze-until-snooze",
            SNOOZE,
            None,
            ModalButtonTone::Neutral,
            self.wake(cx).is_none(),
            |this, window, cx| this.snooze(window, cx),
            cx,
        );
        modal_footer(vec![cancel, snooze])
    }
}

impl Render for GpuiSnoozeUntilModalWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let description = self
            .session_title
            .as_deref()
            .map(|title| format!("\u{201c}{title}\u{201d} leaves the list until then."));
        let content = vec![
            modal_header(&p, TITLE, description),
            self.render_body(window, cx),
        ];
        let footer = self.render_footer(cx);
        modal_shell(
            &p,
            "ghostex-gpui-snooze-until-modal",
            &self.focus_handle,
            &self.fit,
            Self::on_key_down,
            content,
            footer,
            None,
            cx,
        )
        .capture_action(cx.listener(Self::on_enter_action))
        .capture_action(cx.listener(Self::on_escape_action))
    }
}

impl ModalCornerClose for GpuiSnoozeUntilModalWindow {
    fn close_from_corner(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel(window, cx);
    }
}
