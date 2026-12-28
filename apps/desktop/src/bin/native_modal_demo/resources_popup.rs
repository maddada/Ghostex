//! Headless/windowed preview of the real Resources popup (`app/window/titlebar_panels/resources.rs`
//! and `resources_tooltips.rs`) using `native_modal_demo`'s offscreen snapshot support.
//!
//! States (`GHOSTEX_NATIVE_MODAL_DEMO_STATE`):
//! - `tight` (default): tight memory (amber dot, `/tmp RAM disk`, `BUILDS`, `APPS`, `AGENTS` + `2 more`)
//! - `expanded`: tight state with the Cargo build row expanded to show child crates
//! - `menu`: tight state with the `⋯` menu open (Sort, Ask an agent…, Snooze alerts 2h, Refresh)
//! - `calm`: comfortable memory (no amber dot)
//! - `live`: reads a real `/api/readResources` JSON file from `GHOSTEX_RESOURCES_DEMO_JSON`
//!
//! `GHOSTEX_RESOURCES_DEMO_OPEN=<row id>,…` opens those rows.

use std::collections::{HashMap, HashSet};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Entity, FontWeight, InteractiveElement as _, IntoElement,
    MouseButton, MouseDownEvent, ParentElement as _, Render, ScrollHandle,
    StatefulInteractiveElement as _, Styled as _, Window, div, px, rgb, svg,
};
use gpui_component::scroll::Scrollbar;
use gpui_component::{h_flex, v_flex};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub(super) use crate::native_modal_kit;

#[path = "../../app/window/resources_style.rs"]
#[allow(dead_code)]
mod resources_style;

#[path = "../../app/window/titlebar_panels/resources_tooltips.rs"]
mod resources_tooltips;

#[path = "../../app/window/titlebar_panels/resources.rs"]
#[allow(dead_code)]
mod resources;

use crate::app::helpers::{
    chrome_agent_icon_color, chrome_color, chrome_ink, chrome_uses_light_appearance,
    titlebar_popup_menu_background, titlebar_popup_menu_border_color, titlebar_svg_icon,
};
use resources_style::*;

const RESOURCES_POPUP_WIDTH: f32 = 656.0;
const RESOURCES_POPUP_HEIGHT: f32 = 656.0;

pub(self) const TITLEBAR_POPUP_READING_HEADER_HEIGHT: f32 = 34.0;
pub(self) const TITLEBAR_POPUP_READING_HEADER_BUTTON_ICON_SIZE: f32 = 16.0;
pub(self) const TITLEBAR_DROPDOWN_SCROLLBAR_WIDTH: f32 = 5.0;
pub(self) const TITLEBAR_ICON_INFO: &str = "titlebar/info-circle.svg";
pub(self) const TITLEBAR_ICON_CHEVRON_DOWN: &str = "titlebar/chevron-down.svg";
pub(self) const BROWSER_ICON_CHEVRON_RIGHT: &str = "titlebar/chevron-right.svg";
pub(self) const TITLEBAR_ICON_DEVICE_DESKTOP: &str = "titlebar/device-desktop.svg";
pub(self) const COMMAND_ICON_MOON: &str = "titlebar/moon.svg";
pub(self) const COMMAND_ICON_XMARK: &str = "titlebar/x.svg";

pub(self) fn workspace_tab_agent_icon_path(agent_icon: &str) -> Option<&'static str> {
    match agent_icon {
        "claude" => Some("agent-icons/claude.svg"),
        "codex" => Some("agent-icons/codex.svg"),
        "antigravity-cli" => Some("agent-icons/antigravity-cli.svg"),
        "opencode" => Some("agent-icons/opencode.svg"),
        "cursor-cli" => Some("agent-icons/cursor-cli.svg"),
        "copilot" => Some("agent-icons/copilot.svg"),
        "grok-build" => Some("agent-icons/grok-build.svg"),
        "hermes-agent" => Some("agent-icons/hermes-agent.svg"),
        "pi" => Some("agent-icons/pi.svg"),
        "muse" => Some("agent-icons/muse.svg"),
        _ => None,
    }
}

