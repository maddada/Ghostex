//! The tray's project chip and machine chip and what they open: a search over every project on
//! every machine, one row per repository, and the list of the machines that have the draft's
//! project. The rows are gx-core's (`unified_sidebar/choices.rs`); picking moves the draft
//! (`gx_store/unified_new_session.rs`). The same card lists the tray's long lists, the base
//! branches and the existing worktrees, from gx-chat-core's menu rows (`DraftListKind`). The phone draws the same choice in
//! `apps/mobile/app/src/chat/native/composer/ProjectPickerSheet.tsx` and `MachinePickerSheet.tsx`.
//!
//! CDXC:Worktrees 2026-11-03 DECISION:
//! User (Q1186 "split", after Q1167 "i want to go towards not separating projects by machines"): the tray picks the project and the machine with two chips. The project chip reads the project's name and opens a search of projects only (Recent first, then A to Z, "No sessions" on a project without one), with no machine chips on its rows; a pick moves the draft to that project on the machine it starts on (the last one used for it). The machine chip beside it reads the draft's machine and lists the machines that have the project, a machine that isn't connected dimmed; it shows while the project is on more than one machine or the draft is on another computer. Both open on the draft's own place, so Escape leaves things as they were. This supersedes Q848's machine chips on every row of the search (CDXC:Worktrees 2026-10-31, Q847 "we need to add picking the project and machine in the bar").

use super::{appearance::ChatAppearance, option_menu, reply_popover, state::NativeChatView};
use crate::app::native_chat::cursor::ChatCursor as _;
use crate::app::window::native_modal_kit::ComputerGlyph;
use ghostex_gx_core::unified_sidebar::{
    ProjectPickerRow, UnifiedChoiceMachine, UnifiedChoiceWorktree, UnifiedProjectChoice,
    add_listed_worktrees, project_picker_row_of, project_picker_rows,
};
use gpui::Focusable as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AppContext as _, Bounds, Context, Entity, FocusHandle, InteractiveElement as _,
    IntoElement, ParentElement as _, Pixels, Point, Render, ScrollHandle,
    StatefulInteractiveElement as _, Styled as _, Subscription, WeakEntity, Window, WindowBounds,
    WindowOptions, div, px, size, svg,
};
use gpui_component::Root;
use gpui_component::input::{Input, InputEvent, InputState};
use serde_json::Value;
use std::time::Duration;
// `web_time`, because the web build has no `std::time::Instant` (it panics in wasm).
use web_time::Instant;

/// The card's narrowest and widest, before the chat's zoom: between them it is as wide as its
/// longest row needs.
const CARD_MIN_WIDTH: f32 = 260.0;
const CARD_MAX_WIDTH: f32 = 380.0;
/// The search row, a list row, the list's padding and its tallest height (ten rows, the rest
/// scroll inside it), before the zoom.
const SEARCH_HEIGHT: f32 = 34.0;
const ROW_HEIGHT: f32 = 30.0;
const LIST_PADDING: f32 = 4.0;
const MAX_ROWS: f32 = 10.0;
const LIST_MAX_HEIGHT: f32 = ROW_HEIGHT * MAX_ROWS + LIST_PADDING * 2.0;
/// A row's own padding, the gap before its detail and its tick, before the zoom.
const ROW_PADDING: f32 = 8.0;
const ROW_GAP: f32 = 8.0;
const TICK: f32 = 13.0;
const TEXT: f32 = 13.0;
const DETAIL_TEXT: f32 = 11.5;
const CARD_RADIUS: f32 = 10.0;
/// A worktree row sits under its project's row, this much further in, before the zoom.
const WORKTREE_INDENT: f32 = 16.0;
/// The gap between the card and the chip it opens from.
const CHIP_GAP: f32 = 6.0;
/// A press on the chip that closed the open card (it took key status from it) is the chip's own
/// toggle: its click, a moment later, must not open it again.
const CHIP_PRESS: Duration = Duration::from_millis(400);

/*
CDXC:Worktrees 2026-10-31 DECISION:
User: the tray must not let the chat show through (AGENTS.md: anything floating over content uses the
heavily blurred tooltip background, never a faint fill). The search was drawn inside the chat window
with the composer's wash, which window glass makes nearly clear, so the transcript read through it.
GPUI blurs only behind a whole window, so the search is now a small child window of its own, opened
above the chip like the Reply popover (reply_popover.rs): frosted menu material (`menu_surface`, the
window blurred) under glass, the solid menu tone without glass. Its field types directly in that
window, so the main window no longer routes keys to it.
*/
/// The search's window while it is open, and when a key loss closed it.
#[derive(Default)]
pub(crate) struct DraftProjectPicker {
    handle: Option<gpui::WindowHandle<Root>>,
    closed_at: Option<Instant>,
}

/// The search card in its window.
struct ProjectPickerCard {
    chat: WeakEntity<NativeChatView>,
    choices: Vec<UnifiedProjectChoice>,
    /// The machine chip's list: the draft's project, whose machines are the rows.
    machines_of: Option<UnifiedProjectChoice>,
    /// The base branch or worktree list: the tray's own rows in place of the projects.
    list: Option<(DraftListKind, Vec<Value>)>,
    input: Entity<InputState>,
    query: String,
    highlighted: usize,
    scroll: ScrollHandle,
    focus: FocusHandle,
    appearance: ChatAppearance,
    closed: bool,
    was_active: bool,
    /// True until the press on the chip that opened it has aged out.
    settling: bool,
    rekeys: u32,
    _subscriptions: Vec<Subscription>,
}

/// The tray's long lists the card shows besides the projects and the machines.
///
/// CDXC:Worktrees 2026-11-10 DECISION:
/// User: "wtf is this please fix!! make it have search also. should have logical limit on size and make placement of it better" about the base branch list, which opened as the chat menu's side panel: as tall as the window, about 550 wide, pinned to the window's left edge and with every branch and no search. It is now this card, like the project search the same breadcrumb opens: a search field focused on open (a match anywhere in the name), Up and Down, Enter and Escape, at most ten rows tall with the rest scrolling, as wide as its longest row within 260 to 380, and opening upward from the chip that opened it, kept inside the chat. The existing worktree list (Option+B in that mode too) and the project and computer lists share the size and placement.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum DraftListKind {
    BaseBranch,
    Worktree,
    /// This folder's branch: rows in sections (Recent, Local, Remote) and a create row for a
    /// typed name no branch has (`menus/folder_branch.rs` in gx-chat-core).
    FolderBranch,
}

impl DraftListKind {
    fn placeholder(self) -> &'static str {
        match self {
            Self::BaseBranch | Self::FolderBranch => "Search branches",
            Self::Worktree => "Search worktrees",
        }
    }

    fn nothing(self) -> &'static str {
        match self {
            Self::BaseBranch | Self::FolderBranch => "No branches match",
            Self::Worktree => "No worktrees match",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::BaseBranch => "Pick the base branch",
            Self::Worktree => "Pick a worktree",
            Self::FolderBranch => "Switch this folder to",
        }
    }
}

/// What a pick does: move the draft to a project on a machine, or run a tray row's command.
#[derive(Clone)]
enum Pick {
    Project(UnifiedProjectChoice, usize),
    /// A worktree row: its project, on the machine its row is on, and the worktree.
    Worktree(UnifiedProjectChoice, UnifiedChoiceWorktree),
    Command(Value),
}

/// The name a typed search matches: the row's real label while Broadcast mode masks the drawn one
/// (`realLabel`, gx-chat-core `transcript/screen_mask.rs`), so a branch is found by its own name.
fn matched_label(row: &Value) -> Option<&str> {
    row["realLabel"].as_str().or_else(|| row["label"].as_str())
}

