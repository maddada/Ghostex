//! Settings › Connectors: a home list of what agents can use, with an app's, an agent's, the
//! sign-ins' and the rules' own views (view.rs). Reads `/api/readConnectors` and
//! `/api/readConnectorsMap` again after each action and on connectorsChanged.
//! SEE-ALSO: server/src/connectors/ (the routes), server/src/connectors/gate.rs (the experimental
//! switch this page follows, `SettingsStore::connectors_visible`).
mod actions;
mod agent_view;
mod app_view;
mod claude_steps;
mod cli;
mod cli_start;
mod composio;
mod connect_dialog;
mod data;
mod executor;
mod home;
mod look;
mod main_computer;
mod remote_executor;
mod rules;
mod servers;
mod signin_panel;
mod view;
mod widgets;

use super::super::fields::notice::{greyed_out, is_service_unreachable, service_unreachable_state};
use super::super::fields::{
    ButtonVariant, FieldStates, SettingsPage, settings_button, static_note,
};
use super::super::model::SettingsTabId;
use super::super::page::{PageBlock, settings_page};
use super::super::rail::{rail_pages, render_no_matches};
use super::super::store::{SettingsStore, SettingsStoreEvent};
use gpui::{
    AnyElement, AnyView, App, AppContext as _, Context, Entity, IntoElement, ParentElement as _,
    Render, Styled as _, Window, div, px,
};
use gpui_component::h_flex;
use serde_json::Value;
use std::collections::{HashMap, HashSet};

pub(crate) fn connectors_tab_view(store: &Entity<SettingsStore>, cx: &mut App) -> AnyView {
    cx.new(|cx| ConnectorsTab::new(store.clone(), cx)).into()
}

pub(crate) struct ConnectorsTab {
    store: Entity<SettingsStore>,
    fields: FieldStates,
    /// The last `/api/readConnectors` answer.
    connectors: Option<Value>,
    error: Option<String>,
    /// A read is in flight.
    loading: bool,
    /// Actions in flight, keyed `<workspace>:<action>`, so their buttons show the wait.
    busy: HashSet<String>,
    /// A line to show under a workspace's section after an action (a sign-in code, what to do in
    /// the browser), keyed `<workspace>:<section>`.
    notes: HashMap<String, String>,
    /// A browser sign-in waiting to be finished, keyed `<workspace>:<section>` (signin_panel.rs).
    pending: HashMap<String, signin_panel::PendingSignIn>,
    /// gh and gws sign-ins waiting for their link, keyed `<workspace>:cli-<tool>` (cli_start.rs).
    cli_starts: HashMap<String, cli_start::CliStart>,
    /// Why a gh or gws sign-in didn't start, shown in its row until it is tried again.
    cli_failures: HashMap<String, String>,
    /// Numbers each gh or gws sign-in start.
    cli_generation: u64,
    /// The self-hosted Executor address row is open.
    executor_host_open: bool,
    remote_executor: remote_executor::RemoteExecutor,
    remote_generation: u64,
    /// The open view (view.rs).
    view: view::View,
    /// The last `/api/readConnectorsMap` answer, and why the last read failed.
    map: Option<Value>,
    map_error: Option<String>,
    /// The page was the active one at the last store change, to read again when it comes back.
    was_active: bool,
    /// The next read while the Executor CLI installs.
    pending_reread: Option<gpui::Task<()>>,
    /// The Connect dialog, while open (connect_dialog.rs).
    connect: Option<connect_dialog::ConnectDialog>,
}

impl SettingsPage for ConnectorsTab {
    fn settings_store(&self) -> &Entity<SettingsStore> {
        &self.store
    }

    fn field_states(&mut self) -> &mut FieldStates {
        &mut self.fields
    }
}

impl ConnectorsTab {
    fn new(store: Entity<SettingsStore>, cx: &mut Context<Self>) -> Self {
        super::machine_picker::request_machine_states(&store, cx);
        cx.observe(&store, |page: &mut Self, store, cx| {
            let active = store.read(cx).active_tab() == SettingsTabId::Connectors;
            if active && !page.was_active {
                page.reload_and_recheck(cx);
            }
            page.was_active = active;
            cx.notify();
        })
        .detach();
        cx.subscribe(
            &store,
            |page: &mut Self, _, event: &SettingsStoreEvent, cx| {
                let SettingsStoreEvent::HostPayload(kind) = event;
                if kind == "connectorsChanged" {
                    page.reload(cx);
                }
            },
        )
        .detach();
        cx.spawn(async move |page, cx| {
            let _ = page.update(cx, |page, cx| {
                page.reload_and_recheck(cx);
                page.resume_claude_steps(cx);
            });
        })
        .detach();
        Self {
            store,
            fields: FieldStates::default(),
            connectors: None,
            error: None,
            loading: false,
            busy: HashSet::new(),
            notes: HashMap::new(),
            pending: HashMap::new(),
            cli_starts: HashMap::new(),
            cli_failures: HashMap::new(),
            cli_generation: 0,
            executor_host_open: false,
            remote_executor: Default::default(),
            remote_generation: 0,
            view: view::View::Home,
            map: None,
            map_error: None,
            was_active: true,
            pending_reread: None,
            connect: None,
        }
    }

