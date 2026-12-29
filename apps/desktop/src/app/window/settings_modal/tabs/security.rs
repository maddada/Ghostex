//! What agents did and What always asks you on Settings > Agent Permissions (formerly the Security
//! page), and Ghostex in permission prompts: the newest changes by agents with this computer's
//! activity log under them (`/api/securityLog`, server/src/audit/), then how the user approves and
//! every kind of request that always asks. The log is read when Permissions opens and every
//! 10 seconds while it is the open page; it is one row that says how many entries there are and
//! whether the chain is intact, with Open log for the entries in a dialog. A broken chain is the
//! first card of the page.
//!
//! CDXC:Security 2026-11-08 DECISION:
//! User (Q1724, GitHub #495): an append-only, hash-chained log "in Settings > Security, and a notification for every sensitive action. Who (session, device), what, when; you notice in real time."
//!
//! CDXC:Permissions 2026-12-08 DECISION:
//! User (Q795): merge Security into one Permissions page. These sections moved onto Permissions below what agents may do, and the Security page left the rail; its `security` id opens Permissions (model.rs `from_id`). Supersedes the 2026-12-06 Open Permissions line that kept the two apart (Q711).
//! SEE-ALSO: server/src/audit/ (the log and its check), packages/settings-catalog/src/pages/security.rs (its search rows), apps/desktop/src/app/gx_store/notifications/commands.rs (a security row in the bell opens this page).
use super::super::catalog::SettingOption;
use super::super::fields::{
    ButtonVariant, FieldStates, ListItemStatus, LogDialogHandle, RowCardTone, SettingsPage,
    info_button, open_log_dialog, row_card, settings_button, settings_list_item,
    settings_list_item_wrapped, settings_log_dialog, settings_log_row, settings_note_row,
    settings_section, settings_segmented,
};
use super::super::model::SettingsTabId;
use super::super::page::PageBlock;
use super::super::palette::SettingsPalette;
use super::super::store::{SettingsStore, store_gxserver_rpc};
use crate::app::window::native_modal_kit::{NoticeAction, bind_press, tr_text};
use gpui::{
    AnyElement, App, AppContext as _, Context, Div, Entity, IntoElement, ParentElement as _,
    Styled as _, Task, Window, div, px,
};
use gpui_component::h_flex;
use serde_json::{Value, json};
use std::time::Duration;

mod agent_changes;

const CALL_TIMEOUT: Duration = Duration::from_secs(10);
const REFRESH_EVERY: Duration = Duration::from_secs(10);
const SHOWN_ENTRIES: u64 = 200;
const LOG_DESCRIPTION: &str = "The important ones also show in the bell and on your paired phones.";

/// The sections Settings > Permissions draws at its bottom (`SecurityTab::blocks`).
pub(super) fn security_sections(
    store: &Entity<SettingsStore>,
    cx: &mut App,
) -> Entity<SecurityTab> {
    cx.new(|cx| SecurityTab::new(store.clone(), cx))
}

pub(crate) struct SecurityTab {
    store: Entity<SettingsStore>,
    fields: FieldStates,
    /// The last `/api/securityLog` `check`: whether the chain is intact and how many entries.
    check: Option<Value>,
    /// The newest entries, newest first: read only while the log's dialog is open.
    entries: Option<std::sync::Arc<Vec<Value>>>,
    error: Option<String>,
    /// What agents changed in Ghostex, newest first (agent_changes.rs).
    changes: agent_changes::AgentChanges,
    was_active: bool,
    /// The log's dialog while it is open. Plain view state: closed each time Settings opens, and
    /// opened by a deep link to the log (the bell's security rows).
    log_dialog: Option<LogDialogHandle>,
    _refresh: Option<Task<()>>,
}

impl SettingsPage for SecurityTab {
    fn settings_store(&self) -> &Entity<SettingsStore> {
        &self.store
    }

    fn field_states(&mut self) -> &mut FieldStates {
        &mut self.fields
    }
}

/// "12 Nov, 14:05" in local time.
fn when(at_ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(at_ms)
        .map(|at| {
            at.with_timezone(&chrono::Local)
                .format("%-d %b, %H:%M")
                .to_string()
        })
        .unwrap_or_default()
}

