//! Downgrade, the app's side: opens the window, sends its report, starts the agent that adds to
//! it, and runs what the user picked there (go_back/downgrade.rs does the work).
//!
//! CDXC:Updates 2026-12-30 WHY:
//! A downgrade starts in one place, `start_downgrade_picked`, and only the window's own Downgrade button reaches it. What's New and Settings > Updates open the window and nothing more, and its modal id is not one a page, an extension or an agent can open (`GpuiAppModalKind::Downgrade`), so none of them can move this computer to an older version.
//! SEE-ALSO: window/downgrade_modal/ (what it shows), downgrade_report/ (the report), whats_new_lifecycle.rs.

use crate::app::consts::*;
use crate::app::core::*;
use crate::app::downgrade_words::{failed, going, in_words, not_sent, version_row};
use crate::app::gx_store::{
    gx_rpc_with_timeout, read_preference_value, write_client_document_value,
};
use crate::app::model::app_modal_kind::*;
use crate::app::window::downgrade_modal::*;
use crate::app::window::{
    FEEDBACK_AGENT_PICK_STORAGE_KEY, FEEDBACK_GITHUB_USERNAME_STORAGE_KEY, FeedbackAgentPick,
};
use crate::downgrade_report::{Facts, Filed, cleaned, kept, payload};
use crate::go_back::THIS_VERSION;
use crate::go_back::downgrade::*;
use crate::prelude::*;
use futures::StreamExt as _;
use gpui::{AppContext as _, Context};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// The agent is only started here; its brief waits in its chat.
const AGENT_START_TIMEOUT: Duration = Duration::from_secs(60);
/// Lets the main window draw first.
const STORY_AFTER: Duration = Duration::from_millis(1500);
/// Another window (first-run setup, a crash report) goes first.
const STORY_LOOKS_AGAIN: Duration = Duration::from_secs(3);
/// How old the number of working Native chats may be.
const WORKING_CHATS_EVERY: Duration = Duration::from_secs(3);
/// The report that waits gets a moment for the network to come up.
const KEPT_REPORTS_AFTER: Duration = Duration::from_secs(20);

/// What the open window has going.
#[derive(Default)]
pub(crate) struct DowngradeUnderWay {
    /// Where the report that could not be sent waits, for a second try from this window.
    kept: Option<PathBuf>,
    note: Option<ReportNote>,
    versions: Vec<DowngradeVersion>,
    cancel: Option<Arc<AtomicBool>>,
    /// Counts the working Native chats while the versions are shown.
    counting: Option<gpui::Task<()>>,
}

impl GhostexGpuiApp {
    /// Opens the report that comes before a downgrade, or the versions when this run of Ghostex
    /// has sent or kept one already: nobody writes the same report twice.
    pub(crate) fn open_downgrade(&mut self, from_whats_new: bool, cx: &mut Context<Self>) {
        let step = match self.downgrade.note {
            Some(note) => DowngradeStep::Version(Some(note)),
            None => DowngradeStep::Report { sending: false },
        };
        self.open_downgrade_at(step, from_whats_new, cx);
    }

