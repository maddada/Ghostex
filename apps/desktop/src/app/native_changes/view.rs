//! The Changes view's state and behaviour: which project and scope it shows, loading and
//! refreshing the diff, the display switches, viewed and folded files, picking lines, comments,
//! reverts and the commit bar. Drawing is in render.rs, rows.rs and commit_bar.rs.
//!
//! CDXC:Changes 2026-10-25 DECISION:
//! User: "create a new sidepanel view that we can use for diffs … should be able to comment on lines". The answers that shaped it: its own Changes tab in the side panel (Expand gives it the whole work area), Unified/Split toggle with unified first, a flat file list above the diff that can be hidden to leave just the stream with sticky file headers, Against main (default) and Uncommitted as its scopes, line comments that go into the session's chat composer and then stay on their lines as Sent markers until those lines change, and Open in Files, copy, Viewed, keyboard navigation, revert, Commit/Create PR and the whitespace and wrap switches as its actions. Per-turn diffs were left for later.
//! SEE-ALSO: server/src/typed_operations/git_changes.rs (`changesDiff`, `changesRevert`), apps/desktop/src/app/native_changes_host.rs (the desktop's answers to `ChangesRequest`), apps/gpui-web/src/app/web_host/changes.rs (the web build's).

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Duration;

use futures::channel::oneshot;
use gpui::{
    App, AppContext as _, Context, Entity, FocusHandle, ListAlignment, ListOffset, ListState,
    Subscription, Task, Window, px,
};
use gpui_component::input::{InputEvent, TextareaState};
use serde_json::json;

use super::comments::{
    ChangesComment, CommentRange, CommentState, auto_resolve, now_ms, review_comment,
};
use super::model::{
    ChangesData, ChangesScope, CompareRefs, HunkLine, LineAnchor, LineKind, Row, build_rows,
};
use super::style::ChangesStyle;
use crate::app::gx_store::git::calls;
use crate::app::window::native_modal_kit::{ModalPalette, ModalSelect};

/// The project the view shows.
#[derive(Clone)]
pub(crate) struct ChangesTarget {
    /// The store's scoped project id (`remote:<machine>:<id>` for a remote project).
    pub(crate) project_key: String,
    /// The id gxserver knows the project by.
    pub(crate) rpc_project_id: String,
    pub(crate) remote: calls::Remote,
}

/// The store's key names the machine too, so two targets with the same key are one project.
impl PartialEq for ChangesTarget {
    fn eq(&self, other: &Self) -> bool {
        self.project_key == other.project_key && self.rpc_project_id == other.rpc_project_id
    }
}

/// What the app gives the view each frame.
#[derive(Clone)]
pub(crate) struct ChangesHostInfo {
    pub(crate) palette: ModalPalette,
    /// `(agent id, name)` of the agents that can write a commit message.
    pub(crate) agents: Vec<(String, String)>,
    pub(crate) default_agent_id: Option<String>,
    /// The saved Hide test files choice (`changesHideTestFiles`).
    pub(crate) hide_test_files: bool,
    /// The active project's Git hosting provider (for host-specific PR/MR words).
    pub(crate) git_provider: ghostex_gx_protocol::git_provider::GitHostProvider,
}

/// What an entry point asks the view to show when it opens it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ChangesPreset {
    pub(crate) scope: ChangesScope,
    pub(crate) action: Option<CommitAction>,
    /// A file to show (absolute, or relative to the project): the view picks Uncommitted when
    /// the file has uncommitted work and Against main otherwise, and scrolls to it.
    pub(crate) reveal: Option<String>,
    /// The project it is about ([`ChangesTarget::project_key`]); `None` for the one on screen.
    pub(crate) project_key: Option<String>,
}

impl ChangesPreset {
    /// Whether it may be shown over `target`. A commit bar made ready for one project must never
    /// stand under the changes of another.
    pub(crate) fn is_for(&self, target: Option<&ChangesTarget>) -> bool {
        let shown = target.map(|target| target.project_key.as_str());
        let asked = self.project_key.as_deref();
        asked.is_none() || asked == shown
    }
}

/// The commit bar's main button.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum CommitAction {
    #[default]
    Commit,
    CommitPush,
    CommitPushPr,
}

impl CommitAction {
    pub(crate) fn label(
        self,
        on_default_branch: bool,
        provider: ghostex_gx_protocol::git_provider::GitHostProvider,
    ) -> &'static str {
        let terms = provider.terms();
        match self {
            Self::Commit => "Commit",
            Self::CommitPush => "Commit & Push",
            Self::CommitPushPr if on_default_branch => terms.commit_push_create_new_branch_label,
            Self::CommitPushPr => terms.commit_push_create_label,
        }
    }

    pub(crate) fn short_label(
        self,
        provider: ghostex_gx_protocol::git_provider::GitHostProvider,
    ) -> &'static str {
        match self {
            Self::Commit => "Commit",
            Self::CommitPush => "Commit & Push",
            Self::CommitPushPr => provider.terms().commit_push_short_label,
        }
    }
}

/// What one repo of a project that spans several did on the last Commit (Q5276): what it did,
/// or git's reason it failed.
#[derive(Clone, Debug)]
pub(crate) struct RepoOutcome {
    pub(crate) name: String,
    pub(crate) rel: String,
    pub(crate) failed: bool,
    pub(crate) text: String,
}

/// The last Commit's list, one row per repo, shown over the commit bar until the next Commit. A
/// failed repo keeps its files picked; Try again commits them with the same message and action.
#[derive(Clone, Debug)]
pub(crate) struct RepoResults {
    pub(crate) project_key: String,
    pub(crate) rows: Vec<RepoOutcome>,
    pub(crate) message: String,
    pub(crate) action: CommitAction,
}

impl RepoResults {
    /// The list a `runGitShipWorkflow` answer for a project that spans several repos gives, or
    /// `None` for a one-repo answer.
    pub(crate) fn from_answer(
        project_key: &str,
        answer: &serde_json::Value,
        message: String,
        action: CommitAction,
    ) -> Option<Self> {
        if answer.get("multiRepo") != Some(&serde_json::Value::Bool(true)) {
            return None;
        }
        let rows = answer
            .get("repos")?
            .as_array()?
            .iter()
            .map(|repo| {
                let error = repo["error"].as_str().map(str::to_string);
                let mut done = Vec::new();
                if repo["committed"] == serde_json::Value::Bool(true) {
                    done.push("committed".to_string());
                }
                if repo["pushed"] == serde_json::Value::Bool(true) {
                    done.push("pushed".to_string());
                }
                if let Some(url) = repo["pullRequest"]["url"].as_str() {
                    let provider = repo["pullRequest"]["provider"]
                        .as_str()
                        .and_then(
                            ghostex_gx_protocol::git_provider::GitHostProvider::from_wire_name,
                        )
                        .or_else(|| {
                            ghostex_gx_protocol::git_provider::detect_provider_from_pr_url(url)
                        })
                        .unwrap_or_default();
                    done.push(format!("{} {url}", provider.terms().singular));
                }
                let text = match &error {
                    Some(error) if done.is_empty() => error.clone(),
                    Some(error) => format!("{}, then: {error}", capitalized(&done.join(", "))),
                    None if done.is_empty() => "Nothing to do".to_string(),
                    None => capitalized(&done.join(", ")),
                };
                RepoOutcome {
                    name: repo["name"].as_str().unwrap_or_default().to_string(),
                    rel: repo["rel"].as_str().unwrap_or_default().to_string(),
                    failed: error.is_some(),
                    text,
                }
            })
            .collect::<Vec<_>>();
        (!rows.is_empty()).then(|| Self {
            project_key: project_key.to_string(),
            rows,
            message,
            action,
        })
    }
}

fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// What the view asks the app to do.
pub(crate) enum ChangesRequest {
    Commit {
        project_key: String,
        action: CommitAction,
        message: String,
        agent_id: Option<String>,
        /// `None` commits every uncommitted file.
        file_paths: Option<Vec<String>>,
        /// On the default branch, a pull request first moves the work onto a new branch.
        new_branch: bool,
        /// The project spans several repos: one commit per repo, and the answer's list comes back
        /// to the view (`show_repo_results`).
        multi_repo: bool,
        /// Gets whether the commit went through.
        done: oneshot::Sender<bool>,
    },
    MultipleCommits {
        project_key: String,
        agent_id: Option<String>,
    },
    MergeIntoMain {
        project_key: String,
        message: String,
        agent_id: Option<String>,
        file_paths: Option<Vec<String>>,
        /// How many repos of a project that spans several the Merge reaches (its toast says
        /// "Merging 3 repos…"); 0 for one repo.
        repo_count: usize,
    },
    /// Adds `pill` after what is in the chat box of the session that owns the project, or pastes
    /// `text` (the full block) into its terminal; `done` gets where it went ("Claude's chat").
    Comment {
        text: String,
        pill: String,
        done: Box<dyn FnOnce(String, &mut App)>,
    },
    OpenInFiles {
        project_key: String,
        path: String,
        line: Option<u32>,
    },
    RevealFile {
        project_key: String,
        path: String,
    },
    /// The user picked the agent that writes commit messages (the app remembers it).
    AgentPicked(String),
    /// Something was copied (the app plays its copy sound).
    Copied,
    Toast {
        title: String,
        description: Option<String>,
        error: bool,
    },
    /// The user turned Hide test files on or off (the app saves `changesHideTestFiles`).
    HideTestFiles(bool),
    /// The working tree changed under the view (a revert): the app re-reads its Git numbers.
    WorkingTreeChanged {
        project_key: String,
    },
}

pub(crate) type ChangesHostFn = Rc<dyn Fn(ChangesRequest, &mut Window, &mut App)>;

/// A pending "are you sure" on a revert or a merge.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Confirm {
    RevertFile(String),
    RevertHunk(String, usize),
    Merge,
}

/// The open comment editor.
pub(crate) struct CommentEditor {
    pub(crate) range: CommentRange,
    pub(crate) input: Entity<TextareaState>,
}

/// The scope menu's page (Q5914 "In the scope menu").
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ScopePage {
    #[default]
    Scopes,
    Branches,
    Commits,
}

/// What a project keeps while the view shows another one.
#[derive(Default)]
struct ProjectMemory {
    scope: ChangesScope,
    compare_branch: Option<String>,
    compare_commit: Option<String>,
    collapsed: HashSet<String>,
    viewed: HashMap<String, u64>,
    comments: Vec<ChangesComment>,
    excluded: HashSet<String>,
    /// What the message box said: it is about that project's changes, so it never goes along.
    message: String,
}

pub(crate) struct ChangesView {
    pub(crate) host: ChangesHostFn,
    pub(crate) target: Option<ChangesTarget>,
    pub(crate) info: Option<ChangesHostInfo>,
    pub(crate) style: Option<ChangesStyle>,
    pub(crate) scope: ChangesScope,
    /// The branch `ChangesScope::Branch` compares against.
    pub(crate) compare_branch: Option<String>,
    /// The commit (full hash) `ChangesScope::Commit` shows.
    pub(crate) compare_commit: Option<String>,
    /// What the compare picker offers, read when it opens (`load_compare_refs`).
    pub(crate) compare_refs: Option<CompareRefs>,
    /// Why the compare picker could not be read; opening it again tries again.
    pub(crate) compare_refs_error: Option<String>,
    pub(crate) split: bool,
    pub(crate) wrap: bool,
    pub(crate) hide_whitespace: bool,
    /// Test files are left out of the list, the jump menu and the counts.
    pub(crate) hide_test_files: bool,
    /// The saved choice the host last handed over, so only a change to it (Settings, or this
    /// view's own toggle once saved) moves `hide_test_files`.
    saved_hide_test_files: Option<bool>,
    /// The file count's jump-to-file menu, and where its button is (window coordinates).
    pub(crate) jump_open: bool,
    pub(crate) jump_anchor: gpui::Bounds<gpui::Pixels>,
    /// The scope menu (Whole branch / Uncommitted only), and where its button is.
    pub(crate) scope_open: bool,
    /// Which page of the scope menu shows: the four scopes, or the branch or commit list.
    pub(crate) scope_page: ScopePage,
    /// The search field over the branch and commit lists.
    pub(crate) scope_filter: Option<Entity<TextareaState>>,
    pub(crate) scope_anchor: gpui::Bounds<gpui::Pixels>,
    pub(crate) data: Option<ChangesData>,
    pub(crate) loading: bool,
    pub(crate) error: Option<String>,
    load_generation: u64,
    pub(crate) collapsed: HashSet<String>,
    /// Viewed files, with the hash of the diff they had when marked: a file that changes again
    /// is no longer viewed.
    pub(crate) viewed: HashMap<String, u64>,
    pub(crate) rows: Vec<Row>,
    pub(crate) list: ListState,
    /// The Files zoom the diff rows were last measured at (`sync_files_zoom`).
    drawn_files_zoom: Option<f32>,
    pub(crate) comments: Vec<ChangesComment>,
    next_comment_id: u64,
    pub(crate) show_resolved: bool,
    /// The picked rows (anchor, head), always inside one hunk.
    pub(crate) selection: Option<(usize, usize)>,
    pub(crate) dragging: bool,
    pub(crate) editor: Option<CommentEditor>,
    pub(crate) message: Option<Entity<TextareaState>>,
    /// Until when the box may take the keyboard once it is drawn: it was asked for while the
    /// changes were still being read, and a box that is not on screen can't have it.
    pub(crate) message_wanted_until: Option<u64>,
    pub(crate) commit_action: CommitAction,
    pub(crate) agent_id: Option<String>,
    pub(crate) agent_select: ModalSelect,
    /// Uncommitted files left out of the next commit.
    pub(crate) excluded: HashSet<String>,
    pub(crate) commit_menu_open: bool,
    /// The last Commit's list in a project that spans several repos.
    pub(crate) repo_results: Option<RepoResults>,
    pub(crate) confirm: Option<Confirm>,
    /// The file whose header menu is open, and where it was asked for (view coordinates).
    pub(crate) file_menu: Option<(String, gpui::Point<gpui::Pixels>)>,
    /// The row the keyboard is on (a hunk header).
    pub(crate) cursor: Option<usize>,
    /// The file the user last moved into with J, K, ] or [; its header keeps its buttons showing.
    /// Only a key sets it, never a load, a scroll or a jump.
    pub(crate) key_file: Option<String>,
    /// The file header under the pointer (its path, and whether it is the pinned copy).
    pub(crate) hovered_header: Option<(String, bool)>,
    /// The pinned file header drawn on the last frame, so scroll ticks only repaint the view when
    /// the pinned header actually moves or changes.
    pub(crate) last_pinned_header: Option<(usize, gpui::Pixels)>,
    pub(crate) focus: FocusHandle,
    pub(crate) view_origin: gpui::Point<gpui::Pixels>,
    /// The view's width, so a menu opened near its right edge stays inside it.
    pub(crate) view_width: gpui::Pixels,
    /// The file an entry point asked to show, until the diff that has it arrives.
    pending_reveal: Option<String>,
    /// The file header row a jump scrolled to the top, to centre once the list has measured the
    /// rows around it (see `center_pending_file`).
    pending_center: Option<usize>,
    memory: HashMap<String, ProjectMemory>,
    /// The projects with a commit on its way.
    committing: HashSet<String>,
    last_render_ms: u64,
    _poll: Task<()>,
    _subscriptions: Vec<Subscription>,
}

const REFRESH_INTERVAL: Duration = Duration::from_secs(3);

