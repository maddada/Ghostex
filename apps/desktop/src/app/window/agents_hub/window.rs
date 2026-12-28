//! The Agents Hub window entity: its state, the commands it hands the app, the answers the app
//! delivers back, and the keyboard contract.
use super::editor::new_editor_state;
use super::library_columns::Columns;
use super::library_read::HubReading;
use super::model::*;
use super::palette::HubPalette;
use super::sync_model::*;
use gpui::{
    App, AppContext as _, ClipboardItem, Context, FocusHandle, InteractiveElement as _,
    IntoElement, KeyDownEvent, Keystroke, ParentElement as _, Pixels, Point, Render, ScrollHandle,
    SharedString, Styled as _, Subscription, Window, WindowId, div, px,
};
use gpui_component::input::{EditorState, InputEvent, InputState};
use gpui_component::v_flex;
use serde_json::Value;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Duration;
use web_time::Instant;

use super::super::native_modal_kit::{ModalPalette, hsla};
use crate::app::element::FollowsFocus;

/// `APP_MODAL_HOST_WINDOW_WIDTH` x `APP_MODAL_HOST_WINDOW_HEIGHT`: the React Hub filled the
/// shared Settings-sized child window.
pub(crate) const AGENTS_HUB_MODAL_WIDTH: f32 = 1080.0;
pub(crate) const AGENTS_HUB_MODAL_HEIGHT: f32 = 760.0;

/// How long the copy button shows its check.
const COPIED_FEEDBACK: Duration = Duration::from_millis(1600);
/// How long "Copy as shell script" reads "Copied".
const SCRIPT_COPIED_FEEDBACK: Duration = Duration::from_millis(1500);

/// What the Hub asks the app to do. The library's reads and changes are gxserver calls
/// (server/src/agents_hub/), so every client shows and changes the same thing.
#[derive(Clone, Debug)]
pub(crate) enum AgentsHubModalCommand {
    /// Call gxserver's `path` (`/api/...`) with `params`; the answer comes back through
    /// [`GpuiAgentsHubModalWindow::receive_rpc`] under the same `request_id`. The app fills in
    /// `/api/readAgentsHub`'s `projectPath` with the project the window is on.
    Rpc {
        path: String,
        params: Value,
        request_id: String,
        /// The other computer to ask; `None` for this one.
        machine_id: Option<String>,
    },
    /// Read what needs attention in the open project when it is on another computer; answered
    /// through [`GpuiAgentsHubModalWindow::receive_rpc`], `null` when it is on this one.
    ReadOtherComputer {
        request_id: String,
    },
    /// A new chat in the project at `project_path` with `draft` in its chat box, not sent.
    NewChat {
        machine_id: Option<String>,
        project_path: String,
        draft: String,
    },
    /// Reveal a file or open a folder in the OS file manager.
    OpenPath {
        path: String,
    },
    OpenInBuiltInEditor {
        file_path: String,
    },
    /// Settings › Connectors, where apps and MCP servers live.
    OpenConnectors,
    /// A toast in the app (what an action did, or why it failed).
    Toast {
        tone: &'static str,
        title: String,
        body: String,
    },
    /// A path went to the clipboard; the app plays the copy sound.
    Copied,
    /// The wrap toggle changed: the app remembers it for the Files view's editors too.
    SetWordWrap {
        wrap: bool,
    },
    RequestSyncReport,
    RequestSyncPlan {
        scope: String,
        seed_main_from: Option<String>,
        pointer_policy: Option<String>,
    },
    ApplySyncPlan {
        scope: String,
        groups: Vec<String>,
        seed_main_from: Option<String>,
        pointer_policy: Option<String>,
    },
    Close,
}

pub(crate) type AgentsHubModalHost = Rc<dyn Fn(AgentsHubModalCommand, &mut App)>;

/// What a gxserver call's answer does once it arrives.
pub(crate) type RpcReply = Box<
    dyn FnOnce(
        &mut GpuiAgentsHubModalWindow,
        Result<Value, String>,
        &mut Window,
        &mut Context<GpuiAgentsHubModalWindow>,
    ),
>;

pub(crate) struct AgentsHubModalConfig {
    pub(crate) palette: ModalPalette,
    pub(crate) initial_tab: AgentsHubTab,
    /// A skill whose page to open once the library arrives (the Session details panel's skill
    /// rows).
    pub(crate) initial_skill: Option<String>,
    /// That skill's SKILL.md, which finds it even when the skill calls itself something else.
    pub(crate) initial_skill_path: Option<String>,
    /// An Agent Sync agent (`claude-code`, `codex`…) whose card to show under Sharing between
    /// agents (Settings > Agents' Skills button).
    pub(crate) initial_agent: Option<String>,
    /// The remembered wrap choice the Files view shares (`ghostex.manage.wordWrap`).
    pub(crate) word_wrap: bool,
    /// Drawn inside the main window by the rail's Agents Hub takeover rather than in a window of
    /// its own: its shortcuts act only while it has focus, and nothing closes it on a click away.
    pub(crate) embedded: bool,
    /// The Settings window's backdrop the embedded Hub paints its panes with
    /// (`HubPalette::embedded_in_main_window`); `None` keeps the dialog palette.
    pub(crate) backdrop: Option<crate::app::helpers::SettingsBackdrop>,
}

/// The Agent Sync filter over the agent list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SyncFilter {
    Fix,
    Synced,
    All,
}

