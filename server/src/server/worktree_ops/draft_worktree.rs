use super::*;

use std::sync::OnceLock;

/*
CDXC:Worktrees 2026-10-31 DECISION:
`/api/draftWorktree` backs the worktree tray on top of a new chat's message box (Brewed Bytes on
Discord; the user's picks Q828 to Q832): This folder, New worktree from a base branch, or an
existing worktree, remembered per project. The worktree is made when the first message is sent,
never when it is picked, and it is a real worktree PROJECT (the one `createProjectWorktree`
registers) so both sidebars show the chat inside it. A failure keeps the message: nothing is sent
and whatever this request made is removed again.

The draft's own terminal does not survive the move. A session row belongs to one project and is
known everywhere by `projectId:sessionId` (twenty tables, every client's tabs, subscriptions and
drafts), so it cannot change project; the agent CLI's folder cannot change under it either. So the
move starts the same agent in the worktree project as a new session, with the draft's launch
rebuilt there the way the Run on row rebuilds it (`rebuild_draft_for_location`), sends the first
message through the ordinary chat send once its input box is up (images included), and closes the
empty draft once the client has opened the new session (`finish`), or after a grace period when
no client does. A draft has no conversation, so nothing is lost; the message travels with the
request.

The call answers at once and the work runs in the background, because a project's worktree setup
command can outlast the chat's 60-second request timeout: clients read the progress back with
`light: true` until it is `done` or `failed`.
SEE-ALSO: server/src/worktree_branch_name.rs (the name), packages/gx-chat-core/src/menus/draft_worktree.rs
(the tray), apps/desktop/src/app/native_chat/worktree_tray.rs, apps/mobile/app/src/chat/native/composer/WorktreeTray.tsx.
*/

/// The project runtime setting that remembers the tray's last choice.
pub(crate) const DRAFT_WORKTREE_MEMORY_KEY: &str = "newChatWorktree";
/// The `/api/transitionSession` reason of the draft's close.
const DRAFT_MOVED_CLOSE_REASON: &str = "movedToWorktree";
/// How long a finished move waits for its client's `finish` before closing the draft itself.
const DRAFT_CLOSE_GRACE: Duration = Duration::from_secs(60);
/// How often it tries to, a grace apart, while what the draft holds can't be moved.
const DRAFT_CLOSE_TRIES: usize = 10;
/// How long a failed move stays readable.
const MOVE_RESULT_TTL: Duration = Duration::from_secs(600);
/// How long a finished one does: a tab of the draft opened again leads to the chat it became.
const MOVED_TTL: Duration = Duration::from_secs(24 * 60 * 60);

/// Where a new chat runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DraftWorktreeMode {
    Folder,
    NewWorktree,
    ExistingWorktree,
}

impl DraftWorktreeMode {
    pub(crate) fn from_wire(value: &str) -> Option<Self> {
        match value {
            "folder" => Some(Self::Folder),
            "newWorktree" => Some(Self::NewWorktree),
            "existingWorktree" => Some(Self::ExistingWorktree),
            _ => None,
        }
    }

    pub(crate) fn as_wire(self) -> &'static str {
        match self {
            Self::Folder => "folder",
            Self::NewWorktree => "newWorktree",
            Self::ExistingWorktree => "existingWorktree",
        }
    }
}

/// The remembered choice of a project: its mode and, for a new worktree, its base branch.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct DraftWorktreeMemory {
    pub(crate) mode: Option<DraftWorktreeMode>,
    pub(crate) base_branch: Option<String>,
}

impl DraftWorktreeMemory {
    pub(crate) fn read(project: &Value) -> Self {
        let stored = project
            .pointer(&format!("/runtimeSettings/{DRAFT_WORKTREE_MEMORY_KEY}"))
            .cloned()
            .unwrap_or(Value::Null);
        Self {
            mode: stored
                .get("mode")
                .and_then(Value::as_str)
                .and_then(DraftWorktreeMode::from_wire),
            base_branch: stored
                .get("baseBranch")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|branch| !branch.is_empty())
                .map(str::to_string),
        }
    }

    fn to_value(&self) -> Value {
        json!({
            "mode": self.mode.map(DraftWorktreeMode::as_wire),
            "baseBranch": self.base_branch,
        })
    }

    /// `project` with this choice remembered in its runtime settings, the rest kept.
    pub(crate) fn written_into(&self, project: &Value) -> Map<String, Value> {
        let mut runtime_settings = project
            .get("runtimeSettings")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        runtime_settings.insert(DRAFT_WORKTREE_MEMORY_KEY.to_string(), self.to_value());
        runtime_settings
    }
}

/// How a move is going, as `light` reads report it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum DraftMoveStatus {
    Creating {
        label: String,
    },
    Failed {
        message: String,
    },
    Done {
        project_id: String,
        session_id: String,
        /// The first message's row in the new session's queue, so the client that follows the move
        /// knows the bubble it carries over from the row it finds there.
        first_prompt_id: Option<String>,
    },
}

impl DraftMoveStatus {
    fn to_value(&self) -> Value {
        match self {
            Self::Creating { label } => json!({ "status": "creating", "label": label }),
            Self::Failed { message } => json!({ "status": "failed", "message": message }),
            Self::Done {
                project_id,
                session_id,
                first_prompt_id,
            } => json!({
                "status": "done",
                "projectId": project_id,
                "sessionId": session_id,
                "firstPromptId": first_prompt_id,
            }),
        }
    }
}

struct DraftMove {
    status: DraftMoveStatus,
    updated: Instant,
    /// What is still written in the draft goes on with the chat (draft_move_messages.rs). A Cloud
    /// Box start leads to another computer and takes only its first message.
    takes_messages: bool,
    /// The first message's row, held in the draft's queue until the move is over.
    first_row: Option<String>,
    /// The held rows that were queued to wait for the turn to end.
    queued_rows: Vec<String>,
}

impl DraftMove {
    fn new(status: &DraftMoveStatus) -> Self {
        Self {
            status: status.clone(),
            updated: Instant::now(),
            takes_messages: false,
            first_row: None,
            queued_rows: Vec::new(),
        }
    }
}

/// Every move this gxserver ran recently, by the draft's `projectId:sessionId`.
fn moves() -> &'static Mutex<HashMap<String, DraftMove>> {
    static MOVES: OnceLock<Mutex<HashMap<String, DraftMove>>> = OnceLock::new();
    MOVES.get_or_init(|| Mutex::new(HashMap::new()))
}

fn move_key(project_id: &str, session_id: &str) -> String {
    format!("{project_id}:{session_id}")
}

fn read_move(project_id: &str, session_id: &str) -> Option<DraftMoveStatus> {
    let mut moves = moves().lock().ok()?;
    moves.retain(|_, entry| {
        let age = entry.updated.elapsed();
        match entry.status {
            DraftMoveStatus::Creating { .. } => true,
            DraftMoveStatus::Failed { .. } => age < MOVE_RESULT_TTL,
            DraftMoveStatus::Done { .. } => age < MOVED_TTL,
        }
    });
    moves
        .get(&move_key(project_id, session_id))
        .map(|entry| entry.status.clone())
}

fn write_move(project_id: &str, session_id: &str, status: DraftMoveStatus) {
    if let Ok(mut moves) = moves().lock() {
        let key = move_key(project_id, session_id);
        let entry = moves.entry(key).or_insert_with(|| DraftMove::new(&status));
        entry.status = status;
        entry.updated = Instant::now();
    }
}

