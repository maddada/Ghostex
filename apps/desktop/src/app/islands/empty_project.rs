//! A strip the user emptied: where a chat would be, on a card like a chat's, its project's name, the
//! chats used last there as cards, and under them what else can be done. In the overview it is a
//! tile among the islands.
//!
//! CDXC:Islands 2026-12-28 DECISION:
//! User: "if i close last pane in a project in ghostex flow we shouldn't open a new chat automatically like we do now, we should instead just keep that project main area empty and show 4 recent sessions in that (same style as these cards)", which are the cards of the empty pane's picker. "This is so we can go between projects by swiping up/down in flow and keep 1 project without any open chats or views. We should show this empty pane in overview also to jump to that project easily too". So however the last pane goes, the project stays (`Lane::kept`), also after a restart, and nothing opens by itself. Only a window with no strip at all still gets its message box (`islands_put_message_box`).

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use ghostex_gx_chat_core::transcript::message_time::{age_label, age_label_changes_at};
use ghostex_gx_core::ProjectKey;
use ghostex_islands_core::metrics::RADIUS;
use ghostex_islands_core::{
    Action, ContentId, Frame, IslandFrame, Lane, LaneId, Rect, RowFrame,
    geom::{lerp, smoothstep},
};
use gpui::{
    AnyElement, Context, Entity, EventEmitter, FontWeight, InteractiveElement as _,
    IntoElement as _, ParentElement as _, SharedString, StatefulInteractiveElement as _,
    Styled as _, Task, Window, div, prelude::FluentBuilder as _, px,
};

use super::bar::tab_icon;
use super::element::{Card, at};
use super::lanes::lane_name;
use super::new_pane_menu::ground_button;
use super::stage::{Face, IslandsStage};
use crate::GhostexGpuiApp;
use crate::app::consts::{VIEW_PICKER_CARD_GAP, VIEW_PICKER_CONTENT_WIDTH};
use crate::app::gx_chat::now_millis;
use crate::app::gx_store::flow_lanes::{GHOSTEX_AI_STRIP, NO_PROJECT_STRIP};
use crate::app::helpers::*;
use crate::app::native_chat::render::chat_ground;
use crate::app::render::view_picker::{PickerCard, picker_card, view_picker_card_colors};

/// How many chats it offers.
const RECENT: usize = 4;
/// A card with its line, and one without, as tall as they come out at 100%.
const CARD: f32 = 62.0;
const LOW_CARD: f32 = 43.0;
/// What is over the cards and under them, with the space to the cards.
const HEAD: f32 = 58.0;
const FOOT: f32 = 44.0;
/// The least width of a card, below which they stand in one column.
const LEAST: f32 = 190.0;
/// A tile of the overview: the space inside, and its cards against those of the full size, whose
/// text is no smaller than anything else's.
const PAD: f32 = 12.0;
const SMALL: f32 = 0.85;
/// The pane that was closed is gone by then, and one that only makes room for another shows nothing.
const COMES_IN: Duration = Duration::from_millis(480);

/// What the app says of a strip with nothing open.
pub(super) struct EmptyProject {
    chats: Vec<Recent>,
    /// A chat can be started in it.
    starts: bool,
    /// One was, and is not there yet.
    waits: bool,
    /// There are other strips to go to.
    others: bool,
}

struct Recent {
    /// As the sidebar names it.
    session: String,
    face: Face,
    used_ms: i64,
}

/// The empty strips, and what the user does in them.
#[derive(Default)]
pub(super) struct EmptyProjects {
    all: HashMap<LaneId, EmptyProject>,
    /// Since when each is there.
    since: HashMap<LaneId, Instant>,
    /// The card the arrow keys are on, in this strip.
    pick: Option<(LaneId, usize)>,
    /// How many cards the strip in view shows, and in how many columns.
    shown: Cell<(usize, usize)>,
    /// The strips whose card lies under the pane that goes or comes there in this frame.
    under: RefCell<HashSet<LaneId>>,
    /// Draws again when a time on a card reads differently.
    ages: Option<Task<()>>,
}

pub(crate) enum EmptyProjectAsked {
    /// Opens this session of the sidebar.
    Open(String),
    NewSession,
}