/// The open plan sheet: its scope, the groups a problem row chose before the plan arrived,
/// optional main.md seed source, pointer policy, and the groups the user switched since.
#[derive(Clone, Debug)]
pub(crate) struct SyncSheet {
    pub(crate) scope: String,
    pub(crate) preset: Option<Vec<String>>,
    pub(crate) enabled: Option<Vec<String>>,
    pub(crate) seed_main_from: Option<String>,
    pub(crate) pointer_policy: String,
}

/// The Agent Sync tab's own state. The React tab unmounted when another tab was chosen, so
/// everything but the answers from the app resets when the tab is left.
pub(crate) struct SyncTabState {
    pub(crate) report: Option<SyncReport>,
    pub(crate) plan: Option<SyncPlan>,
    pub(crate) apply_result: Option<SyncApplyResult>,
    pub(crate) requested: bool,
    pub(crate) selected_id: String,
    pub(crate) query: String,
    pub(crate) show_hidden: bool,
    pub(crate) filter: Option<SyncFilter>,
    pub(crate) open_profiles: HashSet<String>,
    pub(crate) part: Option<SyncPart>,
    pub(crate) tidy_lock: bool,
    pub(crate) open_fix: Option<String>,
    pub(crate) fix_all_agents: HashSet<String>,
    pub(crate) fix_all_paths: HashSet<String>,
    pub(crate) show_skills: bool,
    pub(crate) expanded_buckets: HashSet<&'static str>,
    pub(crate) sheet: Option<SyncSheet>,
    pub(crate) applying: bool,
    pub(crate) script_copied_at: Option<Instant>,
    pub(crate) expanded_plan_groups: HashSet<String>,
    pub(crate) list_scroll: ScrollHandle,
    pub(crate) detail_scroll: ScrollHandle,
    pub(crate) sheet_scroll: ScrollHandle,
}

impl SyncTabState {
    fn new() -> Self {
        Self {
            report: None,
            plan: None,
            apply_result: None,
            requested: false,
            selected_id: "all".to_string(),
            query: String::new(),
            show_hidden: false,
            filter: None,
            open_profiles: HashSet::new(),
            part: None,
            tidy_lock: false,
            open_fix: None,
            fix_all_agents: HashSet::new(),
            fix_all_paths: HashSet::new(),
            show_skills: false,
            expanded_buckets: HashSet::new(),
            sheet: None,
            applying: false,
            script_copied_at: None,
            expanded_plan_groups: HashSet::new(),
            list_scroll: ScrollHandle::new(),
            detail_scroll: ScrollHandle::new(),
            sheet_scroll: ScrollHandle::new(),
        }
    }

    /// What the tab forgets when it is left: everything but the reports.
    pub(crate) fn reset_view(&mut self) {
        let report = self.report.take();
        let plan = self.plan.take();
        let apply_result = self.apply_result.take();
        *self = Self::new();
        self.report = report;
        self.plan = plan;
        self.apply_result = apply_result;
    }

    /// The groups the sheet applies: the user's switches, else the row's preset, else the plan's defaults,
    /// filtered to groups that actually have operations in the loaded plan.
    pub(crate) fn enabled_groups(&self) -> Vec<String> {
        let Some(sheet) = self.sheet.as_ref() else {
            return Vec::new();
        };
        let raw = if let Some(enabled) = sheet.enabled.as_ref() {
            enabled.clone()
        } else if let Some(preset) = sheet.preset.as_ref() {
            preset.clone()
        } else {
            return default_plan_groups(self.sheet_plan());
        };
        match self.sheet_plan() {
            Some(plan) => raw
                .into_iter()
                .filter(|kind| plan.groups.iter().any(|group| group.kind == *kind))
                .collect(),
            None => raw,
        }
    }

    /// The plan, when it answers the open sheet's scope.
    pub(crate) fn sheet_plan(&self) -> Option<&SyncPlan> {
        let sheet = self.sheet.as_ref()?;
        self.plan.as_ref().filter(|plan| plan.scope == sheet.scope)
    }

    pub(crate) fn sheet_result(&self) -> Option<&SyncApplyResult> {
        let sheet = self.sheet.as_ref()?;
        self.apply_result
            .as_ref()
            .filter(|result| result.scope == sheet.scope)
    }
}

/// The editor showing the open file, and the text it was last loaded with or saved as.
pub(crate) struct HubEditor {
    pub(crate) state: gpui::Entity<EditorState>,
    pub(crate) path: String,
    pub(crate) saved: String,
    pub(crate) dirty: bool,
    _change: Subscription,
}

/// How far a view was scrolled when another opened over it, and what had the keyboard.
#[derive(Clone, Default)]
pub(crate) struct LeftAt {
    pub(crate) scroll: Point<Pixels>,
    pub(crate) focus: Option<FocusHandle>,
}

/// The file the editor view shows: gxserver's revision of it (a save names it, so a change made
/// on disk meanwhile is caught), and what was on disk when a save found it changed.
#[derive(Clone, Debug, Default)]
pub(crate) struct HubFileState {
    /// Which opening this is: two computers can hold a file at the same path, and a late answer
    /// for the one opened before must not land in this one.
    pub(crate) opening: u64,
    pub(crate) path: String,
    /// The other computer it is on; `None` for this one.
    pub(crate) place: Option<HubPlace>,
    pub(crate) revision: String,
    pub(crate) exists: bool,
    pub(crate) loading: bool,
    pub(crate) saving: bool,
    pub(crate) error: Option<String>,
    /// The disk's text and revision when a save found the file changed since it was opened.
    pub(crate) conflict: Option<(String, String)>,
}

