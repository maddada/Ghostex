//! The strip in the window's saved layout: which of the sidebar's lanes are in it, empty ones too, which
//! sessions, as a chat or as a terminal, and which pages, where and how wide, and which lane was in
//! view.

use std::collections::HashMap;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ghostex_gx_core::{ProjectKey, SessionKey};
use ghostex_islands_core::{
    Column, Content, ContentId, ContentKind, Focus, Lane, LaneId, Lanes, Tile, Width,
};
use serde_json::{Value, json};

use super::flow::LaneBook;
use super::pages::PageKey;
use super::views::ViewKey;
use crate::ExtensionId;
use crate::app::model::{BrowserTabId, TitlebarMode};

/// How long a session opened here may be missing from its computer's list: one made a moment ago
/// arrives there well inside a second.
const NEW_SESSION_GRACE: Duration = Duration::from_secs(30);

/// What an island shows, whichever way it shows it.
#[derive(Clone, PartialEq)]
enum What {
    Session(SessionKey),
    Page(PageKey),
    View(ViewKey),
}

struct Open {
    what: What,
    /// Opened then, and not seen in its computer's list yet.
    new_since: Option<Instant>,
    /// It shows its chat or its terminal as it did before it was closed, whatever the list says.
    as_before: bool,
    /// What the user opened a page from, which it goes along with to another lane: a chat, a
    /// terminal or another page.
    from: Option<ContentId>,
    /// The session a page or view was opened from, for its notes (words.rs). It stays when the user
    /// takes the page to another strip, and when that session is closed, which may come back.
    opener: Option<SessionKey>,
    /// The Action that Start runs in this terminal.
    starts: Option<String>,
}

/// What a computer's list says of a session that is open.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Listing {
    Known,
    /// It is in it for the first time.
    Arrived,
    Awaited,
    /// It was there before, or had the time to arrive.
    Gone,
}

/// Hands out the ids the strip knows sessions and pages by, and keeps which each one is.
#[derive(Default)]
pub(super) struct Contents {
    open: HashMap<ContentId, Open>,
    last: u64,
    view_seq: u64,
}

impl Contents {
    fn find(&self, what: &What) -> Option<ContentId> {
        self.open
            .iter()
            .find_map(|(id, open)| (open.what == *what).then_some(*id))
    }

    pub(super) fn id_of(&self, key: &SessionKey) -> Option<ContentId> {
        self.find(&What::Session(key.clone()))
    }

    pub(super) fn id_of_page(&self, page: &PageKey) -> Option<ContentId> {
        self.find(&What::Page(page.clone()))
    }

    pub(super) fn id_of_view(&self, view: u64) -> Option<ContentId> {
        self.open.iter().find_map(|(id, open)| match &open.what {
            What::View(open) if open.id == view => Some(*id),
            _ => None,
        })
    }

    /// The session it is; `None` for a page or view.
    pub(super) fn key(&self, id: ContentId) -> Option<&SessionKey> {
        match &self.open.get(&id)?.what {
            What::Session(key) => Some(key),
            What::Page(_) | What::View(_) => None,
        }
    }

    pub(super) fn page(&self, id: ContentId) -> Option<&PageKey> {
        match &self.open.get(&id)?.what {
            What::Page(page) => Some(page),
            What::Session(_) | What::View(_) => None,
        }
    }

    pub(super) fn view(&self, id: ContentId) -> Option<&ViewKey> {
        match &self.open.get(&id)?.what {
            What::View(view) => Some(view),
            What::Session(_) | What::Page(_) => None,
        }
    }

    /// The terminal in which Start runs this Action of the project.
    pub(super) fn id_of_start(&self, project: &ProjectKey, action: &str) -> Option<ContentId> {
        self.open.iter().find_map(|(id, open)| {
            let What::Session(session) = &open.what else {
                return None;
            };
            let starts = open.starts.as_deref() == Some(action);
            (starts && session.project_key() == *project).then_some(*id)
        })
    }

