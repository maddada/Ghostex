//! The Sync page: what this computer keeps the same on the user's other computers, which computers
//! those are, and the recent changes two computers made apart (with Undo). It reads
//! `/api/readSettingsSync` when it opens, on every `settingsSyncChanged` the app forwards, and after
//! each action. The switches are this computer's own settings (`syncSpaces` and the rest); while
//! a primary computer is set they are the same on every computer (gx-core settings_sync
//! primary.rs), and the Primary computer section picks it (`/api/setSettingsSyncPrimary`).
//! SEE-ALSO: server/src/settings_sync/ (the routes), gx-core settings_sync (`SYNC_CATEGORIES`, the
//! rules and CDXC:SettingsSync 2026-11-06).
use super::super::fields::notice::{greyed_out, is_service_unreachable, service_unreachable_state};
use super::super::fields::primary_line::remember_followed_settings;
use super::super::fields::{
    ButtonVariant, FieldStates, ListItemStatus, Off, RowSpec, SettingsPage, Wait, keep_answer,
    last_answer, reset_key, setting_row, settings_button, settings_list_item, settings_section,
    settings_section_standing, short_id, static_note, switch_control, toggle_field_with,
    tooltip_text,
};
use super::super::fields::{ComputerDropdownLook, ComputerOption, computer_dropdown};
use super::super::model::SettingsTabId;
use super::super::page::{PageBlock, settings_page};
use super::super::palette::SettingsPalette;
use super::super::rail::{rail_pages, render_no_matches};
use super::super::store::{SettingsStore, SettingsStoreEvent, store_gxserver_rpc};
use super::follow_main::{not_saved, say_not_saved};
use ghostex_gx_core::settings_sync::{EVERYTHING_ELSE_CATEGORY, SYNC_CATEGORIES};
use gpui::{
    AnyElement, AnyView, App, AppContext as _, Context, Div, Entity, Hsla, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, div, px,
};
use gpui_component::h_flex;
use serde_json::{Value, json};
use std::time::Duration;

use turn_on::AsksFirst as _;

mod change_words;
mod follow_main;
mod transfer;
pub(crate) mod turn_on;

const READ_TIMEOUT: Duration = Duration::from_secs(10);
/// The page's name for the answers it keeps while the app runs (fields/steady.rs).
/// What the main computer is for.
const MAIN_ABOUT: &str = "Your GBots live and run there, and your other computers and phones use its settings. Picking it here picks it on all your computers and phones. Settings that belong to one computer (the glass picture, interface scale and zoom) and sign-ins stay on each computer.";

const PAGE: &str = "sync";
const READ_PATH: &str = "/api/readSettingsSync";

pub(crate) fn sync_tab_view(store: &Entity<SettingsStore>, cx: &mut App) -> AnyView {
    cx.new(|cx| SyncTab::new(store.clone(), cx)).into()
}

/// What the newest of the page's calls said ([`SyncTab::call`]).
#[derive(Clone, Copy, PartialEq)]
enum Newest {
    OnItsWay,
    /// `status` is what gxserver says now.
    Good,
    Failed,
}

pub(crate) struct SyncTab {
    store: Entity<SettingsStore>,
    fields: FieldStates,
    /// The last `/api/readSettingsSync` answer, an earlier visit's until this one's comes.
    status: Option<Value>,
    /// The calls so far: an answer to an older one is out of date and changes nothing.
    calls: u64,
    /// `status` is this visit's own answer.
    own_answer: bool,
    /// Since when the page waits for a read; never begun while a change is under way.
    wait: Wait,
    newest: Newest,
    /// Switches the user turned on before it was known whether there is a main computer: they wait
    /// for the newest call's answer ([`Self::turn_on_switches`]).
    turn_on_once_read: Vec<&'static str>,
    error: Option<String>,
    loading: bool,
    /// The page was the active one at the last store change, to read again when it comes back.
    was_active: bool,
    /// Export and import (transfer.rs).
    transfer: transfer::TransferState,
    /// The confirm that shows what a switch or a main computer changes elsewhere (turn_on.rs).
    turn_on: turn_on::TurnOnState,
    /// The list behind What changed on the copy of this computer's own settings.
    show_replaced: bool,
}

impl SettingsPage for SyncTab {
    fn settings_store(&self) -> &Entity<SettingsStore> {
        &self.store
    }

    fn field_states(&mut self) -> &mut FieldStates {
        &mut self.fields
    }
}

impl SyncTab {
    fn new(store: Entity<SettingsStore>, cx: &mut Context<Self>) -> Self {
        cx.observe(&store, |page: &mut Self, store, cx| {
            let active = store.read(cx).active_tab() == SettingsTabId::Sync;
            if active && !page.was_active {
                page.own_answer = false;
                page.reload(cx);
                page.wait = Wait::begin(cx);
            }
            if !active && page.was_active {
                // What was pressed and still waits for an answer ends with the visit.
                page.turn_on_once_read.clear();
                page.turn_on.end();
            }
            page.was_active = active;
            cx.notify();
        })
        .detach();
        cx.subscribe(
            &store,
            |page: &mut Self, _, event: &SettingsStoreEvent, cx| {
                let SettingsStoreEvent::HostPayload(kind) = event;
                if kind == "settingsSyncChanged" {
                    page.reload(cx);
                }
            },
        )
        .detach();
        cx.spawn(async move |page, cx| {
            let _ = page.update(cx, |page, cx| {
                page.reload(cx);
                let picked = page.store.update(cx, |store, _| {
                    store.request_mut().initial_main_computer.take()
                });
                if let Some(server_id) = picked {
                    page.ask_first(turn_on::Ask::Main(server_id), cx);
                }
            });
        })
        .detach();
        Self {
            store,
            fields: FieldStates::default(),
            status: last_answer(PAGE, None, "status"),
            calls: 0,
            own_answer: false,
            wait: Wait::begin(cx),
            newest: Newest::OnItsWay,
            turn_on_once_read: Vec::new(),
            error: None,
            loading: false,
            was_active: true,
            transfer: transfer::TransferState::new(cx.focus_handle()),
            turn_on: turn_on::TurnOnState::new(cx.focus_handle()),
            show_replaced: false,
        }
    }

    fn has_main(&self) -> bool {
        primary_name(self.status.as_ref()).is_some()
    }