    fn open_downgrade_at(
        &mut self,
        step: DowngradeStep,
        from_whats_new: bool,
        cx: &mut Context<Self>,
    ) {
        let facts = cx.background_executor().spawn(async move { Facts::read() });
        let palette = self.gpui_native_dialog_palette();
        cx.spawn(async move |this, cx| {
            let facts = facts.await;
            let _ = this.update(cx, |app, cx| {
                app.downgrade.kept = None;
                let private = crate::app::feedback_modal_lifecycle::feedback_scrub_context();
                let config = DowngradeModalConfig {
                    palette,
                    current: THIS_VERSION.to_string(),
                    step,
                    from_whats_new,
                    github: read_preference_value(FEEDBACK_GITHUB_USERNAME_STORAGE_KEY)
                        .ok()
                        .flatten()
                        .unwrap_or_default(),
                    added: facts.lines(),
                    cleaned: {
                        let private = private.clone();
                        Rc::new(move |text| cleaned(text, &private))
                    },
                    chats_go_on: downgrade_support().keeps_sessions_running,
                };
                let host = app.native_app_modal_host(cx, move |app, command, cx| match command {
                    DowngradeCommand::Close => app.leave_downgrade(cx),
                    DowngradeCommand::BackToWhatsNew => {
                        app.leave_downgrade(cx);
                        app.open_whats_new(cx);
                    }
                    DowngradeCommand::Send(report) => {
                        app.send_downgrade_report(report, facts.clone(), private.clone(), cx)
                    }
                    DowngradeCommand::SkipReport => app.go_on_without_report(cx),
                    DowngradeCommand::LoadVersions => app.load_downgrade_versions(cx),
                    DowngradeCommand::Start(version) => app.start_downgrade_picked(version, cx),
                    DowngradeCommand::Cancel => {
                        if let Some(cancel) = &app.downgrade.cancel {
                            cancel.store(true, Ordering::Release);
                        }
                    }
                    DowngradeCommand::RunInTerminal { id, version } => {
                        app.run_downgrade_in_terminal(id, version, cx)
                    }
                });
                app.open_native_app_modal(
                    GpuiAppModalKind::Downgrade,
                    DOWNGRADE_MODAL_WIDTH,
                    DOWNGRADE_MODAL_INITIAL_HEIGHT,
                    move |window, cx| {
                        cx.new(|cx| DowngradeModalWindow::new(config, host, window, cx))
                    },
                    cx,
                );
            });
        })
        .detach();
    }

    fn leave_downgrade(&mut self, cx: &mut Context<Self>) {
        self.release_native_app_modal_window(GpuiAppModalKind::Downgrade, cx);
    }

    fn shows_downgrade(&self) -> bool {
        self.native_app_modal_kind() == Some(GpuiAppModalKind::Downgrade)
    }

    /// The window is gone: by its own buttons, by the window manager, or because another one took
    /// its place. A downgrade that can still stop does, so that Ghostex never quits and comes back
    /// older with nobody watching.
    pub(crate) fn downgrade_window_gone(&mut self) {
        if let Some(cancel) = self.downgrade.cancel.take() {
            cancel.store(true, Ordering::Release);
        }
    }

    fn show_downgrade_step(&mut self, step: DowngradeStep, cx: &mut Context<Self>) {
        self.update_native_app_modal(
            GpuiAppModalKind::Downgrade,
            cx,
            |view: &mut DowngradeModalWindow, _, cx| view.show(step, cx),
        );
    }

    fn send_downgrade_report(
        &mut self,
        report: WrittenReport,
        facts: Facts,
        private: crate::app::window::FeedbackScrubContext,
        cx: &mut Context<Self>,
    ) {
        let payload = payload(
            &report.text,
            report.github.as_deref(),
            report.images.clone(),
            &facts,
            &private,
        );
        let before = self.downgrade.kept.take();
        let sending = cx.background_executor().spawn(async move {
            if let Some(name) = &report.github {
                let _ = write_client_document_value(
                    FEEDBACK_GITHUB_USERNAME_STORAGE_KEY,
                    Some(name.as_str()),
                );
            }
            (kept::send_or_keep(&payload, before.as_deref()), report)
        });
        cx.spawn(async move |this, cx| {
            let (sent, report) = sending.await;
            let _ = this.update(cx, |app, cx| match sent {
                Ok(filed) => {
                    app.downgrade.note = Some(ReportNote::Sent);
                    app.show_downgrade_step(DowngradeStep::Version(Some(ReportNote::Sent)), cx);
                    if let Some(filed) = filed.filter(|_| report.with_agent) {
                        app.let_an_agent_add(filed, report, cx);
                    }
                }
                Err((why, kept)) => {
                    let is_kept = kept.is_some();
                    note(
                        "report.notSent",
                        json!({ "why": format!("{why:?}"), "kept": is_kept }),
                    );
                    app.downgrade.note = is_kept.then_some(ReportNote::Kept);
                    app.downgrade.kept = kept;
                    app.show_downgrade_step(not_sent(&why, is_kept), cx);
                }
            });
        })
        .detach();
    }

