//! What the notification bell's panel and the three jump keys ask for, performed against gxserver
//! and then on the sidebar: mark read and focus the row's session, dismiss, jump to the next unread
//! one, or push the focused session's row to the back of the queue.
//!
//! CDXC:Notifications 2026-09-11 DECISION:
//! User: clicking a notification always takes you to that session and reveals it in the sidebar.
//! The row's raw ids are turned into the sidebar's project-scoped session id without requiring the row to be in the current list, so a session hidden by a Space, a filter, or a stale snapshot still gets focused; the reveal request then selects its Space, clears filters, and scrolls to it. The daemon drops rows for deleted sessions on read, so a missing session never strands a row.
//!
//! CDXC:Notifications 2026-09-25 WHY:
//! This was the QuickJS runtime's (`notification-feed.ts`), reached through a CustomEvent script;
//! the app runtime port moved it here unchanged: the same two endpoints, the same order (the read
//! state is written before the focus moves), the same focus path a sidebar row takes, and the same
//! reveal. The focus itself is the store's too since the runtime was deleted (focus_perform.rs).
//!
//! Every command goes to the gxserver that owns the row (feeds.rs routes it): this computer's or a
//! remote one's through its tunnel, so read state stays where the row lives. Mark all read and
//! Clear all go to every online computer the open tab shows; a jump reads every online computer's
//! feed and opens the merged next row (gx-core notification_feeds.rs).
//!
//! SEE-ALSO: packages/gx-core/src/notification_feed.rs, packages/gx-core/src/notification_feeds.rs,
//! apps/desktop/src/notification_feed/mod.rs.

use futures::future::join_all;
use ghostex_gx_core::{
    MachineId, NotificationFeedCommand, NotificationFeedTab, SessionKey,
    merged_notification_feed_jump_target, notification_feed_item_machine,
};
use serde_json::{Value, json};

use super::super::focus_perform::RowFocusOptions;
use super::feed::{read_notification_feed, remove_notification_device, update_notification_feed};
use super::feeds::PendingFeedOpKind;
use crate::GhostexGpuiApp;

/// The row an `open` names, as the ids the focus and the reveal need.
#[derive(Clone)]
struct OpenTarget {
    machine: MachineId,
    notification_id: String,
    project_id: String,
    session_id: String,
    /// Set on account rows (banked reset warnings): open the account, not a session.
    account_id: Option<String>,
    /// Set on security rows: open Settings > Permissions, not a session.
    security: bool,
    /// Set on Storage rows (a computer low on space, what a cleanup freed): open Storage.
    storage: bool,
    /// Set on a share link that can't come back: open Settings > Share Links.
    share_links: bool,
    /// Set on a feedback report that waited and is out: open Send Bug / Feedback, where its link is.
    feedback: bool,
    /// Set on a failed update and on a computer that can't be reached: open that Settings tab.
    settings_tab: Option<&'static str>,
    /// Needs-input / question notification: also open the question's details panel on desktop.
    needs_input: bool,
    /// Set on a computer's low memory or disk row (`sessionId` "computer:load"): start the fix
    /// agent on that computer, not a session (app/computer_load_warning.rs).
    computer_load: bool,
}

fn settings_tab_of(open_view: Option<&str>) -> Option<&'static str> {
    match open_view? {
        "updates" => Some("updates"),
        "computers" => Some("remoteMachines"),
        _ => None,
    }
}

impl OpenTarget {
    fn from_message_item(item: &Value) -> Option<Self> {
        // A coordinator's thread's approval opens the coordinator (`openSessionId`,
        // CDXC:Notifications 2026-11-14 in server/src/worker_alerts.rs).
        let open = item["openProjectId"]
            .as_str()
            .zip(item["openSessionId"].as_str())
            .filter(|(project_id, session_id)| !project_id.is_empty() && !session_id.is_empty());
        Some(Self {
            machine: notification_feed_item_machine(item),
            notification_id: item["id"].as_str()?.to_string(),
            project_id: open
                .map(|(project_id, _)| project_id)
                .or(item["projectId"].as_str())?
                .to_string(),
            session_id: open
                .map(|(_, session_id)| session_id)
                .or(item["sessionId"].as_str())?
                .to_string(),
            account_id: item["accountId"].as_str().map(str::to_string),
            security: item["securityEntry"].is_u64(),
            storage: item["openView"].as_str() == Some("storage"),
            share_links: item["openView"].as_str() == Some("shareLinks"),
            feedback: item["openView"].as_str() == Some("feedback"),
            settings_tab: settings_tab_of(item["openView"].as_str()),
            needs_input: item["kind"].as_str() == Some("needsInput"),
            computer_load: item["kind"].as_str() == Some("computerLoad"),
        })
    }

