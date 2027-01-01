//! Allow and Allow all: one permission after the other. Each step opens the right list in System
//! Settings with the drag-in card beside it, or shows macOS's own question where it has one, and
//! goes on by itself the moment macOS says yes.
//!
//! CDXC:MacPermissions 2026-12-24 WHY: macOS lets no app switch a permission on, so a step ends
//! only when a fresh check says it is on (read.rs), or when the user presses Skip or Back to
//! Ghostex. After the switch macOS asks to quit Ghostex over its own window, and opening the next
//! list under that question does nothing, so the walk waits for the question to go. The user may
//! also choose Quit & Reopen there: what is left is written down before every step (kept.rs), and
//! the next start goes on with it.

use std::cell::Cell;
use std::time::{Duration, Instant};

use ghostex_gx_protocol::mac_permissions::{MacPermissionId, MacPermissionState};
use gpui::AsyncApp;

use super::native::{self, Card, CardAnswer};
use super::read::{ListStep, RowReading, has_remote_desktop_switch};
use super::{STATE, WalkStep, kept, read_rows};
use crate::GhostexGpuiApp;
use crate::app::helpers::{
    GPUI_MACOS_ACCESSIBILITY_PREFERENCES_URL, gpui_request_macos_notification_permission,
};
use crate::app::os_integration::permission_guide::gpui_permission_guide_is_open;

const CHECK_EVERY: Duration = Duration::from_millis(1200);
const PRESS_EVERY: Duration = Duration::from_millis(200);
/// A step nobody does is given up after this, so its card never stays up for a day.
const STEP_LIMIT: Duration = Duration::from_secs(10 * 60);
/// How long the green tick shows before the next list opens.
const DONE_PAUSE: Duration = Duration::from_millis(1500);
/// How long macOS's question about quitting Ghostex may stay up before the walk goes on anyway.
const QUESTION_LIMIT: Duration = Duration::from_secs(90);

/// SpaceO asks macOS first, for up to half a minute, and then its tag opens.
const TAG_OPENS_WITHIN: Duration = Duration::from_secs(40);

/// Where it was started, which is where it ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WalkFrom {
    Page,
    /// The notice about one permission, outside Settings.
    Notice(MacPermissionId),
}

/// How one step ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StepEnd {
    Allowed,
    Skipped,
    /// Back to Ghostex, or System Settings was closed: the rest is not asked for.
    Stopped,
    /// Another Allow took over.
    Replaced,
}

thread_local! {
    static GENERATION: Cell<u64> = const { Cell::new(0) };
}

fn is_current(generation: u64) -> bool {
    GENERATION.with(Cell::get) == generation
}

impl GhostexGpuiApp {
    /// Walks through `ids`. A second press while one runs starts over with the new ones.
    pub(crate) fn allow_mac_permissions(
        &mut self,
        ids: Vec<MacPermissionId>,
        from: WalkFrom,
        cx: &mut gpui::Context<Self>,
    ) {
        if !cfg!(target_os = "macos") || ids.is_empty() {
            return;
        }
        let generation = GENERATION.with(|value| {
            value.set(value.get() + 1);
            value.get()
        });
        crate::app::remote_screen_state::stop_remote_screen_guide();
        cx.spawn(async move |this, cx| {
            let mut last = StepEnd::Stopped;
            for (index, id) in ids.iter().enumerate() {
                let notice = match from {
                    WalkFrom::Notice(id) => Some(id),
                    WalkFrom::Page => None,
                };
                if id.held_by_ghostex() {
                    kept::plan_resume(&ids[index + 1..], notice);
                }
                let step = WalkStep {
                    id: *id,
                    step: index + 1,
                    steps: ids.len(),
                };
                let shown = this.update(cx, |app, cx| {
                    STATE.with(|state| state.borrow_mut().walk = Some(step));
                    app.publish_mac_permissions(cx);
                });
                if shown.is_err() {
                    return;
                }
                last = walk_step(&this, step, generation, cx).await;
                match last {
                    StepEnd::Allowed | StepEnd::Skipped => {}
                    StepEnd::Stopped => break,
                    StepEnd::Replaced => return,
                }
            }
            let remote_desktop = last == StepEnd::Allowed
                && ids.last() == Some(&MacPermissionId::RemoteScreen)
                && cx
                    .background_executor()
                    .spawn(async { has_remote_desktop_switch() })
                    .await;
            if !is_current(generation) {
                return;
            }
            let _ = this.update(cx, |app, cx| {
                native::close_card();
                kept::drop_resume();
                STATE.with(|state| state.borrow_mut().walk = None);
                if remote_desktop {
                    crate::app::remote_screen_state::show_remote_desktop_check(cx);
                }
                app.mac_permissions_walked(ids.len() > 1, last == StepEnd::Allowed, from, cx);
            });
        })
        .detach();
    }

