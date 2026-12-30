//! What the open Inbox lists: each section's rows, by their places in the chat's document, and what
//! is worked out from all of them. It is read once per document, not on every frame of a scroll, and
//! no row is copied.
//!
//! CDXC:Inbox 2026-12-28 WHY: a scroll draws the chat box's whole view again, and each frame copied
//! every row of the Inbox several times over and compared each with all the others while the pointer
//! held them (inbox_hold.rs), so a full Inbox scrolled slower the more was in it. What a frame does
//! must not grow with the rows (rows_on_screen.rs builds only the ones on screen).

use std::cell::{OnceCell, RefCell};
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;
use std::sync::{Arc, Weak};

use ghostex_gx_chat_core::extras::{
    inbox_dismiss_all::merge_action, inbox_hold, owner_asks, work_cards::dock_more_label,
    work_panel,
};

use gpui::SharedString;

use super::*;
use crate::app::element::{RowKind, RowKinds, rows_on_screen};

/// Rows of one kind are equally tall (`rows_on_screen`). A ping's is this plus what its line holds.
const PING: RowKind = 0;
const ANSWERED_BY: RowKind = 1;
const SOURCES: RowKind = 2;
const MARKED_TITLE: RowKind = 4;
const STATUS: RowKind = 8;
const REVIEW: RowKind = 9;
const RECENT: RowKind = 10;
const RECENT_UNDO: RowKind = 11;
const BUILT: RowKind = 12;
const BUILT_TAG: RowKind = 13;
pub(in crate::app::native_chat) const CATCH_UP: RowKind = 14;

/// A list of the dock's (`workDock`).
#[derive(Clone, Copy)]
enum List {
    Pings,
    Statuses,
    Snoozed,
    Recent,
    Answered,
    Done,
}

impl List {
    fn of(self, snapshot: &Value) -> &Value {
        let dock = &snapshot["workDock"];
        match self {
            List::Pings => &dock["rows"],
            List::Statuses => &dock["statuses"]["rows"],
            List::Snoozed => &dock["snoozed"],
            List::Recent => &dock["recent"],
            List::Answered => &dock["answered"],
            List::Done => &dock["done"],
        }
    }

    fn all(self, snapshot: &Value) -> impl Iterator<Item = (Place, &Value)> {
        let rows = self.of(snapshot).as_array().into_iter().flatten();
        rows.enumerate().map(move |(at, row)| ((self, at), row))
    }
}

type Place = (List, usize);

/// A section's rows, from the top.
#[derive(Default)]
pub(in crate::app::native_chat) struct DockRows {
    places: Vec<Place>,
    kinds: RowKinds,
    /// Where each key is, once asked for.
    keys: OnceCell<HashMap<String, usize>>,
}

impl DockRows {
    fn new<'a>(
        rows: impl IntoIterator<Item = (Place, &'a Value)>,
        kind: impl Fn(&Value) -> Option<RowKind>,
    ) -> Rc<Self> {
        let (places, kinds): (Vec<Place>, Vec<_>) =
            (rows.into_iter().map(|(place, row)| (place, kind(row)))).unzip();
        Rc::new(Self {
            places,
            kinds: kinds.into_iter().collect(),
            keys: OnceCell::new(),
        })
    }

    pub(in crate::app::native_chat) fn len(&self) -> usize {
        self.places.len()
    }

    pub(in crate::app::native_chat) fn is_empty(&self) -> bool {
        self.places.is_empty()
    }

    /// The row at `index`, in the document this was read from.
    pub(in crate::app::native_chat) fn get<'a>(
        &self,
        snapshot: &'a Value,
        index: usize,
    ) -> &'a Value {
        const NONE: &Value = &Value::Null;
        (self.places.get(index)).map_or(NONE, |(list, at)| &list.of(snapshot)[*at])
    }

    fn iter<'a>(&'a self, snapshot: &'a Value) -> impl Iterator<Item = &'a Value> {
        (0..self.len()).map(|index| self.get(snapshot, index))
    }

    fn index_of(&self, snapshot: &Value, key: &str) -> Option<usize> {
        let keys = self.keys.get_or_init(|| {
            (self.iter(snapshot).enumerate())
                .filter_map(|(index, row)| Some((row["key"].as_str()?.to_string(), index)))
                .collect()
        });
        keys.get(key).copied()
    }
}