impl ChangesView {
    pub(crate) fn new(host: ChangesHostFn, cx: &mut Context<Self>) -> Self {
        let poll = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(REFRESH_INTERVAL).await;
                let alive = this.update(cx, |this, cx| {
                    // Only while the view is on screen (drawn in the last few seconds).
                    if now_ms().saturating_sub(this.last_render_ms) < 4_000 && !this.loading {
                        this.load(false, cx);
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        });
        let list = ListState::new(0, ListAlignment::Top, px(800.0));
        let scroll_view = cx.entity().downgrade();
        list.set_scroll_handler(move |_, _, cx| {
            let scroll_view = scroll_view.clone();
            cx.defer(move |cx| {
                let _ = scroll_view.update(cx, |this, cx| this.after_list_scrolled(cx));
            });
        });
        Self {
            host,
            target: None,
            info: None,
            style: None,
            scope: ChangesScope::AgainstMain,
            compare_branch: None,
            compare_commit: None,
            compare_refs: None,
            compare_refs_error: None,
            split: false,
            wrap: true,
            hide_whitespace: false,
            hide_test_files: false,
            saved_hide_test_files: None,
            jump_open: false,
            key_file: None,
            hovered_header: None,
            last_pinned_header: None,
            jump_anchor: gpui::Bounds::default(),
            scope_open: false,
            scope_page: ScopePage::Scopes,
            scope_filter: None,
            scope_anchor: gpui::Bounds::default(),
            data: None,
            loading: false,
            error: None,
            load_generation: 0,
            collapsed: HashSet::new(),
            viewed: HashMap::new(),
            rows: Vec::new(),
            list,
            drawn_files_zoom: None,
            comments: Vec::new(),
            next_comment_id: 1,
            show_resolved: false,
            selection: None,
            dragging: false,
            editor: None,
            message: None,
            message_wanted_until: None,
            commit_action: CommitAction::Commit,
            agent_id: None,
            agent_select: ModalSelect::new(),
            excluded: HashSet::new(),
            commit_menu_open: false,
            repo_results: None,
            confirm: None,
            file_menu: None,
            cursor: None,
            focus: cx.focus_handle(),
            view_origin: gpui::Point::default(),
            view_width: gpui::Pixels::default(),
            pending_reveal: None,
            pending_center: None,
            memory: HashMap::new(),
            committing: HashSet::new(),
            last_render_ms: 0,
            _poll: poll,
            _subscriptions: Vec::new(),
        }
    }

    /// The app's per-frame hand-off: the project, the palette and agents, and an entry point's
    /// preset. True when something the view draws changed.
    pub(crate) fn sync(
        &mut self,
        target: Option<ChangesTarget>,
        info: ChangesHostInfo,
        preset: Option<ChangesPreset>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.last_render_ms = now_ms();
        let mut changed = false;
        if self.style.is_none()
            || self
                .info
                .as_ref()
                .is_none_or(|old| !same_palette(old, &info))
        {
            self.style = Some(ChangesStyle::resolve(info.palette));
            changed = true;
        }
        // A pick that is no longer offered (a cloud agent, a removed one) falls back to the default.
        if self
            .agent_id
            .as_ref()
            .is_none_or(|id| !info.agents.iter().any(|agent| &agent.0 == id))
        {
            self.agent_id = info
                .default_agent_id
                .clone()
                .or_else(|| info.agents.first().map(|agent| agent.0.clone()));
        }
        if self.saved_hide_test_files != Some(info.hide_test_files) {
            self.saved_hide_test_files = Some(info.hide_test_files);
            if self.hide_test_files != info.hide_test_files {
                self.apply_hide_test_files(info.hide_test_files);
                changed = true;
            }
        }
        self.info = Some(info);
        self.ensure_message_input(window, cx);
        if target != self.target {
            self.switch_target(target, window, cx);
            changed = true;
        }
        if let Some(preset) = preset {
            if let Some(path) = preset.reveal.clone() {
                self.pending_reveal = Some(path);
                self.try_reveal(cx);
            }
            if preset.reveal.is_none() && self.scope != preset.scope {
                self.scope = preset.scope;
                self.data = None;
                self.load(true, cx);
            }
            if let Some(action) = preset.action {
                self.commit_action = action;
                self.message_wanted_until = Some(now_ms() + 5_000);
            }
            changed = true;
        }
        changed
    }

    fn ensure_message_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.message.is_some() {
            return;
        }
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("Commit message (leave empty and the agent writes it)")
                .auto_grow(1, 6)
        });
        let subscription = cx.subscribe_in(
            &input,
            window,
            |this: &mut Self, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter {
                    secondary: true, ..
                } => this.run_commit(window, cx),
                InputEvent::Change | InputEvent::Focus | InputEvent::Blur => cx.notify(),
                _ => {}
            },
        );
        self._subscriptions.push(subscription);
        self.message = Some(input);
    }

    fn switch_target(
        &mut self,
        target: Option<ChangesTarget>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = self.message.clone();
        if let Some(old) = self.target.take() {
            let message = input
                .as_ref()
                .map(|input| input.read(cx).value().to_string());
            self.memory.insert(
                old.project_key,
                ProjectMemory {
                    scope: self.scope,
                    compare_branch: self.compare_branch.take(),
                    compare_commit: self.compare_commit.take(),
                    collapsed: std::mem::take(&mut self.collapsed),
                    viewed: std::mem::take(&mut self.viewed),
                    comments: std::mem::take(&mut self.comments),
                    excluded: std::mem::take(&mut self.excluded),
                    message: message.unwrap_or_default(),
                },
            );
        }
        let memory = target
            .as_ref()
            .and_then(|target| self.memory.remove(&target.project_key))
            .unwrap_or_default();
        self.scope = memory.scope;
        self.compare_branch = memory.compare_branch;
        self.compare_commit = memory.compare_commit;
        self.compare_refs = None;
        self.compare_refs_error = None;
        self.collapsed = memory.collapsed;
        self.viewed = memory.viewed;
        self.comments = memory.comments;
        self.excluded = memory.excluded;
        if let Some(input) = input {
            input.update(cx, |input, cx| input.set_value(memory.message, window, cx));
        }
        self.target = target;
        self.message_wanted_until = None;
        self.data = None;
        self.error = None;
        self.selection = None;
        self.editor = None;
        self.confirm = None;
        self.cursor = None;
        self.rows.clear();
        self.list.reset(0);
        self.load(true, cx);
    }

    /// Reads the diff. `reset` draws the loading state while it runs (a new project or scope);
    /// a background refresh keeps the current rows until something changed.
    pub(crate) fn load(&mut self, reset: bool, cx: &mut Context<Self>) {
        let Some(target) = self.target.clone() else {
            return;
        };
        self.load_generation += 1;
        let generation = self.load_generation;
        self.loading = true;
        if reset {
            cx.notify();
        }
        let mut params = self.scope_params();
        let previous_fp = (!reset)
            .then(|| self.data.as_ref().map(|data| data.fingerprint))
            .flatten();
        if !reset {
            if let Some(server_fp) = self
                .data
                .as_ref()
                .and_then(|data| data.server_fingerprint.as_deref())
            {
                params["ifNoneMatch"] = json!(server_fp);
            }
        }
        cx.spawn(async move |this, cx| {
            let answer = calls::git_action(
                target.remote.clone(),
                target.rpc_project_id.clone(),
                "changesDiff",
                params,
            )
            .await;

            enum LoadOutcome {
                NotRepo { git_missing: bool },
                Unchanged,
                Updated(ChangesData),
                Error(String),
            }

            let outcome = match answer {
                Ok(answer)
                    if answer.get("isRepo").and_then(serde_json::Value::as_bool) == Some(false) =>
                {
                    LoadOutcome::NotRepo {
                        git_missing: answer
                            .get("gitMissing")
                            .and_then(serde_json::Value::as_bool)
                            == Some(true),
                    }
                }
                Ok(answer)
                    if answer.get("unchanged").and_then(serde_json::Value::as_bool)
                        == Some(true) =>
                {
                    LoadOutcome::Unchanged
                }
                Ok(answer) => {
                    // Fingerprint check and full patch parse run off the UI thread so large diffs
                    // never drop frames on 3-second refreshes.
                    let parsed =
                        cx.background_executor()
                            .spawn(async move {
                                ChangesData::from_answer_if_changed(&answer, previous_fp)
                            })
                            .await;
                    match parsed {
                        Some(data) => LoadOutcome::Updated(data),
                        None => LoadOutcome::Unchanged,
                    }
                }
                Err(error) => LoadOutcome::Error(error.message),
            };

            let _ = this.update(cx, |this, cx| {
                if generation != this.load_generation {
                    return;
                }
                this.loading = false;
                let mut should_notify = reset;
                match outcome {
                    LoadOutcome::NotRepo { git_missing } => {
                        this.error = Some(
                            if git_missing {
                                "Git is not installed. Install it to see changes here."
                            } else {
                                "This project is not a Git repository."
                            }
                            .to_string(),
                        );
                        this.data = None;
                        this.rebuild_rows();
                        should_notify = true;
                    }
                    LoadOutcome::Unchanged => {
                        if this.error.take().is_some() {
                            should_notify = true;
                        }
                        if this.pending_reveal.is_some() {
                            this.try_reveal(cx);
                            should_notify = true;
                        }
                    }
                    LoadOutcome::Updated(mut data) => {
                        this.error = None;
                        auto_resolve(&mut this.comments, &data);
                        let live: HashSet<&str> =
                            data.uncommitted_paths.iter().map(String::as_str).collect();
                        this.excluded.retain(|path| live.contains(path.as_str()));
                        data.set_test_files_hidden(this.hide_test_files);
                        this.data = Some(data);
                        this.forget_stale_viewed();
                        this.rebuild_rows();
                        this.try_reveal(cx);
                        should_notify = true;
                    }
                    LoadOutcome::Error(message) => {
                        if this.error.as_deref() != Some(message.as_str()) {
                            this.error = Some(message);
                            should_notify = true;
                        }
                    }
                }
                if should_notify {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn forget_stale_viewed(&mut self) {
        let Some(data) = &self.data else {
            return;
        };
        let hashes: HashMap<&str, u64> = data
            .all_files()
            .map(|file| (file.path.as_str(), file_hash(file)))
            .collect();
        self.viewed
            .retain(|path, hash| hashes.get(path.as_str()) == Some(hash));
    }

    /// Runs after the diff list scrolled. A header that scrolls away never hears the pointer leave
    /// it; only repaint the view when hover state or the pinned header actually changed.
    ///
    /// CDXC:Changes 2026-12-15 WHY: GPUI calls a list's scroll handler while it still holds the
    /// list's state mutably, so reading the scroll position there (`pinned_file_header` reads
    /// `logical_scroll_top`) panicked with "RefCell already mutably borrowed" (GitHub #1632). The
    /// handler defers this to after the scroll; never read or change `self.list` inside it.
    pub(crate) fn after_list_scrolled(&mut self, cx: &mut Context<Self>) {
        let cleared_hover = self.hovered_header.take().is_some();
        let next_pinned = self.pinned_file_header();
        if cleared_hover || next_pinned != self.last_pinned_header {
            cx.notify();
        }
    }

    /// Lays the rows out again, keeping the scroll position on the same row where it can.
    pub(crate) fn rebuild_rows(&mut self) {
        let top = self.list.logical_scroll_top();
        let anchor_row = self.rows.get(top.item_ix).copied();
        let Some(data) = &self.data else {
            self.rows.clear();
            self.list.reset(0);
            return;
        };
        let mut comments_after: HashMap<LineAnchor, Vec<u64>> = HashMap::new();
        for comment in &self.comments {
            if comment.is_open() || self.show_resolved {
                comments_after
                    .entry(comment.range.after.clone())
                    .or_default()
                    .push(comment.id);
            }
        }
        let mut collapsed = self.collapsed.clone();
        collapsed.extend(self.viewed.keys().cloned());
        let editor_after = self.editor.as_ref().map(|editor| &editor.range.after);
        self.rows = build_rows(data, self.split, &collapsed, &comments_after, editor_after);
        self.list.reset(self.rows.len());
        let restored = anchor_row
            .and_then(|row| self.rows.iter().position(|candidate| *candidate == row))
            .unwrap_or(0);
        if restored > 0 {
            self.list.scroll_to(ListOffset {
                item_ix: restored,
                offset_in_item: top.offset_in_item,
            });
        }
        if self
            .selection
            .is_some_and(|(a, b)| a.max(b) >= self.rows.len())
        {
            self.selection = None;
        }
    }

    /// Shows the file an entry point asked for once a diff is loaded: on Uncommitted when the file
    /// has uncommitted work, otherwise on Against main, scrolled to its header.
    fn try_reveal(&mut self, cx: &mut Context<Self>) {
        let Some(wanted) = self.pending_reveal.clone() else {
            return;
        };
        let Some(data) = &self.data else {
            return;
        };
        let matches = |path: &str| {
            wanted == path
                || wanted
                    .strip_suffix(path)
                    .is_some_and(|rest| rest.ends_with('/') || rest.ends_with('\\'))
        };
        let uncommitted = data.uncommitted_paths.iter().any(|path| matches(path));
        let want_scope = if uncommitted {
            ChangesScope::Uncommitted
        } else {
            ChangesScope::AgainstMain
        };
        if self.scope != want_scope {
            self.set_scope(want_scope, cx);
            return;
        }
        self.pending_reveal = None;
        // A test file asked for by name shows the tests here, without changing the saved choice.
        if data
            .hidden_tests
            .iter()
            .any(|(_, file)| matches(&file.path))
        {
            self.apply_hide_test_files(false);
        }
        let Some(data) = &self.data else {
            return;
        };
        if let Some(path) = data
            .files
            .iter()
            .find(|file| matches(&file.path))
            .map(|file| file.path.clone())
        {
            self.collapsed.remove(&path);
            self.viewed.remove(&path);
            self.rebuild_rows();
            self.scroll_to_file(&path, cx);
        }
    }

    pub(crate) fn set_scope(&mut self, scope: ChangesScope, cx: &mut Context<Self>) {
        if self.scope == scope {
            return;
        }
        self.scope = scope;
        self.data = None;
        self.selection = None;
        self.editor = None;
        self.rows.clear();
        self.list.reset(0);
        self.load(true, cx);
    }

    /// The scope as `changesDiff` and `changesRevert` take it, with the branch or commit picked.
    fn scope_params(&self) -> serde_json::Value {
        let mut params = json!({
            "scope": self.scope.wire(),
            "ignoreWhitespace": self.hide_whitespace,
        });
        match (self.scope, &self.compare_branch, &self.compare_commit) {
            (ChangesScope::Branch, Some(branch), _) => {
                params["compareBranch"] = json!(branch);
            }
            (ChangesScope::Commit, _, Some(commit)) => {
                params["commit"] = json!(commit);
            }
            // A branch or commit scope with nothing picked shows the whole branch.
            (ChangesScope::Branch | ChangesScope::Commit, _, _) => {
                params["scope"] = json!(ChangesScope::AgainstMain.wire());
            }
            _ => {}
        }
        params
    }

    /// Compares against `branch` (Q5407).
    pub(crate) fn compare_with_branch(&mut self, branch: String, cx: &mut Context<Self>) {
        self.compare_branch = Some(branch);
        self.scope = ChangesScope::AgainstMain;
        self.set_scope(ChangesScope::Branch, cx);
    }

    /// Shows the one commit `sha` (Q5407).
    pub(crate) fn show_commit(&mut self, sha: String, cx: &mut Context<Self>) {
        self.compare_commit = Some(sha);
        self.scope = ChangesScope::AgainstMain;
        self.set_scope(ChangesScope::Commit, cx);
    }

    /// Opens the scope menu's branch or commit list, with its search field focused.
    pub(crate) fn open_scope_page(
        &mut self,
        page: ScopePage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.scope_page = page;
        let input = match self.scope_filter.clone() {
            Some(input) => input,
            None => {
                let input = cx.new(|cx| {
                    TextareaState::new(window, cx)
                        .placeholder("Find")
                        .auto_grow(1, 1)
                });
                let subscription = cx.subscribe_in(
                    &input,
                    window,
                    |_: &mut Self, _, event: &InputEvent, _, cx| {
                        if matches!(event, InputEvent::Change) {
                            cx.notify();
                        }
                    },
                );
                self._subscriptions.push(subscription);
                self.scope_filter = Some(input.clone());
                input
            }
        };
        input.update(cx, |input, cx| input.set_value("", window, cx));
        input.update(cx, |input, cx| input.focus(window, cx));
        if self.compare_refs.is_none() {
            self.compare_refs_error = None;
            self.load_compare_refs(cx);
        }
        cx.notify();
    }

    /// What the scope menu's search field holds, lower-cased.
    pub(crate) fn scope_filter_text(&self, cx: &gpui::App) -> String {
        self.scope_filter
            .as_ref()
            .map(|input| input.read(cx).value().trim().to_lowercase())
            .unwrap_or_default()
    }

    /// The scope button's words: the scope, or the branch or commit it shows.
    pub(crate) fn scope_button_label(&self) -> String {
        match (self.scope, &self.compare_branch, &self.compare_commit) {
            (ChangesScope::Branch, Some(branch), _) => format!("vs {branch}"),
            (ChangesScope::Commit, _, Some(commit)) => commit.chars().take(7).collect(),
            (scope, _, _) => scope.label().to_string(),
        }
    }

    /// Reads the branches and commits the compare picker offers (`changesRefs`).
    pub(crate) fn load_compare_refs(&mut self, cx: &mut Context<Self>) {
        let Some(target) = self.target.clone() else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let answer = calls::git_action(
                target.remote.clone(),
                target.rpc_project_id.clone(),
                "changesRefs",
                json!({}),
            )
            .await;
            let _ = this.update(cx, |this, cx| {
                if this.target.as_ref().map(|t| &t.project_key) != Some(&target.project_key) {
                    return;
                }
                match answer {
                    Ok(answer) => this.compare_refs = Some(CompareRefs::from_answer(&answer)),
                    Err(error) => this.compare_refs_error = Some(error.message),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn set_split(&mut self, split: bool, cx: &mut Context<Self>) {
        self.split = split;
        self.selection = None;
        self.rebuild_rows();
        cx.notify();
    }

    pub(crate) fn set_hide_whitespace(&mut self, hide: bool, cx: &mut Context<Self>) {
        self.hide_whitespace = hide;
        self.load(false, cx);
        cx.notify();
    }

    /// The toolbar's Hide test files toggle and the "N test files hidden" line: switches the
    /// view now and asks the app to remember the choice.
    pub(crate) fn set_hide_test_files(
        &mut self,
        hide: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.apply_hide_test_files(hide);
        (self.host)(ChangesRequest::HideTestFiles(hide), window, cx);
        cx.notify();
    }

    fn apply_hide_test_files(&mut self, hide: bool) {
        self.hide_test_files = hide;
        let Some(data) = &mut self.data else {
            return;
        };
        data.set_test_files_hidden(hide);
        self.selection = None;
        self.cursor = None;
        if hide
            && self
                .editor
                .as_ref()
                .is_some_and(|editor| super::test_files::is_test_file(&editor.range.file))
        {
            self.editor = None;
        }
        self.rebuild_rows();
    }

    pub(crate) fn toggle_collapsed(&mut self, path: &str, cx: &mut Context<Self>) {
        if self.viewed.remove(path).is_some() {
            self.collapsed.remove(path);
        } else if !self.collapsed.remove(path) {
            self.collapsed.insert(path.to_string());
        }
        self.selection = None;
        self.rebuild_rows();
        cx.notify();
    }

    pub(crate) fn toggle_viewed(&mut self, path: &str, cx: &mut Context<Self>) {
        if self.viewed.remove(path).is_none() {
            let hash = self
                .data
                .as_ref()
                .and_then(|data| data.files.iter().find(|file| file.path == path))
                .map(file_hash);
            if let Some(hash) = hash {
                self.viewed.insert(path.to_string(), hash);
            }
        }
        self.collapsed.remove(path);
        self.rebuild_rows();
        cx.notify();
    }

    pub(crate) fn set_all_collapsed(&mut self, collapsed: bool, cx: &mut Context<Self>) {
        self.collapsed.clear();
        if collapsed && let Some(data) = &self.data {
            self.collapsed
                .extend(data.files.iter().map(|file| file.path.clone()));
        }
        self.rebuild_rows();
        cx.notify();
    }

    pub(crate) fn all_collapsed(&self) -> bool {
        self.data.as_ref().is_some_and(|data| {
            !data.files.is_empty()
                && data.files.iter().all(|file| {
                    self.collapsed.contains(&file.path) || self.viewed.contains_key(&file.path)
                })
        })
    }

    pub(crate) fn scroll_to_file(&mut self, path: &str, cx: &mut Context<Self>) {
        let Some(data) = &self.data else {
            return;
        };
        let Some(index) = data.files.iter().position(|file| file.path == path) else {
            return;
        };
        if let Some(row) = self.rows.iter().position(|row| *row == Row::File(index)) {
            self.list.scroll_to(ListOffset {
                item_ix: row,
                offset_in_item: px(0.0),
            });
            self.cursor = Some(row);
        }
        cx.notify();
    }

    /// Picking a file in the jump menu: unfolds it (a folded or viewed file) and scrolls its
    /// header to the middle of the view.
    ///
    /// CDXC:Changes 2026-10-27 DECISION: User: "selecting a file here in changes view should expand it and scroll to center it's top in the view". The header lands centred, or as near as the top and the end of the diff allow; ] and [ still put the header at the top.
    pub(crate) fn jump_to_file(&mut self, path: &str, cx: &mut Context<Self>) {
        let was_viewed = self.viewed.remove(path).is_some();
        if self.collapsed.remove(path) || was_viewed {
            self.selection = None;
            self.rebuild_rows();
        }
        self.scroll_to_file(path, cx);
        self.pending_center = self.cursor;
    }

    /// Runs after the list's layout, which measured the rows around the header a jump put at
    /// the top: scrolls it down to the middle, then draws again.
    pub(crate) fn center_pending_file(&mut self, cx: &mut Context<Self>) {
        let Some(row) = self.pending_center.take() else {
            return;
        };
        let Some(header) = self.list.bounds_for_item(row) else {
            return;
        };
        let viewport = self.list.viewport_bounds();
        let room_below = self
            .rows
            .len()
            .checked_sub(1)
            .and_then(|last| self.list.bounds_for_item(last))
            .map(|last| f32::from(last.bottom() - viewport.bottom()));
        let delta = center_scroll_delta(
            f32::from(header.top() - viewport.top()),
            f32::from(header.size.height),
            f32::from(viewport.size.height),
            f32::from(-self.list.scroll_px_offset_for_scrollbar().y),
            room_below,
        );
        if delta.abs() >= 0.5 {
            self.list.scroll_by(px(delta));
            cx.notify();
        }
    }

    // -- Picking lines ------------------------------------------------------------------------

    /// The hunk lines of `row` (one, or two in a split row).
    pub(crate) fn row_lines(&self, row: usize) -> Vec<(usize, &HunkLine)> {
        let Some(data) = &self.data else {
            return Vec::new();
        };
        match self.rows.get(row) {
            Some(Row::Line(file, hunk, line)) => data.files[*file].hunks[*hunk]
                .lines
                .get(*line)
                .map(|line| vec![(*file, line)])
                .unwrap_or_default(),
            Some(Row::Split(file, hunk, left, right)) => {
                let lines = &data.files[*file].hunks[*hunk].lines;
                let mut out = Vec::new();
                for index in [left, right].into_iter().flatten() {
                    // A context line fills both sides of its row; take it once.
                    if out
                        .iter()
                        .any(|(_, line): &(usize, &HunkLine)| std::ptr::eq(*line, &lines[*index]))
                    {
                        continue;
                    }
                    out.push((*file, &lines[*index]));
                }
                out
            }
            _ => Vec::new(),
        }
    }

    fn row_hunk(&self, row: usize) -> Option<(usize, usize)> {
        match self.rows.get(row)? {
            Row::Line(file, hunk, _) | Row::Split(file, hunk, _, _) => Some((*file, *hunk)),
            Row::Hunk(file, hunk) => Some((*file, *hunk)),
            _ => None,
        }
    }

    pub(crate) fn begin_selection(&mut self, row: usize, extend: bool, cx: &mut Context<Self>) {
        if self.row_lines(row).is_empty() {
            return;
        }
        match (extend, self.selection) {
            (true, Some((anchor, _))) if self.row_hunk(anchor) == self.row_hunk(row) => {
                self.selection = Some((anchor, row));
            }
            _ => self.selection = Some((row, row)),
        }
        self.dragging = true;
        cx.notify();
    }

    pub(crate) fn extend_selection(&mut self, row: usize, cx: &mut Context<Self>) {
        let Some((anchor, head)) = self.selection else {
            return;
        };
        if !self.dragging || head == row || self.row_lines(row).is_empty() {
            return;
        }
        if self.row_hunk(anchor) != self.row_hunk(row) {
            return;
        }
        self.selection = Some((anchor, row));
        cx.notify();
    }

    pub(crate) fn end_selection(&mut self) {
        self.dragging = false;
    }

    pub(crate) fn row_selected(&self, row: usize) -> bool {
        self.selection
            .is_some_and(|(a, b)| (a.min(b)..=a.max(b)).contains(&row))
    }

    /// The picked lines in order, and the file they are in.
    fn selected_lines(&self) -> Option<(usize, Vec<&HunkLine>)> {
        let (a, b) = self.selection?;
        let mut file_index = None;
        let mut lines = Vec::new();
        for row in a.min(b)..=a.max(b) {
            for (file, line) in self.row_lines(row) {
                file_index = Some(file);
                lines.push(line);
            }
        }
        if self.split {
            // Removed lines read before the lines that replaced them.
            lines.sort_by_key(|line| match line.kind {
                LineKind::Removed => (line.old.unwrap_or(0), 0),
                _ => (line.new.unwrap_or(0), 1),
            });
        }
        Some((file_index?, lines))
    }

    /// ⌘C over picked lines: their text, without numbers or markers.
    pub(crate) fn copy_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some((_, lines)) = self.selected_lines() else {
            return false;
        };
        let text = lines
            .iter()
            .map(|line| line.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
        (self.host)(ChangesRequest::Copied, window, cx);
        true
    }

    // -- Comments -----------------------------------------------------------------------------

    pub(crate) fn open_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((file_index, lines)) = self.selected_lines() else {
            return;
        };
        let Some(file) = self
            .data
            .as_ref()
            .and_then(|data| data.files.get(file_index))
        else {
            return;
        };
        let Some(range) = CommentRange::from_lines(file, &lines) else {
            return;
        };
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("Add a comment for the agent…")
                .auto_grow(2, 10)
        });
        let subscription = cx.subscribe_in(
            &input,
            window,
            |this: &mut Self, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter {
                    secondary: true, ..
                } => this.save_comment(window, cx),
                InputEvent::Change => cx.notify(),
                _ => {}
            },
        );
        self._subscriptions.push(subscription);
        input.update(cx, |input, cx| input.focus(window, cx));
        self.editor = Some(CommentEditor { range, input });
        self.selection = None;
        self.rebuild_rows();
        cx.notify();
    }

    pub(crate) fn cancel_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editor.take().is_some() {
            self.rebuild_rows();
            window.focus(&self.focus, cx);
            cx.notify();
        }
    }

    pub(crate) fn save_comment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.as_ref() else {
            return;
        };
        let text = editor.input.read(cx).value().trim().to_string();
        if text.is_empty() {
            return;
        }
        let Some(editor) = self.editor.take() else {
            return;
        };
        let id = self.next_comment_id;
        self.next_comment_id += 1;
        let comment = review_comment(&editor.range, &text, self.scope);
        self.comments.push(ChangesComment {
            id,
            range: editor.range,
            text,
            state: CommentState::Sent { at_ms: now_ms() },
            target: String::new(),
        });
        self.rebuild_rows();
        window.focus(&self.focus, cx);
        cx.notify();
        crate::app::native_achievements::note_achievement("eagle-eye", cx);
        let view = cx.weak_entity();
        (self.host)(
            ChangesRequest::Comment {
                text: comment.block(),
                pill: comment.reference(),
                // The host may answer before this update returns (the page inserts at once).
                done: Box::new(move |target, cx| {
                    cx.defer(move |cx| {
                        let _ = view.update(cx, |this, cx| {
                            if let Some(comment) =
                                this.comments.iter_mut().find(|comment| comment.id == id)
                            {
                                comment.target = target;
                            }
                            cx.notify();
                        });
                    });
                }),
            },
            window,
            cx,
        );
    }

    pub(crate) fn resolve_comment(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some(comment) = self.comments.iter_mut().find(|comment| comment.id == id) {
            comment.state = CommentState::Resolved { auto: false };
        }
        self.rebuild_rows();
        cx.notify();
    }

    pub(crate) fn delete_comment(&mut self, id: u64, cx: &mut Context<Self>) {
        self.comments.retain(|comment| comment.id != id);
        self.rebuild_rows();
        cx.notify();
    }

    pub(crate) fn resolved_count(&self) -> usize {
        self.comments
            .iter()
            .filter(|comment| !comment.is_open())
            .count()
    }

    pub(crate) fn toggle_show_resolved(&mut self, cx: &mut Context<Self>) {
        self.show_resolved = !self.show_resolved;
        self.rebuild_rows();
        cx.notify();
    }

    // -- Revert -------------------------------------------------------------------------------

    pub(crate) fn revert(&mut self, confirm: Confirm, window: &mut Window, cx: &mut Context<Self>) {
        let Some(target) = self.target.clone() else {
            return;
        };
        let Some(data) = &self.data else {
            return;
        };
        let (path, hunk) = match &confirm {
            Confirm::RevertFile(path) => (path.clone(), None),
            Confirm::RevertHunk(path, index) => {
                let raw = data
                    .files
                    .iter()
                    .find(|file| &file.path == path)
                    .and_then(|file| file.hunks.get(*index))
                    .map(|hunk| hunk.raw.clone());
                (path.clone(), raw)
            }
            Confirm::Merge => return,
        };
        self.confirm = None;
        let mut params = self.scope_params();
        params["filePath"] = json!(path);
        params["hunk"] = json!(hunk);
        let host = self.host.clone();
        let project_key = target.project_key.clone();
        let window_handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            let result = calls::git_action(
                target.remote,
                target.rpc_project_id,
                "changesRevert",
                params,
            )
            .await;
            let _ = this.update(cx, |this, cx| {
                this.load(false, cx);
            });
            let _ = window_handle.update(cx, |_, window, cx| {
                let request = match result {
                    Ok(_) => ChangesRequest::WorkingTreeChanged { project_key },
                    Err(error) => ChangesRequest::Toast {
                        title: "Could not revert".to_string(),
                        description: Some(error.message),
                        error: true,
                    },
                };
                host(request, window, cx);
            });
        })
        .detach();
        cx.notify();
    }

    // -- Commit -------------------------------------------------------------------------------

    /// The uncommitted files the next commit takes, or `None` for all of them.
    fn commit_paths(&self) -> Option<Vec<String>> {
        let data = self.data.as_ref()?;
        if self.excluded.is_empty() {
            return None;
        }
        Some(
            data.uncommitted_paths
                .iter()
                .filter(|path| !self.excluded.contains(*path))
                .cloned()
                .collect(),
        )
    }

    pub(crate) fn commit_count(&self) -> usize {
        self.data.as_ref().map_or(0, |data| {
            data.uncommitted_paths
                .iter()
                .filter(|path| !self.excluded.contains(*path))
                .count()
        })
    }

    pub(crate) fn toggle_included(&mut self, path: &str, cx: &mut Context<Self>) {
        if !self.excluded.remove(path) {
            self.excluded.insert(path.to_string());
        }
        cx.notify();
    }

    pub(crate) fn include_all(&mut self, cx: &mut Context<Self>) {
        self.excluded.clear();
        cx.notify();
    }

    fn take_message(&mut self, window: &mut Window, cx: &mut Context<Self>) -> String {
        let Some(input) = self.message.clone() else {
            return String::new();
        };
        let message = input.read(cx).value().to_string();
        input.update(cx, |input, cx| input.set_value("", window, cx));
        trim_trailing_spaces(&message)
    }

    pub(crate) fn run_commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(target) = self.target.clone() else {
            return;
        };
        if self.commit_count() == 0 {
            return;
        }
        let multi_repo = self.is_multi_repo();
        // A project that spans several repos commits on each repo's own branch; there is no
        // single default branch to move off.
        let new_branch = !multi_repo
            && self.commit_action == CommitAction::CommitPushPr
            && self
                .data
                .as_ref()
                .is_some_and(|data| data.on_default_branch);
        if self.is_committing() {
            return;
        }
        let file_paths = self.commit_paths();
        let typed = self
            .message
            .as_ref()
            .map(|input| input.read(cx).value().to_string())
            .unwrap_or_default();
        let message = trim_trailing_spaces(&typed);
        self.commit_menu_open = false;
        self.repo_results = None;
        let done = self.wait_for_commit(target.project_key.clone(), typed, window, cx);
        (self.host)(
            ChangesRequest::Commit {
                project_key: target.project_key,
                action: self.commit_action,
                message,
                agent_id: self.agent_id.clone(),
                file_paths,
                new_branch,
                multi_repo,
                done,
            },
            window,
            cx,
        );
        cx.notify();
    }

    /// A commit of the shown project is on its way: Commit waits for it.
    pub(crate) fn is_committing(&self) -> bool {
        self.target
            .as_ref()
            .is_some_and(|target| self.committing.contains(&target.project_key))
    }

    /// Marks a commit of the project as on its way until the returned sender answers or is dropped,
    /// then empties the message box if that committed what it still says.
    fn wait_for_commit(
        &mut self,
        project_key: String,
        sent: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> oneshot::Sender<bool> {
        let (done, ended) = oneshot::channel();
        self.committing.insert(project_key.clone());
        cx.spawn_in(window, async move |this, cx| {
            let ended = ended.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.committing.remove(&project_key);
                let shown = this.target.as_ref().map(|target| &target.project_key);
                if shown != Some(&project_key) {
                    if let Some(memory) = this.memory.get_mut(&project_key)
                        && message_was_committed(&memory.message, &sent, ended)
                    {
                        memory.message.clear();
                    }
                } else if let Some(input) = this.message.clone() {
                    let shown = input.read(cx).value().to_string();
                    if message_was_committed(&shown, &sent, ended) {
                        input.update(cx, |input, cx| input.set_value("", window, cx));
                    }
                }
                cx.notify();
            });
        })
        .detach();
        done
    }

    /// Some repo of a project that spans several has commits Merge would bring in (or the
    /// gxserver does not say, so Merge stays offered).
    pub(crate) fn has_commits_to_merge(&self) -> bool {
        self.data.as_ref().is_some_and(|data| {
            data.repos
                .iter()
                .any(|repo| repo.to_merge.is_none_or(|count| count > 0))
        })
    }

    /// The repos a Merge reaches: those with commits to bring in, and those the Merge commits
    /// files in first (a path is in the repo with the longest `rel` in front of it).
    fn merge_repo_count(&self) -> usize {
        let Some(data) = self.data.as_ref() else {
            return 0;
        };
        let committed: Vec<&String> = data
            .uncommitted_paths
            .iter()
            .filter(|path| !self.excluded.contains(*path))
            .collect();
        let repo_of = |path: &str| {
            data.repos
                .iter()
                .enumerate()
                .filter(|(_, repo)| {
                    repo.rel.is_empty() || path.starts_with(&format!("{}/", repo.rel))
                })
                .max_by_key(|(_, repo)| repo.rel.len())
                .map(|(index, _)| index)
        };
        let mut reached = vec![false; data.repos.len()];
        for (index, repo) in data.repos.iter().enumerate() {
            reached[index] = repo.to_merge.is_none_or(|count| count > 0);
        }
        for path in committed {
            if let Some(index) = repo_of(path) {
                reached[index] = true;
            }
        }
        reached.into_iter().filter(|reached| *reached).count()
    }

    /// The project spans several repos (`changesDiff` answered `multiRepo`).
    pub(crate) fn is_multi_repo(&self) -> bool {
        self.data
            .as_ref()
            .is_some_and(|data| !data.repos.is_empty())
    }

    /// How many repos the next Commit makes a commit in.
    pub(crate) fn commit_repo_count(&self) -> usize {
        let Some(data) = self.data.as_ref() else {
            return 0;
        };
        let picked: Vec<String> = data
            .uncommitted_paths
            .iter()
            .filter(|path| !self.excluded.contains(*path))
            .cloned()
            .collect();
        data.repo_count(&picked)
    }

    /// The app's answer to a Commit in a project that spans several repos.
    pub(crate) fn show_repo_results(&mut self, results: RepoResults, cx: &mut Context<Self>) {
        if self
            .target
            .as_ref()
            .map(|target| target.project_key.as_str())
            != Some(results.project_key.as_str())
        {
            return;
        }
        self.repo_results = Some(results);
        cx.notify();
    }

    /// Try again on a repo whose commit failed: its picked files, with the message and action the
    /// failed Commit had.
    pub(crate) fn retry_repo(&mut self, rel: &str, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(target), Some(data), Some(results)) = (
            self.target.clone(),
            self.data.as_ref(),
            self.repo_results.clone(),
        ) else {
            return;
        };
        let Some(repo) = data.repos.iter().position(|repo| repo.rel == rel) else {
            return;
        };
        let file_paths: Vec<String> = data
            .uncommitted_paths
            .iter()
            .filter(|path| !self.excluded.contains(*path) && data.repo_index(path) == Some(repo))
            .cloned()
            .collect();
        // A push or pull request that failed after the commit has no files left to commit; the
        // retry then only sends.
        let file_paths = (!file_paths.is_empty()).then_some(file_paths);
        if file_paths.is_none() && results.action == CommitAction::Commit {
            self.repo_results = None;
            cx.notify();
            return;
        }
        self.repo_results = None;
        (self.host)(
            ChangesRequest::Commit {
                project_key: target.project_key,
                action: results.action,
                message: results.message,
                agent_id: self.agent_id.clone(),
                file_paths: Some(file_paths.unwrap_or_default()),
                new_branch: false,
                multi_repo: true,
                done: oneshot::channel().0,
            },
            window,
            cx,
        );
        cx.notify();
    }

    pub(crate) fn run_multiple_commits(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(target) = self.target.clone() else {
            return;
        };
        self.commit_menu_open = false;
        (self.host)(
            ChangesRequest::MultipleCommits {
                project_key: target.project_key,
                agent_id: self.agent_id.clone(),
            },
            window,
            cx,
        );
        cx.notify();
    }

    pub(crate) fn run_merge(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(target) = self.target.clone() else {
            return;
        };
        self.confirm = None;
        self.commit_menu_open = false;
        let file_paths = self.commit_paths();
        let repo_count = self.merge_repo_count();
        let message = self.take_message(window, cx);
        (self.host)(
            ChangesRequest::MergeIntoMain {
                project_key: target.project_key,
                message,
                agent_id: self.agent_id.clone(),
                file_paths,
                repo_count,
            },
            window,
            cx,
        );
        cx.notify();
    }

    /// Merge into main is offered whenever the branch is not the default branch.
    pub(crate) fn can_merge(&self) -> bool {
        self.data.as_ref().is_some_and(|data| {
            data.branch.is_some() && data.default_branch.is_some() && !data.on_default_branch
        })
    }

    // -- Keyboard -----------------------------------------------------------------------------

    /// Moves the cursor to the next (or previous) row matching `stop`, and scrolls to it.
    pub(crate) fn step(
        &mut self,
        forward: bool,
        stop: impl Fn(&Row) -> bool,
        cx: &mut Context<Self>,
    ) {
        let start = self
            .cursor
            .unwrap_or_else(|| self.list.logical_scroll_top().item_ix);
        let found = if forward {
            (start + 1..self.rows.len()).find(|index| stop(&self.rows[*index]))
        } else {
            (0..start).rev().find(|index| stop(&self.rows[*index]))
        };
        if let Some(row) = found {
            self.cursor = Some(row);
            self.key_file = self.current_file();
            self.list.scroll_to(ListOffset {
                item_ix: row,
                offset_in_item: px(0.0),
            });
            cx.notify();
        }
    }

    /// The file the cursor (or the top of the view) is in.
    pub(crate) fn current_file(&self) -> Option<String> {
        let start = self
            .cursor
            .unwrap_or_else(|| self.list.logical_scroll_top().item_ix);
        let data = self.data.as_ref()?;
        (0..=start.min(self.rows.len().saturating_sub(1)))
            .rev()
            .find_map(|index| match self.rows.get(index) {
                Some(Row::File(file)) => data.files.get(*file).map(|file| file.path.clone()),
                _ => None,
            })
    }

    /// `c`: comment on the hunk under the cursor (its first changed line).
    pub(crate) fn comment_at_cursor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.selection.is_none() {
            let start = self
                .cursor
                .unwrap_or_else(|| self.list.logical_scroll_top().item_ix);
            let row = (start..self.rows.len()).find(|row| {
                self.row_lines(*row)
                    .iter()
                    .any(|(_, line)| line.kind != LineKind::Context)
            });
            let Some(row) = row else {
                return;
            };
            self.selection = Some((row, row));
        }
        self.open_editor(window, cx);
    }
}

