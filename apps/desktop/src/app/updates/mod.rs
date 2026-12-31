//! Settings > Updates and the top bar's update badge on the desktop: gxserver's list
//! (`/api/updates`, server/src/updates/) plus what only this app can see (remote machines, the VS
//! Code view, the Chromium runtime), kept once for every workspace window and handed to an open
//! Settings window as `updatesState`.
//!
//! CDXC:Updates 2026-11-05 DECISION:
//! The user's picks are on server/src/updates/mod.rs. Here: the top bar's ↑ button shows while
//! anything counts (Q1362) with the count beside it, and opens a small list with Update all and
//! Open Updates… (Q1361, a quiet badge); Update all (only the items that list shows) hands this app's own items to the paths their
//! Settings rows use (a remote machine's Update, Reinstall of the VS Code view or the Chromium
//! runtime) and the rest to gxserver, which updates the Ghostex app last (Q1364).
//! Every connected computer's own items come from its gxserver through its tunnel (remote.rs), and
//! the list is grouped by computer, this one first.
//! SEE-ALSO: app/window/settings_modal/tabs/updates/ (the page), app/titlebar/updates_menu.rs.
mod ends_sessions;
mod first_shapes;
mod items;
mod notification;
mod own_question;
mod password;
mod remote;

pub(crate) use ends_sessions::app_update_ends_sessions;
pub(crate) use own_question::note_own_update_step_ended;
pub(crate) use password::is_password_update;
pub(crate) use remote::THIS_COMPUTER;

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::GhostexGpuiApp;
use crate::app::helpers::board_gxserver::gxserver_health_and_daemon::*;
use crate::app::window::settings_modal::fields::primary_line;
use crate::app::window::settings_modal::store as settings_store;
use crate::app::window::settings_modal::tabs::agents::know_agents;
use crate::app::window::settings_modal::tabs::extensions::know_extensions;

const ENDPOINT: &str = "/api/updates";
const RPC_TIMEOUT: Duration = Duration::from_secs(90);
/// How often the list is read again while nothing runs. gxserver checks each kind only when its
/// time in Settings > Updates > Checking for updates has come (server/src/updates/items.rs), so
/// a read between checks costs nothing and only picks up what a check found.
const REFRESH_INTERVAL: Duration = Duration::from_secs(5 * 60);
/// How often the watch looks; it reads the list only while something updates, or when it is old.
const WATCH_TICK: Duration = Duration::from_secs(3);

#[derive(Default)]
struct UpdatesSnapshot {
    /// gxserver's items.
    items: Vec<Value>,
    /// Ids whose "Update automatically" switch is on (gxserver keeps them, desktop items too).
    auto: Vec<String>,
    running: bool,
    error: Option<String>,
    refreshed_at: Option<Instant>,
    /// When gxserver last checked, in milliseconds since 1970, for "Checked 4 min ago" (when the
    /// list was read, from a gxserver older than per-kind checks).
    checked_at_ms: Option<i64>,
    /// The groups gxserver hasn't checked yet: set to Only on Check now since it started.
    unchecked: Vec<String>,
    in_flight: bool,
    /// What the top bar's badge counts, as last published (rendering reads this, not the sources).
    badge: Vec<Value>,
    /// Failures dismissed in the top bar's list or on the page: item id to the message it had.
    /// gxserver keeps its own (so every client hides them); this covers the moment before its
    /// answer and the items only this app lists.
    dismissed: HashMap<String, String>,
    /// Items dismissed from the top bar's notification: item id to the version it was dismissed at
    /// (notification.rs; kept on this computer).
    notification_dismissed: HashMap<String, String>,
    /// What `publish_updates` last showed: the message, the badge and whether an update ran.
    published: Option<Value>,
}

/// Every workspace window and the Settings window read the same list.
static UPDATES: LazyLock<Mutex<UpdatesSnapshot>> = LazyLock::new(|| {
    Mutex::new(UpdatesSnapshot {
        notification_dismissed: notification::load(),
        ..UpdatesSnapshot::default()
    })
});

