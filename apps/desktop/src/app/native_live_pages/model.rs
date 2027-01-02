//! What the page asks for and holds: each computer's answer, the filters, and the pages of all
//! computers in one order.

use std::time::Duration;

use chrono::TimeZone as _;
use gpui::{
    AppContext as _, Context, Entity, FocusHandle, Focusable as _, ListAlignment, ListState,
    Subscription, Task, WeakEntity, Window, px,
};
use gpui_component::input::{InputEvent, InputState};
use serde_json::{Map, Value, json};

use crate::GhostexGpuiApp;
use crate::app::gx_store::{gx_rpc_with_timeout, why_unanswered};
use crate::app::page_pictures::{self, PictureSize};
use crate::app::window::native_modal_kit::ModalSelect;

/// Pages asked of a computer at a time (the most it answers is 100).
const PART: usize = 60;
/// A slow computer only leaves its own pages out.
const TIMEOUT: Duration = Duration::from_secs(8);
/// Between the last letter and the question.
const TYPING: Duration = Duration::from_millis(60);
/// How often the newest pages are looked at again while the page is open.
const AGAIN: Duration = Duration::from_secs(20);

/// A yes-or-no filter: both, only yes, or only no.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Only {
    #[default]
    Both,
    Yes,
    No,
}

impl Only {
    pub(super) const ALL: [Self; 3] = [Self::Both, Self::Yes, Self::No];

    pub(super) fn at(index: usize) -> Self {
        Self::ALL.get(index).copied().unwrap_or_default()
    }

    pub(super) fn index(self) -> usize {
        self as usize
    }

    fn wire(self) -> Option<&'static str> {
        match self {
            Self::Both => None,
            Self::Yes => Some("yes"),
            Self::No => Some("no"),
        }
    }
}

/// One project of the filter: the same name on several computers is one row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ProjectChoice {
    pub(super) name: String,
    /// Its id on each computer that has it (`""` is this one).
    pub(super) ids: Vec<(String, String)>,
    pub(super) count: u64,
    /// The end of its folder, when another one has its name.
    pub(super) note: Option<String>,
}

/// What is asked for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Asked {
    pub(super) query: String,
    pub(super) project: Option<ProjectChoice>,
    pub(super) answered: Only,
    pub(super) starred: Only,
    pub(super) video: bool,
}

impl Asked {
    pub(super) fn filters(&self) -> bool {
        self.project.is_some()
            || self.answered != Only::Both
            || self.starred != Only::Both
            || self.video
    }

    fn params(&self, machine: &str, offset: usize) -> Value {
        let mut params = Map::new();
        params.insert("limit".to_string(), json!(PART));
        params.insert("offset".to_string(), json!(offset));
        params.insert("query".to_string(), json!(self.query));
        let choices = [("answered", self.answered), ("starred", self.starred)];
        for (key, only) in choices {
            if let Some(value) = only.wire() {
                params.insert(key.to_string(), json!(value));
            }
        }
        if self.video {
            params.insert("video".to_string(), json!("yes"));
        }
        if let Some(id) = self.project_on(machine) {
            params.insert("projectId".to_string(), json!(id));
        }
        Value::Object(params)
    }

    fn project_on(&self, machine: &str) -> Option<&str> {
        let ids = &self.project.as_ref()?.ids;
        ids.iter()
            .find(|(on, _)| on == machine)
            .map(|(_, id)| id.as_str())
    }
}

/// One Live page, as its computer answered.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Page {
    /// Empty for this computer.
    pub(super) machine: String,
    pub(super) id: String,
    pub(super) title: String,
    pub(super) project: String,
    pub(super) at: i64,
    pub(super) waiting: bool,
    pub(super) answered: bool,
    pub(super) starred: bool,
    pub(super) video: bool,
    score: f64,
    /// The words the page was found by, when they are not in its title: whether they are the
    /// user's own, the text around them, and where they are in it.
    pub(super) found: Option<(bool, String, Vec<[usize; 2]>)>,
}