/// The rows of `rows` whose label holds `query` anywhere, ignoring case. A `createFrom` row (This
/// folder's branch list) is not a row of its own: while something is typed that no row is called
/// exactly, it becomes "Create <typed> from <branch>" at the end.
fn matching_rows(rows: &[Value], query: &str) -> Vec<Value> {
    let typed = query.trim();
    let query = typed.to_lowercase();
    let mut matching: Vec<Value> = rows
        .iter()
        .filter(|row| row.get("createFrom").is_none())
        .filter(|row| {
            query.is_empty()
                || matched_label(row)
                    .unwrap_or_default()
                    .to_lowercase()
                    .contains(&query)
        })
        .cloned()
        .collect();
    let exact = matching.iter().any(|row| matched_label(row) == Some(typed));
    if let Some(create) = rows.iter().find(|row| row.get("createFrom").is_some()) {
        // Only a create row whose `command` is an object: `value["key"] = ..` panics on a
        // string or a list.
        if let Some(mut command) = create
            .get("command")
            .and_then(serde_json::Value::as_object)
            .cloned()
            .filter(|_| !typed.is_empty() && !exact && !typed.contains(char::is_whitespace))
        {
            let from = create["createFrom"].as_str().unwrap_or_default();
            command.insert("folderBranch".to_owned(), serde_json::json!(typed));
            matching.push(serde_json::json!({
                "label": format!("Create {typed} from {from}"),
                "iconPath": "titlebar/plus.svg",
                "command": command,
            }));
        }
    }
    matching
}

/// How many section headings `rows` draw: one wherever a row's `section` differs from the row
/// before it.
fn section_starts(rows: &[Value]) -> Vec<bool> {
    let mut last: Option<&str> = None;
    rows.iter()
        .map(|row| {
            let section = row["section"]
                .as_str()
                .filter(|section| !section.is_empty());
            let starts = section.is_some() && section != last;
            last = section.or(last);
            starts
        })
        .collect()
}

/// A section heading's height in the list, before the zoom.
const SECTION_HEIGHT: f32 = 24.0;

impl ProjectPickerCard {
    /// The projects that match the search, each with its worktrees under it.
    fn rows(&self) -> Vec<ProjectPickerRow> {
        project_picker_rows(&self.choices, &self.query)
    }

    /// The list's rows that match the search.
    fn list_rows(&self) -> Vec<Value> {
        self.list
            .as_ref()
            .map(|(_, rows)| matching_rows(rows, &self.query))
            .unwrap_or_default()
    }

    /// The rows Up and Down walk: the projects, the machine list's machines, or the list's rows.
    fn row_count(&self) -> usize {
        match (&self.machines_of, &self.list) {
            (Some(choice), _) => choice.machines.len(),
            (None, Some(_)) => self.list_rows().len(),
            (None, None) => self.rows().len(),
        }
    }
}

/// The card's height for `rows` rows, the list capped at its tallest; the machine list has no
/// search row.
fn card_height(rows: usize, search: bool, scale: f32) -> f32 {
    let list = (rows.max(1) as f32 * ROW_HEIGHT + LIST_PADDING * 2.0).min(LIST_MAX_HEIGHT);
    (if search { SEARCH_HEIGHT } else { 0.0 } + list + 2.0) * scale
}

/// The card's width for rows whose words are `rows` (each a name and the note beside it), at
/// `scale`: the widest row with its padding, within `CARD_MIN_WIDTH` and `CARD_MAX_WIDTH`.
fn card_width<'a>(
    rows: impl Iterator<Item = (&'a str, Option<&'a str>)>,
    ticks: bool,
    appearance: &ChatAppearance,
    window: &Window,
) -> f32 {
    let s = appearance.scale;
    let mut style = window.text_style();
    style.font_family = appearance.font.clone().into();
    let measure = |text: &str, size: f32| {
        window
            .text_system()
            .shape_line(
                text.to_owned().into(),
                px(size * s),
                &[style.to_run(text.len())],
                None,
            )
            .width
            .as_f32()
    };
    let widest = rows
        .map(|(name, note)| {
            measure(name, TEXT)
                + note
                    .filter(|note| !note.is_empty())
                    .map_or(0.0, |note| ROW_GAP * s + measure(note, DETAIL_TEXT))
        })
        .fold(0.0, f32::max);
    let chrome = (ROW_PADDING * 2.0 + LIST_PADDING * 2.0 + 2.0) * s
        + if ticks { (ROW_GAP + TICK) * s } else { 0.0 };
    (widest.ceil() + 1.0 + chrome).clamp(CARD_MIN_WIDTH * s, CARD_MAX_WIDTH * s)
}

/// Where the card opens: its left edge on the chip's and its bottom just above it (the bar sits
/// low in the chat), kept inside the chat on every side.
fn card_bounds(
    chip: Bounds<Pixels>,
    within: Bounds<Pixels>,
    width: f32,
    height: f32,
    scale: f32,
) -> Bounds<Pixels> {
    let margin = px(8.0 * scale);
    let width = px(width).min(within.size.width - margin * 2.0);
    let height = px(height).min(chip.top() - within.top() - margin);
    let x = chip
        .left()
        .min(within.right() - width - margin)
        .max(within.left() + margin);
    let y = (chip.top() - px(CHIP_GAP * scale) - height).max(within.top() + margin);
    Bounds::new(Point::new(x, y), size(width, height))
}

impl NativeChatView {
    /// CDXC:NewSession 2026-11-25 DECISION:
    /// User: "clicking on \"No project\" to switch it on and off is SO bad currently :( it literally
    /// switches so much stuff cuz it's going between spaces/projects :( ... I want turning this on
    /// and off to be fully stable and smooth. also changing the project that a new session is a part
    /// of needs to be also same super stable and not jumpy like it is now no matter what project i
    /// pick and what space that project is in".
    /// Q4849: `"follow"` ("but how to make this super fast and smooth?").
    /// Q4850: `"keep-space"` ("yes but please smooth").
    ///
    /// Toggling "No project" or picking any project/computer before Send only updates
    /// `self.pending_draft_target` on this open `NativeChatView` (0 ms, zero Space/Workspace/sidebar
    /// jumps, zero view remounts) and quietly prewarms the target project's `/api/draftWorktree`
    /// branches/worktrees in the background. On Send, the optimistic user message renders at 0 ms
    /// while the server commits the move, then the live view transfers into the target project in a
    /// single frame without switching the sidebar's Space or widening filters.
    ///
    /// The effective `(machine_id, project_id)` for this draft's pills and setup bar: the pending
    /// target when the user picked another destination before Send, else this chat's own session.
    pub(super) fn effective_draft_target(&self) -> (&str, &str) {
        match self.pending_draft_target.as_ref() {
            Some(target) => (target.machine_id.as_str(), target.project_id.as_str()),
            None => (
                self.config.machine_id.as_str(),
                self.config.project_id.as_str(),
            ),
        }
    }

    /// Whether this draft is currently aimed at a computer's No project ("No project" mode).
    pub(super) fn draft_is_no_project(&self, cx: &Context<Self>) -> bool {
        if let Some(target) = self.pending_draft_target.as_ref() {
            return target.is_main_hub;
        }
        let Some(app) = self.config.app.as_ref().and_then(|app| app.upgrade()) else {
            return false;
        };
        app.read(cx)
            .gx_store_is_no_project_target(&self.config.machine_id, &self.config.project_id)
    }

    /// Applies a new pending target destination on this draft without moving the session, switching
    /// Spaces/Workspaces, or remounting this chat view.
    fn set_pending_draft_target(
        &mut self,
        target: super::state::PendingDraftTarget,
        cx: &mut Context<Self>,
    ) {
        // New worktree goes along to any project. A branch or an existing worktree belongs to the
        // project it was picked in, and stays behind.
        let new_worktree = self
            .picked_worktree_mode()
            .filter(|mode| mode == ghostex_gx_chat_core::menus::draft_worktree::MODE_NEW);
        self.pending_target_tray = None;
        self.pending_target_tray_generation = self.pending_target_tray_generation.wrapping_add(1);
        self.pending_worktree_mode = new_worktree.clone();
        if target.machine_id == self.config.machine_id
            && target.project_id == self.config.project_id
        {
            self.pending_draft_target = None;
            // Back at its own project, whose tray may still say another place.
            if let Some(mode) = new_worktree
                && self.snapshot["worktreeTray"]["mode"] != mode
            {
                self.invoke(
                    serde_json::json!({ "type": "setDraftWorktree", "mode": mode }),
                    cx,
                );
            }
            cx.notify();
            return;
        }
        self.draft_setup_changed = true;
        let prewarm = !target.is_main_hub && target.machine_id == self.config.machine_id;
        let target_project_id = target.project_id.clone();
        self.pending_draft_target = Some(target);
        if prewarm {
            self.prewarm_pending_target_tray(target_project_id, cx);
        }
        cx.notify();
    }