/// A dialog drawn over the library, inside the Hub.
pub(crate) enum HubDialog {
    /// Claude skips AGENTS.md here: read both, or keep them separate.
    FixClaude(HubProblem),
    /// An agent's own copy next to the shared one: keep both, or give it the shared copy.
    Compare {
        skill: String,
        agent_id: String,
        answer: Option<HubCompare>,
        error: Option<String>,
    },
    /// Remove a skill (it goes to a backup folder).
    Remove(String),
    /// The editor has changes: leave without saving, or keep editing.
    Unsaved,
    Add(HubAddDialog),
}

/// Which step of Add skill shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AddStep {
    Search,
    Link,
    Write,
    Review,
}

pub(crate) struct HubAddDialog {
    pub(crate) step: AddStep,
    pub(crate) results: Vec<HubSearchResult>,
    /// The query `results` answer, and whether a search is on its way.
    pub(crate) searched: String,
    pub(crate) searching: bool,
    pub(crate) source: Option<Value>,
    pub(crate) preview: Option<HubPreview>,
    pub(crate) previewing: bool,
    /// Which of the preview's skills to add.
    pub(crate) chosen: usize,
    pub(crate) for_project: bool,
    pub(crate) adding: bool,
    pub(crate) error: Option<String>,
}

impl HubAddDialog {
    /// Every project unless the person picks this one (the mockup's default, decisions.md).
    pub(crate) fn new() -> Self {
        Self {
            step: AddStep::Search,
            results: Vec::new(),
            searched: String::new(),
            searching: false,
            source: None,
            preview: None,
            previewing: false,
            chosen: 0,
            for_project: false,
            adding: false,
            error: None,
        }
    }
}

/// The Hub's text fields besides the editor.
pub(crate) struct HubInputs {
    /// The search over everything the Hub holds, on Home and over a part's list.
    pub(crate) search: gpui::Entity<InputState>,
    /// Add skill: the skills.sh search, a GitHub link, and a new skill's name and description.
    pub(crate) add_query: gpui::Entity<InputState>,
    pub(crate) add_link: gpui::Entity<InputState>,
    pub(crate) new_name: gpui::Entity<InputState>,
    pub(crate) new_description: gpui::Entity<InputState>,
}

pub(crate) struct GpuiAgentsHubModalWindow {
    pub(crate) host: AgentsHubModalHost,
    pub(crate) hp: HubPalette,
    /// Drawn in the main window by the rail's takeover (`AgentsHubModalConfig::embedded`).
    embedded: bool,
    pub(crate) focus_handle: FocusHandle,
    /// The views: Home at the bottom, the one shown on top.
    pub(crate) views: Vec<HubView>,
    /// Where each view under the shown one was left, for Back.
    pub(crate) left_at: Vec<LeftAt>,
    /// Where the person was going when an edited file asked about its changes; `None` for Back.
    pub(crate) leaving_for: Option<(HubView, Option<HubView>)>,
    pub(crate) columns: Columns,
    /// The rows Back can give the keyboard to again, by their id.
    pub(crate) row_focus: RefCell<HashMap<SharedString, FocusHandle>>,
    pub(crate) follows_focus: FollowsFocus,
    pub(crate) library: Option<HubAnswer>,
    pub(crate) library_error: Option<String>,
    /// Rules files cut short in the open project, when that is on another computer.
    pub(crate) elsewhere: Vec<HubProblem>,
    pub(crate) loading: bool,
    pub(crate) skill_detail: Option<HubSkillDetail>,
    pub(crate) file: Option<HubFileState>,
    /// The built-in skill being read.
    pub(crate) reading: Option<HubReading>,
    pub(crate) dialog: Option<HubDialog>,
    /// Actions waiting on gxserver, by key, so their buttons show busy and a second click waits.
    pub(crate) busy: HashSet<String>,
    /// Home shows every skill rather than the first few.
    pub(crate) all_skills_open: bool,
    /// Settings files: the files agents keep for themselves are unfolded.
    pub(crate) internal_files_open: bool,
    /// The skill whose page to open when the library arrives, and its SKILL.md.
    pending_skill: Option<(String, Option<String>)>,
    /// The Agent Sync agent to select when the next scan arrives (`AgentsHubModalConfig::initial_agent`).
    pending_agent: Option<String>,
    pub(crate) inputs: HubInputs,
    pub(crate) query: String,
    pub(crate) page_scroll: ScrollHandle,
    pub(crate) editor: Option<HubEditor>,
    pub(crate) word_wrap: bool,
    pub(crate) copied_at: Option<Instant>,
    request_counter: u64,
    pub(crate) file_openings: u64,
    rpc_replies: HashMap<String, RpcReply>,
    pub(crate) sync: SyncTabState,
    pub(crate) sync_search: gpui::Entity<InputState>,
    _subscriptions: Vec<Subscription>,
}

fn new_input(
    placeholder: &str,
    muted: gpui::Hsla,
    window: &mut Window,
    cx: &mut Context<GpuiAgentsHubModalWindow>,
) -> gpui::Entity<InputState> {
    let placeholder = placeholder.to_string();
    cx.new(|cx| {
        let mut input = InputState::new(window, cx).placeholder(placeholder);
        input.set_placeholder_color(Some(muted));
        input
    })
}

