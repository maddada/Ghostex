//! What a Space holds: the accounts its chats use, the connected apps they get and whose sign-ins its
//! pages open with. This reads it for the pages of Edit Space (app/window/space_editor_holds.rs) and
//! saves what is picked there.

use std::time::{Duration, Instant};

use ghostex_gx_core::flow_lanes::{
    FlowBrowser, FlowEdit, FlowHeld, FlowHolds, FlowSpaceRef, flow_connected_apps,
};
use ghostex_gx_core::{HOME_SPACE_ID, OTHER_SPACE_ID};
use ghostex_settings_catalog::built_in_extensions;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::GhostexGpuiApp;
use crate::app::gx_store::{gx_rpc, gx_rpc_with_timeout};
use crate::app::helpers::agents_hub::workspace_tab_visuals::*;
use crate::app::model::BrowserProfileId;
use crate::app::model::app_modal_kind::GpuiAppModalKind;
use crate::app::screenshot_mode::{account_emails_hidden, masked_string};
use crate::app::titlebar::account_usage::account_display_text;
use crate::app::window::space_editor_modal::GpuiSpaceEditorModalWindow;
use crate::app::window::space_editor_modal::space_editor_holds::*;

/// The apps are read from every agent's own settings too.
const APPS_TIMEOUT: Duration = Duration::from_secs(30);
/// How long a sign-in, which goes on in the browser, may take once Settings is closed.
const SIGN_IN_TIME: Duration = Duration::from_secs(10 * 60);

/// The Space whose pages Edit Space shows.
pub(crate) struct OpenHolds {
    space: FlowSpaceRef,
    /// `None` until read.
    accounts: Option<Result<Vec<AccountRow>, String>>,
    apps: Option<Result<Vec<FlowHeld>, String>>,
    /// The newest read of the accounts, or the pick after it: an older answer is dropped.
    accounts_asked: u64,
}

