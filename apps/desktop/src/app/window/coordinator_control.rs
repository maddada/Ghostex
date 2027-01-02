//! A coordinator's Control panel: one window for what it is for, who does its work, what it knows
//! and how it works. The pages themselves are in coordinator_control/pages.rs.
//!
//! CDXC:CoordinatorControl 2027-01-02 DECISION:
//! User: "bring back the coordinator control panel ... show me how it can be made much better and make sure we include the overrides for which models are used there and we should merge the memory and other stuff that we have in the context menu for coordinators separated from the control panel so they are all under the control panel". Shown the drawings, they picked four pages, Overview, Models, Memory and Playbook (Q4409, over one long page), a change that counts "At once, with Undo" (Q4410, over Review and Apply), and Move, Make Main and Sleep Inactive Threads "in the menu" (Q4408), so not on the Overview. The dialogs for goal, memory, playbook and its overrides are gone.
//! A refused save keeps what was typed and says why (Q76, 2026-10-14, about the dialogs before).
//! SEE-ALSO: server/src/coordinators/control_history.rs (the list of changes and Undo), apps/mobile/app/src/chat/native/composer/CoordinatorControl.tsx (the phone's).
use super::native_modal_kit::*;
use super::settings_modal::{
    fields::{self, model_picker::PickerHost},
    palette::SettingsPalette,
};
use super::work_kinds::{WorkKinds, WorkKindsEvent, kinds_of, same_kind, same_models};
use crate::app::{gx_store::gx_rpc, model::GpuiRemoteGxserverRequestTarget};
use gpui::{
    App, AppContext as _, Context, Entity, FocusHandle, ScrollHandle, SharedString, Subscription,
    Window, px,
};
use gpui_component::input::{InputEvent, Position, TextareaState};
use row_changes::{Overtaken, Place, RowChange, after_save, note, sending, without_overtaken};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, VecDeque},
    rc::Rc,
};

#[path = "coordinator_control/pages.rs"]
mod pages;
#[path = "coordinator_control/row_changes.rs"]
mod row_changes;
#[path = "coordinator_control/suggestion.rs"]
mod suggestion;

/// A text box grows up to this many lines, then it scrolls.
const BOX_LINES: usize = 9;
const PANEL: &str = "/api/coordinatorControlPanel";
/// How often a save is sent again on top of what changed meanwhile.
const SAVE_TRIES: usize = 3;

pub(crate) enum PanelAction {
    Close,
    /// What a coordinator that isn't started yet begins with; `None` is everything as in Settings.
    Launch(Option<Value>),
    /// Closes the panel and goes on in the coordinator's chat.
    Chat,
}
type Host = Rc<dyn Fn(PanelAction, &mut App)>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum PanelPage {
    #[default]
    Overview,
    Models,
    Memory,
    Playbook,
}

/// What the panel knows before it read anything, so its frame stands at once.
#[derive(Clone, Default)]
pub(crate) struct PanelHeading {
    /// The coordinator's title; empty for a new one.
    pub(crate) name: String,
    pub(crate) project: String,
    pub(crate) page: PanelPage,
}

/// What lies over a page.
#[derive(Clone, PartialEq)]
enum Over {
    Nothing,
    /// The text of one part of the playbook, by its path in the draft.
    Text(String),
    /// All of the playbook, as the coordinator or its threads read it.
    Read {
        threads: bool,
    },
    /// What the coordinator suggests.
    Suggestion,
    /// Naming a new profile.
    Profile,
}

/// What is taken as a whole, on top of what is saved.
#[derive(Clone, PartialEq)]
enum Take {
    /// The coordinator's suggestion with this id.
    Suggestion(Value),
    /// The profile with this name.
    Profile(String),
    /// Everything as in Settings again.
    Settings,
}

/// What an open panel asks its Ghostex for, one after the other.
#[derive(Clone, PartialEq)]
enum Ask {
    Save,
    Take(Take),
    Dismiss,
    Undo(u64),
    SaveProfile(String),
    Preview,
    HandOver,
}

const DECIDE_FIRST: &str = "Keep or discard what you typed in Memory first.";
const CHANGED: &str = "This changed meanwhile. Look at it again.";

/// The rule or note being written.
struct RowEdit {
    /// The list of the draft it is in.
    list: &'static str,
    /// What it was; `None` for a new one.
    was: Option<Value>,
    /// The coordinator or another device changed or removed it meanwhile. Then only the user says
    /// which words count (`keep_mine`, `drop_typed`); until they do it stays, whatever page they go
    /// to.
    changed: bool,
    input: Entity<TextareaState>,
    _events: Subscription,
}

fn text(v: &Value) -> String {
    v.as_str().unwrap_or_default().into()
}
fn rows(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
fn pick(v: &Value, k: &str, key: &Value) -> Value {
    rows(v)
        .iter()
        .find(|r| &r[k] == key)
        .cloned()
        .unwrap_or_default()
}

/// What tells one item of a list from the others: the id of a standing rule or a kind of work.
fn rule_key(item: &Value) -> Option<&str> {
    item["id"]
        .as_str()
        .map(str::trim)
        .filter(|id| !id.is_empty())
}

fn same_rule<'a>(list: &'a [Value], item: &Value) -> Option<&'a Value> {
    let key = rule_key(item)?;
    list.iter().find(|other| rule_key(other) == Some(key))
}

/// Whether a list is one choice with its order, as the models of a kind of work are: its rows have
/// no ids to go by.
fn one_choice(list: &[Value]) -> bool {
    list.iter()
        .any(|item| item.is_object() && item.get("id").is_none())
}

/// `draft` with what changed from `old` to `new` taken over wherever the user had not edited it.
fn rebase(old: &Value, draft: &Value, new: &Value) -> Value {
    if let (Some(edited), Some(latest)) = (draft.as_object(), new.as_object()) {
        let keys: std::collections::BTreeSet<_> = edited.keys().chain(latest.keys()).collect();
        return keys
            .into_iter()
            .filter(|k| match (edited.get(*k), old.get(k)) {
                // Removed by the user.
                (None, Some(_)) => false,
                (mine, was) => mine != was || latest.contains_key(*k),
            })
            .map(|k| (k.clone(), rebase(&old[k], &draft[k], &new[k])))
            .collect::<serde_json::Map<_, _>>()
            .into();
    }
    if draft == old {
        return new.clone();
    }
    // A list both changed: the user's, without what was taken out meanwhile and with what was added.
    if let (Some(was), Some(mine), Some(latest)) =
        (old.as_array(), draft.as_array(), new.as_array())
        && ![was, mine, latest].into_iter().any(|list| one_choice(list))
    {
        let kept = mine
            .iter()
            .filter(|item| {
                latest.contains(item) || !was.contains(item) || same_rule(latest, item).is_some()
            })
            .map(
                |item| match (same_rule(was, item), same_rule(latest, item)) {
                    (Some(was), Some(latest)) => {
                        let mut merged = rebase(was, item, latest);
                        // The user's yes to a rule it heard is for the words they saw.
                        if latest["confirmed"].is_boolean() && merged["text"] != item["text"] {
                            merged["confirmed"] = latest["confirmed"].clone();
                        }
                        merged
                    }
                    _ => item.clone(),
                },
            );
        // A rule the user removed or renamed stays that way.
        let added = latest
            .iter()
            .filter(|item| {
                !was.contains(item)
                    && !mine.contains(item)
                    && same_rule(was, item).is_none()
                    && same_rule(mine, item).is_none()
            })
            .cloned();
        return kept.chain(added).collect();
    }
    draft.clone()
}

/// The keys of a draft's `config` that stand for the rows Settings has too.
const OWN_ROWS: [&str; 5] = [
    "work",
    "lowUsage",
    "computerRules",
    "continueWorkers",
    "closeFinished",
];

fn no_low_usage() -> Value {
    json!({ "carryOn": null, "choice": null, "otherAgent": null })
}

/// Writes the rows a `config` has nothing for down as such. gxserver leaves them out, and reads a
/// missing `work` as an app that doesn't know it.
fn with_own_rows(config: &mut Value) {
    let Some(config) = config.as_object_mut() else {
        return;
    };
    for key in OWN_ROWS {
        config.entry(key).or_insert(match key {
            "work" => json!([]),
            "lowUsage" => no_low_usage(),
            "computerRules" => json!({}),
            _ => Value::Null,
        });
    }
}

/// [`with_own_rows`] in every draft of a panel's answer.
fn with_all_own_rows(mut data: Value) -> Value {
    if data["shared"]["allKinds"].is_array() {
        for draft in ["/draft/config", "/pending/draft/config"] {
            data.pointer_mut(draft).into_iter().for_each(with_own_rows);
        }
        let profiles = data["profiles"].as_object_mut().into_iter().flatten();
        profiles.for_each(|(_, profile)| with_own_rows(profile));
    }
    data
}

/// How often an open panel asks whether something changed.
const WATCH_EVERY: std::time::Duration = std::time::Duration::from_secs(2);
/// Delay before showing a loading spinner on a cold open with no cached snapshot so fast loads
/// never flash.
const CONTROL_LOADING_DELAY: std::time::Duration = std::time::Duration::from_millis(250);

pub(crate) struct ControlPanelCacheHooks {
    pub(crate) read_details_gen: Rc<dyn Fn(&App) -> u64>,
    pub(crate) on_cache: Rc<dyn Fn(Value, bool, Option<u64>, &mut App)>,
}