    /// Whether Start runs an Action in this terminal.
    pub(super) fn is_of_start(&self, id: ContentId) -> bool {
        self.open.get(&id).is_some_and(|open| open.starts.is_some())
    }

    pub(super) fn set_starts(&mut self, id: ContentId, action: String) {
        if let Some(open) = self.open.get_mut(&id) {
            open.starts = Some(action);
        }
    }

    pub(super) fn set_view(&mut self, id: ContentId, mode: TitlebarMode, project: Option<String>) {
        if let Some(open) = self.open.get_mut(&id)
            && let What::View(view) = &mut open.what
        {
            view.mode = Some(mode);
            view.project = project;
        }
    }

    /// The id for `what`, a new one when it has none yet.
    fn give(&mut self, what: What, new_since: Option<Instant>) -> ContentId {
        self.find(&what).unwrap_or_else(|| {
            self.last += 1;
            let id = ContentId(self.last);
            self.open.insert(
                id,
                Open {
                    what,
                    new_since,
                    as_before: false,
                    from: None,
                    opener: None,
                    starts: None,
                },
            );
            id
        })
    }

    /// The session was closed as `id` and is opened again: it is that one still.
    pub(super) fn is_again(&mut self, id: ContentId, key: SessionKey, listed: bool) {
        if self.open.contains_key(&id) || self.id_of(&key).is_some() {
            return;
        }
        let new = self.give(What::Session(key), (!listed).then(Instant::now));
        if let Some(open) = self.open.remove(&new) {
            self.open.insert(id, open);
        }
    }

    /// Notes that the session is in its computer's list, or is not.
    pub(super) fn listed(&mut self, id: ContentId, listed: bool) -> Listing {
        let Some(open) = self.open.get_mut(&id) else {
            return Listing::Awaited;
        };
        match (listed, open.new_since) {
            (true, None) => Listing::Known,
            (true, Some(_)) => {
                open.new_since = None;
                match open.as_before {
                    true => Listing::Known,
                    false => Listing::Arrived,
                }
            }
            (false, Some(since)) if since.elapsed() <= NEW_SESSION_GRACE => Listing::Awaited,
            (false, _) => Listing::Gone,
        }
    }

    /// Whether the session was opened before its computer's list had it, and still is not there.
    pub(super) fn awaited(&self, id: ContentId) -> bool {
        let open = self.open.get(&id);
        open.is_some_and(|open| open.new_since.is_some())
    }

    /// A session opened now, as this. `listed` is whether its computer's list has it.
    pub(super) fn opened(&mut self, key: SessionKey, kind: ContentKind, listed: bool) -> Content {
        Content {
            id: self.give(What::Session(key), (!listed).then(Instant::now)),
            kind,
        }
    }

    /// A session that was closed and is this one now.
    pub(super) fn came_back(
        &mut self,
        key: SessionKey,
        kind: ContentKind,
        listed: bool,
    ) -> Content {
        let content = self.opened(key, kind, listed);
        if let Some(open) = self.open.get_mut(&content.id) {
            open.as_before = true;
        }
        content
    }

    pub(super) fn page_opened(&mut self, page: PageKey) -> Content {
        Content {
            id: self.give(What::Page(page), None),
            kind: ContentKind::Page,
        }
    }

    pub(super) fn view_opened(&mut self, mode: Option<TitlebarMode>) -> Content {
        self.view_seq += 1;
        let view = ViewKey {
            id: self.view_seq,
            mode,
            project: None,
        };
        Content {
            id: self.give(What::View(view), None),
            kind: ContentKind::View,
        }
    }

    pub(super) fn ids(&self) -> Vec<ContentId> {
        self.open.keys().copied().collect()
    }

    pub(super) fn keep(&mut self, open: &[ContentId]) {
        let gone = |id: &&ContentId| !open.contains(id);
        for id in self.open.keys().filter(gone).copied().collect::<Vec<_>>() {
            self.let_go(id);
            self.open.remove(&id);
        }
    }