/// How far to scroll (positive scrolls down) so a header `top` pixels below the view's top sits
/// in the middle of a `viewport`-tall view, held back by the content there is to scroll:
/// `above` pixels above the view's top and `below` under its bottom (`None` when the end is
/// further than the list has measured, so there is room enough).
pub(crate) fn center_scroll_delta(
    top: f32,
    height: f32,
    viewport: f32,
    above: f32,
    below: Option<f32>,
) -> f32 {
    let wanted = top - (viewport - height).max(0.0) / 2.0;
    wanted
        .min(below.unwrap_or(f32::INFINITY).max(0.0))
        .max(-above.max(0.0))
}

fn same_palette(a: &ChangesHostInfo, b: &ChangesHostInfo) -> bool {
    a.palette.light == b.palette.light
        && a.palette.glass == b.palette.glass
        && a.palette.surface == b.palette.surface
        && a.palette.foreground == b.palette.foreground
}

pub(crate) fn file_hash(file: &super::model::ChangedFile) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for hunk in &file.hunks {
        hunk.raw.hash(&mut hasher);
    }
    file.binary.hash(&mut hasher);
    hasher.finish()
}

/// Commit messages carry no trailing spaces at line ends; a blank message stays empty so the agent
/// writes it.
fn trim_trailing_spaces(message: &str) -> String {
    message
        .lines()
        .map(str::trim_end)
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string()
}