/// What the entry's outcome means, and how its dot is drawn.
pub(crate) fn outcome_words(outcome: &str) -> (&'static str, ListItemStatus) {
    match outcome {
        "done" => ("Done", ListItemStatus::Success),
        "approved" => ("Approved by you", ListItemStatus::Success),
        "pending" => ("Waiting for your approval", ListItemStatus::Warning),
        "denied" => ("You said no", ListItemStatus::Neutral),
        "refused" => ("Refused", ListItemStatus::Warning),
        "failed" => ("Failed", ListItemStatus::Warning),
        "allowed" => ("Allowed", ListItemStatus::Neutral),
        // How an approval request ended (server/security_http.rs `note_request_event`).
        "expired" => ("Expired", ListItemStatus::Neutral),
        "replaced" => ("Replaced", ListItemStatus::Neutral),
        "withdrawn" => ("Withdrawn", ListItemStatus::Neutral),
        _ => ("Recorded", ListItemStatus::Neutral),
    }
}

/// One line under an entry's title: how it ended, who asked, what it was about, when.
pub(crate) fn entry_detail(entry: &Value) -> String {
    let (outcome, _) = outcome_words(entry["outcome"].as_str().unwrap_or_default());
    let mut parts = vec![outcome.to_string()];
    // A request's own outcome line (`approval.*`) says how it ended in its reason; who asked is
    // on the request's own line.
    if !entry["action"]
        .as_str()
        .is_some_and(|action| action.starts_with("approval."))
    {
        parts.push(format!(
            "asked by {}",
            entry
                .pointer("/actor/label")
                .and_then(Value::as_str)
                .unwrap_or("unknown")
        ));
    }
    if let Some(target) = entry["target"].as_str() {
        parts.push(target.to_string());
    }
    if let Some(reason) = entry["reason"].as_str() {
        parts.push(reason.to_string());
    }
    parts.push(when(entry["atMs"].as_i64().unwrap_or_default()));
    parts.join(" \u{b7} ")
}

impl SecurityTab {
    fn new(store: Entity<SettingsStore>, cx: &mut Context<Self>) -> Self {
        cx.observe(&store, |page: &mut Self, store, cx| {
            let active = store.read(cx).active_tab() == SettingsTabId::Permissions;
            if active && !page.was_active {
                page.reload(cx);
            }
            page.was_active = active;
            cx.notify();
        })
        .detach();
        let refresh = cx.spawn(async move |page, cx| {
            loop {
                let _ = page.update(cx, |page, cx| {
                    if page.store.read(cx).active_tab() == SettingsTabId::Permissions {
                        page.reload(cx);
                    }
                });
                cx.background_executor().timer(REFRESH_EVERY).await;
            }
        });
        Self {
            store,
            fields: FieldStates::default(),
            check: None,
            entries: None,
            error: None,
            changes: Default::default(),
            was_active: true,
            log_dialog: None,
            _refresh: Some(refresh),
        }
    }

