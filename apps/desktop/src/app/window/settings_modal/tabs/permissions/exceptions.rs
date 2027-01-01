//! Exceptions: the projects, GBots and agents with a level of their own, the ones that may do the
//! most first. Add exception picks another project or GBot; it joins the list, and nothing is
//! saved until a level is picked for it.
//!
//! CDXC:Permissions 2026-12-28 DECISION:
//! User, on the page of layouts for Agent Permissions (Q2 "only different", over a list of every project and GBot): the list holds only what differs from this computer's level, and picking This computer's level takes a row off it again. Supersedes, for GBots, the list of every GBot's level with a Follow this computer button (2026-12-25) and, for projects, the Overrides fold (2026-12-06).
//! SEE-ALSO: CDXC:GBots 2026-12-25 in server/src/gbots/level.rs (why GBots from before it have a level of their own until the user puts them back).
use super::super::super::super::gbot_settings_modal::{
    GBOT_APPROVALS, GBOT_FOLLOW, gbot_approval_of,
};
use super::super::super::fields::{
    DropdownAlign, DropdownRow, DropdownState, description_info_button, searchable_dropdown,
    settings_note_row, settings_select, settings_select_described, toggle_dropdown,
};
use super::super::agents::logos::agent_icon;
use super::super::agents::model::{AgentButton, agents_from_hud, supports_accept_all};
use super::*;

const LEVEL_SELECT_WIDTH: f32 = 220.0;
/// This list's name for `SettingsStore::remember_rows`.
pub(crate) const LIST: &str = "permissions/exceptions";
const PROJECT_ICON: &str = "modals/settings/folder.svg";
const GBOT_ICON: &str = "modals/settings/robot.svg";

/// The level of the permission mode picked for `agent` under Settings > Agents.
fn own_mode(agent: &AgentButton) -> Option<PermissionLevel> {
    PermissionLevel::of_accept_all_mode(agent.accept_all_mode.as_deref()?)
}

/// An agent's id, permission mode and command.
pub(super) type AgentAsks = (String, Option<String>, Option<String>);

/// Something that can have a level of its own on this page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Follower {
    Project(String),
    Gbot(String),
}

impl Follower {
    fn row_id(&self) -> &'static str {
        match self {
            Follower::Project(id) => row_id(format!("permissions-project-{id}")),
            Follower::Gbot(id) => row_id(format!("permissions-gbot-{id}")),
        }
    }
}

/// A project or GBot, with the level of its own if it has one.
struct Candidate {
    follower: Follower,
    name: String,
    /// The level's word in its own dropdown; `None` follows the computer.
    own: Option<String>,
    /// A level picked for it that isn't confirmed yet, in the same words.
    saving: Option<String>,
    /// How much it may do, to sort by.
    rank: usize,
    /// Where its level comes from while it has none of its own.
    follows: Follows,
}

/// Where the level of something with none of its own comes from.
#[derive(Clone, Copy)]
enum Follows {
    ThisComputer(PermissionLevel),
    Agent(PermissionLevel),
    Project(PermissionLevel),
    /// A GBot that runs on another computer, whose level isn't known here.
    ItsComputer,
}

impl Follows {
    fn label(self) -> &'static str {
        match self {
            Follows::ThisComputer(_) => "This computer's level",
            Follows::Agent(_) => "Its agent's level",
            Follows::Project(_) => "Its project's level",
            Follows::ItsComputer => "Its computer's level",
        }
    }

    fn level(self) -> Option<PermissionLevel> {
        match self {
            Follows::ThisComputer(level) | Follows::Agent(level) | Follows::Project(level) => {
                Some(level)
            }
            Follows::ItsComputer => None,
        }
    }

    fn this_computer(self) -> bool {
        matches!(self, Follows::ThisComputer(_))
    }
}