pub(crate) struct ControlPanel {
    p: SettingsPalette,
    host: Host,
    cache_hooks: Option<ControlPanelCacheHooks>,
    remote: Option<GpuiRemoteGxserverRequestTarget>,
    ids: Value,
    name: String,
    project: String,
    /// What a coordinator that isn't started yet was given earlier.
    initial: Option<Value>,
    /// What it starts with when nothing is changed.
    plain: Value,
    focus: FocusHandle,
    scroll: ScrollHandle,
    page: PanelPage,
    over: Over,
    stacked: bool,
    /// The panel as its Ghostex last answered it.
    data: Value,
    /// `data["draft"]` with what the user changed since.
    draft: Value,
    /// The Thread models rows (work_kinds.rs).
    kinds: Entity<WorkKinds>,
    /// Goes on with this once no kind of work is open and the model that was just picked is there.
    after_kind: Option<PanelAction>,
    asks: VecDeque<Ask>,
    /// What the user did to rules and notes and isn't saved yet.
    changes: Vec<RowChange>,
    /// Rows that were changed meanwhile, with what was typed in them. Each is shown once no other is
    /// being written.
    changed_rows: VecDeque<Overtaken>,
    /// What was sent to be handed over to the chat.
    handing: Value,
    /// An answer is on its way.
    busy: bool,
    refresh_due: bool,
    /// What happens once everything is saved.
    closing: Option<PanelAction>,
    loading_visible: bool,
    loading_timer_gen: u64,
    error: String,
    /// The playbook as the coordinator reads it, and as its threads do.
    preview: Option<(String, String)>,
    edit: Option<RowEdit>,
    /// When the rule that is being added counts.
    new_when: &'static str,
    all_changes: bool,
    inputs: HashMap<String, (Entity<TextareaState>, Subscription)>,
    menu: Option<fields::OpenMenu>,
    fields: fields::FieldStates,
}
impl ControlPanel {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        p: ModalPalette,
        host: Host,
        remote: Option<GpuiRemoteGxserverRequestTarget>,
        ids: Value,
        heading: PanelHeading,
        initial: Option<Value>,
        cached: Option<Value>,
        cache_hooks: Option<ControlPanelCacheHooks>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        // A model picker, a box or a list that closes takes the keyboard with it: the panel takes
        // it back, so Escape still closes the panel (as in Settings, settings_modal/shell.rs).
        cx.on_focus_lost(window, |this: &mut Self, window, cx| {
            window.focus(&this.focus, cx);
        })
        .detach();
        // Closed by the system, what is being typed counts as it does with the panel's own X.
        let panel = cx.weak_entity();
        window.on_window_should_close(cx, move |_, cx| {
            let Some(panel) = panel.upgrade() else {
                return true;
            };
            panel.update(cx, |this, cx| this.leave(PanelAction::Close, cx));
            false
        });
        let on = PickerHost::Window(remote.clone());
        let kinds = cx.new(|cx| WorkKinds::new(on, true, cx));
        cx.observe(&kinds, |this, _, cx| {
            this.leave_after_kind(cx);
            cx.notify();
        })
        .detach();
        cx.subscribe(&kinds, |this: &mut Self, _, event, cx| {
            this.change_kinds(event, cx)
        })
        .detach();
        let mut this = Self {
            p: SettingsPalette::resolve(&p),
            host,
            cache_hooks,
            remote,
            ids,
            name: heading.name,
            project: heading.project,
            initial,
            plain: Value::Null,
            focus,
            scroll: ScrollHandle::new(),
            page: heading.page,
            over: Over::Nothing,
            stacked: false,
            data: Value::Null,
            draft: Value::Null,
            kinds,
            after_kind: None,
            asks: VecDeque::new(),
            changes: Vec::new(),
            changed_rows: VecDeque::new(),
            handing: Value::Null,
            busy: false,
            refresh_due: false,
            closing: None,
            loading_visible: false,
            loading_timer_gen: 0,
            error: String::new(),
            preview: None,
            edit: None,
            new_when: "always",
            all_changes: false,
            inputs: HashMap::new(),
            menu: None,
            fields: fields::FieldStates::default(),
        };
        match cached.filter(Value::is_object) {
            // What is known shows from the first frame on; the answer comes in under it.
            Some(known) => this.take_latest(known, cx),
            None => this.schedule_loading_indicator(cx),
        }
        this.refresh(cx);
        this.watch(cx);
        this
    }
    fn schedule_loading_indicator(&mut self, cx: &mut Context<Self>) {
        self.loading_timer_gen = self.loading_timer_gen.wrapping_add(1);
        let timer_gen = self.loading_timer_gen;
        self.loading_visible = false;
        cx.spawn(async move |view, cx| {
            cx.background_executor().timer(CONTROL_LOADING_DELAY).await;
            let _ = view.update(cx, |this, cx| {
                if this.loading_timer_gen == timer_gen
                    && !this.data.is_object()
                    && this.error.is_empty()
                {
                    this.loading_visible = true;
                    cx.notify();
                }
            });
        })
        .detach();
    }
    /// Shows what the coordinator (or another device) changes while the panel is open. What the
    /// user is typing stays (`rebase`).
    fn watch(&mut self, cx: &mut Context<Self>) {
        if self.fresh() {
            return;
        }
        let remote = self.remote.clone();
        let mut ask = self.ids.clone();
        ask["op"] = json!("stamp");
        cx.spawn(async move |view, cx| {
            loop {
                cx.background_executor().timer(WATCH_EVERY).await;
                let Ok(seen) = view.update(cx, |this, _| {
                    (!this.busy).then(|| this.data["stamp"].clone())
                }) else {
                    return;
                };
                let Some(seen) = seen else { continue };
                if !seen.is_string() {
                    // Not read yet, or a gxserver from before the panel could be watched.
                    continue;
                }
                let Ok(now) = gx_rpc(remote.clone(), PANEL, ask.clone()).await else {
                    continue;
                };
                if now["stamp"] == seen {
                    continue;
                }
                if view.update(cx, |this, cx| this.refresh(cx)).is_err() {
                    return;
                }
            }
        })
        .detach();
    }
    /// CDXC:Coordinators 2026-12-26 WHY:
    /// Call it only inside a spawned task, never while asking. It reads `GhostexGpuiApp`, and the panel's first read starts in `new`, while the app is being updated to open the window: reading it there panics and ends Ghostex.
    fn read_details_gen(&self) -> Option<Rc<dyn Fn(&App) -> u64>> {
        self.cache_hooks
            .as_ref()
            .map(|hooks| hooks.read_details_gen.clone())
    }
    fn cache(&self, data: Value, from_save: bool, details_gen: Option<u64>, cx: &mut App) {
        if let Some(hooks) = &self.cache_hooks {
            (hooks.on_cache)(data, from_save, details_gen, cx);
        }
    }
    fn missing_revision(&self) -> bool {
        !self.fresh()
            && self.data["revision"]
                .as_str()
                .is_none_or(|rev| rev.trim().is_empty())
    }
    fn read_request(&self) -> Value {
        let mut ask = self.ids.clone();
        ask["op"] = json!("read");
        // Which models have no room now.
        ask["room"] = json!(true);
        ask
    }
    /// Reads the panel again and keeps what the user has changed.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        if !self.data.is_object() {
            self.error.clear();
        }
        let remote = self.remote.clone();
        let ask = self.read_request();
        let seen = self.data["stamp"].clone();
        let read_details_gen = self.read_details_gen();
        cx.spawn(async move |view, cx| {
            let started_details_gen = read_details_gen.map(|read| cx.update(|cx| read(cx)));
            let answer = gx_rpc(remote, PANEL, ask).await;
            let _ = view.update(cx, |this, cx| {
                if this.busy {
                    this.refresh_due = true;
                    return;
                }
                if this.data["stamp"] != seen {
                    return;
                }
                this.loading_visible = false;
                this.loading_timer_gen = this.loading_timer_gen.wrapping_add(1);
                match answer {
                    Ok(latest) => {
                        this.cache(latest.clone(), false, started_details_gen, cx);
                        this.take_latest(latest, cx);
                    }
                    // What is shown is still the last that was known; a change says so itself when
                    // it can't be saved.
                    Err(e) if !this.data.is_object() => this.error = e.message,
                    Err(_) => {}
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn take_latest(&mut self, latest: Value, cx: &App) {
        let mut latest = with_all_own_rows(latest);
        if self.fresh() {
            self.plain = latest["draft"].clone();
            if let Some(draft) = &self.initial {
                latest["draft"] = draft.clone();
                with_own_rows(&mut latest["draft"]["config"]);
            }
        }
        let before = self.draft.clone();
        if before.is_object() {
            let base = self.data["draft"].clone();
            self.put_on_top(&base, &latest["draft"]);
        } else {
            self.draft = latest["draft"].clone();
        }
        if self.over == Over::Suggestion && latest["pending"]["id"] != self.data["pending"]["id"] {
            // It was used, dismissed or no longer needed.
            self.over = Over::Nothing;
        }
        self.keep_boxes_since(&before);
        self.data = latest;
        self.keep_typed(cx);
    }
    /// Puts the draft on top of `latest`, without what was done to a rule or note that was changed
    /// meanwhile: that is the user's to decide, or to repeat.
    fn put_on_top(&mut self, base: &Value, latest: &Value) {
        let mine = without_overtaken(&mut self.changes, base, &self.draft, latest);
        self.draft = rebase(&mine.base, &mine.draft, latest);
        if mine.withheld {
            self.error = CHANGED.into();
        }
        for row in mine.overtaken {
            self.changed_rows.push_back(row);
            self.decide_first();
        }
    }
    /// Gives the user the next row that was changed meanwhile to decide about, once no other is
    /// being written.
    fn show_changed_row(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        while self.edit.is_none()
            && let Some(Overtaken { list, was, text }) = self.changed_rows.pop_front()
        {
            self.open_row(list, Some(was), text, window, cx);
            // Theirs to decide also when only its time was changed and its words are still the same.
            if let Some(edit) = &mut self.edit {
                edit.changed = true;
            }
            self.keep_typed(cx);
        }
    }
    /// The row being written once another draft came in under it: what was typed stays, also when
    /// that row isn't there any more.
    fn keep_typed(&mut self, cx: &App) {
        let Some(mut edit) = self.edit.take() else {
            return;
        };
        if let Some(was) = edit.was.take() {
            let all = rows(&self.draft[edit.list]);
            let said = words_of(&was);
            let now = found_in(all, &was).map(|at| all[at].clone());
            if now.as_ref().is_none_or(|now| words_of(now) != said) {
                if edit.input.read(cx).value().trim() == said.trim() {
                    return;
                }
                edit.changed = true;
                if now.is_none() && is_rules(edit.list) {
                    self.new_when = pages::TIMES
                        .iter()
                        .find(|(time, _)| was["when"] == *time)
                        .map_or("always", |(time, _)| *time);
                }
            }
            edit.was = now;
        }
        self.edit = Some(edit);
    }
    /// A text box keeps its own copy: drops the ones whose text changed under them.
    fn keep_boxes_since(&mut self, before: &Value) {
        let draft = &self.draft;
        self.inputs
            .retain(|path, _| before.pointer(path) == draft.pointer(path));
    }
    fn fresh(&self) -> bool {
        self.ids["sessionId"] == ""
    }
    /// The rules or the notes of all the project's coordinators that one that isn't started yet
    /// begins with. They are shown there and changed in a coordinator that runs.
    fn given(&self, list: &str) -> &[Value] {
        if self.fresh() && list.starts_with("shared") {
            rows(&self.data["projectShared"][list])
        } else {
            &[]
        }
    }
    /// Whether its computer has a Ghostex from before changes counted at once: it lists only the
    /// switches, and takes nothing from the user while a suggestion waits.
    fn older(&self) -> bool {
        !self.fresh() && self.data.is_object() && self.data["history"].is_null()
    }
    fn suggestion(&self) -> bool {
        self.data["pending"]["id"].is_string()
    }
    fn unsaved(&self) -> bool {
        self.data.is_object() && self.draft != self.data["draft"]
    }

    /// Saves what the user changed. A coordinator that isn't started yet keeps it until the panel
    /// closes.
    fn changed(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        if self.fresh() {
            self.error.clear();
            return;
        }
        if !self.unsaved() {
            return;
        }
        if self.suggestion_waits() {
            return self.suggestion_first();
        }
        self.ask(Ask::Save, cx);
    }
    /// An older gxserver saves nothing else while a suggestion waits.
    fn suggestion_waits(&self) -> bool {
        self.older() && self.suggestion()
    }
    /// What the user changed stays, and is saved once they used or dismissed it (`settle`).
    fn suggestion_first(&mut self) {
        self.error = "Use or dismiss your coordinator's suggestion first.".into();
    }
    /// Drops what isn't saved.
    fn put_back(&mut self, cx: &App) {
        let before = std::mem::replace(&mut self.draft, self.data["draft"].clone());
        self.keep_boxes_since(&before);
        self.error.clear();
        self.changes.clear();
        if self.edit.as_ref().is_some_and(|edit| edit.changed) {
            self.keep_typed(cx);
        } else {
            self.drop_typed();
        }
    }
    /// Whether a row that was being written was changed meanwhile and the user hasn't said yet which
    /// words count.
    fn undecided(&self) -> bool {
        !self.changed_rows.is_empty() || self.edit.as_ref().is_some_and(|edit| edit.changed)
    }
    fn decide_first(&mut self) {
        self.error = DECIDE_FIRST.into();
        self.scroll.set_offset(gpui::point(px(0.), px(0.)));
    }

    /// Uses or dismisses the suggestion, then saves what had to wait for that.
    fn settle(&mut self, ask: Ask, cx: &mut Context<Self>) {
        let next = self.suggestion_waits() && self.unsaved();
        self.ask(ask, cx);
        if next {
            self.ask(Ask::Save, cx);
        }
    }
    fn ask(&mut self, ask: Ask, cx: &mut Context<Self>) {
        self.error.clear();
        if !self.asks.contains(&ask) {
            self.asks.push_back(ask);
        }
        self.next(cx);
        cx.notify();
    }
    fn next(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        match self.asks.pop_front() {
            Some(Ask::Save) => self.save(None, cx),
            // What the user changed goes first, so the suggestion comes on top of their words. When
            // that is refused, they stay and nothing is taken (`refused`).
            Some(Ask::Take(what)) if self.unsaved() && !self.suggestion_waits() => {
                self.asks.push_front(Ask::Take(what));
                self.save(None, cx)
            }
            Some(Ask::Take(what)) => self.save(Some(what), cx),
            Some(ask) => self.send(ask, cx),
            None => {
                if self.closing.is_some() && !self.fresh() && self.error != CHANGED {
                    // What was typed since counts too.
                    self.finish_row(true, cx);
                    if !self.busy && self.unsaved() && !self.undecided() {
                        self.ask(Ask::Save, cx);
                    }
                    if self.busy {
                        return;
                    }
                }
                if let Some(action) = self.closing.take() {
                    // The save before it may have found a row that was changed meanwhile.
                    if self.undecided() {
                        self.go(PanelPage::Memory, cx);
                        return self.decide_first();
                    }
                    if self.error == CHANGED {
                        self.page = PanelPage::Memory;
                        return cx.notify();
                    }
                    (self.host)(action, cx);
                } else if std::mem::take(&mut self.refresh_due) {
                    self.refresh(cx);
                }
            }
        }
    }
    /// The draft with `what` in it; `None` when that isn't there any more.
    fn with_taken(&self, what: &Take, draft: &Value) -> Option<Value> {
        let mut next = draft.clone();
        match what {
            Take::Suggestion(id) => {
                let pending = &self.data["pending"];
                return (pending["id"] == *id).then(|| pending["draft"].clone());
            }
            Take::Profile(name) => {
                let profile = &self.data["profiles"][name.as_str()];
                if !profile.is_object() {
                    return None;
                }
                next["config"] = profile.clone();
            }
            Take::Settings => {
                for (key, own) in next["config"].as_object_mut().into_iter().flatten() {
                    // How an older Ghostex reads the kinds of work, and what only the chat turns on.
                    if ["rules", "fallback", "cloudSubworkers"].contains(&key.as_str()) {
                        continue;
                    }
                    *own = match own {
                        Value::String(_) if key == "mode" || key == "profile" => json!(""),
                        Value::Object(_) if key == "lowUsage" => no_low_usage(),
                        Value::Object(_) => json!({}),
                        Value::Array(_) => json!([]),
                        _ => Value::Null,
                    };
                }
            }
        }
        Some(next)
    }
    /// What a save sends: everything the user changed, or `what` and nothing of what they type
    /// meanwhile, which their next save brings.
    fn draft_to_save(&self, what: Option<&Take>) -> Option<Value> {
        match what {
            Some(what) => self.with_taken(what, &self.data["draft"]),
            None => Some(self.draft.clone()),
        }
    }
    /// The save, with the draft it sends. `None` while there is nothing to save against yet.
    fn save_request(&mut self, what: Option<&Take>) -> Option<(Value, Value)> {
        if self.missing_revision() {
            return None;
        }
        let sent = self.draft_to_save(what)?;
        if what.is_none() {
            sending(&mut self.changes);
        }
        let mut q = self.ids.clone();
        q["op"] = json!("save");
        q["revision"] = self.data["revision"].clone();
        q["draft"] = sent.clone();
        match what {
            Some(Take::Suggestion(id)) => q["proposalId"] = id.clone(),
            Some(Take::Profile(_)) => q["together"] = json!("profile"),
            Some(Take::Settings) => q["together"] = json!("settings"),
            None => {}
        }
        Some((q, sent))
    }
    /// Sends the save, and again on top of what the coordinator or another device changed meanwhile.
    fn save(&mut self, what: Option<Take>, cx: &mut Context<Self>) {
        let next = self.draft_to_save(what.as_ref());
        if next.is_none() && self.suggestion() && matches!(what, Some(Take::Suggestion(_))) {
            self.error = "The suggestion changed. Look at it again.".into();
        }
        if next.is_none_or(|next| next == self.data["draft"]) {
            return self.next(cx);
        }
        self.busy = true;
        let remote = self.remote.clone();
        let read = self.read_request();
        cx.spawn(async move |view, cx| {
            let mut refusal = String::new();
            for _ in 0..SAVE_TRIES {
                let Ok(ready) = view.update(cx, |this, _| this.save_request(what.as_ref())) else {
                    return;
                };
                let mut revision = Value::Null;
                if let Some((request, sent)) = ready {
                    revision = request["revision"].clone();
                    match gx_rpc(remote.clone(), PANEL, request).await {
                        Ok(answer) => {
                            let _ = view.update(cx, |this, cx| {
                                this.saved(&sent, what.as_ref(), answer, cx)
                            });
                            return;
                        }
                        Err(e) => refusal = e.message,
                    }
                }
                let latest = match gx_rpc(remote.clone(), PANEL, read.clone()).await {
                    Ok(latest) if latest["revision"] != revision => latest,
                    Ok(_) => break,
                    Err(e) => {
                        if refusal.is_empty() {
                            refusal = e.message;
                        }
                        break;
                    }
                };
                let goes_on = view.update(cx, |this, cx| {
                    this.take_latest(latest, cx);
                    if what.is_none() && !this.unsaved() {
                        // What is left is the user's to decide, or was saved after all.
                        this.busy = false;
                        this.next(cx);
                        cx.notify();
                        return None;
                    }
                    Some(this.draft_to_save(what.as_ref()).is_some())
                });
                match goes_on {
                    Ok(Some(true)) => {}
                    Ok(Some(false)) => break,
                    Ok(None) | Err(_) => return,
                }
            }
            let _ = view.update(cx, |this, cx| this.refused(refusal, cx));
        })
        .detach();
    }
    fn saved(&mut self, sent: &Value, what: Option<&Take>, answer: Value, cx: &mut Context<Self>) {
        self.busy = false;
        if self.undecided() {
            self.decide_first();
        } else if self.error != CHANGED {
            self.error.clear();
        }
        // What the user changed since goes on top of what was saved. What is taken was never in
        // their own draft, so there that is everything that isn't saved.
        let base = match what {
            Some(_) => self.data["draft"].clone(),
            None => sent.clone(),
        };
        if what.is_none() {
            after_save(&mut self.changes);
        }
        let mine = self.draft.clone();
        if answer["draft"].is_object() && answer["revision"].is_string() {
            let older = self.older();
            let mut latest = self.data.clone();
            for key in ["draft", "revision", "stamp"] {
                latest[key] = answer[key].clone();
            }
            latest["pending"] = match answer.get("pending") {
                Some(pending) => pending.clone(),
                None => json!({}),
            };
            if answer["history"].is_array() {
                latest["history"] = answer["history"].clone();
            }
            let latest = with_all_own_rows(latest);
            self.put_on_top(&base, &latest["draft"]);
            self.data = latest;
            self.cache(self.data.clone(), true, None, cx);
            // It tells what changed only when asked.
            self.refresh_due |= older;
        } else {
            // Without the rules' ids, which only its next answer brings.
            self.cache(Value::Null, true, None, cx);
            self.put_on_top(&base, sent);
            self.data["draft"] = sent.clone();
            self.data["revision"] = Value::Null;
            self.refresh_due = true;
        }
        self.keep_boxes_since(&mine);
        self.keep_typed(cx);
        let used = matches!(what, Some(Take::Suggestion(_)));
        if self.over == Over::Suggestion && (used || !self.suggestion()) {
            self.over = Over::Nothing;
        }
        self.next(cx);
        cx.notify();
    }
    fn refused(&mut self, why: String, cx: &mut Context<Self>) {
        self.busy = false;
        self.closing = None;
        // What was typed stays to be changed; a suggestion or a profile is simply not taken.
        self.asks.clear();
        self.error = if why.is_empty() { CHANGED.into() } else { why };
        self.scroll.set_offset(gpui::point(px(0.), px(0.)));
        self.next(cx);
        cx.notify();
    }
    fn send(&mut self, ask: Ask, cx: &mut Context<Self>) {
        self.busy = true;
        let mut q = self.ids.clone();
        q["op"] = json!(match &ask {
            Ask::Save | Ask::Take(_) => "save",
            Ask::Dismiss => "dismiss",
            Ask::Undo(_) => "undo",
            Ask::SaveProfile(_) => "saveProfile",
            Ask::Preview => "preview",
            Ask::HandOver => "validate",
        });
        q["revision"] = self.data["revision"].clone();
        q["proposalId"] = self.data["pending"]["id"].clone();
        q["draft"] = self.draft.clone();
        match &ask {
            Ask::Undo(number) => q["number"] = json!(number),
            Ask::SaveProfile(name) => q["name"] = json!(name),
            Ask::HandOver => self.handing = self.draft.clone(),
            _ => {}
        }
        let remote = self.remote.clone();
        cx.spawn(async move |view, cx| {
            let answer = gx_rpc(remote, PANEL, q).await;
            let _ = view.update(cx, |this, cx| {
                this.busy = false;
                match answer {
                    Ok(answer) => this.answered(ask, answer, cx),
                    Err(e) => {
                        this.closing = None;
                        if ask == Ask::Preview {
                            this.over = Over::Nothing;
                        }
                        this.error = e.message;
                        this.scroll.set_offset(gpui::point(px(0.), px(0.)));
                    }
                }
                this.next(cx);
                cx.notify();
            });
        })
        .detach();
    }
    fn answered(&mut self, ask: Ask, answer: Value, cx: &mut Context<Self>) {
        match ask {
            Ask::Save | Ask::Take(_) => {}
            Ask::Dismiss => {
                self.data["pending"] = json!({});
                if answer["stamp"].is_string() {
                    self.data["stamp"] = answer["stamp"].clone();
                } else {
                    self.refresh_due = true;
                }
                self.cache(self.data.clone(), false, None, cx);
                self.over = Over::Nothing;
            }
            Ask::Undo(_) => self.refresh_due = true,
            Ask::SaveProfile(_) => {
                self.data["profiles"] = answer["profiles"].clone();
                self.data = with_all_own_rows(std::mem::take(&mut self.data));
                self.cache(self.data.clone(), false, None, cx);
                self.over = Over::Nothing;
            }
            Ask::Preview => {
                self.preview = Some((text(&answer["guide"]), text(&answer["worker"])));
            }
            Ask::HandOver => {
                // What was typed since counts too.
                self.finish_row(true, cx);
                if self.draft != self.handing {
                    return self.ask(Ask::HandOver, cx);
                }
                let mut draft = answer["draft"].clone();
                with_own_rows(&mut draft["config"]);
                let given = (draft != self.plain).then(|| answer["draft"].clone());
                self.closing = Some(PanelAction::Launch(given));
            }
        }
    }

    /// Leaves once no kind of work is open and no picked model is still looked up. The dialog of
    /// one that waits for its model closes by itself then.
    fn leave_after_kind(&mut self, cx: &mut Context<Self>) {
        if self.kinds.read(cx).is_busy(cx) {
            return;
        }
        if let Some(action) = self.after_kind.take() {
            let view = cx.weak_entity();
            cx.defer(move |cx| {
                let _ = view.update(cx, |this, cx| this.leave(action, cx));
            });
        }
    }
    /// Leaves the panel with `action` once everything is saved.
    fn leave(&mut self, action: PanelAction, cx: &mut Context<Self>) {
        if self.kinds.read(cx).is_busy(cx) {
            // What is typed in a kind of work comes as an event of its rows, before this goes on.
            self.kinds.update(cx, |kinds, cx| kinds.close(cx));
            self.after_kind = Some(action);
            return self.leave_after_kind(cx);
        }
        if self.error == CHANGED {
            // It was said, and the user leaves now.
            self.error.clear();
        }
        self.finish_row(true, cx);
        if !self.data.is_object() {
            return (self.host)(action, cx);
        }
        if self.fresh() {
            if self.unsaved() {
                self.ask(Ask::HandOver, cx);
            } else {
                (self.host)(action, cx);
            }
            return;
        }
        if self.suggestion_waits() && self.unsaved() {
            self.suggestion_first();
            return cx.notify();
        }
        if self.undecided() {
            if self.unsaved() {
                self.ask(Ask::Save, cx);
            }
            self.go(PanelPage::Memory, cx);
            return self.decide_first();
        }
        self.closing = Some(action);
        if self.unsaved() {
            self.ask(Ask::Save, cx);
        } else {
            self.next(cx);
        }
    }

    fn go(&mut self, page: PanelPage, cx: &mut Context<Self>) {
        self.finish_row(true, cx);
        self.page = page;
        self.show(Over::Nothing, cx);
    }
    fn show(&mut self, over: Over, cx: &mut Context<Self>) {
        self.finish_row(true, cx);
        self.fields.close_select();
        self.over = over;
        self.scroll.set_offset(gpui::point(px(0.), px(0.)));
        cx.notify();
    }

    /// Sets a row's own value at `path` of the draft; the same as Settings' `base` is none.
    fn put_own(&mut self, path: &str, value: Value, base: &Value, cx: &mut Context<Self>) {
        let value = if value == *base { Value::Null } else { value };
        if let Some(own) = self.draft.pointer_mut(path) {
            *own = value;
        } else if let Some(key) = path.strip_prefix("/config/") {
            self.draft["config"][key] = value;
        }
        self.fields.close_select();
        self.changed(cx);
    }
    fn put_rule(&mut self, id: &str, rule: Option<Value>, cx: &mut Context<Self>) {
        if let Some(rules) = self.draft["config"]["computerRules"].as_object_mut() {
            match rule {
                Some(rule) => rules.insert(id.to_string(), rule),
                None => rules.remove(id),
            };
        }
        self.fields.close_select();
        self.changed(cx);
    }

    /// The text at `path` as Settings and Ghostex have it, for one that can be changed here.
    fn base_text(&self, path: &str) -> String {
        let defaults = &self.data["defaults"];
        match path.strip_prefix("/config/sections/") {
            Some(id) => text(&pick(&defaults["sections"], "id", &json!(id))["body"]),
            None => path
                .strip_prefix("/config/")
                .map(|key| text(&defaults[key]))
                .unwrap_or_default(),
        }
    }
    fn text_at(&self, path: &str) -> String {
        match self.draft.pointer(path).filter(|own| own.is_string()) {
            Some(own) => text(own),
            None => self.base_text(path),
        }
    }
    /// Takes a typed text into the draft. One that says what Settings says isn't its own.
    fn put_text(&mut self, path: &str, value: &str) {
        let same = value.trim() == self.base_text(path).trim();
        if let Some(id) = path.strip_prefix("/config/sections/") {
            // An emptied part is Ghostex's again.
            if let Some(own) = self.draft["config"]["sections"].as_object_mut() {
                if same || value.trim().is_empty() {
                    own.remove(id);
                } else {
                    own.insert(id.to_string(), json!(value));
                }
            }
        } else if let Some(key) = path.strip_prefix("/config/") {
            self.draft["config"][key] = if same { Value::Null } else { json!(value) };
        } else if let Some(own) = self.draft.pointer_mut(path) {
            *own = json!(value);
        }
    }
    fn use_base_text(&mut self, path: &str, cx: &mut Context<Self>) {
        let base = self.base_text(path);
        self.put_text(path, &base);
        self.inputs.remove(path);
        self.changed(cx);
    }
    /// The box for the text at `path`. It is saved when the user leaves it.
    fn text_box(
        &mut self,
        path: &str,
        placeholder: &'static str,
        most: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<TextareaState> {
        if let Some((input, _)) = self.inputs.get(path) {
            return input.clone();
        }
        let value = self.text_at(path);
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, most)
                .placeholder(tr_text(placeholder))
                .default_value(value)
        });
        let key = path.to_string();
        let events = cx.subscribe_in(
            &input,
            window,
            move |this, input, event: &InputEvent, _, cx| match event {
                InputEvent::Change => {
                    let typed = input.read(cx).value().to_string();
                    this.put_text(&key, &typed);
                    cx.notify();
                }
                InputEvent::Blur => this.changed(cx),
                _ => {}
            },
        );
        self.inputs
            .insert(path.to_string(), (input.clone(), events));
        input
    }

    /// Opens the box of a rule or a note, `was` as it stands in `list`, or of a new one.
    fn write_row(
        &mut self,
        list: &'static str,
        was: Option<Value>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.finish_row(true, cx);
        if self.undecided() {
            self.decide_first();
            return cx.notify();
        }
        let value = was.as_ref().map(words_of).unwrap_or_default();
        let last_line = value.split('\n').count().saturating_sub(1) as u32;
        let input = self.open_row(list, was, value, window, cx);
        // With the keyboard, to go on writing behind what is there.
        input.update(cx, |input, cx| {
            input.set_cursor_position(Position::new(last_line, u32::MAX), window, cx)
        });
        cx.notify();
    }
    fn open_row(
        &mut self,
        list: &'static str,
        was: Option<Value>,
        value: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<TextareaState> {
        let hint = match (is_rules(list), self.fresh()) {
            (true, _) => "What must it do?",
            (false, true) => "Add a note, or just tell it in the chat",
            (false, false) => "What should it know?",
        };
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, BOX_LINES)
                .submit_on_enter(true)
                .placeholder(tr_text(hint))
                .default_value(value)
        });
        let events =
            cx.subscribe_in(
                &input,
                window,
                |this, _, event: &InputEvent, window, cx| match event {
                    InputEvent::Blur => this.finish_row(false, cx),
                    InputEvent::PressEnter { shift: false, .. } => {
                        this.finish_row(true, cx);
                        window.focus(&this.focus, cx);
                    }
                    _ => {}
                },
            );
        self.edit = Some(RowEdit {
            list,
            was,
            changed: false,
            input: input.clone(),
            _events: events,
        });
        input
    }
    /// Takes what was typed in a rule or a note. An emptied one is removed. A new one without a
    /// word stays open unless the user goes `away`: its time may be picked first. One that was
    /// changed meanwhile isn't decided here.
    fn finish_row(&mut self, away: bool, cx: &mut Context<Self>) {
        let Some(edit) = self.edit.take_if(|edit| !edit.changed) else {
            return;
        };
        let typed = edit.input.read(cx).value().trim().to_string();
        cx.notify();
        match &edit.was {
            None if typed.is_empty() => {
                if away {
                    self.new_when = "always";
                } else {
                    self.edit = Some(edit);
                }
            }
            None => {
                let new = if is_rules(edit.list) {
                    let when = std::mem::replace(&mut self.new_when, "always");
                    json!({ "id": "", "when": when, "text": typed, "confirmed": true })
                } else {
                    json!(typed)
                };
                self.add_row(edit.list, new);
                self.changed(cx);
            }
            Some(was) if words_of(was).trim() == typed => {}
            Some(was) => {
                let next = (!typed.is_empty()).then(|| match was {
                    Value::String(_) => json!(typed),
                    rule => {
                        let mut rule = rule.clone();
                        rule["text"] = json!(typed);
                        rule
                    }
                });
                self.put_row(edit.list, was, next, cx);
            }
        }
    }
    /// The user's words count, for a row that was changed meanwhile. One that was removed is added
    /// again.
    fn keep_mine(&mut self, cx: &mut Context<Self>) {
        if let Some(edit) = &mut self.edit {
            edit.changed = false;
        }
        self.error.clear();
        self.finish_row(true, cx);
    }
    /// Drops what was typed in a rule or a note. Whether one was being written.
    fn drop_typed(&mut self) -> bool {
        self.new_when = "always";
        self.edit.take().is_some()
    }
    fn add_row(&mut self, list: &str, row: Value) {
        if !self.draft[list].is_array() {
            self.draft[list] = json!([]);
        }
        if let Some(all) = self.draft[list].as_array_mut() {
            all.push(row);
        }
    }
    /// Puts `next` where `was` stands in `list`, or takes it out.
    fn put_row(
        &mut self,
        list: &'static str,
        was: &Value,
        next: Option<Value>,
        cx: &mut Context<Self>,
    ) {
        self.put_at(list, was, next.map(|row| Place { list, row }), cx);
    }
    /// Moves a rule or a note between this coordinator and all of the project's.
    fn move_row(&mut self, list: &'static str, was: &Value, cx: &mut Context<Self>) {
        // What was just typed moves with it.
        let typed = self
            .edit
            .as_ref()
            .filter(|edit| edit.list == list && edit.was.as_ref() == Some(was))
            .map(|edit| edit.input.read(cx).value().trim().to_string());
        let words = typed
            .filter(|typed| !typed.is_empty())
            .unwrap_or_else(|| words_of(was));
        let row = if was.is_object() {
            json!({ "id": "", "when": was["when"], "text": words, "confirmed": true })
        } else {
            json!(words)
        };
        let list_there = other_list(list);
        let to = Place {
            list: list_there,
            row,
        };
        self.put_at(list, was, Some(to), cx);
    }
    /// Takes the row that stands at `was` in `list` of the draft to `to`, or out of it.
    fn put_at(
        &mut self,
        list: &'static str,
        was: &Value,
        to: Option<Place>,
        cx: &mut Context<Self>,
    ) {
        let at = place_of(rows(&self.draft[list]), was);
        if let Some(all) = self.draft[list].as_array_mut()
            && let Some(at) = at
        {
            let row = match &to {
                Some(to) if to.list == list => std::mem::replace(&mut all[at], to.row.clone()),
                _ => all.remove(at),
            };
            if let Some(to) = to.as_ref().filter(|to| to.list != list) {
                self.add_row(to.list, to.row.clone());
            }
            note(&mut self.changes, Place { list, row }, to.clone());
        }
        // Its time was changed while it is being written, or it goes with what was typed.
        if let Some(mut edit) = self
            .edit
            .take_if(|edit| edit.list == list && edit.was.as_ref() == Some(was))
            && let Some(to) = to.filter(|to| to.list == list)
        {
            edit.was = Some(to.row);
            self.edit = Some(edit);
        }
        self.fields.close_select();
        self.changed(cx);
    }

    /// Takes the coordinator's suggestion.
    fn use_suggestion(&mut self, cx: &mut Context<Self>) {
        if self.suggestion() {
            self.take(Take::Suggestion(self.data["pending"]["id"].clone()), cx);
        }
    }
    fn load_profile(&mut self, name: &str, cx: &mut Context<Self>) {
        self.take(Take::Profile(name.into()), cx);
    }
    /// Everything that Settings has too follows it again.
    fn use_settings(&mut self, cx: &mut Context<Self>) {
        self.take(Take::Settings, cx);
    }
    /// CDXC:CoordinatorControl 2027-01-02 WHY:
    /// It never goes into `draft`, where what the user types is. Put there, it took the place of words whose save was refused or still on its way, and they were gone without a trace. It waits until those are saved and is then read from what gxserver answered last (`next`, `save`).
    /// SEE-ALSO: apps/mobile/app/src/coordinators/controlPanelStore.ts (the same).
    fn take(&mut self, what: Take, cx: &mut Context<Self>) {
        self.finish_row(true, cx);
        cx.notify();
        if self.fresh() {
            if let Some(next) = self.with_taken(&what, &self.draft) {
                let before = std::mem::replace(&mut self.draft, next);
                self.keep_boxes_since(&before);
            }
            return self.changed(cx);
        }
        match what {
            Take::Suggestion(_) => self.settle(Ask::Take(what), cx),
            _ if self.suggestion_waits() => self.suggestion_first(),
            _ => self.ask(Ask::Take(what), cx),
        }
    }

    /// Whether that computer's Ghostex has the rows of Settings here.
    fn follows_settings(&self) -> bool {
        self.data["shared"]["allKinds"].is_array()
    }
    /// Takes a change of a Thread models row into the draft. A row that says the same as Settings
    /// follows it again.
    fn change_kinds(&mut self, event: &WorkKindsEvent, cx: &mut Context<Self>) {
        let (id, next) = match event {
            WorkKindsEvent::Put { kind, .. } => {
                let base = kinds_of(&self.data["shared"])
                    .into_iter()
                    .find(|base| base["id"] == kind["id"]);
                let follows =
                    kind["only"] != true && base.is_some_and(|base| same_kind(kind, &base));
                let mut next = kind.clone();
                // One that follows others' models goes on doing so until its own are picked.
                let was = pick(&self.draft["config"]["work"], "id", &kind["id"]);
                let shown = self.kind_rows().into_iter().map(|row| row.kind);
                if was.is_object()
                    && rows(&was["models"]).is_empty()
                    && shown
                        .filter(|shown| shown["id"] == kind["id"])
                        .any(|shown| same_models(&shown, kind))
                {
                    next["models"] = json!([]);
                }
                (text(&kind["id"]), (!follows).then_some(next))
            }
            WorkKindsEvent::Remove(id) | WorkKindsEvent::UseSettings(id) => (id.clone(), None),
            WorkKindsEvent::Page(_) => return,
            WorkKindsEvent::Failed(error) => {
                self.after_kind = None;
                self.error = error.clone();
                cx.notify();
                return;
            }
        };
        if let Some(own) = self.draft["config"]["work"].as_array_mut() {
            let at = own.iter().position(|kind| kind["id"] == id.as_str());
            match (at, next) {
                (Some(at), Some(kind)) => own[at] = kind,
                (Some(at), None) => {
                    own.remove(at);
                }
                (None, Some(kind)) => own.push(kind),
                (None, None) => {}
            }
        }
        self.changed(cx);
    }
}