#[derive(Clone, Debug)]
pub(self) struct GpuiRemoteGxserverRequestTarget;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(self) struct ServerProcessMember {
    pub(self) pid: u32,
    pub(self) start: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(self) enum ServerResourceRowKind {
    Tmp,
    Build,
    App,
    Agent,
    Orphan,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(self) struct ServerMachineResourcesSummary {
    #[serde(default)]
    pub(self) computer_name: String,
    #[serde(default)]
    pub(self) total_ram_mb: f64,
    #[serde(default)]
    pub(self) used_ram_mb: f64,
    #[serde(default)]
    pub(self) available_ram_mb: f64,
    #[serde(default)]
    pub(self) apps_and_agents_mb: f64,
    #[serde(default)]
    pub(self) swap_used_mb: f64,
    #[serde(default)]
    pub(self) swap_total_mb: f64,
    #[serde(default)]
    pub(self) tmpfs_is_ram: bool,
    #[serde(default)]
    pub(self) tmpfs_mb: f64,
    #[serde(default)]
    pub(self) tmpfs_safe_mb: f64,
    #[serde(default)]
    pub(self) pressure: String,
    #[serde(default)]
    pub(self) memory_tight: bool,
    #[serde(default)]
    pub(self) total_cpu: f64,
    #[serde(default)]
    pub(self) idle_sleep_count: usize,
    #[serde(default)]
    pub(self) idle_sleep_mb: f64,
    #[serde(default)]
    pub(self) memory_metric: String,
    #[serde(default)]
    pub(self) sampled_at: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(self) struct ServerResourceChild {
    #[serde(default)]
    pub(self) label: String,
    #[serde(default)]
    pub(self) subtitle: Option<String>,
    #[serde(default)]
    pub(self) pid: Option<u32>,
    #[serde(default)]
    pub(self) cpu: Option<f64>,
    #[serde(default)]
    pub(self) memory_mb: f64,
    #[serde(default)]
    pub(self) swap_mb: Option<f64>,
    #[serde(default)]
    pub(self) safe_to_clean: Option<bool>,
    /// An agent row's connector, counted in the snapshot's `connectors` as well.
    #[serde(default)]
    pub(self) connector: bool,
    /// The chat a connector's copies belong to.
    #[serde(default)]
    pub(self) owner_project_id: Option<String>,
    #[serde(default)]
    pub(self) owner_session_id: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(self) struct ServerResourceRow {
    #[serde(default)]
    pub(self) id: String,
    pub(self) kind: ServerResourceRowKind,
    #[serde(default)]
    pub(self) title: String,
    #[serde(default)]
    pub(self) subtitle: String,
    #[serde(default)]
    pub(self) icon: String,
    #[serde(default)]
    pub(self) agent_id: Option<String>,
    #[serde(default)]
    pub(self) project_id: Option<String>,
    #[serde(default)]
    pub(self) project_title: Option<String>,
    #[serde(default)]
    pub(self) session_id: Option<String>,
    #[serde(default)]
    pub(self) owner_project_id: Option<String>,
    #[serde(default)]
    pub(self) owner_session_id: Option<String>,
    #[serde(default)]
    pub(self) owner_title: Option<String>,
    #[serde(default)]
    pub(self) cpu: Option<f64>,
    #[serde(default)]
    pub(self) memory_mb: f64,
    #[serde(default)]
    pub(self) swap_mb: f64,
    #[serde(default)]
    pub(self) pids: Vec<u32>,
    #[serde(default)]
    pub(self) members: Vec<ServerProcessMember>,
    #[serde(default)]
    pub(self) children: Vec<ServerResourceChild>,
    #[serde(default)]
    pub(self) idle: bool,
    #[serde(default)]
    pub(self) native_chat: bool,
    #[serde(default)]
    pub(self) has_active_build: bool,
    #[serde(default)]
    pub(self) bloated: bool,
    #[serde(default)]
    pub(self) can_focus: bool,
    #[serde(default)]
    pub(self) can_stop_build: bool,
    #[serde(default)]
    pub(self) can_restart_agent: bool,
    #[serde(default)]
    pub(self) can_sleep: bool,
    #[serde(default)]
    pub(self) can_close: bool,
    #[serde(default)]
    pub(self) can_clean_tmp: bool,
    #[serde(default)]
    pub(self) can_open_tmp: bool,
    #[serde(default)]
    pub(self) stop_tooltip: Option<String>,
    #[serde(default)]
    pub(self) restart_tooltip: Option<String>,
    #[serde(default)]
    pub(self) clean_tooltip: Option<String>,
    /// An agent row's connectors, part of `memory_mb`; they have rows of their own.
    #[serde(default)]
    pub(self) connectors_mb: f64,
}

impl ServerResourceRow {
    /// The row's memory without its connectors, so no process is counted twice.
    pub(self) fn shown_memory_mb(&self) -> f64 {
        (self.memory_mb - self.connectors_mb).max(0.0)
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(self) struct ServerResourcesSnapshot {
    #[serde(default)]
    pub(self) machine: ServerMachineResourcesSummary,
    #[serde(default)]
    pub(self) rows: Vec<ServerResourceRow>,
    /// One row per connector, its children the chats that use it. Empty from an older Ghostex.
    #[serde(default)]
    pub(self) connectors: Vec<ServerResourceRow>,
}

pub(self) struct GhostexGpuiApp;

impl GhostexGpuiApp {
    pub(self) fn ask_agent_free_memory(&mut self, machine_id: &str, _cx: &mut gpui::Context<Self>) {
        eprintln!("ask_agent_free_memory({machine_id})");
    }

    pub(self) fn focus_resources_session(
        &mut self,
        machine_id: &str,
        project_id: String,
        session_id: String,
        _cx: &mut gpui::Context<Self>,
    ) {
        eprintln!("focus_resources_session({machine_id}, {project_id}, {session_id})");
    }

    pub(self) fn close_gpui_titlebar_resource_session(
        &mut self,
        session_id: &str,
        _cx: &mut gpui::Context<Self>,
    ) -> bool {
        eprintln!("close_gpui_titlebar_resource_session({session_id})");
        true
    }

    pub(self) fn close_resources_remote_session(
        &mut self,
        machine_id: &str,
        project_id: &str,
        session_id: &str,
        _cx: &mut gpui::Context<Self>,
    ) {
        eprintln!("close_resources_remote_session({machine_id}, {project_id}, {session_id})");
    }
}

pub(self) fn defer_to_main_app(
    app: &gpui::WeakEntity<GhostexGpuiApp>,
    cx: &mut App,
    f: impl FnOnce(&mut GhostexGpuiApp, Option<&mut Window>, &mut gpui::Context<GhostexGpuiApp>)
    + 'static,
) {
    let app = app.clone();
    cx.defer(move |cx| {
        let _ = app.update(cx, |app, cx| f(app, None, cx));
    });
}

pub(self) fn gpui_spawn_os_open(path: &std::ffi::OsStr) -> Result<(), String> {
    eprintln!("open_path({path:?})");
    Ok(())
}

pub(self) fn store_server_resources_snapshot(
    _machine_id: &str,
    _snapshot: &ServerResourcesSnapshot,
) {
}

pub(self) fn fetch_server_resources_snapshot(
    _target: &Option<GpuiRemoteGxserverRequestTarget>,
    _fresh: bool,
) -> Result<ServerResourcesSnapshot, String> {
    Ok(sample_snapshot(true))
}

pub(self) fn run_server_resources_action(
    _target: &Option<GpuiRemoteGxserverRequestTarget>,
    payload: &Value,
) -> Result<Value, String> {
    eprintln!("run_server_resources_action({payload})");
    Ok(
        json!({ "ok": true, "freedBytes": 3_400_000_000u64, "sleptCount": 2, "estimatedFreedMb": 1480.0 }),
    )
}

pub(self) fn snooze_computer_load_memory(
    _target: &Option<GpuiRemoteGxserverRequestTarget>,
    minutes: u64,
) -> Result<Value, String> {
    eprintln!("snooze_computer_load_memory({minutes})");
    Ok(json!({ "ok": true }))
}

pub(self) fn format_gpui_resource_cpu_compact(cpu: f64) -> String {
    format!("{:.0}%", cpu.max(0.0).trunc())
}

pub(self) fn format_gpui_resource_memory_compact(memory_mb: f64) -> String {
    let memory_mb = memory_mb.max(0.0);
    if memory_mb >= 1024.0 {
        let gb = (memory_mb / 1024.0 * 10.0).round() / 10.0;
        if gb.fract() == 0.0 {
            format!("{gb:.0} GB")
        } else {
            format!("{gb:.1} GB")
        }
    } else {
        format!("{memory_mb:.0} MB")
    }
}

pub(self) fn resource_metric_chip(icon: &'static str, label: String, width: f32) -> AnyElement {
    resource_metric(width)
        .child(titlebar_svg_icon(
            icon,
            12.0,
            chrome_ink().opacity(0.62).into(),
        ))
        .child(label)
        .into_any_element()
}

pub(self) enum GpuiTitlebarReadingPanelState {
    Resources {
        machine_id: String,
        computer_name: String,
        target: Option<GpuiRemoteGxserverRequestTarget>,
        snapshot: Option<ServerResourcesSnapshot>,
        loading: bool,
        load_error: Option<String>,
        sort: resources::ResourcesSortMode,
        menu_open: bool,
        expanded_keys: HashSet<String>,
        more_agents_open: bool,
        row_statuses: HashMap<String, resources::ResourceRowStatus>,
        removed_ids: HashSet<String>,
        confirm_sleep_row: Option<String>,
        idle_sleeping: bool,
        toast: Option<String>,
        toast_epoch: u64,
    },
    #[allow(dead_code)]
    Other,
}

pub(self) struct GpuiTitlebarReadingPanel {
    pub(self) main_app: gpui::WeakEntity<GhostexGpuiApp>,
    pub(self) scroll_handle: ScrollHandle,
    pub(self) state: GpuiTitlebarReadingPanelState,
}

impl GpuiTitlebarReadingPanel {
    pub(self) fn close_popup(&self, _window: &mut Window, _cx: &mut gpui::Context<Self>) {
        eprintln!("close_popup");
    }
}

impl Render for GpuiTitlebarReadingPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let content = self.render_resources(cx).into_any_element();
        resource_panel_frame().child(content)
    }
}

fn sample_snapshot(tight: bool) -> ServerResourcesSnapshot {
    let raw = if tight {
        json!({
            "machine": {
                "computerName": "m7-arch",
                "totalRamMb": 63488.0,
                "usedRamMb": 56730.0,
                "availableRamMb": 6758.0,
                "appsAndAgentsMb": 44200.0,
                "swapUsedMb": 3276.0,
                "swapTotalMb": 8192.0,
                "tmpfsIsRam": true,
                "tmpfsMb": 4812.0,
                "tmpfsSafeMb": 2969.0,
                "pressure": "warning",
                "memoryTight": true,
                "totalCpu": 218.0,
                "idleSleepCount": 2,
                "idleSleepMb": 1480.0,
                "memoryMetric": "pss",
                "sampledAt": "2026-12-17T07:35:00Z"
            },
            "rows": [
                {
                    "id": "tmpfs",
                    "kind": "tmp",
                    "title": "/tmp RAM disk",
                    "subtitle": "2.9 GB safe to clear · 1.8 GB in use",
                    "icon": "folder",
                    "memoryMb": 4812.0,
                    "canCleanTmp": true,
                    "canOpenTmp": true,
                    "cleanTooltip": "Clears 2.9 GB of old Ghostex caches and dead test folders. Skips active agents and system files.",
                    "children": [
                        { "label": "node-compile-cache", "subtitle": "Safe to clear", "memoryMb": 1843.0, "safeToClean": true },
                        { "label": "ghostex-visuals (old)", "subtitle": "Safe to clear", "memoryMb": 1126.0, "safeToClean": true },
                        { "label": "In use by running tools", "subtitle": "Kept", "memoryMb": 1843.0, "safeToClean": false }
                    ]
                },
                {
                    "id": "build:44120",
                    "kind": "build",
                    "title": "Cargo build (ghostex-gpui)",
                    "subtitle": "Started by Fix settings layout",
                    "icon": "cpu",
                    "ownerProjectId": "P2alb",
                    "ownerSessionId": "G6abc",
                    "ownerTitle": "Fix settings layout",
                    "cpu": 182.0,
                    "memoryMb": 11673.0,
                    "pids": [44120, 44121, 44122],
                    "members": [{ "pid": 44120, "start": 100 }],
                    "canFocus": true,
                    "canStopBuild": true,
                    "stopTooltip": "Stops this build and tells Fix settings layout. Frees about 11.4 GB.",
                    "children": [
                        { "label": "rustc ghostex-gpui", "pid": 44121, "cpu": 96.0, "memoryMb": 6348.0 },
                        { "label": "rustc gpui_component", "pid": 44122, "cpu": 64.0, "memoryMb": 3891.0 },
                        { "label": "cargo build", "pid": 44120, "cpu": 22.0, "memoryMb": 1434.0 }
                    ]
                },
                {
                    "id": "app:ghostex",
                    "kind": "app",
                    "title": "Ghostex",
                    "subtitle": "Desktop app, browser pages, server",
                    "icon": "ghostex",
                    "cpu": 14.0,
                    "memoryMb": 2355.0,
                    "children": [
                        { "label": "Ghostex desktop", "memoryMb": 1433.0 },
                        { "label": "Browser pages", "memoryMb": 614.0 },
                        { "label": "Ghostex server", "memoryMb": 308.0 }
                    ]
                },
                {
                    "id": "app:other",
                    "kind": "app",
                    "title": "Other apps",
                    "subtitle": "Chrome, VS Code, Electron",
                    "icon": "desktop",
                    "cpu": 9.0,
                    "memoryMb": 18227.0,
                    "children": [
                        { "label": "Chromium", "memoryMb": 12492.0 },
                        { "label": "Code", "memoryMb": 4198.0 },
                        { "label": "Other processes", "memoryMb": 1537.0 }
                    ]
                },
                {
                    "id": "agent:P2alb:G6vgz",
                    "kind": "agent",
                    "title": "Ghostex PM v2",
                    "subtitle": "Ghostex · Active · 2 MCP tools",
                    "icon": "terminal",
                    "agentId": "claude",
                    "projectId": "P2alb",
                    "projectTitle": "Ghostex",
                    "sessionId": "G6vgz",
                    "ownerProjectId": "P2alb",
                    "ownerSessionId": "G6vgz",
                    "cpu": 8.0,
                    "memoryMb": 1536.0,
                    "bloated": true,
                    "canFocus": true,
                    "canRestartAgent": true,
                    "canSleep": true,
                    "canClose": true,
                    "restartTooltip": "Restarts this agent and keeps its chat history. Frees about 1.5 GB.",
                    "children": [
                        { "label": "claude", "pid": 2011, "cpu": 7.0, "memoryMb": 1126.0 },
                        { "label": "MCP tools (2)", "cpu": 1.0, "memoryMb": 410.0 }
                    ]
                },
                {
                    "id": "agent:P2alb:G6abc",
                    "kind": "agent",
                    "title": "Fix settings layout",
                    "subtitle": "Ghostex · Native chat · 1 build running",
                    "icon": "terminal",
                    "agentId": "codex",
                    "projectId": "P2alb",
                    "projectTitle": "Ghostex",
                    "sessionId": "G6abc",
                    "ownerProjectId": "P2alb",
                    "ownerSessionId": "G6abc",
                    "cpu": 3.0,
                    "memoryMb": 962.0,
                    "nativeChat": true,
                    "hasActiveBuild": true,
                    "canFocus": true,
                    "canSleep": true,
                    "canClose": true,
                    "children": [
                        { "label": "codex", "pid": 3011, "cpu": 3.0, "memoryMb": 962.0 }
                    ]
                },
                {
                    "id": "agent:P2alb:G6idle1",
                    "kind": "agent",
                    "title": "Sidebar hover polish",
                    "subtitle": "Ghostex · Idle 24m",
                    "icon": "terminal",
                    "agentId": "claude",
                    "projectId": "P2alb",
                    "projectTitle": "Ghostex",
                    "sessionId": "G6idle1",
                    "ownerProjectId": "P2alb",
                    "ownerSessionId": "G6idle1",
                    "cpu": 0.0,
                    "memoryMb": 840.0,
                    "idle": true,
                    "canFocus": true,
                    "canSleep": true,
                    "canClose": true
                },
                {
                    "id": "agent:P2alb:G6idle2",
                    "kind": "agent",
                    "title": "Release notes draft",
                    "subtitle": "Ghostex · Idle 1h",
                    "icon": "terminal",
                    "agentId": "antigravity",
                    "projectId": "P2alb",
                    "projectTitle": "Ghostex",
                    "sessionId": "G6idle2",
                    "ownerProjectId": "P2alb",
                    "ownerSessionId": "G6idle2",
                    "cpu": 0.0,
                    "memoryMb": 640.0,
                    "idle": true,
                    "canFocus": true,
                    "canSleep": true,
                    "canClose": true
                },
                {
                    "id": "agent:P2alb:G6idle3",
                    "kind": "agent",
                    "title": "Docs link audit",
                    "subtitle": "Ghostex · Active",
                    "icon": "terminal",
                    "agentId": "codex",
                    "projectId": "P2alb",
                    "projectTitle": "Ghostex",
                    "sessionId": "G6idle3",
                    "ownerProjectId": "P2alb",
                    "ownerSessionId": "G6idle3",
                    "cpu": 1.0,
                    "memoryMb": 412.0,
                    "canFocus": true,
                    "canSleep": true,
                    "canClose": true
                }
            ]
        })
    } else {
        json!({
            "machine": {
                "computerName": "m7-arch",
                "totalRamMb": 63488.0,
                "usedRamMb": 14540.0,
                "availableRamMb": 48948.0,
                "appsAndAgentsMb": 13619.0,
                "swapUsedMb": 0.0,
                "swapTotalMb": 8192.0,
                "tmpfsIsRam": true,
                "tmpfsMb": 921.0,
                "tmpfsSafeMb": 180.0,
                "pressure": "ok",
                "memoryTight": false,
                "totalCpu": 12.0,
                "idleSleepCount": 1,
                "idleSleepMb": 410.0,
                "memoryMetric": "pss",
                "sampledAt": "2026-12-17T07:35:00Z"
            },
            "rows": [
                {
                    "id": "app:ghostex",
                    "kind": "app",
                    "title": "Ghostex",
                    "subtitle": "Desktop app, browser pages, server",
                    "icon": "ghostex",
                    "cpu": 6.0,
                    "memoryMb": 1840.0
                },
                {
                    "id": "app:other",
                    "kind": "app",
                    "title": "Other apps",
                    "subtitle": "Browser, editor, desktop",
                    "icon": "desktop",
                    "cpu": 4.0,
                    "memoryMb": 9830.0
                },
                {
                    "id": "agent:P2alb:G6ew2",
                    "kind": "agent",
                    "title": "Low memory research and UX",
                    "subtitle": "Ghostex · Active",
                    "icon": "terminal",
                    "agentId": "antigravity",
                    "projectId": "P2alb",
                    "projectTitle": "Ghostex",
                    "sessionId": "G6ew2",
                    "ownerProjectId": "P2alb",
                    "ownerSessionId": "G6ew2",
                    "cpu": 2.0,
                    "memoryMb": 740.0,
                    "canFocus": true,
                    "canSleep": true,
                    "canClose": true
                },
                {
                    "id": "agent:P2alb:G6idle1",
                    "kind": "agent",
                    "title": "Sidebar hover polish",
                    "subtitle": "Ghostex · Idle 24m",
                    "icon": "terminal",
                    "agentId": "claude",
                    "projectId": "P2alb",
                    "projectTitle": "Ghostex",
                    "sessionId": "G6idle1",
                    "ownerProjectId": "P2alb",
                    "ownerSessionId": "G6idle1",
                    "cpu": 0.0,
                    "memoryMb": 410.0,
                    "idle": true,
                    "canFocus": true,
                    "canSleep": true,
                    "canClose": true
                }
            ]
        })
    };
    serde_json::from_value(raw).expect("valid sample resources snapshot")
}

fn load_snapshot(state: &str) -> ServerResourcesSnapshot {
    if state == "live"
        && let Ok(path) = std::env::var("GHOSTEX_RESOURCES_DEMO_JSON")
        && let Ok(text) = std::fs::read_to_string(path.trim())
        && let Ok(snap) = serde_json::from_str::<ServerResourcesSnapshot>(&text)
    {
        return snap;
    }
    sample_snapshot(state != "calm")
}

pub(super) fn open(demo: &super::DemoEnv, cx: &mut App) {
    let state = if demo.state.is_empty() {
        "tight".to_string()
    } else {
        demo.state.clone()
    };
    let snapshot = load_snapshot(&state);
    let mut expanded_keys = HashSet::new();
    if state == "expanded" {
        if let Some(build) = snapshot
            .rows
            .iter()
            .find(|r| r.kind == ServerResourceRowKind::Build && !r.children.is_empty())
            .or_else(|| snapshot.rows.iter().find(|r| !r.children.is_empty()))
        {
            expanded_keys.insert(build.id.clone());
        }
    }
    if let Ok(open) = std::env::var("GHOSTEX_RESOURCES_DEMO_OPEN") {
        expanded_keys.extend(open.split(',').map(str::to_string));
    }
    let menu_open = state == "menu";
    let height = if state == "calm" {
        420.0
    } else {
        RESOURCES_POPUP_HEIGHT
    };

    let _ = super::open_modal_window(
        RESOURCES_POPUP_WIDTH,
        height,
        move |_window, cx| -> Entity<GpuiTitlebarReadingPanel> {
            let app = cx.new(|_| GhostexGpuiApp);
            std::mem::forget(app.clone());
            let computer_name = snapshot.machine.computer_name.clone();
            cx.new(|_| GpuiTitlebarReadingPanel {
                main_app: app.downgrade(),
                scroll_handle: ScrollHandle::new(),
                state: GpuiTitlebarReadingPanelState::Resources {
                    machine_id: ghostex_gx_core::LOCAL_MACHINE_ID.to_string(),
                    computer_name,
                    target: None,
                    snapshot: Some(snapshot),
                    loading: false,
                    load_error: None,
                    sort: resources::ResourcesSortMode::Heaviest,
                    menu_open,
                    expanded_keys,
                    more_agents_open: false,
                    row_statuses: HashMap::new(),
                    removed_ids: HashSet::new(),
                    confirm_sleep_row: None,
                    idle_sleeping: false,
                    toast: None,
                    toast_epoch: 0,
                },
            })
        },
        cx,
    );
}