    pub(super) fn from(&self, id: ContentId) -> Option<ContentId> {
        self.open.get(&id)?.from
    }

    pub(super) fn came_from(&mut self, page: ContentId, from: ContentId) {
        // Two pages that opened each other would go round in circles.
        let mut before = Some(from);
        while let Some(id) = before {
            if id == page {
                return;
            }
            before = self.from(id);
        }
        let opener = match self.key(from) {
            Some(session) => Some(session.clone()),
            None => self.opener(from).cloned(),
        };
        if let Some(open) = self.open.get_mut(&page) {
            open.from = Some(from);
            open.opener = opener;
        }
    }

    /// The page stands on its own from now on. What was opened from it goes with what it did.
    pub(super) fn let_go(&mut self, page: ContentId) {
        let from = self.open.get_mut(&page).and_then(|open| open.from.take());
        for open in self.open.values_mut() {
            if open.from == Some(page) {
                open.from = from;
            }
        }
    }

    /// The session a page or view was opened from, whether that is open or not.
    pub(super) fn opener(&self, page: ContentId) -> Option<&SessionKey> {
        self.open.get(&page)?.opener.as_ref()
    }

    /// `closed` came back as `now`.
    pub(super) fn opener_came_back(&mut self, closed: &SessionKey, now: &SessionKey) {
        for open in self.open.values_mut() {
            if open.opener.as_ref() == Some(closed) {
                open.opener = Some(now.clone());
            }
        }
    }

    /// The session a page or view belongs with.
    pub(super) fn goes_with(&self, page: ContentId) -> Option<ContentId> {
        let mut from = self.from(page)?;
        while self.page(from).is_some() || self.view(from).is_some() {
            from = self.from(from)?;
        }
        Some(from)
    }
}

/// One that was not in the strip, as those of a Space that is not picked.
const ASIDE: &str = "aside";
/// One the user went along the strip from, which stays for the way back.
const CAME_FROM: &str = "cameFrom";
/// A lane the user emptied, which stays. A Ghostex from before leaves one without islands out.
const EMPTY: &str = "empty";
/// The projects of a strip, so that an empty one goes when they were deleted while Ghostex was closed,
/// and that one of another workspace is known when its last chat goes. A Ghostex from before reads
/// it for the empty ones only.
const EMPTY_OF: &str = "emptyProjects";

/// How a session open as a terminal is marked, and a page or view pane. A chat has no mark, as in
/// the first build, which had nothing else.
const TERMINAL: &str = "terminal";
const PAGE: &str = "page";
const PANE: &str = "pane";

/// The session a page or view was opened from.
const OPENER: &str = "openedFrom";

/// Marks a new chat that was still unused when Ghostex quit, with the ids gxserver knew the window
/// by since it made the chat (`gx_store_unused_draft_came_back`).
const UNUSED: &str = "unusedHeldAs";

fn mode_from_slug(slug: &str) -> Option<TitlebarMode> {
    TitlebarMode::from_slug(slug).or_else(|| ExtensionId::new(slug).map(TitlebarMode::Extension))
}

fn content_from(saved: &Value) -> Option<(What, ContentKind)> {
    let kind = match saved.get("view").and_then(Value::as_str) {
        Some(PAGE) => {
            let page = PageKey {
                project: saved.get("project")?.as_str()?.to_string(),
                tab: BrowserTabId(saved.get("tab")?.as_u64()?),
            };
            return Some((What::Page(page), ContentKind::Page));
        }
        Some(PANE) => {
            let id = saved.get("paneId").and_then(Value::as_u64).unwrap_or(0);
            let mode = saved
                .get("mode")
                .and_then(Value::as_str)
                .and_then(mode_from_slug);
            // Before 15.0.0 Flow opened a side chat as this view, which stayed empty and doesn't
            // say which side chat it was.
            if mode == Some(TitlebarMode::SideChat) {
                return None;
            }
            let project = saved.get("project").and_then(Value::as_str);
            let project = project.map(str::to_string);
            let view = ViewKey { id, mode, project };
            return Some((What::View(view), ContentKind::View));
        }
        Some(TERMINAL) => ContentKind::Terminal,
        _ => ContentKind::Chat,
    };
    Some((What::Session(session(Some(saved))?), kind))
}