/// Whether the message box can be emptied after a commit: it went through (`ended` is an error when
/// it never ran) and the box still holds what was sent, not something typed since.
fn message_was_committed(shown: &str, sent: &str, ended: Result<bool, oneshot::Canceled>) -> bool {
    ended == Ok(true) && shown == sent
}

#[cfg(test)]
mod tests {
    use super::{center_scroll_delta, message_was_committed};
    use futures::channel::oneshot;

    #[test]
    fn a_commit_message_stays_until_it_is_committed() {
        let sent = "Fix the login check";
        assert!(message_was_committed(sent, sent, Ok(true)));
        // Refused, or given up on before Git was asked: both keep the message.
        assert!(!message_was_committed(sent, sent, Ok(false)));
        let (done, mut ended) = oneshot::channel::<bool>();
        drop(done);
        let ended = ended.try_recv().map(|ended| ended.unwrap_or(true));
        assert!(!message_was_committed(sent, sent, ended));
        // The next message, typed while the commit ran.
        assert!(!message_was_committed("Add a test", sent, Ok(true)));
    }

    #[test]
    fn a_header_at_the_top_moves_to_the_middle() {
        // 600 tall view, 36 tall header: its top lands at (600 - 36) / 2 = 282.
        assert_eq!(center_scroll_delta(0.0, 36.0, 600.0, 5_000.0, None), -282.0);
        assert_eq!(
            center_scroll_delta(0.0, 36.0, 600.0, 5_000.0, Some(900.0)),
            -282.0
        );
    }