fn is_rules(list: &str) -> bool {
    list.ends_with("tandingRules")
}
/// The list of all the project's coordinators for this one's, and the other way around.
fn other_list(list: &str) -> &'static str {
    match list {
        "standingRules" => "sharedStandingRules",
        "sharedStandingRules" => "standingRules",
        "memory" => "sharedMemory",
        _ => "memory",
    }
}
/// Where the same one stands in another answer, where one that was just added has an id.
fn found_in(all: &[Value], row: &Value) -> Option<usize> {
    let new = row.is_object() && rule_key(row).is_none();
    let said = words_of(row);
    let added = || all.iter().position(|other| words_of(other) == said);
    place_of(all, row).or_else(|| new.then(added).flatten())
}
/// What a rule or a note says.
fn words_of(row: &Value) -> String {
    match row {
        Value::String(note) => note.clone(),
        rule => text(&rule["text"]),
    }
}
/// Where `row` stands in `all` now: a rule goes by its id once it has one.
fn place_of(all: &[Value], row: &Value) -> Option<usize> {
    match rule_key(row) {
        Some(key) => all.iter().position(|other| rule_key(other) == Some(key)),
        None => all.iter().position(|other| other == row),
    }
}
impl fields::SelectOwner for ControlPanel {
    fn select_fields(&mut self) -> &mut fields::FieldStates {
        &mut self.fields
    }
}
impl fields::HasMoreMenu for ControlPanel {
    fn open_more_menu(&mut self) -> &mut Option<fields::OpenMenu> {
        &mut self.menu
    }
}
impl ModalCornerClose for ControlPanel {
    const RESIZE_MIN: Option<(f32, f32)> = Some((470., 400.));
    /// It has its own X beside the ⋯.
    fn shows_corner_close(&self, _: &App) -> bool {
        false
    }
    fn keeps_open_on_click_away(&self, _: &Window, _: &App) -> bool {
        true
    }
    fn close_from_corner(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.leave(PanelAction::Close, cx)
    }
}

