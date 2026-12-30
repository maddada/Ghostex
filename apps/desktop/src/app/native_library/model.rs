//! What the page asks for and holds: each computer's answer, the filters, what the user picked,
//! and where every line of the list stands.
//!
//! CDXC:Library 2026-12-30 DECISION:
//! User, on the page "One Agents folder and a Library in the app": "let's somehow please merge this with media gen, so we can show the media gen stuff with 1 click but hidden by default / also we need details view and thumbnails view and grouping and sorting pls / also u need audio as type of file / Default to grouping by day sorted most recent to least recent thumbnails view please / but we remember what the user picked / also we need to see list of projects to filter in but shows me field to type in to filter, and we need to show the projects by most recent". So Media Gen is no page of its own any more: its button opens the Library with Media Gen on (`TakeoverPage::MediaGen`), and the Library's own button opens it without.
//! SEE-ALSO: packages/gx-core/src/sidebar_rail.rs (both buttons), apps/desktop/src/app/native_media_gen/ (the box and the details).

use std::collections::HashSet;
use std::ops::Range;
use std::rc::Rc;
use std::time::Duration;

use ghostex_i18n::{tr, tr_args};
use gpui::{
    AppContext as _, Bounds, Context, Entity, FocusHandle, Focusable as _, Pixels, ScrollHandle,
    Subscription, Task, WeakEntity, Window, point, px,
};
use gpui_component::input::{InputEvent, InputState};
use serde_json::{Value, json};

use super::actions::Dialog;
use super::groups::{self, Group, GroupBy, Item, Sort, Wanted};
use super::pictures::Pictures;
use crate::GhostexGpuiApp;
use crate::app::gx_store::{
    GxRpcError, gx_rpc_with_timeout, read_preference_value, why_unanswered,
    write_client_document_value,
};
use crate::app::native_media_gen::MediaGenPage;
use crate::app::window::native_modal_kit::ModalSelect;

/// A slow computer only leaves its own files out.
const TIMEOUT: Duration = Duration::from_secs(8);
/// Between the last letter and the question.
const TYPING: Duration = Duration::from_millis(80);
/// How often new files are looked for while the page is open.
const AGAIN: Duration = Duration::from_secs(10);
/// What the user picked last (`Picks`), on this computer.
const PICKS_KEY: &str = "ghostex.library.picks";

/// The kinds of files: id, name and icon (`AgentsFolderKind` in packages/paths).
pub(super) const KINDS: [(&str, &str, &str); 7] = [
    ("pictures", "Pictures", "titlebar/photo.svg"),
    ("films", "Videos", "titlebar/movie.svg"),
    ("sounds", "Sounds", "titlebar/volume.svg"),
    ("documents", "Documents", "titlebar/file-text.svg"),
    ("livePages", "Live pages", "titlebar/file-type-html.svg"),
    ("otherFiles", "Other files", "titlebar/file.svg"),
    ("workingFiles", "Working files", "titlebar/flask.svg"),
];

/// Stands after them in the filter for what the user took out of the list.
pub(super) const REMOVED: &str = "removed";

pub(super) fn kind(id: &str) -> (&'static str, &'static str) {
    if id == REMOVED {
        return (tr("Removed from list"), "titlebar/x.svg");
    }
    KINDS.iter().find(|(kind, ..)| *kind == id).map_or(
        (tr("Other files"), "titlebar/file.svg"),
        |(_, name, icon)| (tr(name), icon),
    )
}

/// How the list looks. Kept from one visit to the next; the filters start anew.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Picks {
    pub(super) details: bool,
    pub(super) by: GroupBy,
    pub(super) sort: Sort,
    pub(super) reverse: bool,
}

impl Picks {
    fn kept() -> Self {
        let kept = read_preference_value(PICKS_KEY).ok().flatten();
        let kept: Value = kept
            .and_then(|kept| serde_json::from_str(&kept).ok())
            .unwrap_or_default();
        let text = |key: &str| kept[key].as_str().unwrap_or_default();
        Self {
            details: text("view") == "details",
            by: GroupBy::from_id(text("group")),
            sort: Sort::from_id(text("sort")),
            reverse: kept["reverse"] == Value::Bool(true),
        }
    }

