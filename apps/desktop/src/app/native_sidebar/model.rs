use serde::Deserialize;
use serde_json::Value;
use std::sync::Arc;

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct NativeSidebarSnapshot {
    pub(crate) scroll_scope: String,
    pub(crate) rename_request: Option<NativeSidebarRenameRequest>,
    pub(crate) reveal_request: Option<NativeSidebarRevealRequest>,
    pub(crate) empty_state: Value,
    /// The selected remote machine is not connected: the list says why above what it holds.
    #[serde(skip)]
    pub(crate) machine_notice: Option<ghostex_gx_core::MachineNotice>,
    /// How many computers show, while the user left some out (computers_line.rs).
    #[serde(skip)]
    pub(crate) computers_left_out: Option<super::computers_line::ComputersLeftOut>,
    /// The row after the list that brings the projects with no sessions back.
    #[serde(skip)]
    pub(crate) show_all_projects_row: Option<ghostex_gx_core::ShowAllProjectsRow>,
    /// Shared with the store's runtime facts holder rather than copied per install
    /// (gx_store/runtime_facts.rs).
    pub(crate) hud: std::sync::Arc<Value>,
    pub(crate) groups: Vec<NativeSidebarGroup>,
    pub(crate) selected_machine_id: String,
    pub(crate) machines: Vec<NativeSidebarMachine>,
    pub(crate) spaces: Vec<NativeSidebarSpace>,
    pub(crate) spaces_enabled: bool,
    /// The project headers draw no icons (gx-core `SidebarView::hide_project_icons`).
    #[serde(default)]
    pub(crate) hide_project_icons: bool,
    /// The Bots extension is on, so the Hermes button is drawn.
    pub(crate) bots_enabled: bool,
    /// The list shows the Hermes bots rather than the projects.
    pub(crate) bots_mode: bool,
    /// Some computer has an Autopilot row, so the rail draws the Autopilot button.
    #[serde(default)]
    pub(crate) autopilot_available: bool,
    /// The list shows only Autopilot's rows (gx-core `SidebarMode::Autopilot`).
    #[serde(default)]
    pub(crate) autopilot_mode: bool,
    /// The list shows only the GBots (gx-core `SidebarMode::Gbots`).
    #[serde(default)]
    pub(crate) gbots_mode: bool,
    /// One of Autopilot's rows needs the user (a question, an approval, a failure or an unseen
    /// finish): the rail button's dot.
    #[serde(default)]
    pub(crate) autopilot_needs_you: bool,
    /// The Bots list starts with the pinned Automations row.
    pub(crate) automations_row: bool,
    /// The runs every bot delivered today, drawn on the Automations row.
    pub(crate) automations_today: u64,
    pub(crate) collections: Vec<NativeSidebarCollection>,
    pub(crate) order: Vec<NativeSidebarOrderItem>,
    pub(crate) more_menu: Value,
    /// Each computer's Chief: the selected machine's, or with computers combined this computer's
    /// first (gx-core `SidebarView::chiefs`).
    #[serde(default)]
    pub(crate) chiefs: Vec<NativeSidebarChief>,
    /// The home groups' headers (gx-core `SidebarView::home_headers`): each home group is drawn
    /// with Main Hub's row as its header (native_sidebar/chief.rs).
    #[serde(skip)]
    pub(crate) home_headers: Vec<NativeSidebarHome>,
    /// The machines whose Chief is a home header; the others keep the row under the Spaces bar.
    #[serde(skip)]
    pub(crate) machines_with_home: Vec<String>,
    /// The GBots space's list (gx-core `SidebarView::gbots`), drawn alone in GBots mode
    /// (native_sidebar/gbots_rows.rs).
    #[serde(skip)]
    pub(crate) gbots: Vec<ghostex_gx_core::GbotsSectionView>,
    pub(crate) search_shortcut: Option<String>,
    pub(crate) commands_shortcut: Option<String>,
}