#[cfg(all(test, feature = "modal-demo-snapshot"))]
mod tests {
    use super::*;
    use gpui::TestAppContext;
    use std::cell::Cell;

    /// Stands in for `GhostexGpuiApp`, which owns the counter the panel reads.
    struct Owner {
        details_gen: u64,
    }

    /// Opens the panel the way the app does, inside its own update, and returns what the panel's
    /// first read saw. Without a snapshot it reads through `request`, with one through `refresh`.
    fn open_from_inside_an_update(cached: Option<Value>, cx: &mut TestAppContext) -> Option<u64> {
        cx.update(gpui_component::init);
        let owner = cx.new(|_| Owner { details_gen: 7 });
        let seen: Rc<Cell<Option<u64>>> = Rc::default();
        let hooks = ControlPanelCacheHooks {
            read_details_gen: {
                let (owner, seen) = (owner.clone(), seen.clone());
                Rc::new(move |cx| {
                    let details_gen = owner.read(cx).details_gen;
                    seen.set(Some(details_gen));
                    details_gen
                })
            },
            on_cache: Rc::new(|_, _, _, _| {}),
        };
        owner.update(cx, |_, cx| {
            cx.open_window(Default::default(), |window, cx| {
                cx.new(|cx| {
                    ControlPanel::new(
                        ModalPalette::resolve(false, None),
                        Rc::new(|_, _| {}),
                        None,
                        json!({ "projectId": "Ptest", "sessionId": "Gtest" }),
                        PanelHeading::default(),
                        None,
                        cached,
                        Some(hooks),
                        window,
                        cx,
                    )
                })
            })
            .expect("the panel's window");
        });
        // One step at a time: the read itself needs a gxserver, which a test does not have.
        while seen.get().is_none() && cx.executor().tick() {}
        seen.get()
    }