    fn from_feed_item(item: &crate::notification_feed::GpuiNotificationFeedItem) -> Self {
        let (project_id, session_id) = item.open_target();
        Self {
            machine: item.machine.clone(),
            notification_id: item.id.clone(),
            project_id: project_id.to_string(),
            session_id: session_id.to_string(),
            account_id: item.account_id.clone(),
            security: item.security_entry.is_some(),
            storage: item.open_view.as_deref() == Some("storage"),
            share_links: item.open_view.as_deref() == Some("shareLinks"),
            feedback: item.open_view.as_deref() == Some("feedback"),
            settings_tab: settings_tab_of(item.open_view.as_deref()),
            needs_input: item.kind
                == crate::notification_feed::GpuiNotificationFeedKind::NeedsInput,
            computer_load: item.kind
                == crate::notification_feed::GpuiNotificationFeedKind::ComputerLoad,
        }
    }
}

/// The machine id `fix_computer_load` takes for a row's computer.
fn computer_load_machine_id(machine: &MachineId) -> String {
    machine
        .remote_id()
        .unwrap_or(ghostex_gx_core::LOCAL_MACHINE_ID)
        .to_string()
}

impl GhostexGpuiApp {
    /// One command from the panel or a jump key. A row command names its row by computer and id,
    /// and without one does nothing; `tab` is the panel tab Mark all read and Clear all act on.
    pub(crate) fn gx_store_notification_feed_command(
        &mut self,
        command: NotificationFeedCommand,
        row: Option<(&MachineId, &str)>,
        tab: NotificationFeedTab,
        cx: &mut gpui::Context<Self>,
    ) {
        let row = row.filter(|(_, id)| !id.is_empty());
        if command.takes_notification_id() && row.is_none() {
            return;
        }
        match command {
            NotificationFeedCommand::Open => {
                let target = row.and_then(|(machine, id)| {
                    self.notification_feed_state
                        .items
                        .iter()
                        .find(|item| item.id == id && &item.machine == machine)
                        .map(OpenTarget::from_feed_item)
                });
                if let Some(target) = target {
                    self.gx_store_open_notification(target, false, cx);
                }
            }
            NotificationFeedCommand::JumpToLatestUnread => {
                let reads = self.gx_store_read_every_notification_feed();
                cx.spawn(async move |this, cx| {
                    let refreshed = join_all(reads).await;
                    let _ = this.update(cx, |this, cx| {
                        for (machine, message) in refreshed {
                            if let Some(message) = message {
                                this.gx_store.notifications.hold(machine, message);
                            }
                        }
                        this.gx_store_publish_notification_feeds(cx);
                        // The runtime opened from the state it held after the read, which is the
                        // previous one when a read failed.
                        if let Some(target) = this.gx_store_next_unread_notification() {
                            this.gx_store_open_notification(target, true, cx);
                        }
                    });
                })
                .detach();
            }
            NotificationFeedCommand::DeferAndJumpNext => self.gx_store_defer_notification(cx),
            NotificationFeedCommand::MarkAllSeen => {
                let machines = self.gx_store_notification_machines_on(tab);
                self.gx_store_mark_machines_notifications_seen(machines, cx);
            }
            NotificationFeedCommand::MarkFinishedSeen => {
                self.gx_store_mark_finished_notifications_seen(tab, cx)
            }
            NotificationFeedCommand::MarkAllRead | NotificationFeedCommand::ClearAll => {
                let Some(action) = command.update_action() else {
                    return;
                };
                self.notifications_panel_kept_unread.clear();
                let mut started_any = false;
                for machine in self.gx_store_notification_machines_on(tab) {
                    let Some(route) = self.gx_store_notification_feed_route(&machine) else {
                        continue;
                    };
                    let ids: Vec<String> = self
                        .notification_feed_state
                        .items
                        .iter()
                        .filter(|item| item.machine == machine && !item.awaiting_approval)
                        .map(|item| item.id.clone())
                        .collect();
                    let seen_items: Vec<(String, String)> = self
                        .notification_feed_state
                        .items
                        .iter()
                        .filter(|item| item.machine == machine && item.awaiting_approval)
                        .map(|item| (item.id.clone(), item.kind.wire_name().to_string()))
                        .collect();
                    let op_kind = if command == NotificationFeedCommand::MarkAllRead {
                        PendingFeedOpKind::MarkAllRead(ids)
                    } else {
                        PendingFeedOpKind::ClearAll(ids)
                    };
                    let Some((op_id, _)) = self
                        .gx_store
                        .notifications
                        .begin_op(&machine, op_kind, seen_items)
                    else {
                        continue;
                    };
                    started_any = true;
                    let error_title = if command == NotificationFeedCommand::MarkAllRead {
                        "Could not mark all read"
                    } else {
                        "Could not clear notifications"
                    };
                    self.gx_store_run_notification_feed_op(
                        machine,
                        route,
                        op_id,
                        json!({ "action": action }),
                        error_title,
                        cx,
                    );
                }
                if started_any {
                    self.gx_store_publish_notification_feeds(cx);
                }
                cx.notify();
            }
            _ => {
                let (Some(action), Some((machine, id))) = (command.update_action(), row) else {
                    return;
                };
                let Some(route) = self.gx_store_notification_feed_route(machine) else {
                    self.dispatch_gpui_app_modal_toast(
                        "error",
                        "Action failed",
                        "That computer is not connected.",
                        cx,
                    );
                    return;
                };
                let existing = self
                    .notification_feed_state
                    .items
                    .iter()
                    .find(|item| item.id == id && &item.machine == machine)
                    .map(|item| (item.key(), item.kind.wire_name(), item.awaiting_approval));
                let (op_kind, error_title) = match command {
                    NotificationFeedCommand::MarkRead => {
                        if existing.as_ref().is_some_and(|(_, _, awaiting)| *awaiting) {
                            return;
                        }
                        (
                            PendingFeedOpKind::MarkRead(vec![id.to_string()]),
                            "Could not mark as read",
                        )
                    }
                    NotificationFeedCommand::MarkUnread => (
                        PendingFeedOpKind::MarkUnread(id.to_string()),
                        "Could not mark as unread",
                    ),
                    NotificationFeedCommand::Dismiss => {
                        if existing.as_ref().is_some_and(|(_, _, awaiting)| *awaiting) {
                            return;
                        }
                        (
                            PendingFeedOpKind::Dismiss(id.to_string()),
                            "Could not dismiss notification",
                        )
                    }
                    _ => return,
                };
                let seen_on_success = match command {
                    NotificationFeedCommand::MarkRead => existing
                        .as_ref()
                        .map(|(_, wire_kind, _)| vec![(id.to_string(), (*wire_kind).to_string())])
                        .unwrap_or_default(),
                    _ => Vec::new(),
                };
                let Some((op_id, _)) =
                    self.gx_store
                        .notifications
                        .begin_op(machine, op_kind, seen_on_success)
                else {
                    return;
                };
                match command {
                    NotificationFeedCommand::MarkRead => {
                        if let Some((key, _, _)) = existing {
                            self.notifications_panel_kept_unread.remove(&key);
                        }
                    }
                    NotificationFeedCommand::MarkUnread => {
                        self.gx_store.notifications.clear_item_seen(machine, id);
                        if let Some((key, _, _)) = existing {
                            self.notifications_panel_kept_unread.insert(key);
                        }
                    }
                    NotificationFeedCommand::Dismiss => {
                        if let Some((key, _, _)) = existing {
                            self.notifications_panel_kept_unread.remove(&key);
                        }
                    }
                    _ => {}
                }
                self.gx_store_publish_notification_feeds(cx);
                self.gx_store_run_notification_feed_op(
                    machine.clone(),
                    route,
                    op_id,
                    json!({ "action": action, "notificationId": id }),
                    error_title,
                    cx,
                );
                cx.notify();
            }
        }
    }

