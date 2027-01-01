//! A single, revision-checked editor for a draft or running coordinator.
use super::native_modal_kit::*;
use super::settings_modal::{
    catalog::SettingOption,
    fields::{self, ButtonVariant, RowSpec, model_picker::PickerHost, row::Here},
    page::CONTENT_GUTTER,
    palette::SettingsPalette,
    rail, shell,
};
use super::work_kinds::{
    CARRY_ON, CLOSE_FINISHED, CONTINUE_WORKERS, KindRow, LOW_USAGE, RULES, SWITCH_TO, WorkKinds,
    WorkKindsEvent, WorkKindsLook, agent_name, computer_options, kinds_of, low_usage_words,
    names_several, pick_label, same_kind,
};
use crate::app::{gx_store::gx_rpc, model::GpuiRemoteGxserverRequestTarget};
use ghostex_gx_chat_core::transcript::line_breaks::user_line_breaks;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, StatefulInteractiveElement as _, Styled as _,
    Subscription, Window, div, px,
};
use gpui::{KeyDownEvent, ScrollHandle};
use gpui_component::{
    h_flex,
    input::{InputEvent, TextareaState},
    v_flex,
};
use serde_json::{Value, json};
use std::{collections::HashMap, rc::Rc};
/// A text box grows up to this many lines, then it scrolls.
const BOX_LINES: usize = 9;
const TABS: [&str; 8] = [
    "Thread models",
    "Goal & instructions",
    "Memory",
    "Playbook",
    "First message",
    "Worker prompt",
    "Tools & checks",
    "Preview",
];
const CHECKS: [(&str, &str); 7] = [
    ("workItems", "Work items"),
    ("inboxAndPages", "Inbox and Live pages"),
    ("autoHeal", "Automatic recovery"),
    ("reminders", "Follow-up reminders"),
    ("replyLengthCheck", "Check reply length"),
    ("blockSubagents", "Keep work in Ghostex threads"),
    ("stepLines", "Updates in the chat"),
];
pub(crate) enum PanelAction {
    Close,
    Launch(Value),
    Ask(String),
}
type Host = Rc<dyn Fn(PanelAction, &mut App)>;
type Choices = Vec<(String, String)>;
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
fn effective<'a>(c: &'a Value, d: &'a Value, k: &str) -> &'a Value {
    if c[k].is_null() || k == "mode" && c[k] == "" {
        &d[k]
    } else {
        &c[k]
    }
}
fn summary(v: &Value) -> String {
    match v {
        Value::Null => "Inherit".into(),
        Value::String(s) if s.is_empty() => "Default".into(),
        Value::String(s) => s.clone(),
        Value::Bool(b) => {
            if *b {
                "On".into()
            } else {
                "Off".into()
            }
        }
        _ => v.to_string(),
    }
}
const STANDING_TRIGGERS: [(&str, &str); 6] = [
    ("always", "Always"),
    ("after-merge", "After merge to main"),
    ("after-done", "After any task finishes"),
    ("after-approval", "After your approval"),
    ("before-done", "Before marking done"),
    ("when-unowned", "When a task sits unowned"),
];

fn trigger_label(raw: &str) -> &'static str {
    STANDING_TRIGGERS
        .iter()
        .find(|(k, _)| *k == raw)
        .map(|(_, label)| *label)
        .unwrap_or("Always")
}

fn next_trigger(raw: &str) -> &'static str {
    let idx = STANDING_TRIGGERS
        .iter()
        .position(|(k, _)| *k == raw)
        .unwrap_or(0);
    STANDING_TRIGGERS[(idx + 1) % STANDING_TRIGGERS.len()].0
}