impl GpuiAgentsHubModalWindow {
    pub(crate) fn new(
        config: AgentsHubModalConfig,
        host: AgentsHubModalHost,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let hp = HubPalette::resolve(config.palette);
        let hp = if config.embedded {
            hp.embedded_in_main_window(config.backdrop)
        } else {
            hp
        };
        let muted = hsla(hp.muted);
        let inputs = HubInputs {
            search: new_input("Search everything here", muted, window, cx),
            add_query: new_input("Search skills.sh", muted, window, cx),
            add_link: new_input("https://github.com/owner/repo", muted, window, cx),
            new_name: new_input("my-skill", muted, window, cx),
            new_description: new_input(
                "What it does and when an agent should use it",
                muted,
                window,
                cx,
            ),
        };
        let sync_search = new_input("Search agents", muted, window, cx);
        let search_change = cx.subscribe_in(
            &inputs.search,
            window,
            |this: &mut Self, input, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::Change) {
                    this.query = input.read(cx).value().to_string();
                    cx.notify();
                }
            },
        );
        let add_query_change = cx.subscribe_in(
            &inputs.add_query,
            window,
            |this: &mut Self, input, event: &InputEvent, _window, cx| match event {
                InputEvent::Change => {
                    let query = input.read(cx).value().to_string();
                    this.search_skills_soon(query, cx);
                }
                InputEvent::PressEnter { .. } => {
                    let query = input.read(cx).value().to_string();
                    this.search_skills(query, cx);
                }
                _ => {}
            },
        );
        let add_link_enter = cx.subscribe_in(
            &inputs.add_link,
            window,
            |this: &mut Self, _input, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.preview_link(cx);
                }
            },
        );
        let sync_search_change = cx.subscribe_in(
            &sync_search,
            window,
            |this: &mut Self, input, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::Change) {
                    this.sync.query = input.read(cx).value().to_string();
                    cx.notify();
                }
            },
        );
        /*
        CDXC:AgentLauncher 2026-12-21 WHY:
        Cmd/Ctrl+S saves the open file from anywhere in the Hub, taken before the editor sees it, the way the tabbed Hub's Cmd+1..5 and Cmd+S were (the tabs are gone with design A, so only Save is left).
        */
        let window_id: WindowId = window.window_handle().window_id();
        let view = cx.weak_entity();
        let embedded = config.embedded;
        let keys = cx.intercept_keystrokes(move |event, window, cx| {
            if window.window_handle().window_id() != window_id {
                return;
            }
            // A field's right-click menu over this window owns Escape, the arrows and Return
            // (window/text_field_menu.rs).
            if crate::app::window::text_field_menu::takes_keystroke(&event.keystroke) {
                return;
            }
            let handled = view
                .update(cx, |this, cx| {
                    // In the main window (the rail's takeover) the Hub shares the window with
                    // everything else, so its shortcuts are its own only while it has focus.
                    if embedded && !this.focus_handle.contains_focused(window, cx) {
                        return false;
                    }
                    this.handle_shortcut(&event.keystroke, window, cx)
                })
                .unwrap_or(false);
            if handled {
                cx.stop_propagation();
            }
        });
        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);
        let mut views = vec![HubView::Home];
        if config.initial_agent.is_some() {
            views.push(HubView::Sharing);
        } else {
            let first = config.initial_tab.view();
            if first != HubView::Home {
                views.push(first);
            }
        }
        let left_at = vec![LeftAt::default(); views.len() - 1];
        let mut this = Self {
            host,
            hp,
            embedded,
            focus_handle,
            views,
            left_at,
            leaving_for: None,
            columns: Columns::default(),
            row_focus: RefCell::default(),
            follows_focus: FollowsFocus::default(),
            library: None,
            library_error: None,
            elsewhere: Vec::new(),
            loading: false,
            skill_detail: None,
            file: None,
            reading: None,
            dialog: None,
            busy: HashSet::new(),
            all_skills_open: false,
            internal_files_open: false,
            pending_skill: config
                .initial_skill
                .map(|skill| (skill, config.initial_skill_path)),
            pending_agent: config.initial_agent,
            inputs,
            query: String::new(),
            page_scroll: ScrollHandle::new(),
            editor: None,
            word_wrap: config.word_wrap,
            copied_at: None,
            request_counter: 0,
            file_openings: 0,
            rpc_replies: HashMap::new(),
            sync: SyncTabState::new(),
            sync_search,
            _subscriptions: vec![
                search_change,
                add_query_change,
                add_link_enter,
                sync_search_change,
                keys,
            ],
        };
        // A window of its own closes on a click away; in the main window there is nothing to
        // click away to, so the takeover's own ways out (its rail icon, the sidebar, a session)
        // close it instead.
        if !embedded {
            this._subscriptions
                .extend(super::super::popup_dismissal::close_app_modal_on_click_away(window, cx));
        }
        // The library is read on each open, so it reflects this computer's files right now.
        this.reload(cx);
        this.request_sync_report_if_needed(cx);
        this
    }

    pub(crate) fn send(&self, command: AgentsHubModalCommand, cx: &mut App) {
        (self.host)(command, cx);
    }

    /// Calls gxserver's `path` with `params`; `reply` runs with its answer.
    pub(crate) fn rpc(
        &mut self,
        path: &str,
        params: Value,
        reply: impl FnOnce(&mut Self, Result<Value, String>, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        self.rpc_at(None, path, params, reply, cx);
    }

    /// [`Self::rpc`] on the computer `place` names.
    pub(crate) fn rpc_at(
        &mut self,
        place: Option<&HubPlace>,
        path: &str,
        params: Value,
        reply: impl FnOnce(&mut Self, Result<Value, String>, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let request_id = self.expect_answer(reply);
        self.send(
            AgentsHubModalCommand::Rpc {
                path: path.to_string(),
                params,
                request_id,
                machine_id: place.map(|place| place.machine_id.clone()),
            },
            cx,
        );
    }

    fn expect_answer(
        &mut self,
        reply: impl FnOnce(&mut Self, Result<Value, String>, &mut Window, &mut Context<Self>) + 'static,
    ) -> String {
        self.request_counter += 1;
        let request_id = format!("agents-hub-rpc-{}", self.request_counter);
        self.rpc_replies.insert(request_id.clone(), Box::new(reply));
        request_id
    }

    /// A gxserver call's answer, from the app.
    pub(crate) fn receive_rpc(
        &mut self,
        request_id: &str,
        result: Result<Value, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(reply) = self.rpc_replies.remove(request_id) {
            reply(self, result, window, cx);
        }
        cx.notify();
    }

    pub(crate) fn toast(&self, tone: &'static str, title: &str, body: &str, cx: &mut App) {
        self.send(
            AgentsHubModalCommand::Toast {
                tone,
                title: title.to_string(),
                body: body.to_string(),
            },
            cx,
        );
    }

    pub(crate) fn current_view(&self) -> &HubView {
        self.views.last().unwrap_or(&HubView::Home)
    }

    /// The project the library answered for: follow-up calls name it, so a save checks against
    /// the same list the page shows.
    pub(crate) fn project_path(&self) -> Option<String> {
        self.library
            .as_ref()
            .and_then(|library| library.project.as_ref())
            .map(|project| project.path.clone())
    }

    /// `params` with the library's project added.
    pub(crate) fn with_project(&self, mut params: Value) -> Value {
        if let (Some(project), Some(map)) = (self.project_path(), params.as_object_mut()) {
            map.insert("projectPath".into(), Value::String(project));
        }
        params
    }

    /// `params` with `place`'s project added, or the library's own.
    pub(crate) fn with_project_at(&self, place: Option<&HubPlace>, mut params: Value) -> Value {
        match (place, params.as_object_mut()) {
            (Some(place), Some(map)) => {
                map.insert(
                    "projectPath".into(),
                    Value::String(place.project_path.clone()),
                );
                params
            }
            _ => self.with_project(params),
        }
    }

    /// The open project's rules files when it is on another computer. That computer's own Hub
    /// finds them; the page doesn't wait for it, and says nothing when it can't be asked.
    fn read_other_computer(&mut self, cx: &mut Context<Self>) {
        let request_id = self.expect_answer(|this, result, _window, _cx| {
            let answer = result
                .ok()
                .and_then(|value| serde_json::from_value::<HubElsewhere>(value).ok())
                .unwrap_or_default();
            this.elsewhere = answer
                .attention
                .into_iter()
                .filter(|problem| problem.rules_file.is_some())
                .map(|problem| HubProblem {
                    place: Some(answer.place.clone()),
                    ..problem
                })
                .collect();
        });
        self.send(AgentsHubModalCommand::ReadOtherComputer { request_id }, cx);
    }

    /// Reads the library again; the page keeps showing the last answer meanwhile.
    pub(crate) fn reload(&mut self, cx: &mut Context<Self>) {
        self.loading = true;
        self.rpc(
            "/api/readAgentsHub",
            serde_json::json!({}),
            |this, result, window, cx| {
                this.loading = false;
                match result.and_then(|value| {
                    serde_json::from_value::<HubAnswer>(value).map_err(|error| error.to_string())
                }) {
                    Ok(answer) => {
                        this.library = Some(answer);
                        this.library_error = None;
                        this.open_pending_skill(window, cx);
                        this.pick_first(window, cx);
                    }
                    Err(error) => this.library_error = Some(error),
                }
            },
            cx,
        );
        self.read_other_computer(cx);
        cx.notify();
    }

    /// A Hub opened on one skill lands on its page once the library knows it.
    fn open_pending_skill(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((name, path)) = self.pending_skill.take() else {
            return;
        };
        let Some(library) = self.library.as_ref() else {
            return;
        };
        let by_path = path.as_deref().and_then(|path| {
            library.skills.iter().find(|skill| {
                skill.skill_file == path || skill.agents.iter().any(|row| row.skill_file == path)
            })
        });
        let found = by_path
            .or_else(|| library.skill(&name))
            .map(|skill| skill.name.clone());
        // A skill an agent brought with it isn't in the library: its reading page opens instead.
        let built_in = path
            .as_deref()
            .filter(|_| by_path.is_none())
            .and_then(|path| library.built_in_at(path));
        if let Some(target) = built_in {
            self.open_view(HubView::BuiltInSkill(target), window, cx);
        } else if let Some(name) = found {
            self.open_view(HubView::Skill(name), window, cx);
        }
    }

    // ---- answers from the app -------------------------------------------------------------

    pub(crate) fn receive_sync_report(&mut self, report: SyncReport, cx: &mut Context<Self>) {
        self.sync.report = Some(report);
        self.sync.plan = None;
        self.select_pending_sync_agent();
        self.ensure_sync_filter();
        cx.notify();
    }

    /// Opened from an agent's Skills button: its card shows with its skill list open, and the
    /// list shows every agent so its row is there to see. An agent the scan doesn't have leaves
    /// the Overview.
    fn select_pending_sync_agent(&mut self) {
        let Some(id) = self.pending_agent.take() else {
            return;
        };
        let Some(report) = self.sync.report.as_ref() else {
            self.pending_agent = Some(id);
            return;
        };
        if report.agent(&id).is_none() {
            return;
        }
        if let Some((parent, _)) = id.split_once(':') {
            self.sync.open_profiles.insert(parent.to_string());
        }
        self.sync.filter = Some(SyncFilter::All);
        self.sync.show_skills = true;
        self.sync.selected_id = id;
    }

    /// The agent list starts on "To fix" when anything needs fixing and on "All" otherwise, decided
    /// once when the list first shows a report, like the React list's initial state.
    pub(crate) fn ensure_sync_filter(&mut self) {
        if self.sync.filter.is_some() {
            return;
        }
        let Some(report) = self.sync.report.as_ref() else {
            return;
        };
        let needs_fixing = report
            .agents
            .iter()
            .any(|agent| agent.status == "attention");
        self.sync.filter = Some(if needs_fixing {
            SyncFilter::Fix
        } else {
            SyncFilter::All
        });
    }

    pub(crate) fn receive_sync_plan(&mut self, plan: SyncPlan, cx: &mut Context<Self>) {
        self.sync.plan = Some(plan);
        self.sync.apply_result = None;
        cx.notify();
    }

    pub(crate) fn receive_sync_apply_result(
        &mut self,
        result: SyncApplyResult,
        cx: &mut Context<Self>,
    ) {
        self.sync.apply_result = Some(result);
        self.sync.applying = false;
        cx.notify();
    }

    // ---- the editor ---------------------------------------------------------------------------

    /// Puts the caret on `line` (from 1), near the top of the editor.
    pub(crate) fn show_editor_line(
        &mut self,
        line: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self.editor.as_ref().map(|editor| editor.state.clone()) else {
            return;
        };
        // Past the wanted line first: the editor scrolls no further than it must, so coming back
        // up leaves the line at the top instead of at the bottom edge.
        state.update(cx, |state, cx| {
            let last = state.value().lines().count().saturating_sub(1);
            state.set_cursor_position(editor_line(last), window, cx);
        });
        come_back_to_line(state, line.saturating_sub(1), 30, window, cx);
    }

    /// Shows `content` for `path` in the editor and makes it the saved text.
    pub(crate) fn set_editor_text(
        &mut self,
        path: &str,
        content: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        crate::app::native_docs::grammars::register();
        let language = editor_language_for_path(path);
        if let Some(editor) = self.editor.as_mut() {
            if editor.path != path {
                editor.state.update(cx, |state, cx| {
                    state.set_highlighter(language, cx);
                });
            }
            if editor.state.read(cx).value().as_ref() != content {
                let text = content.clone();
                editor
                    .state
                    .update(cx, |state, cx| state.set_value(text, window, cx));
            }
            editor.path = path.to_string();
            editor.saved = content;
            editor.dirty = false;
            return;
        }
        let state = new_editor_state(language, &content, self.word_wrap, window, cx);
        let change = cx.subscribe_in(
            &state,
            window,
            |this: &mut Self, input, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::Change)
                    && let Some(editor) = this.editor.as_mut()
                {
                    let dirty = input.read(cx).value().as_ref() != editor.saved;
                    if dirty != editor.dirty {
                        editor.dirty = dirty;
                        cx.notify();
                    }
                }
            },
        );
        self.editor = Some(HubEditor {
            state,
            path: path.to_string(),
            saved: content,
            dirty: false,
            _change: change,
        });
    }

    /// The open file has edits not saved yet.
    pub(crate) fn editor_dirty(&self) -> bool {
        matches!(self.current_view(), HubView::File(_))
            && self.editor.as_ref().is_some_and(|editor| editor.dirty)
    }

    /// CDXC:AgentLauncher 2026-08-24 (round 3):
    /// The open file's full path is what users most often want out of the Hub (to paste into a prompt or a terminal), so Copy path copies it and confirms with a check for a moment.
    pub(crate) fn copy_path(&mut self, path: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(path));
        self.send(AgentsHubModalCommand::Copied, cx);
        self.copied_at = Some(Instant::now());
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COPIED_FEEDBACK).await;
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
        cx.notify();
    }

    /// The editor's wrap toggle: the open editor follows it and the app remembers it.
    pub(crate) fn toggle_word_wrap(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let wrap = !self.word_wrap;
        self.word_wrap = wrap;
        if let Some(editor) = self.editor.as_ref() {
            editor
                .state
                .update(cx, |state, cx| state.set_soft_wrap(wrap, window, cx));
        }
        self.send(AgentsHubModalCommand::SetWordWrap { wrap }, cx);
        cx.notify();
    }

    pub(crate) fn path_copied(&self) -> bool {
        self.copied_at
            .is_some_and(|at| at.elapsed() < COPIED_FEEDBACK)
    }

    // ---- Agent Sync ---------------------------------------------------------------------

    pub(crate) fn request_sync_report_if_needed(&mut self, cx: &mut Context<Self>) {
        if *self.current_view() != HubView::Sharing
            || self.sync.report.is_some()
            || self.sync.requested
        {
            return;
        }
        self.sync.requested = true;
        self.send(AgentsHubModalCommand::RequestSyncReport, cx);
    }

    pub(crate) fn refresh_sync_report(&mut self, cx: &mut Context<Self>) {
        self.send(AgentsHubModalCommand::RequestSyncReport, cx);
    }

    /// Scan again after a failed scan: the panes say Scanning agents… until the new report.
    pub(crate) fn rescan_sync_report(&mut self, cx: &mut Context<Self>) {
        self.sync.report = None;
        self.sync.requested = true;
        self.refresh_sync_report(cx);
        cx.notify();
    }

    pub(crate) fn select_sync_agent(&mut self, id: String, cx: &mut Context<Self>) {
        if id == "all" {
            // The per-agent pane unmounts on the overview, which forgets its disclosures.
            self.sync.show_skills = false;
            self.sync.expanded_buckets.clear();
        }
        self.sync.selected_id = id;
        cx.notify();
    }

    pub(crate) fn open_sync_plan(
        &mut self,
        scope: String,
        preset: Option<Vec<String>>,
        cx: &mut Context<Self>,
    ) {
        self.open_sync_plan_with_seed(scope, preset, None, cx);
    }

    pub(crate) fn open_sync_plan_with_seed(
        &mut self,
        scope: String,
        preset: Option<Vec<String>>,
        seed_main_from: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let pointer_policy = "replace".to_string();
        self.sync.sheet = Some(SyncSheet {
            scope: scope.clone(),
            preset,
            enabled: None,
            seed_main_from: seed_main_from.clone(),
            pointer_policy: pointer_policy.clone(),
        });
        self.sync.expanded_plan_groups.clear();
        self.sync.script_copied_at = None;
        // A sheet opened again must not show the last run's result while its plan loads.
        self.sync.apply_result = None;
        self.send(
            AgentsHubModalCommand::RequestSyncPlan {
                scope,
                seed_main_from,
                pointer_policy: Some(pointer_policy),
            },
            cx,
        );
        cx.notify();
    }

    pub(crate) fn set_sync_seed_source(
        &mut self,
        seed_main_from: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(sheet) = self.sync.sheet.as_mut() else {
            return;
        };
        sheet.seed_main_from = seed_main_from.clone();
        // Reset explicit group overrides so the newly seeded group + pointerFiles turn on cleanly.
        sheet.enabled = None;
        if seed_main_from.is_some() {
            if let Some(preset) = sheet.preset.as_mut() {
                if !preset.iter().any(|g| g == "seedMainMd") {
                    preset.insert(0, "seedMainMd".to_string());
                }
            }
        }
        let scope = sheet.scope.clone();
        let pointer_policy = sheet.pointer_policy.clone();
        self.sync.apply_result = None;
        self.send(
            AgentsHubModalCommand::RequestSyncPlan {
                scope,
                seed_main_from,
                pointer_policy: Some(pointer_policy),
            },
            cx,
        );
        cx.notify();
    }

    pub(crate) fn set_sync_pointer_policy(&mut self, policy: String, cx: &mut Context<Self>) {
        let Some(sheet) = self.sync.sheet.as_mut() else {
            return;
        };
        if sheet.pointer_policy == policy {
            return;
        }
        sheet.pointer_policy = policy.clone();
        let scope = sheet.scope.clone();
        let seed_main_from = sheet.seed_main_from.clone();
        self.sync.apply_result = None;
        self.send(
            AgentsHubModalCommand::RequestSyncPlan {
                scope,
                seed_main_from,
                pointer_policy: Some(policy),
            },
            cx,
        );
        cx.notify();
    }

    pub(crate) fn close_sync_sheet(&mut self, cx: &mut Context<Self>) {
        self.sync.sheet = None;
        self.sync.applying = false;
        cx.notify();
    }

    pub(crate) fn finish_sync_sheet(&mut self, cx: &mut Context<Self>) {
        self.close_sync_sheet(cx);
        self.refresh_sync_report(cx);
    }

    pub(crate) fn toggle_sync_plan_group(&mut self, kind: String, cx: &mut Context<Self>) {
        let main_md_ready = self
            .sync
            .report
            .as_ref()
            .is_some_and(|report| report.source.main_md_ready());
        let has_seed_group = self
            .sync
            .sheet_plan()
            .is_some_and(|plan| plan.groups.iter().any(|group| group.kind == "seedMainMd"));
        let mut enabled = self.sync.enabled_groups();
        if let Some(index) = enabled.iter().position(|group| *group == kind) {
            enabled.remove(index);
            // Switching off seedMainMd while main.md is missing/empty must also turn off pointerFiles.
            if kind == "seedMainMd" && !main_md_ready {
                enabled.retain(|group| group != "pointerFiles");
            }
        } else {
            enabled.push(kind.clone());
            // Turning on pointerFiles while main.md is missing/empty turns on seedMainMd when available.
            if kind == "pointerFiles"
                && !main_md_ready
                && has_seed_group
                && !enabled.iter().any(|group| group == "seedMainMd")
            {
                enabled.insert(0, "seedMainMd".to_string());
            }
        }
        if let Some(sheet) = self.sync.sheet.as_mut() {
            sheet.enabled = Some(enabled);
        }
        cx.notify();
    }

    pub(crate) fn apply_sync_plan(&mut self, cx: &mut Context<Self>) {
        let Some(sheet) = self.sync.sheet.as_ref() else {
            return;
        };
        let scope = sheet.scope.clone();
        let seed_main_from = sheet.seed_main_from.clone();
        let pointer_policy = Some(sheet.pointer_policy.clone());
        let groups = self.sync.enabled_groups();
        self.sync.applying = true;
        self.send(
            AgentsHubModalCommand::ApplySyncPlan {
                scope,
                groups,
                seed_main_from,
                pointer_policy,
            },
            cx,
        );
        cx.notify();
    }

    pub(crate) fn copy_sync_script(&mut self, cx: &mut Context<Self>) {
        let Some(plan) = self.sync.sheet_plan() else {
            return;
        };
        let script = plan_to_shell_script(plan, &self.sync.enabled_groups());
        cx.write_to_clipboard(ClipboardItem::new_string(script));
        self.send(AgentsHubModalCommand::Copied, cx);
        self.sync.script_copied_at = Some(Instant::now());
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SCRIPT_COPIED_FEEDBACK).await;
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn sync_script_copied(&self) -> bool {
        self.sync
            .script_copied_at
            .is_some_and(|at| at.elapsed() < SCRIPT_COPIED_FEEDBACK)
    }

    // ---- keyboard -----------------------------------------------------------------------

    fn handle_shortcut(
        &mut self,
        keystroke: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let modifiers = keystroke.modifiers;
        if !modifiers.secondary(cx) || modifiers.shift || modifiers.alt {
            return false;
        }
        if keystroke.key == "s" && matches!(self.current_view(), HubView::File(_)) {
            self.save_file(window, cx);
            return true;
        }
        false
    }

    /// Escape closes a dialog, then goes back a view, then closes the Hub.
    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key != "escape" {
            if self.walk_columns(event, window, cx) {
                cx.stop_propagation();
            }
            return;
        }
        cx.stop_propagation();
        if self.dialog.is_some() {
            self.close_dialog(cx);
        } else if self.sync.sheet.is_some() {
            self.close_sync_sheet(cx);
        } else if self.views.len() > 1 {
            self.go_back(window, cx);
        } else {
            self.send(AgentsHubModalCommand::Close, cx);
        }
    }

    // ---- preview hooks ------------------------------------------------------------------
    // Used by src/bin/native_modal_demo/agents_hub.rs only.

    /// Preview-only: type `query` into Home's search.
    #[allow(dead_code)]
    pub(crate) fn preview_search(
        &mut self,
        query: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let query = query.to_string();
        self.inputs
            .search
            .update(cx, |input, cx| input.set_value(query.clone(), window, cx));
        self.query = query;
        cx.notify();
    }

    /// Preview-only: type `query` into Add skill's search and search at once.
    #[allow(dead_code)]
    pub(crate) fn preview_add_search(
        &mut self,
        query: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let query = query.to_string();
        self.inputs
            .add_query
            .update(cx, |input, cx| input.set_value(query.clone(), window, cx));
        self.search_skills(query, cx);
    }

    /// Preview-only: put `text` at the start of the open file, as typing would.
    #[allow(dead_code)]
    pub(crate) fn preview_type_in_editor(
        &mut self,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        let value = format!("{text}{}", editor.state.read(cx).value());
        editor.dirty = value != editor.saved;
        editor
            .state
            .update(cx, |state, cx| state.set_value(value, window, cx));
        cx.notify();
    }

    /// Preview-only: pretend the user chose a sync agent, a filter, a fix row, a group, a search
    /// or an edit.
    #[allow(dead_code)]
    pub(crate) fn preview_select_sync_agent(&mut self, id: &str, cx: &mut Context<Self>) {
        self.select_sync_agent(id.to_string(), cx);
    }

    #[allow(dead_code)]
    pub(crate) fn preview_sync_filter_all_with_profiles(
        &mut self,
        id: &str,
        cx: &mut Context<Self>,
    ) {
        self.sync.filter = Some(SyncFilter::All);
        self.sync.open_profiles.insert(id.to_string());
        cx.notify();
    }

    #[allow(dead_code)]
    pub(crate) fn preview_open_fix(&mut self, kind: &str, cx: &mut Context<Self>) {
        self.sync.open_fix = Some(kind.to_string());
        cx.notify();
    }
}