impl EventEmitter<EmptyProjectAsked> for IslandsStage {}

/// How many of `count` cards fit, and in how many columns.
fn fit(count: usize, (w, h): (f32, f32), card: f32) -> (usize, usize) {
    let columns = if w >= 2.0 * LEAST + VIEW_PICKER_CARD_GAP {
        2
    } else {
        1
    };
    let rows = ((h + VIEW_PICKER_CARD_GAP) / (card + VIEW_PICKER_CARD_GAP)).max(0.0) as usize;
    (count.min(rows * columns), columns)
}

/// The first pane of a strip is still on its way in, and is to be as wide as the strip's card.
fn comes_in(lane: LaneId, width: f32, frame: &Frame) -> bool {
    let open = |island: &&IslandFrame| island.lane == lane && !island.closing;
    let mut open = frame.islands.iter().filter(open);
    frame.overview == 0.0 && open.all(|it| it.opacity < 1.0 && it.rect.w > 0.9 * width)
}

impl GhostexGpuiApp {
    /// What every empty strip has to show.
    pub(super) fn empty_projects(
        &self,
        stage: &Entity<IslandsStage>,
        cx: &Context<Self>,
    ) -> HashMap<LaneId, EmptyProject> {
        let lanes = &stage.read(cx).scene.lanes;
        let here = |lane: &&Lane| !lanes.is_elsewhere(lane.id);
        let others = lanes.list().iter().filter(here).count() > 1;
        let in_view = lanes.current().map(|lane| lane.id);
        let empty = lanes.list().iter().filter(|lane| lane.is_empty());
        let list = self.gx_store_flow_list();
        let is_gbots = |strip: &str| {
            let lane = list.as_ref().and_then(|list| list.lane(strip));
            lane.is_some_and(|lane| lane.is_gbots())
        };
        let empty = empty.map(|lane| {
            let strip = self.islands.lanes.flow(lane.id).unwrap_or_default();
            let chats = self.gx_store_flow_last_used(strip, RECENT).into_iter();
            let chats = chats.map(|(session, used_ms)| Recent {
                face: Face {
                    terminal: self.session_chat_agent(&session).is_none(),
                    ..self.island_face(&session, None)
                },
                session: session.to_sidebar_session_id(),
                used_ms,
            });
            let project = EmptyProject {
                chats: chats.collect(),
                // A GBot's chats start from its row.
                starts: strip != GHOSTEX_AI_STRIP && !is_gbots(strip),
                waits: in_view == Some(lane.id) && self.gx_store_flow_chat_comes(),
                others,
            };
            (lane.id, project)
        });
        empty.collect()
    }

    /// Which projects the strips stand for, while the sidebar has them: it knows nothing of those of
    /// another workspace. Returns the empty strips.
    pub(super) fn empty_projects_note(
        &mut self,
        stage: &Entity<IslandsStage>,
        cx: &Context<Self>,
    ) -> Vec<LaneId> {
        let lanes = &stage.read(cx).scene.lanes;
        let open: Vec<LaneId> = lanes.all().map(|lane| lane.id).collect();
        let empty: Vec<LaneId> = lanes.all().filter(|l| l.is_empty()).map(|l| l.id).collect();
        self.islands.lanes.of.retain(|lane, _| open.contains(lane));
        for lane in open {
            let strip = self.islands.lanes.flow(lane).unwrap_or_default();
            let projects = self.gx_store_flow_projects_of(strip);
            if !projects.is_empty() {
                self.islands.lanes.of.insert(lane, projects);
            }
        }
        empty
    }