    fn keep(self, cx: &gpui::App) {
        let picks = json!({
            "view": if self.details { "details" } else { "thumbnails" },
            "group": self.by.id(),
            "sort": self.sort.id(),
            "reverse": self.reverse,
        });
        cx.background_executor()
            .spawn(async move {
                let _ = write_client_document_value(PICKS_KEY, Some(&picks.to_string()));
            })
            .detach();
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Asked {
    pub(super) media: bool,
    pub(super) kind: Option<&'static str>,
    pub(super) project: Option<String>,
    pub(super) words: String,
}

impl Asked {
    pub(super) fn filters(&self) -> bool {
        self.kind.is_some() || self.project.is_some() || !self.words.is_empty()
    }
}

/// One computer and its last answer.
#[derive(Clone, Debug, Default)]
pub(super) struct Computer {
    /// Empty for this one.
    pub(super) id: String,
    pub(super) name: String,
    pub(super) answer: Value,
    /// Why there is no answer: `offline`, `old`, `failed`.
    pub(super) error: Option<&'static str>,
    /// Not connected any more. It keeps its place, by which its files know it.
    away: bool,
}

/// A line of the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Line {
    Heading(usize),
    /// Cards beside each other: the group and the files.
    Cards(usize, Range<usize>),
    Row(usize, usize),
}

/// A line with its place from the top.
pub(super) struct Laid {
    pub(super) line: Line,
    pub(super) top: f32,
    pub(super) height: f32,
}

/// The menus of the filter line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Menu {
    Kind,
    Project,
    Group,
    Sort,
}

impl Menu {
    pub(super) const ALL: [Self; 4] = [Self::Kind, Self::Project, Self::Group, Self::Sort];
}

pub(crate) struct LibraryPage {
    pub(super) app: WeakEntity<GhostexGpuiApp>,
    /// The search field's.
    pub(crate) focus: FocusHandle,
    /// Which of the two rail buttons shows it as open.
    pub(super) opened_for: bool,
    pub(super) search: Entity<InputState>,
    pub(super) asked: Asked,
    pub(super) picks: Picks,
    pub(super) computers: Vec<Computer>,
    /// Whether the first answer is still out.
    pub(super) loading: bool,
    /// The newest question; an answer to one before it is dropped.
    question: u64,
    asking: Option<Task<()>>,
    /// The question on its way is for another list than the one shown.
    other: bool,
    /// Parts of the list on their way.
    coming: HashSet<Wanted>,
    _again: Task<()>,
    pub(super) groups: Vec<Group>,
    /// What `groups` go by. After a new pick it is still the old one until the answer is here.
    pub(super) grouped_by: GroupBy,
    /// Every project with files, the one worked in last first.
    pub(super) projects: Vec<(String, u64, i64)>,
    pub(super) laid: Vec<Laid>,
    pub(super) list_height: f32,
    pub(super) scroll: ScrollHandle,
    pub(super) width: f32,
    /// Whether Media Gen's details stand beside the list.
    pub(super) beside: bool,
    /// Where the page is in the window, for its menus.
    pub(super) bounds: Option<Bounds<Pixels>>,
    pub(super) menus: [ModalSelect; 4],
    pub(super) project_search: Entity<InputState>,
    pub(super) pictures: Pictures,
    /// The file whose menu is open.
    pub(super) menu_for: Option<Rc<Item>>,
    pub(super) dialog: Option<Dialog>,
    pub(super) last_dialog: u64,
    /// Files with a rename or delete on its way, by computer place and row id.
    pub(super) changing: HashSet<(usize, i64)>,
    pub(super) rename: Entity<InputState>,
    /// Media Gen's box, its details and its menus, once Media Gen was on.
    pub(super) media: Option<Entity<MediaGenPage>>,
    subscriptions: Vec<Subscription>,
}