/// Where a GBot's new chats get their level when it has none of its own, and that level, never a
/// stricter one than they get. Its agent's mode and command are gxserver's to read, which says so
/// in `followedFrom` (server/src/gbots/level.rs); its project's and this computer's level come from
/// the settings, so a level picked on this page shows at once.
fn gbot_follows(bot: &Value, settings: &Map<String, Value>) -> Follows {
    if bot["computer"]
        .as_str()
        .is_some_and(|computer| computer != "this")
    {
        return Follows::ItsComputer;
    }
    let project = bot["projectId"].as_str().unwrap_or_default();
    let level = level_for_project(settings, Some(project), None);
    let answered = bot["followedLevel"]
        .as_str()
        .and_then(PermissionLevel::parse);
    let of_agent = match bot["followedFrom"].as_str() {
        Some("agent") => answered,
        Some(_) => None,
        // An older gxserver doesn't say whose level it is: above the settings, it is the agent's.
        None => answered.filter(|answered| *answered > level),
    };
    match of_agent {
        Some(level) => Follows::Agent(level),
        None if project_override(settings, project).is_some() => Follows::Project(level),
        None => Follows::ThisComputer(level),
    }
}

impl Candidate {
    /// It has a level of its own, or one that is being saved or taken off.
    fn listed(&self) -> bool {
        self.own.is_some() || self.saving.is_some()
    }
}

/// A GBot's own levels beside the computer's, by how much they allow.
fn gbot_rank(approval: &str) -> usize {
    match approval {
        "full" => 2,
        "edits" | "auto" => 1,
        _ => 0,
    }
}

/// What this page draws of a GBot.
fn gbot_to_keep(bot: &Value) -> Value {
    const DRAWN: [&str; 10] = [
        "botId",
        "name",
        "agentId",
        "projectId",
        "computer",
        "approval",
        "followsLevel",
        "followedLevel",
        "followedLevelLabel",
        "followedFrom",
    ];
    let drawn = |key: &str| Some((key.to_string(), bot.get(key)?.clone()));
    Value::Object(DRAWN.into_iter().filter_map(drawn).collect())
}

fn add_exception_state(page: &mut PermissionsTab) -> &mut DropdownState {
    &mut page.add_exception
}

/// The projects of Autopilot's answer, then the GBots.
fn candidates_of(
    settings: &Map<String, Value>,
    autopilot: Option<&Value>,
    gbots: &[Value],
) -> Vec<Candidate> {
    let computer = computer_level(settings);
    let projects = autopilot
        .and_then(|view| view["projects"].as_array())
        .into_iter()
        .flatten()
        .filter_map(|project| {
            let id = project["projectId"].as_str()?;
            let own = project_override(settings, id);
            Some(Candidate {
                follower: Follower::Project(id.to_string()),
                name: project["name"].as_str().unwrap_or(id).to_string(),
                own: own.map(|level| level.as_str().to_string()),
                saving: None,
                rank: own.map_or(0, |level| level as usize),
                follows: Follows::ThisComputer(computer),
            })
        });
    // A gxserver that can't follow the computer answers no level to follow.
    let gbots = gbots
        .iter()
        .filter(|bot| bot["followedLevelLabel"].is_string());
    let gbots = gbots.filter_map(|bot| {
        let approval = gbot_approval_of(bot);
        let id = bot["botId"].as_str()?;
        Some(Candidate {
            follower: Follower::Gbot(id.to_string()),
            saving: None,
            name: bot["name"].as_str().unwrap_or("GBot").to_string(),
            rank: gbot_rank(&approval),
            own: (approval != GBOT_FOLLOW).then_some(approval),
            follows: gbot_follows(bot, settings),
        })
    });
    projects.chain(gbots).collect()
}

/// The agents whose own permission mode or command, set in their row under Settings > Agents,
/// wins over the computer's level and a project's.
fn agents_with_a_level_of(
    hud: Option<&Value>,
    settings: &Map<String, Value>,
) -> Vec<(AgentButton, PermissionLevel)> {
    let computer = computer_level(settings);
    agents_from_hud(hud)
        .into_iter()
        .filter_map(|agent| {
            // An older gxserver sends only the mode.
            let level = agent
                .permission_level
                .or_else(|| own_mode(&agent))
                .or(agent
                    .least_permission_level
                    .filter(|least| *least > computer))?;
            let counts = level == PermissionLevel::SkipPermissions
                || supports_accept_all(&agent.agent_id, agent.icon.as_deref());
            counts.then_some((agent, level))
        })
        .collect()
}