/// The first message of the draft's move, when it waits in the draft's queue.
pub(super) fn first_row(project_id: &str, session_id: &str) -> Option<String> {
    let moves = moves().lock().ok()?;
    moves
        .get(&move_key(project_id, session_id))?
        .first_row
        .clone()
}

pub(super) fn note_queued_row(project_id: &str, session_id: &str, row: &Value) {
    let (Ok(mut moves), Some(row)) = (moves().lock(), row.as_str()) else {
        return;
    };
    if let Some(entry) = moves.get_mut(&move_key(project_id, session_id)) {
        entry.queued_rows.push(row.to_string());
    }
}

pub(super) fn queued_rows(project_id: &str, session_id: &str) -> Vec<String> {
    let moves = moves().lock().ok();
    moves
        .and_then(|moves| {
            let entry = moves.get(&move_key(project_id, session_id))?;
            Some(entry.queued_rows.clone())
        })
        .unwrap_or_default()
}

/// Whether the draft of a finished move stayed a chat: someone prompted it in its own terminal, so
/// it is neither a draft nor closed.
pub(super) fn is_its_own_chat(state: &AppState, project_id: &str, session_id: &str) -> bool {
    read_draft(state, project_id, session_id).is_ok_and(|(_, session)| {
        !crate::agents::session_is_draft(&session)
            && session.get("lifecycleState").and_then(Value::as_str) != Some("stopped")
    })
}

/// Puts the first message in the queue of the draft that was just claimed; the claim goes when the
/// queue refuses it (a picture that can't be kept).
fn hold_first_message(
    state: &AppState,
    request: &mut DraftMoveRequest,
) -> std::result::Result<(), DomainStateError> {
    let key = move_key(&request.project_id, &request.session_id);
    let held = super::draft_move_messages::hold_first(state, request);
    let Ok(mut moves) = moves().lock() else {
        return Ok(());
    };
    match held {
        Ok(row) => {
            if let Some(entry) = moves.get_mut(&key) {
                entry.first_row = Some(row.clone());
            }
            request.first_row = Some(row);
            Ok(())
        }
        Err(error) => {
            moves.remove(&key);
            Err(error)
        }
    }
}

/// How the move of a draft into a worktree stands; `None` for a Cloud Box start.
pub(super) fn worktree_move(project_id: &str, session_id: &str) -> Option<DraftMoveStatus> {
    let status = read_move(project_id, session_id)?;
    takes_messages(project_id, session_id).then_some(status)
}

fn takes_messages(project_id: &str, session_id: &str) -> bool {
    moves().lock().is_ok_and(|moves| {
        moves
            .get(&move_key(project_id, session_id))
            .is_some_and(|entry| entry.takes_messages)
    })
}

/// Claims the draft for one move; `false` while another is creating.
fn begin_move(project_id: &str, session_id: &str, label: String, takes_messages: bool) -> bool {
    let Ok(mut moves) = moves().lock() else {
        return false;
    };
    let key = move_key(project_id, session_id);
    if matches!(
        moves.get(&key).map(|entry| &entry.status),
        Some(DraftMoveStatus::Creating { .. })
    ) {
        return false;
    }
    moves.insert(
        key,
        DraftMove {
            takes_messages,
            ..DraftMove::new(&DraftMoveStatus::Creating { label })
        },
    );
    true
}

/// What a start asks for.
#[derive(Clone, Debug)]
pub(crate) struct DraftMoveRequest {
    pub(crate) project_id: String,
    pub(crate) session_id: String,
    pub(crate) mode: DraftWorktreeMode,
    pub(crate) base_branch: Option<String>,
    pub(crate) worktree_key: Option<String>,
    pub(crate) text: String,
    pub(crate) image_paths: Vec<String>,
    /// For a project with several repos: the `rel` of each repo to put in the session folder
    /// (`None`: the default pick).
    pub(crate) repos: Option<Vec<String>>,
    /// The chat box finds the first message in the draft's queue while the move runs. An older one
    /// keeps it itself and would show it twice.
    pub(crate) holds_first: bool,
    pub(crate) draft_version: Option<Value>,
    /// Its row there.
    pub(crate) first_row: Option<String>,
}