    #[gpui::test]
    fn the_first_open_reads_the_app_only_after_its_update(cx: &mut TestAppContext) {
        assert_eq!(open_from_inside_an_update(None, cx), Some(7));
    }

    #[gpui::test]
    fn a_second_open_reads_the_app_only_after_its_update(cx: &mut TestAppContext) {
        let snapshot = json!({ "draft": {}, "revision": "1", "stamp": "1" });
        assert_eq!(open_from_inside_an_update(Some(snapshot), cx), Some(7));
    }
    /// An open panel over `data`, which reaches no gxserver: what it asks for stays on its way.
    fn open(data: Value, cx: &mut TestAppContext) -> gpui::WindowHandle<ControlPanel> {
        cx.update(gpui_component::init);
        cx.update(|cx| {
            cx.open_window(Default::default(), |window, cx| {
                cx.new(|cx| {
                    ControlPanel::new(
                        ModalPalette::resolve(false, None),
                        Rc::new(|_, _| {}),
                        None,
                        json!({ "projectId": "Ptest", "sessionId": "Gtest" }),
                        PanelHeading::default(),
                        None,
                        Some(data),
                        None,
                        window,
                        cx,
                    )
                })
            })
            .expect("the panel's window")
        })
    }
    fn with_a_suggestion() -> Value {
        json!({
            "draft": { "goal": "Saved", "instructions": "", "config": {} },
            "revision": "r1",
            "stamp": "s1",
            "history": [],
            "profiles": { "Shop": { "extraRules": "Be kind" } },
            "pending": {
                "id": "p1",
                "revision": "r1",
                "draft": { "goal": "Saved", "instructions": "Suggested", "config": {} },
            },
        })
    }
    /// What gxserver answers to the save of a goal: the suggestion is on top of it.
    fn goal_saved() -> Value {
        json!({
            "draft": { "goal": "Typed", "instructions": "", "config": {} },
            "revision": "r2",
            "stamp": "s2",
            "history": [],
            "pending": {
                "id": "p1",
                "revision": "r2",
                "draft": { "goal": "Typed", "instructions": "Suggested", "config": {} },
            },
        })
    }

