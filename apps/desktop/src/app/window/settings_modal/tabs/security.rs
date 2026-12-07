//! Settings > Security: this computer's security log (`/api/securityLog`, server/src/audit/),
//! read when the page opens and every 10 seconds while it is the open page. The log is a fold whose
//! row says how many entries there are and whether the chain is intact; a broken chain is drawn as
//! a warning with what broke, folded or not.
//!
//! CDXC:Security 2026-11-08 DECISION:
//! User (Q1724, GitHub #495): an append-only, hash-chained log "in Settings > Security, and a notification for every sensitive action. Who (session, device), what, when; you notice in real time."
//! SEE-ALSO: server/src/audit/ (the log and its check), packages/settings-catalog/src/pages/security.rs (its search rows), apps/desktop/src/app/gx_store/notifications/commands.rs (a security row in the bell opens this page).
use super::super::super::native_modal_kit::hsla;
use super::super::catalog::SettingOption;
use super::super::fields::notice::{is_service_unreachable, service_unreachable_state};
use super::super::fields::{
    ButtonVariant, FieldStates, FoldFrame, FoldRow, ListItemStatus, SettingsPage, settings_button,
    settings_fold_row, settings_list_item, settings_list_item_wrapped,
    settings_list_item_wrapped_with_status, settings_note_row, settings_section,
    settings_segmented, static_note,
};
use super::super::model::SettingsTabId;
use super::super::page::{PageBlock, settings_page};
use super::super::palette::SettingsPalette;
use super::super::rail::{rail_pages, render_no_matches};
use super::super::store::{SettingsStore, store_gxserver_rpc};
use gpui::{
    AnyElement, AnyView, App, AppContext as _, Context, Div, Entity, IntoElement,
    ParentElement as _, Render, Styled as _, Task, Window, div, px,
};
use gpui_component::h_flex;
use serde_json::{Value, json};
use std::time::Duration;

const CALL_TIMEOUT: Duration = Duration::from_secs(10);
const REFRESH_EVERY: Duration = Duration::from_secs(10);
const SHOWN_ENTRIES: u64 = 200;
const LOG_DESCRIPTION: &str = "The important ones also show in the bell and on your paired phones.";

pub(crate) fn security_tab_view(store: &Entity<SettingsStore>, cx: &mut App) -> AnyView {
    cx.new(|cx| SecurityTab::new(store.clone(), cx)).into()
}