    /// The projects of the empty strips changed in the sidebar. A strip with something open goes
    /// along with that (`Scene::follow_lanes`); an empty one goes along with its projects, to the
    /// Group they are in now, and is gone once they are.
    pub(super) fn empty_projects_follow(
        &mut self,
        stage: &Entity<IslandsStage>,
        cx: &mut Context<Self>,
    ) {
        self.message_boxes_used();
        let Some(list) = self.gx_store_flow_list() else {
            return;
        };
        for lane in self.empty_projects_note(stage, cx) {
            let Some(strip) = self.islands.lanes.flow(lane).map(str::to_string) else {
                continue;
            };
            let fixed = [GHOSTEX_AI_STRIP, NO_PROJECT_STRIP].contains(&strip.as_str());
            if fixed || list.lane(&strip).is_some() {
                continue;
            }
            // One that was not there since the start waits for its computer.
            let Some(projects) = self.islands.lanes.of.get(&lane) else {
                continue;
            };
            let known = |project: &ProjectKey| {
                let loaded = self.gx_store.core.presentation().loaded(&project.machine);
                loaded.is_none_or(|loaded| loaded.project(&project.project_id).is_some())
            };
            let to = projects
                .iter()
                .find_map(|project| self.gx_store_flow_lane_of_project(project));
            let there = to.as_deref().and_then(|to| self.islands.lanes.lane(to));
            let lanes = &stage.read(cx).scene.lanes;
            let open = there.is_some_and(|there| lanes.all().any(|open| open.id == there));
            match to {
                Some(to) if !open => self.islands.lanes.is_now(lane, &to),
                None if projects.iter().any(known) => {}
                _ => stage.update(cx, |stage, cx| _ = stage.act(Action::DropLane(lane), cx)),
            }
        }
    }

    /// The strips that a message box among `gone` is in. It was put away unused, so nobody opened
    /// anything there, and with nothing else in it the strip goes along.
    pub(super) fn message_boxes_of(
        &mut self,
        gone: &[ContentId],
        stage: &Entity<IslandsStage>,
        cx: &Context<Self>,
    ) -> Vec<LaneId> {
        let boxes = &mut self.islands.lanes.message_boxes;
        let gone = gone.iter().filter(|id| boxes.remove(id));
        let lanes = &stage.read(cx).scene.lanes;
        gone.filter_map(|id| lanes.all().find(|lane| lane.place(*id).is_some()))
            .map(|lane| lane.id)
            .collect()
    }

    /// One that was written in is a chat like any other.
    pub(super) fn message_boxes_used(&mut self) {
        let mut boxes = std::mem::take(&mut self.islands.lanes.message_boxes);
        boxes.retain(|id| {
            let session = self.islands.contents.key(*id);
            session.and_then(|session| self.gx_store_chat_is_unused(session)) != Some(false)
        });
        self.islands.lanes.message_boxes = boxes;
    }

    pub(super) fn empty_project_asked(
        &mut self,
        asked: &EmptyProjectAsked,
        cx: &mut Context<Self>,
    ) {
        match asked {
            EmptyProjectAsked::Open(session) => self.open_flow_chat(session, cx),
            EmptyProjectAsked::NewSession => self.gx_store_start_flow_chat(cx),
        }
    }
}

impl IslandsStage {
    pub(super) fn show_empty(
        &mut self,
        empty: HashMap<LaneId, EmptyProject>,
        cx: &mut Context<Self>,
    ) {
        let now = now_millis();
        let used = empty.values().flat_map(|project| &project.chats);
        let next = used
            .map(|chat| age_label_changes_at(now, chat.used_ms))
            .min();
        let known = &mut self.empty;
        known.ages = next.map(|next| {
            let wait = Duration::from_millis((next - now).max(1000) as u64);
            let wait = cx.background_executor().timer(wait);
            cx.spawn(async move |stage, cx| {
                wait.await;
                let _ = stage.update(cx, |_, cx| cx.notify());
            })
        });
        known.since.retain(|lane, _| empty.contains_key(lane));
        for lane in empty.keys() {
            known.since.entry(*lane).or_insert_with(Instant::now);
        }
        known.all = empty;
    }

    /// The strip in view, when nothing is open in it.
    pub(super) fn empty_in_view(&self) -> Option<&Lane> {
        self.scene.lanes.current().filter(|lane| lane.is_empty())
    }