    /// Starts the agent that adds to a report which is on GitHub already. Nothing waits for it: when
    /// it doesn't start, the window says only that the report was sent.
    fn let_an_agent_add(&mut self, filed: Filed, report: WrittenReport, cx: &mut Context<Self>) {
        let stored = read_preference_value(FEEDBACK_AGENT_PICK_STORAGE_KEY);
        let pick = FeedbackAgentPick::from_storage(stored.ok().flatten().as_deref());
        let mut params = json!({
            "app": "desktop",
            "message": report.text,
            "images": report.images,
            "issue": {
                "number": filed.number,
                "url": filed.url,
                "version": THIS_VERSION,
                "followUpToken": filed.follow_up_token,
            },
        });
        if let Some(name) = report.github {
            params["githubUsername"] = json!(name);
        }
        if let Some(pick) = pick {
            params["agentId"] = json!(pick.agent_id);
            if let Some(model) = pick.model {
                params["model"] = json!(model);
            }
        }
        cx.spawn(async move |this, cx| {
            let path = "/api/startFeedbackAgent";
            let started = gx_rpc_with_timeout(None, path, params, AGENT_START_TIMEOUT).await;
            let _ = this.update(cx, |app, cx| match started {
                Ok(_) => {
                    app.downgrade.note = Some(ReportNote::AgentAdds);
                    app.update_native_app_modal(
                        GpuiAppModalKind::Downgrade,
                        cx,
                        |view: &mut DowngradeModalWindow, _, cx| {
                            view.set_note(ReportNote::AgentAdds, cx)
                        },
                    );
                }
                Err(error) => note("report.noAgent", json!({ "why": error.message })),
            });
        })
        .detach();
    }

    /// Downgrade anyway: a report that can still get through is kept already.
    fn go_on_without_report(&mut self, cx: &mut Context<Self>) {
        self.show_downgrade_step(DowngradeStep::Version(self.downgrade.note), cx);
    }

    fn load_downgrade_versions(&mut self, cx: &mut Context<Self>) {
        let catalog = cx
            .background_executor()
            .spawn(async move { fetch_downgrade_catalog() });
        cx.spawn(async move |this, cx| {
            let catalog = catalog.await;
            let _ = this.update(cx, |app, cx| {
                let (versions, first) = match catalog {
                    Ok(catalog) => {
                        let first = catalog.default_selection().map(str::to_string);
                        let rows = catalog.versions.iter().map(version_row).collect();
                        app.downgrade.versions = catalog.versions;
                        app.count_working_chats(cx);
                        app.look_for_accounts_apart(cx);
                        (Versions::Here(rows), first)
                    }
                    Err(error) => (Versions::Failed(in_words(&error)), None),
                };
                app.update_native_app_modal(
                    GpuiAppModalKind::Downgrade,
                    cx,
                    |view: &mut DowngradeModalWindow, _, cx| view.set_versions(versions, first, cx),
                );
            });
        })
        .detach();
    }

    /// Tells the window once whether an account keeps its chats apart, which older versions don't.
    fn look_for_accounts_apart(&mut self, cx: &mut Context<Self>) {
        let look = cx
            .background_executor()
            .spawn(async move { keeps_an_account_apart() });
        cx.spawn(async move |this, cx| {
            if !look.await {
                return;
            }
            // Again while the window is busy.
            while let Ok(true) = this.update(cx, |app, cx| {
                let told = app.update_native_app_modal(
                    GpuiAppModalKind::Downgrade,
                    cx,
                    |view: &mut DowngradeModalWindow, _, cx| view.set_account_apart(cx),
                );
                told.is_none() && app.shows_downgrade()
            }) {
                cx.background_executor().timer(WORKING_CHATS_EVERY).await;
            }
        })
        .detach();
    }

    /// Tells the window how many Native chats work, until it is gone.
    fn count_working_chats(&mut self, cx: &mut Context<Self>) {
        let counting = cx.spawn(async move |this, cx| {
            loop {
                let shown = this.update(cx, |app, cx| {
                    let shown = app.update_native_app_modal(
                        GpuiAppModalKind::Downgrade,
                        cx,
                        |view: &mut DowngradeModalWindow, _, _| view.shows_versions(),
                    );
                    // A window that is busy says nothing now, but does at the next look.
                    app.shows_downgrade().then_some(shown.unwrap_or(false))
                });
                let Ok(Some(shown)) = shown else {
                    return;
                };
                if shown {
                    let working = cx
                        .background_executor()
                        .spawn(async move { working_native_chats() })
                        .await;
                    let _ = this.update(cx, |app, cx| {
                        app.update_native_app_modal(
                            GpuiAppModalKind::Downgrade,
                            cx,
                            |view: &mut DowngradeModalWindow, _, cx| view.set_working(working, cx),
                        )
                    });
                }
                cx.background_executor().timer(WORKING_CHATS_EVERY).await;
            }
        });
        self.downgrade.counting = Some(counting);
    }