    /// Marks unseen rows seen on `machines` without marking them read, so the bell badge clears
    /// across devices while rows keep their unread highlight while the panel is open.
    pub(crate) fn gx_store_mark_machines_notifications_seen(
        &mut self,
        machines: Vec<MachineId>,
        cx: &mut gpui::Context<Self>,
    ) {
        for machine in machines {
            let Some(route) = self.gx_store_notification_feed_route(&machine) else {
                continue;
            };
            let started_epoch = self.gx_store.notifications.bump_epoch(&machine);
            cx.spawn(async move |this, cx| {
                let Some(message) =
                    update_notification_feed(route, json!({ "action": "markAllSeen" })).await
                else {
                    return;
                };
                let _ = this.update(cx, |this, cx| {
                    // Ignore a late `markAllSeen` answer if a newer mutation (such as
                    // `markShownRead` on close) has already started on this computer.
                    if this.gx_store.notifications.epoch(&machine) != started_epoch {
                        return;
                    }
                    this.gx_store
                        .notifications
                        .note_applied_epoch(&machine, started_epoch);
                    this.gx_store_store_notification_feed(machine, message, cx);
                });
            })
            .detach();
        }
    }

    /// Marks the shown unread rows read on their owning computers when the bell panel closes.
    /// Falls back to per-row `markRead` for an older remote daemon that predates `markShownRead`.
    pub(crate) fn gx_store_mark_shown_notifications_read(
        &mut self,
        by_machine: std::collections::BTreeMap<MachineId, Vec<String>>,
        cx: &mut gpui::Context<Self>,
    ) {
        for (machine, ids) in by_machine {
            if ids.is_empty() {
                continue;
            }
            let Some(route) = self.gx_store_notification_feed_route(&machine) else {
                continue;
            };
            let Some((op_id, _)) = self.gx_store.notifications.begin_op(
                &machine,
                PendingFeedOpKind::MarkRead(ids.clone()),
                Vec::new(),
            ) else {
                continue;
            };
            cx.spawn(async move |this, cx| {
                let final_message = if let Some(message) = update_notification_feed(
                    route.clone(),
                    json!({ "action": "markShownRead", "notificationIds": ids }),
                )
                .await
                {
                    Some(message)
                } else {
                    let mut last = None;
                    for id in ids {
                        let marked = update_notification_feed(
                            route.clone(),
                            json!({ "action": "markRead", "notificationId": id }),
                        )
                        .await;
                        last = marked.or(last);
                    }
                    last
                };
                let _ = this.update(cx, |this, cx| {
                    this.gx_store
                        .notifications
                        .finish_op(&machine, op_id, final_message);
                    this.gx_store_publish_notification_feeds(cx);
                });
            })
            .detach();
        }
    }