impl NativeSidebarGroup {
    /// Whether the computer `session` runs on is out of reach. The chats of a project the user put
    /// a chat with can be on more than one (flow_lanes in gx-core).
    pub(crate) fn is_out_of_reach(&self, session: &NativeSidebarSession) -> bool {
        let own = session.details.get("stale").and_then(Value::as_bool);
        own.unwrap_or(self.is_stale)
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct NativeSidebarGroup {
    /// A chat's own line instead of a project: what its header draws in place of a project's icon
    /// and folder facts.
    #[serde(skip)]
    pub(crate) lane: Option<Arc<ghostex_gx_core::LaneView>>,
    #[serde(skip)]
    pub(crate) title_tooltip: Option<ghostex_gx_core::ProjectTooltip>,
    pub(crate) group_id: String,
    pub(crate) storage_id: String,
    pub(crate) summary: Value,
    pub(crate) collapsed: bool,
    pub(crate) hover_actions_expanded: bool,
    /// Behind an `Arc` because they are the heavy part of a group and never change on their own:
    /// the header buttons carry the agent launcher, whose rows each hold a logo data URL of up to
    /// eight kilobytes. A snapshot is cloned whole on every patch and whenever a clock wake moves
    /// one row's label, and those two must not copy a few hundred kilobytes of menu JSON.
    pub(crate) menu: Arc<Value>,
    pub(crate) header_actions: Arc<Vec<Value>>,
    pub(crate) sections: Vec<NativeSidebarSection>,
    pub(crate) title: String,
    pub(crate) is_active: bool,
    /// The home project (Main Hub).
    #[serde(default)]
    pub(crate) is_home: bool,
    /// No project (gxserver `isNoProject`): its "Sessions" section reads "Chats", and it
    /// shows only while it holds a session.
    #[serde(default)]
    pub(crate) is_no_project: bool,
    #[serde(default)]
    pub(crate) is_stale: bool,
    /// The project a user-made session group belongs to (gx-core `owner_project_group_id`); the
    /// list draws the group inside that project's block.
    #[serde(default)]
    pub(crate) owner_group_id: Option<String>,
    /// One of this project's session groups holds the focused session.
    #[serde(default)]
    pub(crate) holds_active_session_group: bool,
    /// The project's coordinator while it is the project's only chat: a click on the header opens it
    /// (gx-core `GroupView::only_coordinator`).
    #[serde(default)]
    pub(crate) only_coordinator: Option<String>,
    /// Unfolding the project would show nothing else (gx-core `GroupView::nothing_to_unfold`).
    #[serde(default)]
    pub(crate) nothing_to_unfold: bool,
    /// The machines a project the one-list sidebar merged is on (gx-core `GroupCore::machine_names`),
    /// for its tooltip and for what it hides of them (computers_line.rs).
    #[serde(default)]
    pub(crate) machine_names: Vec<SidebarMachineChip>,
    /// The project's folder is missing: the slashed computer after its name and the popover it
    /// opens (gx-core `FolderProblemView`, native_sidebar/folder_mark.rs).
    #[serde(skip)]
    pub(crate) folder_problem: Option<ghostex_gx_core::FolderProblemView>,
    /// The project's folders while it has extra folders: the header's folder count chip and the
    /// rows it unfolds (native_sidebar/project_folders.rs).
    #[serde(skip)]
    pub(crate) folders: Option<std::sync::Arc<super::project_folders::NativeProjectFolders>>,
    /// The folder rows are unfolded (gx-core `GroupCore::folders_expanded`).
    #[serde(default)]
    pub(crate) folders_expanded: bool,
    pub(crate) project_context: Option<Value>,
    pub(crate) remote_machine_context: Option<Value>,
    #[serde(deserialize_with = "deserialize_sessions")]
    pub(crate) sessions: Vec<Arc<NativeSidebarSession>>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct NativeSidebarSection {
    pub(crate) id: String,
    pub(crate) collapsed: bool,
    pub(crate) count: usize,
    pub(crate) contains_active_session: bool,
    pub(crate) working_count: usize,
    pub(crate) attention_count: usize,
    #[serde(default)]
    pub(crate) background_work_count: usize,
    pub(crate) question_count: usize,
    /// Rows waiting for approval: the red dot (gx-core `SessionRow::needs_you`).
    #[serde(default)]
    pub(crate) approval_count: usize,
    pub(crate) session_ids: Vec<String>,
    /// The heading's right-click menu; only the Parked heading has one (Sleep All, Close All).
    #[serde(skip)]
    pub(crate) menu: Option<Arc<Value>>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct NativeSidebarSession {
    pub(crate) session_id: String,
    /// A computer's Chief of Staff (gx-core `SessionRow::is_chief`): its right-click menu starts
    /// with New Chat, Change Agent and its editors (native_sidebar/chief.rs).
    #[serde(default)]
    pub(crate) is_chief: bool,
    /// The one Ghostex AI or Autopilot supervisor row of its computer that reads the computer's name
    /// (gx-core `SessionRow::named_by_computer`): it draws its computer's icon.
    #[serde(default)]
    pub(crate) named_by_computer: bool,
    /// A thread started by a coordinator (`SessionRow::coordinator_parent.is_some() && !row.lead_linked`).
    #[serde(default)]
    pub(crate) is_coordinator_thread: bool,
    /// A coordinator's worker, whose row draws no status dot but the yellow working one
    /// (`worker_working_dot`; gx-core `SessionRow::shows_status_dot`).
    #[serde(default)]
    pub(crate) hides_status: bool,
    /// On Ghostex AI's one row: what the Ghostex AI of another computer wants, drawn in place of the
    /// row's own dot (gx-core `SessionRow::elsewhere_dot`).
    #[serde(skip)]
    pub(crate) elsewhere_dot: Option<ghostex_gx_core::TileStatus>,
    /// A coordinator's worker whose thread works: its row draws the yellow working dot and nothing
    /// else of its status (gx-core `SessionRow::shows_worker_working_dot`).
    #[serde(default)]
    pub(crate) worker_working_dot: bool,
    pub(crate) display_title: Option<String>,
    pub(crate) alias: String,
    pub(crate) activity: String,
    #[serde(default)]
    pub(crate) has_background_work: bool,
    /// A coordinator's news the user has not seen (gx-core `SessionRow::has_unseen_news`).
    #[serde(default)]
    pub(crate) has_unseen_news: bool,
    #[serde(default)]
    pub(crate) model_selection_failed: bool,
    /// The session's program reported `error` (OSC 7501) and drives its status.
    #[serde(default)]
    pub(crate) program_status_failed: bool,
    /// Stuck on a permission prompt or approval card only the user can grant (the red dot).
    #[serde(default)]
    pub(crate) awaiting_approval: bool,
    /// Working with no output for long enough to count as stuck (gx-core `SessionRow::stuck`): the
    /// red dot, like a failure.
    #[serde(default)]
    pub(crate) stuck: bool,
    /// RFC3339 reset time when a session is on a usage or quota limit (Q4460/Q4461, Q4472).
    #[serde(default)]
    pub(crate) quota_resets_at: Option<String>,
    /// Usage or quota wait state (`"blocked"` or `"waiting"`).
    #[serde(default)]
    pub(crate) quota_wait_state: Option<String>,
    pub(crate) agent_icon: Option<String>,
    pub(crate) kind: Option<String>,
    pub(crate) session_kind: Option<String>,
    pub(crate) is_focused: bool,
    pub(crate) is_visible: bool,
    #[serde(default)]
    pub(crate) is_pinned: bool,
    #[serde(default)]
    pub(crate) is_draft: bool,
    pub(crate) last_interaction_at: Option<String>,
    pub(crate) lifecycle_state: Option<String>,
    pub(crate) session_note: Option<String>,
    pub(crate) favicon_data_url: Option<String>,
    #[serde(default)]
    pub(crate) has_composer_draft: bool,
    #[serde(default)]
    pub(crate) queued_prompt_count: u64,
    /// When gxserver gave up on the user's last rename; the title shakes for a fresh one
    /// (`ghostex_gx_core::rename_shake_key`).
    #[serde(default)]
    pub(crate) rename_failed_at: Option<String>,
    /// What a work-mode session is linked to, present only when it has links: the card's second
    /// line (native_sidebar/work_chips.rs).
    #[serde(skip)]
    pub(crate) work: Option<Arc<ghostex_gx_core::SessionWork>>,
    /// Every PR, GitHub issue and Linear ticket the session is linked to, present only when it has
    /// one: the line a hovered card opens (native_sidebar/link_chips.rs).
    #[serde(skip)]
    pub(crate) links: Option<Arc<ghostex_gx_core::SessionLinks>>,
    #[serde(flatten)]
    pub(crate) details: serde_json::Map<String, Value>,
}

impl NativeSidebarSession {
    pub(crate) fn title(&self) -> &str {
        self.display_title.as_deref().unwrap_or(&self.alias)
    }

    pub(crate) fn is_browser(&self) -> bool {
        self.kind.as_deref() == Some("browser") || self.session_kind.as_deref() == Some("browser")
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct NativeSidebarMachine {
    pub(crate) working_count: usize,
    pub(crate) attention_count: usize,
    #[serde(default)]
    pub(crate) background_work_count: usize,
    #[serde(default)]
    pub(crate) question_count: usize,
    /// Rows waiting for approval: the red dot (gx-core `SessionRow::needs_you`).
    #[serde(default)]
    pub(crate) approval_count: usize,
    /// Rows with the red failed dot, not waiting for approval (gx-core `TileStatus::Failed`).
    #[serde(default)]
    pub(crate) failed_count: usize,
    pub(crate) id: String,
    pub(crate) label: String,
    pub(crate) state: String,
    pub(crate) message: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct NativeSidebarSpace {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) icon: String,
    pub(crate) color: String,
    pub(crate) selected: bool,
    pub(crate) contains_active_session: bool,
    pub(crate) working_count: usize,
    pub(crate) attention_count: usize,
    #[serde(default)]
    pub(crate) background_work_count: usize,
    #[serde(default)]
    pub(crate) question_count: usize,
    /// Rows waiting for approval: the red dot (gx-core `SessionRow::needs_you`).
    #[serde(default)]
    pub(crate) approval_count: usize,
    /// Rows with the red failed dot, not waiting for approval (gx-core `TileStatus::Failed`).
    #[serde(default)]
    pub(crate) failed_count: usize,
    /// A hidden Space, in the row only while Show Hidden is on, and drawn dimmed there.
    #[serde(default)]
    pub(crate) hidden: bool,
    /// Muted: no dots (gx-core `SpaceView::muted`).
    #[serde(default)]
    pub(crate) muted: bool,
    /// How many of its chats wait on the user, said only on its hover card.
    #[serde(default)]
    pub(crate) muted_waiting: usize,
    /// Another workspace's Space this window shows too: that workspace's id and name (gx-core
    /// `SpaceView::joined_workspace`). Its hover card names that workspace.
    #[serde(default)]
    pub(crate) joined_workspace: Option<(String, String)>,
    /// The uploaded logo the tile draws in place of `icon` (gx-core `SpaceView::logo`).
    #[serde(default)]
    pub(crate) logo: Option<String>,
    /// That logo is the icon of the Space's first project (gx-core `SpaceView::first_project`).
    #[serde(default)]
    pub(crate) logo_is_project: bool,
}

impl NativeSidebarSpace {
    /// What the Space's tile dot and tooltip draw (status.rs `TileCounts`).
    pub(crate) fn tile_counts(&self) -> super::status::TileCounts {
        super::status::TileCounts {
            approval: self.approval_count,
            failed: self.failed_count,
            question: self.question_count,
            attention: self.attention_count,
            working: self.working_count,
            background_work: self.background_work_count,
        }
    }
}

impl NativeSidebarMachine {
    /// What the computer's tile dot and tooltip draw (status.rs `TileCounts`).
    pub(crate) fn tile_counts(&self) -> super::status::TileCounts {
        super::status::TileCounts {
            approval: self.approval_count,
            failed: self.failed_count,
            question: self.question_count,
            attention: self.attention_count,
            working: self.working_count,
            background_work: self.background_work_count,
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct NativeSidebarOrderItem {
    pub(crate) kind: String,
    pub(crate) id: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct NativeSidebarCollection {
    pub(crate) awake_count: u64,
    pub(crate) collection_id: String,
    pub(crate) title: String,
    pub(crate) color: String,
    pub(crate) group_ids: Vec<String>,
    pub(crate) collapsed: bool,
    pub(crate) contains_active_session: bool,
    pub(crate) working_count: usize,
    pub(crate) attention_count: usize,
    #[serde(default)]
    pub(crate) background_work_count: usize,
    #[serde(default)]
    pub(crate) question_count: usize,
    /// Rows waiting for approval: the red dot (gx-core `SessionRow::needs_you`).
    #[serde(default)]
    pub(crate) approval_count: usize,
    pub(crate) menu: Arc<Value>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct NativeSidebarRevealRequest {
    pub(crate) session_id: String,
    pub(crate) request_id: u64,
    /// The list goes along with the user, who did not ask for the row: it moves only when the row
    /// is out of sight, and does not flash it.
    #[serde(default)]
    pub(crate) follows: bool,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct NativeSidebarRenameRequest {
    pub(crate) collection_id: String,
    pub(crate) request_id: u64,
}

/// One computer a project is on (gx-core `MachineChip`).
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
pub(crate) struct SidebarMachineChip {
    pub(crate) name: String,
    pub(crate) machine_id: String,
    /// The user hid this computer's sessions in this project (its ⋯ menu's Computers).
    #[serde(default)]
    pub(crate) hidden: bool,
    /// While hidden, the most urgent wait among the rows it hides: `approval`, `question` or
    /// `attention`.
    #[serde(default)]
    pub(crate) hidden_needs_you: Option<String>,
}

fn deserialize_sessions<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<Arc<NativeSidebarSession>>, D::Error> {
    Vec::<NativeSidebarSession>::deserialize(deserializer)
        .map(|sessions| sessions.into_iter().map(Arc::new).collect())
}

/// One computer's home group header (gx-core `HomeHeaderView`).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct NativeSidebarHome {
    /// The home project's group.
    pub(crate) group_id: String,
    /// `local`, or the remote machine's id.
    pub(crate) machine_id: String,
    pub(crate) machine_label: String,
    /// Its short name (gx-core computer_short_names.rs), which the "Ask anything" row reads.
    pub(crate) machine_short_label: String,
    /// That computer's Chief; `None` before its first open.
    pub(crate) chief: Option<NativeSidebarChief>,
    /// The dot of that row for another computer's Ghostex AI (gx-core `HomeHeaderView::elsewhere_dot`).
    pub(crate) elsewhere_dot: Option<ghostex_gx_core::TileStatus>,
}

/// One computer's Chief row (gx-core `ChiefRowView`).
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct NativeSidebarChief {
    /// `local`, or the remote machine's id.
    pub(crate) machine_id: String,
    pub(crate) machine_label: String,
    pub(crate) is_local: bool,
    pub(crate) project_id: String,
    pub(crate) session_id: String,
    /// The row's sidebar session id (`<machine>:<project>:<session>` for a remote one).
    pub(crate) sidebar_session_id: String,
    pub(crate) activity: String,
    pub(crate) has_question: bool,
    pub(crate) awaiting_approval: bool,
    pub(crate) has_background_work: bool,
    /// A failed model change, a failed program status or a stuck turn: the red dot.
    pub(crate) failed: bool,
    pub(crate) lifecycle_state: String,
    pub(crate) is_focused: bool,
}