    /// Stop on the page: the rest is not asked for.
    pub(super) fn stop_mac_permissions_walk(&mut self, cx: &mut gpui::Context<Self>) {
        GENERATION.with(|value| value.set(value.get() + 1));
        native::close_card();
        kept::drop_resume();
        STATE.with(|state| state.borrow_mut().walk = None);
        self.publish_mac_permissions(cx);
    }

    /// The walk is over: back to where it began, and one restart when macOS only gives Ghostex a
    /// permission at its next start.
    fn mac_permissions_walked(
        &mut self,
        several: bool,
        allowed: bool,
        from: WalkFrom,
        cx: &mut gpui::Context<Self>,
    ) {
        crate::app::window_activation::bring_ghostex_forward_for_user(cx, "macPermissions");
        let needs_restart = STATE.with(|state| {
            state
                .borrow()
                .now
                .as_ref()
                .is_some_and(|now| now.ghostex_needs_restart())
        });
        match from {
            WalkFrom::Page if several && needs_restart => {
                self.restart_for_mac_permissions(None, cx);
            }
            WalkFrom::Page => self.publish_mac_permissions(cx),
            WalkFrom::Notice(id) if allowed => self.tell_mac_permission_allowed(id, cx),
            WalkFrom::Notice(_) => {}
        }
    }
}

/// One permission, from its first check until macOS allows it or the user moves on.
async fn walk_step(
    this: &gpui::WeakEntity<GhostexGpuiApp>,
    step: WalkStep,
    generation: u64,
    cx: &mut AsyncApp,
) -> StepEnd {
    let started = Instant::now();
    let mut shown: Option<ListStep> = None;
    let mut asked = false;
    loop {
        let reading = match read_rows(this, vec![step.id], cx).await {
            Some(readings) => readings.into_iter().next(),
            None => return StepEnd::Replaced,
        };
        if !is_current(generation) {
            return StepEnd::Replaced;
        }
        // Turned off or uninstalled while its card was up.
        let Some(reading) = reading else {
            return StepEnd::Skipped;
        };
        match what_next(&reading, asked) {
            Next::Done => {
                if let Some(shown) = &shown {
                    show_done(shown, &reading, step, cx).await;
                }
                restart_its_tool(this, &reading, cx);
                return if is_current(generation) {
                    StepEnd::Allowed
                } else {
                    StepEnd::Replaced
                };
            }
            Next::Ask => {
                asked = true;
                ask(step.id, cx).await;
                continue;
            }
            // The user just told macOS no; asking them for the switch right away would nag.
            Next::GiveUp => return StepEnd::Skipped,
            // SpaceO has its own drag-in tag (CDXC:OsIntegration 2026-10-14 in
            // os_integration/permission_guide/window.rs), which also restarts it.
            Next::Card(next) if step.id == MacPermissionId::Spaceo => {
                return walk_spaceo(this, &next, step, generation, cx).await;
            }
            Next::Card(next) => {
                if shown.as_ref() != Some(&next) {
                    let another_list = shown.as_ref().is_none_or(|shown| shown.url != next.url);
                    let opened = this.update(cx, |app, cx| {
                        if another_list {
                            app.open_gpui_macos_system_settings_url(
                                next.url,
                                "allowMacPermission",
                                cx,
                            );
                        }
                        native::show_card(&card(&next, step, None));
                    });
                    if opened.is_err() {
                        return StepEnd::Replaced;
                    }
                    shown = Some(next);
                }
            }
            Next::Wait => {}
        }
        if started.elapsed() >= STEP_LIMIT {
            return StepEnd::Stopped;
        }
        let checked = Instant::now();
        while checked.elapsed() < CHECK_EVERY {
            cx.background_executor().timer(PRESS_EVERY).await;
            if !is_current(generation) {
                return StepEnd::Replaced;
            }
            if shown.is_some() {
                match native::card_answer() {
                    CardAnswer::Waiting => {}
                    CardAnswer::Skip => return StepEnd::Skipped,
                    CardAnswer::Back | CardAnswer::Gone => return StepEnd::Stopped,
                }
            }
        }
    }
}