/// One kind's section of Statuses: the core's section, and its rows.
pub(in crate::app::native_chat) struct StatusSection {
    pub(in crate::app::native_chat) id: String,
    pub(in crate::app::native_chat) value: Value,
    pub(in crate::app::native_chat) rows: Rc<DockRows>,
}

/// What the lists were read from, and what else decides them.
struct Source {
    snapshot: Weak<Value>,
    panel_docked: bool,
    held: Option<Rc<super::inbox_hold::HeldKeys>>,
    sources_opened: usize,
}

pub(in crate::app::native_chat) struct DockLists {
    source: Source,
    /// An approval the agent waits on keeps the whole Inbox up.
    pub(super) stays: bool,
    /// The Work panel is docked beside the chat and lists the rows left out here.
    pub(super) beside_panel: bool,
    /// How many pings are blocked, and how many of them only the user may allow.
    pub(super) blocked: usize,
    pub(super) owner_asks: usize,
    /// The pings that need an answer, for a core that does not count them itself.
    pub(super) needs: usize,
    /// The pings as they are drawn, and how many rows wait behind the "N new" pill.
    pub(in crate::app::native_chat) pings: Rc<DockRows>,
    pub(super) waiting: usize,
    pub(super) any_ping: bool,
    /// The Pings header, `null` for none.
    pub(super) pings_head: Value,
    /// "N more need you", for the pings past the first few.
    pub(super) more_label: String,
    pub(super) statuses: Vec<StatusSection>,
    pub(super) snoozed: Rc<DockRows>,
    pub(super) recent: Rc<DockRows>,
    pub(in crate::app::native_chat) being_built: Value,
    pub(in crate::app::native_chat) built_kinds: RowKinds,
    /// Where each ping, status and Recent row is, for Catch up's list, once asked for.
    named: OnceCell<HashMap<String, Place>>,
    catch_up_names: OnceCell<Vec<Rc<[SharedString]>>>,
}

/// Kept by the view that draws the dock (`dock_lists`).
#[derive(Default)]
pub(in crate::app::native_chat) struct KeptLists {
    lists: RefCell<Option<Rc<DockLists>>>,
    pub(in crate::app::native_chat) heights: crate::app::element::RowHeights,
    /// The rows whose sources were opened here, by key: those have a height of their own.
    pub(super) sources_opened: HashSet<String>,
}

/// A dock row as `dock_row_in` draws it, `None` for one that may be taller than its line.
fn ping_kind(row: &Value, sources_opened: &HashSet<String>) -> Option<RowKind> {
    let has = |field: &str| row[field].as_str().is_some_and(|text| !text.is_empty());
    // A notice's row is its title alone (`plain_notice`).
    let notice = row["notice"]["title"].is_string();
    let more = row["kind"] == "computer"
        || !notice
            && (has("command")
                || has("path")
                || has("error")
                || row["commandLines"] == true
                || row["autopilot"].is_object()
                || row["note"]["text"]
                    .as_str()
                    .is_some_and(|text| !text.is_empty()));
    let sources = row["duplicates"]
        .as_array()
        .is_some_and(|all| !all.is_empty());
    if more || sources && sources_opened.contains(row["key"].as_str().unwrap_or_default()) {
        return None;
    }
    let of = |holds: bool, kind: RowKind| if holds { kind } else { 0 };
    Some(
        PING + of(has("answeredBy"), ANSWERED_BY)
            + of(sources, SOURCES)
            + of(
                !notice && approval_text::has_spans(&row["titleDisplay"]),
                MARKED_TITLE,
            ),
    )
}

fn status_kind(row: &Value) -> Option<RowKind> {
    Some(if row["review"].is_object() {
        REVIEW
    } else {
        STATUS
    })
}