    /// Reads the chain check (the row's summary and its broken-chain warning), and the newest
    /// entries too while the log's dialog is open.
    fn reload(&mut self, cx: &mut Context<Self>) {
        if !self.store.read(cx).request().gxserver_rpc_available {
            self.error = Some("Ghostex's background service is not reachable.".to_string());
            cx.notify();
            return;
        }
        self.reload_agent_changes(cx);
        let this = cx.weak_entity();
        let limit = if self.log_dialog.is_some() {
            SHOWN_ENTRIES
        } else {
            0
        };
        store_gxserver_rpc(
            &self.store.clone(),
            "/api/securityLog",
            json!({ "limit": limit }),
            CALL_TIMEOUT,
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    match result {
                        Ok(mut answer) => {
                            page.check = answer.get_mut("check").map(Value::take);
                            if limit > 0 {
                                page.entries = Some(std::sync::Arc::new(
                                    answer["entries"].as_array().cloned().unwrap_or_default(),
                                ));
                            }
                            page.error = None;
                        }
                        Err(error) => page.error = Some(error),
                    }
                    cx.notify();
                });
            },
            cx,
        );
    }

    /// "Approve with: One click / Touch ID or password" (`approvalsRequirePresence`, off by
    /// default; CDXC:Security 2026-11-10 in packages/settings-catalog/src/pages/security.rs). The
    /// approving device checks it before it sends the plain approval (`owner_security`).
    ///
    /// CDXC:Security 2026-12-28 DECISION:
    /// User (Q5 of the page of layouts for Agent Permissions): "short", and "have an i next to approve wit that gives the text as today but in 2 paragraphs and bit cleaned up". The row says in one line what the picked choice does; the i, which always shows, has the whole text: one paragraph for each choice. Supersedes 2026-11-10, which put the whole text in the card "so the page doesn't look so empty".
    fn approve_with_row(
        &mut self,
        p: &SettingsPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // CDXC:Settings 2026-11-26 SEE-ALSO: two named choices instead of a switch (Q5019) is on
        // `bool_segmented_field` in fields/segmented.rs.
        let (secure, asks_line, asks_text) = if cfg!(target_os = "macos") {
            (
                "Touch ID or password",
                "Your Mac asks for Touch ID or your password, your phone for Face ID or your fingerprint",
                "Touch ID or password: when you press Approve, Ghostex asks for Touch ID or your Mac password first, and your phone for Face ID or your fingerprint. This counts for every device that approves for this computer.",
            )
        } else if cfg!(target_os = "windows") {
            (
                "Windows Hello or password",
                "Windows asks for Hello or your password, your phone for Face ID or your fingerprint",
                "Windows Hello or password: when you press Approve, Ghostex asks for Windows Hello or your Windows password first, and your phone for Face ID or your fingerprint. This counts for every device that approves for this computer.",
            )
        } else {
            (
                "Password",
                "This computer asks for your password, your phone for Face ID or your fingerprint",
                "Password: when you press Approve, Ghostex asks for your password first, and your phone for Face ID or your fingerprint. This counts for every device that approves for this computer.",
            )
        };
        let key = "approvalsRequirePresence";
        let checked = self.store.read(cx).values().bool(key);
        let options = [
            SettingOption {
                label: "One click".to_string(),
                value: "off".to_string(),
            },
            SettingOption {
                label: secure.to_string(),
                value: "on".to_string(),
            },
        ];
        let control = settings_segmented(
            p,
            "approvalsRequirePresence",
            &options,
            Some(if checked { "on" } else { "off" }),
            move |page: &mut Self, next, _window, cx| {
                let store = page.store.clone();
                store.update(cx, |store, cx| {
                    store.update_setting(key, json!(next == "on"), cx)
                });
            },
            cx,
        );
        let info = info_button(
            p,
            "approve-with-info",
            "About Approve with",
            vec![
                "One click: Approve on a card goes through at once. The card can be about a new phone or computer, a guest's message in Collab, or an agent that wants to turn on Easy Connect.".into(),
                asks_text.into(),
            ],
            window,
            cx,
        );
        let title = h_flex()
            .items_center()
            .gap(px(4.0))
            .child(tr_text("Approve with"))
            .child(info);
        let line = if checked {
            asks_line
        } else {
            "Approve goes through at once, here and on your phone"
        };
        settings_list_item_wrapped(
            p,
            title,
            div().child(tr_text(line)).into_any_element(),
            Some(control),
        )
    }

    /*
    CDXC:Security 2026-12-09 DECISION:
    User, on the long Settings pages that show a log: "we can move those logs to a pop up modal btw would be fine with me". The log is one row, "Activity log" with a quiet summary ("2,110 entries, intact") and Open log, which shows the entries in a dialog (CDXC:Settings 2026-12-09 in fields/log_dialog.rs). Since the layout the user picked on 2026-12-28 it is the last row of What agents did, and a broken chain's warning is the first card of the page. The bell's security rows open the page with the dialog open. Supersedes the 2026-12-06 fold that unfolded the entries on the page (which itself replaced the 2026-11-10 Q2173 switch); `securityLogsEnabled` stays retired, and a settings file or older client that still has it is ignored.
    */
    fn log_row(&mut self, p: &SettingsPalette, cx: &mut Context<Self>) -> AnyElement {
        let check = self.check.as_ref();
        let intact = check.is_some_and(|check| check["intact"].as_bool() == Some(true));
        let count = check.and_then(|check| check["entries"].as_u64());
        let summary = match (check, count) {
            _ if self.error.is_some() => "Couldn't read it".to_string(),
            (None, _) => "Reading\u{2026}".to_string(),
            (Some(_), count) => {
                let count = count.unwrap_or(0);
                let entries = if count == 1 {
                    "1 entry".to_string()
                } else {
                    format!("{} entries", thousands(count))
                };
                if intact {
                    format!("{entries}, intact")
                } else {
                    entries
                }
            }
        };
        settings_log_row(
            p,
            "security-log-open",
            "Activity log",
            summary,
            |page: &mut Self, window, cx| page.open_log(window, cx),
            cx,
        )
    }

    /// The log's chain is broken: a warning with no Dismiss, for it is about security.
    pub(super) fn log_changed_card(
        &self,
        p: &SettingsPalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let check = self.check.as_ref()?;
        if check["intact"].as_bool() == Some(true) {
            return None;
        }
        Some(
            row_card("security-log-changed", RowCardTone::Warning, "The activity log was changed")
                .body("Something on this computer edited the log after Ghostex wrote it. Check what happened before trusting the entries.")
                .detail(Some(
                    check
                        .pointer("/problem/message")
                        .and_then(Value::as_str)
                        .unwrap_or("The chain is broken.")
                        .to_string(),
                ))
                .action(NoticeAction::secondary(
                    "Open log",
                    bind_press(cx, |page: &mut Self, window, cx| page.open_log(window, cx)),
                ))
                .render(p),
        )
    }

    pub(super) fn open_log(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.log_dialog.is_none() {
            self.log_dialog = Some(open_log_dialog(window, cx));
            self.reload(cx);
            cx.notify();
        }
    }

    /// The log's dialog: the error and Try again, then every entry, newest first.
    fn log_dialog(
        &mut self,
        p: &SettingsPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let handle = self.log_dialog.clone()?;
        let banner = self.error.clone().map(|error| {
            let retry = settings_button(
                p,
                "security-retry",
                "Try again",
                Some("modals/settings/refresh.svg"),
                ButtonVariant::Outline,
                false,
                None,
                |page: &mut Self, _window, cx| page.reload(cx),
                cx,
            );
            settings_list_item(
                p,
                Some(ListItemStatus::Warning),
                None,
                "Couldn't read the activity log",
                Some(
                    div()
                        .child(crate::app::screenshot_mode::masked_string(error))
                        .into_any_element(),
                ),
                Some(retry),
            )
        });
        let entries = self.entries.clone();
        let count = match &entries {
            None if banner.is_none() => 1,
            None => 0,
            Some(list) if list.is_empty() => 1,
            Some(list) => list.len(),
        };
        let palette = *p;
        Some(settings_log_dialog(
            p,
            "security-log-dialog",
            &handle,
            "Activity log",
            Some(LOG_DESCRIPTION.into()),
            banner,
            count,
            move |index, _window, _cx| match &entries {
                None => settings_note_row(&palette, "Reading the activity log\u{2026}"),
                Some(list) if list.is_empty() => settings_note_row(
                    &palette,
                    "Nothing yet. Pairing a phone, Easy Connect changes, sharing a chat and the other sensitive actions show here.",
                ),
                Some(list) => {
                    let entry = &list[index];
                    let (_, status) = outcome_words(entry["outcome"].as_str().unwrap_or_default());
                    settings_list_item(
                        &palette,
                        Some(status),
                        None,
                        // Broadcast mode masks hosts, devices and codes in the log (CDXC:ScreenshotMode 2026-12-16 in app/screenshot_mode.rs).
                        crate::app::screenshot_mode::masked_string(
                            entry["summary"]
                                .as_str()
                                .unwrap_or("Sensitive action")
                                .to_string(),
                        ),
                        Some(
                            div()
                                .child(crate::app::screenshot_mode::masked_string(
                                    entry_detail(entry).to_string(),
                                ))
                                .into_any_element(),
                        ),
                        None,
                    )
                }
            },
            None,
            |page: &mut Self, _window, cx| {
                page.log_dialog = None;
                page.entries = None;
                cx.notify();
            },
            window,
            cx,
        ))
    }

    /*
    CDXC:Security 2026-11-10 DECISION:
    User (Q2173): Settings > Security (since Q795 Settings > Permissions) shows a short read-only list of what asks for an Approve under today's rule, one line each in the app's own words. The lines are `ghostex_gx_protocol::approval::STILL_ASKS`, the same list gxserver's rule reads (server/src/security/policy.rs), so the page can't drift from the code. On 2026-12-28 the user kept the whole list on the page (Q4 "on page", over one row that opens it).
    */
    /// What always asks you: how the user approves, then one row per line of
    /// `approval::STILL_ASKS`, first what only an agent's request asks for.
    fn always_asks_section(
        &mut self,
        p: &SettingsPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        use ghostex_gx_protocol::approval::{AsksWhen, STILL_ASKS, STILL_ASKS_CLOSING};
        let mut rows = vec![self.approve_with_row(p, window, cx)];
        let lines = |asks: AsksWhen| {
            STILL_ASKS
                .iter()
                .filter(move |(_, when, _)| *when == asks)
                .map(|(_, _, line)| settings_list_item(p, None, None, tr_text(*line), None, None))
        };
        rows.extend(lines(AsksWhen::AgentAsks));
        rows.extend(lines(AsksWhen::Always));
        rows.push(settings_note_row(p, STILL_ASKS_CLOSING));
        settings_section(
            p,
            "What always asks you",
            Some("At every level, also on Skip permissions.".into()),
            None,
            rows,
        )
    }
}