/// What says which session, page or view pane it is.
pub(super) fn name_of(id: ContentId, contents: &Contents) -> Option<Value> {
    if let Some(page) = contents.page(id) {
        return Some(json!({ "view": PAGE, "project": page.project, "tab": page.tab.0 }));
    }
    if let Some(view) = contents.view(id) {
        let mut out = json!({ "view": PANE, "paneId": view.id });
        if let Some(mode) = view.mode {
            out["mode"] = mode.element_slug().into();
        }
        if let Some(project) = &view.project {
            out["project"] = project.as_str().into();
        }
        return Some(out);
    }
    serde_json::to_value(contents.key(id)?).ok()
}

fn content_to(content: Content, now: &Strip) -> Option<Value> {
    let mut saved = name_of(content.id, now.contents)?;
    if matches!(content.kind, ContentKind::Page | ContentKind::View) {
        if let Some(from) = now.contents.from(content.id) {
            saved["from"] = name_of(from, now.contents)?;
        }
        if let Some(opener) = now.contents.opener(content.id) {
            saved[OPENER] = serde_json::to_value(opener).ok()?;
        }
        return Some(saved);
    }
    if content.kind == ContentKind::Terminal {
        saved["view"] = TERMINAL.into();
        let open = now.contents.open.get(&content.id);
        if let Some(action) = open.and_then(|open| open.starts.as_deref()) {
            saved["starts"] = action.into();
        }
    }
    Some(saved)
}

/// Whether the window was left in Islands.
pub(super) fn was_on(saved: &Value) -> bool {
    saved.get("on") == Some(&Value::Bool(true))
}

fn number(value: &Value, name: &str) -> Option<f32> {
    let number = value.get(name)?.as_f64()? as f32;
    number.is_finite().then_some(number)
}

fn index(value: &Value, name: &str) -> usize {
    value.get(name).and_then(Value::as_u64).unwrap_or(0) as usize
}

/// How a column's width that is kept as it was dragged is marked. The first betas saved the bare
/// number and rounded it.
const EXACT: &str = "exactWidth";
/// The width a column that fills the window was dragged to before.
const UNFILLED: &str = "unfilledWidth";

fn width_from(column: &Value) -> Width {
    let exact = column.get(EXACT) == Some(&Value::Bool(true));
    match column.get("width") {
        Some(Value::String(word)) if word == "fill" => Width::Fill,
        Some(Value::Number(share)) => match share.as_f64().map(|share| share as f32) {
            Some(share) if exact && share > 0.0 && share <= 2.0 => Width::Dragged(share),
            Some(share) if share > 0.0 && share <= 1.0 => Width::Custom(share),
            _ => Width::Auto,
        },
        _ => Width::Auto,
    }
}

fn width_to(width: Width, column: &mut Value) {
    column["width"] = match width {
        Width::Auto => json!("auto"),
        Width::Fill => json!("fill"),
        Width::Custom(share) | Width::Dragged(share) => json!(share),
    };
    if matches!(width, Width::Dragged(_)) {
        column[EXACT] = true.into();
    }
}

fn list<'a>(value: &'a Value, name: &str) -> &'a [Value] {
    value.get(name).and_then(Value::as_array).map_or(&[], |v| v)
}

fn session(value: Option<&Value>) -> Option<SessionKey> {
    serde_json::from_value(value?.clone()).ok()
}