    fn rpc_available(&self, cx: &App) -> bool {
        self.store.read(cx).request().gxserver_rpc_available
    }

    fn is_busy(&self, workspace: &str, action: &str) -> bool {
        self.busy.contains(&data::busy_key(workspace, action))
    }
}

impl Render for ConnectorsTab {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (p, search, matching) = {
            let store = self.store.read(cx);
            let matching: Vec<SettingsTabId> = if store.is_searching() {
                rail_pages(store).into_iter().map(|page| page.tab).collect()
            } else {
                Vec::new()
            };
            (
                store.palette(),
                store.tab_search(SettingsTabId::Connectors),
                matching,
            )
        };
        let mut blocks: Vec<PageBlock> = Vec::new();
        if search.tab.is_searching && !search.tab.has_visible() {
            let store = self.store.clone();
            blocks.push(PageBlock::plain(render_no_matches(
                &p,
                SettingsTabId::Connectors,
                &matching,
                move |tab, _window, cx| store.update(cx, |store, cx| store.set_active_tab(tab, cx)),
            )));
            return div().size_full().child(settings_page(
                &self.store,
                SettingsTabId::Connectors,
                &p,
                blocks,
                cx,
            ));
        }
        let searching = search.tab.is_searching;
        let view = if searching {
            view::View::Home
        } else {
            self.view.clone()
        };
        // Sign-ins with a connected computer picked: Executor on that computer only.
        let mut picker = None;
        if view == view::View::SignIns {
            let store = self.store.clone();
            let selected = super::machine_picker::picked_machine_choice(&store, cx);
            picker = super::machine_picker::render_machine_picker_described(
                self,
                &p,
                &store,
                |name| match name {
                    Some(name) => format!(
                        "Set up Executor on {name}. Select the local computer for other sign-ins."
                    ),
                    None => "Pick a connected computer to set up Executor there.".into(),
                },
                window,
                cx,
            );
            if let Some(choice) = selected {
                blocks.push(PageBlock::plain(self.sub_view_header(&p, "Sign-ins", cx)));
                blocks.extend(picker.map(PageBlock::plain));
                if let Some(section) = self.remote_executor_section(&p, choice, cx) {
                    blocks.push(PageBlock::section("remote-executor".to_string(), section));
                }
                return div().size_full().child(settings_page(
                    &store,
                    SettingsTabId::Connectors,
                    &p,
                    blocks,
                    cx,
                ));
            }
            self.remote_executor = Default::default();
        }
        let refresh = settings_button(
            &p,
            "connectors-reload",
            if self.loading {
                "Reading…"
            } else {
                "Refresh"
            },
            Some("modals/settings/refresh.svg"),
            ButtonVariant::Outline,
            self.loading || !self.rpc_available(cx),
            None,
            |page: &mut Self, _window, cx| page.reload(cx),
            cx,
        );
        let header: AnyElement = match &view {
            view::View::Home => {
                let workspaces = data::workspaces(self.map.as_ref().or(self.connectors.as_ref()));
                let connect = (workspaces.len() == 1).then(|| {
                    let id = data::text(&workspaces[0], "workspaceId");
                    self.connect_button(&p, &id, cx)
                });
                // The page's own subtitle already says what Connectors are for.
                h_flex()
                    .w_full()
                    .gap(px(12.0))
                    .items_center()
                    .justify_end()
                    .child(refresh)
                    .children(connect)
                    .into_any_element()
            }
            view::View::App { workspace, service } => {
                let (workspace, service) = (workspace.clone(), service.clone());
                let (header, sections) = self.app_view(&p, &workspace, &service, cx);
                blocks.push(PageBlock::plain(header));
                self.push_status_blocks(&p, &mut blocks, cx);
                blocks.extend(
                    sections
                        .into_iter()
                        .map(|(key, section)| PageBlock::section(key, section)),
                );
                return self.finish(&p, blocks, window, cx);
            }
            view::View::Agent { workspace, agent } => {
                let (workspace, agent) = (workspace.clone(), agent.clone());
                let (header, sections) = self.agent_view(&p, &workspace, &agent, cx);
                blocks.push(PageBlock::plain(header));
                self.push_status_blocks(&p, &mut blocks, cx);
                blocks.extend(
                    sections
                        .into_iter()
                        .map(|(key, section)| PageBlock::section(key, section)),
                );
                return self.finish(&p, blocks, window, cx);
            }
            view::View::SignIns => self.sub_view_header(&p, "Sign-ins", cx),
            view::View::Rules => self.sub_view_header(&p, "Rules for apps and tools", cx),
        };
        blocks.push(PageBlock::plain(header));
        let first_control_block = blocks.len();
        self.push_status_blocks(&p, &mut blocks, cx);
        blocks.extend(picker.map(PageBlock::plain));
        // While searching, every matching section shows, whatever the view.
        let section_shown = |section: &str| {
            let result = search.section(section);
            if result.is_searching {
                result.has_visible()
            } else {
                view.shows_section(section)
            }
        };
        if section_shown("map") || section_shown("services") {
            for (key, section) in self.home_sections(&p, cx) {
                blocks.push(PageBlock::section(key, section));
            }
        }
        let workspaces = data::workspaces(self.connectors.as_ref());
        let executor = self
            .connectors
            .as_ref()
            .and_then(|connectors| connectors.get("executor"))
            .filter(|executor| executor.is_object())
            .cloned();
        // Which computer holds the sign-ins (main_computer.rs), above the sign-ins themselves.
        if section_shown("executor")
            && let Some(section) = self.main_computer_section(&p, window, cx)
        {
            blocks.push(PageBlock::section("main-computer".to_string(), section));
        }
        // The main computer's mirrored status must never drive local installer or sign-out buttons.
        let remote_main = self
            .connectors
            .as_ref()
            .and_then(|value| value.get("connectorsMain"))
            .filter(|main| main["thisComputer"] == false && main["state"] != "older");
        if section_shown("executor")
            && let Some(main) = remote_main
        {
            blocks.push(PageBlock::plain(static_note(
                &p,
                format!(
                    "For Executor, select {} in the computer picker at the top of Sign-ins.",
                    data::text(main, "name")
                ),
                false,
            )));
        } else if section_shown("executor")
            && let Some(executor) = executor.as_ref()
        {
            if let Some(section) = self.executor_section(&p, executor, window, cx) {
                blocks.push(PageBlock::section("executor".to_string(), section));
            }
            if let Some(section) = self.executor_apps_section(&p, executor, cx) {
                blocks.push(PageBlock::section("executor-apps".to_string(), section));
            }
        }
        for workspace in &workspaces {
            let id = data::text(workspace, "workspaceId");
            if section_shown("composio")
                && let Some(section) =
                    self.composio_section(&p, workspace, self.titled(workspace, "Composio"), cx)
            {
                blocks.push(PageBlock::section(format!("{id}-composio"), section));
            }
            if section_shown("cli")
                && let Some(section) = self.cli_section(
                    &p,
                    workspace,
                    self.titled(workspace, "Command-line sign-ins"),
                    cx,
                )
            {
                blocks.push(PageBlock::section(format!("{id}-cli"), section));
            }
            if section_shown("rules")
                && let Some(section) = self.rules_section(
                    &p,
                    workspace,
                    self.titled(workspace, "When agents change something"),
                    cx,
                )
            {
                blocks.push(PageBlock::section(format!("{id}-rules"), section));
            }
        }
        if self.error.as_deref().is_some_and(is_service_unreachable) {
            for block in &mut blocks[first_control_block..] {
                let element = std::mem::replace(&mut block.element, gpui::Empty.into_any_element());
                block.element = greyed_out(element);
            }
        }
        self.finish(&p, blocks, window, cx)
    }
}