fn with_snapshot<T>(f: impl FnOnce(&mut UpdatesSnapshot) -> T) -> T {
    let mut snapshot = UPDATES.lock().unwrap_or_else(|e| e.into_inner());
    f(&mut snapshot)
}

fn state_rank(item: &Value) -> u8 {
    match item["state"].as_str() {
        Some("failed") => 0,
        Some("needsYou") => 1,
        Some("available" | "updating") => 2,
        Some("checking") => 3,
        Some("unknown") => 4,
        _ => 5,
    }
}

fn kind_rank(item: &Value) -> u8 {
    match item["kind"].as_str() {
        Some("app") => 0,
        Some("machine") => 1,
        Some("agent") => 2,
        Some("helper") => 3,
        Some("tool") => 4,
        Some("component") => 5,
        _ => 6,
    }
}

/// An item whose failure the user dismissed reads as it would without it: gxserver's answer says
/// exactly; until then (and for this app's own items) an older installed version reads as an
/// update, anything else as up to date.
fn without_dismissed_failure(mut item: Value, dismissed: &HashMap<String, String>) -> Value {
    let id = item["id"].as_str().unwrap_or_default();
    let error = item["error"].as_str().unwrap_or_default();
    if item["state"] != "failed" || dismissed.get(id).is_none_or(|message| message != error) {
        return item;
    }
    let older = matches!(
        (item["installed"].as_str(), item["latest"].as_str()),
        (Some(installed), Some(latest)) if installed != latest
    );
    item["state"] = json!(if older { "available" } else { "upToDate" });
    item["error"] = Value::Null;
    let actionable = older && item["topBar"] == true;
    item["counts"] = json!(actionable);
    item
}

/// Asks once an app run, at its start, which pages Settings lists on this computer and which
/// computer is the main one, so its first window opens with the rail (settings_modal/page_listing.rs)
/// and the main computer's lines (settings_modal/fields/primary_line.rs) complete. The same for the
/// cards of Settings > Extensions, with the catalog gxserver read last: nothing is downloaded. And
/// every agent for Settings > Agents, also the ones that are off.
///
/// Each app window then reads what its own Settings opens with (`app_modal_hydrate.rs`), and a
/// little later how long the pages are that were never opened here (`first_shapes.rs`).
fn ask_for_settings_rail(
    app: gpui::WeakEntity<GhostexGpuiApp>,
    cx: &gpui::AsyncApp,
    gxserver_answered: bool,
) {
    static ASKED: AtomicBool = AtomicBool::new(false);
    let first = !ASKED.swap(true, Ordering::Relaxed);
    cx.spawn(async move |cx| {
        if !first {
            let _ = app.update(cx, |app, cx| app.read_app_modal_hydrate_ahead(cx));
        } else if read_settings_rail(&app, cx).await {
            first_shapes::read_first_shapes(&app, cx).await;
        } else if !gxserver_answered {
            // A gxserver that took too long to start is asked once more when it answers.
            ASKED.store(false, Ordering::Relaxed);
        }
    })
    .detach();
}