/// Puts a session in another's place, without the strip open. Returns whether it was there.
pub(super) fn rename(saved: &mut Value, old: &SessionKey, new: &SessionKey) -> bool {
    match saved {
        Value::Array(all) => all
            .iter_mut()
            .fold(false, |did, one| rename(one, old, new) | did),
        Value::Object(_) if session(Some(saved)).as_ref() == Some(old) => {
            let new = serde_json::to_value(new).unwrap_or_default();
            for (name, value) in new.as_object().into_iter().flatten() {
                saved[name] = value.clone();
            }
            true
        }
        Value::Object(all) => {
            let all = all.values_mut();
            all.fold(false, |did, one| rename(one, old, new) | did)
        }
        _ => false,
    }
}

fn list_mut<'a>(value: &'a mut Value, name: &str) -> &'a mut [Value] {
    let list = value.get_mut(name).and_then(Value::as_array_mut);
    list.map_or(&mut [], |list| list)
}

fn each_pane(saved: &mut Value, mut each: impl FnMut(&mut Value)) {
    for lane in list_mut(saved, "lanes") {
        for column in list_mut(lane, "columns") {
            for island in list_mut(column, "islands") {
                list_mut(island, "chats").iter_mut().for_each(&mut each);
            }
        }
    }
}

/// Names these in the strip as it is saved at the quit.
pub(super) fn name_unused(saved: &mut Value, unused: &[(SessionKey, Vec<String>)]) {
    each_pane(saved, |pane| {
        let session = session(Some(pane));
        let unused = unused.iter().find(|(key, _)| Some(key) == session.as_ref());
        if let Some((_, held_as)) = unused {
            pane[UNUSED] = held_as.clone().into();
        }
    });
}

/// Those that were named. Their names go, so a crash doesn't bring them back later.
pub(super) fn take_unused(saved: &mut Value) -> Vec<(SessionKey, Vec<String>)> {
    let mut unused = Vec::new();
    each_pane(saved, |pane| {
        let named = pane.as_object_mut().and_then(|pane| pane.remove(UNUSED));
        let held_as = named.and_then(|ids| serde_json::from_value::<Vec<String>>(ids).ok());
        if let Some(held_as) = held_as.filter(|ids| !ids.is_empty()) {
            unused.extend(session(Some(pane)).map(|session| (session, held_as)));
        }
    });
    unused
}

/// The highest number a saved pane has, in any lane.
fn last_pane(saved: &Value) -> u64 {
    let below = |last, one| last_pane(one).max(last);
    match saved {
        Value::Array(all) => all.iter().fold(0, below),
        Value::Object(all) => {
            let own = all.get("paneId").and_then(Value::as_u64);
            all.values().fold(own.unwrap_or(0), below)
        }
        _ => 0,
    }
}

/// The saved lanes; none in a window that never had any. What can't be read is left out. `book`
/// learns which of the sidebar's projects they are.
pub(super) fn lanes_from(saved: &Value, contents: &mut Contents, book: &mut LaneBook) -> Lanes {
    let before = contents.ids();
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    // Lanes and panes get numbers above the time now, so one never has the number of one long gone.
    // Back knows a pane by its number, also after a restart, and its trail is every window's
    // (back_forward.rs).
    let now = now.map_or(0, |now| now.as_millis() as u64);
    // Before any lane is read: a pane that gets another number there must not get one that a later
    // lane still has.
    contents.view_seq = contents.view_seq.max(last_pane(saved)).max(now);
    let mut open = Vec::new();
    let mut lanes = Vec::<Lane>::new();
    let (mut aside, mut came_from) = (Vec::new(), Vec::new());
    for from in list(saved, "lanes") {
        let id = from.get("id").and_then(Value::as_u64).map(LaneId);
        let Some(id) = id.filter(|id| lanes.iter().all(|lane| lane.id != *id)) else {
            continue;
        };
        let lane = lane_from(id, from, contents, &mut open);
        // One without is an earlier beta's own; its chats go to the strips of their projects.
        if let Some(flow) = from.get("lane").and_then(Value::as_str) {
            book.is(id, flow);
        }
        if lane.kept || !lane.is_empty() {
            let of = list(from, EMPTY_OF).iter().filter_map(Value::as_str);
            let of: Vec<_> = of
                .filter_map(ProjectKey::parse_workspace_project_id)
                .collect();
            if !of.is_empty() {
                book.of.insert(id, of);
            }
            let is = |name: &str| from.get(name).and_then(Value::as_bool) == Some(true);
            aside.extend(Some(id).filter(|_| is(ASIDE)));
            came_from.extend(Some(id).filter(|_| is(CAME_FROM)));
            lanes.push(lane);
        }
    }
    open.extend(before);
    contents.keep(&open);
    let in_view = saved.get("inView").and_then(Value::as_u64).map(LaneId);
    let mut lanes = Lanes::new(lanes, in_view, now);
    lanes.stood(aside, came_from);
    lanes
}