impl LibraryPage {
    pub(super) fn new(
        app: WeakEntity<GhostexGpuiApp>,
        media: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = |words: &'static str, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| InputState::new(window, cx).placeholder(words))
        };
        let search = input(tr("Search names, chats and prompts..."), window, cx);
        let project_search = input(tr("Search projects..."), window, cx);
        let rename = input(tr("Name"), window, cx);
        let typed = cx.subscribe(&search, |page: &mut Self, input, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                let words = input.read(cx).value().trim().to_string();
                if words != page.asked.words {
                    page.asked.words = words;
                    page.ask(TYPING, true, cx);
                }
            }
        });
        let narrowed = cx.subscribe(
            &project_search,
            |page: &mut Self, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    page.menus[Menu::Project as usize].highlight = Some(0);
                    cx.notify();
                }
            },
        );
        let released = cx.on_release(|page, cx| page.pictures.forget(cx));
        let mut page = Self {
            app,
            focus: search.focus_handle(cx),
            opened_for: media,
            search,
            asked: Asked {
                media,
                ..Asked::default()
            },
            picks: Picks::kept(),
            computers: Vec::new(),
            loading: true,
            question: 0,
            asking: None,
            other: false,
            coming: HashSet::new(),
            _again: Self::keep_looking(cx),
            groups: Vec::new(),
            grouped_by: GroupBy::default(),
            projects: Vec::new(),
            laid: Vec::new(),
            list_height: 0.0,
            scroll: ScrollHandle::new(),
            width: 0.0,
            beside: false,
            bounds: None,
            menus: std::array::from_fn(|_| ModalSelect::new()),
            project_search,
            pictures: Pictures::default(),
            menu_for: None,
            dialog: None,
            last_dialog: 0,
            changing: HashSet::new(),
            rename,
            media: None,
            subscriptions: vec![typed, narrowed, released],
        };
        page.media_ready(window, cx);
        page
    }

    /// Makes Media Gen's part the first time it is needed.
    fn media_ready(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.asked.media || self.media.is_some() {
            return;
        }
        let app = self.app.clone();
        let media = cx.new(|cx| MediaGenPage::new(app, window, cx));
        let first_look = media.downgrade();
        cx.defer(move |cx| {
            let _ = first_look.update(cx, |media, cx| media.reload(cx));
        });
        // It has no view of its own here, so this page draws again for it.
        let changed = cx.observe(&media, |page: &mut Self, media, cx| {
            let (made, kind) = media.update(cx, |media, _| {
                (media.take_made_something(), media.shown_kind())
            });
            if page.asked.media && page.asked.kind != kind {
                page.asked.kind = kind;
                page.ask(Duration::ZERO, true, cx);
            } else if made {
                page.look_anew(cx);
            }
            cx.notify();
        });
        self.subscriptions.push(changed);
        self.media = Some(media);
    }

    /// The other rail button was pressed while the page is open.
    pub(super) fn open_for(&mut self, media: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.opened_for = media;
        self.set_media(media, window, cx);
    }

    pub(super) fn set_media(&mut self, media: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.asked.media == media {
            return;
        }
        self.asked = Asked {
            media,
            words: std::mem::take(&mut self.asked.words),
            ..Asked::default()
        };
        self.media_ready(window, cx);
        if let Some(page) = self.media.as_ref().filter(|_| media) {
            self.asked.kind = page.read(cx).shown_kind();
        }
        self.opened_for = media;
        self.lay_out();
        let app = self.app.clone();
        cx.defer(move |cx| {
            let _ = app.update(cx, |app, cx| app.library_media_switched(media, cx));
        });
        self.ask(Duration::ZERO, true, cx);
    }

    /// A file made meanwhile comes in by itself.
    fn keep_looking(cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(AGAIN).await;
                let looked = this.update(cx, |page, cx| {
                    if page.asking.is_none() {
                        page.look(cx);
                    }
                });
                if looked.is_err() {
                    return;
                }
            }
        })
    }

    /// Asks again for what is on screen.
    pub(super) fn look(&mut self, cx: &mut Context<Self>) {
        self.ask(Duration::ZERO, false, cx);
    }

    fn params(&self) -> Value {
        let (asked, picks) = (&self.asked, &self.picks);
        groups::question(
            asked.media,
            asked.kind,
            asked.project.as_deref(),
            &asked.words,
            picks.by,
            picks.sort,
            picks.reverse,
        )
    }

    /// Asks every reachable computer, after `wait`. `other` is whether another list is asked for,
    /// which begins at its top.
    pub(super) fn ask(&mut self, wait: Duration, other: bool, cx: &mut Context<Self>) {
        self.question += 1;
        // It takes the place of the question before it, which may have been for another list.
        self.other |= other;
        self.coming.clear();
        self.asking = Some(cx.spawn(async move |this, cx| {
            if !wait.is_zero() {
                cx.background_executor().timer(wait).await;
            }
            let Ok(Some((params, computers))) =
                this.update(cx, |page, cx| Some((page.params(), page.reachable(cx)?)))
            else {
                return;
            };
            let answers = computers.into_iter().map(|mut computer| {
                let (params, this, mut cx) = (params.clone(), &this, cx.clone());
                async move {
                    if computer.away {
                        return computer;
                    }
                    match call(this, &computer.id, "/api/readLibrary", params, &mut cx).await {
                        Ok(answer) => computer.answer = answer,
                        Err(error) => computer.error = Some(error),
                    }
                    computer
                }
            });
            let computers = futures::future::join_all(answers).await;
            let _ = this.update(cx, |page, cx| {
                page.asking = None;
                page.loading = false;
                let other = std::mem::take(&mut page.other);
                page.take(computers, other);
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// This computer and the connected ones. One seen before stays where it was and no other ever
    /// takes its place: an open question deletes on the computer it was asked for.
    fn reachable(&self, cx: &gpui::App) -> Option<Vec<Computer>> {
        let others = self.app.upgrade()?.read(cx).quick_access_machines();
        let mut computers: Vec<Computer> = (self.computers.iter())
            .map(|known| Computer {
                id: known.id.clone(),
                name: known.name.clone(),
                away: !known.id.is_empty(),
                ..Computer::default()
            })
            .collect();
        if computers.is_empty() {
            computers.push(Computer::default());
        }
        for machine in others.into_iter().filter(|machine| machine.online) {
            match computers.iter_mut().find(|known| known.id == machine.id) {
                Some(known) => {
                    known.name = machine.name;
                    known.away = false;
                }
                None => computers.push(Computer {
                    id: machine.id,
                    name: machine.name,
                    ..Computer::default()
                }),
            }
        }
        Some(computers)
    }

    fn take(&mut self, mut computers: Vec<Computer>, other: bool) {
        if !other {
            // A computer that does not answer once keeps what it said before.
            for (now, before) in computers.iter_mut().zip(&self.computers) {
                if now.error.is_some_and(|error| error != "old") && before.answer.is_object() {
                    now.answer = before.answer.clone();
                }
            }
        }
        self.computers = computers;
        for (on, computer) in self.computers.iter().enumerate() {
            if computer.error.is_none() && !computer.away {
                self.pictures.retry_failed(on);
            }
        }
        let answers: Vec<(usize, &Value)> = (self.computers.iter().enumerate())
            .map(|(on, computer)| (on, &computer.answer))
            .collect();
        let mut old = std::mem::take(&mut self.groups);
        if other {
            old.clear();
        }
        let picks = self.picks;
        self.grouped_by = picks.by;
        self.groups = groups::gather(&answers, old, picks.by, picks.sort, picks.reverse, other);
        self.projects = projects(&answers);
        self.lay_out();
        if other {
            self.scroll.set_offset(point(px(0.0), px(0.0)));
        }
    }

    /// Forgets the files it knows of but shows them until the new answer is here, after a rename or
    /// a delete.
    pub(super) fn look_anew(&mut self, cx: &mut Context<Self>) {
        for group in &mut self.groups {
            for part in &mut group.parts {
                part.newest_ms = -1;
            }
        }
        self.look(cx);
    }

    /// Asks for the files of the lines in sight that aren't here yet.
    pub(super) fn ask_for(&mut self, seen: Range<usize>, cx: &mut Context<Self>) {
        // A question on its way answers for the top, and its groups may be others.
        if self.asking.is_some() {
            return;
        }
        let mut wanted: Vec<Wanted> = Vec::new();
        for laid in &self.laid[seen] {
            let (group, files) = match &laid.line {
                Line::Heading(_) => continue,
                Line::Cards(group, files) => (group, files.clone()),
                Line::Row(group, at) => (group, *at..at + 1),
            };
            for part in self.groups[*group].missing(files.start, files.end) {
                if !wanted.contains(&part) && !self.coming.contains(&part) {
                    wanted.push(part);
                }
            }
        }
        let now = self.question;
        for part in wanted {
            self.coming.insert(part.clone());
            let mut params = self.params();
            params["groupKey"] = json!(part.key);
            params["offset"] = json!(part.offset);
            params["limit"] = json!(part.limit);
            let machine = self.computers[part.on].id.clone();
            cx.spawn(async move |this, cx| {
                let answer = call(&this, &machine, "/api/readLibraryItems", params, cx).await;
                let _ = this.update(cx, |page, cx| {
                    if page.question != now {
                        return;
                    }
                    // One that failed is asked for again with the next look.
                    let Ok(answer) = answer else {
                        return;
                    };
                    page.coming.remove(&part);
                    let rows = answer["items"].as_array().into_iter().flatten();
                    let items: Vec<Item> =
                        rows.filter_map(|row| Item::read(part.on, row)).collect();
                    // Fewer than there were: the list changed, and the next look says how.
                    let short = items.is_empty();
                    let picks = page.picks;
                    if let Some(group) = page.groups.iter_mut().find(|group| group.key == part.key)
                    {
                        group.take(part.on, part.offset, items);
                        group.merge(picks.sort, picks.reverse);
                    }
                    if short {
                        page.coming.insert(part);
                    }
                    cx.notify();
                });
            })
            .detach();
        }
    }

    pub(super) fn set_picks(&mut self, change: impl FnOnce(&mut Picks), cx: &mut Context<Self>) {
        let before = self.picks;
        change(&mut self.picks);
        if self.picks == before {
            return;
        }
        self.picks.keep(cx);
        let same_files = (before.by, before.sort, before.reverse)
            == (self.picks.by, self.picks.sort, self.picks.reverse);
        if same_files {
            self.lay_out();
            self.scroll.set_offset(point(px(0.0), px(0.0)));
            cx.notify();
        } else {
            self.ask(Duration::ZERO, true, cx);
        }
    }

    /// How many files there are for what is asked.
    pub(super) fn total(&self) -> usize {
        self.groups.iter().map(Group::count).sum()
    }

    /// How many files of a kind there are with the other filters as they are.
    pub(super) fn kind_count(&self, kind: &str) -> u64 {
        (self.computers.iter())
            .map(|computer| computer.answer["kinds"][kind].as_u64().unwrap_or(0))
            .sum()
    }

    /// The name of the computer a file is on; empty for this one.
    pub(super) fn computer_name(&self, on: usize) -> &str {
        self.computers
            .get(on)
            .map_or("", |computer| computer.name.as_str())
    }

    /// Whether files of more than one computer can be in the list.
    pub(super) fn several_computers(&self) -> bool {
        (self.computers.iter().filter(|computer| !computer.away)).count() > 1
    }

    /// Why some files are not in the list or not in the folder.
    pub(super) fn notes(&self) -> Vec<String> {
        let mut notes = Vec::new();
        for computer in &self.computers {
            let name = computer.name.as_str();
            let here = name.is_empty();
            let named = &[("computer", name)];
            match computer.error {
                Some("old") if here => notes.push(
                    tr("Ghostex on this computer is still being updated. Open this page again soon.")
                        .to_string(),
                ),
                Some("old") => notes.push(tr_args(
                    "{computer} needs a newer Ghostex before its files can be listed here.",
                    named,
                )),
                Some(_) if here => {
                    notes.push(tr("Your files could not be read. Trying again.").to_string());
                }
                Some(_) => notes.push(tr_args(
                    "{computer} did not answer. Its files are not listed.",
                    named,
                )),
                None => {}
            }
            let answer = &computer.answer;
            if let Some(count) = answer["waiting"]["count"].as_u64() {
                let count = count.to_string();
                let words: &[(&str, &str)] = &[("count", &count), ("computer", name)];
                notes.push(if here {
                    tr_args("The disk is too full to copy {count} files. They are listed where they are and copied once there is room.", words)
                } else {
                    tr_args("The disk of {computer} is too full to copy {count} files. They are listed where they are and copied once there is room.", words)
                });
            }
            if answer["folderLeftAside"] == Value::Bool(true) {
                notes.push(
                    tr("The Agents folder named in Settings belongs to a project now, so new files go to Agents in the home folder.")
                        .to_string(),
                );
            } else if let Some(why) = answer["folderTrouble"].as_str() {
                notes.push(tr_args(
                    "The Agents folder {folder} can't be written to: {why}",
                    &[
                        ("folder", answer["folder"].as_str().unwrap_or_default()),
                        ("why", why),
                    ],
                ));
            }
        }
        notes
    }

    /// How many results, pages and chats from before the folder are still to be looked through.
    pub(super) fn old_files_left(&self) -> u64 {
        (self.computers.iter())
            .map(|computer| computer.answer["oldFiles"]["left"].as_u64().unwrap_or(0))
            .sum()
    }

    /// The projects the filter's own search leaves, by their place in `projects`.
    pub(super) fn listed_projects(&self, cx: &gpui::App) -> Vec<usize> {
        let typed = self.project_search.read(cx).value();
        (0..self.projects.len())
            .filter(|at| {
                crate::app::window::native_modal_kit::modal_select_filter_matches(
                    &typed,
                    project_label(&self.projects[*at].0),
                )
            })
            .collect()
    }

    pub(super) fn leave(&mut self, cx: &mut Context<Self>) {
        let app = self.app.clone();
        // Leaving drops this page, so not while it is being updated.
        cx.defer(move |cx| {
            let _ = app.update(cx, |app, cx| app.leave_library(cx));
        });
    }
}

/// Asks one computer, empty for this one.
pub(super) async fn call(
    page: &WeakEntity<LibraryPage>,
    machine: &str,
    endpoint: &str,
    params: Value,
    cx: &mut gpui::AsyncApp,
) -> Result<Value, &'static str> {
    say(page, machine, endpoint, params, TIMEOUT, cx)
        .await
        .map_err(|error| error.map_or("offline", |error| why_unanswered(&error)))
}

/// [`call`] with its own time limit and the computer's words when it refuses; `Err(None)` when it
/// can't be reached.
pub(super) async fn say(
    page: &WeakEntity<LibraryPage>,
    machine: &str,
    endpoint: &str,
    params: Value,
    timeout: Duration,
    cx: &mut gpui::AsyncApp,
) -> Result<Value, Option<GxRpcError>> {
    let remote = if machine.is_empty() {
        None
    } else {
        let app = page.read_with(cx, |page, _| page.app.clone());
        let target = app.ok().and_then(|app| {
            app.update(cx, |app, _| {
                app.gpui_remote_gxserver_request_target(machine)
            })
            .ok()
            .flatten()
        });
        Some(target.ok_or(None)?)
    };
    gx_rpc_with_timeout(remote, endpoint, params, timeout)
        .await
        .map_err(Some)
}

/// Whether `name` is the placeholder for files of chats without a project.
pub(super) fn is_no_project(name: &str) -> bool {
    name.is_empty() || name == ghostex_paths::agents_folder::NO_PROJECT_FOLDER_NAME
}

/// The project's display label, translating the server's `"No project"` placeholder.
pub(super) fn project_label(name: &str) -> &str {
    if is_no_project(name) {
        tr("No project")
    } else {
        name
    }
}

/// Every computer's projects: the same name is one, and the one worked in last comes first.
fn projects(answers: &[(usize, &Value)]) -> Vec<(String, u64, i64)> {
    let mut projects: Vec<(String, u64, i64)> = Vec::new();
    for (_, answer) in answers {
        for row in answer["projects"].as_array().into_iter().flatten() {
            let Some(name) = row["name"].as_str() else {
                continue;
            };
            let count = row["count"].as_u64().unwrap_or(0);
            let newest = row["newestMs"].as_i64().unwrap_or(0);
            match projects.iter_mut().find(|(known, ..)| known == name) {
                Some((_, counted, at)) => {
                    *counted += count;
                    *at = newest.max(*at);
                }
                None => projects.push((name.to_string(), count, newest)),
            }
        }
    }
    projects.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.0.cmp(&b.0)));
    projects
}