/// How many rows the list gets by the answers this page waits for (first_shapes.rs).
pub(crate) fn rows_of(store: &SettingsStore, gbots: &Value, autopilot: &Value) -> usize {
    let settings = store.values();
    let gbots = gbots["bots"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let candidates = candidates_of(settings.map(), Some(autopilot), gbots);
    let agents = agents_with_a_level_of(store.hud(), settings.map());
    candidates.iter().filter(|one| one.listed()).count() + agents.len()
}

impl PermissionsTab {
    pub(super) fn read_gbots(&mut self, cx: &mut Context<Self>) {
        self.load_gbots(false, cx);
    }

    /// An agent's mode or command saved while the page is open reads the GBots again: gxserver
    /// says what they mean for a GBot that follows.
    pub(super) fn follow_agents(&mut self, cx: &mut Context<Self>) {
        let agents = agents_from_hud(self.store.read(cx).hud())
            .into_iter()
            .map(|agent| (agent.agent_id, agent.accept_all_mode, agent.command))
            .collect::<Vec<_>>();
        if self.gbots_agents.as_ref() == Some(&agents) {
            return;
        }
        let known = self.gbots_agents.replace(agents).is_some();
        if known && self.machine.is_none() {
            self.read_gbots(cx);
        }
    }

    /// The GBots switch: while it is on, a list that didn't come couldn't be read.
    fn gbots_on(&self, cx: &App) -> bool {
        self.store.read(cx).values().bool("gbotsEnabled")
    }

    fn load_gbots(&mut self, after_save: bool, cx: &mut Context<Self>) {
        if !self.store.read(cx).request().gxserver_rpc_available {
            self.errors.failed(Asked::ReadGbots, SERVICE_UNREACHABLE);
            return;
        }
        self.gbots_call(
            json!({ "op": "list" }),
            move |page, result, cx| match result {
                Ok(answer) => {
                    page.gbots = answer["bots"].as_array().cloned().unwrap_or_default();
                    page.gbots_read = true;
                    page.gbots_answered = true;
                    let kept: Vec<Value> = page.gbots.iter().map(gbot_to_keep).collect();
                    keep_answer(PAGE, None, "gbots", (kept, true));
                    page.errors.succeeded(Asked::ReadGbots);
                }
                // The list from before stays: it still names every level of a GBot's own.
                Err(error) if after_save || page.gbots_on(cx) => {
                    page.errors.failed(Asked::ReadGbots, error);
                }
                // GBots are off here: there is nothing to list.
                Err(_) => {
                    page.gbots.clear();
                    page.gbots_read = false;
                    page.gbots_answered = true;
                    keep_answer(PAGE, None, "gbots", (page.gbots.clone(), false));
                    page.errors.succeeded(Asked::ReadGbots);
                }
            },
            cx,
        );
    }

    /// Saves a GBot's level. Its row stays, with the level picked, until gxserver confirms it; with
    /// no service to save it, it keeps the level it has.
    fn save_gbot_level(&mut self, bot_id: String, approval: String, cx: &mut Context<Self>) {
        if !self.store.read(cx).request().gxserver_rpc_available {
            self.not_saved(SERVICE_UNREACHABLE, cx);
            return;
        }
        self.gbot_saves.insert(bot_id.clone(), approval.clone());
        self.gbots_call(
            json!({ "op": "edit", "bot": bot_id, "approval": approval }),
            move |page, result, cx| {
                // A level picked since then is still being saved.
                if page.gbot_saves.get(&bot_id) == Some(&approval) {
                    page.gbot_saves.remove(&bot_id);
                }
                match result {
                    Ok(answer) => {
                        let saved = &answer["bot"];
                        let listed = page.gbots.iter_mut().find(|bot| bot["botId"] == *bot_id);
                        if let Some(bot) = listed
                            && saved.is_object()
                        {
                            *bot = saved.clone();
                        }
                    }
                    Err(error) => page.not_saved(&error, cx),
                }
                page.load_gbots(true, cx);
            },
            cx,
        );
    }

    /// One `/api/gbots` call on this computer.
    fn gbots_call(
        &mut self,
        params: Value,
        answered: impl FnOnce(&mut Self, Result<Value, String>, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        if !self.store.read(cx).request().gxserver_rpc_available {
            return;
        }
        let this = cx.weak_entity();
        store_machine_gxserver_rpc(
            &self.store.clone(),
            None,
            "/api/gbots",
            params,
            CALL_TIMEOUT,
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    answered(page, result, cx);
                    cx.notify();
                });
            },
            cx,
        );
    }

    fn candidates(&self, cx: &App) -> Vec<Candidate> {
        let settings = self.values(cx);
        let mut candidates = candidates_of(settings.map(), self.autopilot.as_ref(), &self.gbots);
        for candidate in &mut candidates {
            if let Follower::Gbot(id) = &candidate.follower {
                candidate.saving = self.gbot_saves.get(id).cloned();
            }
        }
        candidates
    }

    fn agents_with_a_level(&self, cx: &App) -> Vec<(AgentButton, PermissionLevel)> {
        agents_with_a_level_of(self.store.read(cx).hud(), self.values(cx).map())
    }

    /// The projects and GBots aren't known yet. GBots that couldn't be read keep nobody from the
    /// projects' levels.
    fn waits_for_candidates(&self) -> bool {
        self.waits(Asked::ReadAutopilot)
            || self.waits(Asked::ReadGbots) && !self.errors.has(Asked::ReadGbots)
    }

    /// The list before the first answer: as many rows as it had the last time, or as the projects
    /// and agents that have a level of their own by the settings.
    fn rows_to_come(
        &mut self,
        p: &SettingsPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let values = self.values(cx);
        let level = computer_level(values.map());
        let projects = values
            .map()
            .get(ghostex_settings_catalog::permission_level::PERMISSION_LEVEL_PROJECTS_SETTING)
            .and_then(Value::as_object)
            .map_or(0, Map::len);
        let guess = projects + self.agents_with_a_level(cx).len();
        let count = self.store.read(cx).skeleton_rows(LIST, guess);
        let mut rows = Vec::with_capacity(count + 1);
        for index in 0..count {
            let likely = Candidate {
                follower: Follower::Project(format!("to-come-{index}")),
                name: "Project".to_string(),
                own: Some(level.as_str().to_string()),
                saving: None,
                rank: 0,
                follows: Follows::ThisComputer(level),
            };
            let real = self.exception_row(p, &likely, window, cx);
            let picked = settings_select(
                self,
                p,
                format!("permissions-to-come-{index}"),
                &[option(level.label(), "")],
                "",
                Some(LEVEL_SELECT_WIDTH),
                true,
                None,
                |_: &mut Self, _, _, _| {},
                window,
                cx,
            );
            rows.push(row_to_come(p, index, true, picked, real));
        }
        let line = "None. All your projects and GBots follow this computer.";
        rows.push(line_to_come(p, 300.0, settings_note_row(p, line)));
        rows
    }

    pub(super) fn exceptions_section(
        &mut self,
        p: &SettingsPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        let candidates = self.candidates(cx);
        if self.waits_for_candidates() {
            let rows = self.rows_to_come(p, window, cx);
            let add = self.add_exception_button(p, &candidates, window, cx);
            return exceptions_card(p, add, rows);
        }
        self.drop_closed_draft(&candidates);
        let adding = self.adding_exception.clone();
        let is_adding = |candidate: &Candidate| adding.as_ref() == Some(&candidate.follower);
        let follows = |gbots: bool| {
            candidates
                .iter()
                .filter(|candidate| !candidate.listed() && !is_adding(candidate))
                .filter(|candidate| candidate.follows.this_computer())
                .filter(|candidate| matches!(candidate.follower, Follower::Gbot(_)) == gbots)
                .count()
        };
        let following = following_line(follows(false), follows(true));
        let mut listed: Vec<(bool, usize, AnyElement)> = Vec::new();
        for candidate in &candidates {
            if candidate.listed() || is_adding(candidate) {
                let row = self.exception_row(p, candidate, window, cx);
                listed.push((candidate.own.is_none(), candidate.rank, row));
            }
        }
        for (agent, level) in self.agents_with_a_level(cx) {
            let row = self.agent_row(p, &agent, level, cx);
            listed.push((false, level as usize, row));
        }
        if self.known(Asked::ReadAutopilot) && self.known(Asked::ReadGbots) {
            let count = listed.iter().filter(|(adding, ..)| !*adding).count();
            self.store
                .update(cx, |store, cx| store.remember_rows(LIST, count, cx));
        }
        // The one being added first, then the ones that may do the most.
        listed.sort_by_key(|(adding, rank, _)| (!*adding, std::cmp::Reverse(*rank)));
        let none = listed.is_empty();
        let mut rows: Vec<AnyElement> = listed.into_iter().map(|(_, _, row)| row).collect();
        if self.autopilot.is_none() {
            rows.push(settings_note_row(
                p,
                "Your projects show here once Ghostex's background service answers.",
            ));
        } else if none {
            // GBots that couldn't be read, or follow something else, are not in that claim.
            let gbots_follow =
                self.gbots_read && candidates.iter().all(|it| it.follows.this_computer());
            rows.push(settings_note_row(
                p,
                if gbots_follow {
                    "None. All your projects and GBots follow this computer."
                } else {
                    "None. All your projects follow this computer."
                },
            ));
        } else if let Some(following) = following {
            rows.push(settings_note_row(p, following));
        }
        let add = self.add_exception_button(p, &candidates, window, cx);
        exceptions_card(p, add, rows)
    }

    fn exception_row(
        &mut self,
        p: &SettingsPalette,
        candidate: &Candidate,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = candidate.follower.row_id();
        let follow = candidate.follows.label();
        let (icon, detail, info, options) = match &candidate.follower {
            Follower::Project(_) => (
                PROJECT_ICON,
                "Project and its worktrees",
                "Counts for its open chats too, except where you picked a mode in the chat.",
                std::iter::once(option(follow, ""))
                    .chain(
                        PermissionLevel::ALL
                            .into_iter()
                            .map(|level| option(level.label(), level.as_str())),
                    )
                    .collect::<Vec<_>>(),
            ),
            Follower::Gbot(_) => (
                GBOT_ICON,
                "GBot, for new chats",
                "New chats start at this level. A chat that is already open keeps its own, which its Mode menu changes. Messages from apps (the Bot API) always ask.",
                std::iter::once(option(follow, GBOT_FOLLOW))
                    .chain(
                        GBOT_APPROVALS
                            .iter()
                            .map(|(id, label, _)| option(label, id)),
                    )
                    .collect::<Vec<_>>(),
            ),
        };
        let current = candidate
            .saving
            .clone()
            .or_else(|| candidate.own.clone())
            .unwrap_or_else(|| options[0].value.clone());
        // Under a GBot's first choice: the level it gets from there.
        let from_there = matches!(candidate.follower, Follower::Gbot(_))
            .then(|| candidate.follows.level())
            .flatten()
            .map(|level| level.label().to_string());
        let options = options
            .into_iter()
            .enumerate()
            .map(|(index, it)| (it, from_there.clone().filter(|_| index == 0)))
            .collect::<Vec<_>>();
        let follower = candidate.follower.clone();
        let select = settings_select_described(
            self,
            p,
            id,
            &options,
            &current,
            Some(LEVEL_SELECT_WIDTH),
            false,
            None,
            None,
            move |page: &mut Self, value, window, cx| {
                page.set_exception(&follower, value, window, cx)
            },
            window,
            cx,
        );
        list_row(
            p,
            id,
            settings_icon(icon, 20.0, p.muted).into_any_element(),
            candidate.name.clone(),
            detail,
            info,
            select,
        )
    }

    fn agent_row(
        &self,
        p: &SettingsPalette,
        agent: &AgentButton,
        level: PermissionLevel,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = row_id(format!("permissions-agent-{}", agent.agent_id));
        let change = settings_button(
            p,
            SharedString::from(format!("{id}-change")),
            "Change in Agents",
            Some("modals/settings/arrow-up-right.svg"),
            ButtonVariant::Outline,
            false,
            None,
            |page: &mut Self, _window, cx| {
                page.store.update(cx, |store, cx| {
                    store.scroll_to_section(SettingsTabId::Agents, "agentList", cx)
                })
            },
            cx,
        );
        list_row(
            p,
            id,
            agent_icon(agent.icon.as_deref(), p),
            agent.name.clone(),
            "Agent, in every project",
            if own_mode(agent) == Some(level) {
                "An agent's own permission mode wins over this computer's level and a project's."
            } else {
                "Its command in Settings > Agents lets it do this much, also where this computer or a project has a stricter level."
            },
            h_flex()
                .items_center()
                .gap(px(10.0))
                .child(quiet(p, level.label()))
                .child(change)
                .into_any_element(),
        )
    }

    /// A level picked for a project or GBot; the first choice follows the computer again.
    fn set_exception(
        &mut self,
        follower: &Follower,
        value: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let follows = value.is_empty() || value == GBOT_FOLLOW;
        let only_added = self
            .candidates(cx)
            .iter()
            .any(|candidate| candidate.follower == *follower && !candidate.listed());
        // Nothing to take off: it was only being added.
        if follows && only_added {
            self.adding_exception = None;
            cx.notify();
            return;
        }
        match follower {
            Follower::Project(id) => self.set_project_level(id.clone(), value, window, cx),
            Follower::Gbot(id) => self.save_gbot_level(id.clone(), value, cx),
        }
        cx.notify();
    }

    /// The one being added leaves the list again when its level menu closes without a pick.
    fn drop_closed_draft(&mut self, candidates: &[Candidate]) {
        let Some(follower) = &self.adding_exception else {
            return;
        };
        let id = follower.row_id();
        let menu_open = [&self.fields.open_select, &self.fields.pending_open_select]
            .into_iter()
            .any(|open| open.as_deref() == Some(id));
        let listed = candidates
            .iter()
            .any(|candidate| candidate.follower == *follower && candidate.listed());
        if listed || (!menu_open && self.notice == Notice::Closed) {
            self.adding_exception = None;
        }
    }

    fn add_exception_button(
        &mut self,
        p: &SettingsPalette,
        candidates: &[Candidate],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let query = self.add_exception.query(cx);
        let mut free = candidates
            .iter()
            .filter(|candidate| !candidate.listed())
            .peekable();
        let waits = self.waits_for_candidates();
        if free.peek().is_none() && !waits {
            return None;
        }
        let (kept, rows): (Vec<Follower>, Vec<DropdownRow>) = free
            .filter(|candidate| modal_select_filter_matches(&query, &candidate.name))
            .map(|candidate| {
                let (icon, group) = match candidate.follower {
                    Follower::Project(_) => (PROJECT_ICON, "Projects"),
                    Follower::Gbot(_) => (GBOT_ICON, "GBots"),
                };
                let mut row = DropdownRow::new(candidate.name.clone());
                row.icon = Some(icon);
                row.group = Some(tr_text(group));
                (candidate.follower.clone(), row)
            })
            .unzip();
        let button = settings_button(
            p,
            "permissions-add-exception",
            "Add exception",
            Some(icon::PLUS),
            ButtonVariant::Outline,
            self.wait.off(!waits, false, cx),
            None,
            |page: &mut Self, window, cx| {
                page.fields.close_select();
                toggle_dropdown(page, add_exception_state, "Search...", None, window, cx)
            },
            cx,
        );
        let bounds = self.add_exception.trigger_bounds.clone();
        let menu = searchable_dropdown(
            p,
            "permissions-add-exception-menu",
            &self.add_exception,
            add_exception_state,
            &rows,
            "No matches found.",
            DropdownAlign::End,
            None,
            false,
            None,
            move |page: &mut Self, index, _window, cx| {
                if let Some(follower) = kept.get(index) {
                    page.adding_exception = Some(follower.clone());
                    // Its levels open at once: nothing counts until one is picked.
                    page.fields.pending_open_select = Some(follower.row_id().into());
                    cx.notify();
                }
            },
            window,
            cx,
        );
        Some(
            div()
                .flex_shrink_0()
                .child(
                    div()
                        .on_children_prepainted(capture_child_bounds(bounds, 0))
                        .child(button),
                )
                .children(menu)
                .into_any_element(),
        )
    }
}