/// `open` is everything the lanes before it hold: one is open once.
fn lane_from(id: LaneId, from: &Value, contents: &mut Contents, open: &mut Vec<ContentId>) -> Lane {
    let mut tabs = |tile: &Value| {
        let mut tabs = Vec::new();
        for saved in list(tile, "chats") {
            let Some((what, kind)) = content_from(saved) else {
                continue;
            };
            let mut id = contents.give(what, None);
            // Ghostex 14.2.0 began at 1 again in every run, so it saved two panes under one number.
            if let Some(mode) = contents.view(id).map(|view| view.mode)
                && open.contains(&id)
            {
                id = contents.view_opened(mode).id;
            }
            if let Some(action) = saved.get("starts").and_then(Value::as_str) {
                contents.set_starts(id, action.to_string());
            }
            if let Some((from, _)) = saved.get("from").and_then(content_from) {
                let from = contents.give(from, None);
                contents.came_from(id, from);
            }
            if let Some(opener) = session(saved.get(OPENER))
                && let Some(open) = contents.open.get_mut(&id)
            {
                open.opener = Some(opener);
            }
            if !open.contains(&id) {
                open.push(id);
                tabs.push(Content { id, kind });
            }
        }
        tabs
    };
    let mut columns = Vec::new();
    for column in list(from, "columns") {
        let mut tiles = Vec::new();
        for tile in list(column, "islands") {
            let tabs = tabs(tile);
            if !tabs.is_empty() {
                let share = number(tile, "share").filter(|share| *share > 0.0);
                tiles.push(Tile::new(
                    &tabs,
                    index(tile, "active"),
                    share.unwrap_or(1.0),
                ));
            }
        }
        if !tiles.is_empty() {
            let mut read = Column::new(tiles, width_from(column));
            let unfilled = number(column, UNFILLED).filter(|share| *share > 0.0 && *share <= 2.0);
            read.unfilled = unfilled.map_or(Width::Auto, Width::Dragged);
            columns.push(read);
        }
    }
    let name = from.get("name").and_then(Value::as_str);
    let mut lane = Lane {
        name: name.unwrap_or_default().to_string(),
        ungrouped: from.get("ungrouped") == Some(&Value::Bool(true)),
        kept: columns.is_empty() && from.get(EMPTY) == Some(&Value::Bool(true)),
        columns,
        focus: Focus {
            col: index(from, "focusedColumn"),
            tile: index(from, "focusedIsland"),
        },
        scroll: number(from, "scroll").unwrap_or(0.0).max(0.0),
        ..Lane::new(id)
    };
    lane.clamp_focus();
    lane
}

/// What gets saved.
pub(super) struct Strip<'a> {
    pub(super) on: bool,
    pub(super) lanes: &'a Lanes,
    pub(super) contents: &'a Contents,
    pub(super) book: &'a LaneBook,
}

pub(super) fn to_json(now: &Strip) -> Value {
    let lanes = now.lanes;
    // In their places, or those of another Space would come back behind the lanes of another
    // workspace and push them aside.
    let there = lanes.in_order().into_iter();
    let there = there.filter(|lane| !lane.is_empty() || lane.kept);
    let saved = there.map(|lane| lane_to(lane, now)).collect::<Vec<_>>();
    json!({
        "on": now.on,
        "inView": lanes.current().map(|lane| lane.id.0),
        "lanes": saved,
    })
}