/// Whether the rail's pages came.
async fn read_settings_rail(
    app: &gpui::WeakEntity<GhostexGpuiApp>,
    cx: &mut gpui::AsyncApp,
) -> bool {
    let background = cx.background_executor().clone();
    let ask = |path, params| gpui_gxserver_rpc_result(path, &params, Duration::from_secs(10)).ok();
    // What the rail needs is kept first: Settings may open at any moment.
    let (pages, components) = background
        .spawn(async move {
            let pages = gpui_gxserver_rpc_result_waiting_out_restart(
                "/api/readSettingsPagesInUse",
                &json!({}),
                Duration::from_secs(30),
            );
            let components = ask("/api/extensionComponents", json!({ "op": "list" }));
            (pages.ok(), components)
        })
        .await;
    let came = pages.is_some();
    settings_store::keep_rail_answers(components.as_ref(), pages);
    if came {
        let _ = app.update(cx, |app, cx| app.read_app_modal_hydrate_ahead(cx));
    }
    let (agents, sync, installed, catalog) = background
        .spawn(async move {
            (
                ask("/api/readSidebarHud", json!({ "includeAgentRoster": true })),
                ask("/api/readSettingsSync", json!({})),
                ask("/api/listExtensions", json!({})),
                ask("/api/extensionsCatalog", json!({ "cached": true })),
            )
        })
        .await;
    if let Some(agents) = &agents {
        know_agents(agents);
    }
    know_extensions(installed, catalog);
    if let Some(status) = sync {
        cx.update(|cx| primary_line::know_main_computer(&status, cx));
    }
    came
}

impl GhostexGpuiApp {
    /// Every item the Updates page lists, problems first, then updates, then the rest.
    pub(crate) fn updates_items(&self) -> Vec<Value> {
        let (mut all, auto, dismissed) = with_snapshot(|snapshot| {
            (
                snapshot.items.clone(),
                snapshot.auto.clone(),
                snapshot.dismissed.clone(),
            )
        });
        all.extend(self.desktop_update_items(&auto));
        all.extend(self.remote_update_items());
        let computers: Vec<String> = self
            .update_computers()
            .into_iter()
            .map(|(machine_id, _)| machine_id)
            .collect();
        let mut all: Vec<Value> = all
            .into_iter()
            .map(|mut item| {
                if !item["computer"].is_string() {
                    item["computer"] = json!(THIS_COMPUTER);
                }
                if item["id"] == "app"
                    && app_update_ends_sessions()
                    && let Some(question) = own_question::own_update_question()
                {
                    item["question"] = json!(question.wire());
                }
                without_dismissed_failure(item, &dismissed)
            })
            // A computer that is offline shows one line, not its Ghostex row from before.
            .filter(|item| {
                let computer = item["computer"].as_str().unwrap_or(THIS_COMPUTER);
                computer == THIS_COMPUTER
                    || item["kind"] != "machine"
                    || self.update_computer_connected(computer)
            })
            .collect();
        remote::order_by_computer(&mut all, &computers);
        all
    }

    /// What the top bar's badge counts (each item's `counts`, Q1362), as last published.
    pub(crate) fn updates_badge_items(&self) -> Vec<Value> {
        with_snapshot(|snapshot| snapshot.badge.clone())
    }

    /// What the top bar list's Update all runs: the updatable items of that list (the badge's),
    /// never an item the list leaves out.
    ///
    /// CDXC:Updates 2026-11-17 FIX: User: Update all "also updates fast computer use even though
    /// that tool is NOT shown in the update list"; Update all updates exactly the rows the list
    /// shows. WHY: it ran every updatable item of `updates_items()`, so Fast Computer
    /// Use's patch updates and dismissed items that notification.rs keeps out of the list ran too.
    pub(crate) fn titlebar_update_all_ids(&self) -> Vec<String> {
        self.updates_badge_items()
            .into_iter()
            .filter(|item| {
                matches!(item["state"].as_str(), Some("available" | "failed"))
                    && (item["canUpdate"] == true || is_password_update(item))
            })
            .filter_map(|item| item["id"].as_str().map(str::to_string))
            .collect()
    }

    /// Whether an update runs (the top bar's button then shows a spinner).
    pub(crate) fn updates_running(&self) -> bool {
        self.remote_updates_running()
            || with_snapshot(|snapshot| {
                snapshot.running
                    || snapshot
                        .badge
                        .iter()
                        .any(|item| item["state"] == "updating")
            })
    }

    /// How many listed updates failed and weren't dismissed (the top bar's button is red then).
    pub(crate) fn updates_failed_count(&self) -> usize {
        with_snapshot(|snapshot| {
            snapshot
                .badge
                .iter()
                .filter(|item| item["state"] == "failed")
                .count()
        })
    }