    /// Where the user picked that this draft runs, `None` while the bar only shows what the project
    /// remembers.
    fn picked_worktree_mode(&self) -> Option<String> {
        if self.pending_draft_target.is_some() {
            return self.pending_worktree_mode.clone();
        }
        let tray = &self.snapshot["worktreeTray"];
        (tray["picked"] == true)
            .then(|| tray["mode"].as_str().map(str::to_string))
            .flatten()
            .or_else(|| self.pending_worktree_mode.clone())
    }

    /// Where the bar says this draft runs in `target` before that project's choices are read. A
    /// project on another computer is only read once the chat is there, so it starts at its folder,
    /// with New worktree offered beside it.
    pub(super) fn pending_worktree_mode_shown(
        &self,
        target: &super::state::PendingDraftTarget,
    ) -> Option<String> {
        self.pending_worktree_mode.clone().or_else(|| {
            (!target.is_main_hub && target.machine_id != self.config.machine_id)
                .then(|| ghostex_gx_chat_core::menus::draft_worktree::MODE_FOLDER.to_string())
        })
    }

    /// Where this draft runs in `target`, for its first message (gx-chat-core
    /// menus/draft_worktree_ask.rs): what was picked, else what the bar shows. Empty leaves it to
    /// the project's own remembered choice.
    pub(super) fn pending_worktree_choice(
        &self,
        target: &super::state::PendingDraftTarget,
    ) -> Value {
        let mut choice = serde_json::json!({});
        if target.is_main_hub {
            return choice;
        }
        let loaded = self
            .pending_target_tray
            .as_ref()
            .filter(|tray| tray.project_id == target.project_id);
        if let Some(mode) = self.pending_worktree_mode_shown(target) {
            choice["mode"] = Value::String(mode);
        } else if loaded.is_some()
            && let Some(tray) = self.effective_draft_tray()
            && tray["mode"] != ghostex_gx_chat_core::menus::draft_worktree::MODE_FOLDER
        {
            choice["mode"] = tray["mode"].clone();
        }
        if let Some(tray) = loaded {
            if let Some(branch) = tray.base_branch.clone() {
                choice["baseBranch"] = Value::String(branch);
            }
            if let Some(key) = tray.worktree_key.clone() {
                choice["worktreeKey"] = Value::String(key);
            }
        }
        choice
    }

    /// Quietly fetches `/api/draftWorktree` for a pending target project on the same computer so
    /// the setup bar shows that project's real branches and worktrees before Send.
    fn prewarm_pending_target_tray(&mut self, target_project_id: String, cx: &mut Context<Self>) {
        if self.config.session_id.is_empty()
            || (self.config.machine_id != crate::app::gx_chat::LOCAL_MACHINE_ID
                && self.config.remote.is_none())
        {
            return;
        }
        let generation = self.pending_target_tray_generation;
        let remote = self.config.remote.clone();
        let params = serde_json::json!({
            "projectId": self.config.project_id,
            "sessionId": self.config.session_id,
            "targetProjectId": target_project_id,
        });
        cx.spawn(async move |chat, cx| {
            let result = super::rpc::request(remote, "/api/draftWorktree", &params).await;
            let Ok(answer) = result else {
                return;
            };
            let _ = chat.update(cx, |chat, cx| {
                if chat.pending_target_tray_generation != generation {
                    return;
                }
                let Some(target) = chat.pending_draft_target.as_ref() else {
                    return;
                };
                if target.project_id != target_project_id || target.is_main_hub {
                    return;
                }
                // Guard against older gxservers that ignore `targetProjectId` and return the
                // original project's tray instead. A worktree project's answer (`worktreeName`)
                // comes from a gxserver that reads the target, and names its parent project.
                if answer["worktreeName"].is_null()
                    && let Some(name) = answer["projectName"].as_str().map(str::trim)
                    && !name.is_empty()
                    && !target.label.is_empty()
                    && name != target.label
                {
                    return;
                }
                chat.pending_target_tray = Some(super::state::PendingTargetTray {
                    project_id: target_project_id,
                    answer,
                    base_branch: None,
                    worktree_key: None,
                });
                cx.notify();
            });
        })
        .detach();
    }

    /// Handles `setDraftWorktree` actions while a `pending_draft_target` is active so branch,
    /// worktree, and run-mode picks update the pending target in place without mutating the
    /// draft's original project.
    pub(super) fn handle_pending_target_tray_action(
        &mut self,
        action: &Value,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(target) = self.pending_draft_target.clone() else {
            return false;
        };
        if target.is_main_hub {
            return true;
        }
        // Kept apart from the target's tray, which may still be loading or on another computer.
        use ghostex_gx_chat_core::menus::draft_worktree::{MODE_EXISTING, MODE_NEW};
        let picked = if action.get("worktreeKey").is_some_and(Value::is_string) {
            Some(MODE_EXISTING)
        } else if action.get("baseBranch").is_some_and(Value::is_string) {
            Some(MODE_NEW)
        } else {
            action.get("mode").and_then(Value::as_str)
        };
        if let Some(mode) = picked {
            self.pending_worktree_mode = Some(mode.to_string());
            cx.notify();
        }
        if target.machine_id != self.config.machine_id {
            return true;
        }
        if let Some(folder_branch) = action.get("folderBranch").and_then(Value::as_str) {
            let mut request = serde_json::json!({ "branch": folder_branch });
            if action.get("remote") == Some(&Value::Bool(true)) {
                request["remote"] = serde_json::json!(true);
            }
            if action.get("create") == Some(&Value::Bool(true)) {
                request["create"] = serde_json::json!(true);
            }
            if action.get("force") == Some(&Value::Bool(true)) {
                request["force"] = serde_json::json!(true);
            }
            let params = serde_json::json!({
                "projectId": self.config.project_id,
                "sessionId": self.config.session_id,
                "targetProjectId": target.project_id,
                "folderBranch": request,
            });
            if self.config.machine_id != crate::app::gx_chat::LOCAL_MACHINE_ID
                && self.config.remote.is_none()
            {
                return true;
            }
            let remote = self.config.remote.clone();
            let target_project_id = target.project_id.clone();
            cx.spawn(async move |chat, cx| {
                let _ = super::rpc::request(remote, "/api/draftWorktree", &params).await;
                let _ = chat.update(cx, |chat, cx| {
                    if chat
                        .pending_draft_target
                        .as_ref()
                        .is_some_and(|pending| pending.project_id == target_project_id)
                    {
                        chat.prewarm_pending_target_tray(target_project_id, cx);
                    }
                });
            })
            .detach();
            return true;
        }
        let Some(tray) = self.pending_target_tray.as_mut() else {
            return true;
        };
        if tray.project_id != target.project_id {
            return true;
        }
        let mut remember = serde_json::Map::new();
        if let Some(mode) = picked {
            remember.insert("mode".to_string(), serde_json::json!(mode));
        }
        if let Some(branch) = action.get("baseBranch").and_then(Value::as_str) {
            tray.base_branch = Some(branch.to_string());
            remember.insert("baseBranch".to_string(), serde_json::json!(branch));
        }
        if let Some(key) = action.get("worktreeKey").and_then(Value::as_str) {
            tray.worktree_key = Some(key.to_string());
        }
        if !remember.is_empty() && !self.config.session_id.is_empty() {
            let params = serde_json::json!({
                "projectId": self.config.project_id,
                "sessionId": self.config.session_id,
                "targetProjectId": target.project_id,
                "remember": Value::Object(remember),
            });
            if self.config.machine_id == crate::app::gx_chat::LOCAL_MACHINE_ID
                || self.config.remote.is_some()
            {
                let remote = self.config.remote.clone();
                cx.background_executor()
                    .spawn(async move {
                        let _ = super::rpc::request(remote, "/api/draftWorktree", &params).await;
                    })
                    .detach();
            }
        }
        cx.notify();
        true
    }