fn lane_to(lane: &Lane, now: &Strip) -> Value {
    let columns = lane
        .columns
        .iter()
        .map(|column| {
            let islands = column
                .tiles
                .iter()
                .map(|tile| {
                    let chats = tile
                        .tabs
                        .iter()
                        .filter_map(|tab| content_to(tab.content, now))
                        .collect::<Vec<_>>();
                    json!({ "share": tile.share, "active": tile.active, "chats": chats })
                })
                .collect::<Vec<_>>();
            let mut saved = json!({ "islands": islands });
            width_to(column.width, &mut saved);
            if column.width == Width::Fill
                && let Some(share) = column.unfilled.share()
            {
                saved[UNFILLED] = json!(share);
            }
            saved
        })
        .collect::<Vec<_>>();
    let mut saved = json!({
        "id": lane.id.0,
        "lane": now.book.flow(lane.id),
        "ungrouped": lane.ungrouped,
        "name": lane.name,
        "focusedColumn": lane.focus.col,
        "focusedIsland": lane.focus.tile,
        "scroll": lane.scroll,
        "columns": columns,
    });
    let (aside, came_from) = now.lanes.stands(lane.id);
    for (name, is) in [(ASIDE, aside), (CAME_FROM, came_from)] {
        if is {
            saved[name] = true.into();
        }
    }
    if lane.is_empty() {
        saved[EMPTY] = true.into();
    }
    if let Some(of) = now.book.of.get(&lane.id) {
        let of = of.iter().map(ProjectKey::to_workspace_project_id);
        saved[EMPTY_OF] = of.collect::<Vec<_>>().into();
    }
    saved
}

#[cfg(test)]
mod tests {
    use ghostex_gx_core::MachineId;

    use super::*;

    #[test]
    fn two_panes_saved_under_one_number_both_come_back() {
        let files = json!({ "view": PANE, "paneId": 1, "mode": "manage" });
        let other = json!({ "view": PANE, "paneId": 2 });
        let lane = |id: u64, panes: Value| json!({ "id": id, "columns": [{ "islands": [{ "chats": panes }] }] });
        let saved = json!({ "lanes": [lane(1, json!([files, files])), lane(2, json!([other]))] });

        let mut contents = Contents::default();
        let lanes = lanes_from(&saved, &mut contents, &mut LaneBook::default());
        let opened = contents.view_opened(None).id;

        let panes = lanes.contents().filter_map(|pane| contents.view(pane.id));
        let panes = panes.map(|view| (view.id, view.mode)).collect::<Vec<_>>();
        let files = Some(TitlebarMode::Manage);
        let new = panes[1].0;
        assert!(new > 2);
        assert_eq!(panes, [(1, files), (new, files), (2, None)]);
        assert_eq!(contents.view(opened).map(|view| view.id), Some(new + 1));
    }

    #[test]
    fn unused_chats_are_named_once_and_no_other_pane_is() {
        let chat = |id: &str| SessionKey {
            machine: MachineId::Local,
            project_id: "P1".into(),
            session_id: id.into(),
        };
        let (empty, used) = (chat("G1"), chat("G2"));
        let pane = |key: &SessionKey| serde_json::to_value(key).unwrap();
        let mut page = json!({ "view": PAGE, "project": "P1", "tab": 1 });
        page[OPENER] = pane(&empty);
        let panes = json!([page, pane(&used), pane(&empty)]);
        let lane = json!({ "id": 1, "columns": [{ "islands": [{ "chats": panes }] }] });
        let mut saved = json!({ "on": true, "lanes": [lane] });
        let before = saved.clone();

        let ids = || vec!["desktop-1".to_string(), "desktop-2".to_string()];
        name_unused(&mut saved, &[(chat("G3"), ids()), (empty.clone(), ids())]);
        assert_eq!(take_unused(&mut saved), [(empty, ids())]);
        assert_eq!(saved, before);
        assert!(take_unused(&mut saved).is_empty());
    }
}
