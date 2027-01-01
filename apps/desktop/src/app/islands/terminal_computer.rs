//! Which computer a terminal of the strip runs on: its icon at the front of the tab, and the list
//! behind it that starts one on another computer. With one computer there is neither.
//!
//! CDXC:Islands 2027-01-01 DECISION:
//! User: "i wanna be able to pick in the tab which machine i use (dropdwn and we show icon of which machine in the tab please)". Their picks: the computer's icon takes the place of the terminal icon "at the front of the tab", with a small arrow (Q4151). "Switch the tab if it's waiting, otherwise open a new tab" (Q4152): a terminal that only waits for a command goes, one with a program running stays, and the other computer opens beside it. A new terminal starts on "the computer of the chat you're in" (Q4153), also after another computer was picked in a terminal. A computer without the project opens "in the home folder there" (Q4154), and the list says so.
//! SEE-ALSO: server/src/zmx/shell_prompt.rs (`zmx_session_is_idle`), and the same on the phone in apps/mobile/app/src/panes/SessionChooser.tsx.

use std::time::Duration;

use futures::FutureExt as _;
use ghostex_gx_core::protocol::PathState;
use ghostex_gx_core::{
    CreateTarget, LOCAL_MACHINE_ID, MachineId, MachineTabInput, ProjectKey, SessionKey,
    terminal_create_target,
};
use ghostex_islands_core::{ContentId, ContentKind, DragSource, TileId};
use gpui::{
    AnyElement, App, Bounds, ClickEvent, Context, InteractiveElement as _, IntoElement as _,
    MouseButton, ParentElement as _, Pixels, Point, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::ElementExt as _;
use serde_json::{Value, json};

use super::bar::RADIUS;
use super::chats::{shell_id, workspace_project_id};
use super::menu::TYPE;
use super::stage::IslandsStage;
use crate::GhostexGpuiApp;
use crate::app::gx_chat::session_directory::{machine_icon, mark_this_computer};
use crate::app::gx_store::flow_lanes::{GHOSTEX_AI_STRIP, NO_PROJECT_STRIP};
use crate::app::gx_store::gx_rpc;
use crate::app::gx_store::unified_new_session::no_project_row;
use crate::app::helpers::{
    titlebar_button_hover_color, titlebar_icon_color, titlebar_svg_icon, titlebar_tooltip,
};
use crate::app::model::GpuiRemoteGxserverRequestTarget;
use crate::app::native_sidebar::computer_mark::computer_icon;
use crate::app::native_sidebar::menus::{
    MenuOwner, SidebarMenuOpener, press_position, record_menu_owner,
};
use crate::app::window::native_modal_kit::ComputerGlyph;

/// What a picked row says it is for (menu.rs).
pub(super) const PICKED: &str = "terminalComputer";
/// The list scrolls past about ten computers.
const LIST_MAX: f32 = 320.0;
/// A computer that takes longer to say whether the terminal is free is not waited for.
const ANSWERS_WITHIN: Duration = Duration::from_secs(3);

const PAD: f32 = 4.0;
const MARK: f32 = 14.0;
const ARROW: f32 = 9.0;
const BETWEEN: f32 = 3.0;
const HEIGHT: f32 = 22.0;
/// The icon stands where a tab's icon does, and the button's own edge left of it.
const OUT: f32 = 5.0;
/// A tab narrower than this has the icon without the arrow, which would take the room of its name.
const ARROW_FROM: f32 = 110.0;

/// The computer a tab shows.
#[derive(Clone, PartialEq)]
pub(super) struct TabComputer {
    glyph: ComputerGlyph,
    name: SharedString,
    /// The one the user sits at.
    here: bool,
    offline: bool,
    /// Another one can be picked.
    pub(super) picks: bool,
}

impl TabComputer {
    /// Its icon, `size` big with the zoom in it.
    pub(super) fn icon(&self, size: f32, scale: f32) -> AnyElement {
        let ink = titlebar_icon_color();
        let color = match self.offline {
            true => gpui::rgb(0xff9494).into(),
            false => ink,
        };
        computer_icon(self.glyph, size, scale, color, self.here, ink)
    }
}

/// How wide the button is in a tab of this width, past the icon it has in the icon's place.
pub(super) fn button_room(tab: f32, icon: f32) -> f32 {
    let arrow = if tab < ARROW_FROM {
        0.0
    } else {
        BETWEEN + ARROW
    };
    2.0 * PAD + MARK + arrow - OUT - icon
}

fn trigger(content: ContentId) -> String {
    format!("island-terminal-computer:{}", content.0)
}

fn machine_id_of(machine: &MachineId) -> &str {
    machine.remote_id().unwrap_or(LOCAL_MACHINE_ID)
}

fn machine_of(machine_id: &str) -> MachineId {
    match machine_id {
        LOCAL_MACHINE_ID => MachineId::Local,
        remote => MachineId::Remote(remote.to_string()),
    }
}

/// Whether the terminal waits for a command with nothing else running in it. A server that is too
/// old to say so, or doesn't answer, counts as no.
async fn is_idle(target: Option<GpuiRemoteGxserverRequestTarget>, session: &SessionKey) -> bool {
    let asked = json!({
        "projectId": session.project_id,
        "sessionId": session.session_id,
        "withPrompt": true,
    });
    let read = gx_rpc(target, "/api/readSessionText", asked).await;
    read.is_ok_and(|read| read["idle"] == true)
}

impl IslandsStage {
    /// The computer of a terminal in its strip whose list can be opened; nothing opens in the
    /// overview.
    pub(super) fn picks_computer(&self, content: ContentId) -> Option<&TabComputer> {
        let computer = self.face(content)?.computer.as_ref()?;
        (computer.picks && !self.scene.away_from_lane()).then_some(computer)
    }

    /// The computer's icon with the small arrow, in the place of the tab's icon.
    pub(super) fn computer_button(
        &self,
        tile: TileId,
        content: ContentId,
        computer: &TabComputer,
        tab: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let scale = self.scale;
        let at_scale = |length: f32| px(length * scale);
        let says = ghostex_i18n::tr_args("Runs on {label}", &[("label", &computer.name)]);
        let says = SharedString::from(says);
        let open = self.open_menu_trigger.as_deref() == Some(trigger(content).as_str());
        let owner = MenuOwner::default();
        div()
            .id("terminal-computer")
            .role(Role::Button)
            .aria_label(says.clone())
            .flex_none()
            .h(at_scale(HEIGHT))
            .ml(at_scale(-OUT))
            .px(at_scale(PAD))
            .flex()
            .items_center()
            .gap(at_scale(BETWEEN))
            .rounded(at_scale(RADIUS))
            .hover(|button| button.bg(titlebar_button_hover_color()))
            .when(open, |button| button.bg(titlebar_button_hover_color()))
            .when(cfg!(target_os = "windows"), |button| button.occlude())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_prepaint(record_menu_owner(&owner))
            .on_click(cx.listener(move |stage, event: &ClickEvent, window, cx| {
                cx.stop_propagation();
                stage.put_cards_away(DragSource::Tile(tile), cx);
                let (app, press) = (stage.app.clone(), press_position(event));
                let (button, room) = (owner.get(), Bounds::new(stage.origin, stage.size));
                window.defer(cx, move |window, cx| {
                    let _ = app.update(cx, |app, cx| {
                        app.show_terminal_computers(content, button, press, room, window, cx);
                    });
                });
            }))
            .tooltip(move |window, cx| titlebar_tooltip(says.clone(), window, cx))
            .child(computer.icon(MARK * scale, scale))
            .when(tab >= ARROW_FROM, |button| {
                button.child(titlebar_svg_icon(
                    "titlebar/chevron-down.svg",
                    ARROW * scale,
                    titlebar_icon_color(),
                ))
            })
            .into_any_element()
    }
}

impl GhostexGpuiApp {
    /// The computers a terminal can run on, this one first.
    fn terminal_computers(&self) -> impl Iterator<Item = &MachineTabInput> {
        let machines = &self.gx_store.sidebar_list.last_inputs.host.machines;
        // One that is this computer over a link is no other one.
        machines.iter().filter(|machine| !machine.this_computer)
    }

    /// What the tab of a terminal of `session` says of its computer: nothing while there is only one.
    pub(super) fn terminal_tab_computer(
        &self,
        session: &SessionKey,
        picks: bool,
    ) -> Option<TabComputer> {
        if self.terminal_computers().nth(1).is_none() || self.session_chat_agent(session).is_some()
        {
            return None;
        }
        let id = machine_id_of(&session.machine);
        let machine = self
            .terminal_computers()
            .find(|machine| machine.machine_id == id)?;
        let (_, known) = crate::app::gx_chat::computers::current();
        Some(TabComputer {
            glyph: machine_icon(id),
            name: machine.label.clone().into(),
            here: session.machine.is_local() && mark_this_computer(),
            offline: known.get(id).is_some_and(|computer| computer.offline),
            picks,
        })
    }

    /// Where a terminal of the strip `lane` starts on `machine`: in the strip's project there,
    /// else in the home folder, which is the second answer. `like` is the project of the terminal
    /// beside it, for a strip with several.
    fn terminal_place_on(
        &self,
        machine: &MachineId,
        lane: &str,
        like: &ProjectKey,
    ) -> Option<(ProjectKey, bool)> {
        let loaded = self.gx_store.core.presentation().loaded(machine)?;
        let of = |project_id: &str| ProjectKey {
            machine: machine.clone(),
            project_id: project_id.to_string(),
        };
        if [NO_PROJECT_STRIP, GHOSTEX_AI_STRIP].contains(&lane) {
            let row = no_project_row(loaded.projects())?;
            return Some((of(&row.project_id), false));
        }
        let repo = self.gx_store_repo_key_of(&like.machine, &like.project_id);
        let same = |project: &&ProjectKey| {
            repo.is_some() && self.gx_store_repo_key_of(machine, &project.project_id) == repo
        };
        let has_folder = |project: &ProjectKey| {
            let row = self.gx_store.core.presentation().project(project);
            row.is_some_and(|row| matches!(row.path_state, None | Some(PathState::Available)))
        };
        let mut there = self.gx_store_flow_projects_of(lane);
        there.retain(|project| project.machine == *machine && has_folder(project));
        if let Some(project) = there.iter().find(same).or(there.first()) {
            return Some((project.clone(), false));
        }
        let mut rows = loaded.projects().iter();
        let home = rows.find(|row| row.is_home && !row.is_help_home);
        let home = home.or_else(|| no_project_row(loaded.projects()))?;
        Some((of(&home.project_id), true))
    }

    /// The list under the computer's icon of the terminal `content`.
    fn show_terminal_computers(
        &mut self,
        content: ContentId,
        button: Option<Bounds<Pixels>>,
        press: Option<Point<Pixels>>,
        room: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(session), Some(button)) = (self.islands.contents.key(content).cloned(), button)
        else {
            return;
        };
        let Some(lane) = self.gx_store_flow_lane_of(&session) else {
            return;
        };
        let now = machine_id_of(&session.machine);
        let like = session.project_key();
        let rows = self.terminal_computers().map(|machine| {
            let id = machine.machine_id.as_str();
            let glyph = machine_icon(id);
            let place = match machine.is_connected() {
                true => self.terminal_place_on(&machine_of(id), &lane, &like),
                false => None,
            };
            let current = id == now;
            let note = match &place {
                _ if current && machine.is_connected() => None,
                None => Some("Not connected"),
                Some((_, home)) => home.then_some("Opens in home folder"),
            };
            let mut row = json!({
                "label": machine.label,
                "iconPath": glyph.asset,
                "iconLetters": glyph.letters,
                "checked": current,
                "disabled": place.is_none() && !current,
                "command": { "type": TYPE, "do": PICKED, "content": content.0, "machine": id },
            });
            if let Some(note) = note {
                row["suffix"] = json!(note);
            }
            row
        });
        let rows = Value::Array(rows.collect());
        let opener = SidebarMenuOpener::below(button)
            .toggled_by(trigger(content), press)
            .capped(LIST_MAX);
        Self::show_native_menu_in_region(&rows, opener, room, window, cx);
    }

    /// A computer was picked in that list.
    pub(super) fn run_terminal_computer(&mut self, command: &Value, cx: &mut Context<Self>) {
        let content = command["content"].as_u64().map(ContentId);
        let (Some(content), Some(machine)) = (content, command["machine"].as_str()) else {
            return;
        };
        let Some(session) = self.islands.contents.key(content).cloned() else {
            return;
        };
        let machine = machine_of(machine);
        if session.machine == machine {
            return;
        }
        // A computer that is away can't say what runs there.
        let target = match session.machine.remote_id() {
            None => Some(None),
            Some(id) => self.gpui_remote_gxserver_request_target(id).map(Some),
        };
        cx.spawn(async move |app, cx| {
            let idle = match target {
                Some(target) => {
                    let mut asked = Box::pin(is_idle(target, &session).fuse());
                    let mut late = cx.background_executor().timer(ANSWERS_WITHIN).fuse();
                    futures::select_biased! {
                        idle = asked => idle,
                        _ = late => false,
                    }
                }
                None => false,
            };
            let _ = app.update(cx, |app, cx| {
                app.open_terminal_on(content, session, &machine, idle, cx);
            });
        })
        .detach();
    }

    /// Starts a terminal on `machine`: in the tab of `content` when that one is `idle`, else in a tab
    /// behind it.
    fn open_terminal_on(
        &mut self,
        content: ContentId,
        session: SessionKey,
        machine: &MachineId,
        idle: bool,
        cx: &mut Context<Self>,
    ) {
        // Closed, or another one already, since it was picked.
        if self.islands.contents.key(content) != Some(&session) || !self.islands_on() {
            return;
        }
        let Some(lane) = self.gx_store_flow_lane_of(&session) else {
            return;
        };
        let Some((project, home)) = self.terminal_place_on(machine, &lane, &session.project_key())
        else {
            return;
        };
        let stage = self.islands_stage(cx);
        let waits = self.islands.contents.view_opened(None);
        stage.update(cx, |stage, cx| match idle {
            true => {
                stage.replace_content(content, waits, cx);
                stage.focus_content(waits.id, cx);
            }
            false => stage.open_tab_behind(waits, content, true, cx),
        });
        self.islands_reconcile(cx);
        let before = idle.then(|| session.clone());
        let lane = home.then_some(lane);
        if self.island_waits_for_terminal(waits.id, &project, before, lane, cx) {
            self.islands_reconcile(cx);
            return;
        }
        if idle {
            self.island_terminal_is_back(session, waits.id, cx);
        }
        stage.update(cx, |stage, cx| stage.remove_contents(&[waits.id], cx));
        self.islands_reconcile(cx);
    }

    /// The terminal that took the tab of `before` is there as `now`, so `before` ends. Not when
    /// something was started in it meanwhile: then it is in a tab behind the new one.
    pub(super) fn island_terminal_moved(
        &mut self,
        before: SessionKey,
        pane: ContentId,
        now: SessionKey,
        cx: &mut Context<Self>,
    ) {
        let target = match before.machine.remote_id() {
            None => Some(None),
            Some(id) => self.gpui_remote_gxserver_request_target(id).map(Some),
        };
        cx.spawn(async move |app, cx| {
            let idle = match target {
                Some(target) => is_idle(target, &before).await,
                None => false,
            };
            let _ = app.update(cx, |app, cx| {
                // The user opened it again from the sidebar.
                if app.islands.contents.id_of(&before).is_some() {
                    return;
                }
                if !idle {
                    let by = app.islands.contents.id_of(&now).unwrap_or(pane);
                    app.island_terminal_is_back(before, by, cx);
                    return;
                }
                let request = json!({
                    "action": "close",
                    "closeSource": "terminalComputer",
                    "projectId": workspace_project_id(&before),
                    "sessionId": before.session_id,
                    "skipReplacementFallback": true,
                });
                app.gx_store_run_tab_lifecycle_request(&request, cx);
            });
        })
        .detach();
    }

    /// `before` is in a tab again, behind `by`.
    pub(super) fn island_terminal_is_back(
        &mut self,
        before: SessionKey,
        by: ContentId,
        cx: &mut Context<Self>,
    ) {
        let listed = self.gx_store.core.presentation().session(&before);
        if listed.is_none() || self.islands.contents.id_of(&before).is_some() {
            return;
        }
        let content = self.island_opened(before, ContentKind::Terminal);
        let stage = self.islands_stage(cx);
        stage.update(cx, |stage, cx| {
            stage.open_tab_behind(content, by, false, cx)
        });
        self.islands_reconcile(cx);
    }

    /// The group a new terminal is made in: that of the chat used last in the strip in view, or of
    /// the strip's project. `None` for the one the user is in, which is the same project.
    pub(super) fn new_terminal_group(&self, cx: &App) -> Option<String> {
        let chat = {
            let stage = self.islands.stage.as_ref()?.read(cx);
            let lane = stage.scene.lanes.current()?;
            let contents = &self.islands.contents;
            let mut used = self.islands.by_use.iter().rev();
            used.find_map(|id| {
                let session = contents.key(*id).filter(|_| lane.place(*id).is_some())?;
                let counts = self.islands_counts_for(session, lane)
                    && self.island_agent_icon(shell_id(*id)).is_some();
                counts.then(|| session.project_key())
            })
        };
        let project = chat.or_else(|| self.islands_project_in_view(cx))?;
        let group = self.gx_store_active_group_id();
        let now = match terminal_create_target(group.as_deref(), None) {
            CreateTarget::Remote { project, .. } => Some(project),
            CreateTarget::Local { project_id, .. } => project_id.map(ProjectKey::local),
        };
        (now.as_ref() != Some(&project)).then(|| project.to_sidebar_group_id())
    }
}