impl DockLists {
    fn read(source: Source, snapshot: &Value, sources_opened: &HashSet<String>) -> Self {
        let dock = &snapshot["workDock"];
        let ping = |row: &Value| ping_kind(row, sources_opened);
        let stays = List::Pings
            .all(snapshot)
            .any(|(_, row)| row["stays"] == true);
        let beside_panel = source.panel_docked && !stays;
        // Beside the docked Work panel the work items' asks and blocked rows are its Needs you and
        // Blocked groups, so only what the Work panel never lists is drawn here.
        let live: Vec<(Place, &Value)> = (List::Pings.all(snapshot))
            .filter(|(_, row)| !beside_panel || !work_panel::lists_inbox_row(row))
            .collect();
        let of_kind = |kind: &str| live.iter().filter(|(_, row)| row["kind"] == kind).count();
        let (blocked, owner_asks) = (of_kind("blocked"), of_kind(owner_asks::KIND));
        let needs = (live.iter())
            .filter(|(_, row)| row["needs"] == true && row["opened"] != true)
            .count();
        let any_ping = !live.is_empty();
        let live_statuses: Vec<(Place, &Value)> = List::Statuses.all(snapshot).collect();
        let held =
            |keys: fn(&super::inbox_hold::HeldKeys) -> &Vec<String>, live: Vec<_>| match &source
                .held
            {
                Some(held) => {
                    let live: Vec<(Place, &Value)> = live;
                    let rows = live.iter().map(|(_, row)| *row);
                    let (places, waiting) = inbox_hold::held_places(keys(held), rows);
                    (places.into_iter().map(|at| live[at]).collect(), waiting)
                }
                None => (live, 0),
            };
        let (pings, waiting) = held(|held| &held.rows, live);
        let (status_rows, waiting_statuses) = held(|held| &held.statuses, live_statuses);
        // The Pings header over the asks (inbox_pings.rs), `null` from a core before it or
        // with no ping: then the rows sit straight under the Inbox bar, as before.
        let mut pings_head = if pings.is_empty() && beside_panel {
            Value::Null
        } else {
            dock["pings"].clone()
        };
        // Merge everything takes and counts only the pings drawn here, also while newer ones wait.
        if pings_head.is_object() {
            pings_head["mergeAll"] = merge_action(pings.iter().map(|(_, row)| *row));
        }
        // Its bulk actions reach only the pings drawn here; Snooze all
        // and Dismiss all, which name none, go.
        if beside_panel && pings_head.is_object() {
            pings_head["snoozeAll"] = Value::Null;
            pings_head["dismissAll"] = Value::Null;
            let unread: Vec<Value> = (pings.iter())
                .filter(|(_, row)| row["unread"] == true)
                .map(|(_, row)| row["key"].clone())
                .collect();
            if unread.is_empty() || !pings_head["markAllRead"].is_object() {
                pings_head["markAllRead"] = Value::Null;
            } else {
                pings_head["markAllRead"]["command"]["keys"] = Value::Array(unread);
            }
        }
        let more_label = dock_more_label(pings.iter().skip(dock_limit(dock)).map(|(_, row)| *row));
        Self {
            stays,
            beside_panel,
            blocked,
            owner_asks,
            needs,
            any_ping,
            waiting: waiting + waiting_statuses,
            pings: DockRows::new(pings, ping),
            pings_head,
            more_label,
            statuses: status_sections(&dock["statuses"], &status_rows),
            // The snoozed asks, forms, pages and to-dos, folded under one Snoozed row.
            snoozed: DockRows::new(List::Snoozed.all(snapshot), ping),
            recent: recent_rows(snapshot, beside_panel, ping),
            built_kinds: RowKinds::default(),
            being_built: Value::Null,
            named: OnceCell::new(),
            catch_up_names: OnceCell::new(),
            source,
        }
        .with_being_built(&dock["beingBuilt"])
    }