    /// Toggles "No project" on this draft instantaneously in place: aims the draft at No project
    /// when off, or back at its previous/default project when on, with zero Space/Workspace jump.
    pub(super) fn toggle_draft_no_project(&mut self, cx: &mut Context<Self>) {
        if self.pending_target_move_in_flight {
            return;
        }
        let Some(app) = self.config.app.as_ref().and_then(|app| app.upgrade()) else {
            return;
        };
        let currently_no_project = self.draft_is_no_project(cx);
        let (eff_machine_id, eff_project_id) = {
            let (m, p) = self.effective_draft_target();
            (m.to_string(), p.to_string())
        };
        if !currently_no_project {
            let current_choice = self.draft_choice(cx);
            let current_label = current_choice
                .as_ref()
                .map(|choice| choice.label.clone())
                .or_else(|| {
                    self.snapshot["worktreeTray"]["projectName"]
                        .as_str()
                        .map(str::trim)
                        .filter(|name| !name.is_empty())
                        .map(str::to_string)
                })
                .unwrap_or_default();
            let current_repo_key = current_choice
                .map(|choice| choice.repo_key)
                .or_else(|| {
                    let machine = if eff_machine_id == ghostex_gx_core::LOCAL_MACHINE_ID {
                        ghostex_gx_core::MachineId::Local
                    } else {
                        ghostex_gx_core::MachineId::Remote(eff_machine_id.clone())
                    };
                    app.read(cx).gx_store_repo_key_of(&machine, &eff_project_id)
                })
                .unwrap_or_default();
            self.no_project_return = Some(super::state::PendingDraftTarget {
                repo_key: current_repo_key,
                machine_id: eff_machine_id.clone(),
                project_id: eff_project_id,
                label: current_label,
                is_main_hub: false,
            });
            let Some(home_choice) = app.read(cx).gx_store_no_project_choice(&eff_machine_id) else {
                return;
            };
            let Some(target) = home_choice
                .machines
                .get(home_choice.selected)
                .filter(|machine| machine.connected)
                .or_else(|| {
                    home_choice
                        .machines
                        .iter()
                        .find(|machine| machine.connected)
                })
            else {
                return;
            };
            self.set_pending_draft_target(
                super::state::PendingDraftTarget {
                    repo_key: home_choice.repo_key,
                    machine_id: target.machine_id.clone(),
                    project_id: target.project_id.clone(),
                    label: home_choice.label,
                    is_main_hub: true,
                },
                cx,
            );
            return;
        }
        let choices = app.read(cx).gx_store_project_choices();
        let saved_target = self.no_project_return.take().filter(|saved| {
            !app.read(cx)
                .gx_store_is_no_project_target(&saved.machine_id, &saved.project_id)
                && choices.iter().any(|choice| {
                    choice.machines.iter().any(|machine| {
                        machine.connected
                            && machine.machine_id == saved.machine_id
                            && machine.project_id == saved.project_id
                    })
                })
        });
        let target = saved_target.or_else(|| {
            let find_in = |require_same_machine: bool| {
                choices.iter().find_map(|choice| {
                    let machine = choice.selected_machine().filter(|machine| {
                        machine.connected
                            && (!require_same_machine || machine.machine_id == eff_machine_id)
                            && !app.read(cx).gx_store_is_no_project_target(
                                &machine.machine_id,
                                &machine.project_id,
                            )
                    })?;
                    Some(super::state::PendingDraftTarget {
                        repo_key: choice.repo_key.clone(),
                        machine_id: machine.machine_id.clone(),
                        project_id: machine.project_id.clone(),
                        label: choice.label.clone(),
                        is_main_hub: false,
                    })
                })
            };
            find_in(true).or_else(|| find_in(false))
        });
        if let Some(target) = target {
            self.set_pending_draft_target(target, cx);
        }
    }

    /// The draft's effective project as a row of the project list, with the machines that have it.
    pub(super) fn draft_choice(&self, cx: &Context<Self>) -> Option<UnifiedProjectChoice> {
        let app = self.config.app.as_ref()?.upgrade()?;
        let (machine_id, project_id) = self.effective_draft_target();
        if self.draft_is_no_project(cx) {
            return app.read(cx).gx_store_no_project_choice(machine_id);
        }
        let choices = app.read(cx).gx_store_project_choices();
        // A started chat's list also names the computers that don't have the project, dimmed, so
        // it says why the chat can't go there.
        let mut elsewhere: Vec<UnifiedChoiceMachine> = Vec::new();
        for machine in choices.iter().flat_map(|choice| &choice.machines) {
            if !elsewhere
                .iter()
                .any(|known| known.machine_id == machine.machine_id)
            {
                elsewhere.push(UnifiedChoiceMachine {
                    connected: false,
                    project_id: String::new(),
                    worktrees: Vec::new(),
                    ..machine.clone()
                });
            }
        }
        // A worktree project is its repository's row too (CDXC:Worktrees 2026-12-08).
        let mut choice = choices
            .into_iter()
            .find(|choice| choice.holds(machine_id, project_id))?;
        elsewhere.retain(|machine| {
            !choice
                .machines
                .iter()
                .any(|has| has.machine_id == machine.machine_id)
        });
        choice.selected = choice
            .machines
            .iter()
            .position(|machine| machine.machine_id == machine_id)
            .unwrap_or(choice.selected);
        if self.where_movable() {
            choice.machines.extend(elsewhere);
        }
        Some(choice)
    }

    /// The bar's computer part: the draft's machine (its name, whether it is this computer, and
    /// whether there is another to change to). In normal mode it shows while the project is on
    /// more than one computer or on a remote computer; in "No project" mode it always stays
    /// visible alongside the "No project" pill.
    pub(super) fn draft_machine_part(
        &self,
        cx: &Context<Self>,
    ) -> Option<(String, ComputerGlyph, bool)> {
        let choice = self.draft_choice(cx)?;
        let machine = choice.selected_machine()?.clone();
        let local = machine.machine_id == ghostex_gx_core::LOCAL_MACHINE_ID;
        if !self.draft_is_no_project(cx) && choice.machines.len() < 2 && local {
            return None;
        }
        Some((
            machine.label,
            crate::app::gx_chat::session_directory::place_icon(&machine.machine_id),
            choice.machines.len() > 1,
        ))
    }

    /// A press on a chip while a card is open closes it (also when the press that started this
    /// click already closed it by taking key status, `CHIP_PRESS`); true when nothing should open.
    pub(super) fn draft_card_toggled_shut(&mut self, cx: &mut Context<Self>) -> bool {
        match self.draft_project_picker.take() {
            Some(DraftProjectPicker {
                handle: Some(handle),
                ..
            }) => {
                cx.defer(move |cx| {
                    let _ = handle.update(cx, |_, window, _| window.remove_window());
                });
                true
            }
            Some(DraftProjectPicker {
                closed_at: Some(at),
                ..
            }) if at.elapsed() < CHIP_PRESS => true,
            _ => false,
        }
    }