/// "On this computer's level: 6 projects, 1 GBot"; `None` when nothing is.
fn following_line(projects: usize, gbots: usize) -> Option<String> {
    let mut parts = Vec::new();
    match projects {
        0 => {}
        1 => parts.push(ghostex_i18n::tr("1 project").to_string()),
        count => parts.push(ghostex_i18n::tr_args(
            "{count} projects",
            &[("count", &count.to_string())],
        )),
    }
    match gbots {
        0 => {}
        1 => parts.push(ghostex_i18n::tr("1 GBot").to_string()),
        count => parts.push(ghostex_i18n::tr_args(
            "{count} GBots",
            &[("count", &count.to_string())],
        )),
    }
    (!parts.is_empty()).then(|| {
        ghostex_i18n::tr_args(
            "On this computer's level: {list}",
            &[("list", &parts.join(", "))],
        )
    })
}

fn exceptions_card(
    p: &SettingsPalette,
    add: Option<AnyElement>,
    rows: Vec<AnyElement>,
) -> Option<gpui::Div> {
    settings_section(
        p,
        "Exceptions",
        Some("Projects, GBots and agents with a level of their own.".into()),
        add,
        rows,
    )
}

/// A row of the list: icon, name with its info icon, the quiet line and the control.
fn list_row(
    p: &SettingsPalette,
    id: &'static str,
    icon: AnyElement,
    name: String,
    detail: &'static str,
    info: &'static str,
    control: AnyElement,
) -> AnyElement {
    let group: SharedString = format!("{id}-group").into();
    let title = h_flex()
        .min_w_0()
        .items_center()
        .gap(px(4.0))
        .child(
            div()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(crate::app::screenshot_mode::masked_string(name)),
        )
        .child(description_info_button(
            p,
            SharedString::from(format!("{id}-info")),
            group.clone(),
            info,
        ));
    div()
        .id(SharedString::from(format!("{id}-row")))
        .group(group)
        .w_full()
        .child(settings_list_item(
            p,
            None,
            Some(icon),
            title,
            Some(div().child(tr_text(detail)).into_any_element()),
            Some(control),
        ))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(level: PermissionLevel, project: Option<PermissionLevel>) -> Map<String, Value> {
        let mut settings = level.preset_patch("2026-12-29T09:00:00.000Z");
        settings.insert(
            PERMISSION_LEVEL_CONFIRMED_SETTING.to_string(),
            json!("2026-12-29T09:00:00.000Z"),
        );
        if let Some(project) = project {
            settings.insert(
                PERMISSION_LEVEL_PROJECTS_SETTING.to_string(),
                json!({ "P1": project.as_str() }),
            );
        }
        settings
    }

    fn shown(bot: Value, settings: &Map<String, Value>) -> (&'static str, Option<PermissionLevel>) {
        let follows = gbot_follows(&bot, settings);
        (follows.label(), follows.level())
    }

    #[test]
    fn an_agent_that_skips_asking_shows_over_its_projects_stricter_level() {
        use PermissionLevel::{AskEverything, AskRisky, SkipPermissions};
        let bot = |from: Value, level: PermissionLevel| json!({ "projectId": "P1", "followedFrom": from, "followedLevel": level.as_str() });
        let strict = settings(AskRisky, Some(AskEverything));
        assert_eq!(
            shown(bot(json!("agent"), SkipPermissions), &strict),
            ("Its agent's level", Some(SkipPermissions))
        );
        // So it does with an older gxserver, which names no source.
        assert_eq!(
            shown(bot(Value::Null, SkipPermissions), &strict),
            ("Its agent's level", Some(SkipPermissions))
        );
        assert_eq!(
            shown(bot(json!("project"), AskEverything), &strict),
            ("Its project's level", Some(AskEverything))
        );
        // A level picked on the page counts before the GBots are read again.
        assert_eq!(
            shown(
                bot(json!("computer"), AskRisky),
                &settings(SkipPermissions, None)
            ),
            ("This computer's level", Some(SkipPermissions))
        );
        assert_eq!(
            shown(
                json!({ "projectId": "P1", "computer": "S2", "followedLevel": "ask-everything" }),
                &strict
            ),
            ("Its computer's level", None)
        );
    }
}