    /// The bell opened or closed: every online computer reads its "finished" rows. A computer on an
    /// older gxserver refuses `markFinishedSeen`, so its unread finished rows (as the bell holds
    /// them) are marked read one by one instead, which is what the badge needs to drop there too;
    /// that older path also clears those sessions' own marks, as a mark-read always did.
    fn gx_store_mark_finished_notifications_seen(
        &mut self,
        tab: NotificationFeedTab,
        cx: &mut gpui::Context<Self>,
    ) {
        for machine in self.gx_store_notification_machines_on(tab) {
            let Some(route) = self.gx_store_notification_feed_route(&machine) else {
                continue;
            };
            cx.spawn(async move |this, cx| {
                if let Some(message) = update_notification_feed(
                    route.clone(),
                    json!({ "action": "markFinishedSeen" }),
                )
                .await
                {
                    let _ = this.update(cx, |this, cx| {
                        this.gx_store_store_notification_feed(machine, message, cx);
                    });
                    return;
                }
                let finished: Vec<String> = this
                    .update(cx, |this, _| {
                        this.notification_feed_state
                            .items
                            .iter()
                            .filter(|item| {
                                item.machine == machine
                                    && item.kind == crate::notification_feed::GpuiNotificationFeedKind::Finished
                                    && !item.read
                                    && !item.awaiting_approval
                            })
                            .map(|item| item.id.clone())
                            .collect()
                    })
                    .unwrap_or_default();
                let mut last = None;
                for id in finished {
                    let marked = update_notification_feed(
                        route.clone(),
                        json!({ "action": "markRead", "notificationId": id }),
                    )
                    .await;
                    last = marked.or(last);
                }
                if let Some(message) = last {
                    let _ = this.update(cx, |this, cx| {
                        this.gx_store_store_notification_feed(machine, message, cx);
                    });
                }
            })
            .detach();
        }
    }