    fn rpc_available(&self, cx: &App) -> bool {
        self.store.read(cx).request().gxserver_rpc_available
    }

    /// The lists' buttons wait: for an answer on its way, or since this visit has none yet. What an
    /// earlier visit read is only drawn, also when this one's read failed.
    fn waits(&self, cx: &App) -> Off {
        let available = self.rpc_available(cx);
        let answered = self.own_answer && !self.loading && available;
        let failed = self.newest == Newest::Failed || !available;
        self.wait.off(answered, failed, cx)
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        self.call(READ_PATH, json!({}), cx);
    }

    /// Calls one of the page's routes; each answers (or is followed by) the page's new state.
    fn call(&mut self, path: &'static str, params: Value, cx: &mut Context<Self>) {
        self.calls += 1;
        let call = self.calls;
        if !self.rpc_available(cx) {
            self.newest = Newest::Failed;
            self.loading = false;
            self.turn_on_once_read.clear();
            self.error = Some("Ghostex's background service is not reachable.".to_string());
            cx.notify();
            return;
        }
        self.newest = Newest::OnItsWay;
        if path != READ_PATH {
            self.wait = Wait::default();
        } else if self.own_answer && !self.loading {
            self.wait = Wait::begin(cx);
        }
        self.loading = true;
        cx.notify();
        let this = cx.weak_entity();
        let store = self.store.clone();
        let changes = (path != READ_PATH).then(|| store.clone());
        store_gxserver_rpc(
            &store,
            path,
            params,
            READ_TIMEOUT,
            move |result, cx| {
                let failed = changes.zip(not_saved(&result));
                let shown = this.update(cx, |page, cx| page.answered(call, path, result, cx));
                // The page was left, or Settings closed, before the answer.
                if let Some((store, why)) = failed
                    && !shown.unwrap_or(false)
                {
                    say_not_saved(&store, &why, cx);
                }
            },
            cx,
        );
    }

    /// The answer to call number `call`. False when the user doesn't see here what came of it.
    fn answered(
        &mut self,
        call: u64,
        path: &'static str,
        result: Result<Value, String>,
        cx: &mut Context<Self>,
    ) -> bool {
        let list = result
            .as_ref()
            .ok()
            .filter(|answer| answer.get("lookAgain").is_some());
        if let Some(list) = list
            && self.was_active
            && self.look_again(list, cx)
        {
            self.reload(cx);
            return true;
        }
        let shown = self.was_active && list.is_none();
        if call != self.calls {
            // The newest answer says how things are, unless it was given before this call saved
            // something.
            match result {
                _ if path == READ_PATH => {}
                Ok(_) => self.reload(cx),
                Err(error) => {
                    self.error = Some(error);
                    cx.notify();
                }
            }
            return shown;
        }
        match result {
            Ok(result) if result.get("computers").is_some() => {
                remember_followed_settings(&result, cx);
                keep_answer(PAGE, None, "status", result.clone());
                self.status = Some(result);
                self.newest = Newest::Good;
                self.loading = false;
                self.own_answer = true;
                self.error = None;
                let waiting = std::mem::take(&mut self.turn_on_once_read);
                if !waiting.is_empty() {
                    self.turn_on_switches(waiting, cx);
                }
            }
            // A change is under way until the read after it.
            Ok(_) => self.reload(cx),
            Err(error) => {
                self.newest = Newest::Failed;
                self.loading = false;
                self.turn_on_once_read.clear();
                self.error = Some(error);
            }
        }
        cx.notify();
        shown
    }

    /// Turns `keys` on. With a main computer a switch holds on every computer, so the confirm shows
    /// first what it changes there.
    ///
    /// CDXC:SettingsSync 2026-12-29 FIX:
    /// Before the page's first read answered it took "not read yet" for "no main computer": a switch turned on in that moment was saved without the confirm and replaced that group of settings on every computer. The same happened when a main computer was picked elsewhere and the page still showed its older answer. Now a switch is saved without the confirm only when the newest answer says there is no main computer; until then it waits, and when that read fails, it goes back off and the page says why.
    fn turn_on_switches(&mut self, keys: Vec<&'static str>, cx: &mut Context<Self>) {
        if self.has_main() {
            self.ask_first(turn_on::Ask::Switches(keys), cx);
        } else if self.newest != Newest::Good {
            for key in keys {
                if !self.turn_on_once_read.contains(&key) {
                    self.turn_on_once_read.push(key);
                }
            }
            if self.newest == Newest::Failed {
                self.reload(cx);
            }
            cx.notify();
        } else {
            // Without a main computer each computer has its own switches, and the settings of the
            // one that synced first win, as before.
            self.store.update(cx, |store, cx| {
                for key in keys {
                    store.update_setting(key, json!(true), cx);
                }
            });
        }
    }

    /// A press on the switch of `key`, which shows on while it waits; a second press takes that back.
    fn press_switch(&mut self, key: &'static str, on: bool, cx: &mut Context<Self>) {
        if on {
            self.turn_on_switches(vec![key], cx);
        } else if self.turn_on_once_read.contains(&key) {
            self.turn_on_once_read.retain(|waiting| *waiting != key);
            cx.notify();
        } else {
            self.store
                .update(cx, |store, cx| store.update_setting(key, json!(false), cx));
        }
    }

    fn what_syncs(&mut self, p: &SettingsPalette, cx: &mut Context<Self>) -> Option<Div> {
        let values = self.store.read(cx).values();
        let has_main = self.has_main();
        // A reset can turn a switch on too, so it waits for the same answer.
        let resets = self.newest == Newest::Good && !has_main;
        let rows: Vec<AnyElement> = SYNC_CATEGORIES
            .iter()
            // The main computer's settings only (gx-core settings_sync everything_else.rs).
            .filter(|category| has_main || category.prefix != EVERYTHING_ELSE_CATEGORY)
            .map(|category| {
                let key = category.setting_key;
                let spec = RowSpec::new(category.label).description(describe(category.prefix));
                if category.available {
                    toggle_field_with(
                        p,
                        key,
                        spec.modified(values.is_modified(key)),
                        values.bool(key) || self.turn_on_once_read.contains(&key),
                        resets.then(|| reset_key::<Self>(key)),
                        move |page: &mut Self, next, _window, cx| page.press_switch(key, next, cx),
                        cx,
                    )
                } else {
                    let reason: SharedString = "Coming soon".into();
                    let control = switch_control(
                        p,
                        SharedString::from(format!("{key}-switch")),
                        category.label,
                        false,
                        true,
                        Some(reason.clone()),
                        |_: &mut Self, _, _, _| {},
                        cx,
                    );
                    setting_row(
                        p,
                        key,
                        spec.disabled_reason(Some(reason)),
                        None,
                        control,
                        cx,
                    )
                }
            })
            .collect();
        match primary_name(self.status.as_ref()) {
            Some(name) => settings_section(p, ghostex_i18n::tr_args("What follows {name}", &[("name", &name)]), None, None, rows),
            None => settings_section(
                p,
                "What syncs",
                Some("Each computer has its own switches: something syncs between two computers when it is on in both.".into()),
                None,
                rows,
            ),
        }
    }