    /// A chip's click: opens the project search (`machines` false) or the machine list, or closes
    /// the one open.
    pub(super) fn toggle_draft_place_picker(
        &mut self,
        machines: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.draft_card_toggled_shut(cx) {
            return;
        }
        let Some(app) = self.config.app.as_ref().and_then(|app| app.upgrade()) else {
            return;
        };
        let mut choices = app.read(cx).gx_store_project_choices();
        // A started chat leaves for a project; it doesn't go back to No project.
        if self.where_movable() && !machines {
            choices.retain(|choice| {
                !choice.machines.iter().any(|machine| {
                    app.read(cx)
                        .gx_store_is_no_project_target(&machine.machine_id, &machine.project_id)
                })
            });
        }
        // Its folder is called "no-project"; the list says what the bar and the sidebar say.
        for choice in &mut choices {
            if choice.machines.iter().any(|machine| {
                app.read(cx)
                    .gx_store_is_no_project_target(&machine.machine_id, &machine.project_id)
            }) {
                choice.label = ghostex_gx_core::NO_PROJECT_NAME.to_owned();
            }
        }
        let machines_of = if machines {
            let Some(choice) = self.draft_choice(cx) else {
                return;
            };
            Some(choice)
        } else {
            None
        };
        let (machine_id, project_id) = {
            let (m, p) = self.effective_draft_target();
            (m.to_string(), p.to_string())
        };
        // The chat's own worktree list goes under its project too: it has the worktrees that are
        // no project yet, which only a pick in that list can run the chat in.
        let tray = self.effective_draft_tray().unwrap_or(Value::Null);
        let listed: Vec<UnifiedChoiceWorktree> = tray["worktrees"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .filter_map(|worktree| {
                Some(UnifiedChoiceWorktree {
                    project_id: String::new(),
                    // Matched with the sidebar's own names, so the real one (Broadcast mode
                    // masks only what is drawn).
                    label: worktree["realName"]
                        .as_str()
                        .or_else(|| worktree["name"].as_str())?
                        .to_owned(),
                    branch: worktree["branch"]
                        .as_str()
                        .filter(|branch| !branch.is_empty())
                        .map(str::to_owned),
                    key: Some(worktree["worktreeKey"].as_str()?.to_owned()),
                })
            })
            .collect();
        add_listed_worktrees(&mut choices, &machine_id, &project_id, listed);
        let rows = project_picker_rows(&choices, "");
        let highlighted = match &machines_of {
            Some(choice) => choice.selected,
            None => {
                let picked_key = (tray["mode"] == "existingWorktree")
                    .then(|| tray["worktreeKey"].as_str())
                    .flatten();
                project_picker_row_of(&rows, &machine_id, &project_id, picked_key).unwrap_or(0)
            }
        };
        let appearance = ChatAppearance::current(&self.snapshot);
        let width = match &machines_of {
            Some(choice) => card_width(
                choice
                    .machines
                    .iter()
                    .map(|machine| (machine.label.as_str(), machine_note(machine))),
                true,
                &appearance,
                window,
            ),
            None => {
                let projects = card_width(
                    rows.iter().filter(|row| row.worktree.is_none()).map(|row| {
                        (
                            row.choice.label.as_str(),
                            (!row.choice.has_sessions).then_some("No sessions"),
                        )
                    }),
                    false,
                    &appearance,
                    window,
                );
                // A worktree row also takes its indent and its branch icon.
                let nested = rows.iter().any(|row| row.worktree.is_some());
                let worktrees = if !nested {
                    0.0
                } else {
                    card_width(
                        rows.iter()
                            .filter_map(|row| row.worktree.as_ref())
                            .map(|worktree| (worktree.label.as_str(), worktree.branch.as_deref())),
                        false,
                        &appearance,
                        window,
                    ) + (WORKTREE_INDENT + 12.0 + ROW_GAP) * appearance.scale
                };
                projects
                    .max(worktrees)
                    .min(CARD_MAX_WIDTH * appearance.scale)
            }
        };
        let rows = machines_of
            .as_ref()
            .map_or(rows.len(), |choice| choice.machines.len());
        let chip = if machines {
            self.draft_machine_chip_bounds.get()
        } else {
            self.draft_project_chip_bounds.get()
        };
        let height = card_height(rows, !machines, appearance.scale);
        self.open_draft_card(
            chip,
            width,
            height,
            (choices, machines_of, None),
            highlighted,
            appearance,
            window,
            cx,
        );
    }

    /// The tray's base branch or worktree part: its rows in the card, with a search, or the card
    /// closed when one is open.
    pub(super) fn toggle_draft_list_picker(
        &mut self,
        kind: DraftListKind,
        rows: Vec<Value>,
        chip: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.draft_card_toggled_shut(cx) || rows.is_empty() {
            return;
        }
        let appearance = ChatAppearance::current(&self.snapshot);
        let width = card_width(
            rows.iter().map(|row| {
                (
                    row["label"].as_str().unwrap_or_default(),
                    row["detail"].as_str(),
                )
            }),
            true,
            &appearance,
            window,
        );
        let headings = section_starts(&rows)
            .into_iter()
            .filter(|starts| *starts)
            .count();
        // The search's create row is not drawn until something is typed (`matching_rows`), so
        // it takes no room: counting it left an empty row's height under the last branch.
        let drawn = rows
            .iter()
            .filter(|row| row.get("createFrom").is_none())
            .count();
        let height = card_height(drawn, true, appearance.scale)
            + (headings as f32 * SECTION_HEIGHT * appearance.scale)
                .min(
                    LIST_MAX_HEIGHT * appearance.scale
                        - drawn as f32 * ROW_HEIGHT * appearance.scale,
                )
                .max(0.0);
        let highlighted = rows
            .iter()
            .position(|row| row["checked"] == true)
            .unwrap_or(0);
        self.open_draft_card(
            chip,
            width,
            height,
            (Vec::new(), None, Some((kind, rows))),
            highlighted,
            appearance,
            window,
            cx,
        );
    }

    /// Opens the card in its own window above `chip` (content coordinates).
    #[allow(clippy::too_many_arguments)]
    fn open_draft_card(
        &mut self,
        chip: Bounds<Pixels>,
        width: f32,
        height: f32,
        (choices, machines_of, list): (
            Vec<UnifiedProjectChoice>,
            Option<UnifiedProjectChoice>,
            Option<(DraftListKind, Vec<Value>)>,
        ),
        highlighted: usize,
        appearance: ChatAppearance,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let scale = appearance.scale;
        let content = super::child_window::content_bounds(window);
        let view = self.bounds.get();
        let within = if view.size.width > px(0.0) && view.size.height > px(0.0) {
            Bounds::new(content.origin + view.origin, view.size)
        } else {
            content
        };
        let bounds = card_bounds(
            Bounds::new(content.origin + chip.origin, chip.size),
            within,
            width,
            height,
            scale,
        );
        let parent = super::child_window::window_native_view(window)
            .unwrap_or(self.config.parent_native_view);
        let display_id =
            crate::app::window::popup_frame::PopupOwner::of(window, cx).display_for(bounds, cx);
        let glass = crate::app::helpers::window_glass_active();
        let corner_radius =
            crate::app::window::popup_frame::popup_card_radius(px(CARD_RADIUS * scale), glass);
        let chat = cx.weak_entity();
        self.draft_project_picker = Some(DraftProjectPicker::default());
        cx.defer(move |cx| {
            let result = cx.open_window(
                WindowOptions {
                    kind: crate::app::window::popup_frame::child_window_kind(),
                    window_decorations: crate::app::window::popup_frame::child_window_decorations(),
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    display_id,
                    titlebar: None,
                    focus: true,
                    show: true,
                    is_movable: false,
                    is_resizable: false,
                    is_minimizable: false,
                    app_id: crate::gpui_platform_window_app_id(),
                    icon: crate::gpui_platform_window_icon(),
                    window_background: if glass {
                        gpui::WindowBackgroundAppearance::Blurred
                    } else {
                        gpui::WindowBackgroundAppearance::Transparent
                    },
                    ..Default::default()
                },
                {
                    let chat = chat.clone();
                    move |window, cx| {
                        crate::app::window::popup_frame::round_popup_window(
                            window,
                            corner_radius,
                            glass,
                        );
                        crate::app::helpers::apply_frosted_menu_blur(window);
                        crate::app::window::popup_frame::strip_gpui_popup_window_frame(window);
                        crate::app::window::attach_gpui_app_modal_window_to_main_window(
                            window, parent,
                        );
                        let card = cx.new(|cx| {
                            ProjectPickerCard::new(
                                chat,
                                choices,
                                machines_of,
                                list,
                                highlighted,
                                appearance,
                                window,
                                cx,
                            )
                        });
                        cx.new(|cx| {
                            Root::new(card, window, cx)
                                .bordered(false)
                                .bg(gpui::transparent_black())
                        })
                    }
                },
            );
            let _ = chat.update(cx, |chat, cx| match result {
                Ok(handle) => {
                    chat.draft_project_picker = Some(DraftProjectPicker {
                        handle: Some(handle),
                        closed_at: None,
                    });
                    cx.notify();
                }
                Err(error) => {
                    chat.draft_project_picker = None;
                    chat.error = Some(crate::app::native_chat::child_window::window_open_failed(
                        error,
                    ));
                    cx.notify();
                }
            });
        });
    }

    /// A card is open (or opening): the chip it opened from draws pressed.
    pub(super) fn draft_card_open(&self) -> bool {
        self.draft_project_picker
            .as_ref()
            .is_some_and(|picker| picker.closed_at.is_none())
    }

    /// The search's window, which counts as one of the chat's own child windows.
    pub(super) fn draft_project_picker_window(&self) -> Option<gpui::WindowId> {
        self.draft_project_picker
            .as_ref()
            .and_then(|picker| picker.handle)
            .map(|handle| handle.window_id())
    }

    /// Takes the search down without picking (the pane went away).
    pub(super) fn close_draft_project_picker(&mut self, cx: &mut Context<Self>) {
        if let Some(handle) = self
            .draft_project_picker
            .take()
            .and_then(|picker| picker.handle)
        {
            cx.defer(move |cx| {
                let _ = handle.update(cx, |_, window, _| window.remove_window());
            });
        }
    }

    /// A pick: a project row (on the machine it starts on) or, with `picked_machine`, a machine of
    /// the draft's project. Updates `pending_draft_target` in place with zero Space/Workspace jump.
    fn pick_draft_project(
        &mut self,
        row: &UnifiedProjectChoice,
        chip: usize,
        picked_machine: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.pending_target_move_in_flight {
            return;
        }
        // A started chat goes to a project on the computer it is on, when the project is there.
        let chip = if self.where_movable() && !picked_machine {
            let (current_machine_id, _) = self.effective_draft_target();
            row.machines
                .iter()
                .position(|machine| machine.machine_id == current_machine_id)
                .unwrap_or(chip)
        } else {
            chip
        };
        let Some(machine) = row.machines.get(chip) else {
            return;
        };
        // A machine that is away can't start anything yet; its chip is dimmed.
        if !machine.connected {
            return;
        }
        let (current_machine_id, current_project_id) = self.effective_draft_target();
        let same =
            machine.project_id == current_project_id && machine.machine_id == current_machine_id;
        // The draft's effective project, picked again from the project list: nothing changes.
        let same = same
            || (!picked_machine
                && row.machines.iter().any(|entry| {
                    entry.project_id == current_project_id && entry.machine_id == current_machine_id
                }));
        if same {
            // The project's own row while one of its worktrees is picked in the Existing list:
            // back to the project's own folder.
            let tray = self.effective_draft_tray().unwrap_or(Value::Null);
            if !picked_machine
                && tray["mode"] == "existingWorktree"
                && machine.project_id == current_project_id
            {
                let command = serde_json::json!({ "type": "setDraftWorktree", "mode": "folder" });
                self.handle_action(&super::actions::NativeChatAction { command }, window, cx);
            }
            return;
        }
        if self.where_movable() {
            self.move_started_chat(row, machine, &machine.project_id, cx);
            return;
        }
        let is_main_hub = row.repo_key == "no-project"
            || self
                .config
                .app
                .as_ref()
                .and_then(|app| app.upgrade())
                .is_some_and(|app| {
                    app.read(cx)
                        .gx_store_is_no_project_target(&machine.machine_id, &machine.project_id)
                });
        self.set_pending_draft_target(
            super::state::PendingDraftTarget {
                repo_key: row.repo_key.clone(),
                machine_id: machine.machine_id.clone(),
                project_id: machine.project_id.clone(),
                label: row.label.clone(),
                is_main_hub,
            },
            cx,
        );
    }

    /// Whether the chat has started and its where pill's lists move it (`wherePill.movable`).
    fn where_movable(&self) -> bool {
        self.where_pill()
            .is_some_and(|pill| pill["movable"] == true)
    }

    /// A started chat goes to a project, there or on another computer. The core asks what has to
    /// be asked first (gx-chat-core extras/chat_move.rs).
    fn move_started_chat(
        &mut self,
        row: &UnifiedProjectChoice,
        machine: &UnifiedChoiceMachine,
        project_id: &str,
        cx: &mut Context<Self>,
    ) {
        if project_id.is_empty() {
            return;
        }
        let current = self.effective_draft_target().0.to_string();
        let from = self
            .where_pill()
            .and_then(|pill| pill["machine"]["name"].as_str().map(str::to_string))
            .unwrap_or_default();
        let command = serde_json::json!({
            "type": "wherePill",
            "do": "move",
            "machineId": machine.machine_id,
            "projectId": project_id,
            "project": row.label,
            "computer": machine.label,
            "fromComputer": from,
            "sameComputer": machine.machine_id == current,
        });
        self.close_pill_menu(cx);
        self.invoke(command, cx);
    }

    /// A worktree row: the chat moves to the worktree's own project, or, for a worktree that is
    /// no project yet, picks it in the chat's Existing worktree list (gxserver makes it a project
    /// when the first message is sent).
    fn pick_draft_worktree(
        &mut self,
        row: &UnifiedProjectChoice,
        worktree: &UnifiedChoiceWorktree,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.pending_target_move_in_flight {
            return;
        }
        if let Some(key) = worktree.key.as_deref() {
            let command = serde_json::json!({
                "type": "setDraftWorktree",
                "mode": "existingWorktree",
                "worktreeKey": key,
            });
            self.handle_action(&super::actions::NativeChatAction { command }, window, cx);
            return;
        }
        let Some(machine) = row.selected_machine().filter(|machine| machine.connected) else {
            return;
        };
        let (current_machine_id, current_project_id) = self.effective_draft_target();
        if machine.machine_id == current_machine_id && worktree.project_id == current_project_id {
            return;
        }
        if self.where_movable() {
            self.move_started_chat(row, machine, &worktree.project_id, cx);
            return;
        }
        self.set_pending_draft_target(
            super::state::PendingDraftTarget {
                repo_key: row.repo_key.clone(),
                machine_id: machine.machine_id.clone(),
                project_id: worktree.project_id.clone(),
                label: row.label.clone(),
                is_main_hub: false,
            },
            cx,
        );
    }
}

/// Why a computer of the list can't be picked.
fn machine_note(machine: &UnifiedChoiceMachine) -> Option<&'static str> {
    if machine.project_id.is_empty() {
        Some("Project isn't there")
    } else {
        (!machine.connected).then_some("Not connected")
    }
}

