//! The Automate page's Reminders tab: the reminders agents set for themselves with `ghostex
//! reminder add`, who set each one, when it fires, and Cancel while it waits.
//! SEE-ALSO: server/src/automations/reminders.rs (where they live and fire),
//! apps/mobile/app/src/screens/AutomationsScreen.tsx (the phone's list).

use super::model::AutomationReminder;
use super::requests::AutomateRequest;
use super::style::{AutomatePalette, ICON_CLOCK, empty_state, group_card, icon, secondary_button};
use super::view::NativeAutomateView;
use chrono::{DateTime, Local};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use gpui_component::{h_flex, v_flex};

/// "Dec 10, 9:00 AM" in this computer's time zone, with the year when it is not this year's.
fn local_time(value: &str) -> String {
    let Ok(at) = DateTime::parse_from_rfc3339(value) else {
        return value.to_string();
    };
    let at = at.with_timezone(&Local);
    if at.format("%Y").to_string() == Local::now().format("%Y").to_string() {
        crate::app::helpers::clock::moment(&at, "%b %-d, {time}")
    } else {
        crate::app::helpers::clock::moment(&at, "%b %-d %Y, {time}")
    }
}

/// The line under a reminder's message: who set it and when it fires, or what became of it.
fn reminder_status_line(reminder: &AutomationReminder) -> String {
    let set_by = if reminder.set_by.trim().is_empty() {
        "an agent".to_string()
    } else {
        reminder.set_by.trim().to_string()
    };
    let fired = reminder
        .fired_at
        .as_deref()
        .map(local_time)
        .unwrap_or_default();
    match reminder.status.as_str() {
        "pending" => format!("Set by {set_by} · Fires {}", local_time(&reminder.due_at)),
        "sent" => format!("Set by {set_by} · Sent {fired}"),
        "cancelled" => format!("Set by {set_by} · Cancelled {fired}"),
        _ => format!(
            "Set by {set_by} · Didn't arrive: {}",
            reminder
                .error_message
                .as_deref()
                .unwrap_or("the session could not be reached.")
        ),
    }
}

impl NativeAutomateView {
    pub(crate) fn cancel_reminder(
        &mut self,
        reminder: &AutomationReminder,
        cx: &mut Context<Self>,
    ) {
        let project_id = self.target_project_id(Some(reminder.project_id.as_str()));
        self.mutate_with_notice(
            AutomateRequest::CancelReminder {
                reminder_id: reminder.id.clone(),
                project_id,
            },
            cx,
        );
    }

    pub(crate) fn render_reminders_tab(
        &self,
        p: &AutomatePalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(state) = self.state.as_ref() else {
            return div().into_any_element();
        };
        if state.reminders.is_empty() {
            return empty_state(
                p,
                ICON_CLOCK,
                "No reminders",
                "Agents set reminders for themselves; each one shows here until it fires.",
                None,
            );
        }
        let rows = state
            .reminders
            .iter()
            .enumerate()
            .map(|(index, reminder)| self.render_reminder_row(p, index, reminder, cx))
            .collect::<Vec<_>>();
        v_flex()
            .id("automate-reminders")
            .size_full()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.list_scroll)
            .p(px(16.0))
            .child(group_card(p, rows))
            .into_any_element()
    }

    fn render_reminder_row(
        &self,
        p: &AutomatePalette,
        index: usize,
        reminder: &AutomationReminder,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let pending = reminder.is_pending();
        let failed = reminder.status == "failed";
        let busy = self.busy_id.as_deref() == Some(reminder.id.as_str());
        let status_color = if failed { p.danger } else { p.muted };
        let cancel = pending.then(|| {
            let target = reminder.clone();
            secondary_button(
                p,
                ("automate-reminder-cancel", index),
                None,
                "Cancel",
                move |this: &mut Self, _window, cx| this.cancel_reminder(&target, cx),
                cx,
            )
            .when(busy, |this| this.opacity(0.5))
            .into_any_element()
        });
        h_flex()
            .id(("automate-reminder", index))
            .w_full()
            .min_w_0()
            .gap(px(12.0))
            .px(px(16.0))
            .py(px(12.0))
            .items_center()
            .child(icon(
                ICON_CLOCK,
                16.0,
                if pending { p.accent } else { p.muted },
            ))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(4.0))
                    .child(
                        div()
                            .text_size(px(13.0))
                            .text_color(if pending {
                                p.foreground
                            } else {
                                p.foreground.opacity(0.7)
                            })
                            .line_clamp(3)
                            .child(crate::app::screenshot_mode::masked_string(
                                reminder.message.clone(),
                            )),
                    )
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(status_color)
                            .truncate()
                            // "Set by <session title>" and a failure's error (CDXC:ScreenshotMode).
                            .child(crate::app::screenshot_mode::masked_string(
                                match reminder.tag.trim() {
                                    "" => reminder_status_line(reminder),
                                    tag => format!("{tag} · {}", reminder_status_line(reminder)),
                                },
                            )),
                    ),
            )
            .children(cancel)
            .into_any_element()
    }
}