    #[test]
    fn a_header_below_the_middle_scrolls_up_to_it() {
        assert_eq!(
            center_scroll_delta(500.0, 36.0, 600.0, 0.0, Some(1_000.0)),
            218.0
        );
    }

    #[test]
    fn the_first_file_stays_at_the_top() {
        // Nothing above the list's start: the header cannot come further down than it is.
        assert_eq!(center_scroll_delta(0.0, 36.0, 600.0, 0.0, None), 0.0);
        assert_eq!(center_scroll_delta(0.0, 36.0, 600.0, 120.0, None), -120.0);
    }

    #[test]
    fn a_file_near_the_end_never_scrolls_past_it() {
        // Only 50 pixels of diff left under the view: scroll those and no more.
        assert_eq!(
            center_scroll_delta(500.0, 36.0, 600.0, 0.0, Some(50.0)),
            50.0
        );
        // The end already in view: stay put.
        assert_eq!(
            center_scroll_delta(500.0, 36.0, 600.0, 0.0, Some(-80.0)),
            0.0
        );
    }

    #[test]
    fn a_centred_header_stays() {
        assert_eq!(
            center_scroll_delta(282.0, 36.0, 600.0, 400.0, Some(400.0)),
            0.0
        );
    }

    #[test]
    fn a_header_taller_than_the_view_goes_to_the_top() {
        assert_eq!(center_scroll_delta(40.0, 700.0, 600.0, 400.0, None), 40.0);
    }