    /// Primary computer: the computer whose settings the others and the phones use, picked here
    /// for every computer and phone (CDXC:SettingsSync 2026-12-05 in gx-core settings_sync
    /// primary.rs).
    fn primary(
        &mut self,
        p: &SettingsPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let status = self.status.clone()?;
        let now = status.get("nowMs").and_then(Value::as_u64).unwrap_or(0);
        let primary = status.get("primary").filter(|primary| !primary.is_null());
        let mut options = vec![ComputerOption::choice("", "No main computer")];
        for computer in list(&status, "computers") {
            if flag(&computer, "phone") || flag(&computer, "removed") {
                continue;
            }
            let id = text(&computer, "serverId");
            options.push(ComputerOption {
                name: short_id(&text(&computer, "name")),
                icon: Some(crate::app::gx_chat::session_directory::computer_icon(&id)),
                this_computer: flag(&computer, "thisComputer"),
                unavailable: None,
                id,
            });
        }
        let current = primary
            .map(|primary| text(primary, "serverId"))
            .unwrap_or_default();
        let disabled = self.waits(cx);
        let select = computer_dropdown(
            p,
            "sync-primary-computer",
            options,
            &current,
            ComputerDropdownLook {
                disabled,
                ..ComputerDropdownLook::fixed(240.0)
            },
            |page: &mut Self, value, _window, cx| {
                if value.is_empty() {
                    page.call(
                        "/api/setSettingsSyncPrimary",
                        json!({ "serverId": value }),
                        cx,
                    );
                } else {
                    page.ask_first(turn_on::Ask::Main(value.to_string()), cx);
                }
            },
            window,
            cx,
        );
        let this_name = text(&status, "name");
        let mut offline: Option<SharedString> = None;
        let about: SharedString = match primary {
            None => {
                "Pick the computer your GBots live and run on. Your other computers and phones use its settings too.".into()
            }
            Some(primary) if flag(primary, "thisComputer") => {
                "Your GBots live and run on this computer, and your other computers and phones use its settings for what is on below."
                    .into()
            }
            Some(primary) => {
                let name = text(primary, "name");
                let last_sync = primary.get("lastSyncMs").and_then(Value::as_u64);
                let in_touch = matches!(
                    sync_dot(flag(primary, "connected"), last_sync, now),
                    ListItemStatus::Success
                );
                let mut offline_words = |words: String| {
                    offline = Some(words.into());
                    MAIN_ABOUT.into()
                };
                match (in_touch, last_sync) {
                    (true, _) => ghostex_i18n::tr_args("Your GBots live and run on {name}, and this computer uses its settings for what is on below. A change here changes it on {name} too.", &[("name", &name)]).into(),
                    (false, Some(at)) => offline_words(ghostex_i18n::tr_args("{name} is offline. {computer} keeps the settings it got from {name} {ago}.", &[("name", &name), ("computer", &this_name), ("ago", &ago(now, at))])),
                    (false, None) => offline_words(ghostex_i18n::tr_args("{name} is offline. {computer} uses {name}'s settings once they meet.", &[("name", &name), ("computer", &this_name)])),
                }
            }
        };
        let row = setting_row(
            p,
            "syncPrimaryComputer",
            RowSpec::new("Main computer").description(MAIN_ABOUT),
            None,
            select,
            cx,
        );
        settings_section_standing(p, "Main computer", Some(about), offline, None, vec![row])
    }

    fn computers(&mut self, p: &SettingsPalette, cx: &mut Context<Self>) -> Option<Div> {
        let status = self.status.clone()?;
        let now = status.get("nowMs").and_then(Value::as_u64).unwrap_or(0);
        let disabled = self.waits(cx);
        let mut rows: Vec<AnyElement> = Vec::new();
        for computer in list(&status, "computers") {
            let server_id = text(&computer, "serverId");
            let this_computer = flag(&computer, "thisComputer");
            let removed = flag(&computer, "removed");
            let refused = computer
                .get("refusedHere")
                .and_then(Value::as_str)
                .map(str::to_string);
            let (dot, detail) = if this_computer {
                (
                    ListItemStatus::Neutral,
                    "The computer you're on".to_string(),
                )
            } else if removed {
                (
                    ListItemStatus::Warning,
                    "Removed: doesn't sync with your computers".to_string(),
                )
            } else if let Some(refused) = refused {
                (ListItemStatus::Warning, refused)
            } else {
                let last_sync = computer.get("lastSyncMs").and_then(Value::as_u64);
                let synced = last_sync
                    .map(|at| ghostex_i18n::tr_args("Synced {ago}", &[("ago", &ago(now, at))]))
                    .unwrap_or_else(|| ghostex_i18n::tr("Not synced yet").to_string());
                let connected = flag(&computer, "connected");
                let dot = sync_dot(connected, last_sync, now);
                // A phone carries changes between computers each time it reaches one.
                if flag(&computer, "phone") {
                    (
                        dot,
                        ghostex_i18n::tr_args("Phone · {synced}", &[("synced", &synced)]),
                    )
                } else if connected {
                    (
                        dot,
                        ghostex_i18n::tr_args("Connected · {synced}", &[("synced", &synced)]),
                    )
                } else {
                    (
                        dot,
                        ghostex_i18n::tr_args("Not connected · {synced}", &[("synced", &synced)]),
                    )
                }
            };
            let is_primary =
                primary_server_id(self.status.as_ref()).as_deref() == Some(server_id.as_str());
            let control = if is_primary {
                Some(
                    div()
                        .text_size(px(12.0))
                        .text_color(gpui::Hsla::from(p.muted))
                        .child(ghostex_i18n::tr("Primary"))
                        .into_any_element(),
                )
            } else {
                (!this_computer).then(|| {
                    let (label, path) = if removed {
                        ("Add back", "/api/restoreSettingsSyncComputer")
                    } else {
                        ("Remove", "/api/removeSettingsSyncComputer")
                    };
                    let id = server_id.clone();
                    let was_main = removed && flag(&computer, "wasMain");
                    settings_button(
                        p,
                        SharedString::from(format!("sync-computer-{server_id}")),
                        label,
                        None,
                        ButtonVariant::Outline,
                        disabled,
                        None,
                        move |page: &mut Self, _window, cx| {
                            if was_main {
                                page.ask_first(turn_on::Ask::MainBack(id.clone()), cx);
                            } else {
                                page.call(path, json!({ "serverId": id }), cx);
                            }
                        },
                        cx,
                    )
                })
            };
            rows.push(settings_list_item(
                p,
                Some(dot),
                None,
                // A computer without a name falls back to its server id: never shown whole.
                short_id(&text(&computer, "name")),
                Some(
                    div()
                        .child(crate::app::window::native_modal_kit::tr_text(detail))
                        .into_any_element(),
                ),
                control,
            ));
        }
        settings_section(
            p,
            "Your computers",
            Some("Every computer connected to this one joins (Remote machines, Easy Connect, Tailscale). Nothing goes through a server, and sign-ins and secrets never sync.".into()),
            None,
            rows,
        )
    }