    #[gpui::test]
    fn words_that_were_refused_stay_when_a_suggestion_is_used(cx: &mut TestAppContext) {
        let window = open(with_a_suggestion(), cx);
        let test = |panel: &mut ControlPanel, _: &mut Window, cx: &mut Context<ControlPanel>| {
            panel.put_text("/goal", "Typed");
            panel.changed(cx);
            panel.refused("Too long".into(), cx);
            panel.use_suggestion(cx);
            // The words are on their way again, alone; the suggestion waits for them.
            assert!(panel.busy);
            assert!(panel.asks == [Ask::Take(Take::Suggestion(json!("p1")))]);
            assert_eq!(panel.draft["goal"], "Typed");
            assert_eq!(panel.draft["instructions"], "");
            panel.refused("Too long".into(), cx);
            assert!(panel.asks.is_empty() && !panel.busy);
            assert_eq!(panel.draft["goal"], "Typed");
            assert_eq!(panel.error, "Too long");
            assert!(panel.suggestion() && panel.unsaved());
        };
        window.update(cx, test).expect("the panel");
    }

    #[gpui::test]
    fn a_suggestion_used_during_a_save_comes_on_top_of_it(cx: &mut TestAppContext) {
        let window = open(with_a_suggestion(), cx);
        let test = |panel: &mut ControlPanel, _: &mut Window, cx: &mut Context<ControlPanel>| {
            panel.over = Over::Suggestion;
            panel.put_text("/goal", "Typed");
            panel.changed(cx);
            let (first, sent) = panel.save_request(None).expect("the save of the goal");
            assert!(first["proposalId"].is_null());
            panel.use_suggestion(cx);
            panel.saved(&sent, None, goal_saved(), cx);
            // Now it is on its way, as gxserver put it on top of the words.
            assert!(panel.busy && panel.asks.is_empty());
            let what = Take::Suggestion(json!("p1"));
            let (second, sent) = panel.save_request(Some(&what)).expect("the suggestion");
            assert_eq!(second["proposalId"], "p1");
            assert_eq!(second["revision"], "r2");
            assert_eq!(second["draft"]["goal"], "Typed");
            assert_eq!(second["draft"]["instructions"], "Suggested");
            // Typed while it is on its way: kept, and not sent as part of it.
            panel.put_text("/goal", "Typed again");
            assert!(
                panel
                    .save_request(Some(&what))
                    .is_some_and(|(_, now)| now == sent)
            );
            let mut answer = goal_saved();
            answer["draft"] = sent.clone();
            answer["revision"] = json!("r3");
            answer["pending"] = json!({});
            panel.saved(&sent, Some(&what), answer, cx);
            assert_eq!(panel.data["draft"], sent);
            assert_eq!(panel.draft["goal"], "Typed again");
            assert_eq!(panel.draft["instructions"], "Suggested");
            assert!(panel.over == Over::Nothing && !panel.suggestion());
        };
        window.update(cx, test).expect("the panel");
    }