    /// GitHub #1632: a wheel scroll over the diff list crashed the app ("RefCell already mutably
    /// borrowed") because the view's scroll handler read the list while GPUI still held it.
    #[cfg(feature = "modal-demo-snapshot")]
    mod scroll {
        use super::super::ChangesView;
        use gpui::{
            AppContext as _, Context, IntoElement, ListState, ParentElement as _, Render,
            ScrollDelta, ScrollEvent, ScrollSource, Styled as _, TestAppContext, TouchPhase,
            Window, div, list, point, px,
        };
        use std::rc::Rc;

        /// Draws the view's own list state with plain rows, so the wheel reaches its handler.
        struct ListHost {
            list: ListState,
        }

        impl Render for ListHost {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div().size_full().child(
                    list(self.list.clone(), |index, _, _| {
                        div()
                            .h(px(30.0))
                            .child(format!("row {index}"))
                            .into_any_element()
                    })
                    .size_full(),
                )
            }
        }

        #[gpui::test]
        fn a_wheel_scroll_over_the_diff_does_not_panic(cx: &mut TestAppContext) {
            let view = cx.new(|cx| ChangesView::new(Rc::new(|_, _, _| {}), cx));
            let list = view.read_with(cx, |view, _| view.list.clone());
            list.reset(200);
            let (_, cx) = cx.add_window_view({
                let list = list.clone();
                move |_, _| ListHost { list }
            });
            cx.update(|window, cx| window.draw(cx).clear(cx));
            for _ in 0..3 {
                cx.simulate_event(ScrollEvent {
                    position: point(px(20.0), px(20.0)),
                    delta: ScrollDelta::Pixels(point(px(0.0), px(-120.0))),
                    modifiers: Default::default(),
                    touch_phase: TouchPhase::Moved,
                    source: ScrollSource::Pointer,
                });
                cx.run_until_parked();
                cx.update(|window, cx| window.draw(cx).clear(cx));
            }
            assert!(list.logical_scroll_top().item_ix > 0, "the list scrolled");
        }
    }
}

impl ChangesView {
    /// Reads the Files zoom the diff draws at and, when it changed since the last draw (a zoom
    /// chord in Files or Settings), drops the rows' measured heights: `ListState` only re-measures
    /// when its width changes, which a zoom does not.
    pub(crate) fn sync_files_zoom(&mut self) {
        let zoom = crate::ui_fonts::sync_files_zoom(
            crate::shared_settings::shared_sidebar_settings_snapshot().object(),
        );
        if self
            .drawn_files_zoom
            .replace(zoom)
            .is_some_and(|drawn| drawn != zoom)
        {
            self.list.remeasure();
        }
    }
}