    /// Reads the list every few minutes, and every few seconds while an update runs.
    pub(crate) fn start_updates_watch(&mut self, cx: &mut gpui::Context<Self>) {
        ask_for_settings_rail(cx.weak_entity(), &cx.to_async(), false);
        let waker: std::rc::Rc<std::cell::RefCell<Option<futures::channel::oneshot::Sender<()>>>> =
            std::rc::Rc::default();
        let sleep_deadline: std::rc::Rc<std::cell::Cell<Option<Instant>>> =
            std::rc::Rc::new(std::cell::Cell::new(None));
        let last_pass_at: std::rc::Rc<std::cell::Cell<Option<Instant>>> =
            std::rc::Rc::new(std::cell::Cell::new(None));
        let wake_slot = std::rc::Rc::downgrade(&waker);
        let observer_deadline = std::rc::Rc::clone(&sleep_deadline);
        let observer_last_pass = std::rc::Rc::clone(&last_pass_at);
        cx.observe_self(move |this, _cx| {
            let Some(deadline) = observer_deadline.get() else {
                return;
            };
            let now = Instant::now();
            let mut desired_wait: Option<Duration> = None;
            if with_snapshot(|snapshot| snapshot.running) || this.desktop_updates_running() {
                desired_wait = Some(WATCH_TICK);
            }
            if let Some(remote_wait) = this.remote_updates_next_wait() {
                desired_wait = Some(desired_wait.map_or(remote_wait, |w| w.min(remote_wait)));
            }
            let Some(desired_wait) = desired_wait else {
                return;
            };
            let mut desired_at = now + desired_wait;
            if let Some(last) = observer_last_pass.get() {
                desired_at = desired_at.max(last + WATCH_TICK);
            }
            // Only cut a long idle sleep short when state actually requires an earlier wake than
            // the active timer (and never faster than `WATCH_TICK` since the last pass).
            if desired_at + Duration::from_millis(50) < deadline
                && let Some(sender) = waker.borrow_mut().take()
            {
                let _ = sender.send(());
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            let mut wait = WATCH_TICK;
            loop {
                let Some(slot) = wake_slot.upgrade() else {
                    break;
                };
                let (sender, receiver) = futures::channel::oneshot::channel();
                *slot.borrow_mut() = Some(sender);
                drop(slot);
                sleep_deadline.set(Some(Instant::now() + wait));
                let timer = cx.background_executor().timer(wait);
                futures::pin_mut!(timer, receiver);
                let _ = futures::future::select(timer, receiver).await;
                sleep_deadline.set(None);
                // Enforce a hard minimum `WATCH_TICK` interval between passes so progress or state
                // notifications can never bypass the polling cadence.
                if let Some(last) = last_pass_at.get() {
                    let remaining = WATCH_TICK.saturating_sub(last.elapsed());
                    if !remaining.is_zero() {
                        wait = remaining;
                        continue;
                    }
                }
                last_pass_at.set(Some(Instant::now()));
                let next_wait = this.update(cx, |this, cx| {
                    let (running, stale, local_wait) = with_snapshot(|snapshot| {
                        let running = snapshot.running;
                        let stale = snapshot
                            .refreshed_at
                            .is_none_or(|at| at.elapsed() > REFRESH_INTERVAL);
                        let local_wait = if running || snapshot.in_flight {
                            WATCH_TICK
                        } else {
                            match snapshot.refreshed_at {
                                None => WATCH_TICK,
                                Some(at) => REFRESH_INTERVAL.saturating_sub(at.elapsed()),
                            }
                        };
                        (running, stale, local_wait)
                    });
                    let desktop_running = this.desktop_updates_running();
                    if running || stale || desktop_running {
                        this.refresh_updates(false, cx);
                    }
                    // Each connected computer's own list (remote.rs).
                    if this.sync_remote_updates(cx) {
                        this.publish_updates(cx);
                    }
                    let mut sleep_for = if running || desktop_running {
                        WATCH_TICK
                    } else {
                        local_wait
                    };
                    if let Some(remote_wait) = this.remote_updates_next_wait() {
                        sleep_for = sleep_for.min(remote_wait);
                    }
                    // Re-check `in_flight` after triggering refresh above so we wake promptly when
                    // an initial or stale refresh starts.
                    if with_snapshot(|snapshot| snapshot.running || snapshot.in_flight) {
                        sleep_for = sleep_for.min(WATCH_TICK);
                    }
                    sleep_for.max(WATCH_TICK)
                });
                match next_wait {
                    Ok(next) => wait = next,
                    Err(_) => break,
                }
            }
        })
        .detach();
    }

    /// Reads gxserver's list (`fresh` asks every source again) and hands it to every window.
    pub(crate) fn refresh_updates(&mut self, fresh: bool, cx: &mut gpui::Context<Self>) {
        self.post_updates_request(json!({ "action": "list", "fresh": fresh }), cx);
    }

    fn post_updates_request(&mut self, params: Value, cx: &mut gpui::Context<Self>) {
        let is_list = params["action"] == "list";
        if is_list && with_snapshot(|snapshot| snapshot.in_flight) {
            return;
        }
        with_snapshot(|snapshot| snapshot.in_flight = true);
        let install_ids: Option<Vec<String>> = (params["action"] == "install").then(|| {
            params["ids"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        });
        let background = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let result = background
                .spawn(async move { gpui_gxserver_rpc_result(ENDPOINT, &params, RPC_TIMEOUT) })
                .await;
            if result.is_ok() {
                ask_for_settings_rail(this.clone(), cx, true);
            }
            with_snapshot(|snapshot| {
                snapshot.in_flight = false;
                snapshot.refreshed_at = Some(Instant::now());
                match &result {
                    Ok(answer) => {
                        snapshot.items = answer["items"].as_array().cloned().unwrap_or_default();
                        snapshot.auto = answer["auto"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(Value::as_str)
                            .map(str::to_string)
                            .collect();
                        snapshot.running = answer["running"] == true;
                        snapshot.error = None;
                        snapshot.checked_at_ms = match answer.get("checkedAt") {
                            Some(checked_at) => checked_at.as_i64(),
                            None => Some(chrono::Utc::now().timestamp_millis()),
                        };
                        snapshot.unchecked = answer["unchecked"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(Value::as_str)
                            .map(str::to_string)
                            .collect();
                    }
                    Err(message) => {
                        snapshot.error = Some(message.clone());
                        // CDXC:Updates 2026-11-07 FIX: User: "open code isn't updating pls fix"
                        // (OpenCode sat at "Waiting…"). WHY: the rows Update marked "Waiting…"
                        // before gxserver answered stayed that way when the request failed; they
                        // now show the failure so the user can retry.
                        if let Some(ids) = install_ids.as_ref() {
                            for item in &mut snapshot.items {
                                let waiting = item["state"] == "updating"
                                    && item["id"]
                                        .as_str()
                                        .is_some_and(|id| ids.iter().any(|wanted| wanted == id));
                                if waiting {
                                    item["state"] = json!("failed");
                                    item["error"] = json!(message);
                                    item["counts"] = json!(true);
                                }
                            }
                            snapshot.running = false;
                        }
                    }
                }
            });
            let _ = this.update(cx, |this, cx| {
                this.run_desktop_auto_updates(cx);
                this.publish_updates(cx);
            });
        })
        .detach();
    }

    /// The Chromium runtime's state changed (app/web_runtime_install.rs): while the top bar's
    /// list holds its item, the list is published again now.
    ///
    /// CDXC:Updates 2026-11-30 WHY:
    /// GitHub #889: the badge is what was last published, and only a read of gxserver's list (every five minutes) published it, so a runtime that failed to start and then recovered kept its red count in the top bar until then. Only its own item brings a publish forward; nothing else changes when the list is read.
    pub(crate) fn republish_updates_for_web_runtime(&mut self, cx: &mut gpui::Context<Self>) {
        let listed = with_snapshot(|snapshot| {
            snapshot
                .badge
                .iter()
                .any(|item| item["id"] == "component:cef")
        });
        if listed {
            self.publish_updates(cx);
        }
    }

    /// Hands the list to an open Settings window and redraws every window's top bar.
    pub(crate) fn publish_updates(&mut self, cx: &mut gpui::Context<Self>) {
        let items = self.updates_items();
        self.announce_password_updates(&items, cx);
        // An item stays in the top bar's list while its update runs, so its row shows the
        // spinner instead of disappearing the moment it starts.
        let listed: HashSet<String> = with_snapshot(|snapshot| {
            snapshot
                .badge
                .iter()
                .filter_map(|item| item["id"].as_str().map(str::to_string))
                .collect()
        });
        let notification_dismissed =
            with_snapshot(|snapshot| snapshot.notification_dismissed.clone());
        let counted = |item: &&Value| {
            item["counts"] == true
                || (item["state"] == "updating"
                    && item["id"].as_str().is_some_and(|id| listed.contains(id)))
        };
        // Settings > Updates counts everything; the top bar's notification leaves out what
        // notification.rs says (Fast Computer Use's patch updates, dismissed items).
        let count = items.iter().filter(counted).count();
        let badge: Vec<Value> = items
            .iter()
            .filter(counted)
            .filter(|item| !notification::hidden_from_notification(item, &notification_dismissed))
            .cloned()
            .collect();
        with_snapshot(|snapshot| snapshot.badge = badge);
        let (running, error, checked_at, unchecked) = with_snapshot(|snapshot| {
            (
                snapshot.running,
                snapshot.error.clone(),
                snapshot.checked_at_ms,
                snapshot.unchecked.clone(),
            )
        });
        let message = json!({
            "type": "updatesState",
            "items": items,
            "count": count,
            "running": running,
            "error": error,
            "checkedAt": checked_at,
            "unchecked": unchecked,
            // This computer, then each remote computer, with the line an offline one shows.
            "computers": self.update_computers_payload(),
            // Settings > Updates > This version, which only this computer's app can do.
            "thisApp": {
                "canDowngrade": crate::go_back::downgrade::downgrade_support().can_downgrade,
            },
        });
        if with_snapshot(|snapshot| snapshot.refreshed_at.is_some()) {
            settings_store::keep_updates(&message);
        }
        // CDXC:Updates 2026-11-19 WHY: the watch publishes whenever a computer's list comes back,
        // and each publish redrew every workspace window whole even when nothing it shows had
        // moved. A Settings window is still handed the list every time (one that just opened asked
        // for it), but the windows redraw only when the list, the badge or the spinner changed.
        let published = json!([
            message,
            with_snapshot(|s| s.badge.clone()),
            self.updates_running()
        ]);
        let changed = with_snapshot(|snapshot| {
            let changed = snapshot.published.as_ref() != Some(&published);
            snapshot.published = Some(published);
            changed
        });
        self.dispatch_open_gpui_app_modal_message(message.clone(), cx);
        if changed {
            self.defer_in_main_window(cx, |app, window, cx| {
                app.refresh_open_updates_popup(window, cx);
            });
            cx.notify();
        }
        self.update_other_workspace_windows(cx, move |app, cx| {
            app.dispatch_open_gpui_app_modal_message(message.clone(), cx);
            if changed {
                app.defer_in_main_window(cx, |app, window, cx| {
                    app.refresh_open_updates_popup(window, cx);
                });
                cx.notify();
            }
        });
    }

    /// Hides `id`'s failure that says `error` here at once, and in gxserver for its own items so
    /// every client and window hides it too.
    pub(crate) fn dismiss_update_failure(
        &mut self,
        id: &str,
        error: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        with_snapshot(|snapshot| snapshot.dismissed.insert(id.to_string(), error.to_string()));
        if let Some((machine_id, inner)) = remote::split_remote_item_id(id) {
            let (machine_id, inner) = (machine_id.to_string(), inner.to_string());
            self.post_remote_updates(
                &machine_id,
                json!({ "action": "dismiss", "id": inner, "error": error }),
                cx,
            );
        } else if !id.starts_with("machine:") && !id.starts_with("component:") {
            self.post_updates_request(json!({ "action": "dismiss", "id": id, "error": error }), cx);
        }
        self.publish_updates(cx);
    }

    /// The top bar list's dismiss button: `id` leaves the notification and its count at the
    /// version it shows now, until a newer one appears. A failed item's failure is dismissed too
    /// (see `dismiss_update_failure`), so the red button clears with it.
    pub(crate) fn dismiss_titlebar_update(
        &mut self,
        id: &str,
        error: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        let item = self
            .updates_badge_items()
            .into_iter()
            .find(|item| item["id"] == id);
        if let Some(item) = item {
            with_snapshot(|snapshot| {
                notification::dismiss(&item, &mut snapshot.notification_dismissed)
            });
        }
        if error.is_empty() {
            self.publish_updates(cx);
        } else {
            self.dismiss_update_failure(id, error, cx);
        }
    }

    /// `updates` from Settings > Updates or the top bar: `op` is `refresh`, `check`, `install`
    /// (`ids`, or `all`) or `setAuto` (`id`, `enabled`).
    pub(crate) fn handle_updates_command(
        &mut self,
        command: &serde_json::Map<String, Value>,
        cx: &mut gpui::Context<Self>,
    ) {
        match command.get("op").and_then(Value::as_str) {
            Some("refresh") => {
                self.publish_updates(cx);
                // A Settings window that asked while opening is listening a moment later.
                cx.spawn(async move |this, cx| {
                    cx.background_executor()
                        .timer(Duration::from_millis(400))
                        .await;
                    let _ = this.update(cx, |this, cx| this.publish_updates(cx));
                })
                .detach();
                let stale = with_snapshot(|snapshot| {
                    snapshot
                        .refreshed_at
                        .is_none_or(|at| at.elapsed() > Duration::from_secs(60))
                });
                if stale {
                    self.refresh_updates(false, cx);
                }
                self.refresh_remote_updates(false, Duration::from_secs(60), cx);
                self.refresh_stale_remote_app_updates(cx);
            }
            // Check now checks everything, whatever Checking for updates says: Ghostex's own
            // release too.
            Some("check") => {
                // The updater lives in the lead window.
                if !self
                    .forward_to_lead_window(cx, |app, _window, cx| app.probe_gpui_app_update(cx))
                {
                    self.probe_gpui_app_update(cx);
                }
                self.refresh_updates(true, cx);
                self.refresh_remote_updates(true, Duration::ZERO, cx);
                self.refresh_stale_remote_app_updates(cx);
            }
            Some("install") => {
                let ids: Vec<String> = if command.get("all").and_then(Value::as_bool) == Some(true)
                {
                    self.titlebar_update_all_ids()
                } else {
                    command
                        .get("ids")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                };
                self.install_updates(ids, cx);
            }
            // Both only open their window; what happens is the user's own click there.
            Some("whatsNew") => self.open_whats_new(cx),
            Some("downgrade") => self.open_downgrade(false, cx),
            Some("dismiss") => {
                if let Some(id) = command.get("id").and_then(Value::as_str) {
                    let error = command
                        .get("error")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    self.dismiss_update_failure(id, &error, cx);
                }
            }
            Some("setAuto") => {
                let (Some(id), Some(enabled)) = (
                    command.get("id").and_then(Value::as_str),
                    command.get("enabled").and_then(Value::as_bool),
                ) else {
                    return;
                };
                if let Some(machine_id) = id.strip_prefix("machine:") {
                    // A machine's switch is its own "Keep this machine up to date".
                    let mut remote = serde_json::Map::new();
                    remote.insert("op".into(), json!("setAuto"));
                    remote.insert("remoteMachineId".into(), json!(machine_id));
                    remote.insert("enabled".into(), json!(enabled));
                    self.handle_remote_app_update_command(&remote, cx);
                    return;
                }
                if let Some((machine_id, inner)) = remote::split_remote_item_id(id) {
                    // Runs on that computer, by its own "Update automatically" pass.
                    let (machine_id, inner) = (machine_id.to_string(), inner.to_string());
                    self.post_remote_updates(
                        &machine_id,
                        json!({ "action": "setAuto", "id": inner, "enabled": enabled }),
                        cx,
                    );
                    return;
                }
                self.post_updates_request(
                    json!({ "action": "setAuto", "id": id, "enabled": enabled }),
                    cx,
                );
            }
            _ => {}
        }
    }

    /// Where an update of this computer's Ghostex ends its terminals and agents, opens the update
    /// window, which says so, in its place (ends_sessions.rs). Gives back the other updates.
    fn take_app_update_that_ends_sessions(
        &mut self,
        mut ids: Vec<String>,
        cx: &mut gpui::Context<Self>,
    ) -> Vec<String> {
        if app_update_ends_sessions() && ids.iter().any(|id| id == "app") {
            ids.retain(|id| id != "app");
            self.own_update_runs(cx);
            self.open_app_update_window(cx);
        }
        ids
    }

    /// The update window, as the Update button opens it.
    pub(crate) fn open_app_update_window(&mut self, cx: &mut gpui::Context<Self>) {
        cx.spawn(async move |this, cx| {
            let _ = this.update_in(cx, |app, window, cx| {
                app.check_for_gpui_updates_from_any_window(window, cx);
            });
        })
        .detach();
    }

    /// Runs the updates (or Installs) of `ids`: this app's own items here, another computer's on
    /// that computer, the rest in gxserver.
    pub(crate) fn install_updates(&mut self, ids: Vec<String>, cx: &mut gpui::Context<Self>) {
        let mut gx_ids = Vec::new();
        // An update that needs the password on its computer asks for it in a popup (password.rs).
        let ids = self.take_password_updates(ids, cx);
        let ids = self.take_app_update_that_ends_sessions(ids, cx);
        with_snapshot(|snapshot| {
            for id in &ids {
                snapshot.dismissed.remove(id);
                snapshot.notification_dismissed.remove(id);
            }
            notification::save(&snapshot.notification_dismissed);
        });
        for (machine_id, remote_ids) in remote::remote_ids_by_computer(&ids) {
            self.install_remote_updates(&machine_id, remote_ids, cx);
        }
        for id in ids {
            if remote::split_remote_item_id(&id).is_some() {
                continue;
            }
            if let Some(machine_id) = id.strip_prefix("machine:") {
                let mut remote = serde_json::Map::new();
                remote.insert("op".into(), json!("install"));
                remote.insert("remoteMachineId".into(), json!(machine_id));
                self.handle_remote_app_update_command(&remote, cx);
            } else if let Some(plugin) = id.strip_prefix("component:") {
                self.install_component_update(plugin, cx);
            } else {
                gx_ids.push(id);
            }
        }
        if !gx_ids.is_empty() {
            // The rows show their spinner now, not when gxserver's answer arrives.
            with_snapshot(|snapshot| {
                snapshot.running = true;
                for item in &mut snapshot.items {
                    if item["id"]
                        .as_str()
                        .is_some_and(|id| gx_ids.iter().any(|gx| gx == id))
                    {
                        item["state"] = json!("updating");
                        item["progress"] = json!("Waiting…");
                        item["error"] = Value::Null;
                    }
                }
            });
            self.post_updates_request(json!({ "action": "install", "ids": gx_ids }), cx);
        }
        self.publish_updates(cx);
    }
}