/// SpaceO's step: its tag goes through both lists by itself and closes when SpaceO is ready.
async fn walk_spaceo(
    this: &gpui::WeakEntity<GhostexGpuiApp>,
    next: &ListStep,
    step: WalkStep,
    generation: u64,
    cx: &mut AsyncApp,
) -> StepEnd {
    let permission = if next.url == GPUI_MACOS_ACCESSIBILITY_PREFERENCES_URL {
        "accessibility"
    } else {
        "screenRecording"
    };
    let asked = this.update(cx, |app, cx| {
        app.ask_macos_for_gpui_spaceo(permission, cx);
    });
    if asked.is_err() {
        return StepEnd::Replaced;
    }
    let started = Instant::now();
    let mut opened = false;
    loop {
        cx.background_executor().timer(PRESS_EVERY).await;
        if !is_current(generation) {
            return StepEnd::Replaced;
        }
        let open = gpui_permission_guide_is_open();
        opened |= open;
        if opened && !native::system_settings_runs() {
            return StepEnd::Stopped;
        }
        let waited = started.elapsed();
        if (opened && !open) || waited >= STEP_LIMIT || (!opened && waited >= TAG_OPENS_WITHIN) {
            break;
        }
    }
    let state = read_rows(this, vec![step.id], cx)
        .await
        .and_then(|readings| readings.first().map(|reading| reading.row.state));
    match state {
        Some(MacPermissionState::Allowed | MacPermissionState::NeedsRestart) => StepEnd::Allowed,
        _ => StepEnd::Skipped,
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Next {
    Done,
    /// macOS has a question of its own for it, and has not asked yet.
    Ask,
    Card(ListStep),
    GiveUp,
    /// The check failed; try again.
    Wait,
}

fn what_next(reading: &RowReading, asked: bool) -> Next {
    match (reading.row.state, &reading.step) {
        (MacPermissionState::Allowed | MacPermissionState::NeedsRestart, _) => Next::Done,
        (MacPermissionState::Unknown, _) => Next::Wait,
        (_, _) if asked => Next::GiveUp,
        (_, Some(step)) => Next::Card(step.clone()),
        (_, None) => Next::Ask,
    }
}

/// Shows macOS's own question and waits for its answer.
async fn ask(id: MacPermissionId, cx: &mut AsyncApp) {
    cx.background_executor()
        .spawn(async move {
            match id {
                MacPermissionId::Microphone => native::ask_microphone(),
                MacPermissionId::Notifications => {
                    gpui_request_macos_notification_permission();
                }
                _ => {}
            }
        })
        .await;
}

fn card<'a>(shown: &'a ListStep, step: WalkStep, done: Option<(&'a str, &'a str)>) -> Card<'a> {
    let (title, body) = done.unwrap_or((shown.title.as_str(), shown.body));
    Card {
        bundle: &shown.bundle,
        title,
        body,
        drag: shown.drag && done.is_none(),
        done: done.is_some(),
        step: (step.step, step.steps),
    }
}