impl gpui::Focusable for GpuiAgentsHubModalWindow {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for GpuiAgentsHubModalWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let hp = self.hp;
        let content = self.render_view(window, cx);
        let dialog = self.render_dialog(window, cx);
        use gpui::prelude::FluentBuilder as _;
        div()
            .id("agents-hub-root")
            .key_context("AgentsHub")
            .track_focus(&self.focus_handle)
            .size_full()
            // In the main window the work area column already paints the page under it, as it
            // does under the chat.
            .when(!self.embedded, |root| root.bg(hsla(hp.page)))
            .font_family(super::super::native_modal_kit::MODAL_UI_FONT)
            .text_size(px(14.0))
            .line_height(px(20.0))
            .text_color(hsla(hp.foreground))
            .on_key_down(cx.listener(Self::on_key_down))
            .when(!self.embedded, |root| root.p(px(4.0)))
            .child(
                // `.agents-hub-dialog`: the dialog 4px inside the window, a hairline edge and
                // 12px corners. In the main window the work area pane's own border is that edge,
                // so the dialog draws none (a second frame doubled every side).
                v_flex()
                    .relative()
                    .size_full()
                    .when(!self.embedded, |dialog| {
                        dialog
                            .rounded(px(12.0))
                            .border_1()
                            .border_color(hsla(hp.line))
                    })
                    .p(px(8.0))
                    .overflow_hidden()
                    .child(div().flex_1().min_h_0().w_full().flex().child(content))
                    .children(dialog),
            )
    }
}