    fn changes(&mut self, p: &SettingsPalette, cx: &mut Context<Self>) -> Option<Div> {
        let status = self.status.clone()?;
        let now = status.get("nowMs").and_then(Value::as_u64).unwrap_or(0);
        let disabled = self.waits(cx);
        let mut rows: Vec<AnyElement> = Vec::new();
        for note in list(&status, "notes").into_iter().take(10) {
            let id = text(&note, "id");
            let undone = flag(&note, "undone");
            let at = note.get("atMs").and_then(Value::as_u64).unwrap_or(now);
            let undo_id = id.clone();
            let control = settings_button(
                p,
                SharedString::from(format!("sync-undo-{id}")),
                if undone { "Undone" } else { "Undo" },
                None,
                ButtonVariant::Outline,
                disabled.or(undone),
                None,
                move |page: &mut Self, _window, cx| {
                    page.call("/api/undoSettingsSyncChange", json!({ "id": undo_id }), cx)
                },
                cx,
            );
            rows.push(settings_list_item(
                p,
                None,
                None,
                // Broadcast mode masks what changed and where.
                crate::app::screenshot_mode::masked_string(change_words::change_words(&text(
                    &note, "text",
                ))),
                Some(
                    div()
                        .child(crate::app::screenshot_mode::masked_string(
                            ghostex_i18n::tr_args(
                                "Changed on {computer} · {ago}",
                                &[("computer", &text(&note, "keptOn")), ("ago", &ago(now, at))],
                            ),
                        ))
                        .into_any_element(),
                ),
                Some(control),
            ));
        }
        let conflicts = settings_section(
            p,
            "Changed on two computers",
            Some("When two computers changed the same thing while apart, the later change wins on both. Undo puts the other one back everywhere.".into()),
            None,
            rows,
        );
        // CDXC:SettingsSync 2026-11-08 WHY: #488's reporter found 14 projects moved into one Space with no trace but the backup file. A sync step that moves three or more projects at once is listed here, with what went where and when; since 2026-12-22 so is a single project another computer took out of its Space or group.
        let moves: Vec<AnyElement> = list(&status, "moves")
            .into_iter()
            .take(10)
            .map(|moved| {
                let at = moved.get("atMs").and_then(Value::as_u64).unwrap_or(now);
                settings_list_item(
                    p,
                    None,
                    None,
                    crate::app::screenshot_mode::masked_string(change_words::moves_words(&text(
                        &moved, "text",
                    ))),
                    Some(div().child(ago(now, at)).into_any_element()),
                    None,
                )
            })
            .collect();
        let moves = settings_section(
            p,
            "Projects moved by sync",
            Some("When one sync moves three or more projects between Spaces at once, or takes a project out of its Space or group. Ghostex keeps a copy of your Spaces from before sync first changed them in the backups folder of its state folder.".into()),
            None,
            moves,
        );
        match (conflicts, moves) {
            (None, None) => None,
            (conflicts, moves) => Some(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(24.0))
                    .children(conflicts)
                    .children(moves),
            ),
        }
    }
}

