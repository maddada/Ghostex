//! What a Space holds, from its tile's menu (Accounts and connectors): the accounts its chats use,
//! the connected apps they get and whose sign-ins its pages open with. This is what the panel
//! knows and does; space_panel_view.rs draws it.

use std::time::{Duration, Instant};

use ghostex_gx_core::OTHER_SPACE_ID;
use ghostex_gx_core::flow_lanes::{
    FlowBrowser, FlowEdit, FlowHeld, FlowHolds, FlowSpaceRef, flow_connected_apps,
};
use ghostex_i18n::tr;
use ghostex_settings_catalog::built_in_extensions;
use gpui::{FocusHandle, KeyDownEvent, ScrollHandle, Window};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::GhostexGpuiApp;
use crate::app::gx_store::{gx_rpc, gx_rpc_with_timeout};
use crate::app::model::BrowserProfileId;

/// The apps are read from every agent's own settings too.
const APPS_TIMEOUT: Duration = Duration::from_secs(30);
/// How long a sign-in, which goes on in the browser, may take once Settings is closed.
const SIGN_IN_TIME: Duration = Duration::from_secs(10 * 60);

/// The open panel.
pub(crate) struct SpacePanel {
    pub(super) space: FlowSpaceRef,
    /// `None` until read.
    pub(super) accounts: Option<Result<Vec<AccountRow>, String>>,
    pub(super) apps: Option<Result<Vec<FlowHeld>, String>>,
    /// The newest read of the accounts, or the click after it: an older answer is dropped.
    accounts_asked: u64,
    /// The row the keyboard is on.
    pub(super) at: Option<PanelRow>,
    pub(crate) focus: FocusHandle,
    pub(super) scroll: ScrollHandle,
}

/// A saved account, as gxserver lists it for a Space (server/src/accounts/space_pool.rs).
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub(super) struct AccountRow {
    pub(super) id: String,
    also: Option<String>,
    pub(super) name: String,
    pub(super) provider: String,
    pub(super) on: bool,
    /// Signed in on this computer.
    pub(super) here: bool,
    /// Turned off in Settings.
    pub(super) off: bool,
    /// Ghostex never picks it by itself.
    pub(super) manual: bool,
}

impl AccountRow {
    /// gxserver adds its name.
    fn tick(&self, space: FlowSpaceRef, on: bool) -> FlowEdit {
        FlowEdit::SpaceAccount {
            space,
            account: FlowHeld {
                id: self.id.clone(),
                also: self.also.clone(),
                name: String::new(),
            },
            on,
        }
    }
}

/// Something in the panel to click, or to reach with the keyboard.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum PanelRow {
    Account(String),
    AddAccount,
    App(String),
    /// The Space's chats get every connected app again.
    EveryApp,
    Connect,
    Shared,
    Own,
    Profile(BrowserProfileId),
    /// A browser profile only another computer has.
    AwayProfile,
}

/// What the panel lists, from top to bottom.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum PanelPart {
    /// A section's title, and what stands at its right.
    Title(&'static str, Option<PanelRow>),
    Note(String),
    Row(PanelRow),
}

impl PanelPart {
    fn row(&self) -> Option<&PanelRow> {
        match self {
            Self::Title(_, row) => row.as_ref(),
            Self::Note(_) => None,
            Self::Row(row) => Some(row),
        }
    }
}

/// Connect something or Add an account: what appears next was added for this Space.
pub(super) struct AddedFor {
    space: FlowSpaceRef,
    known: Vec<String>,
    since: Instant,
}

impl AddedFor {
    fn new(space: FlowSpaceRef, known: Vec<String>) -> Option<Self> {
        let since = Instant::now();
        Some(Self {
            space,
            known,
            since,
        })
    }

    /// The ones of `ids` that are new since; they are known from here on.
    fn news(&mut self, ids: Vec<String>) -> Vec<String> {
        let news: Vec<String> = ids
            .into_iter()
            .filter(|id| !self.known.contains(id))
            .collect();
        self.known.extend(news.iter().cloned());
        news
    }
}