impl ConnectorsTab {
    /// "‹ Connectors" and the view's title, with Refresh.
    fn sub_view_header(
        &mut self,
        p: &super::super::palette::SettingsPalette,
        title: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let refresh = settings_button(
            p,
            "connectors-reload",
            if self.loading {
                "Reading…"
            } else {
                "Refresh"
            },
            Some("modals/settings/refresh.svg"),
            ButtonVariant::Outline,
            self.loading || !self.rpc_available(cx),
            None,
            |page: &mut Self, _window, cx| page.reload(cx),
            cx,
        );
        h_flex()
            .w_full()
            .gap(px(12.0))
            .items_end()
            .child(div().flex_1().min_w_0().child(look::view_header(
                p,
                gpui::Empty.into_any_element(),
                title,
                "",
                cx,
            )))
            .child(refresh)
            .into_any_element()
    }

    /// The service's state and a read error, then the Claude logins helper's steps.
    fn push_status_blocks(
        &mut self,
        p: &super::super::palette::SettingsPalette,
        blocks: &mut Vec<PageBlock>,
        cx: &mut Context<Self>,
    ) {
        if self.error.as_deref().is_some_and(is_service_unreachable) {
            blocks.push(PageBlock::plain(service_unreachable_state(
                p,
                "connectors-unreachable",
                |page: &mut Self, _window, cx| page.reload(cx),
                cx,
            )));
        } else if let Some(error) = self.error.clone() {
            blocks.push(PageBlock::plain(static_note(
                p,
                crate::app::screenshot_mode::masked_string(error),
                true,
            )));
        }
        // The Claude logins helper's steps, whichever view is open (claude_steps.rs).
        if let Some(section) = self.claude_steps_section(p, cx) {
            blocks.push(PageBlock::section("claude-steps".to_string(), section));
        }
    }

    fn finish(
        &mut self,
        p: &super::super::palette::SettingsPalette,
        blocks: Vec<PageBlock>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let dialog = self.render_connect_dialog(p, window, cx);
        div()
            .size_full()
            .child(settings_page(
                &self.store,
                SettingsTabId::Connectors,
                p,
                blocks,
                cx,
            ))
            .children(dialog)
    }
}