fn changes(path: &str, a: &Value, b: &Value, out: &mut Vec<(String, String, String)>) {
    if a == b {
        return;
    }
    if a.is_object() && b.is_object() {
        let mut keys = std::collections::BTreeSet::new();
        for v in [a, b] {
            keys.extend(v.as_object().unwrap().keys())
        }
        for k in keys {
            changes(&format!("{path}  {k}"), &a[k], &b[k], out)
        }
    } else if a.is_array() || b.is_array() {
        for i in 0..rows(a).len().max(rows(b).len()) {
            changes(&format!("{path} #{}", i + 1), &a[i], &b[i], out)
        }
    } else if a.is_object() || b.is_object() {
        changes(
            path,
            &if a.is_object() { a.clone() } else { json!({}) },
            &if b.is_object() { b.clone() } else { json!({}) },
            out,
        )
    } else {
        let trimmed = path.trim();
        if trimmed.contains("sharedStandingRules") || trimmed.contains("standingRules") {
            if trimmed.ends_with("  id")
                || trimmed.ends_with("  confirmTag")
                || trimmed.ends_with("  confirmSessionId")
                || trimmed.ends_with("  createdAt")
                || trimmed.ends_with("  confirmedAt")
            {
                return;
            }
            let prefix_label = if trimmed.contains("sharedStandingRules") {
                "Shared standing rule"
            } else {
                "Standing rule"
            };
            let source_key = if trimmed.contains("sharedStandingRules") {
                "sharedStandingRules"
            } else {
                "standingRules"
            };
            if trimmed.ends_with("  confirmed") {
                if !a.is_boolean() || !b.is_boolean() {
                    return;
                }
                let fmt_status = |v: &Value| {
                    if v == &Value::Bool(true) {
                        "Active".to_string()
                    } else {
                        "Pending confirm".to_string()
                    }
                };
                let label = trimmed
                    .replace(source_key, prefix_label)
                    .replace("  confirmed", " · Status");
                out.push((label, fmt_status(a), fmt_status(b)));
                return;
            }
            let fmt = |v: &Value| {
                if v.is_null() {
                    "None".to_string()
                } else if trimmed.ends_with("  when") {
                    trigger_label(v.as_str().unwrap_or("always")).to_string()
                } else {
                    summary(v)
                }
            };
            let label = trimmed
                .replace(source_key, prefix_label)
                .replace("  when", " · Trigger")
                .replace("  text", " · Rule");
            out.push((label, fmt(a), fmt(b)));
            return;
        }
        if trimmed.contains("sharedMemory") {
            let label = trimmed.replace("sharedMemory", "Shared project memory");
            out.push((label, summary(a), summary(b)));
            return;
        }
        let key = trimmed.trim_start_matches("config  ");
        out.push((key.to_string(), summary(a), summary(b)))
    }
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
    {
        let kept = mine
            .iter()
            .filter(|item| {
                latest.contains(item) || !was.contains(item) || same_rule(latest, item).is_some()
            })
            .map(
                |item| match (same_rule(was, item), same_rule(latest, item)) {
                    (Some(was), Some(latest)) => rebase(was, item, latest),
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

/// Writes the rows a `config` has nothing for down as such. gxserver leaves them out, and reads a
/// missing `work` as an app that doesn't know it.
fn with_own_rows(config: &mut Value) {
    let Some(config) = config.as_object_mut() else {
        return;
    };
    for key in OWN_ROWS {
        config.entry(key).or_insert(match key {
            "work" => json!([]),
            "lowUsage" => json!({ "carryOn": null, "choice": null, "otherAgent": null }),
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

/// What changes in the rows Settings has too, each as its row says it.
fn own_row_changes(
    a: &Value,
    b: &Value,
    agents: &Value,
    computers: &Value,
    out: &mut Vec<(String, String, String)>,
) {
    let (said, settings) = (
        |words: &str| ghostex_i18n::tr(words).to_string(),
        || ghostex_i18n::tr("As in Settings").to_string(),
    );
    let ids =
        |c: &Value| -> Vec<String> { rows(&c["work"]).iter().map(|k| text(&k["id"])).collect() };
    let mut kinds = ids(a);
    kinds.extend(ids(b).into_iter().filter(|id| !ids(a).contains(id)));
    for id in kinds {
        let of = |c: &Value| pick(&c["work"], "id", &json!(id));
        let (before, after) = (of(a), of(b));
        if before == after {
            continue;
        }
        let known = if after.is_null() { &before } else { &after };
        let only = known["only"] == true;
        let describe = |kind: &Value| {
            if kind.is_null() {
                return if only { said("None") } else { settings() };
            }
            if kind["unused"] == true {
                return said("Not used here");
            }
            let mut parts: Vec<String> = rows(&kind["models"]).iter().map(pick_label).collect();
            if only {
                parts.insert(0, text(&kind["name"]));
            }
            parts.push(text(&kind["when"]));
            if kind["otherProvider"] == true {
                parts.push(said("Another provider than the work"));
            }
            if kind["mostLeft"] == true {
                parts.push(said("Most left to use first"));
            }
            parts.push(match text(&kind["computer"]).as_str() {
                "auto" => said("Any free computer"),
                "main" => said("Main computer"),
                "" => String::new(),
                id => text(&pick(computers, "serverId", &json!(id))["name"]),
            });
            parts.retain(|part| !part.is_empty());
            parts.join("  ·  ")
        };
        out.push((text(&known["name"]), describe(&before), describe(&after)));
    }
    let switch = |v: &Value| match v.as_bool() {
        Some(_) => said(&summary(v)),
        None => settings(),
    };
    let chosen = |choices: &[(&str, &str)], v: &Value| {
        choices
            .iter()
            .find(|(value, _)| v == value)
            .map_or_else(settings, |(_, label)| said(label))
    };
    let agent = |v: &Value| match v.as_str() {
        Some(_) => agent_name(&text(&pick(agents, "agentId", v)["name"])).to_string(),
        None => settings(),
    };
    let low = |key: &str| (a["lowUsage"][key].clone(), b["lowUsage"][key].clone());
    let (before, after) = low("carryOn");
    let mut more = vec![(said(CARRY_ON.0), switch(&before), switch(&after))];
    let (before, after) = low("choice");
    let choices = (chosen(&LOW_USAGE, &before), chosen(&LOW_USAGE, &after));
    more.push((said("When an agent runs low"), choices.0, choices.1));
    let (before, after) = low("otherAgent");
    more.push((said(SWITCH_TO.0), agent(&before), agent(&after)));
    let mut ids = std::collections::BTreeSet::new();
    for c in [a, b] {
        ids.extend(
            c["computerRules"]
                .as_object()
                .into_iter()
                .flatten()
                .map(|(id, _)| id),
        );
    }
    for id in ids {
        let (before, after) = (&a["computerRules"][id], &b["computerRules"][id]);
        let known = if after.is_null() { before } else { after };
        more.push((
            text(&known["name"]),
            chosen(&RULES, &before["rule"]),
            chosen(&RULES, &after["rule"]),
        ));
    }
    for (key, (label, _)) in [
        ("continueWorkers", CONTINUE_WORKERS),
        ("closeFinished", CLOSE_FINISHED),
    ] {
        more.push((said(label), switch(&a[key]), switch(&b[key])));
    }
    out.extend(
        more.into_iter()
            .filter(|(_, before, after)| before != after),
    );
}

/// "24 Dec, 2:05 PM" on this computer's clock.
fn change_time(at: &Value) -> String {
    chrono::DateTime::parse_from_rfc3339(at.as_str().unwrap_or_default())
        .map(|at| {
            crate::app::helpers::clock::moment(&at.with_timezone(&chrono::Local), "%-d %b, {time}")
        })
        .unwrap_or_default()
}

fn within_a_day(at: &Value) -> bool {
    chrono::DateTime::parse_from_rfc3339(at.as_str().unwrap_or_default())
        .is_ok_and(|at| chrono::Utc::now().signed_duration_since(at).num_hours() < 24)
}

fn change_title(change: &Value) -> String {
    let state = if change["isOn"] == true { "on" } else { "off" };
    format!("{} turned {state}", text(&change["label"]))
}

fn change_detail(change: &Value) -> String {
    let who = |by: &Value| {
        if by == "you" {
            "you"
        } else {
            "this coordinator"
        }
    };
    let mut detail = format!("By {} · {}", who(&change["by"]), change_time(&change["at"]));
    if change["undoneAt"] != "" {
        detail.push_str(&format!(
            " · Undone by {} · {}",
            who(&change["undoneBy"]),
            change_time(&change["undoneAt"])
        ));
    }
    detail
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
    initial: Option<Value>,
    focus: FocusHandle,
    groups: ScrollHandle,
    pages: ScrollHandle,
    scroll: ScrollHandle,
    last_page: [usize; 3],
    stacked: bool,
    data: Value,
    draft: Value,
    tab: usize,
    /// The Thread models rows (work_kinds.rs).
    kinds: Entity<WorkKinds>,
    screen: &'static str,
    busy: bool,
    pending_refresh: bool,
    loading_visible: bool,
    loading_timer_gen: u64,
    error: String,
    proposal: bool,
    aux: Value,
    inputs: HashMap<String, Entity<TextareaState>>,
    subscriptions: Vec<Subscription>,
    fields: fields::FieldStates,
}
impl ControlPanel {
    pub(crate) fn new(
        p: ModalPalette,
        host: Host,
        remote: Option<GpuiRemoteGxserverRequestTarget>,
        ids: Value,
        initial: Option<Value>,
        cached: Option<Value>,
        cache_hooks: Option<ControlPanelCacheHooks>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let has_cache = cached.as_ref().is_some_and(Value::is_object);
        let mut data = cached.filter(Value::is_object).unwrap_or(Value::Null);
        if has_cache && let Some(d) = &initial {
            data["draft"] = d.clone();
        }
        let data = with_all_own_rows(data);
        let on = PickerHost::Window(remote.clone());
        let kinds = cx.new(|cx| WorkKinds::new(on, true, cx));
        cx.observe(&kinds, |_, _, cx| cx.notify()).detach();
        cx.subscribe(&kinds, |this: &mut Self, _, event, cx| {
            this.change_kinds(event, cx)
        })
        .detach();
        let draft = if has_cache {
            data["draft"].clone()
        } else {
            Value::Null
        };
        let mut this = Self {
            p: SettingsPalette::resolve(&p),
            host,
            cache_hooks,
            remote,
            ids,
            initial,
            focus,
            groups: ScrollHandle::new(),
            pages: ScrollHandle::new(),
            scroll: ScrollHandle::new(),
            last_page: [0, 3, 6],
            stacked: false,
            data,
            draft,
            tab: 0,
            kinds,
            screen: "",
            busy: false,
            pending_refresh: false,
            loading_visible: false,
            loading_timer_gen: 0,
            error: String::new(),
            proposal: false,
            aux: json!({"name":"","section":"","test":"","preview":"Coordinator"}),
            inputs: HashMap::new(),
            subscriptions: vec![],
            fields: fields::FieldStates::default(),
        };
        if has_cache {
            // Cached data renders immediately on frame 0; refresh quietly in the background while
            // preserving any edits the user makes before the answer arrives.
            this.refresh(cx);
        } else {
            this.schedule_loading_indicator(cx);
            this.request("read", cx);
        }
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
    /// Shows what the coordinator (or another device) changes while the panel is open. The user's
    /// unsaved edits stay (`rebase`).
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
                let Ok(now) =
                    gx_rpc(remote.clone(), "/api/coordinatorControlPanel", ask.clone()).await
                else {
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
    fn missing_revision(&self) -> bool {
        !self.fresh()
            && self.data["revision"]
                .as_str()
                .is_none_or(|rev| rev.trim().is_empty())
    }
    /// Reads the panel again and keeps the user's unsaved edits.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.missing_revision() {
            self.error.clear();
        }
        let remote = self.remote.clone();
        let mut ask = self.ids.clone();
        ask["op"] = json!("read");
        ask["room"] = json!(true);
        let seen = self.data["stamp"].clone();
        let read_details_gen = self.read_details_gen();
        cx.spawn(async move |view, cx| {
            let started_details_gen = read_details_gen.map(|read| cx.update(|cx| read(cx)));
            let answer = gx_rpc(remote, "/api/coordinatorControlPanel", ask).await;
            let _ = view.update(cx, |this, cx| {
                // If another user request (e.g. Preview) is in flight, defer a fresh read until
                // it finishes so a cleared revision/stamp is never left stranded.
                if this.busy {
                    this.pending_refresh = true;
                    return;
                }
                if this.data["stamp"] != seen {
                    return;
                }
                match answer {
                    Ok(latest) => {
                        this.pending_refresh = false;
                        this.error.clear();
                        if let Some(hooks) = &this.cache_hooks {
                            (hooks.on_cache)(latest.clone(), false, started_details_gen, cx);
                        }
                        let mut latest = latest;
                        if this.fresh()
                            && let Some(d) = &this.initial
                        {
                            latest["draft"] = d.clone();
                        }
                        this.take_latest(latest);
                        cx.notify();
                    }
                    Err(e) => {
                        // When cached data lacks a revision to save against, expose the refresh
                        // failure so the user gets a draft-preserving Try again control.
                        if this.missing_revision() {
                            this.error = e.message;
                            cx.notify();
                        }
                    }
                }
            });
        })
        .detach();
    }
    fn take_latest(&mut self, latest: Value) {
        let latest = with_all_own_rows(latest);
        let before = std::mem::take(&mut self.draft);
        let same_proposal = latest["pending"]["id"] == self.data["pending"]["id"];
        if self.proposal && !same_proposal {
            // The proposal under review was applied, dismissed or no longer needed.
            self.proposal = false;
            // What the user edited on top of it stays.
            self.draft = rebase(&self.data["pending"]["draft"], &before, &latest["draft"]);
            self.go("");
        } else if self.proposal && before == self.data["pending"]["draft"] {
            self.draft = latest["pending"]["draft"].clone();
        } else {
            self.draft = rebase(&self.data["draft"], &before, &latest["draft"]);
        }
        // A text box keeps its own copy: drop the ones whose text just changed.
        let draft = &self.draft;
        self.inputs
            .retain(|path, _| path.starts_with('@') || before.pointer(path) == draft.pointer(path));
        self.data = latest;
    }
    fn fresh(&self) -> bool {
        self.ids["sessionId"] == ""
    }
    fn reset(&mut self) {
        self.inputs.clear();
        self.subscriptions.clear();
        self.fields.close_select();
        self.error.clear()
    }
    fn request(&mut self, op: &'static str, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if op == "save" && self.missing_revision() {
            return;
        }
        self.busy = true;
        self.error.clear();
        let mut q = self.ids.clone();
        q["op"] = json!(op);
        // Which models have no room now.
        q["room"] = json!(op == "read");
        q["revision"] = self.data["revision"].clone();
        q["proposalId"] = self.data["pending"]["id"].clone();
        q["draft"] = self.draft.clone();
        q["name"] = self.aux["name"].clone();
        q["number"] = self.aux["undo"].clone();
        if op == "read" && !self.data.is_object() {
            self.schedule_loading_indicator(cx);
        }
        let remote = self.remote.clone();
        let read_details_gen = self.read_details_gen();
        cx.spawn(async move |view, cx| {
            let started_details_gen = read_details_gen.map(|read| cx.update(|cx| read(cx)));
            let res = gx_rpc(remote, "/api/coordinatorControlPanel", q).await;
            let _ = view.update(cx, |this, cx| {
                this.busy = false;
                this.loading_visible = false;
                this.loading_timer_gen = this.loading_timer_gen.wrapping_add(1);
                let mut closing = false;
                let mut refresh_now = false;
                match res {
                    Err(e) => {
                        this.error = e.message;
                        this.scroll.set_offset(gpui::point(px(0.), px(0.)));
                    }
                    Ok(v) => match op {
                        "read" => {
                            this.pending_refresh = false;
                            if let Some(hooks) = &this.cache_hooks {
                                (hooks.on_cache)(v.clone(), false, started_details_gen, cx);
                            }
                            this.data = v;
                            if let Some(d) = &this.initial {
                                this.data["draft"] = d.clone()
                            }
                            this.data = with_all_own_rows(std::mem::take(&mut this.data));
                            this.draft = this.data["draft"].clone();
                            this.screen = "";
                            this.proposal = false;
                            this.reset()
                        }
                        "dismiss" => {
                            this.data["pending"] = json!({});
                            let has_stamp = v["stamp"].is_string();
                            if has_stamp {
                                this.data["stamp"] = v["stamp"].clone();
                            } else {
                                // Older server omitted `stamp`: keep existing stamp so `watch`
                                // keeps polling, and trigger an immediate refresh.
                                refresh_now = true;
                            }
                            if let Some(hooks) = &this.cache_hooks {
                                (hooks.on_cache)(this.data.clone(), false, started_details_gen, cx);
                            }
                            if this.proposal {
                                this.draft = this.data["draft"].clone();
                                this.proposal = false;
                            }
                            this.screen = "";
                            this.reset()
                        }
                        "saveProfile" => {
                            this.data["profiles"] = v["profiles"].clone();
                            this.data = with_all_own_rows(std::mem::take(&mut this.data));
                            if let Some(hooks) = &this.cache_hooks {
                                (hooks.on_cache)(this.data.clone(), false, started_details_gen, cx);
                            }
                            this.draft["config"]["profile"] = json!(text(&this.aux["name"]).trim());
                            this.screen = "";
                            this.reset()
                        }
                        "preview" => {
                            this.aux["guide"] = v["guide"].clone();
                            this.aux["worker"] = v["worker"].clone()
                        }
                        "undo" => refresh_now = true,
                        "validate" => {
                            closing = true;
                            (this.host)(PanelAction::Launch(v["draft"].clone()), cx)
                        }
                        _ => {
                            closing = true;
                            if op == "save" && this.data.is_object() {
                                this.data["pending"] = json!({});
                                // Only cache the saved snapshot when the server returns the
                                // canonical persisted draft + revision (including server-assigned
                                // standing rule IDs). Against an older server that omits `draft`,
                                // drop the cached entry so the next open loads canonical state
                                // instead of risking editing an un-ID'd standing rule.
                                if v["draft"].is_object() && v["revision"].is_string() {
                                    this.data["draft"] = v["draft"].clone();
                                    this.data["revision"] = v["revision"].clone();
                                    this.data["stamp"] = if v["stamp"].is_string() {
                                        v["stamp"].clone()
                                    } else {
                                        Value::Null
                                    };
                                    if let Some(hooks) = &this.cache_hooks {
                                        (hooks.on_cache)(this.data.clone(), true, None, cx);
                                    }
                                } else if let Some(hooks) = &this.cache_hooks {
                                    (hooks.on_cache)(Value::Null, true, None, cx);
                                }
                            }
                            (this.host)(PanelAction::Close, cx)
                        }
                    },
                }
                if !closing && (refresh_now || this.pending_refresh) {
                    this.pending_refresh = false;
                    this.refresh(cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    fn field(
        &mut self,
        path: &str,
        default: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if !self.inputs.contains_key(path) {
            let input = cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(2, BOX_LINES)
                    .default_value(default)
            });
            let key = path.to_string();
            self.subscriptions.push(cx.subscribe_in(
                &input,
                window,
                move |this, input, event: &InputEvent, _, cx| {
                    if matches!(event, InputEvent::Change) {
                        let value = json!(input.read(cx).value().to_string());
                        if let Some(k) = key.strip_prefix('@') {
                            this.aux[k] = value
                        } else if let Some(id) = key.strip_prefix("/config/sections/") {
                            this.draft["config"]["sections"][id] = value
                        } else if let Some(v) = this.draft.pointer_mut(&key) {
                            *v = value
                        }
                        cx.notify();
                    }
                },
            ));
            self.inputs.insert(path.into(), input);
        }
        fields::settings_textarea(
            &self.p,
            &self.inputs[path],
            64.,
            BOX_LINES,
            false,
            self.busy,
            window,
            cx,
        )
    }
    fn btn(
        &self,
        id: &'static str,
        label: &str,
        primary: bool,
        f: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.btn_disabled(id, label, primary, self.busy, f, cx)
    }
    fn btn_disabled(
        &self,
        id: &'static str,
        label: &str,
        primary: bool,
        disabled: bool,
        f: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // Intrinsic width even when this action sits in a stretched vertical stack.
        h_flex()
            .flex_shrink_0()
            .child(fields::settings_button(
                &self.p,
                id,
                label.to_string(),
                None,
                if primary {
                    ButtonVariant::Primary
                } else {
                    ButtonVariant::Outline
                },
                disabled,
                None,
                move |this, _, cx| {
                    f(this, cx);
                    cx.notify()
                },
                cx,
            ))
            .into_any_element()
    }
    fn go(&mut self, s: &'static str) {
        self.screen = s;
        self.scroll.set_offset(gpui::point(px(0.), px(0.)));
        self.reset()
    }
    fn note(&self, t: impl Into<String>) -> gpui::Div {
        div()
            .text_size(px(13.))
            .line_height(px(18.85))
            .text_color(hsla(self.p.muted))
            .child(t.into())
    }
    fn menu(
        &mut self,
        id: &'static str,
        items: Choices,
        value: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = self.p;
        let value = if items.iter().any(|item| item.0 == value) {
            value
        } else {
            format!("{value} · unavailable")
        };
        let options: Vec<_> = items
            .into_iter()
            .map(|(value, label)| SettingOption { value, label })
            .collect();
        fields::settings_select(
            self,
            &p,
            id,
            &options,
            &value,
            None,
            self.busy,
            None,
            move |this, v, _, cx| {
                match id {
                    "navigation" => {
                        if let Ok(index) = v.parse::<usize>() {
                            this.navigate(index, cx);
                        }
                        return;
                    }
                    "profile" if v == "@" => {}
                    k if CHECKS.iter().any(|p| p.0 == k) => {
                        this.draft["config"][k] = match v.as_str() {
                            "inherit" => Value::Null,
                            "on" => json!(true),
                            _ => json!(false),
                        }
                    }
                    "profile" => {
                        this.draft["config"] = this.data["profiles"][v].clone();
                        this.screen = ""
                    }
                    "section" | "test" | "preview" => this.aux[id] = json!(v),
                    "mode" => this.draft["config"]["mode"] = json!(v),
                    _ => {}
                }
                this.reset();
                cx.notify()
            },
            window,
            cx,
        )
    }
    fn option_row(
        &mut self,
        id: &'static str,
        label: &'static str,
        items: Choices,
        value: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let trigger = self.menu(id, items, value, w, cx);
        let control = div()
            .w_full()
            .min_w_0()
            .when(!self.stacked, |d| d.w(px(fields::CONTROL_LANE_WIDTH)))
            .child(trigger);
        fields::editor_row(
            &self.p,
            id,
            RowSpec::new(label).stacked(self.stacked),
            control.into_any_element(),
        )
    }

    /// Whether that computer's Ghostex has the rows of Settings here.
    fn follows_settings(&self) -> bool {
        self.data["shared"]["allKinds"].is_array()
    }

    /// Settings' kinds of work as this coordinator uses them, and those it has beside them.
    fn kind_rows(&self) -> Vec<KindRow> {
        let own = rows(&self.draft["config"]["work"]);
        let mut all: Vec<KindRow> = kinds_of(&self.data["shared"])
            .into_iter()
            .map(|base| {
                let instead = own
                    .iter()
                    .find(|kind| kind["id"] == base["id"] && kind["only"] != true);
                let Some(instead) = instead else {
                    return KindRow {
                        kind: base,
                        ..KindRow::default()
                    };
                };
                let mut kind = instead.clone();
                kind["name"] = base["name"].clone();
                if rows(&kind["models"]).is_empty() {
                    kind["models"] = base["models"].clone();
                }
                KindRow {
                    changed: !same_kind(&kind, &base),
                    kind,
                    only: false,
                }
            })
            .collect();
        all.extend(
            own.iter()
                .filter(|kind| kind["only"] == true)
                .map(|kind| KindRow {
                    kind: kind.clone(),
                    only: true,
                    changed: false,
                }),
        );
        all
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
                (text(&kind["id"]), (!follows).then(|| kind.clone()))
            }
            WorkKindsEvent::Remove(id) | WorkKindsEvent::UseSettings(id) => (id.clone(), None),
            WorkKindsEvent::Page(_) => return,
            WorkKindsEvent::Failed(error) => {
                self.error = error.clone();
                cx.notify();
                return;
            }
        };
        self.error.clear();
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
        cx.notify();
    }

    /// "Changed here" with its way back, for a row whose own value is at `path` of the draft.
    fn changed_here(&self, path: &str, cx: &mut Context<Self>) -> Option<Here> {
        self.draft
            .pointer(path)
            .filter(|own| !own.is_null())
            .map(|_| {
                let path = path.to_string();
                Here::Changed(bind_press(cx, move |this: &mut Self, _, cx| {
                    this.put_own(&path, Value::Null, &Value::Null, cx)
                }))
            })
    }

    /// Sets a row's own value at `path` of the draft; the same as Settings' `base` is none.
    fn put_own(&mut self, path: &str, value: Value, base: &Value, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let value = if value == *base { Value::Null } else { value };
        if let Some(own) = self.draft.pointer_mut(path) {
            *own = value;
        }
        self.reset();
        cx.notify();
    }

    fn own_switch(
        &mut self,
        id: &'static str,
        (label, description): (&'static str, &'static str),
        path: &'static str,
        base: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = self.p;
        let on = self
            .draft
            .pointer(path)
            .and_then(Value::as_bool)
            .unwrap_or(base);
        let control = fields::switch_control(
            &p,
            format!("{id}-switch"),
            label,
            on,
            self.busy,
            None,
            move |this: &mut Self, next, _, cx| this.put_own(path, json!(next), &json!(base), cx),
            cx,
        );
        let spec = RowSpec::new(label)
            .description(description)
            .here(self.changed_here(path, cx));
        fields::editor_switch_row(&p, id, spec, control)
    }

    /// When usage runs low, as in Settings.
    fn low_usage(&mut self, w: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self.p;
        let shared = self.data["shared"].clone();
        let own = self.draft["config"]["lowUsage"].clone();
        let kinds: Vec<Value> = self.kind_rows().into_iter().map(|row| row.kind).collect();
        let mut list = Vec::new();
        // Only a list of models has a next one.
        if names_several(&kinds) {
            list.push(self.own_switch(
                "coordinator-panel-carry-on",
                CARRY_ON,
                "/config/lowUsage/carryOn",
                shared["carryOn"] != false,
                cx,
            ));
        }
        let base = shared["lowUsage"]["choice"].clone();
        let choice = text(if own["choice"].is_null() {
            &base
        } else {
            &own["choice"]
        });
        let options = LOW_USAGE.map(|(value, label)| SettingOption {
            value: value.into(),
            label: label.into(),
        });
        let control = fields::settings_segmented(
            &p,
            "coordinator-panel-low-usage",
            &options,
            Some(choice.as_str()),
            move |this: &mut Self, next, _, cx| {
                this.put_own("/config/lowUsage/choice", json!(next), &base, cx)
            },
            cx,
        );
        list.push(fields::editor_row(
            &p,
            "coordinator-panel-low-usage",
            RowSpec::new("When an agent runs low")
                .description(low_usage_words(&choice))
                .here(self.changed_here("/config/lowUsage/choice", cx))
                .stacked(self.stacked),
            control,
        ));
        if choice == "switch" {
            let base = shared["lowUsage"]["otherAgent"].clone();
            let agent = text(if own["otherAgent"].is_null() {
                &base
            } else {
                &own["otherAgent"]
            });
            let options: Vec<_> = rows(&self.data["agents"])
                .iter()
                .map(|agent| SettingOption {
                    label: ghostex_i18n::tr_args(
                        "{agent}, matched by kind",
                        &[("agent", &agent_name(&text(&agent["name"])))],
                    ),
                    value: text(&agent["agentId"]),
                })
                .collect();
            let busy = self.busy;
            let control = fields::settings_select(
                self,
                &p,
                "coordinator-panel-switch-to",
                &options,
                &agent,
                Some(240.),
                busy,
                None,
                move |this, next, _, cx| {
                    this.put_own("/config/lowUsage/otherAgent", json!(next), &base, cx)
                },
                w,
                cx,
            );
            list.push(fields::editor_row(
                &p,
                "coordinator-panel-switch-to",
                RowSpec::new(SWITCH_TO.0)
                    .description(SWITCH_TO.1)
                    .dependent()
                    .here(self.changed_here("/config/lowUsage/otherAgent", cx)),
                control,
            ));
        }
        fields::settings_section(&p, "When usage runs low", None, None, list)
            .map(|section| section.into_any_element())
    }

    /// Where threads run: a rule per computer, as in Settings.
    fn computer_rules(&mut self, w: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self.p;
        let options = RULES.map(|(value, label)| SettingOption {
            value: value.into(),
            label: label.into(),
        });
        let mut list = Vec::new();
        for computer in rows(&self.data["computerRules"].clone()) {
            let (id, name) = (text(&computer["serverId"]), text(&computer["name"]));
            if id.is_empty() {
                continue;
            }
            let base = text(&computer["rule"]);
            let own = self.draft["config"]["computerRules"][&id]["rule"].clone();
            let rule = own.as_str().unwrap_or(&base).to_string();
            let label = if computer["local"] == true {
                ghostex_i18n::tr_args("{name} (this computer)", &[("name", &name)])
            } else {
                name.clone()
            };
            let back = id.clone();
            let here = own.is_string().then(|| {
                Here::Changed(bind_press(cx, move |this: &mut Self, _, cx| {
                    this.put_rule(&back, None, cx)
                }))
            });
            let element = format!("coordinator-panel-computer-{id}");
            let busy = self.busy;
            let control = fields::settings_select(
                self,
                &p,
                element.clone(),
                &options,
                &rule,
                Some(200.),
                busy,
                None,
                move |this, next, _, cx| {
                    let next =
                        (next != base).then(|| json!({ "name": name.clone(), "rule": next }));
                    this.put_rule(&id, next, cx)
                },
                w,
                cx,
            );
            let mut spec = RowSpec::named(label).here(here);
            if computer["offline"] == true {
                spec = spec.description("Not connected now.");
            }
            list.push(fields::editor_row(&p, element, spec, control));
        }
        fields::settings_section(
            &p,
            "Where threads run",
            Some("When agents may start work on each computer.".into()),
            None,
            list,
        )
        .map(|section| section.into_any_element())
    }

    fn put_rule(&mut self, id: &str, rule: Option<Value>, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if let Some(rules) = self.draft["config"]["computerRules"].as_object_mut() {
            match rule {
                Some(rule) => rules.insert(id.to_string(), rule),
                None => rules.remove(id),
            };
        }
        self.reset();
        cx.notify();
    }

    /// Try thread: what a thread for a kind of work starts on.
    fn try_thread(&mut self, w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let kinds: Vec<Value> = self
            .kind_rows()
            .into_iter()
            .map(|row| row.kind)
            .filter(|kind| kind["unused"] != true)
            .collect();
        let mut options: Choices = kinds
            .iter()
            .map(|kind| (text(&kind["id"]), text(&kind["name"])))
            .collect();
        options.push(("follow".into(), "Implement the approved design".into()));
        let mut key = text(&self.aux["test"]);
        if !options.iter().any(|option| option.0 == key) {
            key = options[0].0.clone();
        }
        let mut body =
            v_flex()
                .w_full()
                .min_w_0()
                .flex_shrink_0()
                .gap_3()
                .child(self.note(
                    "Choose a kind of work. The coordinator makes this choice for new tasks.",
                ))
                .child(self.menu("test", options, key.clone(), w, cx));
        if let Some(kind) = kinds.iter().find(|kind| kind["id"] == key.as_str()) {
            let models: Vec<_> = rows(&kind["models"]).iter().map(pick_label).collect();
            let computer = match text(&kind["computer"]).as_str() {
                "auto" => "Any free computer".to_string(),
                "main" => "Main computer".to_string(),
                "" => "Default computer".to_string(),
                id => text(&pick(&self.data["computerRules"], "serverId", &json!(id))["name"]),
            };
            let starts = if models.len() > 1 && kind["mostLeft"] == true {
                "Starts with the one that has the most left to use before its reset."
            } else if models.len() > 1 {
                "Starts with the first that has room."
            } else {
                "A model you name in the chat takes priority."
            };
            body = body
                .child(format!("{}  ·  {computer}", models.join(", ")))
                .child(self.note(starts));
        } else {
            body = body.child("Continue with the original designer in the same thread. If unavailable, keep the work waiting until you choose a replacement.");
        }
        body.child(self.btn("list", "Back to thread models", false, |t, _| t.go(""), cx))
            .into_any_element()
    }

    /// The rows of Settings > Coordinators, as this coordinator uses them.
    fn rules(&mut self, w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if !self.follows_settings() {
            return self
                .note("Update Ghostex on that computer to change this coordinator's thread models here.")
                .into_any_element();
        }
        if self.screen == "try" {
            return self.try_thread(w, cx);
        }
        let p = self.p;
        let look = WorkKindsLook {
            palette: p,
            rows: self.kind_rows(),
            agents: rows(&self.data["agents"]).to_vec(),
            no_room: self.data["noRoom"].clone(),
            computers: computer_options(&self.data["computerRules"]),
            own_kinds: true,
            lists: true,
            coming: false,
        };
        let list = self.kinds.update(cx, |kinds, cx| {
            kinds.show(look);
            kinds.rows(|_| true, cx)
        });
        let mut foot = h_flex().w_full().flex_wrap().gap_2();
        if !self.fresh() {
            foot = foot.child(self.btn("ask", "Ask agent", false, |t, _| t.go("ask"), cx))
        }
        let foot = foot
            .child(self.btn("try", "Try thread", false, |t, _| t.go("try"), cx))
            .child(div().flex_1())
            .child(fields::settings_button(
                &p,
                "coordinator-panel-add-kind",
                "Add kind of work",
                Some(fields::icon::PLUS),
                ButtonVariant::Outline,
                self.busy,
                None,
                |this: &mut Self, window, cx| {
                    this.kinds.update(cx, |kinds, cx| kinds.add(window, cx));
                },
                cx,
            ));
        let models = fields::settings_section(
            &p,
            "Thread models",
            Some(
                "The same as in Settings. What you change here counts only in this coordinator."
                    .into(),
            ),
            None,
            list,
        )
        .map(|section| section.child(foot));
        let usage = self.low_usage(w, cx);
        let computers = self.computer_rules(w, cx);
        v_flex()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .gap(px(28.))
            .children(models)
            .children(usage)
            .children(computers)
            .into_any_element()
    }
    fn editor(&mut self, w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = self.p;
        let d = self.data["defaults"].clone();
        let c = self.draft["config"].clone();
        let mut body = v_flex().w_full().min_w_0().flex_shrink_0().gap_3();
        match self.screen {
            "saveAs" => return body.child("Profile name")
                  .child(self.field("@name",text(&self.aux["name"]),w,cx))
                  .child(self.note("Copies thread models, prompts and checks. Goal, instructions, standing rules, memory and first message stay private."))
                  .child(self.btn("save-profile","Save profile",true,|t,cx|t.request("saveProfile",cx),cx))
                  .into_any_element(),
            "ask" => {
                if self.draft!=self.data["draft"]||self.data["pending"]["id"].is_string(){
                    return body.child("Review or discard the current changes first.").into_any_element()
                }
                return body.child("What should your coordinator change?")
                .child(self.field("@ask",text(&self.aux["ask"]),w,cx))
                .child(self.note("Try “For performance work use the Main machine.” You can edit the message in chat before sending."))
                .child(self.btn("chat","Add to chat",true,|t,cx|{
                    let ask=text(&t.aux["ask"]);
                    if ask.trim().is_empty(){t.error="Describe your change first.".into();return}
                    (t.host)(PanelAction::Ask(ask),cx)
                },cx)).into_any_element()
            }
            "review" => {
                let mut diff=vec![];
                // The rows Settings has too are said as their rows say them; `rules` and `fallback`
                // are only how an older Ghostex reads the kinds of work.
                let rest = |draft: &Value| {
                    let mut draft = draft.clone();
                    if let Some(config) = draft["config"].as_object_mut() {
                        config.retain(|key, _| {
                            !OWN_ROWS.contains(&key.as_str()) && key != "rules" && key != "fallback"
                        });
                    }
                    draft
                };
                own_row_changes(
                    &self.data["draft"]["config"],
                    &self.draft["config"],
                    &self.data["agents"],
                    &self.data["computerRules"],
                    &mut diff,
                );
                changes("", &rest(&self.data["draft"]), &rest(&self.draft), &mut diff);
                let touches_shared = self.draft["sharedMemory"] != self.data["draft"]["sharedMemory"]
                    || self.draft["sharedStandingRules"] != self.data["draft"]["sharedStandingRules"];
                body=body.child(self.note(if self.proposal{"Proposed by your coordinator. Nothing has been applied."}else if touches_shared{"Shared items apply to every coordinator in this project; other changes apply only to this coordinator."}else{"Only this coordinator will change."}));
                for (k,a,b) in diff{
                    body=body.child(v_flex().rounded_md().bg(hsla(p.raised)).p_3().gap_1().child(k)
                       .child(self.note(format!("Before   {a}")))
                       .child(div().text_color(p.modal.success).child(format!("After      {b}"))));
                }
                return body.into_any_element()
            }
            _=>{}
        }
        match self.tab {
            0 => return self.rules(w, cx),
            1 => {
                let goal = self.field("/goal", text(&self.draft["goal"]), w, cx);
                let instructions =
                    self.field("/instructions", text(&self.draft["instructions"]), w, cx);
                body = body.children(fields::settings_section(
                    &p,
                    "",
                    None,
                    None,
                    vec![
                        fields::editor_row(&p, "goal", RowSpec::new("Goal").wide(), goal),
                        fields::editor_row(
                            &p,
                            "instructions",
                            RowSpec::new("Standing instructions").wide(),
                            instructions,
                        ),
                    ],
                ))
            }
            2 => {
                // CDXC:Coordinators 2026-12-13 DECISION (W181, Live page `7b9c504139d87808eceab3da55adc9a1`):
                // Standing rules live inside the existing Memory page (zero new Control panel tab).
                // CDXC:Coordinators 2026-12-27 MEM-1: Project-shared rules and memory sit above
                // this coordinator's private rules and memory so every coordinator in the project
                // inherits shared project rules automatically.
                let supports_shared = self.data["draft"].get("sharedMemory").is_some()
                    || self.data["draft"].get("sharedStandingRules").is_some();
                body = body.child(self.note(if supports_shared {
                    "Shared items apply to every coordinator in this project. Items below stay private to this coordinator. Profiles never include standing rules or memory."
                } else {
                    "Standing rules and memory notes stay private to this coordinator. Profiles never include standing rules or memory."
                }));

                // ---- Shared across this project (only when server supports shared project memory/rules) ----
                if supports_shared {
                    let mut shared_rule_rows = Vec::new();
                    for (i, r) in rows(&self.draft["sharedStandingRules"].clone())
                        .iter()
                        .enumerate()
                    {
                        let when_key = r["when"].as_str().unwrap_or("always").to_string();
                        let pending = r["confirmed"] == false;
                        let input = self.field(
                            &format!("/sharedStandingRules/{i}/text"),
                            text(&r["text"]),
                            w,
                            cx,
                        );
                        let trigger_btn = fields::settings_button(
                            &p,
                            ("psr-when", i),
                            format!("When: {}", trigger_label(&when_key)),
                            None,
                            ButtonVariant::Outline,
                            self.busy,
                            None,
                            move |t: &mut Self, _, cx| {
                                if let Some(arr) = t.draft["sharedStandingRules"].as_array_mut() {
                                    if let Some(obj) = arr.get_mut(i).and_then(Value::as_object_mut)
                                    {
                                        let cur = obj
                                            .get("when")
                                            .and_then(Value::as_str)
                                            .unwrap_or("always");
                                        obj.insert("when".to_string(), json!(next_trigger(cur)));
                                    }
                                }
                                cx.notify();
                            },
                            cx,
                        );
                        let remove = fields::settings_icon_button(
                            &p,
                            ("delete-shared-rule", i),
                            fields::icon::TRASH,
                            16.,
                            32.,
                            ButtonVariant::Ghost,
                            Some("Remove shared standing rule".into()),
                            self.busy,
                            move |t: &mut Self, _, cx| {
                                if let Some(arr) = t.draft["sharedStandingRules"].as_array_mut() {
                                    if i < arr.len() {
                                        arr.remove(i);
                                    }
                                }
                                t.reset();
                                cx.notify();
                            },
                            cx,
                        );
                        let header = h_flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(h_flex().items_center().gap_2().child(trigger_btn).when(
                                pending,
                                |d| {
                                    d.child(
                                        div()
                                            .rounded_sm()
                                            .bg(hsla(p.raised))
                                            .border_1()
                                            .border_color(hsla(p.hairline))
                                            .px_2()
                                            .py(px(2.))
                                            .text_size(px(11.))
                                            .text_color(hsla(p.muted))
                                            .child("Pending confirm"),
                                    )
                                },
                            ))
                            .child(remove);
                        shared_rule_rows.push(fields::card_inset(
                            v_flex().w_full().gap_2().child(header).child(input),
                        ));
                    }
                    body = body.children(fields::settings_section(
                        &p,
                        "Shared across this project · Standing rules",
                        None,
                        None,
                        shared_rule_rows,
                    ));
                    body = body.child(self.btn(
                        "add-shared-rule",
                        "+ Add shared standing rule",
                        false,
                        |t, _| {
                            if !t.draft["sharedStandingRules"].is_array() {
                                t.draft["sharedStandingRules"] = json!([]);
                            }
                            t.draft["sharedStandingRules"]
                                .as_array_mut()
                                .unwrap()
                                .push(json!({
                                    "id": "",
                                    "when": "always",
                                    "text": "",
                                    "confirmed": true,
                                }));
                        },
                        cx,
                    ));

                    let mut shared_notes = Vec::new();
                    for (i, v) in rows(&self.draft["sharedMemory"].clone()).iter().enumerate() {
                        let input = self.field(&format!("/sharedMemory/{i}"), text(v), w, cx);
                        let remove = fields::settings_icon_button(
                            &p,
                            ("delete-shared-note", i),
                            fields::icon::TRASH,
                            16.,
                            32.,
                            ButtonVariant::Ghost,
                            Some("Remove shared memory".into()),
                            self.busy,
                            move |t: &mut Self, _, cx| {
                                if let Some(arr) = t.draft["sharedMemory"].as_array_mut() {
                                    if i < arr.len() {
                                        arr.remove(i);
                                    }
                                }
                                t.reset();
                                cx.notify()
                            },
                            cx,
                        );
                        shared_notes.push(fields::card_inset(
                            h_flex()
                                .w_full()
                                .gap_2()
                                .child(div().flex_1().min_w_0().child(input))
                                .child(remove),
                        ));
                    }
                    body = body.children(fields::settings_section(
                        &p,
                        "Shared across this project · Memory notes",
                        None,
                        None,
                        shared_notes,
                    ));
                    body = body.child(self.btn(
                        "shared-note",
                        "+ Add shared memory",
                        false,
                        |t, _| {
                            if !t.draft["sharedMemory"].is_array() {
                                t.draft["sharedMemory"] = json!([]);
                            }
                            t.draft["sharedMemory"]
                                .as_array_mut()
                                .unwrap()
                                .push(json!(""));
                        },
                        cx,
                    ));
                }

                // ---- This coordinator ----
                let mut rule_rows = Vec::new();
                for (i, r) in rows(&self.draft["standingRules"].clone())
                    .iter()
                    .enumerate()
                {
                    let when_key = r["when"].as_str().unwrap_or("always").to_string();
                    let pending = r["confirmed"] == false;
                    let input =
                        self.field(&format!("/standingRules/{i}/text"), text(&r["text"]), w, cx);
                    let trigger_btn = fields::settings_button(
                        &p,
                        ("sr-when", i),
                        format!("When: {}", trigger_label(&when_key)),
                        None,
                        ButtonVariant::Outline,
                        self.busy,
                        None,
                        move |t: &mut Self, _, cx| {
                            if let Some(arr) = t.draft["standingRules"].as_array_mut() {
                                if let Some(obj) = arr.get_mut(i).and_then(Value::as_object_mut) {
                                    let cur =
                                        obj.get("when").and_then(Value::as_str).unwrap_or("always");
                                    obj.insert("when".to_string(), json!(next_trigger(cur)));
                                }
                            }
                            cx.notify();
                        },
                        cx,
                    );
                    let remove = fields::settings_icon_button(
                        &p,
                        ("delete-rule", i),
                        fields::icon::TRASH,
                        16.,
                        32.,
                        ButtonVariant::Ghost,
                        Some("Remove standing rule".into()),
                        self.busy,
                        move |t: &mut Self, _, cx| {
                            if let Some(arr) = t.draft["standingRules"].as_array_mut() {
                                if i < arr.len() {
                                    arr.remove(i);
                                }
                            }
                            t.reset();
                            cx.notify();
                        },
                        cx,
                    );
                    let header = h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(h_flex().items_center().gap_2().child(trigger_btn).when(
                            pending,
                            |d| {
                                d.child(
                                    div()
                                        .rounded_sm()
                                        .bg(hsla(p.raised))
                                        .border_1()
                                        .border_color(hsla(p.hairline))
                                        .px_2()
                                        .py(px(2.))
                                        .text_size(px(11.))
                                        .text_color(hsla(p.muted))
                                        .child("Pending confirm"),
                                )
                            },
                        ))
                        .child(remove);
                    rule_rows.push(fields::card_inset(
                        v_flex().w_full().gap_2().child(header).child(input),
                    ));
                }
                body = body.children(fields::settings_section(
                    &p,
                    "This coordinator · Standing rules",
                    None,
                    None,
                    rule_rows,
                ));
                body = body
                    .child(self.btn(
                        "add-rule",
                        "+ Add standing rule",
                        false,
                        |t, _| {
                            if !t.draft["standingRules"].is_array() {
                                t.draft["standingRules"] = json!([]);
                            }
                            t.draft["standingRules"].as_array_mut().unwrap().push(json!({
                                "id": "",
                                "when": "always",
                                "text": "",
                                "confirmed": true,
                            }));
                        },
                        cx,
                    ))
                    .child(self.note(
                        "Prompt your coordinator in chat to add rules at any time. Hard safety guards (real running UI approval before merge, serial health-checked restarts, sign-in checks, Autopilot draft-only) always stay enforced.",
                    ));

                let mut notes = Vec::new();
                for (i, v) in rows(&self.draft["memory"].clone()).iter().enumerate() {
                    let input = self.field(&format!("/memory/{i}"), text(v), w, cx);
                    let remove = fields::settings_icon_button(
                        &p,
                        ("delete-note", i),
                        fields::icon::TRASH,
                        16.,
                        32.,
                        ButtonVariant::Ghost,
                        Some("Remove memory".into()),
                        self.busy,
                        move |t: &mut Self, _, cx| {
                            t.draft["memory"].as_array_mut().unwrap().remove(i);
                            t.reset();
                            cx.notify()
                        },
                        cx,
                    );
                    notes.push(fields::card_inset(
                        h_flex()
                            .w_full()
                            .gap_2()
                            .child(div().flex_1().min_w_0().child(input))
                            .child(remove),
                    ));
                }
                body = body.children(fields::settings_section(
                    &p,
                    "This coordinator · Memory notes",
                    None,
                    None,
                    notes,
                ));
                body = body.child(self.btn(
                    "note",
                    "+ Add memory",
                    false,
                    |t, _| {
                        t.draft["memory"].as_array_mut().unwrap().push(json!(""));
                    },
                    cx,
                ));
            }
            3 => {
                let mut rows_for_mode = vec![self.option_row(
                    "mode",
                    "Coordinator mode",
                    vec![
                        ("".into(), format!("Inherit · {}", text(&d["mode"]))),
                        ("ghostex".into(), "Ghostex".into()),
                        ("custom".into(), "Custom coordinator".into()),
                    ],
                    text(&c["mode"]),
                    w,
                    cx,
                )];
                if self.follows_settings() {
                    let workers = vec![
                        self.own_switch(
                            "coordinator-panel-continue-workers",
                            CONTINUE_WORKERS,
                            "/config/continueWorkers",
                            d["continueWorkers"] == true,
                            cx,
                        ),
                        self.own_switch(
                            "coordinator-panel-close-finished",
                            CLOSE_FINISHED,
                            "/config/closeFinished",
                            d["closeFinished"] == true,
                            cx,
                        ),
                    ];
                    body = body.children(fields::settings_section(&p, "", None, None, workers));
                }
                if effective(&c, &d, "mode") == "custom" {
                    body = body
                        .children(fields::settings_section(&p, "", None, None, rows_for_mode))
                        .child(fields::settings_section_heading(
                            &p,
                            "Custom prompt",
                            None,
                            None,
                        ))
                        .child(self.field(
                            "/config/customPrompt",
                            text(effective(&c, &d, "customPrompt")),
                            w,
                            cx,
                        ))
                        .child(self.btn(
                            "custom-reset",
                            "Use inherited prompt",
                            false,
                            |t, _| {
                                t.draft["config"]["customPrompt"] = Value::Null;
                                t.reset()
                            },
                            cx,
                        ))
                } else {
                    let options: Choices = rows(&d["sections"])
                        .iter()
                        .map(|s| (text(&s["id"]), text(&s["label"])))
                        .collect();
                    if let Some(first) = options.first() {
                        if self.aux["section"] == "" {
                            self.aux["section"] = json!(first.0)
                        }
                        let id = text(&self.aux["section"]);
                        let s = pick(&d["sections"], "id", &json!(id));
                        let value = if c["sections"][&id].is_null() {
                            text(&s["body"])
                        } else {
                            text(&c["sections"][&id])
                        };
                        rows_for_mode.push(self.option_row(
                            "section",
                            "Section",
                            options,
                            id.clone(),
                            w,
                            cx,
                        ));
                        body = body
                            .children(fields::settings_section(&p, "", None, None, rows_for_mode))
                            .child(self.field(&format!("/config/sections/{id}"), value, w, cx))
                            .child(self.btn(
                                "restore",
                                "Restore section",
                                false,
                                move |t, _| {
                                    t.draft["config"]["sections"]
                                        .as_object_mut()
                                        .unwrap()
                                        .remove(&id);
                                    t.reset()
                                },
                                cx,
                            ));
                    } else {
                        body = body.children(fields::settings_section(
                            &p,
                            "",
                            None,
                            None,
                            rows_for_mode,
                        ));
                    }
                    body = body
                        .child(fields::settings_section_heading(
                            &p,
                            "Additional rules",
                            None,
                            None,
                        ))
                        .child(self.field(
                            "/config/extraRules",
                            text(effective(&c, &d, "extraRules")),
                            w,
                            cx,
                        ))
                        .child(self.btn(
                            "extra-reset",
                            "Use inherited rules",
                            false,
                            |t, _| {
                                t.draft["config"]["extraRules"] = Value::Null;
                                t.reset()
                            },
                            cx,
                        ));
                }
            }
            4 => {
                body = body
                    .child(self.note("Required start instruction"))
                    .child(MarkdownBox::new(
                        "control-first-line",
                        text(&d["firstLine"]),
                        &p,
                    ));
                if self.fresh() {
                    body = body
                        .child("First request · sent before the text in chat")
                        .child(self.field(
                            "/firstRequest",
                            text(&self.draft["firstRequest"]),
                            w,
                            cx,
                        ))
                } else {
                    body = body
                        .child(
                            self.note("Already sent. Edit standing instructions for future work."),
                        )
                        .child(
                            MarkdownBox::new(
                                "control-first-request",
                                text(&self.draft["firstRequest"]),
                                &p,
                            )
                            .typed()
                            .framed()
                            .scrolls_within(360.),
                        )
                }
            }
            5 => {
                body = body
                    .child(self.note("Applies to new worker threads."))
                    .child(self.field(
                        "/config/workerRules",
                        text(effective(&c, &d, "workerRules")),
                        w,
                        cx,
                    ))
                    .child(self.btn(
                        "worker-reset",
                        "Use inherited prompt",
                        false,
                        |t, _| {
                            t.draft["config"]["workerRules"] = Value::Null;
                            t.reset()
                        },
                        cx,
                    ))
            }
            6 => {
                let mut checks = Vec::new();
                // A computer on an older version refuses a switch it doesn't know.
                for (k, label) in CHECKS.into_iter().filter(|(k, _)| !d[*k].is_null()) {
                    let value = if c[k].is_null() {
                        "inherit"
                    } else if c[k] == true {
                        "on"
                    } else {
                        "off"
                    };
                    checks.push(self.option_row(
                        k,
                        label,
                        vec![
                            ("inherit".into(), format!("Inherit · {}", summary(&d[k]))),
                            ("on".into(), "On".into()),
                            ("off".into(), "Off".into()),
                        ],
                        value.into(),
                        w,
                        cx,
                    ));
                }
                body = body.children(fields::settings_section(&p, "", None, None, checks));
                let mut recent = Vec::new();
                for change in rows(&self.data["changes"].clone()) {
                    let number = change["number"].clone();
                    let id = number.as_u64().unwrap_or_default() as usize;
                    let undo = (change["canUndo"] == true).then(|| {
                        fields::settings_button(
                            &p,
                            ("undo-change", id),
                            "Undo".to_string(),
                            None,
                            ButtonVariant::Outline,
                            self.busy,
                            None,
                            move |this: &mut Self, _, cx| {
                                this.aux["undo"] = number.clone();
                                this.request("undo", cx);
                            },
                            cx,
                        )
                    });
                    recent.push(fields::settings_list_item_wrapped(
                        &p,
                        change_title(change),
                        div().child(change_detail(change)).into_any_element(),
                        undo,
                    ));
                }
                if !recent.is_empty() {
                    body = body.children(fields::settings_section(
                        &p,
                        "Recent changes",
                        None,
                        None,
                        recent,
                    ));
                }
            }
            _ => {
                body = body.child(self.menu(
                    "preview",
                    vec![
                        ("Coordinator".into(), "Coordinator".into()),
                        ("Worker".into(), "Worker".into()),
                    ],
                    text(&self.aux["preview"]),
                    w,
                    cx,
                ));
                let (id, shown) = if self.aux["preview"] == "Worker" {
                    ("control-preview-worker", text(&self.aux["worker"]))
                } else {
                    let parts = [
                        user_line_breaks(&text(&self.draft["goal"])),
                        user_line_breaks(&text(&self.draft["instructions"])),
                        text(&self.aux["guide"]),
                    ];
                    let parts: Vec<_> = parts.iter().map(|part| part.trim()).collect();
                    ("control-preview-coordinator", parts.join("\n\n"))
                };
                if !shown.trim().is_empty() {
                    // What the dialog keeps around the box: its header, this page's title and
                    // picker, and the footer.
                    let room = f32::from(w.viewport_size().height) - 236.;
                    body = body.child(
                        MarkdownBox::new(id, shown.trim().to_string(), &p)
                            .framed()
                            .scrolls_within(room.max(180.)),
                    )
                }
            }
        }
        body.into_any_element()
    }
}
impl fields::SelectOwner for ControlPanel {
    fn select_fields(&mut self) -> &mut fields::FieldStates {
        &mut self.fields
    }
}
impl ModalCornerClose for ControlPanel {
    const RESIZE_MIN: Option<(f32, f32)> = Some((470., 400.));
    fn keeps_open_on_click_away(&self, _: &Window, _: &App) -> bool {
        true
    }
    fn close_from_corner(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if !self.busy {
            (self.host)(PanelAction::Close, cx)
        }
    }
}

const GROUPS: [(&str, &str, std::ops::Range<usize>); 3] = [
    (
        "Coordinator",
        ghostex_gx_core::protocol::coordinator_icon::COORDINATOR_ICON_PATH,
        0..3,
    ),
    ("Instructions", "modals/settings/book.svg", 3..6),
    ("Advanced", "modals/settings/settings.svg", 6..8),
];
const PAGE_ICONS: [&str; 8] = [
    "modals/settings/adjustments-horizontal.svg",
    "modals/settings/file-text.svg",
    "modals/settings/note.svg",
    "modals/settings/book.svg",
    "modals/settings/message-circle.svg",
    "modals/settings/terminal-2.svg",
    "modals/settings/shield-check.svg",
    "modals/settings/eye.svg",
];

impl ControlPanel {
    #[allow(dead_code)]
    pub(crate) fn set_initial_tab(&mut self, index: usize) {
        if let Some(group) = GROUPS
            .iter()
            .position(|(_, _, range)| range.contains(&index))
        {
            self.last_page[group] = index;
            self.tab = index;
        }
    }

    #[allow(dead_code)]
    pub(crate) fn open_review_with_draft(&mut self, draft: Value, cx: &mut Context<Self>) {
        self.draft = draft;
        self.go("review");
        cx.notify();
    }

    fn navigate(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(group) = GROUPS
            .iter()
            .position(|(_, _, range)| range.contains(&index))
        else {
            return;
        };
        self.last_page[group] = index;
        self.tab = index;
        self.go("");
        if index == 7 {
            self.request("preview", cx)
        }
        cx.notify()
    }

    fn page_label(&self, index: usize) -> String {
        if index == 2 {
            let count = rows(&self.draft["sharedMemory"]).len()
                + rows(&self.draft["sharedStandingRules"]).len()
                + rows(&self.draft["memory"]).len()
                + rows(&self.draft["standingRules"]).len();
            if count > 0 {
                return format!("Memory ({count})");
            }
        }
        TABS[index].to_owned()
    }

    // CDXC:CoordinatorControl 2026-12-12 DECISION: "copy how settings looks" including the
    // sidebar. Use the same navigation and surface directly, with local draft destinations.
    fn navigation(&self, cx: &Context<Self>) -> AnyElement {
        let mut groups = Vec::new();
        let mut pages = Vec::new();
        let mut open = None;
        for (i, (title, icon, range)) in GROUPS.into_iter().enumerate() {
            let selected = range.contains(&self.tab);
            groups.push(rail::rail_group(
                &self.p,
                title,
                title,
                title,
                icon,
                selected,
                None,
                false,
                bind_press(cx, move |panel, _, cx| {
                    panel.navigate(panel.last_page[i], cx)
                }),
            ));
            if selected {
                open = Some(ghostex_i18n::tr(title).into());
                for index in range {
                    pages.push(
                        rail::rail_page(
                            &self.p,
                            TABS[index],
                            &self.page_label(index),
                            PAGE_ICONS[index],
                            self.tab == index && self.screen != "review",
                            false,
                            bind_press(cx, move |panel, _, cx| panel.navigate(index, cx)),
                        )
                        .into_any_element(),
                    )
                }
            }
        }
        rail::rail_columns(&self.p, groups, pages, open, &self.groups, &self.pages)
    }
}

impl Render for ControlPanel {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.p;
        let width = f32::from(w.viewport_size().width);
        let short = f32::from(w.viewport_size().height) < 540.;
        // In a narrow window the same destinations fit in a keyboard-accessible picker.
        let compact = width < rail::RAIL_WIDTH + 510.;
        self.stacked = width
            - if compact {
                0.
            } else {
                rail::RAIL_WIDTH + shell::BODY_PADDING
            }
            < 610.;
        let nav = if compact {
            div().into_any_element()
        } else {
            self.navigation(cx)
        };
        let gutter = if self.stacked { 8. } else { CONTENT_GUTTER };
        let column = || {
            v_flex()
                .w_full()
                .min_w_0()
                .pl(px(gutter))
                .pr(px(gutter + shell::BODY_PADDING))
        };
        let dirty = self.data["draft"] != self.draft;
        let pending = self.data["pending"]["id"].is_string() && !self.proposal;
        let mut actions = h_flex().gap_2().flex_wrap().min_w_0();
        let mut content = column().gap_3().pb_3();
        let mut footer = h_flex().gap_2().flex_wrap().justify_end().min_w_0();
        if self.data.is_object() {
            if self.screen != "review" {
                let profiles: Choices = self.data["profiles"]
                    .as_object()
                    .into_iter()
                    .flat_map(|m| m.keys())
                    .map(|k| (k.clone(), k.clone()))
                    .collect();
                if !profiles.is_empty() {
                    let mut current = text(&self.draft["config"]["profile"]);
                    let mut items = profiles;
                    if current.is_empty() {
                        current = "@".into();
                        items.insert(0, (current.clone(), "Load profile".into()))
                    }
                    actions = actions.child(
                        div()
                            .w(px(if self.stacked {
                                154.
                            } else {
                                fields::SELECT_WIDTH
                            }))
                            .min_w_0()
                            .child(self.menu("profile", items, current, w, cx)),
                    )
                }
                actions = actions.child(self.btn(
                    "save-as",
                    "Save as…",
                    false,
                    |t, _| t.go("saveAs"),
                    cx,
                ));
            }
            let title = match self.screen {
                "review" => "Review changes",
                "saveAs" => "Save as profile",
                "try" => "Try a thread",
                "ask" => "Ask agent",
                _ => TABS[self.tab],
            };

            if compact && self.screen != "review" {
                let choices = (0..TABS.len())
                    .map(|i| (i.to_string(), self.page_label(i)))
                    .collect();
                content =
                    content.child(self.menu("navigation", choices, self.tab.to_string(), w, cx));
            }
            if !compact || !self.screen.is_empty() {
                content = content.child(fields::settings_section_heading(&p, title, None, None));
            }
            if pending {
                let stale = self.data["pending"]["revision"] != self.data["revision"];
                let mut line = h_flex()
                    .flex_wrap()
                    .gap_2()
                    .child(self.note(if stale {
                        "Outdated proposal"
                    } else {
                        "Agent edit waiting"
                    }))
                    .child(div().flex_1());
                if !stale && !dirty {
                    line = line.child(self.btn(
                        "review-proposal",
                        "Review edit",
                        true,
                        |t, _| {
                            t.draft = t.data["pending"]["draft"].clone();
                            t.proposal = true;
                            // The rule that was open may not exist in the proposal.
                            t.go("review")
                        },
                        cx,
                    ))
                }
                content = content.child(line.child(self.btn(
                    "dismiss",
                    "Dismiss edit",
                    false,
                    |t, cx| t.request("dismiss", cx),
                    cx,
                )));
            }

            // The coordinator's own latest change, on every page but the one that lists them all.
            if self.tab != 6 && self.screen.is_empty() {
                let recent = rows(&self.data["changes"])
                    .iter()
                    .find(|change| change["by"] == "coordinator" && change["canUndo"] == true)
                    .filter(|change| within_a_day(&change["at"]))
                    .map(change_title);
                if let Some(title) = recent {
                    content = content.child(
                        h_flex()
                            .flex_wrap()
                            .gap_2()
                            .child(self.note(format!("Your coordinator's latest change: {title}")))
                            .child(div().flex_1())
                            .child(self.btn(
                                "see-changes",
                                "See changes",
                                false,
                                |t, cx| t.navigate(6, cx),
                                cx,
                            )),
                    );
                }
            }

            content = content.child(self.editor(w, cx));
            if self.screen == "review" {
                let waiting_for_revision = self.missing_revision();
                footer = footer
                    .child(self.btn("back-review", "Back", false, |t, _| t.go(""), cx))
                    .child(self.btn_disabled(
                        "apply",
                        if self.fresh() {
                            "Use for launch"
                        } else {
                            "Apply changes"
                        },
                        true,
                        self.busy || waiting_for_revision,
                        |t, cx| t.request(if t.fresh() { "validate" } else { "save" }, cx),
                        cx,
                    ))
            } else if self.screen == "saveAs" || self.screen == "ask" {
                footer = footer.child(self.btn("cancel", "Cancel", false, |t, _| t.go(""), cx))
            } else if dirty || self.proposal {
                footer = footer.child(self.btn(
                    "discard",
                    "Discard draft",
                    false,
                    |t, _| {
                        t.draft = t.data["draft"].clone();
                        t.proposal = false;
                        t.go("")
                    },
                    cx,
                ));
                if !pending {
                    footer = footer.child(self.btn(
                        "review",
                        "Review changes",
                        true,
                        |t, _| t.go("review"),
                        cx,
                    ))
                }
            } else {
                footer = footer.child(self.btn(
                    "done",
                    "Done",
                    false,
                    |t, cx| (t.host)(PanelAction::Close, cx),
                    cx,
                ))
            }
        } else {
            if self.loading_visible && self.error.is_empty() {
                content = content.child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .gap(px(8.0))
                        .py(px(8.0))
                        .child(modal_spinner(p.muted))
                        .child(
                            div()
                                .text_size(px(13.0))
                                .text_color(hsla(p.muted))
                                .child("Loading Control panel…"),
                        ),
                );
            }
            footer = footer.child(self.btn(
                "close",
                "Close",
                false,
                |t, cx| (t.host)(PanelAction::Close, cx),
                cx,
            ));
        }

        let dialog = self.kinds.update(cx, |kinds, cx| kinds.dialog(w, cx));
        let status = if self.busy && (self.data.is_object() || self.loading_visible) {
            "Working…"
        } else if self.fresh() {
            "New coordinator"
        } else {
            "Running coordinator"
        };
        let title =
            fields::settings_section_heading(&p, "Control panel", Some(status.into()), None);
        let header = h_flex()
            .w_full()
            .flex_wrap()
            .justify_between()
            .gap_2()
            .child(div().min_w(px(150.)).flex_1().child(title))
            .child(actions);
        let header = column().flex_shrink_0().pb_3().child(header);
        let mut top = v_flex().w_full().flex_shrink_0();
        if !self.error.is_empty() {
            top = top.child(
                h_flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .text_color(hsla(p.destructive))
                            .child(crate::app::screenshot_mode::masked_string(
                                self.error.clone(),
                            )),
                    )
                    .child(if self.missing_revision() {
                        self.btn("reload", "Try again", false, |t, cx| t.refresh(cx), cx)
                    } else {
                        self.btn(
                            "reload",
                            if self.data.is_object() {
                                "Discard and reload"
                            } else {
                                "Try again"
                            },
                            false,
                            |t, cx| t.request("read", cx),
                            cx,
                        )
                    }),
            );
        }
        let messages = column().child(top);
        let supports_shared = self.data["draft"].get("sharedMemory").is_some()
            || self.data["draft"].get("sharedStandingRules").is_some();
        let touches_shared = supports_shared
            && (self.draft["sharedMemory"] != self.data["draft"]["sharedMemory"]
                || self.draft["sharedStandingRules"] != self.data["draft"]["sharedStandingRules"]);
        let footnote = if self.fresh() {
            "Applies when you start this coordinator."
        } else if supports_shared && (touches_shared || self.tab == 2) {
            "Shared items apply to the project · Active work continues."
        } else {
            "This coordinator only · Active work continues."
        };
        let bottom = column().pt_2().flex_shrink_0().child(
            h_flex()
                .w_full()
                .gap_2()
                .flex_wrap()
                .pt_3()
                .border_t_1()
                .border_color(hsla(p.hairline))
                .child(self.note(footnote).flex_1().min_w(px(150.)))
                .child(footer),
        );
        let mut fixed = v_flex().flex_1().min_w_0().h_full();
        let mut scroller = v_flex().w_full().flex_shrink_0();
        if short {
            scroller = scroller.child(header)
        } else {
            fixed = fixed.child(header)
        }
        scroller = scroller.child(messages).child(content);
        let body = div()
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(
                div()
                    .id("control-body")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .child(scroller),
            )
            .child(modal_edge_scrollbar(&self.scroll));
        shell::settings_surface("coordinator-controls", &p)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, w, cx| {
                if e.keystroke.key == "escape" {
                    if this.fields.open_select.is_some() {
                        this.fields.close_select();
                        cx.notify()
                    } else {
                        this.close_from_corner(w, cx)
                    }
                }
            }))
            .child(shell::settings_layout(nav, fixed.child(body).child(bottom)))
            .children(dialog)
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
}