impl GhostexGpuiApp {
    pub(crate) fn open_flow_space_panel(&mut self, space: &str, cx: &mut gpui::Context<Self>) {
        let spaces = self.gx_store_flow_spaces().into_iter();
        // Home is none of the Spaces a project can move to, which is what the store lists.
        let mut spaces = std::iter::once(FlowSpaceRef::home()).chain(spaces.map(|tile| tile.space));
        let Some(space) = spaces.find(|known| known.id == space) else {
            return;
        };
        let focus = cx.focus_handle();
        if self.sidebar_layout_collapsed() {
            // The floating sidebar is a window of its own, too narrow for the panel: it makes room,
            // and the panel comes over the islands.
            self.close_floating_reveal(cx);
        }
        let (app, takes) = (cx.entity().downgrade(), focus.clone());
        if let Some(window) = self.main_window_handle {
            cx.defer(move |cx| {
                let _ = window.update(cx, |_, window, cx| {
                    let _ = app.update(cx, |app, cx| {
                        // It is a field of the sidebar, not of what has the keyboard now.
                        app.drop_pending_browser_keyboard_handoff();
                        app.reclaim_gpui_root_for_native_chat_composer(window);
                        window.focus(&takes, cx);
                    });
                });
            });
        }
        self.native_sidebar.flow.space_panel = Some(SpacePanel {
            space,
            accounts: None,
            apps: None,
            accounts_asked: 0,
            at: None,
            focus,
            scroll: ScrollHandle::new(),
        });
        self.flow_space_read_accounts(cx);
        self.flow_space_read_apps(cx);
        cx.notify();
    }

    /// Closes the panel and gives the keyboard back to the open chat.
    pub(super) fn close_flow_space_panel(&mut self, cx: &mut gpui::Context<Self>) {
        if self.native_sidebar.flow.space_panel.take().is_some() {
            self.islands_hand_over_keyboard();
            cx.notify();
        }
    }

    fn notify_flow_space_panel(&self, cx: &mut gpui::Context<Self>) {
        match self.sidebar_layout_collapsed() {
            true => cx.notify(),
            false => self.notify_native_sidebar(cx),
        }
    }

    /// Whether a Space has the panel, Home among them: Other and Active projects are no Spaces.
    pub(crate) fn flow_space_has_panel(&self, space: &str) -> bool {
        self.islands_on() && space != OTHER_SPACE_ID && self.gx_store_flow_list().is_some()
    }

    /// The saved accounts or what the Spaces hold changed: an open panel shows it.
    pub(crate) fn flow_space_read_accounts(&mut self, cx: &mut gpui::Context<Self>) {
        let Some(panel) = &mut self.native_sidebar.flow.space_panel else {
            return;
        };
        panel.accounts_asked += 1;
        let (asked, space) = (panel.accounts_asked, panel.space.clone());
        cx.spawn(async move |this, cx| {
            let answer = gx_rpc(None, "/api/readFlowLanes", json!({ "space": space })).await;
            let _ = this.update(cx, |this, cx| {
                let Some(panel) = &mut this.native_sidebar.flow.space_panel else {
                    return;
                };
                if panel.accounts_asked != asked || panel.space != space {
                    return;
                }
                match answer {
                    Ok(answer) => panel.accounts = Some(Ok(accounts_from(&answer))),
                    // What it shows stays while gxserver is away.
                    Err(_) if matches!(panel.accounts, Some(Ok(_))) => {}
                    Err(error) => panel.accounts = Some(Err(error.message)),
                }
                this.notify_flow_space_panel(cx);
            });
        })
        .detach();
    }