impl Page {
    fn read(machine: &str, row: &Value) -> Option<Self> {
        let text = |key: &str| row[key].as_str().unwrap_or_default().to_string();
        let marks = serde_json::from_value(row["highlights"].clone()).unwrap_or_default();
        let snippet = text("snippet");
        Some(Self {
            machine: machine.to_string(),
            id: row["id"].as_str()?.to_string(),
            title: text("title"),
            project: text("project"),
            at: chrono::DateTime::parse_from_rfc3339(row["createdAt"].as_str()?)
                .ok()?
                .timestamp_millis(),
            waiting: row["waiting"] == Value::Bool(true),
            answered: row["answered"] == Value::Bool(true),
            starred: row["starred"] == Value::Bool(true),
            video: row["video"] == Value::Bool(true),
            score: row["score"].as_f64().unwrap_or(0.0),
            found: (!snippet.is_empty()).then(|| (row["from"] == "answers", snippet, marks)),
        })
    }

    /// Best match first, then the newest.
    fn before(&self, other: &Self) -> std::cmp::Ordering {
        (other.score.total_cmp(&self.score)).then_with(|| other.at.cmp(&self.at))
    }
}

/// One computer's answer.
#[derive(Clone, Debug, Default)]
struct Computer {
    id: String,
    name: String,
    pages: Vec<Page>,
    total: usize,
    projects: Vec<(String, String, u64)>,
    visual_base: String,
    /// Why there is no answer: `offline`, `old`, `failed`.
    error: Option<&'static str>,
    /// Pages read so far and in all, while its index is still being made.
    building: Option<(u64, u64)>,
}

impl Computer {
    fn more(&self) -> bool {
        self.pages.len() < self.total
    }

    fn take(&mut self, answer: Result<Value, &'static str>, offset: usize) {
        let answer = match answer {
            Ok(answer) => answer,
            Err(error) => {
                // A later part that failed leaves the list as it is.
                if offset == 0 {
                    *self = Self {
                        id: std::mem::take(&mut self.id),
                        name: std::mem::take(&mut self.name),
                        ..Self::default()
                    };
                }
                self.error = Some(error);
                return;
            }
        };
        self.error = None;
        self.pages.truncate(offset);
        let rows = answer["pages"].as_array().into_iter().flatten();
        for page in rows.filter_map(|row| Page::read(&self.id, row)) {
            if !self.pages.iter().any(|held| held.id == page.id) {
                self.pages.push(page);
            }
        }
        self.total = answer["total"].as_u64().unwrap_or(0) as usize;
        if self.pages.len() <= offset {
            // Nothing came: there is no more, whatever the total says.
            self.total = self.pages.len();
        }
        self.projects = (answer["projects"].as_array().into_iter().flatten())
            .filter_map(|project| {
                Some((
                    project["id"].as_str()?.to_string(),
                    project["name"].as_str()?.to_string(),
                    project["count"].as_u64().unwrap_or(0),
                ))
            })
            .collect();
        self.visual_base = answer["visualBase"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        let index = &answer["index"];
        self.building = (index["ready"] == Value::Bool(false)).then(|| {
            (
                index["checked"].as_u64().unwrap_or(0),
                index["total"].as_u64().unwrap_or(0),
            )
        });
    }
}

/// A line of the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Line {
    Heading(String),
    /// Cards beside each other, by their place in `pages`.
    Cards(std::ops::Range<usize>),
    /// What is not listed, and why.
    Note(String),
    More,
}

pub(crate) struct LivePagesPage {
    pub(super) app: WeakEntity<GhostexGpuiApp>,
    /// The search field's.
    pub(crate) focus: FocusHandle,
    pub(super) search: Entity<InputState>,
    pub(super) asked: Asked,
    computers: Vec<Computer>,
    /// Whether the first answer is still out.
    pub(super) loading: bool,
    /// The newest question; an answer to one before it is dropped.
    question: u64,
    asking: Option<Task<()>>,
    asking_more: bool,
    _again: Task<()>,
    /// All computers' pages in one order.
    pub(super) pages: Vec<Page>,
    pub(super) projects: Vec<ProjectChoice>,
    pub(super) lines: Vec<Line>,
    pub(super) list: ListState,
    /// How many cards stand beside each other.
    pub(super) columns: usize,
    pub(super) project_menu: ModalSelect,
    pub(super) project_search: Entity<InputState>,
    pub(super) answered_menu: ModalSelect,
    pub(super) starred_menu: ModalSelect,
    _subscriptions: Vec<Subscription>,
}