pub(crate) struct SecurityTab {
    store: Entity<SettingsStore>,
    fields: FieldStates,
    /// The last `/api/securityLog` `check`: whether the chain is intact and how many entries.
    check: Option<Value>,
    /// The newest entries, newest first: read only while the log is unfolded.
    entries: Option<Vec<Value>>,
    error: Option<String>,
    was_active: bool,
    /// Whether the log's fold is open. Plain view state: folded each time Settings opens, and
    /// opened by a deep link to the log (the bell's security rows).
    log_open: bool,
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
            let active = store.read(cx).active_tab() == SettingsTabId::Security;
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
                    if page.store.read(cx).active_tab() == SettingsTabId::Security {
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
            was_active: true,
            log_open: false,
            _refresh: Some(refresh),
        }
    }

    /// Reads the chain check (the folded row's summary and its broken-chain warning), and the
    /// newest entries too while the log is unfolded.
    fn reload(&mut self, cx: &mut Context<Self>) {
        if !self.store.read(cx).request().gxserver_rpc_available {
            self.error = Some("Ghostex's background service is not reachable.".to_string());
            cx.notify();
            return;
        }
        let this = cx.weak_entity();
        let limit = if self.log_open { SHOWN_ENTRIES } else { 0 };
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
                                page.entries =
                                    Some(answer["entries"].as_array().cloned().unwrap_or_default());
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

    /// One line pointing at Settings > Permissions, where what agents may do without asking is.
    fn permissions_link(&mut self, p: &SettingsPalette, cx: &mut Context<Self>) -> AnyElement {
        let open = settings_button(
            p,
            "security-open-permissions",
            "Open Permissions",
            Some("modals/settings/arrow-up-right.svg"),
            ButtonVariant::Outline,
            false,
            None,
            |page: &mut Self, _window, cx| {
                page.store.update(cx, |store, cx| {
                    store.set_active_tab(SettingsTabId::Permissions, cx)
                });
            },
            cx,
        );
        h_flex()
            .w_full()
            .gap(px(12.0))
            .items_center()
            .child(div().flex_1().min_w_0().child(static_note(
                p,
                "This page is about who can reach this computer. What agents may do without asking is on Settings > Permissions.",
                false,
            )))
            .child(open)
            .into_any_element()
    }

    /// "Approve with: One click / Touch ID or password" (`approvalsRequirePresence`, off by
    /// default; CDXC:Security 2026-11-10 in packages/settings-catalog/src/pages/security.rs). The
    /// approving device checks it before it sends the plain approval (`owner_security`).
    fn approvals_section(&mut self, p: &SettingsPalette, cx: &mut Context<Self>) -> Option<Div> {
        // CDXC:Settings 2026-11-26 SEE-ALSO: two named choices instead of a switch (Q5019) is on
        // `bool_segmented_field` in fields/segmented.rs.
        let (secure, description) = if cfg!(target_os = "macos") {
            (
                "Touch ID or password",
                "One click: Approve on a card (a new phone or computer, a guest's message in Collab, an agent turning on Easy Connect) goes through at once. Touch ID or password: Ghostex asks for Touch ID or your Mac password first, and your phone for Face ID or your fingerprint. It applies to every device that approves for this computer.",
            )
        } else if cfg!(target_os = "windows") {
            (
                "Windows Hello or password",
                "One click: Approve on a card (a new phone or computer, a guest's message in Collab, an agent turning on Easy Connect) goes through at once. Windows Hello or password: Ghostex asks for Windows Hello or your Windows password first, and your phone for Face ID or your fingerprint. It applies to every device that approves for this computer.",
            )
        } else {
            (
                "Password",
                "One click: Approve on a card (a new phone or computer, a guest's message in Collab, an agent turning on Easy Connect) goes through at once. Password: Ghostex asks for your password first, and your phone for Face ID or your fingerprint. It applies to every device that approves for this computer.",
            )
        };
        /*
        CDXC:Security 2026-11-10 DECISION:
        User, looking at this page: "please move the text we have under the tool tip for that toggle to be inside the actual card instead of in the tooltip so the page doesn't look so empty". This row shows its explanation as a line under its label, inside the card (the list-item style Secrets and Sync use), with no tooltip; other Settings rows keep the 9 Sep "description only in the tooltip" rule (fields/row.rs `setting_row`).
        */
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
        let row = settings_list_item_wrapped(
            p,
            "Approve with",
            div().child(description).into_any_element(),
            Some(control),
        );
        settings_section(p, "Approvals", None, None, vec![row])
    }

    /*
    CDXC:Security 2026-12-06 DECISION:
    User, of the "Show the security log" switch: "this is not a toggle why tf we show it as toggle?? please make it a collapse instead". The Log section is one fold, folded by default: a "Security log" row with a quiet summary ("2,110 entries, intact") and a chevron, and the whole row opens it; no switch and no Open log button. A broken chain's warning shows under the row even while it is folded. The bell's security rows open the page on the log, unfolded. Supersedes the 2026-11-10 Q2173 switch with Open log beside it (and the store's "only its log shows while Security logs is on"); `securityLogsEnabled` is retired, and a settings file or older client that still has it is ignored.
    */
    /// The log's fold row, the broken-chain warning, then (unfolded) every entry, newest first.
    fn log_section(&mut self, p: &SettingsPalette, cx: &mut Context<Self>) -> Option<Div> {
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
        let open = self.log_open;
        let mut rows = vec![settings_fold_row(
            p,
            FoldRow {
                id: "security-log-fold",
                label: "Security log",
                open,
                frame: FoldFrame::SectionRow,
                trailing: Some(
                    div()
                        .text_size(px(13.0))
                        .line_height(px(18.0))
                        .text_color(hsla(p.muted))
                        .child(summary)
                        .into_any_element(),
                ),
                held_open: None,
            },
            |page: &mut Self, _window, cx| {
                page.log_open = !page.log_open;
                if page.log_open {
                    page.reload(cx);
                }
                cx.notify();
            },
            cx,
        )];
        if let Some(check) = check.filter(|_| !intact) {
            // Wrapped: what broke and what to do must be read whole.
            rows.push(settings_list_item_wrapped_with_status(
                p,
                ListItemStatus::Warning,
                "The security log was changed",
                div()
                    .child(format!(
                        "{} Something on this computer edited the log after Ghostex wrote it: check what happened before trusting the entries.",
                        check
                            .pointer("/problem/message")
                            .and_then(Value::as_str)
                            .unwrap_or("The chain is broken.")
                    ))
                    .into_any_element(),
                None,
            ));
        }
        if !open {
            return settings_section(p, "Log", Some(LOG_DESCRIPTION.into()), None, rows);
        }
        let Some(entries) = self.entries.clone() else {
            if self.error.is_none() {
                rows.push(settings_note_row(p, "Reading the security log\u{2026}"));
            }
            return settings_section(p, "Log", Some(LOG_DESCRIPTION.into()), None, rows);
        };
        if entries.is_empty() {
            // In the row inset, as Secrets' notes are, not flush against the card's edges.
            rows.push(settings_note_row(p, "Nothing yet. Pairing a phone, Easy Connect changes, sharing a chat and the other sensitive actions show here."));
        }
        for entry in &entries {
            let (_, status) = outcome_words(entry["outcome"].as_str().unwrap_or_default());
            rows.push(settings_list_item(
                p,
                Some(status),
                None,
                entry["summary"]
                    .as_str()
                    .unwrap_or("Sensitive action")
                    .to_string(),
                Some(div().child(entry_detail(entry)).into_any_element()),
                None,
            ));
        }
        settings_section(p, "Log", Some(LOG_DESCRIPTION.into()), None, rows)
    }

    /*
    CDXC:Security 2026-11-10 DECISION:
    User (Q2173): Settings > Security shows "What still asks": a short read-only list of what asks for an Approve under today's rule, one line each in the app's own words, and one closing line that everything else works without asking. The lines are `ghostex_gx_protocol::approval::STILL_ASKS`, the same list gxserver's rule reads (server/src/security/policy.rs), so the page can't drift from the code.
    */
    /// "What still asks": one row per line of `approval::STILL_ASKS`, then the closing line.
    fn still_asks_section(&self, p: &SettingsPalette) -> Option<Div> {
        use ghostex_gx_protocol::approval::{STILL_ASKS, STILL_ASKS_CLOSING};
        let mut rows: Vec<AnyElement> = STILL_ASKS
            .iter()
            .map(|(_, _, line)| settings_list_item(p, None, None, line.to_string(), None, None))
            .collect();
        rows.push(settings_note_row(p, STILL_ASKS_CLOSING));
        settings_section(p, "What still asks", None, None, rows)
    }

    /// A deep link to the log (the bell's security rows) opens its fold.
    fn open_log_for_deep_link(&mut self, cx: &mut Context<Self>) {
        let pending = self.store.update(cx, |store, _| {
            store
                .tracker(SettingsTabId::Security)
                .borrow()
                .pending_scroll
                .clone()
        });
        if pending.as_deref() == Some("log") && !self.log_open {
            self.log_open = true;
            self.reload(cx);
        }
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
fn helper_names_section(p: &SettingsPalette) -> Option<Div> {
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

impl Render for SecurityTab {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (p, search, matching) = {
            let store = self.store.read(cx);
            let matching: Vec<SettingsTabId> = if store.is_searching() {
                rail_pages(store).into_iter().map(|page| page.tab).collect()
            } else {
                Vec::new()
            };
            (
                store.palette(),
                store.tab_search(SettingsTabId::Security),
                matching,
            )
        };
        let mut blocks: Vec<PageBlock> = Vec::new();
        if search.tab.is_searching && !search.tab.has_visible() {
            let store = self.store.clone();
            blocks.push(PageBlock::plain(render_no_matches(
                &p,
                SettingsTabId::Security,
                &matching,
                move |tab, _window, cx| store.update(cx, |store, cx| store.set_active_tab(tab, cx)),
            )));
            return settings_page(&self.store, SettingsTabId::Security, &p, blocks, cx);
        }
        self.open_log_for_deep_link(cx);
        // CDXC:Permissions 2026-12-06 WHY: Security is where people look for agent permissions, but it only guards who can reach this computer (the user kept it separate, Q711), so its first line points at Settings > Permissions.
        if !search.tab.is_searching {
            blocks.push(PageBlock::plain(self.permissions_link(&p, cx)));
        }
        if let Some(section) = self.approvals_section(&p, cx) {
            blocks.push(PageBlock::section("approvals", section));
        }
        if let Some(section) = self.still_asks_section(&p) {
            blocks.push(PageBlock::section("stillAsks", section));
        }
        if let Some(section) = helper_names_section(&p) {
            blocks.push(PageBlock::section("helperNames", section));
        }
        if self.log_open {
            if self.error.as_deref().is_some_and(is_service_unreachable) {
                blocks.push(PageBlock::plain(service_unreachable_state(
                    &p,
                    "security-unreachable",
                    |page: &mut Self, _window, cx| page.reload(cx),
                    cx,
                )));
            }
            if let Some(error) = self
                .error
                .clone()
                .filter(|error| !is_service_unreachable(error))
            {
                let retry = settings_button(
                    &p,
                    "security-retry",
                    "Try again",
                    Some("modals/settings/refresh.svg"),
                    ButtonVariant::Outline,
                    false,
                    None,
                    |page: &mut Self, _window, cx| page.reload(cx),
                    cx,
                );
                blocks.push(PageBlock::plain(
                    h_flex()
                        .w_full()
                        .gap(px(12.0))
                        .items_center()
                        .child(div().flex_1().min_w_0().child(static_note(&p, error, true)))
                        .child(retry),
                ));
            }
        }
        if let Some(section) = self.log_section(&p, cx) {
            blocks.push(PageBlock::section("log", section));
        }
        settings_page(&self.store, SettingsTabId::Security, &p, blocks, cx)
    }
}