    /// A package install: the Native chats sleep first, up to ten seconds, then the command opens
    /// in a terminal of its own.
    fn run_downgrade_in_terminal(&mut self, id: String, version: String, cx: &mut Context<Self>) {
        let asleep = cx.background_executor().spawn({
            let version = version.clone();
            async move { sleep_running_native_chats_best_effort(&version) }
        });
        cx.spawn(async move |this, cx| {
            asleep.await;
            let _ = this.update(cx, |app, cx| {
                // Closed meanwhile: then nobody wants the terminal either.
                if !app.shows_downgrade() {
                    return;
                }
                app.remove_native_app_modal_window(cx);
                let args = Some(json!({ "version": version }));
                app.gx_store_open_shown_command_terminal(None, id, args, cx);
            });
        })
        .detach();
    }

    /// The only place a downgrade starts: the version picked in the window's own list.
    fn start_downgrade_picked(&mut self, version: String, cx: &mut Context<Self>) {
        let picked = self
            .downgrade
            .versions
            .iter()
            .find(|entry| entry.version == version);
        let Some(picked) = picked.filter(|entry| entry.is_usable()).cloned() else {
            return;
        };
        if let DowngradeInstallMethod::ManualDownload { release_url } = &picked.install_method {
            cx.open_url(release_url);
            return self.show_downgrade_step(DowngradeStep::Version(self.downgrade.note), cx);
        }
        let kept_here = picked.is_kept_local;
        let cancel = Arc::new(AtomicBool::new(false));
        self.downgrade.cancel = Some(cancel.clone());
        self.say_damaged_copy(false, cx);
        self.show_downgrade_step(
            going(&version, &DowngradeStage::CheckingSpace, kept_here),
            cx,
        );

        let run = cancel.clone();
        let (events, from_engine) = std::sync::mpsc::channel();
        let (sender, mut receiver) = futures::channel::mpsc::unbounded();
        let to = version.clone();
        std::thread::spawn(move || start_downgrade(&to, cancel, events));
        std::thread::spawn(move || {
            while let Ok(event) = from_engine.recv() {
                if sender.unbounded_send(event).is_err() {
                    break;
                }
            }
        });
        cx.spawn(async move |this, cx| {
            let mut ended = false;
            // The engine stops the background server to copy a damaged database.
            let mut server_stopped = false;
            while let Some(event) = receiver.next().await {
                ended = !matches!(event, DowngradeEvent::Stage(_));
                server_stopped |= matches!(
                    event,
                    DowngradeEvent::Stage(DowngradeStage::DataCopied { damaged: true })
                        | DowngradeEvent::Failed(DowngradeError::BackupFailed { .. })
                );
                let version = version.clone();
                let quits = event == DowngradeEvent::Stage(DowngradeStage::ReadyToQuit);
                let there = this.update(cx, |app, cx| {
                    // Ghostex stays, so it needs its server; also when the window is closed.
                    if ended && server_stopped {
                        app.start_gpui_local_gxserver_bootstrap(false, cx);
                    }
                    app.downgrade_event(&run, version, event, kept_here, cx)
                });
                if there.is_err() || quits || ended {
                    return;
                }
            }
            // The engine went away without a last word.
            if !ended {
                let _ = this.update(cx, |app, cx| {
                    if !app.watches_downgrade(&run) {
                        return;
                    }
                    let step = failed(
                        &version,
                        &DowngradeError::SwapLaunchFailed {
                            detail: String::new(),
                        },
                    );
                    app.downgrade.cancel = None;
                    app.show_downgrade_step(step, cx)
                });
            }
        })
        .detach();
    }