impl Render for SyncTab {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.apply_transfer_preview(window, cx);
        let (p, search, matching) = {
            let store = self.store.read(cx);
            let matching: Vec<SettingsTabId> = if store.is_searching() {
                rail_pages(store).into_iter().map(|page| page.tab).collect()
            } else {
                Vec::new()
            };
            (
                store.palette(),
                store.tab_search(SettingsTabId::Sync),
                matching,
            )
        };
        let mut blocks: Vec<PageBlock> = Vec::new();
        if search.tab.is_searching && !search.tab.has_visible() {
            let store = self.store.clone();
            blocks.push(PageBlock::plain(render_no_matches(
                &p,
                SettingsTabId::Sync,
                &matching,
                move |tab, _window, cx| store.update(cx, |store, cx| store.set_active_tab(tab, cx)),
            )));
            return settings_page(&self.store, SettingsTabId::Sync, &p, blocks, cx);
        }
        // The visit's first read doesn't lock Refresh before it takes long.
        let reading = self.loading && self.waits(cx).dimmed();
        let refresh = settings_button(
            &p,
            "sync-reload",
            if reading { "Reading…" } else { "Refresh" },
            Some("modals/settings/refresh.svg"),
            ButtonVariant::Outline,
            reading || !self.rpc_available(cx),
            None,
            |page: &mut Self, _window, cx| page.reload(cx),
            cx,
        );
        let unreachable = self.error.as_deref().is_some_and(is_service_unreachable);
        // With the lists on the page already, an error stands in the free room beside Refresh: it
        // comes late and mustn't move them.
        let beside = (self.error.as_ref())
            .filter(|_| self.status.is_some() && !unreachable)
            .map(|error| {
                let error = SharedString::from(crate::app::screenshot_mode::masked_string(
                    ghostex_i18n::tr_sent(error),
                ));
                div()
                    .id("sync-error")
                    .truncate()
                    .text_size(px(14.0))
                    .text_color(Hsla::from(p.destructive))
                    .tooltip(tooltip_text(error.clone()))
                    .child(error)
            });
        let card = self.error.clone().filter(|_| beside.is_none());
        blocks.push(PageBlock::plain(
            h_flex()
                .w_full()
                .gap(px(12.0))
                .items_center()
                .child(div().flex_1().min_w_0().children(beside))
                .child(refresh),
        ));
        // What the page has, and in which order, depends on the first answer: nothing stands here
        // that it would push down (CDXC:Settings 2026-12-29 in fields/steady.rs).
        if self.status.is_none() && self.error.is_none() && !search.tab.is_searching {
            return settings_page(&self.store, SettingsTabId::Sync, &p, blocks, cx);
        }
        if unreachable {
            blocks.push(PageBlock::plain(service_unreachable_state(
                &p,
                "sync-unreachable",
                |page: &mut Self, _window, cx| page.reload(cx),
                cx,
            )));
        } else if let Some(error) = card {
            blocks.push(PageBlock::plain(static_note(
                &p,
                ghostex_i18n::tr_sent(&error),
                true,
            )));
        }
        // What follows needs the service to save: dimmed while it does not answer.
        let first_control_block = blocks.len();
        let shown = |section: &str| {
            let result = search.section(section);
            !result.is_searching || result.has_visible()
        };
        if !search.tab.is_searching {
            if let Some(card) = self
                .all_on_offer(&p, cx)
                .or_else(|| self.everything_else_offer(&p, cx))
            {
                blocks.push(PageBlock::plain(card.into_any_element()));
            }
        }
        if shown("syncPrimary")
            && let Some(section) = self.primary(&p, window, cx)
        {
            blocks.push(PageBlock::section("syncPrimary", section));
        }
        if !search.tab.is_searching
            && let Some(section) = self.follow_backup(&p, cx)
        {
            blocks.push(PageBlock::plain(section.into_any_element()));
        }
        if shown("whatSyncs")
            && let Some(section) = self.what_syncs(&p, cx)
        {
            blocks.push(PageBlock::section("whatSyncs", section));
        }
        if shown("syncComputers")
            && let Some(section) = self.computers(&p, cx)
        {
            blocks.push(PageBlock::section("syncComputers", section));
        }
        if shown("syncChanges")
            && let Some(section) = self.changes(&p, cx)
        {
            blocks.push(PageBlock::section("syncChanges", section));
        }
        if shown("settingsTransfer")
            && let Some(section) = self.transfer_section(&p, cx)
        {
            blocks.push(PageBlock::section("settingsTransfer", section));
        }
        if unreachable {
            for block in &mut blocks[first_control_block..] {
                let element = std::mem::replace(&mut block.element, gpui::Empty.into_any_element());
                block.element = greyed_out(element);
            }
        }
        let dialog = self
            .render_import_dialog(&p, window, cx)
            .or_else(|| self.render_turn_on_dialog(&p, window, cx));
        div()
            .size_full()
            .child(settings_page(
                &self.store,
                SettingsTabId::Sync,
                &p,
                blocks,
                cx,
            ))
            .children(dialog)
            .into_any_element()
    }
}

/// A category's line under its switch.
fn describe(prefix: &str) -> &'static str {
    match prefix {
        "spaces" => {
            "Spaces in their order with their projects, project groups, Project or Unified sidebar, Computers (One list or A tab each) and the other settings that arrange the sidebar, and your Session Tags. Width, animations and card details stay on each computer."
        }
        "appearance" => {
            "Theme, colours, fonts, the chat's look and the glass. The glass picture or video, the interface scale and zoom stay on each computer."
        }
        "agents" => {
            "The default agent, how new sessions open, the background model, Accept all, and each agent's default model and effort."
        }
        "agentRoster" => {
            "Which agents are on in Settings > Agents, their names, commands and flags, and their order. An agent this computer doesn't have shows Not installed here, with Install."
        }
        "skills" => {
            "Your own skills in ~/.agents/skills and the Ghostex skills you installed. Skills over 512 KB stay on each computer."
        }
        "accounts" => {
            "Your Claude and Codex account list: names, numbers, Automatically or Manual, and the sidebar pins. Turning an account off and logins stay on each computer, because Claude and Codex sign one of two computers out when they share a login."
        }
        "sounds" => {
            "Completion and copy sounds, attention notifications and the finished-work border."
        }
        "keybindings" => {
            "Keyboard shortcuts and the keys you hold to swipe, between computers on the same system (a Mac with a Mac, Windows with Windows)."
        }
        "coordinator" => "Coordinator settings and your playbook overrides.",
        "autopilot" => {
            "What Autopilot answers and after how long, its hard limits, GitHub commands and the supervisor model. Turning it on, which projects it covers, allowed folders and limit resets stay on each computer."
        }
        "everythingElse" => {
            "How chats look and behave, the sidebar's look, sessions, the terminal, the browser, the voice agent and which extensions are on. Agent permissions, power and startup, storage clean-up, folders, programs and the microphone stay on each computer."
        }
        _ => "",
    }
}

/// How recent a sync still counts as "in touch" for the green dot.
const RECENT_SYNC_MS: u64 = 10 * 60_000;

/// CDXC:SettingsSync 2026-11-07 WHY:
/// One rule colours every device's dot, phones and computers alike: green while the device is in touch with this one (connected now, or synced in the last ten minutes), grey otherwise. Before, only a connected computer could be green, so a phone that had "Synced just now" sat grey beside a green desktop.
fn sync_dot(connected: bool, last_sync: Option<u64>, now: u64) -> ListItemStatus {
    let recent = last_sync.is_some_and(|at| now.saturating_sub(at) < RECENT_SYNC_MS);
    if connected || recent {
        ListItemStatus::Success
    } else {
        ListItemStatus::Neutral
    }
}