    /// An account added from the panel is ticked in its Space when that ticks accounts of the kind
    /// already; without any its chats use every account, and one tick would take the others away.
    pub(crate) fn flow_space_look_for_added(&mut self, cx: &mut gpui::Context<Self>) {
        let settings = self.settings_window_kind().is_some();
        let adding = &mut self.native_sidebar.flow.adding;
        adding.take_if(|adding| !settings && adding.since.elapsed() > SIGN_IN_TIME);
        let Some(space) = adding.as_ref().map(|adding| adding.space.clone()) else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let asked = json!({ "space": space });
            let Ok(answer) = gx_rpc(None, "/api/readFlowLanes", asked).await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                let flow = &mut this.native_sidebar.flow;
                let Some(adding) = flow.adding.as_mut().filter(|now| now.space == space) else {
                    return;
                };
                let rows = accounts_from(&answer);
                let here = rows.iter().filter(|row| row.here);
                let news = adding.news(here.map(|row| row.id.clone()).collect());
                let ticks =
                    |provider: &str| rows.iter().any(|row| row.on && row.provider == provider);
                let edits: Vec<FlowEdit> = rows
                    .iter()
                    .filter(|row| news.contains(&row.id) && !row.on && ticks(&row.provider))
                    .map(|row| row.tick(space.clone(), true))
                    .collect();
                if !edits.is_empty() {
                    this.gx_store_edit_flow_lanes_with_undo(edits, None, cx);
                }
            });
        })
        .detach();
    }

    /// Something was connected or signed out: an open panel shows it, and an app connected from
    /// one is turned on in its Space.
    pub(crate) fn flow_space_connectors_changed(&mut self, cx: &mut gpui::Context<Self>) {
        let settings = self.settings_window_kind().is_some();
        let flow = &mut self.native_sidebar.flow;
        flow.connecting
            .take_if(|connecting| !settings && connecting.since.elapsed() > SIGN_IN_TIME);
        if flow.connecting.is_some() || flow.space_panel.is_some() {
            self.flow_space_read_apps(cx);
        }
    }

    fn flow_space_read_apps(&mut self, cx: &mut gpui::Context<Self>) {
        if !connectors_on() {
            return;
        }
        cx.spawn(async move |this, cx| {
            let read = "/api/readConnectorsMap";
            let answer =
                gx_rpc_with_timeout(None, read, json!({ "programs": false }), APPS_TIMEOUT).await;
            let _ = this.update(cx, |this, cx| {
                let apps = answer
                    .map(|map| flow_connected_apps(&map))
                    .map_err(|error| error.message);
                if let Ok(apps) = &apps {
                    this.flow_space_connected(apps, cx);
                }
                if let Some(panel) = &mut this.native_sidebar.flow.space_panel
                    && (apps.is_ok() || !matches!(panel.apps, Some(Ok(_))))
                {
                    panel.apps = Some(apps);
                    this.notify_flow_space_panel(cx);
                }
            });
        })
        .detach();
    }

    /// Turns the apps that are new since Connect something on in its Space and off in the others.
    fn flow_space_connected(&mut self, apps: &[FlowHeld], cx: &mut gpui::Context<Self>) {
        let Some(connecting) = &mut self.native_sidebar.flow.connecting else {
            return;
        };
        let news = connecting.news(apps.iter().map(|app| app.id.clone()).collect());
        let edits: Vec<FlowEdit> = apps
            .iter()
            .filter(|app| news.contains(&app.id))
            .map(|app| FlowEdit::ConnectedInSpace {
                space: connecting.space.clone(),
                app: app.clone(),
            })
            .collect();
        if !edits.is_empty() {
            self.gx_store_edit_flow_lanes_with_undo(edits, None, cx);
        }
    }

    /// What the open panel's Space holds, with an edit on its way to gxserver in it.
    pub(super) fn flow_space_panel_holds(&self) -> FlowHolds {
        let panel = self.native_sidebar.flow.space_panel.as_ref();
        panel
            .and_then(|panel| self.gx_store_flow_space_holds(&panel.space))
            .unwrap_or_default()
    }

    /// The panel from top to bottom.
    pub(super) fn flow_space_panel_parts(&self) -> Vec<PanelPart> {
        use PanelPart::{Note, Row, Title};
        let Some(panel) = &self.native_sidebar.flow.space_panel else {
            return Vec::new();
        };
        let holds = self.flow_space_panel_holds();
        let say = |note: &'static str| Note(tr(note).to_string());
        let mut parts = vec![Title("Accounts", None)];
        match &panel.accounts {
            Some(Ok(accounts)) => {
                parts.extend(accounts_note(accounts).map(say));
                let rows = accounts.iter().map(|row| PanelRow::Account(row.id.clone()));
                parts.extend(rows.map(Row));
            }
            Some(Err(reason)) => parts.push(Note(reason.clone())),
            None => parts.push(say("Loading…")),
        }
        parts.push(Row(PanelRow::AddAccount));
        if connectors_on() {
            let only = holds.connectors.is_some();
            parts.push(Title("Connectors", only.then_some(PanelRow::EveryApp)));
            match &panel.apps {
                Some(Ok(apps)) => {
                    // Every note is one line, so a tick moves no row under the pointer.
                    parts.extend((!apps.is_empty()).then(|| match only {
                        true => say("Chats get the ticked apps. New ones stay off."),
                        false => say("Chats get the ticked apps. New ones are on too."),
                    }));
                    let rows = apps.iter().map(|app| PanelRow::App(app.id.clone()));
                    parts.extend(rows.map(Row));
                    parts.push(Row(PanelRow::Connect));
                }
                Some(Err(reason)) => parts.push(Note(reason.clone())),
                None => parts.push(say("Loading…")),
            }
        }
        parts.push(Title("Browser", None));
        parts.extend([PanelRow::Shared, PanelRow::Own].map(Row));
        let profiles = self.browser_profiles.profile_ids();
        let made = profiles.filter(|profile| *profile != BrowserProfileId::default_profile());
        parts.extend(made.map(PanelRow::Profile).map(Row));
        if let FlowBrowser::Profile(held) = &holds.browser
            && !self.flow_space_has_profile(held)
        {
            parts.push(Row(PanelRow::AwayProfile));
        }
        parts
    }

    /// Whether this computer has the browser profile a Space holds.
    fn flow_space_has_profile(&self, held: &FlowHeld) -> bool {
        let profile = held.id.parse().ok().map(BrowserProfileId);
        profile.is_some_and(|profile| self.browser_profiles.contains_profile(profile))
    }

    /// A click on a row, or Space and Enter on it.
    pub(super) fn pick_flow_space_row(
        &mut self,
        row: &PanelRow,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let holds = self.flow_space_panel_holds();
        let Some(panel) = &mut self.native_sidebar.flow.space_panel else {
            return;
        };
        let space = panel.space.clone();
        let edit = match row {
            PanelRow::Account(id) => {
                let Some(Ok(accounts)) = &mut panel.accounts else {
                    return;
                };
                let Some(account) = accounts.iter_mut().find(|account| account.id == *id) else {
                    return;
                };
                account.on = !account.on;
                panel.accounts_asked += 1;
                account.tick(space, account.on)
            }
            PanelRow::App(id) => {
                let Some(Ok(apps)) = &panel.apps else {
                    return;
                };
                let Some(app) = apps.iter().find(|app| app.id == *id) else {
                    return;
                };
                let gets = |app: &&FlowHeld| holds.has_connector(&app.id);
                FlowEdit::SpaceConnector {
                    space,
                    app: app.clone(),
                    on: !gets(&app),
                    others: apps.iter().filter(gets).cloned().collect(),
                }
            }
            PanelRow::EveryApp => FlowEdit::SpaceEveryConnector { space },
            PanelRow::AddAccount => {
                if let Some(Ok(accounts)) = &panel.accounts {
                    let here = accounts.iter().filter(|account| account.here);
                    let known = here.map(|account| account.id.clone()).collect();
                    self.native_sidebar.flow.adding = AddedFor::new(space, known);
                }
                self.close_flow_space_panel(cx);
                return self.open_gpui_settings_accounts_page(Some(window), cx);
            }
            PanelRow::Connect => {
                if let Some(Ok(apps)) = &panel.apps {
                    let known = apps.iter().map(|app| app.id.clone()).collect();
                    self.native_sidebar.flow.connecting = AddedFor::new(space, known);
                }
                self.close_flow_space_panel(cx);
                return self.open_gpui_settings_tab("connectors", Some(window), cx);
            }
            PanelRow::Shared | PanelRow::Own | PanelRow::Profile(_) => {
                if browser_row(&holds.browser) == *row {
                    return;
                }
                let profile = match row {
                    PanelRow::Profile(profile) => Some(FlowHeld {
                        id: profile.0.to_string(),
                        name: self.browser_profiles.label(*profile),
                        also: None,
                    }),
                    _ => None,
                };
                let id = space.id.clone();
                let own = *row == PanelRow::Own;
                let edit = FlowEdit::SpaceBrowser {
                    space,
                    own,
                    profile,
                };
                self.gx_store_edit_flow_lanes(vec![edit], cx);
                return self.gx_store_sign_ins_picked(&id, cx);
            }
            PanelRow::AwayProfile => return,
        };
        self.gx_store_edit_flow_lanes(vec![edit], cx);
        self.notify_flow_space_panel(cx);
    }

    pub(super) fn flow_space_panel_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let parts = self.flow_space_panel_parts();
        let rows: Vec<&PanelRow> = parts.iter().filter_map(PanelPart::row).collect();
        let Some(panel) = &mut self.native_sidebar.flow.space_panel else {
            return;
        };
        let key = &event.keystroke;
        if key.modifiers.platform || key.modifiers.control || key.modifiers.alt {
            return;
        }
        let at = panel.at.as_ref();
        let at = at.and_then(|at| rows.iter().position(|row| *row == at));
        let last = rows.len().saturating_sub(1);
        let to = match key.key.as_str() {
            "escape" => {
                self.close_flow_space_panel(cx);
                None
            }
            "enter" | "space" => {
                if let Some(at) = at {
                    self.pick_flow_space_row(rows[at], window, cx);
                }
                None
            }
            "tab" if key.modifiers.shift => Some(at.map_or(last, |at| at.saturating_sub(1))),
            "up" => Some(at.map_or(last, |at| at.saturating_sub(1))),
            "down" | "tab" => Some(at.map_or(0, |at| (at + 1).min(last))),
            "home" => Some(0),
            "end" => Some(last),
            _ => return,
        };
        window.prevent_default();
        cx.stop_propagation();
        if let (Some(to), Some(panel)) = (to, &mut self.native_sidebar.flow.space_panel) {
            panel.at = rows.get(to).map(|row| (*row).clone());
            let shown = parts
                .iter()
                .position(|part| part.row() == panel.at.as_ref())
                .unwrap_or_default();
            // The first row brings the title above it along.
            panel.scroll.scroll_to_item(if to == 0 { 0 } else { shown });
            self.notify_flow_space_panel(cx);
        }
    }
}