/// "2,110": a count with thousands separators.
fn thousands(count: u64) -> String {
    let digits = count.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/*
CDXC:HelperNames 2026-11-21 DECISION:
User: people meet Ghostex's helpers by name in macOS and Windows permission prompts and hesitate to
approve something they can't tie to Ghostex ("Ghostex Sessions", or "zmx" from older builds). This
section says what each name is, that rows named zmx or gxserver are left over from Ghostex before
10.46 (when the helpers became the "Ghostex Server" and "Ghostex Sessions" apps), and that Keep
Awake and Remote Login ask for the password in a dialog that names Ghostex. macOS and Windows
only (`helperNames` in packages/settings-catalog/src/availability.rs); Linux asks nothing of them.
SEE-ALSO: apps/desktop/scripts/package-macos-gxserver-bundles.sh, server/build_windows_version.rs.
*/
/// "Ghostex in permission prompts": what the helper names in system prompts are.
pub(super) fn helper_names_section(p: &SettingsPalette) -> Option<Div> {
    let (server, sessions, closing) = if cfg!(target_os = "macos") {
        (
            "Ghostex's background service. It opens your project folders and serves your phone and other computers, so macOS may ask whether Ghostex Server can read Documents, Desktop or Downloads, or reach your local network.",
            "Keeps your terminals and agents running, even while the app is closed. Anything run in a session (an agent, a script, a browser) asks through it, so macOS names Ghostex Sessions when that program wants a folder, the local network or another app.",
            "Both show the Ghostex icon and are signed by Ghostex's developer. Rows named zmx or gxserver in System Settings > Privacy & Security are left over from Ghostex before 10.46 and can be removed. Keep Awake and Remote Login ask for your password in a dialog that names Ghostex.",
        )
    } else if cfg!(target_os = "windows") {
        (
            "Ghostex's background service (gxserver.exe). Windows Firewall may ask to let it accept connections from your phone and other computers.",
            "Keeps your terminals and agents running (wmx.exe). Programs you run in a session ask Windows for their own permissions under their own names.",
            "Both are signed by Ghostex's developer. Older Ghostex versions showed them as gxserver.exe and wmx.exe.",
        )
    } else {
        return None;
    };
    let rows = vec![
        settings_list_item_wrapped(
            p,
            "Ghostex Server",
            div().child(server).into_any_element(),
            None,
        ),
        settings_list_item_wrapped(
            p,
            "Ghostex Sessions",
            div().child(sessions).into_any_element(),
            None,
        ),
        settings_note_row(p, closing),
    ];
    settings_section(p, "Ghostex in permission prompts", None, None, rows)
}

impl SecurityTab {
    /// What agents did and What always asks you, for the Permissions page: each shows while a
    /// search matches it, or always with no search.
    pub(super) fn blocks(
        &mut self,
        p: &SettingsPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<PageBlock> {
        let search = self.store.read(cx).tab_search(SettingsTabId::Permissions);
        let shown = |section: &str| {
            let result = search.section(section);
            !result.is_searching || result.has_visible()
        };
        let mut blocks: Vec<PageBlock> = Vec::new();
        if shown("agentChanges") {
            let mut rows = self.agent_change_rows(p, cx);
            rows.push(self.log_row(p, cx));
            blocks.extend(
                settings_section(p, "What agents did", None, None, rows)
                    .map(|section| PageBlock::section("agentChanges", section)),
            );
        }
        if shown("stillAsks")
            && let Some(section) = self.always_asks_section(p, window, cx)
        {
            blocks.push(PageBlock::section("stillAsks", section));
        }
        if let Some(dialog) = self.log_dialog(p, window, cx) {
            blocks.push(PageBlock::plain(dialog));
        }
        blocks
    }
}