    /// Whether the open window started this run. One whose window is gone, or that another run
    /// followed, has nobody to tell.
    fn watches_downgrade(&self, run: &Arc<AtomicBool>) -> bool {
        let watched = self.downgrade.cancel.as_ref();
        watched.is_some_and(|watched| Arc::ptr_eq(watched, run))
    }

    fn downgrade_event(
        &mut self,
        run: &Arc<AtomicBool>,
        to: String,
        event: DowngradeEvent,
        kept_here: bool,
        cx: &mut Context<Self>,
    ) {
        if let DowngradeEvent::Failed(error) = &event {
            note("failed", json!({ "to": to, "why": format!("{error:?}") }));
        }
        // ReadyToQuit goes on in any case: the older version waits for this one to end.
        let quits = event == DowngradeEvent::Stage(DowngradeStage::ReadyToQuit);
        if !quits && !self.watches_downgrade(run) {
            return;
        }
        let step = match event {
            DowngradeEvent::Stage(stage) => {
                if stage == (DowngradeStage::DataCopied { damaged: true }) {
                    note("damagedDataCopied", json!({ "to": to }));
                    self.say_damaged_copy(true, cx);
                }
                let step = going(&to, &stage, kept_here);
                if quits {
                    self.downgrade.cancel = None;
                    self.show_downgrade_step(step, cx);
                    GPUI_APP_QUIT_IN_PROGRESS.store(true, Ordering::Release);
                    cx.quit();
                    return;
                }
                return self.update_downgrade_progress(step, cx);
            }
            DowngradeEvent::ReadyForPackageCommand {
                command,
                run_in_terminal_id,
                ..
            } => DowngradeStep::Command {
                to,
                command,
                run_in_terminal: run_in_terminal_id,
                copied: false,
                starting: false,
            },
            DowngradeEvent::Failed(error) => failed(&to, &error),
            DowngradeEvent::Cancelled => DowngradeStep::Version(self.downgrade.note),
        };
        self.downgrade.cancel = None;
        self.show_downgrade_step(step, cx);
    }

    fn say_damaged_copy(&mut self, damaged: bool, cx: &mut Context<Self>) {
        self.update_native_app_modal(
            GpuiAppModalKind::Downgrade,
            cx,
            |view: &mut DowngradeModalWindow, _, cx| view.set_damaged_copy(damaged, cx),
        );
    }

    fn update_downgrade_progress(&mut self, step: DowngradeStep, cx: &mut Context<Self>) {
        self.update_native_app_modal(
            GpuiAppModalKind::Downgrade,
            cx,
            |view: &mut DowngradeModalWindow, _, cx| view.set_progress(step, cx),
        );
    }

    /// Once per launch, from the lead window: says that a downgrade worked or didn't, and sends the
    /// reports that wait.
    pub(crate) fn tell_downgrade_story(&mut self, cx: &mut Context<Self>) {
        cx.background_executor()
            .spawn({
                let wait = cx.background_executor().timer(KEPT_REPORTS_AFTER);
                async move {
                    wait.await;
                    for issue in kept::send_waiting() {
                        note("report.keptSent", json!({ "issue": issue.number }));
                    }
                }
            })
            .detach();
        let step = match launch_story() {
            LaunchStory::WentBack { from } => DowngradeStep::Arrived { from },
            LaunchStory::GoBackFailed { to, error } => failed(&to, &error),
            _ => return,
        };
        cx.spawn(async move |this, cx| {
            let mut wait = STORY_AFTER;
            loop {
                cx.background_executor().timer(wait).await;
                wait = STORY_LOOKS_AGAIN;
                let step = step.clone();
                let opened = this.update(cx, |app, cx| {
                    // Not over another app, nor over a window that is already up.
                    let free = crate::app::window_activation::may_take_keyboard(cx)
                        && !app.has_open_app_modal();
                    if free {
                        app.open_downgrade_at(step, false, cx);
                    }
                    free
                });
                if !matches!(opened, Ok(false)) {
                    return;
                }
            }
        })
        .detach();
    }
}

/// A line in the app's log.
fn note(event: &str, details: Value) {
    use crate::support_logs::{GpuiSupportLog, append_always};
    append_always(
        GpuiSupportLog::HostLifecycle,
        &format!("downgrade.{event}"),
        details,
    );
}