/// The row of the sign-ins a Space's pages have now.
pub(super) fn browser_row(browser: &FlowBrowser) -> PanelRow {
    match browser {
        FlowBrowser::Shared => PanelRow::Shared,
        FlowBrowser::Own(_) => PanelRow::Own,
        FlowBrowser::Profile(held) => held.id.parse().map_or(PanelRow::AwayProfile, |id| {
            PanelRow::Profile(BrowserProfileId(id))
        }),
    }
}

/// Whether Connectors is on in Settings > Extensions.
pub(super) fn connectors_on() -> bool {
    let settings = crate::shared_settings::shared_sidebar_settings_snapshot();
    built_in_extensions::enabled(settings.object(), built_in_extensions::CONNECTORS)
}

/// What ticking does, in the words that fit what is ticked. One line each, so a tick moves no row
/// under the pointer.
fn accounts_note(accounts: &[AccountRow]) -> Option<&'static str> {
    // Whether any is ticked, and whether Ghostex may pick one of them by itself.
    let ticked = |provider: &str| {
        let on = |row: &&AccountRow| row.on && row.provider == provider;
        let mut rows = accounts.iter().filter(on);
        let mut picks = rows.clone().filter(|row| row.here && !row.off);
        (rows.next().is_some(), picks.any(|row| !row.manual))
    };
    Some(match (ticked("claude"), ticked("codex")) {
        _ if accounts.is_empty() => return None,
        ((false, _), (false, _)) => "None ticked, so chats use any account.",
        ((true, true), (true, true)) => "Chats use only these, then ask you.",
        ((true, true), (false, _)) => "Claude chats use only these, then ask you.",
        ((false, _), (true, true)) => "Codex chats use only these, then ask you.",
        ((true, false), (true, true)) => "Claude chats ask you each time which to use.",
        ((true, true), (true, false)) => "Codex chats ask you each time which to use.",
        _ => "Chats ask you each time which to use.",
    })
}

fn accounts_from(answer: &Value) -> Vec<AccountRow> {
    let rows = answer["holds"]["accounts"].as_array().into_iter().flatten();
    rows.filter_map(|row| serde_json::from_value(row.clone()).ok())
        .collect()
}