/// A saved account, as gxserver lists it for a Space (server/src/accounts/space_pool.rs).
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct AccountRow {
    id: String,
    also: Option<String>,
    name: String,
    email: Option<String>,
    provider: String,
    on: bool,
    /// Signed in on this computer.
    here: bool,
    /// Turned off in Settings.
    off: bool,
    /// Ghostex never picks it by itself.
    manual: bool,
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

    fn shown(&self) -> ShownAccount {
        let codex = self.provider == "codex";
        let agent = if codex { "codex" } else { "claude" };
        let name = match self.name.trim() {
            "" => ghostex_i18n::tr("An account"),
            name => name,
        };
        let email = self.email.as_deref().filter(|email| *email != name);
        ShownAccount {
            id: self.id.clone(),
            kind: match codex {
                true => AccountKind::Codex,
                false => AccountKind::Claude,
            },
            icon: workspace_tab_agent_icon_path(agent)
                .map(|path| (path, chrome_agent_icon_color(agent))),
            name: account_display_text(name),
            email: email
                .filter(|_| !account_emails_hidden())
                .map(str::to_string),
            on: self.on,
            here: self.here,
            paused: self.off,
            manual: self.manual,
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
    /// Whether the chats of a Space can be limited here, Home's among them: Other and Active projects
    /// are no Spaces.
    pub(crate) fn flow_space_can_hold(&self, space: &str) -> bool {
        self.islands_on() && space != OTHER_SPACE_ID && self.gx_store_flow_list().is_some()
    }

    /// What Edit Space shows of `space` when it opens; `None` where it has no such pages.
    /// `flow_space_read_holds` reads the rest once the window is there.
    pub(crate) fn flow_space_open_holds(&mut self, space: Option<&str>) -> Option<SpaceHoldsShown> {
        self.native_sidebar.flow.space_holds = None;
        let space = space.filter(|space| self.flow_space_can_hold(space))?;
        let space = match space == HOME_SPACE_ID {
            // Home is none of the Spaces a project can move to, which is what the store lists.
            true => FlowSpaceRef::home(),
            false => {
                let mut spaces = self.gx_store_flow_spaces().into_iter();
                spaces.find(|tile| tile.space.id == space)?.space
            }
        };
        self.native_sidebar.flow.space_holds = Some(OpenHolds {
            space,
            accounts: None,
            apps: None,
            accounts_asked: 0,
        });
        self.flow_space_holds_shown()
    }

    pub(crate) fn flow_space_read_holds(&mut self, cx: &mut gpui::Context<Self>) {
        self.flow_space_read_accounts(cx);
        if self.flow_space_holds_open() {
            self.flow_space_read_apps(cx);
        }
    }

    /// Whether Edit Space shows what a Space holds.
    pub(crate) fn flow_space_holds_open(&self) -> bool {
        self.native_sidebar.flow.space_holds.is_some()
            && self.native_app_modal_kind() == Some(GpuiAppModalKind::SidebarSpaceEditor)
    }

    fn show_flow_space_holds(&mut self, cx: &mut gpui::Context<Self>) {
        let Some(shown) = self.flow_space_holds_shown() else {
            return;
        };
        self.update_native_app_modal(
            GpuiAppModalKind::SidebarSpaceEditor,
            cx,
            |view: &mut GpuiSpaceEditorModalWindow, _, cx| view.show_holds(shown, cx),
        );
    }

    fn flow_space_holds_shown(&self) -> Option<SpaceHoldsShown> {
        let open = self.native_sidebar.flow.space_holds.as_ref()?;
        // With an edit on its way to gxserver in it.
        let holds = self.gx_store_flow_space_holds(&open.space);
        let holds = holds.unwrap_or_default();
        Some(SpaceHoldsShown {
            accounts: shown_list(&open.accounts, AccountRow::shown),
            connectors: connectors_on().then(|| ShownConnectors {
                apps: shown_list(&open.apps, |app| shown_app(app, &holds)),
                only: holds.connectors.is_some(),
            }),
            browser: self.flow_space_sign_ins(&holds.browser),
        })
    }

    fn flow_space_sign_ins(&self, picked: &FlowBrowser) -> Vec<ShownSignIns> {
        let row = |pick, name, on| ShownSignIns { pick, name, on };
        let mut rows = vec![
            row(
                SignInsPick::Shared,
                String::new(),
                matches!(picked, FlowBrowser::Shared),
            ),
            row(
                SignInsPick::Own,
                String::new(),
                matches!(picked, FlowBrowser::Own(_)),
            ),
        ];
        let held = match picked {
            FlowBrowser::Profile(held) => Some(held),
            _ => None,
        };
        let profiles = self.browser_profiles.profile_ids();
        let made = profiles.filter(|profile| *profile != BrowserProfileId::default_profile());
        rows.extend(made.map(|profile| {
            let id = profile.0.to_string();
            let on = held.is_some_and(|held| held.id == id);
            let name = self.browser_profiles.label(profile);
            row(SignInsPick::Profile(id), name, on)
        }));
        if let Some(held) = held.filter(|_| !rows.iter().any(|row| row.on)) {
            rows.push(row(SignInsPick::Away, held.name.clone(), true));
        }
        rows
    }

    /// The saved accounts or what the Spaces hold changed: an open Edit Space shows it.
    pub(crate) fn flow_space_read_accounts(&mut self, cx: &mut gpui::Context<Self>) {
        if !self.flow_space_holds_open() {
            return;
        }
        let Some(open) = &mut self.native_sidebar.flow.space_holds else {
            return;
        };
        open.accounts_asked += 1;
        let (asked, space) = (open.accounts_asked, open.space.clone());
        cx.spawn(async move |this, cx| {
            let answer = gx_rpc(None, "/api/readFlowLanes", json!({ "space": space })).await;
            let _ = this.update(cx, |this, cx| {
                let Some(open) = &mut this.native_sidebar.flow.space_holds else {
                    return;
                };
                if open.accounts_asked == asked && open.space == space {
                    match answer {
                        Ok(answer) => open.accounts = Some(Ok(accounts_from(&answer))),
                        // What it shows stays while gxserver is away.
                        Err(_) if matches!(open.accounts, Some(Ok(_))) => {}
                        Err(error) => open.accounts = Some(Err(error.message)),
                    }
                }
                this.show_flow_space_holds(cx);
            });
        })
        .detach();
    }

    /// An account added from Edit Space is ticked in its Space when that ticks accounts of the kind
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

    /// Something was connected or signed out: an open Edit Space shows it, and an app connected
    /// from one is turned on in its Space.
    pub(crate) fn flow_space_connectors_changed(&mut self, cx: &mut gpui::Context<Self>) {
        let settings = self.settings_window_kind().is_some();
        let connecting = &mut self.native_sidebar.flow.connecting;
        connecting.take_if(|connecting| !settings && connecting.since.elapsed() > SIGN_IN_TIME);
        if connecting.is_some() || self.flow_space_holds_open() {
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
                if let Some(open) = &mut this.native_sidebar.flow.space_holds
                    && (apps.is_ok() || !matches!(open.apps, Some(Ok(_))))
                {
                    open.apps = Some(apps);
                    this.show_flow_space_holds(cx);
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

    /// What was picked in Edit Space, which shows it at once.
    pub(crate) fn pick_flow_space_holds(
        &mut self,
        pick: SpaceHoldsPick,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(open) = &mut self.native_sidebar.flow.space_holds else {
            return;
        };
        let space = open.space.clone();
        let apps = match &open.apps {
            Some(Ok(apps)) => apps.as_slice(),
            _ => &[],
        };
        let edits = match pick {
            SpaceHoldsPick::Accounts { ids, on } => {
                let Some(Ok(accounts)) = &mut open.accounts else {
                    return;
                };
                open.accounts_asked += 1;
                let changed = accounts
                    .iter_mut()
                    .filter(|account| account.on != on && ids.contains(&account.id));
                changed
                    .map(|account| {
                        account.on = on;
                        account.tick(space.clone(), on)
                    })
                    .collect()
            }
            SpaceHoldsPick::App { id, on } => {
                let Some(app) = apps.iter().find(|app| app.id == id).cloned() else {
                    return;
                };
                let apps = apps.to_vec();
                let holds = self.gx_store_flow_space_holds(&space).unwrap_or_default();
                let gets = |app: &FlowHeld| holds.has_connector(&app.id);
                vec![FlowEdit::SpaceConnector {
                    space,
                    app,
                    on,
                    others: apps.into_iter().filter(gets).collect(),
                }]
            }
            SpaceHoldsPick::OnlyApps(ids) => {
                let held = |app: &&FlowHeld| ids.contains(&app.id);
                // The edit names one app; picking none is the first one left out of an empty list.
                let Some(app) = apps.iter().find(held).or(apps.first()) else {
                    return;
                };
                vec![FlowEdit::SpaceConnector {
                    space,
                    on: held(&app),
                    app: app.clone(),
                    others: apps.iter().filter(held).cloned().collect(),
                }]
            }
            SpaceHoldsPick::EveryApp => vec![FlowEdit::SpaceEveryConnector { space }],
            SpaceHoldsPick::SignIns(pick) => return self.pick_flow_space_sign_ins(space, pick, cx),
            SpaceHoldsPick::AddAccount => {
                if let Some(Ok(accounts)) = &open.accounts {
                    let here = accounts.iter().filter(|account| account.here);
                    let known = here.map(|account| account.id.clone()).collect();
                    self.native_sidebar.flow.adding = AddedFor::new(space, known);
                }
                return self.open_gpui_settings_accounts_page(None, cx);
            }
            SpaceHoldsPick::Connect => {
                if let Some(Ok(apps)) = &open.apps {
                    let known = apps.iter().map(|app| app.id.clone()).collect();
                    self.native_sidebar.flow.connecting = AddedFor::new(space, known);
                }
                return self.open_gpui_settings_tab("connectors", None, cx);
            }
        };
        self.gx_store_edit_flow_lanes(edits, cx);
        self.show_flow_space_holds(cx);
    }

    fn pick_flow_space_sign_ins(
        &mut self,
        space: FlowSpaceRef,
        pick: SignInsPick,
        cx: &mut gpui::Context<Self>,
    ) {
        let own = pick == SignInsPick::Own;
        let profile = match pick {
            SignInsPick::Shared | SignInsPick::Own => None,
            SignInsPick::Away => return,
            SignInsPick::Profile(id) => {
                let Ok(profile) = id.parse().map(BrowserProfileId) else {
                    return;
                };
                let name = self.browser_profiles.label(profile);
                Some(FlowHeld {
                    id,
                    name,
                    also: None,
                })
            }
        };
        let id = space.id.clone();
        let edit = FlowEdit::SpaceBrowser {
            space,
            own,
            profile,
        };
        self.gx_store_edit_flow_lanes(vec![edit], cx);
        self.gx_store_sign_ins_picked(&id, cx);
        self.show_flow_space_holds(cx);
    }
}

fn shown_list<T, S>(read: &Option<Result<Vec<T>, String>>, show: impl Fn(&T) -> S) -> HeldList<S> {
    match read {
        None => HeldList::Loading,
        Some(Ok(rows)) => HeldList::Read(rows.iter().map(show).collect()),
        Some(Err(reason)) => HeldList::Failed(reason.clone()),
    }
}

fn shown_app(app: &FlowHeld, holds: &FlowHolds) -> ShownApp {
    // Two connections of one service carry the names the user gave them.
    let (name, label) = app
        .name
        .split_once(" \u{b7} ")
        .unwrap_or((app.name.as_str(), ""));
    ShownApp {
        id: app.id.clone(),
        name: name.to_string(),
        label: masked_string(label),
        logo: app_logo(&app.id).into(),
        on: holds.has_connector(&app.id),
    }
}

/// A connected app's logo, or a plug, as Settings > Connectors draws it.
fn app_logo(id: &str) -> String {
    let service = match id.split('/').next().unwrap_or(id) {
        "discordbot" => "discord",
        service => service,
    };
    match ghostex_gx_chat_core::transcript::tool_apps::tool_app_svg(service) {
        Some(_) => format!("chat-tool-apps/{service}.svg"),
        None => "modals/settings/plug-connected.svg".to_string(),
    }
}

/// Whether Connectors is on in Settings > Extensions.
fn connectors_on() -> bool {
    let settings = crate::shared_settings::shared_sidebar_settings_snapshot();
    built_in_extensions::enabled(settings.object(), built_in_extensions::CONNECTORS)
}

fn accounts_from(answer: &Value) -> Vec<AccountRow> {
    let rows = answer["holds"]["accounts"].as_array().into_iter().flatten();
    rows.filter_map(|row| serde_json::from_value(row.clone()).ok())
        .collect()
}