/// The words of the green tick. macOS asks to quit Ghostex when Ghostex itself got something.
fn done_words(reading: &RowReading, steps: usize) -> (String, &'static str) {
    let id = reading.row.id;
    let title = format!("{} is on", id.title());
    let body = match (id.held_by_ghostex(), steps) {
        (true, 1) => "If macOS asks, choose Quit & Reopen. Your agents keep working.",
        (true, _) => "If macOS asks, choose Later. Ghostex restarts once, at the end.",
        (false, _) => "That's all for this one.",
    };
    (title, body)
}

async fn show_done(shown: &ListStep, reading: &RowReading, step: WalkStep, cx: &mut AsyncApp) {
    let (title, body) = done_words(reading, step.steps);
    native::show_card(&card(shown, step, Some((&title, body))));
    let landed = Instant::now();
    loop {
        cx.background_executor().timer(PRESS_EVERY).await;
        let answered = native::card_answer() != CardAnswer::Waiting;
        let asking = native::system_settings_asks() && landed.elapsed() < QUESTION_LIMIT;
        if answered || (landed.elapsed() >= DONE_PAUSE && !asking) {
            return;
        }
    }
}

/// A tool that started before it was allowed picks it up by restarting, which the user just asked
/// for by allowing it. SpaceO waits for the agents using it (helpers/os_cli/tool_permissions.rs).
fn restart_its_tool(
    this: &gpui::WeakEntity<GhostexGpuiApp>,
    reading: &RowReading,
    cx: &mut AsyncApp,
) {
    if reading.row.state != MacPermissionState::NeedsRestart {
        return;
    }
    let _ = this.update(cx, |app, cx| match reading.row.id {
        MacPermissionId::ComputerUse => app.restart_gpui_cua_driver(cx),
        MacPermissionId::Spaceo => app.restart_gpui_spaceo(cx),
        _ => {}
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use ghostex_gx_protocol::mac_permissions::MacPermissionRow;

    fn reading(id: MacPermissionId, state: MacPermissionState, listed: bool) -> RowReading {
        RowReading {
            row: MacPermissionRow {
                id,
                state,
                refused: listed,
            },
            step: listed.then(|| ListStep {
                url: "x-apple.systempreferences:list",
                bundle: "/Applications/Ghostex.app".into(),
                title: "Drag Ghostex into the list".to_string(),
                body: "macOS switches it on.",
                drag: true,
            }),
        }
    }

    #[test]
    fn macos_is_asked_once_and_a_no_is_taken() {
        use MacPermissionState::*;
        let microphone = MacPermissionId::Microphone;
        assert_eq!(
            what_next(&reading(microphone, NotAllowed, false), false),
            Next::Ask
        );
        assert_eq!(
            what_next(&reading(microphone, NotAllowed, true), true),
            Next::GiveUp
        );
        assert_eq!(
            what_next(&reading(microphone, Allowed, false), true),
            Next::Done
        );
        assert!(matches!(
            what_next(&reading(microphone, NotAllowed, true), false),
            Next::Card(_)
        ));
    }

    #[test]
    fn a_failed_check_waits_instead_of_ending_the_step() {
        let screenshots = MacPermissionId::Screenshots;
        assert_eq!(
            what_next(
                &reading(screenshots, MacPermissionState::Unknown, false),
                false
            ),
            Next::Wait
        );
        assert_eq!(
            what_next(
                &reading(screenshots, MacPermissionState::NeedsRestart, false),
                false
            ),
            Next::Done
        );
    }

    #[test]
    fn the_tick_says_later_only_while_ghostex_restarts_at_the_end() {
        let on = |id| reading(id, MacPermissionState::NeedsRestart, false);
        assert!(
            done_words(&on(MacPermissionId::Screenshots), 3)
                .1
                .contains("choose Later")
        );
        assert!(
            done_words(&on(MacPermissionId::Screenshots), 1)
                .1
                .contains("Quit & Reopen")
        );
        assert!(
            !done_words(&on(MacPermissionId::RemoteScreen), 3)
                .1
                .contains("macOS")
        );
    }
}
