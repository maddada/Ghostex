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
    settings_list_item, settings_note_row, settings_select, toggle_dropdown,
};
use super::super::agents::logos::agent_icon;
use super::super::agents::model::{AgentButton, agents_from_hud, supports_accept_all};
use super::*;

const LEVEL_SELECT_WIDTH: f32 = 220.0;
const PROJECT_ICON: &str = "modals/settings/folder.svg";
const GBOT_ICON: &str = "modals/settings/robot.svg";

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
    /// How much it may do, to sort by.
    rank: usize,
    /// A GBot that runs on another computer.
    elsewhere: bool,
}

/// A GBot's own levels beside the computer's, by how much they allow.
fn gbot_rank(approval: &str) -> usize {
    match approval {
        "full" => 2,
        "edits" | "auto" => 1,
        _ => 0,
    }
}

fn add_exception_state(page: &mut PermissionsTab) -> &mut DropdownState {
    &mut page.add_exception
}

impl PermissionsTab {
    pub(super) fn read_gbots(&mut self, cx: &mut Context<Self>) {
        self.gbots_call(json!({ "op": "list" }), cx);
    }

    /// One `/api/gbots` call on this computer; a change reads the list again after it.
    fn gbots_call(&mut self, params: Value, cx: &mut Context<Self>) {
        if !self.store.read(cx).request().gxserver_rpc_available {
            return;
        }
        let read = params["op"] == "list";
        let this = cx.weak_entity();
        store_machine_gxserver_rpc(
            &self.store.clone(),
            None,
            "/api/gbots",
            params,
            CALL_TIMEOUT,
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    match result {
                        Ok(answer) if read => {
                            page.gbots = answer["bots"].as_array().cloned().unwrap_or_default();
                        }
                        Ok(_) => {
                            page.error = None;
                            page.read_gbots(cx);
                        }
                        // GBots are off here: there is nothing to list.
                        Err(_) if read => page.gbots.clear(),
                        Err(error) => {
                            page.error = Some(error);
                            page.read_gbots(cx);
                        }
                    }
                    cx.notify();
                });
            },
            cx,
        );
    }

    fn candidates(&self, cx: &App) -> Vec<Candidate> {
        let values = self.values(cx);
        let projects = self
            .autopilot
            .iter()
            .filter_map(|view| view["projects"].as_array())
            .flatten()
            .filter_map(|project| {
                let id = project["projectId"].as_str()?;
                let own = project_override(values.map(), id);
                Some(Candidate {
                    follower: Follower::Project(id.to_string()),
                    name: project["name"].as_str().unwrap_or(id).to_string(),
                    own: own.map(|level| level.as_str().to_string()),
                    rank: own.map_or(0, |level| level as usize),
                    elsewhere: false,
                })
            });
        // A gxserver that can't follow the computer answers no level to follow.
        let gbots = self
            .gbots
            .iter()
            .filter(|bot| bot["followedLevelLabel"].is_string());
        let gbots = gbots.filter_map(|bot| {
            let approval = gbot_approval_of(bot);
            Some(Candidate {
                follower: Follower::Gbot(bot["botId"].as_str()?.to_string()),
                name: bot["name"].as_str().unwrap_or("GBot").to_string(),
                rank: gbot_rank(&approval),
                own: (approval != GBOT_FOLLOW).then_some(approval),
                elsewhere: bot["computer"]
                    .as_str()
                    .is_some_and(|computer| computer != "this"),
            })
        });
        projects.chain(gbots).collect()
    }

    /// The agents whose own permission mode, set in their row under Settings > Agents, wins over
    /// the computer's level and a project's.
    fn agents_with_a_level(&self, cx: &App) -> Vec<(AgentButton, PermissionLevel)> {
        agents_from_hud(self.store.read(cx).hud())
            .into_iter()
            .filter(|agent| supports_accept_all(&agent.agent_id, agent.icon.as_deref()))
            .filter_map(|agent| {
                let level = PermissionLevel::of_accept_all_mode(agent.accept_all_mode.as_deref()?)?;
                Some((agent, level))
            })
            .collect()
    }

    pub(super) fn exceptions_section(
        &mut self,
        p: &SettingsPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        let candidates = self.candidates(cx);
        self.drop_closed_draft(&candidates);
        let adding = self.adding_exception.clone();
        let is_adding = |candidate: &Candidate| adding.as_ref() == Some(&candidate.follower);
        let follows = |gbots: bool| {
            candidates
                .iter()
                .filter(|candidate| candidate.own.is_none() && !is_adding(candidate))
                .filter(|candidate| !candidate.elsewhere)
                .filter(|candidate| matches!(candidate.follower, Follower::Gbot(_)) == gbots)
                .count()
        };
        let following = following_line(follows(false), follows(true));
        let mut listed: Vec<(bool, usize, AnyElement)> = Vec::new();
        for candidate in &candidates {
            if candidate.own.is_some() || is_adding(candidate) {
                let row = self.exception_row(p, candidate, window, cx);
                listed.push((candidate.own.is_none(), candidate.rank, row));
            }
        }
        for (agent, level) in self.agents_with_a_level(cx) {
            let row = self.agent_row(p, &agent, level, cx);
            listed.push((false, level as usize, row));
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
            rows.push(settings_note_row(
                p,
                "None. All your projects and GBots follow this computer.",
            ));
        } else if let Some(following) = following {
            rows.push(settings_note_row(p, following));
        }
        let add = self.add_exception_button(p, &candidates, window, cx);
        settings_section(
            p,
            "Exceptions",
            Some("Projects, GBots and agents with a level of their own.".into()),
            add,
            rows,
        )
    }

    fn exception_row(
        &mut self,
        p: &SettingsPalette,
        candidate: &Candidate,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = candidate.follower.row_id();
        let follow = if candidate.elsewhere {
            "Its computer's level"
        } else {
            "This computer's level"
        };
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
            .own
            .clone()
            .unwrap_or_else(|| options[0].value.clone());
        let follower = candidate.follower.clone();
        let select = settings_select(
            self,
            p,
            id,
            &options,
            &current,
            Some(LEVEL_SELECT_WIDTH),
            false,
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
            "An agent's own permission mode wins over this computer's level and a project's.",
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
        let listed = |candidate: &Candidate| candidate.follower == *follower;
        let own = self
            .candidates(cx)
            .into_iter()
            .find(listed)
            .and_then(|it| it.own);
        // Nothing to take off: it was only being added.
        if follows && own.is_none() {
            self.adding_exception = None;
            cx.notify();
            return;
        }
        match follower {
            Follower::Project(id) => self.set_project_level(id.clone(), value, window, cx),
            Follower::Gbot(id) => {
                // In the list at once; the answer reads the GBots again.
                if let Some(bot) = self.gbots.iter_mut().find(|bot| bot["botId"] == **id) {
                    bot["followsLevel"] = json!(follows);
                    bot["approval"] = json!(value);
                }
                self.gbots_call(json!({ "op": "edit", "bot": id, "approval": value }), cx)
            }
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
        let has_own = candidates
            .iter()
            .any(|candidate| candidate.follower == *follower && candidate.own.is_some());
        if has_own || (!menu_open && self.notice == Notice::Closed) {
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
            .filter(|candidate| candidate.own.is_none())
            .peekable();
        free.peek()?;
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
            false,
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