/// What picking a row of the project list does.
fn row_pick(row: &ProjectPickerRow) -> Pick {
    match &row.worktree {
        Some(worktree) => Pick::Worktree(row.choice.clone(), worktree.clone()),
        None => Pick::Project(row.choice.clone(), row.choice.selected),
    }
}

impl ProjectPickerCard {
    fn new(
        chat: WeakEntity<NativeChatView>,
        choices: Vec<UnifiedProjectChoice>,
        machines_of: Option<UnifiedProjectChoice>,
        list: Option<(DraftListKind, Vec<Value>)>,
        highlighted: usize,
        appearance: ChatAppearance,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let placeholder = list
            .as_ref()
            .map_or("Search projects", |(kind, _)| kind.placeholder());
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        let edits = cx.subscribe_in(
            &input,
            window,
            |card: &mut Self, input, event: &InputEvent, _, cx| match event {
                InputEvent::Change => {
                    card.query = input.read(cx).value().to_string();
                    card.highlighted = 0;
                    card.scroll.scroll_to_item(0);
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => card.pick_highlighted(cx),
                _ => {}
            },
        );
        let focus = cx.focus_handle();
        if machines_of.is_some() {
            focus.focus(window, cx);
        } else {
            input.read(cx).focus_handle(cx).focus(window, cx);
        }
        let activation = cx.observe_window_activation(window, |card: &mut Self, window, cx| {
            if window.is_window_active() {
                card.was_active = true;
            } else if card.was_active {
                crate::app::window::popup_dismissal::dismiss_on_focus_loss(
                    card,
                    window,
                    cx,
                    |card, window, cx| card.key_lost(window, cx),
                );
            }
        });
        cx.spawn_in(window, async move |card, cx| {
            cx.background_executor()
                .timer(reply_popover::OPENING_PRESS)
                .await;
            let _ = card.update_in(cx, |card, window, cx| {
                card.settling = false;
                if !window.is_window_active() && !option_menu::key_loss_is_dismissal() {
                    card.retake_key(window, cx);
                }
            });
        })
        .detach();
        let press = crate::app::window::popup_dismissal::observe_main_window_press(
            window,
            cx,
            |card: &mut Self, _, cx| card.close(None, cx),
        );
        let scroll = ScrollHandle::new();
        scroll.scroll_to_item(highlighted);
        Self {
            chat,
            choices,
            machines_of,
            list,
            input,
            query: String::new(),
            highlighted,
            scroll,
            focus,
            appearance,
            closed: false,
            was_active: window.is_window_active(),
            settling: true,
            rekeys: 0,
            _subscriptions: vec![edits, activation, press],
        }
    }

    /// Key status went elsewhere: the user sent it there and the card closes, or something else
    /// took it and the card takes it back (the Reply popover's rule, `key_loss_closes`).
    fn key_lost(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.closed || window.is_window_active() {
            return;
        }
        if reply_popover::key_loss_closes(
            self.settling,
            option_menu::key_loss_is_dismissal(),
            self.rekeys,
        ) {
            self.close(None, cx);
        } else {
            self.retake_key(window, cx);
        }
    }

    fn retake_key(&mut self, window: &mut Window, cx: &Context<Self>) {
        self.rekeys += 1;
        crate::app::window_activation::activate_window_if_frontmost(
            window,
            cx,
            "draft project picker",
        );
    }

    /// Enter: the highlighted project, machine or list row.
    fn pick_highlighted(&mut self, cx: &mut Context<Self>) {
        if let Some(choice) = self.machines_of.clone() {
            if choice.machines.get(self.highlighted).is_some() {
                let chip = self.highlighted;
                self.close(Some(Pick::Project(choice, chip)), cx);
            }
            return;
        }
        if self.list.is_some() {
            if let Some(command) = self
                .list_rows()
                .get(self.highlighted)
                .map(|row| row["command"].clone())
                .filter(Value::is_object)
            {
                self.close(Some(Pick::Command(command)), cx);
            }
            return;
        }
        let rows = self.rows();
        if let Some(row) = rows.get(self.highlighted) {
            self.close(Some(row_pick(row)), cx);
        }
    }

    /// Closes the card, gives the chat its keyboard back and moves the draft or runs the row's
    /// command for a pick.
    fn close(&mut self, pick: Option<Pick>, cx: &mut Context<Self>) {
        let picked_machine = self.machines_of.is_some();
        if self.closed {
            return;
        }
        self.closed = true;
        let chat = self.chat.clone();
        cx.defer(move |cx| {
            let Ok((handle, main)) = chat.update(cx, |chat, _| {
                let handle = chat
                    .draft_project_picker
                    .take()
                    .and_then(|picker| picker.handle);
                chat.draft_project_picker = Some(DraftProjectPicker {
                    handle: None,
                    closed_at: Some(Instant::now()),
                });
                (handle, chat.main_window)
            }) else {
                return;
            };
            let was_frontmost = crate::app::window_activation::may_take_keyboard(cx);
            if let Some(handle) = handle {
                let _ = handle.update(cx, |_, window, _| window.remove_window());
            }
            let Some(main) = main else {
                return;
            };
            let _ = main.update(cx, |_, window, cx| {
                crate::app::window_activation::activate_window_if_allowed(
                    window,
                    was_frontmost,
                    "draft project picker closed",
                );
                let _ = chat.update(cx, |chat, cx| {
                    chat.focus_composer_from_hotkey(window, cx);
                    match pick {
                        Some(Pick::Project(row, chip)) => {
                            chat.pick_draft_project(&row, chip, picked_machine, window, cx);
                        }
                        Some(Pick::Worktree(row, worktree)) => {
                            chat.pick_draft_worktree(&row, &worktree, window, cx);
                        }
                        Some(Pick::Command(command)) => chat.handle_action(
                            &super::actions::NativeChatAction { command },
                            window,
                            cx,
                        ),
                        None => {}
                    }
                    cx.notify();
                });
            });
        });
    }

    /// Up and down walk the rows, Enter in the machine list picks (the search's field takes its own
    /// Enter), Escape closes.
    fn key(&mut self, event: &gpui::KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        if key == "escape" {
            cx.stop_propagation();
            window.prevent_default();
            self.close(None, cx);
            return;
        }
        let count = self.row_count();
        if count == 0 {
            return;
        }
        match key {
            "up" => self.highlighted = self.highlighted.saturating_sub(1),
            "down" => self.highlighted = (self.highlighted + 1).min(count - 1),
            "enter" if self.machines_of.is_some() => self.pick_highlighted(cx),
            _ => return,
        }
        cx.stop_propagation();
        window.prevent_default();
        self.scroll.scroll_to_item(self.highlighted);
        cx.notify();
    }

    /// The machine list's rows: each machine that has the draft's project, the draft's ticked.
    fn render_machine_rows(
        &self,
        choice: &UnifiedProjectChoice,
        p: &ChatAppearance,
        wash: gpui::Hsla,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let s = p.scale;
        choice
            .machines
            .iter()
            .enumerate()
            .map(|(index, machine)| {
                let on = index == self.highlighted;
                let pick = choice.clone();
                div()
                    .id(("chat-draft-machine-row", index))
                    .role(gpui::Role::Button)
                    .aria_label(machine.label.clone())
                    .min_h(px(ROW_HEIGHT * s))
                    .px(px(8.0 * s))
                    .flex()
                    .items_center()
                    .gap(px(8.0 * s))
                    .rounded(px(6.0 * s))
                    .text_size(px(13.0 * s))
                    .text_color(p.foreground)
                    .when(!machine.connected, |row| row.opacity(0.45))
                    .when(machine.connected, |row| {
                        row.chat_cursor_pointer().hover(move |style| style.bg(wash))
                    })
                    .when(on, |row| row.bg(wash))
                    .child(
                        crate::app::gx_chat::session_directory::place_icon(&machine.machine_id)
                            .element_in(13.0 * s, s, p.muted, super::fonts::CHAT_MONO),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .child(machine.label.clone()),
                    )
                    .when_some(machine_note(machine), |row, note| {
                        row.child(
                            div()
                                .flex_shrink_0()
                                .text_size(px(11.5 * s))
                                .text_color(p.muted)
                                .child(note),
                        )
                    })
                    .when(index == choice.selected, |row| {
                        row.child(
                            svg()
                                .path("titlebar/check.svg")
                                .size(px(13.0 * s))
                                .flex_shrink_0()
                                .text_color(p.muted),
                        )
                    })
                    .on_click(cx.listener(move |card, _, _, cx| {
                        cx.stop_propagation();
                        card.close(Some(Pick::Project(pick.clone(), index)), cx);
                    }))
                    .into_any_element()
            })
            .collect()
    }
}

impl ProjectPickerCard {
    /// The list's rows that match the search: each name, its note (Current, Default, a
    /// worktree's branch) and a tick on the one picked.
    fn render_list_rows(
        &self,
        p: &ChatAppearance,
        wash: gpui::Hsla,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let s = p.scale;
        let rows = self.list_rows();
        let starts = section_starts(&rows);
        rows.into_iter()
            .enumerate()
            .map(|(index, row)| {
                let heading =
                    starts[index].then(|| row["section"].as_str().unwrap_or_default().to_owned());
                let icon = row["iconPath"].as_str().map(str::to_owned);
                let label = row["label"].as_str().unwrap_or_default().to_owned();
                let detail = row["detail"]
                    .as_str()
                    .filter(|detail| !detail.is_empty())
                    .map(str::to_owned);
                let command = row["command"].clone();
                let line = div()
                    .id(("chat-draft-list-row", index))
                    .role(gpui::Role::Button)
                    .aria_label(label.clone())
                    .min_h(px(ROW_HEIGHT * s))
                    .px(px(ROW_PADDING * s))
                    .flex()
                    .items_center()
                    .gap(px(ROW_GAP * s))
                    .rounded(px(6.0 * s))
                    .text_size(px(TEXT * s))
                    .text_color(p.foreground)
                    .chat_cursor_pointer()
                    .when(index == self.highlighted, |row| row.bg(wash))
                    .hover(move |style| style.bg(wash))
                    .children(icon.map(|icon| {
                        svg()
                            .path(icon)
                            .size(px(13.0 * s))
                            .flex_shrink_0()
                            .text_color(p.muted)
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .child(label),
                    )
                    .children(detail.map(|detail| {
                        div()
                            .flex_shrink_0()
                            .text_size(px(DETAIL_TEXT * s))
                            .text_color(p.muted)
                            .child(detail)
                    }))
                    .child(div().size(px(TICK * s)).flex_shrink_0().when(
                        row["checked"] == true,
                        |slot| {
                            slot.child(
                                svg()
                                    .path("titlebar/check.svg")
                                    .size(px(TICK * s))
                                    .text_color(p.muted),
                            )
                        },
                    ))
                    .on_click(cx.listener(move |card, _, _, cx| {
                        cx.stop_propagation();
                        if command.is_object() {
                            card.close(Some(Pick::Command(command.clone())), cx);
                        }
                    }));
                // A heading rides with its section's first row, so the list keeps one child per
                // row and Up and Down scroll to the right one.
                match heading {
                    Some(heading) => div()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .h(px(SECTION_HEIGHT * s))
                                .px(px(ROW_PADDING * s))
                                .pb(px(3.0 * s))
                                .flex()
                                .items_end()
                                .text_size(px(11.0 * s))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(p.muted)
                                .child(heading),
                        )
                        .child(line)
                        .into_any_element(),
                    None => line.into_any_element(),
                }
            })
            .collect()
    }
}

impl Render for ProjectPickerCard {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.appearance.clone();
        let s = p.scale;
        let (wash, edge) = reply_popover::menu_ink_washes(p.light);
        let rows = self.rows();
        let highlighted = self.highlighted;
        let rows_view: Vec<AnyElement> = rows
            .iter()
            .enumerate()
            .map(|(index, row)| {
                let on = index == highlighted;
                let pick = row_pick(row);
                let (label, note, aria) = match &row.worktree {
                    Some(worktree) => (
                        worktree.label.clone(),
                        worktree.branch.clone(),
                        match &worktree.branch {
                            Some(branch) => format!(
                                "{}, worktree of {}, on {branch}",
                                worktree.label, row.choice.label
                            ),
                            None => format!("{}, worktree of {}", worktree.label, row.choice.label),
                        },
                    ),
                    None => (
                        row.choice.label.clone(),
                        (!row.choice.has_sessions).then(|| "No sessions".to_owned()),
                        row.choice.label.clone(),
                    ),
                };
                let nested = row.worktree.is_some();
                // A long branch name gives way before the worktree's name does.
                let note = note.map(|note| {
                    div()
                        .flex_shrink(1.0)
                        .min_w_0()
                        .max_w(px(180.0 * s))
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .text_size(px(11.5 * s))
                        .text_color(p.muted)
                        .child(crate::app::screenshot_mode::masked_string(note))
                });
                div()
                    .id(("chat-draft-project-row", index))
                    .role(gpui::Role::Button)
                    .aria_label(aria)
                    .min_h(px(ROW_HEIGHT * s))
                    .pr(px(8.0 * s))
                    .pl(px((8.0 + if nested { WORKTREE_INDENT } else { 0.0 }) * s))
                    .flex()
                    .items_center()
                    .gap(px(8.0 * s))
                    .rounded(px(6.0 * s))
                    .text_size(px(13.0 * s))
                    .text_color(p.foreground)
                    .chat_cursor_pointer()
                    .when(on, |row| row.bg(wash))
                    .hover(move |style| style.bg(wash))
                    .when(nested, |line| {
                        line.child(
                            svg()
                                .path("titlebar/git-branch.svg")
                                .size(px(12.0 * s))
                                .flex_shrink_0()
                                .text_color(p.muted),
                        )
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            // The sidebar's own names are real; Broadcast mode masks them here.
                            .child(crate::app::screenshot_mode::masked_string(label)),
                    )
                    .children(note)
                    .on_click(cx.listener(move |card, _, _, cx| {
                        cx.stop_propagation();
                        card.close(Some(pick.clone()), cx);
                    }))
                    .into_any_element()
            })
            .collect();
        let machines_of = self.machines_of.clone();
        let kind = self.list.as_ref().map(|(kind, _)| *kind);
        let rows_view = match (&machines_of, kind) {
            (Some(choice), _) => self.render_machine_rows(choice, &p, wash, cx),
            (None, Some(_)) => self.render_list_rows(&p, wash, cx),
            (None, None) => rows_view,
        };
        let empty = rows_view.is_empty();
        let nothing = kind.map_or("No projects match", DraftListKind::nothing);
        div()
            .id("chat-draft-project-picker")
            .role(gpui::Role::Dialog)
            .aria_label(kind.map_or("Pick a project", DraftListKind::label))
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .rounded(px(CARD_RADIUS * s))
            .border_1()
            .border_color(edge)
            .bg(p.menu_surface())
            .children(crate::app::helpers::popup_window_backdrop(
                gpui::Corners::all(px(CARD_RADIUS * s)),
                p.menu_surface(),
                p.light,
            ))
            .font_family(p.font.clone())
            .text_color(p.foreground)
            .capture_key_down(cx.listener(Self::key))
            .when(machines_of.is_none(), |card| {
                card.child(
                    div()
                        .h(px(SEARCH_HEIGHT * s))
                        .flex_shrink_0()
                        .px(px(10.0 * s))
                        .flex()
                        .items_center()
                        .gap(px(6.0 * s))
                        .border_b_1()
                        .border_color(edge)
                        .child(
                            svg()
                                .path("titlebar/search.svg")
                                .size(px(13.0 * s))
                                .flex_shrink_0()
                                .text_color(p.muted),
                        )
                        .child(
                            div().flex_1().min_w_0().child(
                                Input::new(&self.input)
                                    .appearance(false)
                                    .bordered(false)
                                    .focus_bordered(false)
                                    .w_full()
                                    .p_0()
                                    .text_size(px(13.0 * s))
                                    .text_color(p.foreground)
                                    .placeholder_color(p.muted.opacity(0.6)),
                            ),
                        ),
                )
            })
            .child(
                div()
                    .id("chat-draft-project-rows")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .p(px(LIST_PADDING * s))
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .children(rows_view)
                    .when(empty, |list| {
                        list.child(
                            div()
                                .px(px(8.0 * s))
                                .py(px(8.0 * s))
                                .text_size(px(13.0 * s))
                                .text_color(p.muted)
                                .child(nothing),
                        )
                    }),
            )
    }
}