    /// The arrow keys go from card to card and Enter opens one, which is the first one at first.
    /// Returns whether it was such a key.
    pub(super) fn empty_project_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let Some(lane) = self.empty_in_view().map(|lane| lane.id) else {
            return false;
        };
        let (shown, columns) = self.empty.shown.get();
        let at = self.picked(lane).min(shown.saturating_sub(1));
        let column = at % columns.max(1);
        let to = match key {
            "left" if column > 0 => at - 1,
            "right" if column + 1 < columns => at + 1,
            "up" => at.checked_sub(columns).unwrap_or(at),
            "down" => at + columns,
            "left" | "right" => at,
            "enter" => {
                let chat = self.empty.all.get(&lane).and_then(|all| all.chats.get(at));
                if let Some(chat) = chat.filter(|_| shown > 0) {
                    cx.emit(EmptyProjectAsked::Open(chat.session.clone()));
                }
                return true;
            }
            _ => return false,
        };
        if to < shown {
            self.empty.pick = Some((lane, to));
            cx.notify();
        }
        true
    }

    fn picked(&self, lane: LaneId) -> usize {
        let pick = self.empty.pick.filter(|(of, _)| *of == lane);
        pick.map_or(0, |(_, at)| at)
    }

    /// The pane that goes or comes in this strip lies on the strip's own card.
    pub(super) fn empty_card_under(&self, lane: LaneId) -> bool {
        self.empty.under.borrow().contains(&lane)
    }

    /// The empty strips of this frame. The card of one is there before its last pane is gone and
    /// until one that was opened there is, so between them the ground never shows.
    pub(super) fn empty_strips(
        &self,
        frame: &Frame,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Frame { overview, .. } = *frame;
        let view = self.scene.view();
        let mut under = self.empty.under.borrow_mut();
        under.retain(|lane| frame.rows.iter().any(|row| row.lane == *lane));
        let drawn = frame.rows.iter().filter_map(|row| {
            if !row.empty {
                if !under.contains(&row.lane) {
                    return None;
                }
                let comes = comes_in(row.lane, view.w, frame);
                if !comes {
                    under.remove(&row.lane);
                }
                let card = Card {
                    place: Rect::new(view.x, row.rect.y, view.w, row.rect.h),
                    radius: RADIUS,
                    opacity: 1.0,
                    bare: Some(0.0),
                    focus: 1.0,
                    overview,
                };
                return comes.then(|| {
                    self.card(("islands-empty", row.lane.0), card, |card| {
                        card.child(chat_ground(1.0, window))
                    })
                });
            }
            let Rect { y, w, h, .. } = row.rect;
            let zoom = w / view.w.max(1.0);
            // What is dragged there now has the room to itself.
            let taken = frame.slot.filter(|(slot, _)| slot.intersects(&row.rect));
            let free = 1.0 - taken.map_or(0.0, |(_, shown)| shown);
            let there = lerp(free, 1.0, overview);
            match there < 1.0 {
                true => _ = under.remove(&row.lane),
                false => _ = under.insert(row.lane),
            }
            // It gets the focus look as it comes into view.
            let off = ((y - view.y).abs() / view.h.max(1.0)).min(1.0);
            let card = Card {
                place: row.rect,
                radius: (RADIUS * zoom).max(6.0),
                opacity: there,
                bare: Some(1.0 - there),
                focus: lerp(1.0 - off, f32::from(u8::from(row.active)), overview),
                overview,
            };
            let (whole, small) = (
                1.0 - smoothstep(0.0, 0.5, overview),
                smoothstep(0.35, 1.0, overview),
            );
            // Inside the card's border, on the lengths they have without it.
            let place = Rect::new(-1.0, -1.0, w, h);
            let inside = RowFrame {
                rect: place,
                ..*row
            };
            let whole = (whole > 0.0).then(|| self.empty_whole(&inside, whole * free, window, cx));
            let small = (small > 0.0).then(|| self.empty_tile(&inside, small * free));
            Some(self.card(("islands-empty", row.lane.0), card, |card| {
                card.child(chat_ground(zoom, window))
                    .children(small.flatten())
                    .children(whole.flatten())
            }))
        });
        drawn.collect()
    }

    /// At its full size, and that much smaller on the way to the overview.
    fn empty_whole(
        &self,
        row: &RowFrame,
        opacity: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let project = self.empty.all.get(&row.lane)?;
        let name = lane_name(self.scene.lanes.get(row.lane)?);
        let zoom = row.rect.w / self.scene.view().w.max(1.0);
        let scale = self.scale * zoom;
        // What fits is worked out in the lengths it has at 100% zoom.
        let room = (
            (row.rect.w / scale - 48.0).min(VIEW_PICKER_CONTENT_WIDTH),
            row.rect.h / scale - HEAD - FOOT - 24.0,
        );
        let (shown, columns) = fit(project.chats.len(), room, CARD);
        if row.active {
            self.empty.shown.set((shown, columns));
        }
        let pick = row
            .active
            .then(|| self.picked(row.lane).min(shown.max(1) - 1));
        let now = now_millis();
        let (_, _, hover) = view_picker_card_colors();
        let cards = project.chats[..shown].iter().enumerate().map(|(i, chat)| {
            let session = chat.session.clone();
            let look = PickerCard {
                scale,
                dashed: false,
                dim: 1.0,
                corner: 0.0,
            };
            picker_card(
                SharedString::from(format!("islands-recent-{}", chat.session)),
                tab_icon(&chat.face, 15.0 * scale),
                chat.face.title.clone(),
                chat.line(now),
                look,
            )
            .when(cfg!(target_os = "windows"), |card| card.occlude())
            .when(pick == Some(i), |card| {
                card.border_color(titlebar_inactive_text_color())
            })
            .hover(move |card| card.bg(hover))
            .on_click(cx.listener(move |_, _, _, cx| {
                cx.stop_propagation();
                cx.emit(EmptyProjectAsked::Open(session.clone()));
            }))
            .into_any_element()
        });
        let cards = grid(cards.collect(), columns, room.0 * scale, scale);
        let says = match (shown, project.waits) {
            (0, _) => "Nothing is open here.",
            _ => "Recent sessions",
        };
        let area = at(row.rect)
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .overflow_hidden()
            .opacity(opacity * self.come_in(row.lane, window))
            .child(
                div()
                    .max_w_full()
                    .px(px(24.0 * scale))
                    .truncate()
                    .text_size(px(15.0 * scale))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(titlebar_active_text_color())
                    .child(name),
            )
            .child(
                div()
                    .mt(px(4.0 * scale))
                    .mb(px(14.0 * scale))
                    .text_size(px(12.5 * scale))
                    .text_color(titlebar_inactive_text_color())
                    .child(ghostex_i18n::tr(says).to_string()),
            )
            .child(cards)
            .child(self.empty_foot(row.lane, project, scale, cx));
        Some(area.into_any_element())
    }

    /// How far what `lane` has to show has come in since its last pane closed.
    ///
    /// CDXC:Islands 2026-12-28 WHY: worked out here and not with `with_animation`, which stood around the cards and buttons only while they were new. Taking it away gave them other ids, and with the pointer at rest that was drawn first by the press itself: the release then found another button, and the first click did nothing.
    fn come_in(&self, lane: LaneId, window: &Window) -> f32 {
        let since = self.empty.since.get(&lane).map(Instant::elapsed);
        let Some(since) = since.filter(|since| *since < COMES_IN) else {
            return 1.0;
        };
        window.request_animation_frame();
        smoothstep(0.5, 1.0, since.as_secs_f32() / COMES_IN.as_secs_f32())
    }

    fn empty_foot(
        &self,
        lane: LaneId,
        project: &EmptyProject,
        scale: f32,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let foot = div()
            .mt(px(6.0 * scale))
            .h(px(30.0 * scale))
            .flex()
            .items_center()
            .gap(px(4.0 * scale));
        if project.waits {
            return foot
                .text_size(px(13.0 * scale))
                .text_color(titlebar_inactive_text_color())
                .child(ghostex_i18n::tr("Starting a chat…").to_string());
        }
        let name = |name| SharedString::from(ghostex_i18n::tr(name).to_string());
        let start = project.starts.then(|| {
            let tip = titlebar_tooltip_label("New session", "createAgentSession");
            let label = name("New session");
            ground_button("islands-empty-start", "titlebar/plus.svg", label, scale)
                .tooltip(move |window, cx| titlebar_tooltip(tip.clone(), window, cx))
                .on_click(cx.listener(|_, _, _, cx| {
                    cx.stop_propagation();
                    cx.emit(EmptyProjectAsked::NewSession);
                }))
        });
        let leave = project.others.then(|| {
            let tip = name("The project and its sessions stay in the sidebar.");
            let label = name("Remove from Flow");
            ground_button("islands-empty-leave", "titlebar/x.svg", label, scale)
                .text_color(titlebar_inactive_text_color())
                .tooltip(move |window, cx| titlebar_tooltip(tip.clone(), window, cx))
                .on_click(cx.listener(move |stage, _, _, cx| {
                    cx.stop_propagation();
                    stage.act(Action::DropLane(lane), cx);
                }))
        });
        foot.children(start)
            .child(self.first_pane_button(cx))
            .children(leave)
    }

    /// Its tile in the overview, all of which is one place to click (`Scene::press_row`).
    fn empty_tile(&self, row: &RowFrame, opacity: f32) -> Option<AnyElement> {
        let project = self.empty.all.get(&row.lane)?;
        let scale = self.scale * SMALL;
        let Rect { w, h, .. } = row.rect;
        let pad = PAD * self.scale;
        let room = ((w - 2.0 * pad) / scale, (h - 2.0 * pad) / scale);
        let room = (room.0.min(VIEW_PICKER_CONTENT_WIDTH), room.1);
        let (shown, columns) = fit(project.chats.len(), room, LOW_CARD);
        let cards = project.chats[..shown].iter().map(|chat| {
            let look = PickerCard {
                scale,
                dashed: false,
                dim: 1.0,
                corner: 0.0,
            };
            picker_card(
                SharedString::from(format!("islands-recent-small-{}", chat.session)),
                tab_icon(&chat.face, 15.0 * scale),
                chat.face.title.clone(),
                SharedString::default(),
                look,
            )
            .cursor_pointer()
            .into_any_element()
        });
        let inside = match shown {
            0 => div()
                .truncate()
                .text_size(px(12.0 * self.scale))
                .text_color(titlebar_inactive_text_color())
                .child(ghostex_i18n::tr("Nothing is open here.").to_string()),
            _ => grid(cards.collect(), columns, room.0 * scale, scale),
        };
        Some(
            at(row.rect)
                .id(("islands-empty-tile", row.lane.0))
                .occlude()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .overflow_hidden()
                .cursor_pointer()
                .opacity(opacity)
                .child(inside)
                .into_any_element(),
        )
    }
}