impl LivePagesPage {
    pub(super) fn new(
        app: WeakEntity<GhostexGpuiApp>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Search the words on your Live pages, your answers, videos...")
        });
        let project_search =
            cx.new(|cx| InputState::new(window, cx).placeholder("Search projects..."));
        let typed = cx.subscribe(&search, |page: &mut Self, input, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                let query = input.read(cx).value().trim().to_string();
                if query != page.asked.query {
                    page.asked.query = query;
                    page.ask(TYPING, cx);
                }
            }
        });
        let narrowed = cx.subscribe(
            &project_search,
            |page: &mut Self, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    page.project_menu.highlight = Some(0);
                    cx.notify();
                }
            },
        );
        let released = cx.on_release(|_, cx| page_pictures::forget(PictureSize::Card, cx));
        Self {
            app,
            focus: search.focus_handle(cx),
            search,
            asked: Asked::default(),
            computers: Vec::new(),
            loading: true,
            question: 0,
            asking: None,
            asking_more: false,
            _again: Self::keep_looking(cx),
            pages: Vec::new(),
            projects: Vec::new(),
            lines: Vec::new(),
            list: ListState::new(0, ListAlignment::Top, px(400.0)),
            columns: 0,
            project_menu: ModalSelect::new(),
            project_search,
            answered_menu: ModalSelect::new(),
            starred_menu: ModalSelect::new(),
            _subscriptions: vec![typed, narrowed, released],
        }
    }

    /// A page made meanwhile comes to the top, as long as the reader is there.
    fn keep_looking(cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(AGAIN).await;
                let looked = this.update(cx, |page, cx| {
                    let first_part = page.computers.iter().all(|one| one.pages.len() <= PART);
                    if first_part && page.asking.is_none() && !page.asking_more {
                        page.look(cx);
                    }
                });
                if looked.is_err() {
                    return;
                }
            }
        })
    }

    pub(super) fn look(&mut self, cx: &mut Context<Self>) {
        self.ask(Duration::ZERO, cx);
    }

    /// Asks every reachable computer for its first pages, after `wait`.
    pub(super) fn ask(&mut self, wait: Duration, cx: &mut Context<Self>) {
        self.question += 1;
        self.asking_more = false;
        self.asking = Some(cx.spawn(async move |this, cx| {
            if !wait.is_zero() {
                cx.background_executor().timer(wait).await;
            }
            let Ok(Some((asked, computers))) = this.update(cx, |page, cx| {
                Some((page.asked.clone(), page.reachable(cx)?))
            }) else {
                return;
            };
            let answers = computers.into_iter().map(|mut computer| {
                let asked = &asked;
                let this = &this;
                let mut cx = cx.clone();
                async move {
                    let answer = question(this, asked, &computer.id, 0, &mut cx).await;
                    computer.take(answer, 0);
                    computer
                }
            });
            let computers = futures::future::join_all(answers).await;
            let _ = this.update(cx, |page, cx| {
                page.asking = None;
                page.loading = false;
                // Only another set of pages puts the reader back at the top.
                let before = std::mem::take(&mut page.pages);
                page.computers = computers;
                page.gather(cx);
                if page.pages != before || page.lines.is_empty() {
                    let same_start = page.pages.first() == before.first() && !before.is_empty();
                    page.lay_out(same_start);
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// This computer and the connected ones; with a project picked, the ones that have it.
    fn reachable(&self, cx: &gpui::App) -> Option<Vec<Computer>> {
        let app = self.app.upgrade()?;
        let others = app.read(cx).quick_access_machines();
        let here = Computer::default();
        let computers = std::iter::once(here).chain(others.into_iter().map(|machine| Computer {
            error: (!machine.online).then_some("offline"),
            id: machine.id,
            name: machine.name,
            ..Computer::default()
        }));
        let picked = self.asked.project.is_some();
        Some(
            computers
                .filter(|computer| computer.error.is_none())
                .filter(|computer| !picked || self.asked.project_on(&computer.id).is_some())
                .collect(),
        )
    }

    /// The next pages, once the reader is near the end of the list.
    pub(super) fn ask_more(&mut self, cx: &mut Context<Self>) {
        if self.asking.is_some() || self.asking_more || !self.computers.iter().any(Computer::more) {
            return;
        }
        self.asking_more = true;
        let question_now = self.question;
        let asked = self.asked.clone();
        let wanted: Vec<(String, usize)> = (self.computers.iter())
            .filter(|computer| computer.more())
            .map(|computer| (computer.id.clone(), computer.pages.len()))
            .collect();
        cx.spawn(async move |this, cx| {
            for (id, offset) in wanted {
                let answer = question(&this, &asked, &id, offset, cx).await;
                let _ = this.update(cx, |page, _| {
                    if page.question != question_now {
                        return;
                    }
                    let computer = page.computers.iter_mut().find(|one| one.id == id);
                    if let Some(computer) = computer {
                        let failed = answer.is_err();
                        computer.take(answer, offset);
                        if failed {
                            computer.total = computer.pages.len();
                        }
                    }
                });
            }
            let _ = this.update(cx, |page, cx| {
                if page.question == question_now {
                    page.asking_more = false;
                    page.gather(cx);
                    page.lay_out(true);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// The computers' pages in one order. A computer that has more only answers for what comes
    /// before its last page here, so nothing slides in above what the reader has seen.
    fn gather(&mut self, cx: &gpui::App) {
        let mut pages: Vec<Page> = (self.computers.iter())
            .flat_map(|computer| computer.pages.iter().cloned())
            .collect();
        pages.sort_by(Page::before);
        let known_to = (self.computers.iter())
            .filter(|computer| computer.more())
            .filter_map(|computer| computer.pages.last())
            .min_by(|a, b| a.before(b));
        if let Some(last) = known_to {
            pages.retain(|page| page.before(last).is_le());
        }
        self.pages = pages;
        // The list of projects stays whole while one of them is picked.
        if self.asked.project.is_none() {
            self.projects = project_choices(&self.computers);
            if let Some(app) = self.app.upgrade() {
                use ghostex_gx_core::MachineId;
                let named: Vec<(MachineId, String, String)> = (self.projects.iter())
                    .filter_map(|project| {
                        let (computer, id) = project.ids.first()?;
                        let machine = match computer.as_str() {
                            "" => MachineId::Local,
                            other => MachineId::Remote(other.into()),
                        };
                        Some((machine, id.clone(), project.name.clone()))
                    })
                    .collect();
                let notes = app.read(cx).gx_store_same_name_notes(&named);
                for (project, note) in self.projects.iter_mut().zip(notes) {
                    project.note = note;
                }
            }
        }
    }

    /// Makes the lines of the list. `stay` keeps the reader where they are.
    pub(super) fn lay_out(&mut self, stay: bool) {
        let columns = self.columns.max(1);
        let mut lines = Vec::new();
        let mut start = 0;
        while start < self.pages.len() {
            let heading = self.heading_of(&self.pages[start]);
            let end = (start..self.pages.len())
                .find(|at| self.heading_of(&self.pages[*at]) != heading)
                .unwrap_or(self.pages.len());
            lines.push(Line::Heading(heading));
            for first in (start..end).step_by(columns) {
                lines.push(Line::Cards(first..(first + columns).min(end)));
            }
            start = end;
        }
        if self.computers.iter().any(Computer::more) {
            lines.push(Line::More);
        }
        lines.extend(self.notes().into_iter().map(Line::Note));
        let same = self
            .lines
            .iter()
            .zip(&lines)
            .take_while(|(a, b)| a == b)
            .count();
        if stay && same > 0 {
            self.list.splice(same..self.lines.len(), lines.len() - same);
        } else {
            self.list.reset(lines.len());
        }
        self.lines = lines;
    }

    fn heading_of(&self, page: &Page) -> String {
        if self.asked.query.is_empty() {
            day(page.at)
        } else {
            "Best match first".to_string()
        }
    }

    /// Why some pages are not in the list.
    fn notes(&self) -> Vec<String> {
        let mut notes = Vec::new();
        for computer in &self.computers {
            let name = &computer.name;
            let here = name.is_empty();
            match computer.error {
                Some("old") if here => notes.push(
                    "Ghostex on this computer is still being updated. Open this page again soon."
                        .to_string(),
                ),
                Some("old") => notes.push(format!(
                    "{name} needs a newer Ghostex before its Live pages can be listed here."
                )),
                Some("offline") if !here => {}
                Some(_) if here => {
                    notes.push("Your Live pages could not be read. Trying again.".to_string());
                }
                Some(_) => notes.push(format!(
                    "{name} did not answer. Its Live pages are not listed."
                )),
                None => {}
            }
            if let Some((checked, total)) = computer.building.filter(|(_, total)| *total > 0) {
                let of = if here {
                    String::new()
                } else {
                    format!(" on {name}")
                };
                notes.push(format!(
                    "Still reading your Live pages{of} ({checked} of {total}). Some are not found yet."
                ));
            }
        }
        notes
    }

    /// How many pages there are for what is asked.
    pub(super) fn total(&self) -> usize {
        self.computers.iter().map(|computer| computer.total).sum()
    }

    /// The name of the computer a page is on; empty for this one.
    pub(super) fn computer_name(&self, machine: &str) -> &str {
        (self.computers.iter())
            .find(|computer| computer.id == machine)
            .map_or("", |computer| computer.name.as_str())
    }

    pub(super) fn open(&mut self, at: usize, cx: &mut Context<Self>) {
        let Some(page) = self.pages.get(at) else {
            return;
        };
        let base = (self.computers.iter())
            .find(|computer| computer.id == page.machine)
            .map_or("", |computer| computer.visual_base.as_str());
        if base.is_empty() {
            return;
        }
        let (machine, url) = (page.machine.clone(), format!("{base}{}", page.id));
        let app = self.app.clone();
        cx.defer(move |cx| {
            let _ = app.update(cx, |app, cx| app.open_found_page(&machine, url, cx));
        });
    }

    pub(super) fn leave(&mut self, cx: &mut Context<Self>) {
        let app = self.app.clone();
        // Leaving drops this page, so not while it is being updated.
        cx.defer(move |cx| {
            let _ = app.update(cx, |app, cx| app.leave_live_pages_place(cx));
        });
    }

    /// The projects the filter's own search leaves, by their place in `projects`.
    pub(super) fn listed_projects(&self, cx: &gpui::App) -> Vec<usize> {
        let typed = self.project_search.read(cx).value();
        (0..self.projects.len())
            .filter(|at| {
                crate::app::window::native_modal_kit::modal_select_filter_matches(
                    &typed,
                    &self.projects[*at].name,
                )
            })
            .collect()
    }
}

async fn question(
    page: &WeakEntity<LivePagesPage>,
    asked: &Asked,
    machine: &str,
    offset: usize,
    cx: &mut gpui::AsyncApp,
) -> Result<Value, &'static str> {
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
        Some(target.ok_or("offline")?)
    };
    let params = asked.params(machine, offset);
    gx_rpc_with_timeout(remote, "/api/searchLivePages", params, TIMEOUT)
        .await
        .map_err(|error| why_unanswered(&error))
}

/// Every computer's projects with pages, the ones with the most first.
fn project_choices(computers: &[Computer]) -> Vec<ProjectChoice> {
    let mut choices: Vec<ProjectChoice> = Vec::new();
    for computer in computers {
        for (id, name, count) in &computer.projects {
            // Two projects of one computer that share a name stay two rows.
            let same = choices.iter_mut().find(|choice| {
                choice.name.eq_ignore_ascii_case(name)
                    && choice.ids.iter().all(|(on, _)| *on != computer.id)
            });
            match same {
                Some(choice) => {
                    choice.ids.push((computer.id.clone(), id.clone()));
                    choice.count += count;
                }
                None => choices.push(ProjectChoice {
                    name: name.clone(),
                    ids: vec![(computer.id.clone(), id.clone())],
                    count: *count,
                    note: None,
                }),
            }
        }
    }
    choices.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.name.cmp(&b.name)));
    choices
}

/// "Today", "Yesterday", "Sunday 27 December", and with the year for another one's.
fn day(at: i64) -> String {
    let local = |ms: i64| chrono::Local.timestamp_millis_opt(ms).single();
    let Some(then) = local(at) else {
        return String::new();
    };
    let now = chrono::Local::now();
    let days = (now.date_naive() - then.date_naive()).num_days();
    match days {
        ..=0 => "Today".to_string(),
        1 => "Yesterday".to_string(),
        _ if then.format("%Y").to_string() == now.format("%Y").to_string() => {
            then.format("%A %-d %B").to_string()
        }
        _ => then.format("%A %-d %B %Y").to_string(),
    }
}

pub(super) fn now_ms() -> i64 {
    chrono::Local::now().timestamp_millis()
}