fn text_param(params: &Map<String, Value>, key: &str) -> Option<String> {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

impl DraftMoveRequest {
    pub(crate) fn read(params: &Map<String, Value>) -> std::result::Result<Self, DomainStateError> {
        let start = params
            .get("start")
            .and_then(Value::as_object)
            .ok_or_else(|| DomainStateError::bad_request("start must be an object."))?;
        let mode = start
            .get("mode")
            .and_then(Value::as_str)
            .and_then(DraftWorktreeMode::from_wire)
            .filter(|mode| *mode != DraftWorktreeMode::Folder)
            .ok_or_else(|| {
                DomainStateError::bad_request("start.mode must be newWorktree or existingWorktree.")
            })?;
        Self::read_as(params, start, mode)
    }

    /// A start in the draft's own folder, whatever its mode says (a Cloud Box chat).
    pub(crate) fn read_in_folder(
        params: &Map<String, Value>,
    ) -> std::result::Result<Self, DomainStateError> {
        let start = params
            .get("start")
            .and_then(Value::as_object)
            .ok_or_else(|| DomainStateError::bad_request("start must be an object."))?;
        Self::read_as(params, start, DraftWorktreeMode::Folder)
    }

    fn read_as(
        params: &Map<String, Value>,
        start: &Map<String, Value>,
        mode: DraftWorktreeMode,
    ) -> std::result::Result<Self, DomainStateError> {
        let text = start
            .get("text")
            .and_then(Value::as_str)
            .map(str::to_string)
            .filter(|text| !text.trim().is_empty())
            .ok_or_else(|| {
                DomainStateError::bad_request("start.text must be the first message.")
            })?;
        let base_branch = match start.get("baseBranch") {
            None | Some(Value::Null) => None,
            Some(value) if value.as_str().map(str::trim) == Some("") => None,
            Some(value) => Some(normalize_project_worktree_git_ref(
                Some(value),
                "baseBranch",
            )?),
        };
        let worktree_key = text_param(start, "worktreeKey");
        if mode == DraftWorktreeMode::ExistingWorktree && worktree_key.is_none() {
            return Err(DomainStateError::bad_request(
                "Choose an existing worktree before sending.",
            ));
        }
        let image_paths = start
            .get("imagePaths")
            .and_then(Value::as_array)
            .map(|paths| {
                paths
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let repos = start.get("repos").and_then(Value::as_array).map(|repos| {
            repos
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        });
        Ok(Self {
            holds_first: start.get("holdsFirst").and_then(Value::as_bool) == Some(true),
            draft_version: start.get("draftVersion").cloned(),
            first_row: None,
            repos,
            project_id: read_project_id(params)?,
            session_id: read_session_id(params)?,
            mode,
            base_branch,
            worktree_key,
            text,
            image_paths,
        })
    }
}

pub(super) fn open_repository(
    state: &AppState,
) -> std::result::Result<crate::storage::GxserverDatabase, DomainStateError> {
    open_gxserver_database(&state.paths).map_err(|error| DomainStateError {
        code: "internalError",
        message: format!("SQLite gxserver state error: {error}"),
    })
}

/// The draft and its project, or why the tray does not apply.
fn read_draft(
    state: &AppState,
    project_id: &str,
    session_id: &str,
) -> std::result::Result<(Value, Value), DomainStateError> {
    let db = open_repository(state)?;
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let project = repository.get_project(project_id)?.ok_or_else(|| {
        DomainStateError::not_found(format!("Project {project_id} does not exist."))
    })?;
    let session = repository
        .get_session(project_id, session_id)?
        .ok_or_else(|| {
            DomainStateError::not_found(format!(
                "Session {project_id}/{session_id} does not exist."
            ))
        })?;
    Ok((project, session))
}

/// Whether the tray applies to this session at all, before git is asked.
fn tray_applies(project: &Value, session: &Value) -> bool {
    crate::agents::session_is_draft(session)
        && session.get("kind").and_then(Value::as_str) == Some("agent")
        && crate::agentbox::pending_session_agentbox(session).is_none()
        && crate::agentbox::session_agentbox(session).is_none()
        && project
            .get("path")
            .and_then(Value::as_str)
            .is_some_and(|path| !path.trim().is_empty())
        && project.get("visibility").and_then(Value::as_str) != Some("hidden")
        && project.get("systemKind").is_none_or(Value::is_null)
}

fn lifecycle_params(project_id: &str, session_id: &str) -> Map<String, Value> {
    let mut params = Map::new();
    params.insert("projectId".to_string(), json!(project_id));
    params.insert("sessionId".to_string(), json!(session_id));
    params
}

/// The branch the project's own checkout is on, `None` when detached or unreadable.
async fn source_branch(context: &ProjectWorktreeOperationContext) -> Option<String> {
    let branch = run_project_git_action(
        &context.projects,
        "branch",
        &context.source_path,
        Map::new(),
    )
    .await
    .ok()?;
    if exit_code(&branch) != 0 {
        return None;
    }
    branch
        .get("stdout")
        .and_then(Value::as_str)
        .and_then(normalize_branch_name)
}

/// Whether the empty new chat a client left (`unused`) is empty still. `shownBy`: the keep-awake ids
/// of that client, now and before each start since it made the chat. `cameBack`: there was such a
/// start, so the agent has long been up, and words may wait in its terminal that no hook and no
/// draft tells of. A chat made just now is not read: its agent often still starts, and it would
/// never close.
pub(in crate::server) async fn left_draft_is_unused(
    state: &AppState,
    params: &Map<String, Value>,
    project_id: &str,
    session_id: &str,
) -> std::result::Result<bool, DomainStateError> {
    let came_back = params.get("cameBack").and_then(Value::as_bool) == Some(true);
    if came_back {
        let (_, session) = read_draft(state, project_id, session_id)?;
        if !empty_session_cleanup_runtime::agent_input_is_empty(&session).await {
            return Ok(false);
        }
    }
    let shown_by = params.get("shownBy").and_then(Value::as_array);
    let shown_by = shown_by.into_iter().flatten().filter_map(Value::as_str);
    let db = open_repository(state)?;
    Ok(crate::empty_session_cleanup::draft_is_unused(
        &db,
        &DomainRepository::new(&db, state.metadata.server_id.as_str()),
        project_id,
        session_id,
        &shown_by.collect::<Vec<_>>(),
        came_back,
    ))
}

/// `/api/draftWorktree {projectId, sessionId, targetProjectId?, light?, remember?, start?, finish?, folderBranch?}`.
///
/// The answer is `{available, currentBranch, branches, worktrees, remembered, move}`; a `light`
/// read (the client's poll while a move runs) carries only `move`. When `targetProjectId` is set,
/// the draft in `projectId` is validated as a draft, and the tray (or `remember` / `folderBranch`)
/// is read against `targetProjectId` so clients can preview another project's branches and
/// worktrees before moving the draft on Send.
/// `from_user`: one of the user's own callers asked (`Principal::is_owner_device`), so the
/// message is recorded as the user's own send (session_chat_send/sender_mark.rs). `users_own`: none of
/// the agents that read the token file (`Principal::is_users_own_caller`).
pub(crate) async fn draft_worktree(
    state: &AppState,
    params: &Map<String, Value>,
    from_user: bool,
    users_own: bool,
) -> std::result::Result<Value, ProjectWorktreeOperationError> {
    let project_id = read_project_id(params)?;
    let session_id = read_session_id(params)?;
    let target_project_id = params
        .get("targetProjectId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty() && *value != project_id)
        .map(str::to_string);
    if params.get("finish").and_then(Value::as_bool) == Some(true) {
        // `moved`: the host started this draft's replacement in another project or machine, which
        // no move on this gxserver knows about.
        let moved = params.get("moved").and_then(Value::as_bool) == Some(true);
        // `unused`: a client closes an empty new chat that was left, and nothing replaces it.
        if params.get("unused").and_then(Value::as_bool) == Some(true)
            && !left_draft_is_unused(state, params, &project_id, &session_id).await?
        {
            return Ok(json!({ "closed": false, "ownChat": false }));
        }
        // What the chat box still holds, so the last letters need no save of their own first.
        let typed = params.get("typed").and_then(Value::as_object);
        let end = finish_draft_move(state, &project_id, &session_id, moved, typed);
        // `ownChat`: the chat box lets go of the move, and the chat goes on by itself.
        return Ok(json!({
            "closed": end == DraftEnd::Closed,
            "ownChat": end == DraftEnd::ItsOwnChat,
        }));
    }
    let starts_cloud_box = params
        .get("start")
        .and_then(|start| start.get("mode"))
        .and_then(Value::as_str)
        == Some(super::draft_cloud_box::MODE_CLOUD_BOX);
    if starts_cloud_box {
        super::draft_cloud_box::start_cloud_box_move(state, params, from_user, users_own).await?;
        return Ok(json!({ "move": move_value(&project_id, &session_id) }));
    }
    if params.get("start").is_some_and(Value::is_object) {
        let request = DraftMoveRequest::read(params)?;
        // Asked before the move starts in the background, so the refusal reaches the caller.
        if request.mode == DraftWorktreeMode::NewWorktree {
            let mut context_params = Map::new();
            context_params.insert("projectId".to_string(), json!(request.project_id));
            let context = resolve_project_worktree_operation_context(state, &context_params)?;
            refuse_untrusted_project_file(&context, params)?;
        }
        let new_worktree = request.mode == DraftWorktreeMode::NewWorktree;
        start_draft_move(state, request, from_user)?;
        if new_worktree && users_own {
            crate::achievements::note(state, "room-of-its-own");
        }
        return Ok(json!({ "move": move_value(&project_id, &session_id) }));
    }
    if params.get("light").and_then(Value::as_bool) == Some(true) {
        return Ok(json!({ "move": move_value(&project_id, &session_id) }));
    }
    let read_project_and_session = || -> std::result::Result<(Value, Value), DomainStateError> {
        let (source_project, session) = read_draft(state, &project_id, &session_id)?;
        let Some(target_id) = target_project_id.as_deref() else {
            return Ok((source_project, session));
        };
        let db = open_repository(state)?;
        let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
        let target_project = repository.get_project(target_id)?.ok_or_else(|| {
            DomainStateError::not_found(format!("Project {target_id} does not exist."))
        })?;
        Ok((target_project, session))
    };
    let (project, session) = read_project_and_session()?;
    if let Some(request) = params.get("folderBranch").filter(|value| value.is_object()) {
        if !tray_applies(&project, &session) {
            return Err(DomainStateError::bad_request(
                "This chat has started, so its folder's branch is no longer picked here.",
            )
            .into());
        }
        return super::folder_branch::switch_folder_branch(state, &project, &session, request)
            .await;
    }
    if let Some(remember) = params.get("remember").and_then(Value::as_object) {
        let cloud = if target_project_id.is_none() {
            super::draft_cloud_box::remember_cloud_choice(state, &project, &session, remember)
                .await?
        } else {
            false
        };
        if !cloud {
            // Read again: the Cloud Box memory was just written into the same runtime settings.
            let (project, _) = read_project_and_session()?;
            remember_choice(state, &project, remember)?;
        }
    }
    let (project, session) = match params.get("remember") {
        Some(_) => read_project_and_session()?,
        None => (project, session),
    };
    read_tray(state, &project, &session).await
}

fn move_value(project_id: &str, session_id: &str) -> Value {
    read_move(project_id, session_id)
        .map(|status| {
            let mut value = status.to_value();
            // A chat box from before this keeps back what is sent meanwhile.
            if let Some(object) = value.as_object_mut() {
                object.insert(
                    "takesMessages".to_string(),
                    json!(takes_messages(project_id, session_id)),
                );
                if let Some(row) = first_row(project_id, session_id) {
                    object.insert("firstPromptId".to_string(), json!(row));
                }
            }
            // The setup card's steps (draft_move_steps.rs); a Cloud Box start has none.
            if let (Some(steps), Some(object)) = (
                super::draft_move_steps::steps_value(project_id, session_id),
                value.as_object_mut(),
            ) {
                object.insert("steps".to_string(), steps);
            }
            value
        })
        .unwrap_or(Value::Null)
}

/// The draft and its project for a Cloud Box start, refused when the tray no longer applies.
pub(crate) fn read_draft_for_cloud_box(
    state: &AppState,
    project_id: &str,
    session_id: &str,
) -> std::result::Result<(Value, Value), DomainStateError> {
    let (project, session) = read_draft(state, project_id, session_id)?;
    if !tray_applies(&project, &session) {
        return Err(DomainStateError {
            code: "invalidState",
            message: "This chat has already started, so it can no longer start a cloud box."
                .to_string(),
        });
    }
    Ok((project, session))
}

/// Claims the draft for a Cloud Box start (`false` while another move runs).
pub(crate) fn begin_cloud_box_move(project_id: &str, session_id: &str, label: String) -> bool {
    begin_move(project_id, session_id, label, false)
}

/// Records how a Cloud Box start ended.
pub(crate) fn end_cloud_box_move(project_id: &str, session_id: &str, status: DraftMoveStatus) {
    write_move(project_id, session_id, status);
}

/// Closes a Cloud Box draft whose chat started once the grace period passes, in
/// case no client finishes it.
pub(crate) async fn close_cloud_box_draft_later(
    state: &AppState,
    project_id: &str,
    session_id: &str,
) {
    tokio::time::sleep(DRAFT_CLOSE_GRACE).await;
    let (state, project_id, session_id) = (
        state.clone(),
        project_id.to_string(),
        session_id.to_string(),
    );
    let _ = tokio::task::spawn_blocking(move || {
        finish_draft_move(&state, &project_id, &session_id, false, None)
    })
    .await;
}

fn remember_choice(
    state: &AppState,
    project: &Value,
    remember: &Map<String, Value>,
) -> std::result::Result<(), DomainStateError> {
    let mode = remember
        .get("mode")
        .and_then(Value::as_str)
        .and_then(DraftWorktreeMode::from_wire)
        .ok_or_else(|| {
            DomainStateError::bad_request(
                "remember.mode must be folder, newWorktree or existingWorktree.",
            )
        })?;
    let mut memory = DraftWorktreeMemory::read(project);
    memory.mode = Some(mode);
    if let Some(branch) = text_param(remember, "baseBranch") {
        memory.base_branch = Some(normalize_project_worktree_git_ref(
            Some(&Value::String(branch)),
            "remember.baseBranch",
        )?);
    }
    let project_id = value_text(project, "projectId")?;
    let db = open_repository(state)?;
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let mut update = Map::new();
    update.insert("projectId".to_string(), json!(project_id));
    update.insert(
        "runtimeSettings".to_string(),
        Value::Object(memory.written_into(project)),
    );
    repository.update_project(&update)?;
    Ok(())
}

pub(super) async fn read_tray(
    state: &AppState,
    project: &Value,
    session: &Value,
) -> std::result::Result<Value, ProjectWorktreeOperationError> {
    let project_id = value_text(project, "projectId")?;
    let session_id = value_text(session, "sessionId")?;
    let memory = DraftWorktreeMemory::read(project);
    let own_name = project
        .get("title")
        .or_else(|| project.get("name"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    // CDXC:Worktrees 2026-12-08 DECISION:
    // User (decision page "Worktrees: hard to find", picked "List worktrees under each project in
    // the picker"): the project picker lists each project's worktrees under it, and a chat in a
    // worktree keeps the project's name on its project part, with the worktree's own name in the
    // part after it. So a worktree project answers with its parent's name as `projectName` and
    // its own as `worktreeName` (gx-chat-core `where_part` draws it). Older clients ignore
    // `worktreeName` and still name a project they can find in the picker.
    let worktree_parent_name = project
        .get("worktree")
        .and_then(|worktree| worktree.get("parentProjectName"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty());
    let project_name = worktree_parent_name.unwrap_or(own_name);
    let worktree_name = worktree_parent_name.map(|_| own_name);
    // CDXC:Worktrees 2026-10-31 DECISION: User (Q847): the tray also picks the project and machine. A draft in a folder that is not a git checkout has no worktree choices but can still move, so the answer says `movable` apart from `available`, and the tray shows the project chip alone there.
    let unavailable = |movable: bool| {
        json!({
            "available": false,
            "movable": movable,
            "projectName": project_name,
            "worktreeName": worktree_name,
            "remembered": memory.to_value(),
            "move": move_value(&project_id, &session_id),
        })
    };
    if !tray_applies(project, session) {
        return Ok(unavailable(false));
    }
    let cloud_box = super::draft_cloud_box::cloud_box_facts(state, project, session).await;
    let mut context_params = Map::new();
    context_params.insert("projectId".to_string(), json!(project_id));
    // A folder that is not a git checkout lists no worktrees and no branches: no tray.
    let Ok(context) = resolve_project_worktree_operation_context(state, &context_params) else {
        return Ok(unavailable(true));
    };
    // CDXC:MultiRepo 2026-11-27: a project with several repos gets one New worktree, a session
    // folder, with the repos to put in it (multi_repo.rs).
    let multi_path = context.source_path.clone();
    if let Some(set) =
        tokio::task::spawn_blocking(move || crate::multi_repo::multi_repo_set(&multi_path))
            .await
            .ok()
            .flatten()
    {
        let mut base = Map::new();
        base.insert("projectName".to_string(), json!(project_name));
        base.insert("worktreeName".to_string(), json!(worktree_name));
        base.insert("remembered".to_string(), memory.to_value());
        base.insert("move".to_string(), move_value(&project_id, &session_id));
        base.insert("cloudBox".to_string(), cloud_box);
        return Ok(super::multi_repo::multi_repo_tray(&set, base).await);
    }
    let (Ok(options), Ok(branches)) = (
        project_worktree_options(&context).await,
        project_worktree_base_branches(&context).await,
    ) else {
        return Ok(unavailable(true));
    };
    let current_branch = source_branch(&context).await;
    // The base branch list puts the default branch second, after the one picked
    // (gx-chat-core `detail_part`). Optional, so older phones read the answer as before.
    let source_path = context.source_path.clone();
    let default_branch = tokio::task::spawn_blocking(move || {
        crate::worktree_sessions::resolve_repository_default_branch(&source_path)
    })
    .await
    .ok()
    .flatten()
    .map(|branch| branch.name);
    // CDXC:Worktrees 2026-11-30 WHY:
    // This folder's branch menu lists every branch the chat's branch chip lists (`folderBranches`, by git's own naming rules: `café`, `feat/#123`, emoji names), not only the ASCII names of `branches` (review of PR #943: such branches showed on the chip and were missing here). `branches` stays as it is because New worktree's base branch menu reads it too, and a worktree is still created under the stricter rule. A chat core from before `folderBranches` reads `branches`.
    let (folder_branches, recent_branches) = {
        let path = context.source_path.clone();
        let fallback = branches.clone();
        let current = current_branch.clone();
        tokio::task::spawn_blocking(move || {
            let listed = super::session_branch::list_branches(&path);
            let listed = if listed.as_array().is_some_and(|rows| !rows.is_empty()) {
                listed
            } else {
                fallback
            };
            let recent = super::folder_branch::recent_branches(&path, &listed, current.as_deref());
            (listed, recent)
        })
        .await
        .unwrap_or((branches.clone(), Value::Array(Vec::new())))
    };
    let worktrees: Vec<Value> = options
        .into_iter()
        .filter(|option| !option.is_current_project)
        .map(|option| {
            json!({
                "name": option.name,
                "branch": option.branch,
                "worktreeKey": option.worktree_key,
            })
        })
        .collect();
    Ok(json!({
        "available": true,
        "movable": true,
        "projectName": project_name,
        "worktreeName": worktree_name,
        "currentBranch": current_branch,
        "defaultBranch": default_branch,
        "branches": branches,
        "folderBranches": folder_branches,
        "recentBranches": recent_branches,
        "worktrees": worktrees,
        "remembered": memory.to_value(),
        "move": move_value(&project_id, &session_id),
        "cloudBox": cloud_box,
    }))
}

fn start_draft_move(
    state: &AppState,
    mut request: DraftMoveRequest,
    from_user: bool,
) -> std::result::Result<(), DomainStateError> {
    let (project, session) = read_draft(state, &request.project_id, &request.session_id)?;
    if !tray_applies(&project, &session) {
        return Err(DomainStateError {
            code: "invalidState",
            message: "This chat has already started, so it can no longer move to a worktree."
                .to_string(),
        });
    }
    let label = match request.mode {
        DraftWorktreeMode::ExistingWorktree => "Opening the worktree…".to_string(),
        _ => match request.base_branch.as_deref() {
            Some(base) => format!("Creating a worktree from {base}…"),
            None => "Creating a worktree…".to_string(),
        },
    };
    if !begin_move(&request.project_id, &request.session_id, label, true) {
        return Err(DomainStateError {
            code: "invalidState",
            message: "This chat is already moving to a worktree.".to_string(),
        });
    }
    if request.holds_first {
        hold_first_message(state, &mut request)?;
    }
    let state = state.clone();
    tokio::spawn(async move {
        let (project_id, session_id) = (request.project_id.clone(), request.session_id.clone());
        let status = match run_draft_move(&state, &request, &session, from_user).await {
            Ok(moved) => moved.done(),
            Err(message) => {
                log_worktree_session_failure(
                    &state,
                    "draftWorktreeMoveFailed",
                    &project_id,
                    &session_id,
                    &message,
                );
                DraftMoveStatus::Failed { message }
            }
        };
        let moved_to = match &status {
            DraftMoveStatus::Done {
                project_id,
                session_id,
                ..
            } => Some((project_id.clone(), session_id.clone())),
            _ => None,
        };
        let done = moved_to.is_some();
        end_worktree_move(&state, (&project_id, &session_id), moved_to, status).await;
        if done {
            // No client may be watching (a CLI call, a closed window): close the draft anyway.
            for _ in 0..DRAFT_CLOSE_TRIES {
                tokio::time::sleep(DRAFT_CLOSE_GRACE).await;
                let (state, draft) = (state.clone(), (project_id.clone(), session_id.clone()));
                let end = tokio::task::spawn_blocking(move || {
                    finish_draft_move(&state, &draft.0, &draft.1, false, None)
                })
                .await;
                if !matches!(end, Ok(DraftEnd::TryAgain)) {
                    break;
                }
            }
        }
    });
    Ok(())
}

/// Records how a move ended. The messages written meanwhile are in the new chat's queue before any
/// client reads that it is done.
async fn end_worktree_move(
    state: &AppState,
    from: (&str, &str),
    to: Option<(String, String)>,
    status: DraftMoveStatus,
) {
    let (state, project_id, session_id) = (state.clone(), from.0.to_string(), from.1.to_string());
    let _ = tokio::task::spawn_blocking(move || {
        let write = || write_move(&project_id, &session_id, status);
        let Some((to_project, to_session)) = to else {
            return write();
        };
        let from = (project_id.as_str(), session_id.as_str());
        let to = (to_project.as_str(), to_session.as_str());
        if let Err(error) = super::draft_move_messages::take_along(&state, from, to, write) {
            log_worktree_session_failure(
                &state,
                "draftWorktree.messagesNotMoved",
                to.0,
                to.1,
                &error.message,
            );
        }
    })
    .await;
}

/// The message a failure shows: one line, never a path.
pub(crate) fn user_message(error: ProjectWorktreeOperationError) -> String {
    let message = match error {
        ProjectWorktreeOperationError::Domain(error) => error.message,
        ProjectWorktreeOperationError::ProjectPath(_) => {
            "This project's folder could not be used for a worktree.".to_string()
        }
        ProjectWorktreeOperationError::Typed(error) => error.message,
    };
    let line = message
        .lines()
        .next()
        .unwrap_or_default()
        .trim()
        .to_string();
    if line.is_empty() {
        "Could not create the worktree.".to_string()
    } else {
        line
    }
}

/// What a move made, so a failure can take it back.
#[derive(Default)]
pub(crate) struct MadeForMove {
    /// The checkout and branch `git worktree add` made (a new worktree only).
    pub(crate) checkout: Option<PreparedWorktreeCheckout>,
    /// The worktree project this move registered (not one that was registered before).
    pub(crate) registered_project_id: Option<String>,
    /// The session folder this move made (a project with several repos).
    pub(crate) session_folder: Option<std::path::PathBuf>,
}

/// The session a move started.
pub(crate) struct MovedSession {
    pub(crate) project_id: String,
    pub(crate) session_id: String,
    first_prompt_id: Option<String>,
}

impl MovedSession {
    pub(crate) fn done(self) -> DraftMoveStatus {
        DraftMoveStatus::Done {
            project_id: self.project_id,
            session_id: self.session_id,
            first_prompt_id: self.first_prompt_id,
        }
    }
}

async fn run_draft_move(
    state: &AppState,
    request: &DraftMoveRequest,
    draft: &Value,
    from_user: bool,
) -> std::result::Result<MovedSession, String> {
    let mut context_params = Map::new();
    context_params.insert("projectId".to_string(), json!(request.project_id));
    let context =
        resolve_project_worktree_operation_context(state, &context_params).map_err(user_message)?;
    let mut made = MadeForMove::default();
    let (project_id, session_id) = (request.project_id.as_str(), request.session_id.as_str());
    super::draft_move_steps::plan(&context, request, draft);
    let result = async {
        let worktree_project =
            prepare_worktree_for_move(state, &context, request, &mut made).await?;
        super::draft_move_steps::advance(
            project_id,
            session_id,
            super::draft_move_steps::STEP_AGENT,
            None,
        );
        start_moved_session(state, &worktree_project, request, draft, from_user).await
    }
    .await;
    match result {
        Ok(created) => {
            super::draft_move_steps::finish(project_id, session_id);
            // Before the move reads as done, so the new chat finds its ready line when it opens.
            if let Some(record) = super::draft_move_steps::ready_record(project_id, session_id) {
                if let Err(error) = write_worktree_setup_record(
                    state,
                    &created.project_id,
                    &created.session_id,
                    record,
                ) {
                    super::sessions::log_worktree_session_failure(
                        state,
                        "draftWorktree.setupRecordFailed",
                        &created.project_id,
                        &created.session_id,
                        &error.message,
                    );
                }
            }
            Ok(created)
        }
        Err(error) => {
            let message = user_message(error);
            super::draft_move_steps::fail(project_id, session_id, &message);
            rollback_draft_move(state, &context, made).await;
            Err(message)
        }
    }
}

/// The new session's runtime settings key for its "Worktree ready" line's record
/// (`draft_move_steps::ready_record`), read by presentation/fork_branches.rs.
pub(crate) const WORKTREE_SETUP_RUNTIME_SETTINGS_KEY: &str = "worktreeSetup";

/// Keeps a finished move's setup record on the session it started, the rest of its runtime
/// settings kept.
fn write_worktree_setup_record(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    record: Value,
) -> std::result::Result<(), DomainStateError> {
    let db = open_repository(state)?;
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let session = repository
        .get_session(project_id, session_id)?
        .ok_or_else(|| {
            DomainStateError::not_found(format!(
                "Session {project_id}/{session_id} does not exist."
            ))
        })?;
    let mut runtime_settings = session
        .get("runtimeSettings")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    runtime_settings.insert(WORKTREE_SETUP_RUNTIME_SETTINGS_KEY.to_string(), record);
    let mut update = Map::new();
    update.insert("projectId".to_string(), json!(project_id));
    update.insert("sessionId".to_string(), json!(session_id));
    update.insert(
        "runtimeSettings".to_string(),
        Value::Object(runtime_settings),
    );
    repository.update_session(&update)?;
    Ok(())
}

/// The worktree project the draft moves into: a new one, or an existing worktree's. What it made
/// is recorded in `made` as it goes, so [`rollback_draft_move`] can take it back.
pub(crate) async fn prepare_worktree_for_move(
    state: &AppState,
    context: &ProjectWorktreeOperationContext,
    request: &DraftMoveRequest,
    made: &mut MadeForMove,
) -> std::result::Result<Value, ProjectWorktreeOperationError> {
    match request.mode {
        DraftWorktreeMode::ExistingWorktree => {
            open_existing_for_move(state, context, request, made).await
        }
        _ => create_new_for_move(state, context, request, made).await,
    }
}

/// A new branch and checkout off the base branch, registered as a worktree project, its setup
/// command run: what Add Worktree's Create New does, named by the first message.
async fn create_new_for_move(
    state: &AppState,
    context: &ProjectWorktreeOperationContext,
    request: &DraftMoveRequest,
    made: &mut MadeForMove,
) -> std::result::Result<Value, ProjectWorktreeOperationError> {
    let multi_path = context.source_path.clone();
    if let Some(set) =
        tokio::task::spawn_blocking(move || crate::multi_repo::multi_repo_set(&multi_path))
            .await
            .ok()
            .flatten()
    {
        return super::multi_repo::create_multi_repo_for_move(state, context, request, made, &set)
            .await;
    }
    let base_ref = match request.base_branch.clone() {
        Some(base) => base,
        None => source_branch(context).await.ok_or_else(|| {
            DomainStateError::bad_request("Choose a base branch for the worktree.")
        })?,
    };
    let hint = crate::worktree_branch_name::worktree_name_hint(
        &request.text,
        &crate::worktree_branch_name::ReferenceScope {
            project_id: &context.source_project_id,
            cwd: &context.source_path,
        },
    );
    let hint = normalize_project_slug_label(&hint, "nameHint")?;
    let target = resolve_unique_project_worktree_target(context, &hint).await?;
    super::draft_move_steps::name_base(&request.project_id, &request.session_id, &base_ref);
    let mut create_params = Map::new();
    create_params.insert("baseRef".to_string(), Value::String(base_ref));
    create_params.insert("branch".to_string(), Value::String(target.branch.clone()));
    create_params.insert(
        "worktreePath".to_string(),
        Value::String(target.path.clone()),
    );
    // From here on the branch and the folder are this move's: a failed add may leave either.
    made.checkout = Some(PreparedWorktreeCheckout {
        branch: target.branch.clone(),
        created: true,
        created_branch: true,
        path: target.path.clone(),
    });
    let create = run_project_worktree_action(
        &context.projects,
        "create",
        &context.source_path,
        create_params,
    )
    .await?;
    if exit_code(&create) != 0 {
        return Err(TypedOperationError {
            code: "badRequest",
            details: None,
            message: operation_failure_message(&create, "git worktree add failed."),
            scope_rejection: false,
        }
        .into());
    }
    let parent_name = context
        .parent_project
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("Project");
    let project = register_project_worktree_path(
        state,
        &target.path,
        &format!("{parent_name}-{}", target.name),
        "projectAdded",
    )?;
    made.registered_project_id = Some(value_text(&project, "projectId")?);
    super::draft_move_steps::advance(
        &request.project_id,
        &request.session_id,
        super::draft_move_steps::STEP_SETUP,
        project
            .get("path")
            .and_then(Value::as_str)
            .map(str::to_string),
    );
    prepare_registered_worktree_project(state, &project, Some(&context.source_project_id)).await?;
    Ok(project)
}

/// An existing worktree of the project, picked by its key from the latest list: registered as a
/// worktree project when it is not one yet, no branch made and no setup command run (Add
/// Worktree's Open Existing).
async fn open_existing_for_move(
    state: &AppState,
    context: &ProjectWorktreeOperationContext,
    request: &DraftMoveRequest,
    made: &mut MadeForMove,
) -> std::result::Result<Value, ProjectWorktreeOperationError> {
    let key = request.worktree_key.clone().unwrap_or_default();
    let selected = project_worktree_options(context)
        .await?
        .into_iter()
        .find(|option| option.worktree_key == key)
        .ok_or_else(|| {
            DomainStateError::bad_request(
                "That worktree is no longer in this project's worktree list.",
            )
        })?;
    let project =
        register_project_worktree_path(state, &selected.path, &selected.name, "projectAdded")?;
    if !selected.is_registered {
        made.registered_project_id = Some(value_text(&project, "projectId")?);
    }
    prepare_registered_worktree_project(state, &project, None).await?;
    Ok(project)
}

/// The draft's agent started in the worktree project, then the first message sent to it.
pub(crate) async fn start_moved_session(
    state: &AppState,
    worktree_project: &Value,
    request: &DraftMoveRequest,
    draft: &Value,
    from_user: bool,
) -> std::result::Result<MovedSession, ProjectWorktreeOperationError> {
    let blocking_state = state.clone();
    let project = worktree_project.clone();
    let draft = draft.clone();
    let text = request.text.clone();
    let images = request.image_paths.clone();
    let held = request.first_row.clone();
    let moved = tokio::task::spawn_blocking(move || {
        let first = FirstMessage {
            text: &text,
            images: &images,
            from_user,
            held,
        };
        create_and_start_moved_session(&blocking_state, &project, &draft, first)
    })
    .await
    .map_err(|error| DomainStateError {
        code: "internalError",
        message: format!("Worktree session task failed: {error}"),
    })??;
    crate::session_chat_queue_runtime::broadcast_session_chat_queue_state(
        state,
        &moved.project_id,
        &moved.session_id,
    );
    Ok(moved)
}

/*
CDXC:Worktrees 2026-12-26 WHY:
The user's first message used to be typed straight into the moved chat's agent after a wait for its
input box, so until the agent recorded it, about 8 seconds later, the new chat had no trace of it and
showed the empty "What should we build" page. It is now a startup send in the new session's
queue before the move reads as done, as the first message of any new chat is, so every client draws
it from the moment the chat opens, the queue hands it over as soon as the agent takes input, and it
survives a gxserver restart. A message the queue refuses (a picture that can't be kept) fails the
move, so it goes back to the chat box instead of being lost.
SEE-ALSO: packages/gx-chat-core/src/menus/draft_worktree.rs (its bubble in the chat it left).
*/
struct FirstMessage<'a> {
    text: &'a str,
    images: &'a [String],
    from_user: bool,
    /// Its row in the draft's queue, which comes over when the move is done
    /// (`draft_move_messages::take_along`).
    held: Option<String>,
}

/// Puts the first message in the moved session's queue and answers its row's id.
fn queue_first_message(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    first: FirstMessage<'_>,
) -> std::result::Result<Option<String>, DomainStateError> {
    let FirstMessage {
        text,
        images,
        from_user,
        held,
    } = first;
    // The user's own first message: its pills and Boosts go with it as from the chat box
    // (session_chat_queue_runtime/send.rs `users_own_words`).
    if from_user {
        crate::session_chat_send::sender_mark::note_user_send(
            &state.paths,
            project_id,
            session_id,
            text,
        );
    }
    if held.is_some() {
        let db = open_repository(state)?;
        crate::agents::note_first_message_words(
            &DomainRepository::new(&db, state.metadata.server_id.as_str()),
            project_id,
            session_id,
            text,
        )?;
        return Ok(held);
    }
    let params = Map::from_iter([
        ("projectId".into(), json!(project_id)),
        ("sessionId".into(), json!(session_id)),
        ("text".into(), json!(text)),
        ("imagePaths".into(), json!(images)),
        ("startupSend".into(), json!(true)),
    ]);
    crate::session_chat_queue::handle_session_chat_queue_endpoint(
        &state.paths,
        state.metadata.server_id.as_str(),
        "/api/queueSessionChatPrompt",
        &params,
    )
    .map(|queued| {
        queued
            .value
            .pointer("/prompt/id")
            .and_then(Value::as_str)
            .map(str::to_string)
    })
}

/// The ordinary create path (the same `create_session`, identity pass and provider start
/// `createWorktreeSession` uses) for the draft's launch rebuilt in the worktree project.
fn create_and_start_moved_session(
    state: &AppState,
    worktree_project: &Value,
    draft: &Value,
    first: FirstMessage<'_>,
) -> std::result::Result<MovedSession, ProjectWorktreeOperationError> {
    let db = open_repository(state)?;
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let project_id = value_text(worktree_project, "projectId")?;
    let mut moved = draft.clone();
    if let Some(row) = moved.as_object_mut() {
        row.insert("projectId".to_string(), json!(project_id));
        row.insert(
            "cwd".to_string(),
            worktree_project.get("path").cloned().unwrap_or(Value::Null),
        );
    }
    let mut create_params = crate::agents::rebuild_draft_for_location(
        &db,
        worktree_project,
        &moved,
        None,
        Some(first.text),
    )?;
    create_params.insert("projectId".to_string(), json!(project_id));
    create_params.insert(
        "cwd".to_string(),
        worktree_project.get("path").cloned().unwrap_or(Value::Null),
    );
    create_params.insert("surface".to_string(), json!("workspace"));
    let created = repository.create_session(&create_params, false)?;
    let identity =
        apply_created_session_identity(&repository, &created, &create_params).and_then(|session| {
            Ok((
                value_text(&session, "projectId")?,
                value_text(&session, "sessionId")?,
                session,
            ))
        });
    let (project_id, session_id, session) = match identity {
        Ok(identity) => identity,
        Err(error) => {
            remove_created_worktree_session_row(&repository, &created);
            return Err(error.into());
        }
    };
    let agent_settings = read_agent_settings(&db)?;
    let zmx_context = ZmxServerContext {
        auth_token_file: state.paths.auth_token_file.to_string_lossy().to_string(),
        base_url: format!(
            "http://{}:{}",
            state.config.listeners.local.host, state.config.listeners.local.port
        ),
    };
    let lifecycle = lifecycle_params(&project_id, &session_id);
    let left = (
        value_text(draft, "projectId")?,
        value_text(draft, "sessionId")?,
    );
    let came = (project_id.clone(), session_id.clone());
    let take_back = || {
        // The draft stays open after a failed move, so it is the coordinator again.
        let _ = crate::coordinators::carry_coordinator_to_restored_session(&db, &came, &left);
        let _ = dispatch_zmx_lifecycle_endpoint(
            &repository,
            "/api/killSession",
            &lifecycle,
            &zmx_context,
            &agent_settings,
        );
        let _ = repository.remove_session(&lifecycle);
    };
    // CDXC:Coordinators 2026-12-26 WHY: The moved chat is a new session, and the coordinator record is keyed by session, so a coordinator's new chat started in a worktree kept only the skill line: no crown, no Work panel, and its threads had nobody to report to. It goes along before the agent starts, which reads it at once.
    if let Err(error) =
        crate::coordinators::carry_coordinator_to_restored_session(&db, &left, &came)
    {
        take_back();
        return Err(error.into());
    }
    if let Err(error) = dispatch_zmx_lifecycle_endpoint(
        &repository,
        "/api/startSessionProvider",
        &lifecycle,
        &zmx_context,
        &agent_settings,
    ) {
        take_back();
        return Err(worktree_session_zmx_error(error).into());
    }
    // The first message follows the startup model through the same queue.
    crate::session_chat_opencode::queue_start_model(&db, worktree_project, &session);
    let first_prompt_id = match queue_first_message(state, &project_id, &session_id, first) {
        Ok(prompt_id) => prompt_id,
        Err(error) => {
            take_back();
            return Err(error.into());
        }
    };
    let _ = schedule_presentation_session_delta(state, &db, &repository, &project_id, &session_id);
    Ok(MovedSession {
        project_id,
        session_id,
        first_prompt_id,
    })
}

/// Takes back what a failed move made: the project it registered, then the checkout and the
/// branch it created. Best effort, like `rollback_worktree_session_checkout`: the move has already
/// failed, so a cleanup failure must not replace its reason.
pub(crate) async fn rollback_draft_move(
    state: &AppState,
    context: &ProjectWorktreeOperationContext,
    made: MadeForMove,
) {
    if let Some(project_id) = made.registered_project_id.as_deref() {
        if remove_worktree_project_row(state, project_id).is_ok() {
            let _ = schedule_deleted_worktree_project_delta(state, project_id);
        }
    }
    if let Some(root) = made.session_folder {
        super::multi_repo::discard_session_folder(root).await;
        return;
    }
    let Some(checkout) = made.checkout else {
        return;
    };
    let mut remove_params = Map::new();
    remove_params.insert(
        "worktreePath".to_string(),
        Value::String(checkout.path.clone()),
    );
    remove_params.insert("force".to_string(), Value::Bool(true));
    let _ = run_project_worktree_action(
        &context.projects,
        "remove",
        &context.parent_path,
        remove_params,
    )
    .await;
    let _ =
        run_project_worktree_action(&context.projects, "prune", &context.parent_path, Map::new())
            .await;
    // The branch is this move's: `resolve_unique_project_worktree_target` picked a name no branch had.
    let mut branch_params = Map::new();
    branch_params.insert("branch".to_string(), Value::String(checkout.branch.clone()));
    let _ = run_project_git_action(
        &context.projects,
        "deleteLocalBranchForce",
        &context.parent_path,
        branch_params,
    )
    .await;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DraftEnd {
    Closed,
    /// There is none to close.
    LeftAlone,
    /// Someone prompted it in its own terminal, so it is theirs.
    ItsOwnChat,
    /// It still holds something of the user's that could not move: closed, nobody would find it.
    TryAgain,
}

/// Closes the draft a finished move left behind, once everything the user wrote in it is in the new
/// chat. `typed`: what its chat box still holds, as `draft_move_messages::carry_typed_text` reads it.
fn finish_draft_move(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    moved: bool,
    typed: Option<&Map<String, Value>>,
) -> DraftEnd {
    if !moved
        && !matches!(
            read_move(project_id, session_id),
            Some(DraftMoveStatus::Done { .. })
        )
    {
        return DraftEnd::LeftAlone;
    }
    let from = (project_id, session_id);
    let to = match worktree_move(project_id, session_id) {
        Some(DraftMoveStatus::Done {
            project_id,
            session_id,
            ..
        }) => Some((project_id, session_id)),
        _ => None,
    };
    let not_moved = |what: &str, to: &(String, String), error: DomainStateError| {
        log_worktree_session_failure(state, what, &to.0, &to.1, &error.message);
        DraftEnd::TryAgain
    };
    // Nothing left as a rule: the move took them along.
    if let Some(to) = &to {
        let rest = super::draft_move_messages::take_along(state, from, (&to.0, &to.1), || ());
        if let Err(error) = rest {
            return not_moved("draftWorktree.messagesNotMoved", to, error);
        }
    }
    let Ok((_, session)) = read_draft(state, project_id, session_id) else {
        return DraftEnd::LeftAlone;
    };
    let still_a_draft = crate::agents::session_is_draft(&session);
    // From a chat of its own only what its chat box held as the move ended, never what was typed
    // in it later.
    if let Some(to) = to.as_ref().filter(|_| still_a_draft || typed.is_some()) {
        let text = super::draft_move_messages::carry_typed_text(state, from, (&to.0, &to.1), typed);
        if let Err(error) = text {
            return not_moved("draftWorktree.typedTextNotMoved", to, error);
        }
    }
    if !still_a_draft {
        return match is_its_own_chat(state, project_id, session_id) {
            true => DraftEnd::ItsOwnChat,
            false => DraftEnd::LeftAlone,
        };
    }
    let mut params = lifecycle_params(project_id, session_id);
    params.insert("action".into(), json!("close"));
    params.insert("reason".into(), json!(DRAFT_MOVED_CLOSE_REASON));
    params.insert("closeSource".into(), json!("server.draftMovedToWorktree"));
    let response = dispatch_zmx_lifecycle_http_blocking(
        state,
        "/api/transitionSession".to_string(),
        "draft-worktree-move".to_string(),
        params,
    );
    if let Ok(db) = open_gxserver_database(&state.paths) {
        let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
        let _ =
            schedule_presentation_session_delta(state, &db, &repository, project_id, session_id);
    }
    match response.response.status().is_success() {
        true => DraftEnd::Closed,
        false => DraftEnd::LeftAlone,
    }
}

pub(crate) async fn handle_draft_worktree_http(
    state: &AppState,
    caller: &crate::security::Principal,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let params = match read_domain_rpc_params(body) {
        Ok(params) => params,
        Err(error) => return domain_error_response(endpoint_path, request_id, error),
    };
    match draft_worktree(
        state,
        &params,
        caller.is_owner_device(),
        caller.is_users_own_caller(),
    )
    .await
    {
        Ok(result) => routed_json(
            Some(endpoint_path),
            StatusCode::OK,
            rpc_success(request_id, result),
        ),
        Err(error) => project_worktree_operation_error_response(endpoint_path, request_id, error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_choice_is_remembered_in_the_projects_runtime_settings() {
        let project = json!({
            "projectId": "P1",
            "runtimeSettings": { "other": 1 },
        });
        assert_eq!(
            DraftWorktreeMemory::read(&project),
            DraftWorktreeMemory::default()
        );
        let memory = DraftWorktreeMemory {
            mode: Some(DraftWorktreeMode::NewWorktree),
            base_branch: Some("develop".to_string()),
        };
        let runtime = memory.written_into(&project);
        assert_eq!(runtime.get("other"), Some(&json!(1)));
        let stored = json!({ "projectId": "P1", "runtimeSettings": runtime });
        assert_eq!(DraftWorktreeMemory::read(&stored), memory);
        // Back to This folder keeps the base branch for next time.
        let folder = DraftWorktreeMemory {
            mode: Some(DraftWorktreeMode::Folder),
            ..memory.clone()
        };
        let stored = json!({ "runtimeSettings": folder.written_into(&stored) });
        assert_eq!(
            DraftWorktreeMemory::read(&stored).mode,
            Some(DraftWorktreeMode::Folder)
        );
        assert_eq!(
            DraftWorktreeMemory::read(&stored).base_branch.as_deref(),
            Some("develop")
        );
    }

    #[test]
    fn a_start_needs_a_message_and_an_existing_worktree_needs_its_key() {
        let base = |start: Value| {
            let mut params = Map::new();
            params.insert("projectId".into(), json!("P3lv0"));
            params.insert("sessionId".into(), json!("G12k8"));
            params.insert("start".into(), start);
            DraftMoveRequest::read(&params)
        };
        assert!(base(json!({ "mode": "newWorktree", "text": "  " })).is_err());
        assert!(base(json!({ "mode": "folder", "text": "hi" })).is_err());
        assert!(base(json!({ "mode": "existingWorktree", "text": "hi" })).is_err());
        let request = base(json!({
            "mode": "existingWorktree",
            "text": "hi",
            "worktreeKey": "k1",
            "imagePaths": ["/tmp/a.png"],
        }))
        .expect("existing worktree start");
        assert_eq!(request.mode, DraftWorktreeMode::ExistingWorktree);
        assert_eq!(request.worktree_key.as_deref(), Some("k1"));
        assert_eq!(request.image_paths, vec!["/tmp/a.png".to_string()]);
        let request = base(json!({ "mode": "newWorktree", "text": "hi", "baseBranch": "main" }))
            .expect("new worktree start");
        assert_eq!(request.base_branch.as_deref(), Some("main"));
    }

    #[test]
    fn one_move_at_a_time_and_its_result_stays_readable() {
        let (project, session) = ("Ptest-move", "Stest-move");
        assert!(begin_move(project, session, "Creating…".to_string(), true));
        assert!(!begin_move(project, session, "Creating…".to_string(), true));
        write_move(
            project,
            session,
            DraftMoveStatus::Failed {
                message: "nope".to_string(),
            },
        );
        assert_eq!(
            move_value(project, session),
            json!({ "status": "failed", "message": "nope", "takesMessages": true })
        );
        // A failed move can be tried again.
        assert!(begin_move(project, session, "Creating…".to_string(), true));
        write_move(
            project,
            session,
            DraftMoveStatus::Done {
                project_id: "P2".to_string(),
                session_id: "S2".to_string(),
                first_prompt_id: Some("Q2".to_string()),
            },
        );
        assert_eq!(
            move_value(project, session),
            json!({
                "status": "done",
                "projectId": "P2",
                "sessionId": "S2",
                "firstPromptId": "Q2",
                "takesMessages": true,
            })
        );
    }
}
