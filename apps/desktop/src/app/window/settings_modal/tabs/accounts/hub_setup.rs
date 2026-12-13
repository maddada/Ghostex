//! Set up a hub in Settings > Accounts (`Pane::SetUpHub`): the same setup as `ghostex accounts
//! hub setup` (server/src/accounts/hub/setup/, `POST /api/cliproxyHubSetup`), run on this computer
//! or on a machine from Settings > Remote, with its progress while it runs, what it did, and
//! Sign in buttons for Claude and Codex accounts on the new hub.
//!
//! CDXC:AgentProviders 2026-12-13 DECISION: User, on the CLIProxyAPI hub setup page: "i want a button in the settings for this please in accounts page". The button runs the CLI's own setup on the computer picked here; when that is another computer, this computer is connected to the hub too, as the CLI does, and the keys the hub computer answers go straight into this computer's hub list and are dropped.
//! SEE-ALSO: server/src/ghostex_cli/accounts_hub_setup.rs, apps/desktop/src/app/remote_conn/settings_rpc.rs (`/api/cliproxyHubSetup`).
use super::super::super::super::native_modal_kit::*;
use super::super::super::fields::{
    SizedButtonSize, SizedButtonVariant, settings_icon, settings_sized_button,
};
use super::super::super::palette::SettingsPalette;
use super::super::super::store::store_machine_gxserver_rpc;
use super::editor::DETAIL_INSET;
use super::list::list_item;
use super::{AccountsTab, Pane};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, Styled as _, Task, div, px,
};
use gpui_component::{h_flex, v_flex};
use serde_json::{Map, Value, json};
use std::time::Duration;

const ENDPOINT: &str = "/api/cliproxyHubSetup";
const PROGRESS_POLL: Duration = Duration::from_secs(1);
/// A download, a restart and the 45 seconds the hub has to answer fit well inside this.
const SETUP_TIMEOUT: Duration = Duration::from_secs(10 * 60);

/// Where a setup stands.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub(crate) enum SetupStatus {
    #[default]
    Idle,
    Running,
    Done,
    Failed(String),
}

/// The Set up a hub pane's state; it outlives the pane, so a setup that runs keeps going when the
/// user looks elsewhere.
#[derive(Default)]
pub(crate) struct HubSetup {
    /// The computer it runs on: `None` is this computer, else a Settings > Remote machine id.
    pub(crate) target: Option<String>,
    pub(crate) target_name: String,
    pub(crate) status: SetupStatus,
    /// What the hub computer reported so far.
    pub(crate) lines: Vec<String>,
    /// The answer without its keys.
    pub(crate) result: Option<Value>,
    /// The hub's address once it is set up (`result.address`).
    pub(crate) address: Option<String>,
    /// Whether this computer's hub list has it (the hub computer's own list, or the add below).
    pub(crate) connected_here: bool,
    poll: Option<Task<()>>,
}

/// A Sign in the page runs once it shows this computer's accounts again (`drive_pending_hub_sign_in`).
pub(crate) struct PendingHubSignIn {
    pub(crate) address: String,
    pub(crate) provider: &'static str,
}

fn text(p: &SettingsPalette, value: &str, muted: bool) -> AnyElement {
    div()
        .text_size(px(12.5))
        .line_height(px(18.5))
        .text_color(hsla(if muted { p.muted } else { p.foreground }))
        .child(ghostex_i18n::tr(value).to_string())
        .into_any_element()
}

/// The computers a hub can be set up on: this one and the connected Settings > Remote machines.
fn targets(page: &AccountsTab, cx: &App) -> Vec<(Option<String>, String)> {
    let store = page.store.read(cx);
    super::super::machine_picker::machine_choices(
        &store.value("remoteMachines"),
        store.host_payload("remoteMachineConnectStates"),
    )
    .into_iter()
    .filter(|choice| choice.unavailable.is_none())
    .map(|choice| (choice.machine_id, choice.name))
    .collect()
}