    /// A bell row's Remove: removes the paired device it names on the row's computer, which ends
    /// its Easy Connect and its token there (CDXC:RemotePairing 2026-11-12 in the server's
    /// notification_feed/security_actions.rs).
    pub(crate) fn gx_store_remove_notification_device(
        &mut self,
        machine: MachineId,
        device_id: String,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(route) = self.gx_store_notification_feed_route(&machine) else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let Some(message) = remove_notification_device(route, device_id).await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.gx_store_store_notification_feed(machine, message, cx);
            });
        })
        .detach();
    }

    /// One read per online computer, each answering with its computer.
    fn gx_store_read_every_notification_feed(
        &self,
    ) -> Vec<impl std::future::Future<Output = (MachineId, Option<Value>)> + use<>> {
        self.gx_store_online_notification_machines()
            .into_iter()
            .filter_map(|machine| {
                let route = self.gx_store_notification_feed_route(&machine)?;
                Some(async move { (machine, read_notification_feed(route).await) })
            })
            .collect()
    }

    fn gx_store_run_notification_feed_op(
        &mut self,
        machine: MachineId,
        route: Option<crate::app::model::GpuiRemoteGxserverRequestTarget>,
        op_id: u64,
        params: Value,
        error_title: &'static str,
        cx: &mut gpui::Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            let message = update_notification_feed(route, params).await;
            let _ = this.update(cx, |this, cx| {
                let ok = this
                    .gx_store
                    .notifications
                    .finish_op(&machine, op_id, message);
                this.gx_store_publish_notification_feeds(cx);
                if !ok {
                    this.dispatch_gpui_app_modal_toast(
                        "error",
                        error_title,
                        "Ghostex could not be reached.",
                        cx,
                    );
                }
            });
        })
        .detach();
    }

    /// "I am not done with this one; come back to it last." The focused session's newest row goes
    /// to the back of its computer's unread queue, then the jump opens whatever is now next across
    /// every computer, unless that is the same session.
    fn gx_store_defer_notification(&mut self, cx: &mut gpui::Context<Self>) {
        let deferred = self
            .gx_store
            .core
            .focus()
            .focused_session
            .as_ref()
            .and_then(|session| {
                let route = self.gx_store_notification_feed_route(&session.machine)?;
                Some((session.machine.clone(), session.session_id.clone(), route))
            });
        let Some((machine, session_id, route)) = deferred else {
            // Nothing to defer: jump from every computer's fresh feed.
            self.gx_store_notification_feed_command(
                NotificationFeedCommand::JumpToLatestUnread,
                None,
                NotificationFeedTab::All,
                cx,
            );
            return;
        };
        cx.spawn(async move |this, cx| {
            let message = update_notification_feed(
                route,
                json!({ "action": "deferUnread", "sessionId": session_id }),
            )
            .await;
            let _ = this.update(cx, |this, cx| {
                // A failed deferral does nothing more.
                let Some(message) = message else {
                    return;
                };
                let merged = this.gx_store_store_notification_feed(machine.clone(), message, cx);
                let target =
                    merged_notification_feed_jump_target(&merged, Some((&machine, &session_id)))
                        .and_then(OpenTarget::from_message_item);
                if let Some(target) = target {
                    this.gx_store_open_notification(target, true, cx);
                }
            });
        })
        .detach();
    }

    /// The row the merged feed names next, from the state the bell holds.
    fn gx_store_next_unread_notification(&self) -> Option<OpenTarget> {
        let state = &self.notification_feed_state;
        let next = state.next_unread_id.as_ref()?;
        state
            .items
            .iter()
            .find(|item| &item.id == next && item.machine == state.next_unread_machine)
            .map(OpenTarget::from_feed_item)
    }

    /// Focuses the row's session and reveals it in the sidebar, the same way a sidebar click on
    /// that session does (a remote one opens on its computer). When `mark_read` is true (jump
    /// hotkeys outside the bell panel), the row is marked read first and attention is acknowledged;
    /// when `mark_read` is false (clicking a row inside the bell panel), the row stays unread and
    /// highlighted until the user marks it read manually or closes the bell popup. An account row
    /// on this computer opens its account instead, and a security row opens Settings > Permissions
    /// on its log, unfolded.
    fn gx_store_open_notification(
        &mut self,
        target: OpenTarget,
        mark_read: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        if !mark_read {
            if target.storage {
                self.show_takeover_page(crate::app::claude_web::TakeoverPage::Storage, cx);
                return;
            }
            if target.share_links {
                if target.machine.is_local() {
                    self.open_gpui_settings_tab_from_new_thread_picker("sharing", cx);
                }
                return;
            }
            if target.feedback {
                if target.machine.is_local() {
                    self.open_gpui_feedback_modal(true, cx);
                }
                return;
            }
            if let Some(tab) = target.settings_tab {
                if target.machine.is_local() {
                    self.open_gpui_settings_tab_from_new_thread_picker(tab, cx);
                }
                return;
            }
            if target.computer_load {
                self.open_computer_load_notification(
                    &computer_load_machine_id(&target.machine),
                    cx,
                );
                return;
            }
            if target.security {
                if target.machine.is_local() {
                    self.open_gpui_settings_security_log(cx);
                }
                return;
            }
            if let Some(account_id) = target.account_id {
                if target.machine.is_local() {
                    self.open_account_notification(&account_id, cx);
                }
                return;
            }
            let session = self.resolve_notification_open_session(&target);
            self.gx_store_show_session_on_its_machine(
                &session,
                RowFocusOptions {
                    skip_acknowledge_attention: true,
                    ..RowFocusOptions::default()
                },
                cx,
            );
            if target.needs_input {
                self.request_open_notification_ask_details(&session.to_sidebar_session_id(), cx);
            }
            return;
        }
        let Some(route) = self.gx_store_notification_feed_route(&target.machine) else {
            return;
        };
        let mark_read = json!({
            "action": "markRead",
            "notificationId": target.notification_id,
        });
        if target.storage {
            let machine = target.machine;
            cx.spawn(async move |this, cx| {
                let marked = update_notification_feed(route, mark_read).await;
                let _ = this.update(cx, |this, cx| {
                    if let Some(message) = marked {
                        this.gx_store_store_notification_feed(machine.clone(), message, cx);
                    }
                    this.show_takeover_page(crate::app::claude_web::TakeoverPage::Storage, cx);
                });
            })
            .detach();
            return;
        }
        // A remote computer's links are in the Settings on that computer.
        if target.share_links {
            let machine = target.machine;
            cx.spawn(async move |this, cx| {
                let marked = update_notification_feed(route, mark_read).await;
                let _ = this.update(cx, |this, cx| {
                    if let Some(message) = marked {
                        this.gx_store_store_notification_feed(machine.clone(), message, cx);
                    }
                    if machine.is_local() {
                        this.open_gpui_settings_tab_from_new_thread_picker("sharing", cx);
                    }
                });
            })
            .detach();
            return;
        }
        if target.computer_load {
            let machine = target.machine;
            cx.spawn(async move |this, cx| {
                let marked = update_notification_feed(route, mark_read).await;
                let _ = this.update(cx, |this, cx| {
                    if let Some(message) = marked {
                        this.gx_store_store_notification_feed(machine.clone(), message, cx);
                    }
                    this.open_computer_load_notification(&computer_load_machine_id(&machine), cx);
                });
            })
            .detach();
            return;
        }
        if target.feedback {
            let machine = target.machine;
            cx.spawn(async move |this, cx| {
                let marked = update_notification_feed(route, mark_read).await;
                let _ = this.update(cx, |this, cx| {
                    if let Some(message) = marked {
                        this.gx_store_store_notification_feed(machine.clone(), message, cx);
                    }
                    if machine.is_local() {
                        this.open_gpui_feedback_modal(true, cx);
                    }
                });
            })
            .detach();
            return;
        }
        // Like the links: a remote computer's updates and computers are in the Settings there.
        if let Some(tab) = target.settings_tab {
            let machine = target.machine;
            cx.spawn(async move |this, cx| {
                let marked = update_notification_feed(route, mark_read).await;
                let _ = this.update(cx, |this, cx| {
                    if let Some(message) = marked {
                        this.gx_store_store_notification_feed(machine.clone(), message, cx);
                    }
                    if machine.is_local() {
                        this.open_gpui_settings_tab_from_new_thread_picker(tab, cx);
                    }
                });
            })
            .detach();
            return;
        }
        // A security row opens this computer's Settings > Permissions; a remote computer's is only
        // marked read (its log is read on that computer).
        if target.security {
            let machine = target.machine;
            cx.spawn(async move |this, cx| {
                let marked = update_notification_feed(route, mark_read).await;
                let _ = this.update(cx, |this, cx| {
                    if let Some(message) = marked {
                        this.gx_store_store_notification_feed(machine.clone(), message, cx);
                    }
                    if machine.is_local() {
                        this.open_gpui_settings_security_log(cx);
                    }
                });
            })
            .detach();
            return;
        }
        if let Some(account_id) = target.account_id {
            let machine = target.machine;
            cx.spawn(async move |this, cx| {
                let marked = update_notification_feed(route, mark_read).await;
                let _ = this.update(cx, |this, cx| {
                    if let Some(message) = marked {
                        this.gx_store_store_notification_feed(machine.clone(), message, cx);
                    }
                    if machine.is_local() {
                        this.open_account_notification(&account_id, cx);
                    }
                });
            })
            .detach();
            return;
        }
        let session = self.resolve_notification_open_session(&target);
        let needs_input = target.needs_input;
        let machine = target.machine;
        cx.spawn(async move |this, cx| {
            let marked = update_notification_feed(route, mark_read).await;
            let _ = this.update(cx, |this, cx| {
                if let Some(message) = marked {
                    this.gx_store_store_notification_feed(machine.clone(), message, cx);
                }
                // CDXC:Notifications 2026-10-18 DECISION:
                // User: "when i click on a notification from another machine please switch the sidebar to show that other machine". The switch, the focus and the reveal are one shared step (gx_store/activation_focus.rs) that an OS banner's click takes too (issue #401: the banner used to focus only).
                this.gx_store_show_session_on_its_machine(&session, RowFocusOptions::default(), cx);
                if needs_input {
                    this.request_open_notification_ask_details(
                        &session.to_sidebar_session_id(),
                        cx,
                    );
                }
            });
        })
        .detach();
    }

    /// Resolves a notification row's raw ids into the sidebar's `SessionKey`: the session's
    /// CURRENT project when the daemon lists it, else the row's own, so a session the list does
    /// not draw still resolves.
    fn resolve_notification_open_session(&self, target: &OpenTarget) -> SessionKey {
        self.gx_store
            .core
            .presentation()
            .loaded(&target.machine)
            .and_then(|loaded| {
                loaded
                    .server_sessions()
                    .find(|session| session.session_id == target.session_id)
                    .map(|session| SessionKey {
                        machine: target.machine.clone(),
                        project_id: session.project_id.clone(),
                        session_id: session.session_id.clone(),
                    })
            })
            .unwrap_or_else(|| SessionKey {
                machine: target.machine.clone(),
                project_id: target.project_id.clone(),
                session_id: target.session_id.clone(),
            })
    }
}