    /// The ping, status or Recent row of this key.
    pub(in crate::app::native_chat) fn named<'a>(
        &self,
        snapshot: &'a Value,
        key: &str,
    ) -> Option<&'a Value> {
        let named = self.named.get_or_init(|| {
            [List::Pings, List::Statuses, List::Recent]
                .into_iter()
                .flat_map(|list| list.all(snapshot))
                .filter_map(|(place, row)| Some((row["key"].as_str()?.to_string(), place)))
                .collect()
        });
        let (list, at) = named.get(key)?;
        Some(&list.of(snapshot)[*at])
    }

    /// The names of the rows in Catch up's list: each section's, then the done ones.
    pub(in crate::app::native_chat) fn catch_up_names(
        &self,
        view: &Value,
        name: impl Fn(&Value) -> SharedString,
    ) -> &[Rc<[SharedString]>] {
        self.catch_up_names.get_or_init(|| {
            let sections = view["sections"].as_array().into_iter().flatten();
            (sections.chain([&view["done"]]))
                .map(|section| {
                    let items = section["items"].as_array().into_iter().flatten();
                    items.map(&name).collect()
                })
                .collect()
        })
    }

    /// The keys of its pings and of every status, while nothing is held.
    pub(in crate::app::native_chat) fn held_keys(
        &self,
        snapshot: &Value,
    ) -> super::inbox_hold::HeldKeys {
        super::inbox_hold::HeldKeys {
            rows: inbox_hold::held_keys(self.pings.iter(snapshot)),
            statuses: inbox_hold::held_keys(List::Statuses.all(snapshot).map(|(_, row)| row)),
        }
    }

    /// The Live pages the user is waiting for and the running tasks (gx-chat-core `being_built`),
    /// `null` for none or from a core before it. The running tasks are the docked Work panel's In
    /// progress: there only the coming Live pages stay, and with none the section goes.
    fn with_being_built(mut self, value: &Value) -> Self {
        let mut value = value.clone();
        if self.beside_panel && value.is_object() {
            let pages: Vec<Value> = value["panel"]["entries"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|entry| entry["kind"] != "work")
                .cloned()
                .collect();
            if pages.is_empty() {
                value = Value::Null;
            } else {
                let count = pages.len();
                value["count"] = json!(count);
                value["countLabel"] = json!(format!(
                    "{count} {} in progress",
                    if count == 1 { "page" } else { "pages" }
                ));
                value["panel"]["entries"] = Value::Array(pages);
            }
        }
        let entries = value["panel"]["entries"].as_array();
        self.built_kinds = (entries.into_iter().flatten())
            .map(|entry| match entry["tag"].as_str() {
                None | Some("") => Some(BUILT),
                Some(_) => Some(BUILT_TAG),
            })
            .collect();
        self.being_built = value;
        self
    }
}

/// Statuses split by kind (Suggestions and Finished; the user's W243 and W261 decisions in
/// gx-chat-core `inbox_statuses::KINDS`), each its own section; a core from before the split
/// sends one. `rows` are held (inbox_hold.rs), so each kind takes its rows in their held order.
fn status_sections(statuses: &Value, rows: &[(Place, &Value)]) -> Vec<StatusSection> {
    if !statuses.is_object() {
        return Vec::new();
    }
    let sections = statuses["sections"]
        .as_array()
        .map_or(&[][..], Vec::as_slice);
    if sections.is_empty() {
        let mut value = statuses.clone();
        value["rows"] = Value::Null;
        return vec![StatusSection {
            id: String::new(),
            value,
            rows: DockRows::new(rows.iter().copied(), status_kind),
        }];
    }
    let mut of_section: HashMap<&str, Vec<(Place, &Value)>> = HashMap::new();
    for (place, row) in rows {
        let section = row["section"].as_str().unwrap_or_default();
        of_section.entry(section).or_default().push((*place, row));
    }
    (sections.iter())
        .map(|section| {
            let id = text(section, "id");
            let rows = of_section.remove(id.as_str()).unwrap_or_default();
            let mut value = section.clone();
            inbox_hold::only_drawn(&mut value, rows.iter().map(|(_, row)| *row));
            StatusSection {
                rows: DockRows::new(rows, status_kind),
                id,
                value,
            }
        })
        .collect()
}