impl Recent {
    /// What it is doing, or how long it has been.
    fn line(&self, now_ms: i64) -> SharedString {
        if let Some(doing) = self.face.doing {
            return ghostex_i18n::tr(doing).to_string().into();
        }
        if self.used_ms <= 0 {
            return SharedString::default();
        }
        // In days from the first one on, as on its row in the sidebar.
        let age = match (now_ms - self.used_ms) / 3_600_000 {
            24..48 => "1d".to_string(),
            _ => age_label(now_ms, self.used_ms),
        };
        match age.as_str() {
            "now" => ghostex_i18n::tr("Last used just now").to_string().into(),
            age => ghostex_i18n::tr_args("Last used {age} ago", &[("age", age)]).into(),
        }
    }
}

/// The cards in rows of `columns`, all `width` wide together.
///
/// CDXC:Islands 2026-12-31 DECISION: A card alone in its row stands in the middle, as wide as in a full one. User: "This session card MUST be centered please". It kept the left column before.
fn grid(cards: Vec<AnyElement>, columns: usize, width: f32, scale: f32) -> gpui::Div {
    let gap = VIEW_PICKER_CARD_GAP * scale;
    let alone = (width - gap * (columns - 1) as f32) / columns as f32;
    let mut grid = div().w(px(width)).flex().flex_col().gap(px(gap));
    let mut cards = cards.into_iter().peekable();
    while cards.peek().is_some() {
        let row = cards.by_ref().take(columns).collect::<Vec<_>>();
        let wide = if row.len() < columns { alone } else { width };
        grid = grid.child(
            div()
                .w(px(wide))
                .mx_auto()
                .flex()
                .items_stretch()
                .gap(px(gap))
                .children(row),
        );
    }
    grid
}