    #[gpui::test]
    fn an_older_ghostex_gets_its_answer_to_the_suggestion_first(cx: &mut TestAppContext) {
        let mut data = with_a_suggestion();
        data["history"] = Value::Null;
        let window = open(data, cx);
        let test = |panel: &mut ControlPanel, _: &mut Window, cx: &mut Context<ControlPanel>| {
            panel.put_text("/goal", "Typed");
            panel.changed(cx);
            // Nothing is sent and nothing is lost, also when the user wants to leave.
            panel.leave(PanelAction::Close, cx);
            assert!(!panel.busy && panel.asks.is_empty() && panel.closing.is_none());
            assert!(panel.error.contains("suggestion first"));
            assert_eq!(panel.draft["goal"], "Typed");
            panel.use_suggestion(cx);
            assert!(panel.busy && panel.asks == [Ask::Save]);
            let what = Take::Suggestion(json!("p1"));
            let (first, sent) = panel.save_request(Some(&what)).expect("the suggestion");
            assert_eq!(first["draft"]["goal"], "Saved");
            let answer = json!({ "draft": sent, "revision": "r2", "stamp": "s2", "pending": {} });
            panel.saved(&sent, Some(&what), answer, cx);
            // Now the words, on top of what was suggested.
            assert!(panel.busy && panel.asks.is_empty());
            let (second, _) = panel.save_request(None).expect("the words");
            assert_eq!(second["draft"]["goal"], "Typed");
            assert_eq!(second["draft"]["instructions"], "Suggested");
        };
        window.update(cx, test).expect("the panel");
    }

    #[gpui::test]
    fn what_is_typed_in_a_rule_or_a_note_outlives_it(cx: &mut TestAppContext) {
        let rule = json!({ "id": "r1", "when": "before-done", "text": "Ask", "confirmed": true });
        let mut data = with_a_suggestion();
        data["pending"] = json!({});
        data["draft"]["memory"] = json!(["Mondays"]);
        data["draft"]["standingRules"] = json!([rule]);
        let window = open(data, cx);
        let test =
            |panel: &mut ControlPanel, window: &mut Window, cx: &mut Context<ControlPanel>| {
                let write = |panel: &mut ControlPanel,
                             list,
                             row: &Value,
                             words: &'static str,
                             window: &mut Window,
                             cx: &mut Context<ControlPanel>| {
                    panel.write_row(list, Some(row.clone()), window, cx);
                    let input = panel.edit.as_ref().expect("the box").input.clone();
                    input.update(cx, |input, cx| input.set_value(words, window, cx));
                };
                let comes = |panel: &mut ControlPanel, list: &str, all: Value, cx: &App| {
                    let mut latest = panel.data.clone();
                    latest["draft"][list] = all;
                    panel.take_latest(latest, cx);
                };
                // Gone elsewhere: the words stay as a new note once the user says so.
                write(panel, "memory", &json!("Mondays"), "Tuesdays", window, cx);
                comes(panel, "memory", json!(["Fridays"]), cx);
                let edit = panel.edit.as_ref().expect("still there");
                assert!(edit.changed && edit.was.is_none());
                // Leaving the box, the page or the panel decides nothing, and neither does another
                // row.
                panel.finish_row(false, cx);
                panel.go(PanelPage::Models, cx);
                panel.write_row("memory", None, window, cx);
                panel.leave(PanelAction::Close, cx);
                assert!(panel.page == PanelPage::Memory && panel.error.contains("Memory first"));
                panel.put_back(cx);
                assert!(panel.undecided() && !panel.unsaved() && panel.closing.is_none());
                panel.keep_mine(cx);
                assert_eq!(panel.draft["memory"], json!(["Fridays", "Tuesdays"]));
                assert!(panel.busy && panel.edit.is_none());

                // A rule that says something else now, and then is gone: it keeps its time.
                write(panel, "standingRules", &rule, "Ask twice", window, cx);
                let mut other = rule.clone();
                other["text"] = json!("Never ask");
                comes(panel, "standingRules", json!([other]), cx);
                let edit = panel.edit.as_ref().expect("still there");
                assert!(edit.changed && edit.was == Some(other));
                comes(panel, "standingRules", json!([]), cx);
                panel.go(PanelPage::Models, cx);
                assert_eq!(panel.draft["standingRules"], json!([]));
                panel.keep_mine(cx);
                let now = &panel.draft["standingRules"][0];
                assert_eq!(
                    (&now["text"], &now["when"]),
                    (&json!("Ask twice"), &rule["when"])
                );

                // Another rule with the same words is another rule.
                let mut same = rule.clone();
                same["id"] = json!("r7");
                comes(panel, "standingRules", json!([rule]), cx);
                write(panel, "standingRules", &rule, "Ask twice", window, cx);
                comes(panel, "standingRules", json!([same]), cx);
                assert!(panel.undecided());
                assert!(panel.edit.as_ref().is_some_and(|edit| edit.was.is_none()));
                panel.drop_typed();

                // Only open, or removed by the user: nothing to ask about.
                panel.write_row("memory", Some(json!("Fridays")), window, cx);
                comes(panel, "memory", json!([]), cx);
                assert!(panel.edit.is_none());
                write(panel, "memory", &json!("Tuesdays"), "Sundays", window, cx);
                panel.put_row("memory", &json!("Tuesdays"), None, cx);
                assert!(panel.edit.is_none() && panel.draft["memory"] == json!([]));
            };
        window.update(cx, test).expect("the panel");
    }

    #[gpui::test]
    fn a_rule_changed_elsewhere_just_before_it_is_saved_is_the_users_to_decide(
        cx: &mut TestAppContext,
    ) {
        let rule = json!({ "id": "r1", "when": "always", "text": "Ask", "confirmed": true });
        let mut data = with_a_suggestion();
        data["pending"] = json!({});
        data["draft"]["memory"] = json!(["Mondays"]);
        data["draft"]["standingRules"] = json!([rule]);
        let window = open(data, cx);
        let test =
            |panel: &mut ControlPanel, window: &mut Window, cx: &mut Context<ControlPanel>| {
                panel.put_text("/goal", "Typed");
                for (list, was, words) in [
                    ("standingRules", rule.clone(), "Ask twice"),
                    ("memory", json!("Mondays"), "Tuesdays"),
                ] {
                    panel.write_row(list, Some(was), window, cx);
                    let input = panel.edit.as_ref().expect("the box").input.clone();
                    input.update(cx, |input, cx| input.set_value(words, window, cx));
                }
                panel.leave(PanelAction::Close, cx);
                assert!(panel.busy && panel.closing.is_some());
                let (first, _) = panel.save_request(None).expect("all of it");
                assert_eq!(first["draft"]["standingRules"][0]["text"], "Ask twice");
                // It was refused: another device had changed both a moment before.
                let mut latest = panel.data.clone();
                latest["revision"] = json!("r2");
                latest["draft"]["standingRules"][0]["text"] = json!("Never ask");
                latest["draft"]["memory"] = json!([]);
                let there = latest["draft"].clone();
                panel.take_latest(latest, cx);
                assert!(panel.undecided() && panel.error.contains("Memory first"));
                // The rest goes on, without them.
                let (second, sent) = panel.save_request(None).expect("the goal");
                assert_eq!(second["draft"]["goal"], "Typed");
                for list in ["standingRules", "memory"] {
                    assert_eq!(second["draft"][list], there[list]);
                }
                let answer = json!({ "draft": sent, "revision": "r3", "stamp": "s3" });
                panel.asks.clear();
                panel.saved(&sent, None, answer, cx);
                assert!(panel.closing.is_none() && panel.page == PanelPage::Memory);
                assert!(panel.error.contains("Memory first") && !panel.unsaved());

                // One after the other.
                panel.show_changed_row(window, cx);
                let edit = panel.edit.as_ref().expect("the rule");
                assert!(edit.changed && edit.was == Some(there["standingRules"][0].clone()));
                assert_eq!(edit.input.read(cx).value().as_ref(), "Ask twice");
                panel.keep_mine(cx);
                assert_eq!(panel.draft["standingRules"][0]["text"], "Ask twice");
                assert!(panel.undecided());
                panel.show_changed_row(window, cx);
                let edit = panel.edit.as_ref().expect("the note");
                assert!(edit.changed && edit.was.is_none());
                panel.drop_typed();
                assert!(!panel.undecided() && panel.draft["memory"] == json!([]));
            };
        window.update(cx, test).expect("the panel");
    }