impl AccountsTab {
    /// Opens Set up a hub, aimed at the computer the page shows unless a setup already picked one.
    pub(crate) fn open_hub_setup(&mut self, cx: &mut Context<Self>) {
        if self.hub_setup.status != SetupStatus::Running {
            let shown = self.client.read(cx).machine().map(str::to_string);
            let name = targets(self, cx)
                .into_iter()
                .find(|(id, _)| *id == shown)
                .map(|(_, name)| name);
            if let Some(name) = name {
                if self.hub_setup.status != SetupStatus::Done {
                    self.hub_setup.target = shown;
                    self.hub_setup.target_name = name;
                }
            }
        }
        self.select_pane(Pane::SetUpHub, cx);
    }

    fn run_hub_setup(&mut self, cx: &mut Context<Self>) {
        if self.hub_setup.status == SetupStatus::Running {
            return;
        }
        let target = self.hub_setup.target.clone();
        if self.hub_setup.target_name.is_empty() {
            self.hub_setup.target_name = crate::host_name::local_computer_name();
        }
        self.hub_setup.status = SetupStatus::Running;
        self.hub_setup.lines = vec!["Starting…".to_string()];
        self.hub_setup.result = None;
        self.hub_setup.address = None;
        self.hub_setup.connected_here = false;
        cx.notify();

        let this = cx.weak_entity();
        let store = self.store.clone();
        store_machine_gxserver_rpc(
            &store,
            target.as_deref(),
            ENDPOINT,
            json!({}),
            SETUP_TIMEOUT,
            move |result, cx| {
                let _ = this.update(cx, |page, cx| page.hub_setup_answered(result, cx));
            },
            cx,
        );

        let poll_target = target.clone();
        self.hub_setup.poll = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(PROGRESS_POLL).await;
                let running = this
                    .update(cx, |page, cx| {
                        if page.hub_setup.status != SetupStatus::Running {
                            return false;
                        }
                        let weak = cx.weak_entity();
                        store_machine_gxserver_rpc(
                            &page.store.clone(),
                            poll_target.as_deref(),
                            ENDPOINT,
                            json!({ "action": "progress" }),
                            Duration::from_secs(10),
                            move |result, cx| {
                                let _ = weak.update(cx, |page, cx| {
                                    let Ok(answer) = result else { return };
                                    let lines: Vec<String> = answer["lines"]
                                        .as_array()
                                        .into_iter()
                                        .flatten()
                                        .filter_map(|line| line.as_str().map(str::to_string))
                                        .collect();
                                    if page.hub_setup.status == SetupStatus::Running
                                        && !lines.is_empty()
                                    {
                                        page.hub_setup.lines = lines;
                                        cx.notify();
                                    }
                                });
                            },
                            cx,
                        );
                        true
                    })
                    .unwrap_or(false);
                if !running {
                    break;
                }
            }
        }));
    }

    fn hub_setup_answered(&mut self, result: Result<Value, String>, cx: &mut Context<Self>) {
        self.hub_setup.poll = None;
        let answer = match result {
            Ok(answer) => answer,
            Err(error) => {
                self.hub_setup.status = SetupStatus::Failed(error);
                cx.notify();
                return;
            }
        };
        if let Some(lines) = answer["log"].as_array() {
            self.hub_setup.lines = lines
                .iter()
                .filter_map(|line| line.as_str().map(str::to_string))
                .collect();
        }
        let address = answer["address"].as_str().unwrap_or_default().to_string();
        self.hub_setup.address = Some(address.clone()).filter(|a| !a.is_empty());
        let mut shown = answer.clone();
        if let Some(object) = shown.as_object_mut() {
            object.remove("clientKey");
            object.remove("managementKey");
        }
        self.hub_setup.result = Some(shown);
        let remote = self.hub_setup.target.is_some();
        let reachable = answer["reachableFromOtherComputers"] == true;
        if !remote {
            self.hub_setup.connected_here = answer["connectedHere"] == true;
            self.hub_setup.status = SetupStatus::Done;
            self.after_hub_setup(cx);
            return;
        }
        if !reachable {
            self.hub_setup.status = SetupStatus::Done;
            self.after_hub_setup(cx);
            return;
        }
        // Another computer: connect this one too, as `ghostex accounts hub setup --computer` does.
        self.hub_setup.lines.push(format!(
            "Adding it to the hub list on {}…",
            crate::host_name::local_computer_name()
        ));
        cx.notify();
        let this = cx.weak_entity();
        connect_this_computer(
            &self.store.clone(),
            answer,
            move |outcome, cx| {
                let _ = this.update(cx, |page, cx| {
                    match outcome {
                        Ok(()) => {
                            page.hub_setup.connected_here = true;
                            page.hub_setup.lines.push(format!(
                                "Added it to the hub list on {}.",
                                crate::host_name::local_computer_name()
                            ));
                        }
                        Err(error) => page.hub_setup.lines.push(format!(
                            "The hub is set up, but it wasn't added on this computer: {error}"
                        )),
                    }
                    page.hub_setup.status = SetupStatus::Done;
                    page.after_hub_setup(cx);
                });
            },
            cx,
        );
    }

    /// Re-reads the accounts the page shows, so the new hub shows in its list.
    fn after_hub_setup(&mut self, cx: &mut Context<Self>) {
        self.account_request(json!({ "operation": "list", "refresh": true }), None, cx);
        cx.notify();
    }

    /// Signs a Claude or Codex account into the hub just set up, from this computer's browser:
    /// the page shows this computer's accounts first when it shows another machine.
    fn sign_in_to_new_hub(&mut self, provider: &'static str, cx: &mut Context<Self>) {
        let Some(address) = self.hub_setup.address.clone() else {
            return;
        };
        self.pending_hub_sign_in = Some(PendingHubSignIn { address, provider });
        if self.client.read(cx).machine().is_some() {
            let store = self.store.clone();
            store.update(cx, |store, cx| store.set_picked_machine(None, cx));
            cx.notify();
            return;
        }
        self.drive_pending_hub_sign_in(cx);
    }

    /// Starts the Sign in a button asked for once this computer's accounts list the hub.
    pub(crate) fn drive_pending_hub_sign_in(&mut self, cx: &mut Context<Self>) {
        let Some(pending) = self.pending_hub_sign_in.as_ref() else {
            return;
        };
        if self.client.read(cx).machine().is_some() {
            return;
        }
        let Some(data) = self.client.read(cx).data.as_ref() else {
            return;
        };
        let Some(hubs) = data.hubs() else {
            return;
        };
        let Some(hub_id) = hubs
            .iter()
            .find(|hub| hub.url().trim_end_matches('/') == pending.address.trim_end_matches('/'))
            .map(|hub| hub.id())
        else {
            return;
        };
        let provider = pending.provider;
        self.pending_hub_sign_in = None;
        self.select_pane(Pane::Hub(hub_id.clone()), cx);
        self.start_hub_oauth(hub_id, provider, cx);
    }

    /// The Hubs tab's Set up a hub row: always there, since the setup turns CLIProxyAPI on
    /// itself; while a setup runs or after it ends, it says so.
    pub(crate) fn render_hub_setup_entry(
        &mut self,
        p: &SettingsPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let detail = match &self.hub_setup.status {
            SetupStatus::Running => format!("Setting up the hub on {}…", self.hub_setup.target_name),
            SetupStatus::Done => format!("The hub on {} is set up.", self.hub_setup.target_name),
            SetupStatus::Failed(_) => format!("The setup on {} didn't finish.", self.hub_setup.target_name),
            SetupStatus::Idle => "Ghostex installs CLIProxyAPI on this or a connected computer, or takes over the one running there, and connects your computers to it.".to_string(),
        };
        let label = match self.hub_setup.status {
            SetupStatus::Idle => "Set up a hub",
            _ => "Show the setup",
        };
        h_flex()
            .id("accounts-hub-setup-entry")
            .w_full()
            .gap(px(12.0))
            .px(px(14.0))
            .py(px(12.0))
            .items_center()
            .rounded(px(MODAL_RADIUS_SECTION))
            .border_1()
            .border_color(hsla(p.hairline))
            .bg(hsla(p.raised))
            .child(settings_icon(
                "modals/settings/server.svg",
                16.0,
                p.foreground,
            ))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.0))
                    .child(
                        div()
                            .text_size(px(13.0))
                            .line_height(px(18.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(hsla(p.foreground))
                            .child(ghostex_i18n::tr("Set up a CLIProxyAPI hub for me")),
                    )
                    .child(
                        div()
                            .text_size(px(12.0))
                            .line_height(px(16.0))
                            .text_color(hsla(p.muted))
                            .child(ghostex_i18n::tr(&detail).to_string()),
                    ),
            )
            .child(settings_sized_button(
                p,
                "accounts-hub-setup-open",
                label,
                None,
                None,
                SizedButtonVariant::Primary,
                SizedButtonSize::Sm,
                false,
                None,
                |page: &mut Self, _window, cx| page.open_hub_setup(cx),
                cx,
            ))
            .into_any_element()
    }

    /// The preview binary's Set up a hub states (preview.rs): before, while and after a setup.
    pub(crate) fn preview_hub_setup(&mut self, state: &str, cx: &mut Context<Self>) {
        let name = crate::host_name::local_computer_name();
        self.hub_setup = HubSetup {
            target: None,
            target_name: name.clone(),
            ..HubSetup::default()
        };
        let lines = |count: usize| -> Vec<String> {
            [
                "Turning on the CLIProxyAPI extension…",
                "Found a hub already running as cliproxyapi.service; taking it over.",
                "Saved a copy of its config and gave it new keys. Restarting it…",
                "Waiting for the hub to answer at http://100.64.0.7:8317…",
                "The hub answers.",
                "Added it to the hub list on this computer.",
            ]
            .iter()
            .take(count)
            .map(|line| line.to_string())
            .collect()
        };
        match state {
            "accounts-hub-setup-running" => {
                self.hub_setup.status = SetupStatus::Running;
                self.hub_setup.lines = lines(4);
            }
            "accounts-hub-setup-done" => {
                self.hub_setup.status = SetupStatus::Done;
                self.hub_setup.lines = lines(6);
                self.hub_setup.address = Some("http://100.64.0.7:8317".into());
                self.hub_setup.connected_here = true;
                self.hub_setup.result = Some(json!({
                    "computer": name,
                    "address": "http://100.64.0.7:8317",
                    "version": "8.1.1",
                    "adopted": true,
                    "accounts": 2,
                    "backup": "~/.config/cliproxyapi/config.yaml.ghostex-backup-20261213-201500",
                    "notes": [],
                }));
            }
            _ => {}
        }
        cx.notify();
    }

    pub(crate) fn render_hub_setup_pane(
        &mut self,
        p: &SettingsPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let status = self.hub_setup.status.clone();
        let running = status == SetupStatus::Running;
        let choices = targets(self, cx);
        if self.hub_setup.target_name.is_empty() {
            if let Some((_, name)) = choices.first() {
                self.hub_setup.target_name = name.clone();
            }
        }
        let target = self.hub_setup.target.clone();

        let mut body = v_flex()
            .id("accounts-hub-setup-pane")
            .w_full()
            .p(px(DETAIL_INSET))
            .gap(px(12.0))
            .child(
                h_flex()
                    .w_full()
                    .gap(px(10.0))
                    .items_center()
                    .child(settings_icon("modals/settings/server.svg", 20.0, p.foreground))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(16.0))
                            .line_height(px(22.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(hsla(p.foreground))
                            .child(ghostex_i18n::tr("Set up a CLIProxyAPI hub")),
                    ),
            )
            .child(text(
                p,
                "Ghostex installs CLIProxyAPI on the computer you pick and keeps it running in the background, or takes over the hub already running there (it keeps a copy of the old config and gives the hub new keys; old client keys keep working). Then it adds the hub on that computer and on this one. Linux and macOS only.",
                true,
            ))
            .child(text(
                p,
                "Pick the computer that stays on. The hub listens on its Tailscale address, so your other computers reach it.",
                true,
            ));

        // The computers, as rows: names can be long, and Settings > Remote can list many.
        let mut rows: Vec<AnyElement> = Vec::new();
        for (index, (machine_id, name)) in choices.into_iter().enumerate() {
            let selected = machine_id == target;
            let detail = if machine_id.is_none() {
                "This computer"
            } else {
                "Connected in Settings > Remote"
            };
            let pick_name = name.clone();
            rows.push(list_item(
                p,
                SharedString::from(format!("accounts-hub-setup-target-{index}")),
                selected,
                settings_icon("modals/settings/server.svg", 15.0, p.muted).into_any_element(),
                name.into(),
                Some(text(p, detail, true)),
                move |page, cx| {
                    if page.hub_setup.status == SetupStatus::Running {
                        return;
                    }
                    if page.hub_setup.target != machine_id {
                        page.hub_setup = HubSetup {
                            target: machine_id.clone(),
                            target_name: pick_name.clone(),
                            ..HubSetup::default()
                        };
                    }
                    cx.notify();
                },
                cx,
            ));
        }
        body = body.child(
            v_flex()
                .id("accounts-hub-setup-targets")
                .w_full()
                .p(px(4.0))
                .rounded(px(MODAL_RADIUS_SECTION))
                .border_1()
                .border_color(hsla(p.hairline))
                .children(rows),
        );

        let label = match status {
            SetupStatus::Running => format!("Setting up on {}…", self.hub_setup.target_name),
            SetupStatus::Done | SetupStatus::Failed(_) => "Run setup again".to_string(),
            SetupStatus::Idle => format!("Set up the hub on {}", self.hub_setup.target_name),
        };
        body = body.child(h_flex().child(settings_sized_button(
            p,
            "accounts-hub-setup-run",
            label,
            Some("modals/settings/server.svg"),
            None,
            if status == SetupStatus::Done {
                SizedButtonVariant::Outline
            } else {
                SizedButtonVariant::Primary
            },
            SizedButtonSize::Default,
            running,
            None,
            |page: &mut Self, _window, cx| page.run_hub_setup(cx),
            cx,
        )));

        if !self.hub_setup.lines.is_empty() {
            body = body.child(
                v_flex()
                    .id("accounts-hub-setup-progress")
                    .w_full()
                    .gap(px(2.0))
                    .px(px(12.0))
                    .py(px(10.0))
                    .rounded(px(MODAL_RADIUS_SECTION))
                    .bg(hsla(p.foreground_alpha(0.04)))
                    .children(self.hub_setup.lines.iter().map(|line| {
                        div()
                            .font_family(MODAL_MONO_FONT)
                            .text_size(px(12.0))
                            .line_height(px(18.0))
                            .text_color(hsla(p.muted))
                            .child(line.clone())
                            .into_any_element()
                    })),
            );
        }

        match &status {
            SetupStatus::Failed(error) => {
                body = body.child(
                    div()
                        .id("accounts-hub-setup-error")
                        .text_size(px(12.5))
                        .line_height(px(18.5))
                        .text_color(hsla(p.destructive))
                        .child(error.clone()),
                );
            }
            SetupStatus::Done => {
                body = body.child(self.render_hub_setup_result(p, cx));
            }
            _ => {}
        }
        body.into_any_element()
    }

    fn render_hub_setup_result(
        &mut self,
        p: &SettingsPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let result = self.hub_setup.result.clone().unwrap_or(Value::Null);
        let field = |key: &str| result[key].as_str().unwrap_or_default().to_string();
        let computer = field("computer");
        let version = field("version");
        let accounts = result["accounts"].as_u64().unwrap_or(0);
        let headline = format!(
            "{} the hub on {computer}{}",
            if result["adopted"] == true {
                "Took over"
            } else {
                "Installed"
            },
            if version.is_empty() {
                String::new()
            } else {
                format!(" (CLIProxyAPI {version})")
            },
        );
        let mut facts = vec![
            format!("Address: {}", field("address")),
            if accounts == 1 {
                "It holds 1 account.".to_string()
            } else {
                format!("It holds {accounts} accounts.")
            },
        ];
        if let Some(backup) = result["backup"].as_str() {
            facts.push(format!("Its old config is saved as {backup}."));
        }
        for note in result["notes"].as_array().into_iter().flatten() {
            if let Some(note) = note.as_str() {
                facts.push(note.to_string());
            }
        }
        let mut card = v_flex()
            .id("accounts-hub-setup-result")
            .w_full()
            .gap(px(6.0))
            .px(px(12.0))
            .py(px(10.0))
            .rounded(px(MODAL_RADIUS_SECTION))
            .border_1()
            .border_color(hsla(p.hairline))
            .child(
                div()
                    .text_size(px(13.5))
                    .line_height(px(19.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(hsla(p.foreground))
                    .child(headline),
            )
            .children(facts.iter().map(|fact| text(p, fact, true)));

        if self.hub_setup.connected_here {
            card = card
                .child(text(
                    p,
                    "Sign your Claude and Codex accounts into it from this computer's browser:",
                    false,
                ))
                .child(
                    h_flex()
                        .gap(px(8.0))
                        .flex_wrap()
                        .child(settings_sized_button(
                            p,
                            "accounts-hub-setup-sign-in-claude",
                            "Sign in a Claude account",
                            None,
                            None,
                            SizedButtonVariant::Primary,
                            SizedButtonSize::Sm,
                            false,
                            None,
                            |page: &mut Self, _window, cx| page.sign_in_to_new_hub("claude", cx),
                            cx,
                        ))
                        .child(settings_sized_button(
                            p,
                            "accounts-hub-setup-sign-in-codex",
                            "Sign in a Codex account",
                            None,
                            None,
                            SizedButtonVariant::Outline,
                            SizedButtonSize::Sm,
                            false,
                            None,
                            |page: &mut Self, _window, cx| page.sign_in_to_new_hub("codex", cx),
                            cx,
                        )),
                );
        }
        card.into_any_element()
    }
}

/// Turns CLIProxyAPI on here and adds the hub in `answer` to this computer's hub list (or gives
/// the one already listed at its address the new keys), like `connect_here` in
/// server/src/ghostex_cli/accounts_hub_setup.rs.
fn connect_this_computer(
    store: &gpui::Entity<super::super::super::store::SettingsStore>,
    answer: Value,
    done: impl FnOnce(Result<(), String>, &mut App) + 'static,
    cx: &mut App,
) {
    let store = store.clone();
    let next = store.clone();
    store_machine_gxserver_rpc(
        &store,
        None,
        "/api/machineExtensions",
        json!({ "action": "set", "id": "cliProxyApi", "on": true }),
        Duration::from_secs(45),
        move |result, cx| {
            if let Err(error) = result {
                done(Err(error), cx);
                return;
            }
            let list_store = next.clone();
            store_machine_gxserver_rpc(
                &next,
                None,
                "/api/agentAccounts",
                json!({ "operation": "list" }),
                Duration::from_secs(60),
                move |listed, cx| {
                    let listed = match listed {
                        Ok(listed) => listed,
                        Err(error) => {
                            done(Err(error), cx);
                            return;
                        }
                    };
                    let address = answer["address"].as_str().unwrap_or_default();
                    let saved = listed["cliproxyHubs"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .find(|hub| hub["url"].as_str() == Some(address))
                        .and_then(|hub| hub["id"].as_str())
                        .map(str::to_string);
                    let mut params = Map::new();
                    match saved {
                        Some(id) => {
                            params.insert("operation".into(), json!("hubUpdate"));
                            params.insert("hubId".into(), json!(id));
                        }
                        None => {
                            params.insert("operation".into(), json!("hubAdd"));
                            params.insert("url".into(), json!(address));
                            params.insert("label".into(), answer["label"].clone());
                        }
                    }
                    params.insert("clientKey".into(), answer["clientKey"].clone());
                    params.insert("managementKey".into(), answer["managementKey"].clone());
                    store_machine_gxserver_rpc(
                        &list_store,
                        None,
                        "/api/agentAccounts",
                        Value::Object(params),
                        Duration::from_secs(60),
                        move |added, cx| done(added.map(|_| ()), cx),
                        cx,
                    );
                },
                cx,
            );
        },
        cx,
    );
}