impl super::super::native_modal_kit::ModalCornerClose for GpuiAgentsHubModalWindow {
    fn close_from_corner(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.send(AgentsHubModalCommand::Close, cx);
    }

    /// An edited file not saved yet, an open dialog, a sync plan waiting for its answer or a sync
    /// being applied keep the Hub open on a click away.
    fn keeps_open_on_click_away(&self, _window: &Window, _cx: &App) -> bool {
        self.editor_dirty()
            || self.dialog.is_some()
            || self.sync.sheet.is_some()
            || self.sync.applying
    }
}

fn editor_line(line: usize) -> gpui_component::input::Position {
    gpui_component::input::Position::new(u32::try_from(line).unwrap_or(u32::MAX), 0)
}

/// Moves the caret up to `line` once the editor has drawn itself scrolled down; a new editor
/// needs a frame or two for that, and one whose text all fits never scrolls (`frames` ends that).
fn come_back_to_line(
    state: gpui::Entity<EditorState>,
    line: usize,
    frames: usize,
    window: &mut Window,
    cx: &mut Context<GpuiAgentsHubModalWindow>,
) {
    cx.on_next_frame(window, move |_, window, cx| {
        if frames > 0 && state.read(cx).scroll_offset().y >= px(0.0) {
            come_back_to_line(state, line, frames - 1, window, cx);
            return;
        }
        state.update(cx, |state, cx| {
            state.set_cursor_position(editor_line(line), window, cx);
        });
    });
}