    #[gpui::test]
    fn removing_or_moving_a_rule_changed_elsewhere_just_before_leaves_the_newer_one(
        cx: &mut TestAppContext,
    ) {
        let rule = json!({ "id": "r1", "when": "always", "text": "Ask first", "confirmed": true });
        let acts = ["remove", "move", "type, then move"];
        let elsewhere = [("text", "Never ask"), ("when", "after-approval")];
        for (act, (key, value)) in acts.iter().flat_map(|act| elsewhere.map(|it| (*act, it))) {
            let mut data = with_a_suggestion();
            data["pending"] = json!({});
            data["draft"]["standingRules"] = json!([rule]);
            data["draft"]["sharedStandingRules"] = json!([]);
            let window = open(data, cx);
            let rule = rule.clone();
            let test = move |panel: &mut ControlPanel,
                             window: &mut Window,
                             cx: &mut Context<ControlPanel>| {
                panel.put_text("/goal", "Typed");
                match act {
                    "remove" => panel.put_row("standingRules", &rule, None, cx),
                    "move" => panel.move_row("standingRules", &rule, cx),
                    _ => {
                        panel.write_row("standingRules", Some(rule.clone()), window, cx);
                        let input = panel.edit.as_ref().expect("the box").input.clone();
                        input.update(cx, |input, cx| input.set_value("Ask twice", window, cx));
                        panel.move_row("standingRules", &rule, cx);
                    }
                }
                panel.leave(PanelAction::Close, cx);
                let (first, _) = panel.save_request(None).expect("all of it");
                assert_eq!(first["draft"]["standingRules"], json!([]), "{act}");
                let mut latest = panel.data.clone();
                latest["revision"] = json!("r2");
                latest["draft"]["standingRules"][0][key] = json!(value);
                let there = latest["draft"].clone();
                panel.take_latest(latest, cx);
                let (second, sent) = panel.save_request(None).expect("the goal");
                assert_eq!(second["draft"]["goal"], "Typed", "{act}");
                for list in ["standingRules", "sharedStandingRules"] {
                    assert_eq!(second["draft"][list], there[list], "{act}");
                }
                panel.asks.clear();
                let answer = json!({ "draft": sent, "revision": "r3", "stamp": "s3" });
                panel.saved(&sent, None, answer, cx);
                // It stays open and says so.
                assert!(
                    panel.closing.is_none() && panel.page == PanelPage::Memory,
                    "{act}"
                );
                assert!(!panel.unsaved(), "{act}");
                if act == "type, then move" {
                    panel.show_changed_row(window, cx);
                    let edit = panel.edit.as_ref().expect("what was typed");
                    assert!(edit.changed && edit.list == "standingRules");
                    assert_eq!(edit.input.read(cx).value().as_ref(), "Ask twice");
                    panel.leave(PanelAction::Close, cx);
                    assert!(panel.undecided() && panel.closing.is_none() && !panel.unsaved());
                    panel.keep_mine(cx);
                    let mut both = there["standingRules"][0].clone();
                    both["text"] = json!("Ask twice");
                    assert_eq!(panel.draft["standingRules"], json!([both]));
                    assert_eq!(panel.draft["sharedStandingRules"], json!([]));
                } else {
                    assert!(panel.error == CHANGED && !panel.undecided(), "{act}");
                    // Once more, and it is done.
                    let now = there["standingRules"][0].clone();
                    panel.put_row("standingRules", &now, None, cx);
                    assert!(panel.error.is_empty() && panel.draft["standingRules"] == json!([]));
                }
            };
            window.update(cx, test).expect("the panel");
        }
    }

    #[gpui::test]
    fn it_leaves_once_the_open_kind_of_work_has_its_model(cx: &mut TestAppContext) {
        let window = open(goal_saved(), cx);
        for fails in [true, false] {
            let waits =
                |panel: &mut ControlPanel, _: &mut Window, cx: &mut Context<ControlPanel>| {
                    panel.put_text("/goal", "Typed more");
                    panel.after_kind = Some(PanelAction::Close);
                    panel.kinds.update(cx, |_, cx| {
                        if fails {
                            cx.emit(WorkKindsEvent::Failed("No such model".into()));
                        }
                        cx.notify();
                    });
                };
            window.update(cx, waits).expect("the panel");
            let test = |panel: &mut ControlPanel, _: &mut Window, _: &mut Context<ControlPanel>| {
                assert!(panel.after_kind.is_none());
                assert_eq!(panel.closing.is_some(), !fails);
            };
            window.update(cx, test).expect("the panel");
        }
    }

    #[gpui::test]
    fn what_is_typed_while_it_closes_is_saved_too(cx: &mut TestAppContext) {
        let mut data = with_a_suggestion();
        data["pending"] = json!({});
        let window = open(data, cx);
        let test = |panel: &mut ControlPanel, _: &mut Window, cx: &mut Context<ControlPanel>| {
            panel.put_text("/goal", "Typed");
            panel.leave(PanelAction::Close, cx);
            let (_, sent) = panel.save_request(None).expect("the goal");
            panel.put_text("/goal", "Typed more");
            panel.asks.clear();
            let answer = json!({ "draft": sent, "revision": "r2", "stamp": "s2" });
            panel.saved(&sent, None, answer, cx);
            assert!(panel.busy && panel.closing.is_some() && panel.unsaved());
            let (_, sent) = panel.save_request(None).expect("the rest");
            assert_eq!(sent["goal"], "Typed more");
        };
        window.update(cx, test).expect("the panel");
    }

    #[test]
    fn the_models_of_a_kind_of_work_are_one_choice() {
        let of = |first: &str, most_left: bool| {
            let models: Vec<Value> = [first, "b", "c", "d", "e", "f"]
                .iter()
                .map(|model| json!({ "agent": "claude", "model": model, "effort": "" }))
                .collect();
            json!({ "config": { "work": [{ "id": "hard", "models": models, "mostLeft": most_left }] } })
        };
        let both = rebase(&of("a", false), &of("mine", false), &of("theirs", true));
        assert_eq!(both, of("mine", true));
        let theirs = rebase(&of("a", false), &of("a", true), &of("theirs", false));
        assert_eq!(theirs, of("theirs", true));
    }

    #[gpui::test]
    fn an_own_kind_without_models_follows_the_focused_work(cx: &mut TestAppContext) {
        let model = |id: &str| json!({ "agent": "claude", "model": id, "effort": "" });
        let mut data = with_a_suggestion();
        data["pending"] = json!({});
        data["shared"] = json!({ "allKinds": [
            { "id": "large", "name": "", "when": "", "models": [model("large")] },
            { "id": "hard", "name": "", "when": "", "models": [model("focused"), model("next")] },
        ] });
        // As a case from before kinds of work comes over.
        let case =
            json!({ "id": "case-1", "name": "Shop texts", "when": "", "models": [], "only": true });
        data["draft"]["config"]["work"] = json!([case]);
        let window = open(data, cx);
        let test = |panel: &mut ControlPanel, _: &mut Window, cx: &mut Context<ControlPanel>| {
            let shown = |panel: &ControlPanel| {
                let row = panel.kind_rows().into_iter().find(|row| row.only);
                row.expect("the case").kind
            };
            let mut kind = shown(panel);
            assert_eq!(kind["models"], json!([model("focused"), model("next")]));
            let put = |panel: &mut ControlPanel, kind: &Value, cx: &mut Context<ControlPanel>| {
                let kind = kind.clone();
                panel.change_kinds(&WorkKindsEvent::Put { kind, work: None }, cx);
            };
            kind["when"] = json!("Texts of the shop");
            put(panel, &kind, cx);
            let own = panel.draft["config"]["work"][0].clone();
            assert!(own["when"] == kind["when"] && own["models"] == json!([]));
            kind["models"] = json!([model("next")]);
            put(panel, &kind, cx);
            assert_eq!(panel.draft["config"]["work"][0]["models"], kind["models"]);
        };
        window.update(cx, test).expect("the panel");
    }

    #[test]
    fn a_yes_is_for_the_words_it_was_given_to() {
        let rule = |text: &str, confirmed: bool| json!([{ "id": "r1", "when": "always", "text": text, "confirmed": confirmed }]);
        let was = rule("Ask", false);
        let yes = rule("Ask", true);
        assert_eq!(rebase(&was, &yes, &was), yes);
        let other = rule("Never ask", false);
        assert_eq!(rebase(&was, &yes, &other), other);
    }

    #[gpui::test]
    fn what_is_typed_is_saved_before_the_system_closes_the_window(cx: &mut TestAppContext) {
        let window = open(with_a_suggestion(), cx);
        let typed = |panel: &mut ControlPanel, _: &mut Window, _: &mut Context<ControlPanel>| {
            panel.put_text("/goal", "Typed");
        };
        window.update(cx, typed).expect("the panel");
        let closes = gpui::VisualTestContext::from_window(window.into(), cx).simulate_close();
        assert!(!closes, "the panel closes itself once it is saved");
        let test = |panel: &mut ControlPanel, _: &mut Window, _: &mut Context<ControlPanel>| {
            assert!(panel.busy && matches!(panel.closing, Some(PanelAction::Close)));
        };
        window.update(cx, test).expect("the panel");
    }

    #[gpui::test]
    fn a_profile_loaded_during_a_save_is_one_change_of_its_own(cx: &mut TestAppContext) {
        let window = open(with_a_suggestion(), cx);
        let test = |panel: &mut ControlPanel, _: &mut Window, cx: &mut Context<ControlPanel>| {
            panel.put_text("/goal", "Typed");
            panel.changed(cx);
            let (first, sent) = panel.save_request(None).expect("the save of the goal");
            panel.load_profile("Shop", cx);
            assert!(first["together"].is_null() && first["draft"]["config"] == json!({}));
            panel.saved(&sent, None, goal_saved(), cx);
            let what = Take::Profile("Shop".into());
            let (second, _) = panel.save_request(Some(&what)).expect("the profile");
            assert_eq!(second["together"], "profile");
            assert_eq!(second["draft"]["goal"], "Typed");
            assert_eq!(second["draft"]["config"]["extraRules"], "Be kind");
            // Refused, nothing of it is left behind.
            panel.refused("No".into(), cx);
            assert!(!panel.unsaved());
        };
        window.update(cx, test).expect("the panel");
    }
}