/// The Recent drawer's rows (recently handled asks/approvals/to-dos + finished work items), falling
/// back to answered + done for older chat cores.
fn recent_rows(
    snapshot: &Value,
    beside_panel: bool,
    ping: impl Fn(&Value) -> Option<RowKind>,
) -> Rc<DockRows> {
    let lists: &[List] = match List::Recent.of(snapshot).is_array() {
        true => &[List::Recent],
        false => &[List::Answered, List::Done],
    };
    let rows = (lists.iter())
        .flat_map(|list| list.all(snapshot))
        // Finished work items are the docked Work panel's Finished today.
        .filter(|(_, row)| !beside_panel || row["kind"] != "finished");
    DockRows::new(rows, |row| {
        if row["kind"] == "finished" {
            ping(row)
        } else if row["undo"].is_object() {
            Some(RECENT_UNDO)
        } else {
            Some(RECENT)
        }
    })
}

impl NativeChatView {
    /// The dock's lists as they are now.
    pub(in crate::app::native_chat) fn dock_lists(&self) -> Rc<DockLists> {
        let kept = &self.board.dock_lists;
        let panel_docked = self.board.open && self.board.docked;
        let held = self.board.inbox_hold.as_ref().map(|hold| &hold.keys);
        let sources_opened = kept.sources_opened.len();
        if let Some(lists) = kept.lists.borrow().as_ref() {
            let source = &lists.source;
            let same_hold = match (&source.held, held) {
                (Some(then), Some(now)) => Rc::ptr_eq(then, now),
                (then, now) => then.is_none() && now.is_none(),
            };
            if source.snapshot.as_ptr() == Arc::as_ptr(&self.snapshot)
                && source.panel_docked == panel_docked
                && source.sources_opened == sources_opened
                && same_hold
            {
                return lists.clone();
            }
        }
        let source = Source {
            snapshot: Arc::downgrade(&self.snapshot),
            panel_docked,
            held: held.cloned(),
            sources_opened,
        };
        let lists = Rc::new(DockLists::read(
            source,
            &self.snapshot,
            &kept.sources_opened,
        ));
        *kept.lists.borrow_mut() = Some(lists.clone());
        lists
    }

    /// The rows at `range` of a section, each drawn by `row` while it is on screen.
    pub(in crate::app::native_chat) fn dock_lines(
        &self,
        rows: &Rc<DockRows>,
        range: Range<usize>,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
        row: impl Fn(&Self, &Value, usize, &ChatAppearance, &mut Context<Self>) -> AnyElement + 'static,
    ) -> AnyElement {
        // The names of `point_at_row`: what draws the row, then its key.
        let pointed = (self.board.done_hovered.as_deref())
            .and_then(|name| rows.index_of(&self.snapshot, name.split_once(':')?.1))
            .filter(|index| range.contains(index));
        let first = range.start;
        let kinds = rows.kinds.part(range);
        let rows = rows.clone();
        self.lines_on_screen(kinds, pointed.map(|index| index - first), p, cx, {
            move |chat, index, p, cx| {
                let snapshot = chat.snapshot.clone();
                let index = first + index;
                row(chat, rows.get(&snapshot, index), index, p, cx)
            }
        })
    }

    /// Rows of `kinds`, each built by `row` while it is on screen.
    pub(in crate::app::native_chat) fn lines_on_screen(
        &self,
        kinds: RowKinds,
        pointed: Option<usize>,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
        row: impl Fn(&Self, usize, &ChatAppearance, &mut Context<Self>) -> AnyElement + 'static,
    ) -> AnyElement {
        let chat = cx.weak_entity();
        let heights = &self.board.dock_lists.heights;
        let p = p.clone();
        let mut moving = false;
        rows_on_screen(kinds, heights, p.scale, move |index, window, cx| {
            chat.update(cx, |chat, cx| {
                let row = row(chat, index, &p, cx);
                // A fold inside a row (its sources, its command) starts to move here, after the
                // chat box asked whether anything does (composer.rs).
                if !moving && chat.disclosure_motion.borrow().running() {
                    moving = true;
                    window.request_animation_frame();
                }
                row
            })
            .unwrap_or_else(|_| div().into_any_element())
        })
        .always(pointed)
        .into_any_element()
    }
}