fn ago(now: u64, at: u64) -> String {
    let minutes = now.saturating_sub(at) / 60_000;
    match minutes {
        0 => ghostex_i18n::tr("just now").to_string(),
        1..=59 => ghostex_i18n::tr_args("{count} min ago", &[("count", &minutes.to_string())]),
        60..=1439 => {
            ghostex_i18n::tr_args("{count} h ago", &[("count", &(minutes / 60).to_string())])
        }
        _ => ghostex_i18n::tr_args("{count} d ago", &[("count", &(minutes / 1440).to_string())]),
    }
}

/// The primary computer's name in a status answer, while one is set.
fn primary_name(status: Option<&Value>) -> Option<String> {
    status?
        .get("primary")
        .filter(|primary| !primary.is_null())
        .map(|primary| short_id(&text(primary, "name")))
}

fn primary_server_id(status: Option<&Value>) -> Option<String> {
    status?
        .get("primary")
        .filter(|primary| !primary.is_null())
        .map(|primary| text(primary, "serverId"))
}

fn list(value: &Value, key: &str) -> Vec<Value> {
    value
        .get(key)
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

fn text(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn flag(value: &Value, key: &str) -> bool {
    value.get(key).and_then(Value::as_bool) == Some(true)
}

#[cfg(all(test, feature = "modal-demo-snapshot"))]
pub(crate) mod tests {
    use super::super::super::super::native_modal_kit::ModalPalette;
    use super::super::super::model::{
        GxserverRpcReply, SettingsModalCommand, SettingsModalHost, SettingsOpenRequest,
    };
    use super::*;
    use gpui::TestAppContext;
    use std::cell::RefCell;
    use std::rc::Rc;

    /// What a page asked gxserver, unanswered, what it saved and what it told the user.
    #[derive(Default)]
    pub(crate) struct Host {
        pub(crate) asked: Vec<(String, GxserverRpcReply)>,
        /// What every question was asked with, the answered ones too.
        pub(crate) sent: Vec<Value>,
        pub(crate) saved: Vec<Value>,
        pub(crate) told: Vec<String>,
    }

    pub(crate) fn settings(cx: &mut TestAppContext) -> (Entity<SettingsStore>, Rc<RefCell<Host>>) {
        super::super::super::fields::forget_answers();
        let host = Rc::new(RefCell::new(Host::default()));
        let seen = host.clone();
        let commands: SettingsModalHost = Rc::new(move |command, _| match command {
            SettingsModalCommand::GxserverRpc {
                path,
                params,
                reply,
                ..
            } => {
                seen.borrow_mut().sent.push(params);
                seen.borrow_mut().asked.push((path, reply));
            }
            SettingsModalCommand::SavePatch { patch, .. } => {
                seen.borrow_mut().saved.push(Value::Object(patch));
            }
            SettingsModalCommand::SaveSettings { settings, .. } => {
                seen.borrow_mut().saved.push(Value::Object(settings));
            }
            SettingsModalCommand::Toast { description, .. } => {
                seen.borrow_mut().told.push(description);
            }
            _ => {}
        });
        let store = cx.update(|cx| {
            cx.new(|_| {
                SettingsStore::new(
                    commands,
                    SettingsPalette::resolve(&ModalPalette::resolve(false, None)),
                    SettingsOpenRequest {
                        gxserver_rpc_available: true,
                        ..Default::default()
                    },
                    Value::Null,
                    super::super::super::restore::OpenFormMemory::from_stored(&Value::Null),
                )
            })
        });
        (store, host)
    }

    fn open(cx: &mut TestAppContext) -> (Entity<SyncTab>, Rc<RefCell<Host>>) {
        let (store, host) = settings(cx);
        let page = cx.update(|cx| cx.new(|cx| SyncTab::new(store, cx)));
        cx.run_until_parked();
        (page, host)
    }

    fn answer(host: &Rc<RefCell<Host>>, result: Result<Value, String>, cx: &mut TestAppContext) {
        let (path, reply) = host.borrow_mut().asked.remove(0);
        assert_eq!(path, "/api/readSettingsSync");
        cx.update(|cx| reply(result, cx));
        cx.run_until_parked();
    }

    fn turn_on(page: &Entity<SyncTab>, keys: &[&'static str], cx: &mut TestAppContext) {
        page.update(cx, |page, cx| {
            for key in keys {
                page.press_switch(*key, true, cx);
            }
        });
        cx.run_until_parked();
    }

    #[gpui::test]
    fn a_switch_turned_on_before_the_first_read_still_asks(cx: &mut TestAppContext) {
        let (page, host) = open(cx);
        turn_on(&page, &["syncAppearance", "syncAccounts"], cx);
        assert_eq!(host.borrow().saved, Vec::<Value>::new());

        let main = json!({ "computers": [], "primary": { "serverId": "a", "name": "Atlas" } });
        answer(&host, Ok(main), cx);
        assert_eq!(host.borrow().saved, Vec::<Value>::new());
        let asked: Vec<String> = host
            .borrow()
            .asked
            .iter()
            .map(|ask| ask.0.clone())
            .collect();
        assert_eq!(asked, ["/api/previewSettingsSync"]);
    }

    /// Atlas was said yes to as the main computer, and gxserver hasn't answered yet.
    fn yes_to_atlas(cx: &mut TestAppContext) -> (Entity<SyncTab>, Rc<RefCell<Host>>) {
        let (page, host) = open(cx);
        answer(&host, Ok(json!({ "computers": [], "primary": null })), cx);
        page.update(cx, |page, cx| {
            page.ask_first(turn_on::Ask::Main("a".to_string()), cx);
        });
        cx.run_until_parked();
        let (path, reply) = host.borrow_mut().asked.remove(0);
        assert_eq!(path, "/api/previewSettingsSync");
        let list = json!({
            "main": { "serverId": "a", "name": "Atlas", "known": false },
            "mark": "first",
            "categories": [],
        });
        cx.update(|cx| reply(Ok(list), cx));
        cx.run_until_parked();
        page.update(cx, |page, cx| page.do_what_was_asked(cx));
        cx.run_until_parked();
        assert_eq!(host.borrow().asked[0].0, "/api/setSettingsSyncPrimary");
        (page, host)
    }

    fn another_list() -> Value {
        json!({ "lookAgain": {
            "main": { "serverId": "a", "name": "Atlas", "known": false },
            "mark": "second",
            "categories": [],
        } })
    }

    #[gpui::test]
    fn a_list_that_changed_before_the_yes_is_asked_again(cx: &mut TestAppContext) {
        let (page, host) = yes_to_atlas(cx);
        let (_, reply) = host.borrow_mut().asked.remove(0);
        cx.update(|cx| reply(Ok(another_list()), cx));
        cx.run_until_parked();
        assert_eq!(host.borrow().told, Vec::<String>::new());
        page.update(cx, |page, cx| page.do_what_was_asked(cx));
        cx.run_until_parked();
        let sent = host.borrow().sent.last().unwrap().clone();
        assert_eq!(sent, json!({ "serverId": "a", "seen": ["second"] }));
    }

    #[gpui::test]
    fn a_yes_that_was_not_saved_is_said_after_settings_closed(cx: &mut TestAppContext) {
        for result in [Ok(another_list()), Err("no answer".to_string())] {
            let (page, host) = yes_to_atlas(cx);
            drop(page);
            cx.run_until_parked();
            let (_, reply) = host.borrow_mut().asked.remove(0);
            cx.update(|cx| reply(result, cx));
            cx.run_until_parked();
            assert_eq!(host.borrow().told.len(), 1);
        }
    }

    #[gpui::test]
    fn without_a_main_computer_it_is_saved_once_that_is_known(cx: &mut TestAppContext) {
        let (page, host) = open(cx);
        turn_on(&page, &["syncAppearance"], cx);
        assert_eq!(host.borrow().saved, Vec::<Value>::new());

        answer(&host, Ok(json!({ "computers": [], "primary": null })), cx);
        assert_eq!(host.borrow().saved, [json!({ "syncAppearance": true })]);
    }

    #[gpui::test]
    fn the_last_visits_answer_is_only_drawn(cx: &mut TestAppContext) {
        let (store, host) = settings(cx);
        // It said there is no main computer; one was picked since.
        keep_answer(
            PAGE,
            None,
            "status",
            json!({ "computers": [], "primary": null }),
        );
        let page = cx.update(|cx| cx.new(|cx| SyncTab::new(store, cx)));
        cx.run_until_parked();
        turn_on(&page, &["syncAppearance"], cx);
        assert_eq!(host.borrow().saved, Vec::<Value>::new());

        let main = json!({ "computers": [], "primary": { "serverId": "a", "name": "Atlas" } });
        answer(&host, Ok(main), cx);
        assert_eq!(host.borrow().saved, Vec::<Value>::new());
        assert_eq!(host.borrow().asked[0].0, "/api/previewSettingsSync");
    }

    /// Presses a switch on Sync, leaves the page, then answers what was asked last.
    fn press_and_leave(
        first: Option<Value>,
        then: Value,
        cx: &mut TestAppContext,
    ) -> Rc<RefCell<Host>> {
        let (store, host) = settings(cx);
        let show = |tab, cx: &mut TestAppContext| {
            store.update(cx, |store, cx| store.set_active_tab(tab, cx));
            cx.run_until_parked();
        };
        show(SettingsTabId::Sync, cx);
        host.borrow_mut().asked.clear();
        let page = cx.update(|cx| cx.new(|cx| SyncTab::new(store.clone(), cx)));
        cx.run_until_parked();
        if let Some(first) = first {
            answer(&host, Ok(first), cx);
        }
        turn_on(&page, &["syncAppearance"], cx);
        let (_, reply) = host.borrow_mut().asked.pop().unwrap();
        show(SettingsTabId::Secrets, cx);
        host.borrow_mut().asked.clear();
        cx.update(|cx| reply(Ok(then), cx));
        cx.run_until_parked();
        host
    }

    #[gpui::test]
    fn leaving_the_page_ends_a_switch_that_still_waits(cx: &mut TestAppContext) {
        let host = press_and_leave(None, no_main(), cx);
        assert_eq!(host.borrow().saved, Vec::<Value>::new());

        // The same for the question: nothing would change, so it would have been saved at once.
        let nothing = json!({ "main": { "known": true }, "categories": [] });
        let host = press_and_leave(Some(main()), nothing, cx);
        let asked = &host.borrow().asked;
        assert!(asked.iter().all(|ask| ask.0 != "/api/turnOnSettingsSync"));
    }

    #[gpui::test]
    fn known_lists_wait_until_a_read_works(cx: &mut TestAppContext) {
        let (page, host) = open(cx);
        let waits =
            |cx: &mut TestAppContext| page.read_with(cx, |page, cx| page.waits(cx).locked());
        assert!(waits(cx));
        answer(&host, Err("no answer".to_string()), cx);
        assert!(waits(cx));
        page.update(cx, |page, cx| page.reload(cx));
        answer(&host, Ok(no_main()), cx);
        assert!(!waits(cx));
        // A later read that fails leaves this visit's own list usable.
        page.update(cx, |page, cx| page.reload(cx));
        answer(&host, Err("no answer".to_string()), cx);
        assert!(!waits(cx));
    }

    /// The list of computers alone, so a sweep of clicks finds only its buttons.
    struct Computers(Entity<SyncTab>);

    impl Render for Computers {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            self.0.update(cx, |page, cx| {
                let p = page.store.read(cx).palette();
                div().w(px(480.0)).children(page.computers(&p, cx))
            })
        }
    }

    #[gpui::test]
    fn a_press_before_the_first_answer_sends_nothing(cx: &mut TestAppContext) {
        cx.update(gpui_component::init);
        let (store, host) = settings(cx);
        let known = json!({
            "computers": [
                { "serverId": "a", "name": "Atlas", "thisComputer": true },
                { "serverId": "b", "name": "Beta", "connected": true },
            ],
            "primary": null,
        });
        keep_answer(PAGE, None, "status", known.clone());
        let page = cx.update(|cx| cx.new(|cx| SyncTab::new(store, cx)));
        let shown = page.clone();
        let (_view, cx) = cx.add_window_view(|_, cx| {
            cx.observe(&shown, |_, _, cx| cx.notify()).detach();
            Computers(shown)
        });
        cx.run_until_parked();
        let press_everything = |cx: &mut gpui::VisualTestContext| {
            for y in (0..260).step_by(12) {
                for x in (0..480).step_by(24) {
                    let at = gpui::point(px(x as f32), px(y as f32));
                    cx.simulate_click(at, gpui::Modifiers::default());
                }
            }
            for key in ["enter", "space"] {
                cx.update(|window, cx| window.focus_next(cx));
                cx.simulate_keystrokes(key);
            }
        };
        let sent = |host: &Rc<RefCell<Host>>| {
            let asked: Vec<String> = host
                .borrow()
                .asked
                .iter()
                .map(|ask| ask.0.clone())
                .collect();
            asked
        };
        let waits = page.read_with(cx, |page, cx| page.waits(cx));
        assert_eq!(waits, Off::Waits);
        press_everything(cx);
        assert_eq!(sent(&host), [READ_PATH]);

        let (_, reply) = host.borrow_mut().asked.remove(0);
        cx.update(|_, cx| reply(Ok(known), cx));
        cx.run_until_parked();
        assert_eq!(sent(&host), Vec::<String>::new());
        press_everything(cx);
        assert_eq!(sent(&host), ["/api/removeSettingsSyncComputer"]);
    }

    #[gpui::test]
    fn a_pick_from_the_gbots_list_is_asked_here_once(cx: &mut TestAppContext) {
        let (store, host) = settings(cx);
        store.update(cx, |store, _| {
            store.request_mut().initial_main_computer = Some("a".to_string());
        });
        let visit = |cx: &mut TestAppContext| {
            let page = cx.update(|cx| cx.new(|cx| SyncTab::new(store.clone(), cx)));
            cx.run_until_parked();
            let asked: Vec<String> = (host.borrow_mut().asked.drain(..))
                .map(|ask| ask.0)
                .collect();
            (page, asked)
        };
        assert_eq!(visit(cx).1, [READ_PATH, "/api/previewSettingsSync"]);
        assert_eq!(visit(cx).1, [READ_PATH]);
    }

    #[gpui::test]
    fn a_failed_read_saves_nothing(cx: &mut TestAppContext) {
        let (page, host) = open(cx);
        turn_on(&page, &["syncAppearance"], cx);
        answer(&host, Err("no answer".to_string()), cx);
        // Nor does a read that works later turn on what was pressed before it.
        page.update(cx, |page, cx| page.reload(cx));
        answer(&host, Ok(json!({ "computers": [], "primary": null })), cx);
        assert_eq!(host.borrow().saved, Vec::<Value>::new());
    }

    fn main() -> Value {
        json!({ "computers": [], "primary": { "serverId": "a", "name": "Atlas" } })
    }

    fn no_main() -> Value {
        json!({ "computers": [], "primary": null })
    }

    /// Two reads are out: one from before a main computer was picked, and one from after.
    fn two_reads(newest_first: bool, cx: &mut TestAppContext) {
        let (page, host) = open(cx);
        turn_on(&page, &["syncAppearance"], cx);
        page.update(cx, |page, cx| page.reload(cx));
        if newest_first {
            host.borrow_mut().asked.swap(0, 1);
            answer(&host, Ok(main()), cx);
            assert_eq!(host.borrow().asked[1].0, "/api/previewSettingsSync");
            answer(&host, Ok(no_main()), cx);
        } else {
            answer(&host, Ok(no_main()), cx);
            assert_eq!(host.borrow().saved, Vec::<Value>::new());
            answer(&host, Ok(main()), cx);
        }
        assert_eq!(host.borrow().saved, Vec::<Value>::new());
        assert_eq!(host.borrow().asked.len(), 1);
        assert_eq!(host.borrow().asked[0].0, "/api/previewSettingsSync");
        assert!(page.read_with(cx, |page, _| page.has_main()));
    }

    #[gpui::test]
    fn an_older_read_that_answers_first_saves_nothing(cx: &mut TestAppContext) {
        two_reads(false, cx);
    }

    #[gpui::test]
    fn an_older_read_that_answers_last_changes_nothing(cx: &mut TestAppContext) {
        two_reads(true, cx);
    }

    #[gpui::test]
    fn a_main_computer_picked_elsewhere_is_waited_for(cx: &mut TestAppContext) {
        let (page, host) = open(cx);
        answer(&host, Ok(no_main()), cx);
        page.update(cx, |page, cx| page.reload(cx));
        turn_on(&page, &["syncAppearance"], cx);
        assert_eq!(host.borrow().saved, Vec::<Value>::new());

        answer(&host, Ok(main()), cx);
        assert_eq!(host.borrow().saved, Vec::<Value>::new());
        assert_eq!(host.borrow().asked[0].0, "/api/previewSettingsSync");
    }

    #[gpui::test]
    fn a_first_read_that_fails_leaves_it_to_the_second(cx: &mut TestAppContext) {
        let (page, host) = open(cx);
        turn_on(&page, &["syncAppearance"], cx);
        page.update(cx, |page, cx| page.reload(cx));
        answer(&host, Err("no answer".to_string()), cx);
        answer(&host, Ok(no_main()), cx);
        assert_eq!(host.borrow().saved, [json!({ "syncAppearance": true })]);
    }

    #[gpui::test]
    fn a_save_that_answers_after_a_newer_read_is_read_again(cx: &mut TestAppContext) {
        let (page, host) = open(cx);
        answer(&host, Ok(no_main()), cx);
        page.update(cx, |page, cx| {
            page.call(
                "/api/setSettingsSyncPrimary",
                json!({ "serverId": "a" }),
                cx,
            );
            page.reload(cx);
        });
        // The read was answered just before the pick was saved.
        host.borrow_mut().asked.swap(0, 1);
        answer(&host, Ok(no_main()), cx);
        let (path, saved) = host.borrow_mut().asked.remove(0);
        assert_eq!(path, "/api/setSettingsSyncPrimary");
        cx.update(|cx| saved(Ok(main()), cx));
        cx.run_until_parked();
        turn_on(&page, &["syncAppearance"], cx);
        assert_eq!(host.borrow().saved, Vec::<Value>::new());

        answer(&host, Ok(main()), cx);
        assert_eq!(host.borrow().saved, Vec::<Value>::new());
        assert_eq!(host.borrow().asked[0].0, "/api/previewSettingsSync");
    }

    #[gpui::test]
    fn a_second_press_takes_a_waiting_switch_back(cx: &mut TestAppContext) {
        let (page, host) = open(cx);
        turn_on(&page, &["syncAppearance"], cx);
        page.update(cx, |page, cx| {
            page.press_switch("syncAppearance", false, cx)
        });
        answer(&host, Ok(no_main()), cx);
        assert_eq!(host.borrow().saved, Vec::<Value>::new());
    }
}
