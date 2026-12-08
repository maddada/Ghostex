//! Panel 2, Agents: the detected and missing agent rows, the integration switch, the scan console /
//! integration preview on the right and the phase tracker (panels/agents.tsx (deleted 2026-10-01),
//! styles/agents.css).
use super::agent_cli::InstallEvent;
use super::interact;
use super::model::{
    PRIMARY_AGENTS, agents_without_helper, all_installed_have_hooks, catalog_agent_name,
    default_agent_id, installed_agents,
};
use super::primitives::*;
use super::scan_log::{ExtraTone, ScanExtra, ScanLog};
use super::stage::*;
use super::{GpuiOnboardingWindow, OnboardingCommand};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, Div, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, linear_color_stop,
    linear_gradient,
};
use gpui_component::tooltip::Tooltip;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

/// "Cursor Agent", "Cursor Agent and Grok Build", "A, B and C".
fn join_names(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// How long "Connected" stays lit before the panel advances on its own.
const CONNECTED_HOLD: Duration = Duration::from_millis(900);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum RightTab {
    Scan,
    Integration,
}

pub(crate) struct AgentsPanelState {
    pub(crate) right_tab: RightTab,
    pub(crate) right_tab_since: Instant,
    pub(crate) guide_open: bool,
    pub(crate) guide_opened_at: Instant,
    connecting: bool,
    pub(crate) extras: Vec<ScanExtra>,
    hooks_before: HashMap<String, bool>,
    installed_before: Option<HashSet<String>>,
    connect_errors: Vec<String>,
    was_loading: bool,
    connected_since: Option<Instant>,
    pub(crate) scan_log: ScanLog,
    pub(crate) scan_log_mounted: Instant,
}

impl AgentsPanelState {
    pub(crate) fn new(now: Instant) -> Self {
        Self {
            right_tab: RightTab::Scan,
            right_tab_since: now,
            guide_open: false,
            guide_opened_at: now,
            connecting: false,
            extras: Vec::new(),
            hooks_before: HashMap::new(),
            installed_before: None,
            connect_errors: Vec::new(),
            was_loading: false,
            connected_since: None,
            scan_log: ScanLog::new(),
            scan_log_mounted: now,
        }
    }
}

type Phase = &'static str;

impl GpuiOnboardingWindow {
    fn agents_mounted(&self) -> bool {
        self.panel == AGENTS_PANEL
    }

    fn add_extra(&mut self, id: String, text: String, tone: ExtraTone) {
        let now = Instant::now();
        self.agents_panel.extras.retain(|extra| extra.id != id);
        self.agents_panel.extras.push(ScanExtra {
            id,
            text,
            tone,
            at: chrono::Local::now(),
            appeared: now,
        });
    }

    fn remove_extra(&mut self, id: &str) {
        self.agents_panel.extras.retain(|extra| extra.id != id);
    }

    fn set_right_tab(&mut self, tab: RightTab) {
        if self.agents_panel.right_tab == tab {
            return;
        }
        self.agents_panel.right_tab = tab;
        self.agents_panel.right_tab_since = Instant::now();
    }

    pub(super) fn mount_agents_panel(&mut self, now: Instant, _cx: &mut Context<Self>) {
        self.agents_panel = AgentsPanelState::new(now);
        self.agents_panel.hooks_before = self
            .agents
            .iter()
            .map(|agent| (agent.agent_id.clone(), agent.hooks_installed))
            .collect();
        self.agents_panel.was_loading = self.agents_loading;
        self.installed_before_effect(self.agents_loading, _cx);
        self.scan_log_mount(now);
    }

    /// `props.onRescanAgents`.
    pub(super) fn rescan_agents(&mut self, cx: &mut Context<Self>) {
        let was_loading = self.agents_loading;
        self.agents_loading = true;
        self.send(OnboardingCommand::RescanAgents, cx);
        if self.agents_mounted() && !was_loading {
            let now = Instant::now();
            self.scan_log_on_loading(false, now);
            self.installed_before_effect(true, cx);
            self.agents_panel.was_loading = true;
        }
        cx.notify();
    }

    /// The panel's effects on a new detection payload, in the order React ran them.
    pub(super) fn after_agents_changed(&mut self, previous_loading: bool, cx: &mut Context<Self>) {
        if !self.agents_mounted() {
            return;
        }
        let now = Instant::now();
        // The payload lands while the host still reports loading ...
        let hooks_now: HashMap<String, bool> = self
            .agents
            .iter()
            .map(|agent| (agent.agent_id.clone(), agent.hooks_installed))
            .collect();
        let newly_connected: Vec<(String, String)> = installed_agents(&self.agents)
            .into_iter()
            .filter(|agent| {
                agent.hooks_installed
                    && self.agents_panel.hooks_before.get(&agent.agent_id) == Some(&false)
            })
            .map(|agent| (agent.agent_id.clone(), agent.name.clone()))
            .collect();
        for (agent_id, name) in newly_connected {
            self.add_extra(
                format!("connected-{agent_id}"),
                format!("Connected {name}"),
                ExtraTone::Ok,
            );
        }
        self.agents_panel.hooks_before = hooks_now;
        self.scan_log_on_agents(previous_loading, now);
        self.installed_before_effect(previous_loading, cx);
        self.connect_error_effect(previous_loading);
        // ... and then the loading marker clears.
        if previous_loading != self.agents_loading {
            self.scan_log_on_loading(previous_loading, now);
            self.installed_before_effect(self.agents_loading, cx);
            self.connect_error_effect(self.agents_loading);
        }
    }

    /// An agent installed from this panel becomes the default when the configured default is one the
    /// host knows is missing (or none is set). Only rescans after a real payload count, so the first
    /// payload of a reopen never rewrites an existing user's choice.
    fn installed_before_effect(&mut self, loading: bool, cx: &mut Context<Self>) {
        let now: Vec<String> = installed_agents(&self.agents)
            .into_iter()
            .map(|agent| agent.agent_id.clone())
            .collect();
        let before = self.agents_panel.installed_before.clone();
        if !self.agents.is_empty() && !loading {
            self.agents_panel.installed_before = Some(now.iter().cloned().collect());
        }
        let Some(before) = before else {
            return;
        };
        if loading {
            return;
        }
        if !now.iter().any(|agent_id| !before.contains(agent_id)) {
            return;
        }
        let configured = self.settings.default_prompt_agent_id.clone();
        if now.contains(&configured) {
            return;
        }
        let configured_known_missing =
            configured.is_empty() || self.agents.iter().any(|agent| agent.agent_id == configured);
        if !configured_known_missing {
            return;
        }
        let mut patch = serde_json::Map::new();
        patch.insert("defaultPromptAgentId".into(), Value::String(now[0].clone()));
        self.update_settings(patch, cx);
    }

    /// The helper install answers through one more status round trip, so its failure shows only as
    /// "loading ended and not every installed agent reports hooks": release the button and say which
    /// agent did not connect, otherwise the panel would stay on "Connecting…" forever.
    fn connect_error_effect(&mut self, loading: bool) {
        let loading_ended = self.agents_panel.was_loading && !loading;
        self.agents_panel.was_loading = loading;
        if !loading_ended || !self.agents_panel.connecting || all_installed_have_hooks(&self.agents)
        {
            return;
        }
        self.agents_panel.connecting = false;
        let mut errors = Vec::new();
        if let Some(host_error) = self
            .hook_status
            .as_ref()
            .and_then(|status| status.get("errorMessage"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|error| !error.is_empty())
        {
            errors.push(host_error.to_string());
        }
        for agent in installed_agents(&self.agents) {
            if agent.hooks_installed {
                continue;
            }
            let reason = if agent.update_required {
                "needs an update".to_string()
            } else {
                agent
                    .detail
                    .clone()
                    .filter(|detail| !detail.is_empty())
                    .unwrap_or_else(|| "could not be connected".to_string())
            };
            errors.push(format!("{}: {reason}", agent.name));
        }
        self.agents_panel.connect_errors = errors.clone();
        for (index, text) in errors.into_iter().enumerate() {
            self.add_extra(format!("connect-error-{index}"), text, ExtraTone::Wait);
        }
    }

    /// Every CLI install (panel rows and the Install guide) narrates itself here, then asks for a rescan.
    pub(super) fn on_install_event(&mut self, event: InstallEvent, cx: &mut Context<Self>) {
        if !self.agents_mounted() {
            return;
        }
        match event {
            InstallEvent::Started {
                agent_id,
                name,
                method_label,
            } => {
                self.set_right_tab(RightTab::Scan);
                let suffix = format!("-{agent_id}");
                self.agents_panel.extras.retain(|extra| {
                    !extra.id.starts_with("install-") || !extra.id.ends_with(&suffix)
                });
                self.add_extra(
                    format!("install-{agent_id}"),
                    format!("Installing {name} with {method_label}…"),
                    ExtraTone::Acc,
                );
            }
            InstallEvent::Output { agent_id, line } => {
                self.add_extra(format!("install-log-{agent_id}"), line, ExtraTone::Acc);
            }
            InstallEvent::Succeeded { agent_id, name } => {
                self.remove_extra(&format!("install-log-{agent_id}"));
                self.add_extra(
                    format!("install-done-{agent_id}"),
                    format!("Installed {name}"),
                    ExtraTone::Ok,
                );
                self.rescan_agents(cx);
            }
            InstallEvent::Failed {
                agent_id,
                name,
                error,
            } => {
                self.remove_extra(&format!("install-log-{agent_id}"));
                self.add_extra(
                    format!("install-error-{agent_id}"),
                    format!("{name}: {error}"),
                    ExtraTone::Wait,
                );
            }
        }
    }

    fn agents_connected(&self) -> bool {
        all_installed_have_hooks(&self.agents)
    }

    pub(super) fn tick_agents(&mut self, now: Instant, cx: &mut Context<Self>) {
        self.scan_log_tick(now);
        let holding = self.agents_panel.connecting && self.agents_connected();
        match (holding, self.agents_panel.connected_since) {
            (true, None) => self.agents_panel.connected_since = Some(now),
            (true, Some(since)) if now.saturating_duration_since(since) >= CONNECTED_HOLD => {
                self.agents_panel.connected_since = None;
                self.go(IMPORT_PANEL, cx);
            }
            (false, Some(_)) => self.agents_panel.connected_since = None,
            _ => {}
        }
    }

    fn pick_default(&mut self, agent_id: String, cx: &mut Context<Self>) {
        let current = default_agent_id(&self.settings, &self.agents);
        if current.as_deref() != Some(agent_id.as_str()) {
            let name = self
                .agents
                .iter()
                .find(|agent| agent.agent_id == agent_id)
                .map(|agent| agent.name.clone())
                .unwrap_or_else(|| agent_id.clone());
            self.add_extra(
                "default".into(),
                format!("{name} set as your default; Ghostex AI runs on it"),
                ExtraTone::Acc,
            );
        }
        let mut patch = serde_json::Map::new();
        patch.insert("defaultPromptAgentId".into(), Value::String(agent_id));
        self.update_settings(patch, cx);
    }

    /// A connect attempt ended with an installed agent still missing Ghostex's helper: Next goes on
    /// without it (Try again stays beside it).
    fn connect_failed(&self) -> bool {
        !self.agents_panel.connect_errors.is_empty()
            && !self.agents_panel.connecting
            && !self.agents_connected()
    }

    fn connect_and_continue(&mut self, cx: &mut Context<Self>) {
        // A failed connect never traps setup on this step (CDXC:Onboarding 2026-12-06 in
        // `render_agents`).
        if self.connect_failed() {
            self.go(IMPORT_PANEL, cx);
            return;
        }
        self.retry_connect(cx);
    }

    /// Installs Ghostex's helper for every installed agent that lacks it, then moves on once all
    /// report it (`tick_agents`).
    fn retry_connect(&mut self, cx: &mut Context<Self>) {
        let installed: Vec<String> = installed_agents(&self.agents)
            .into_iter()
            .map(|agent| agent.agent_id.clone())
            .collect();
        if self.agents_connected() || installed.is_empty() {
            self.go(IMPORT_PANEL, cx);
            return;
        }
        self.set_right_tab(RightTab::Scan);
        self.agents_panel.connecting = true;
        self.agents_panel.connect_errors.clear();
        self.agents_panel
            .extras
            .retain(|extra| !extra.id.starts_with("connect-error-"));
        self.flow.hooks_requested = true;
        let was_loading = self.agents_loading;
        // The modal host marks detection as loading while the helper installs.
        self.agents_loading = true;
        if !was_loading {
            let now = Instant::now();
            self.scan_log_on_loading(false, now);
            self.agents_panel.was_loading = true;
        }
        self.send(OnboardingCommand::InstallAgentHooks(installed), cx);
        cx.notify();
    }

    pub(super) fn render_agents(
        &mut self,
        s: S,
        now: Instant,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let installed = installed_agents(&self.agents)
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();
        let missing_primary: Vec<(String, String)> = PRIMARY_AGENTS
            .iter()
            .filter(|(agent_id, _)| {
                !self
                    .agents
                    .iter()
                    .any(|agent| agent.agent_id == *agent_id && agent.installed)
            })
            .map(|(agent_id, _)| {
                (
                    agent_id.to_string(),
                    catalog_agent_name(&self.agents, &self.catalog, agent_id),
                )
            })
            .collect();
        for (agent_id, name) in &missing_primary {
            self.ensure_cli_row(&format!("row:{agent_id}"), agent_id, name, false, cx);
        }
        let default_agent = default_agent_id(&self.settings, &self.agents);
        let connected = self.agents_connected();
        let scanning = self.agents_loading;
        let connecting = self.agents_panel.connecting;
        let other_missing: Vec<_> = self
            .agents
            .iter()
            .filter(|agent| {
                !agent.installed && !PRIMARY_AGENTS.iter().any(|(id, _)| *id == agent.agent_id)
            })
            .cloned()
            .collect();
        let list_rows = installed.len() + missing_primary.len();
        let compact = list_rows > 3;
        let row_height = if compact {
            ((228.0 - 8.0 * (list_rows as f32 - 1.0)) / list_rows as f32)
                .floor()
                .max(50.0)
        } else {
            68.0
        };

        let mut out = Vec::new();
        out.push(eyebrow(s, 48.0, 120.0, None, "Step 1 · Agents").into_any_element());
        out.push(
            heading(
                s,
                48.0,
                150.0,
                720.0,
                46.0,
                "Use the agents you already have.",
                None,
                false,
            )
            .into_any_element(),
        );
        out.push(
            sub(s, 48.0, 212.0, 720.0, 16.0, false)
                .child(ghostex_i18n::tr("Ghostex finds the agents already installed, installs the ones you are missing, and asks which one should be your default."))
                .into_any_element(),
        );
        let mut list = abs(s, 48.0, 264.0, Some(706.0), Some(228.0))
            .id("agent-list")
            .flex()
            .flex_col()
            .gap(s.px(8.0))
            .overflow_y_scroll();
        for agent in &installed {
            let selected = default_agent.as_deref() == Some(agent.agent_id.as_str());
            // CDXC:Onboarding 2026-11-13 DECISION:
            // User, on the first-run showcase page (Q3046), picked "Built in for most, a helper only
            // where needed": each row says how Ghostex follows that agent. One it follows from its own
            // transcript reads Built in; one that needs Ghostex's helper names the file it goes into,
            // and reads Connected once the helper is there.
            let (pill_tone, pill_text) = if scanning {
                (DetTone::Wait, "Scanning…")
            } else if agent.built_in {
                (DetTone::Detected, "Built in")
            } else if agent.hooks_installed {
                (DetTone::On, "Connected")
            } else {
                (DetTone::Wait, "Helper")
            };
            let agent_id = agent.agent_id.clone();
            let detail = agent.detail.clone();
            let subtitle = if agent.built_in && agent.native_mode {
                "Runs in Native mode, no helper needed".to_string()
            } else if agent.built_in {
                "Followed from its own transcript".to_string()
            } else if agent.hooks_installed {
                "Followed through its Ghostex helper".to_string()
            } else {
                match &agent.helper_file {
                    Some(file) => format!("Needs a small helper in {file}"),
                    None => "Needs a small helper in its settings".to_string(),
                }
            };
            let key = format!("agent-row-{}", agent.agent_id);
            let row = agent_row(s, &key, selected, scanning, compact, row_height)
                .id(SharedString::from(key.clone()))
                .cursor_pointer()
                .when_some(detail, |this, detail| {
                    this.tooltip(move |window, cx| Tooltip::new(detail.clone()).build(window, cx))
                })
                .child(radio(s, &key, selected))
                .child(agent_box(s, compact).child(agent_logo(
                    s,
                    &self.catalog,
                    &agent.agent_id,
                    28.0,
                )))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(nm(s, 17.0, 500.0).child(agent.name.clone()))
                        .child(ss(s, 12.5).child(subtitle)),
                )
                .child(detpill(s, pill_text, pill_tone, DETPILL_DEFAULT));
            list = list.child(self.control(
                s,
                row,
                key,
                interact::Ring::new(super::primitives::ONBOARDING_RADIUS_PANEL, 1.0),
                interact::Keys::Space,
                cx,
                move |this, _, cx| this.pick_default(agent_id.clone(), cx),
            ));
        }
        for (agent_id, name) in &missing_primary {
            list = list.child(
                self.missing_agent_row(s, now, agent_id, name, scanning, compact, row_height, cx),
            );
        }
        out.push(list.into_any_element());

        let other_names: Vec<String> = other_missing
            .iter()
            .take(3)
            .map(|agent| agent.name.clone())
            .collect();
        // `.arow3.other`: `transition: border-color 0.25s`, `:hover` border.
        let other_border = interact::hover_color(
            "agents-other",
            "border",
            rgba(165, 165, 165, 0.12),
            rgba(195, 195, 195, 0.24),
            250,
        );
        let other_row = glass(s)
            .absolute()
            .left(s.px(48.0))
            .top(s.px(492.0))
            .w(s.px(706.0))
            .h(s.px(68.0))
            .flex()
            .items_center()
            .pl(s.px(22.0))
            .pr(s.px(20.0))
            .id("agents-other")
            .border_color(other_border)
            .cursor_pointer()
            .child(
                div()
                    .size(s.px(18.0))
                    .flex_none()
                    .mr(s.px(18.0))
                    .rounded_full()
                    .border(s.px(1.5))
                    .border_dashed()
                    .border_color(white(0.18))
                    .opacity(0.6),
            )
            .child(
                div()
                    .h(s.px(48.0))
                    .flex_none()
                    .flex()
                    .items_center()
                    .px(s.px(10.0))
                    .mr(s.px(16.0))
                    .rounded(s.px(ONBOARDING_RADIUS_PANEL))
                    .border_1()
                    .border_color(white(0.08))
                    .bg(white(0.03))
                    .child(other_agents_strip(
                        s,
                        &self.catalog,
                        19.0,
                        other_missing.len(),
                    )),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(s.px(8.0))
                            .child(nm(s, 17.0, 500.0).child(ghostex_i18n::tr("Other agents")))
                            .when(!other_missing.is_empty(), |row| {
                                row.child(crate::app::element::count_badge_sized(
                                    other_missing.len().to_string(),
                                    white(1.0),
                                    20.0 * s.0,
                                    12.0 * s.0,
                                ))
                            }),
                    )
                    .child(ss(s, 12.5).child(if other_names.is_empty() {
                        "Pi Agent, OpenCode, Copilot, and more.".to_string()
                    } else {
                        format!("{}, and more.", other_names.join(", "))
                    })),
            )
            // `tabIndex={-1}`: the row is the control; the button only looks like one.
            .child(interact::watch_hover(
                guide_button(s, "agents-other-guide"),
                "agents-other-guide",
            ));
        out.push(
            self.control(
                s,
                other_row,
                "agents-other",
                interact::Ring::new(super::primitives::ONBOARDING_RADIUS_PANEL, 1.0),
                interact::Keys::EnterSpace,
                cx,
                |this, _, cx| this.open_install_guide(cx),
            )
            .into_any_element(),
        );
        // CDXC:Onboarding 2026-12-06 DECISION:
        // User (approved `unblock_step1`, superseding the 2026-11-11 "no switch, no Skip for now"): setup still connects every installed agent when the user goes on ("Install in setup; ask here only for agents added later"), but when one of them fails to connect (an outdated CLI, a config it can't write), Next turns into "Continue without <Agent>" beside Try again, with a note that it can be connected later in Settings → Agents. One broken agent never keeps a new user on this step. The Connect dialog at an agent's start still covers agents added later, and its Not now is remembered for that agent (gx_store/create/agent.rs).
        // The agents that still need Ghostex's helper, in list order.
        let needs_helper: Vec<String> = installed
            .iter()
            .filter(|agent| !agent.hooks_installed)
            .map(|agent| agent.name.clone())
            .collect();
        let any_helper = installed.iter().any(|agent| !agent.built_in);
        let integration_detail = if needs_helper.is_empty() {
            if any_helper {
                "Built in for most agents; the ones that need it have their small Ghostex helper."
                    .to_string()
            } else {
                "Built in: Ghostex follows each agent here from its own transcript.".to_string()
            }
        } else {
            format!(
                "Built in for most agents. {} {} a small Ghostex helper in its own settings when you go on.",
                join_names(&needs_helper),
                if needs_helper.len() == 1 {
                    "gets"
                } else {
                    "each get"
                },
            )
        };
        let integration_row = switch_row(
            s,
            "agents-integration",
            576.0,
            72.0,
            (20.0, 30.0),
            26.0,
            None,
        )
        .child(icon(s, "pulse", 22.0, 1.6, hex(0xd6dbe5)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(nm(s, 17.0, 500.0).child(ghostex_i18n::tr("Ghostex integration")))
                .child(ss(s, 12.5).child(integration_detail)),
        )
        .when(connected && !installed.is_empty(), |this| {
            this.child(if any_helper {
                detpill(s, "Connected", DetTone::On, DETPILL_DEFAULT)
            } else {
                detpill(s, "Built in", DetTone::Detected, DETPILL_DEFAULT)
            })
        });
        out.push(
            self.control(
                s,
                integration_row,
                "agents-integration",
                interact::Ring::new(super::primitives::ONBOARDING_RADIUS_PANEL, 1.0),
                interact::Keys::EnterSpace,
                cx,
                |this, _, cx| {
                    this.set_right_tab(RightTab::Integration);
                    cx.notify();
                },
            )
            .into_any_element(),
        );
        // Named after what it does: Next when nothing needs a helper, else the agent it connects,
        // or, after a failed connect, the agents setup goes on without.
        let connect_failed = self.connect_failed();
        let not_connected: Vec<String> = agents_without_helper(&self.agents)
            .into_iter()
            .map(|agent| agent.name.clone())
            .collect();
        let next_label = if connected || installed.is_empty() {
            "Next".to_string()
        } else if connect_failed {
            if not_connected.len() == 1 {
                format!("Continue without {}", not_connected[0])
            } else {
                format!("Continue without {} agents", not_connected.len())
            }
        } else if connecting {
            "Connecting…".to_string()
        } else if needs_helper.len() == 1 {
            format!("Connect {} & continue", needs_helper[0])
        } else {
            format!("Connect {} agents & continue", needs_helper.len())
        };
        out.extend(self.render_sign_in_line(s, now, window, cx));
        out.extend(self.render_background_notice(s, connect_failed));
        out.push(
            foot_actions(s, 1)
                // What failed, for support (CDXC:Onboarding 2026-12-08 in
                // helpers/os_cli/setup_failure.rs).
                .when(connect_failed && !scanning, |row| {
                    let details = self.agents_panel.connect_errors.join("\n");
                    row.child(self.control(
                        s,
                        ghost(
                            s,
                            "agents-copy-connect-details",
                            "Copy details",
                            15.5,
                            false,
                        ),
                        "agents-copy-connect-details",
                        interact::Ring::new(super::primitives::ONBOARDING_RADIUS_SMALL, 1.0),
                        interact::Keys::EnterSpace,
                        cx,
                        move |this, _, cx| {
                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(details.clone()));
                            this.show_toast("Copied what went wrong", cx);
                        },
                    ))
                })
                .when(connect_failed && !scanning, |row| {
                    row.child(self.control(
                        s,
                        ghost(s, "agents-retry-connect", "Try again", 15.5, false),
                        "agents-retry-connect",
                        interact::Ring::new(super::primitives::ONBOARDING_RADIUS_SMALL, 1.0),
                        interact::Keys::EnterSpace,
                        cx,
                        |this, _, cx| {
                            if !(this.agents_loading || this.agents_panel.connecting) {
                                this.retry_connect(cx);
                            }
                        },
                    ))
                })
                .child({
                    let next = cta(
                        s,
                        "agents-next",
                        next_label.clone(),
                        true,
                        true,
                        scanning || connecting,
                        CtaSize::Foot,
                    );
                    // A disabled button is out of the tab order.
                    if scanning || connecting {
                        next
                    } else {
                        self.control(
                            s,
                            next,
                            "agents-next",
                            interact::Ring::new(10.0, 1.0),
                            interact::Keys::EnterSpace,
                            cx,
                            |this, _, cx| {
                                if !(this.agents_loading || this.agents_panel.connecting) {
                                    this.connect_and_continue(cx);
                                }
                            },
                        )
                    }
                })
                .into_any_element(),
        );
        // What failed stays in the tooltip and the scan log; the line itself says what to do.
        if connect_failed && !not_connected.is_empty() {
            let joined = self.agents_panel.connect_errors.join("\n");
            let names = join_names(&not_connected);
            let note = format!(
                "{names} didn't connect. You can go on without {} and connect {} later in Settings → Agents.",
                if not_connected.len() == 1 {
                    "it"
                } else {
                    "them"
                },
                if not_connected.len() == 1 {
                    "it"
                } else {
                    "them"
                },
            );
            out.push(
                abs(s, 48.0, 812.0, Some(706.0), None)
                    .id("agents-connect-errors")
                    .flex()
                    .items_center()
                    .gap(s.px(8.0))
                    .font_family(super::fonts::dm_sans())
                    .text_size(s.px(13.0))
                    .line_height(s.px(18.0))
                    .text_color(hex(0xf2c46d))
                    .tooltip(move |window, cx| Tooltip::new(joined.clone()).build(window, cx))
                    .child(icon(s, "warn", 14.0, 1.6, hex(0xf2c46d)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(note),
                    )
                    .into_any_element(),
            );
        }
        let right_tab = self.agents_panel.right_tab;
        out.push(
            abs(s, 885.0, 122.0, Some(700.0), Some(40.0))
                .flex()
                .items_center()
                .gap(s.px(4.0))
                .children(
                    [
                        (RightTab::Scan, "terminal", "Scan"),
                        (RightTab::Integration, "pulse", "Ghostex integration"),
                    ]
                    .into_iter()
                    .map(|(tab, icon_name, label)| {
                        let key = SharedString::from(format!("agents-tab-{label}"));
                        self.control(
                            s,
                            window_tab(
                                s,
                                key.clone(),
                                icon_name,
                                label,
                                tab == right_tab,
                                34.0,
                                13.0,
                            ),
                            key,
                            interact::Ring::new(super::primitives::ONBOARDING_RADIUS_SMALL, 0.0),
                            interact::Keys::EnterSpace,
                            cx,
                            move |this, _, cx| {
                                this.set_right_tab(tab);
                                cx.notify();
                            },
                        )
                    })
                    .collect::<Vec<_>>(),
                )
                .into_any_element(),
        );
        match right_tab {
            RightTab::Scan => {
                out.push(self.render_scan_log(s, now, default_agent.as_deref(), connecting, cx));
            }
            RightTab::Integration => out.push(self.render_integration_panel(s, now)),
        }
        // The tracker follows the scan console's own "Scanning…" / "Complete", so the two never
        // disagree while the console is still revealing lines.
        let scanning = self.scan_log_scanning(now);
        let phase_search: Phase = if scanning { "active" } else { "done" };
        let phase_found: Phase = if scanning {
            "idle"
        } else if connected || connecting {
            "done"
        } else {
            "here"
        };
        let phase_connected: Phase = if connected && !scanning {
            "here"
        } else if connecting {
            "active"
        } else {
            "idle"
        };
        // Agents Ghostex follows from their own transcripts have nothing to connect, so their
        // tracker ends at Found.
        let mut phases = vec![("Searching", phase_search), ("Found", phase_found)];
        if any_helper || installed.is_empty() {
            phases.push(("Connected", phase_connected));
        }
        let track_width = if phases.len() == 3 { 670.0 } else { 440.0 };
        let mut track = abs(s, 900.0, 772.0, Some(track_width), Some(60.0))
            .flex()
            .items_center();
        for (index, (label, phase)) in phases.into_iter().enumerate() {
            if index > 0 {
                track = track.child(div().flex_1().h(s.px(2.0)).mx(s.px(6.0)).map(|this| {
                    if phase != "idle" {
                        this.bg(linear_gradient(
                            90.0,
                            linear_color_stop(rgba(59, 227, 162, 0.6), 0.0),
                            linear_color_stop(rgba(150, 150, 150, 0.7), 1.0),
                        ))
                    } else {
                        this.bg(white(0.08))
                    }
                }));
            }
            track = track.child(track_chip(s, label, phase, self.opened_at, now));
        }
        out.push(track.into_any_element());
        if self.agents_panel.guide_open {
            out.push(self.render_install_guide(s, now, cx));
        }
        out
    }

    /// A thumb position that eases like `.tg::after` (`left 0.22s cubic-bezier(0.3, 0.8, 0.3, 1)`).
    pub(super) fn thumb(&self, id: &str, on: bool, now: Instant) -> f32 {
        self.transitions.value(
            &format!("thumb-{id}"),
            if on { 1.0 } else { 0.0 },
            (Duration::from_millis(220), Ease::Bezier(0.3, 0.8, 0.3, 1.0)),
            now,
        )
    }

    fn open_install_guide(&mut self, cx: &mut Context<Self>) {
        self.agents_panel.guide_open = true;
        self.agents_panel.guide_opened_at = Instant::now();
        cx.notify();
    }

    #[allow(clippy::too_many_arguments)]
    fn missing_agent_row(
        &self,
        s: S,
        now: Instant,
        agent_id: &str,
        name: &str,
        scanning: bool,
        compact: bool,
        row_height: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = format!("row:{agent_id}");
        let row = self.cli_rows.get(&key);
        let error = row.and_then(|row| row.error());
        let running = row.is_some_and(|row| row.running());
        let queued = row.is_some_and(|row| row.queued());
        let installed = row.is_some_and(|row| row.installed());
        let path_directory = row.and_then(|row| row.path_directory()).map(str::to_string);
        let method = row.and_then(|row| row.method()).cloned();
        let checking = row.is_some_and(|row| row.checking());
        let subtitle = if let Some(error) = &error {
            error.clone()
        } else if queued {
            "Waiting for the other installs…".to_string()
        } else if running {
            match &method {
                Some(method) => format!("Installing with {}…", method.label),
                None => "Installing…".to_string(),
            }
        } else if installed && path_directory.is_some() {
            "Installed, but new terminals cannot find it".to_string()
        } else if installed {
            "Installed, press Rescan".to_string()
        } else if self
            .agents
            .iter()
            .any(|agent| agent.agent_id == agent_id && agent.installs_on_demand)
        {
            // CDXC:Onboarding 2026-10-28 WHY: an install-on-first-run launcher (Omarchy's mise wrappers) is not an install; gxserver reports it apart so setup neither calls it Installed nor hides why a command already answers to the name.
            "Not installed yet · installs itself the first time you start it".to_string()
        } else if let Some(method) = &method {
            format!("Not installed · {}", method.display_label())
        } else {
            "Not installed".to_string()
        };
        let action: Option<AnyElement> = if scanning {
            Some(detpill(s, "Scanning…", DetTone::Wait, DETPILL_DEFAULT).into_any_element())
        } else if running {
            Some(
                detpill(
                    s,
                    div()
                        .flex()
                        .items_center()
                        .child(div().mr(s.px(8.0)).child(spinner(
                            s,
                            14.0,
                            1.5,
                            self.opened_at,
                            now,
                        )))
                        .child(if queued {
                            "Waiting…"
                        } else {
                            "Installing…"
                        }),
                    DetTone::Wait,
                    DETPILL_DEFAULT,
                )
                .into_any_element(),
            )
        } else if checking {
            Some(detpill(s, "Checking…", DetTone::Wait, DETPILL_DEFAULT).into_any_element())
        } else if let (true, Some(directory)) = (installed, path_directory.clone()) {
            let key = key.clone();
            let id = SharedString::from(format!("add-path-{agent_id}"));
            Some(
                self.control(
                    s,
                    install_button(
                        s,
                        id.clone(),
                        "plus",
                        "Add to PATH",
                        false,
                        INSTALL_BUTTON_DEFAULT,
                    )
                    .tooltip(move |window, cx| {
                        Tooltip::new(format!("Add {directory} to your PATH")).build(window, cx)
                    }),
                    id,
                    interact::Ring::new(super::primitives::ONBOARDING_RADIUS_PANEL, 1.0),
                    interact::Keys::EnterSpace,
                    cx,
                    move |this, _, cx| this.cli_add_to_path(&key, cx),
                )
                .into_any_element(),
            )
        } else if installed {
            None
        } else if let (true, Some(method)) = (self.cli_available, method.clone()) {
            let disabled = method.unavailable_reason.is_some();
            let title = method.tooltip();
            let key = key.clone();
            let id = SharedString::from(format!("install-{agent_id}"));
            let button = install_button(
                s,
                id.clone(),
                if error.is_some() { "refresh" } else { "plus" },
                if error.is_some() { "Retry" } else { "Install" },
                disabled,
                INSTALL_BUTTON_DEFAULT,
            )
            .tooltip(move |window, cx| Tooltip::new(title.clone()).build(window, cx));
            let install = if disabled {
                button.into_any_element()
            } else {
                self.control(
                    s,
                    button,
                    id,
                    interact::Ring::new(super::primitives::ONBOARDING_RADIUS_PANEL, 1.0),
                    interact::Keys::EnterSpace,
                    cx,
                    move |this, _, cx| this.cli_install(&key, cx),
                )
                .into_any_element()
            };
            // Run in terminal beside a failed install (server/src/shown_commands/installs.rs).
            Some(match row.and_then(|row| row.run_in_terminal()) {
                Some(command_id) => {
                    let id = SharedString::from(format!("run-in-terminal-{agent_id}"));
                    let run = self.control(
                        s,
                        ghost(s, id.clone(), "Run in terminal", 13.0, false)
                            .h(s.px(30.0))
                            .px(s.px(4.0)),
                        id,
                        interact::Ring::new(super::primitives::ONBOARDING_RADIUS_SMALL, 0.0),
                        interact::Keys::EnterSpace,
                        cx,
                        move |this, _, cx| {
                            this.send(
                                OnboardingCommand::OpenShownCommandTerminal(command_id.clone()),
                                cx,
                            )
                        },
                    );
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(s.px(6.0))
                        .child(run)
                        .child(install)
                        .into_any_element()
                }
                None => install,
            })
        } else {
            let id = SharedString::from(format!("guide-{agent_id}"));
            Some(
                self.control(
                    s,
                    guide_button(s, id.clone()),
                    id,
                    interact::Ring::new(10.0, 1.0),
                    interact::Keys::EnterSpace,
                    cx,
                    |this, _, cx| this.open_install_guide(cx),
                )
                .into_any_element(),
            )
        };
        let error_title = error.clone();
        let row_key = format!("missing-row-{agent_id}");
        agent_row(s, &row_key, false, scanning, compact, row_height)
            .id(SharedString::from(row_key.clone()))
            .map(|this| interact::watch_hover(this, row_key))
            .child(div().w(s.px(18.0)).mr(s.px(18.0)).flex_none())
            .child(agent_box(s, compact).child(agent_logo(s, &self.catalog, agent_id, 28.0)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(nm(s, 17.0, 500.0).child(name.to_string()))
                    .child(
                        ss(s, 12.5)
                            .id(SharedString::from(format!("missing-sub-{agent_id}")))
                            .when(error.is_some(), |this| {
                                this.text_color(hex(0xff6b62))
                                    .whitespace_nowrap()
                                    .overflow_hidden()
                                    .text_ellipsis()
                            })
                            .when_some(error_title, |this, title| {
                                this.tooltip(move |window, cx| {
                                    Tooltip::new(title.clone()).build(window, cx)
                                })
                            })
                            .child(subtitle),
                    ),
            )
            .children(action)
            .into_any_element()
    }
}

/// `.arow3`: `transition: border-color 0.25s, background 0.25s, opacity 0.3s` (the backgrounds
/// are gradients, which swap at once).
fn agent_row(
    s: S,
    key: &str,
    selected: bool,
    pending: bool,
    compact: bool,
    row_height: f32,
) -> Div {
    let _ = compact;
    let border = interact::tween_color(
        key,
        "border",
        // A picked row is a fill on the resting hairline, not an outline (CDXC:DesignSystem
        // 2026-12-09 on `ModalPalette::card_picked_fill`).
        if interact::hovered(key) && !selected {
            rgba(195, 195, 195, 0.18)
        } else {
            rgba(165, 165, 165, 0.12)
        },
        250,
    );
    let opacity = interact::tween_value(key, "opacity", if pending { 0.5 } else { 1.0 }, 300);
    glass(s)
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .h(s.px(row_height))
        .pl(s.px(22.0))
        .pr(s.px(20.0))
        .border_color(border)
        .when(selected, |this| {
            this.bg(white(0.10))
                .shadow(vec![inset_shadow(white(0.06), 0.0, 1.0, 0.0, 0.0, s)])
        })
        .opacity(opacity)
}

fn agent_box(s: S, compact: bool) -> Div {
    if compact {
        abox(s, 40.0, ONBOARDING_RADIUS_PANEL, 14.0)
    } else {
        abox(s, 48.0, ONBOARDING_RADIUS_PANEL, 16.0)
    }
}

/// `.arow3 .radio`: `transition: border-color 0.2s`.
fn radio(s: S, key: &str, selected: bool) -> Div {
    let border = interact::tween_color(
        key,
        "radio",
        if selected { hex(0xececec) } else { white(0.18) },
        200,
    );
    div()
        .size(s.px(18.0))
        .flex_none()
        .mr(s.px(18.0))
        .rounded_full()
        .border(s.px(1.5))
        .border_color(border)
        .flex()
        .items_center()
        .justify_center()
        .when(selected, |this| {
            this.child(
                div()
                    .size(s.px(18.0 - 3.0 - 7.0))
                    .rounded_full()
                    .bg(hex(0xececec)),
            )
        })
}

/// `.vrow` / `.curow`: a glass row with an icon, copy and a trailing switch.
/// `transition: border-color 0.25s`; `on_border` is `.curow.on`, which outranks `:hover`.
pub(crate) fn switch_row(
    s: S,
    id: &'static str,
    top: f32,
    height: f32,
    (right, left): (f32, f32),
    gap: f32,
    on_border: Option<gpui::Hsla>,
) -> gpui::Stateful<Div> {
    let border = interact::tween_color(
        id,
        "border",
        on_border.unwrap_or_else(|| {
            if interact::hovered(id) {
                rgba(195, 195, 195, 0.22)
            } else {
                rgba(165, 165, 165, 0.12)
            }
        }),
        250,
    );
    glass(s)
        .absolute()
        .left(s.px(48.0))
        .top(s.px(top))
        .w(s.px(706.0))
        .h(s.px(height))
        .flex()
        .items_center()
        .gap(s.px(gap))
        .pl(s.px(left))
        .pr(s.px(right))
        .border_color(border)
        .id(id)
        .cursor_pointer()
}

pub(crate) fn perm_pill(s: S, on: bool) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .h(s.px(24.0))
        .px(s.px(10.0))
        .rounded(s.px(ONBOARDING_RADIUS_SMALL))
        .border_1()
        .font_family(super::fonts::dm_sans())
        .text_size(s.px(11.5))
        .whitespace_nowrap()
        .map(|this| {
            if on {
                this.text_color(hex(0x3be3a2))
                    .border_color(rgba(59, 227, 162, 0.4))
                    .bg(rgba(59, 227, 162, 0.07))
            } else {
                this.text_color(hex(0xd2d2d2))
                    .border_color(rgba(177, 177, 177, 0.3))
                    .bg(rgba(94, 94, 94, 0.12))
            }
        })
}

/// `.wtab`: a titlebar-style tab with an icon. `transition: background 0.2s, color 0.2s`.
pub(crate) fn window_tab(
    s: S,
    id: SharedString,
    icon_name: &str,
    label: &str,
    on: bool,
    height: f32,
    font: f32,
) -> gpui::Stateful<Div> {
    let hover = interact::hovered(&id);
    let color = interact::tween_color(
        &id,
        "color",
        if on || hover {
            gpui::white()
        } else {
            hex(0x9aa3b3)
        },
        200,
    );
    let bg = interact::tween_color(
        &id,
        "bg",
        if on {
            white(0.08)
        } else if hover {
            white(0.04)
        } else {
            white(0.0)
        },
        200,
    );
    div()
        .id(id)
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .gap(s.px(7.0))
        .h(s.px(height))
        .px(s.px(if height >= 34.0 { 13.0 } else { 11.0 }))
        .rounded(s.px(ONBOARDING_RADIUS_SMALL))
        .font_family(super::fonts::dm_sans())
        .text_size(s.px(font))
        .whitespace_nowrap()
        .cursor_pointer()
        .text_color(color)
        .bg(bg)
        .when(on, |this| {
            this.shadow(vec![inset_shadow(
                rgba(150, 150, 150, 0.3),
                0.0,
                0.0,
                0.0,
                1.0,
                s,
            )])
        })
        .child(icon(
            s,
            icon_name,
            14.0,
            1.6,
            if on { hex(0x949494) } else { color },
        ))
        .child(label.to_string())
}

fn track_chip(s: S, label: &str, phase: Phase, epoch: Instant, now: Instant) -> AnyElement {
    let (color, border, background, glow) = match phase {
        "active" => (
            hex(0xf1f1f1),
            rgba(150, 150, 150, 0.6),
            rgba(33, 33, 33, 0.85),
            Some(rgba(106, 106, 106, 0.2)),
        ),
        "done" => (
            hex(0xf1f1f1),
            rgba(59, 227, 162, 0.35),
            rgba(10, 12, 20, 0.72),
            None,
        ),
        "here" => (
            gpui::white(),
            rgba(59, 227, 162, 0.55),
            rgba(20, 40, 40, 0.6),
            Some(rgba(59, 227, 162, 0.16)),
        ),
        _ => (hex(0x7c8598), white(0.07), rgba(10, 12, 20, 0.72), None),
    };
    div()
        .w(s.px(190.0))
        .h(s.px(56.0))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .gap(s.px(12.0))
        .rounded(s.px(ONBOARDING_RADIUS_PANEL))
        .border_1()
        .border_color(border)
        .bg(background)
        .when_some(glow, |this, glow| {
            this.shadow(vec![shadow(glow, 0.0, 0.0, 24.0, 0.0, s)])
        })
        .font_family(super::fonts::dm_sans())
        .font_weight(FontWeight(500.0))
        .text_size(s.px(16.0))
        .text_color(color)
        .map(|this| match phase {
            "active" => this.child(spinner(s, 18.0, 2.0, epoch, now)),
            "idle" => this.child(
                div()
                    .size(s.px(18.0))
                    .rounded_full()
                    .border(s.px(1.5))
                    .border_color(white(0.2)),
            ),
            _ => this.child(icon(s, "checkCircle", 20.0, 1.7, hex(0x3be3a2))),
        })
        .child(label.to_string())
        .into_any_element()
}
