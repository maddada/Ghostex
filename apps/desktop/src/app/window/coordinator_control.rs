//! A single, revision-checked editor for a draft or running coordinator.
use super::native_modal_kit::*;
use crate::app::{gx_store::gx_rpc, model::GpuiRemoteGxserverRequestTarget};
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, FocusHandle, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, Render,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, px,
};
use gpui_component::{
    h_flex,
    input::{InputEvent, TextareaState},
    v_flex,
};
use serde_json::{Value, json};
use std::{collections::HashMap, rc::Rc};
const TABS: [&str; 8] = [
    "Thread rules",
    "Goal & instructions",
    "Memory",
    "Playbook",
    "First message",
    "Worker prompt",
    "Tools & checks",
    "Preview",
];
const CHECKS: [(&str, &str); 6] = [
    ("workItems", "Work items"),
    ("inboxAndPages", "Inbox and Live pages"),
    ("autoHeal", "Automatic recovery"),
    ("reminders", "Follow-up reminders"),
    ("replyLengthCheck", "Check reply length"),
    ("blockSubagents", "Keep work in Ghostex threads"),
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
fn changes(path: &str, a: &Value, b: &Value, out: &mut Vec<(String, String, String)>) {
    if a == b {
        return;
    }
    if a.get("computer").is_some() || b.get("computer").is_some() {
        let describe = |v: &Value| {
            if v.is_null() {
                return "No case".to_string();
            }
            let mut parts: Vec<_> = ["when", "agent", "model", "effort", "computer"]
                .into_iter()
                .map(|k| text(&v[k]))
                .filter(|s| !s.is_empty())
                .collect();
            if text(&v["agent"]).is_empty() {
                parts.push("Default model".into())
            }
            if text(&v["computer"]).is_empty() {
                parts.push("Inherited computer".into())
            }
            parts.join("  ·  ")
        };
        out.push((
            path.trim()
                .trim_start_matches("config  ")
                .replace("rules #", "Case ")
                .replace("fallback", "Everything else"),
            describe(a),
            describe(b),
        ));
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
        out.push((
            path.trim().trim_start_matches("config  ").into(),
            summary(a),
            summary(b),
        ))
    }
}

pub(crate) struct ControlPanel {
    p: ModalPalette,
    host: Host,
    remote: Option<GpuiRemoteGxserverRequestTarget>,
    ids: Value,
    initial: Option<Value>,
    focus: FocusHandle,
    fit: ModalScrollFit,
    data: Value,
    draft: Value,
    tab: usize,
    edit: String,
    screen: &'static str,
    busy: bool,
    error: String,
    proposal: bool,
    aux: Value,
    inputs: HashMap<String, Entity<TextareaState>>,
    subscriptions: Vec<Subscription>,
    selects: HashMap<&'static str, ModalSelect>,
    overlay: Option<AnyElement>,
}
impl ControlPanel {
    pub(crate) fn new(
        p: ModalPalette,
        host: Host,
        remote: Option<GpuiRemoteGxserverRequestTarget>,
        ids: Value,
        initial: Option<Value>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let mut this = Self {
            p,
            host,
            remote,
            ids,
            initial,
            focus,
            fit: ModalScrollFit::new(),
            data: Value::Null,
            draft: Value::Null,
            tab: 0,
            edit: String::new(),
            screen: "",
            busy: false,
            error: String::new(),
            proposal: false,
            aux: json!({"name":"","section":"","test":"fallback","preview":"Coordinator"}),
            inputs: HashMap::new(),
            subscriptions: vec![],
            selects: HashMap::new(),
            overlay: None,
        };
        this.request("read", cx);
        this
    }
    fn fresh(&self) -> bool {
        self.ids["sessionId"] == ""
    }
    fn reset(&mut self) {
        self.inputs.clear();
        self.subscriptions.clear();
        for s in self.selects.values_mut() {
            s.close()
        }
        self.error.clear()
    }
    fn request(&mut self, op: &'static str, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.error.clear();
        let mut q = self.ids.clone();
        q["op"] = json!(op);
        q["revision"] = self.data["revision"].clone();
        q["proposalId"] = self.data["pending"]["id"].clone();
        q["draft"] = self.draft.clone();
        q["name"] = self.aux["name"].clone();
        let remote = self.remote.clone();
        cx.spawn(async move |view, cx| {
            let res = gx_rpc(remote, "/api/coordinatorControlPanel", q).await;
            let _ = view.update(cx, |this, cx| {
                this.busy = false;
                match res {
                    Err(e) => this.error = e.message,
                    Ok(v) => match op {
                        "read" => {
                            this.data = v;
                            if let Some(d) = &this.initial {
                                this.data["draft"] = d.clone()
                            }
                            this.draft = this.data["draft"].clone();
                            this.screen = "";
                            this.edit.clear();
                            this.proposal = false;
                            this.reset()
                        }
                        "dismiss" => {
                            this.data["pending"] = json!({});
                            if this.proposal {
                                this.draft = this.data["draft"].clone();
                                this.proposal = false;
                            }
                            this.screen = "";
                            this.reset()
                        }
                        "saveProfile" => {
                            this.data["profiles"] = v["profiles"].clone();
                            this.draft["config"]["profile"] = json!(text(&this.aux["name"]).trim());
                            this.screen = "";
                            this.reset()
                        }
                        "preview" => {
                            this.aux["guide"] = v["guide"].clone();
                            this.aux["worker"] = v["worker"].clone()
                        }
                        "validate" => (this.host)(PanelAction::Launch(v["draft"].clone()), cx),
                        _ => (this.host)(PanelAction::Close, cx),
                    },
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
                    .auto_grow(2, 9)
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
        modal_text_area(&self.p, &self.inputs[path], None, self.busy, window, cx)
    }
    fn btn(
        &self,
        id: &'static str,
        label: &str,
        primary: bool,
        f: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        modal_action_button(
            &self.p,
            id,
            label.to_string(),
            None,
            if primary {
                ModalButtonTone::Primary
            } else {
                ModalButtonTone::Neutral
            },
            self.busy,
            move |this, _, cx| {
                f(this, cx);
                cx.notify()
            },
            cx,
        )
    }
    fn go(&mut self, s: &'static str) {
        self.screen = s;
        self.reset()
    }
    fn note(&self, t: impl Into<String>) -> gpui::Div {
        div()
            .text_size(px(13.))
            .text_color(self.p.muted)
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
        let labels: Vec<_> = items.iter().map(|p| p.1.clone()).collect();
        let selected = items.iter().position(|p| p.0 == value);
        let label = selected
            .map(|i| labels[i].clone())
            .unwrap_or_else(|| format!("{value} · unavailable"));
        let select = self.selects.entry(id).or_insert_with(ModalSelect::new);
        let trigger = modal_select_trigger(
            &self.p,
            select,
            id,
            Some(label),
            "Choose",
            self.busy,
            move |this: &mut Self, _, cx| {
                for (k, s) in &mut this.selects {
                    if *k == id {
                        s.toggle(selected)
                    } else {
                        s.close()
                    }
                }
                cx.notify()
            },
            cx,
        );
        let popup = modal_select_menu(
            &self.p,
            select,
            id,
            &labels,
            selected,
            move |this: &mut Self, i, _, cx| {
                let Some((v, _)) = items.get(i) else { return };
                this.selects.get_mut(id).unwrap().close();
                match id {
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
                        this.screen = "";
                        this.edit.clear()
                    }
                    "section" | "test" | "preview" => this.aux[id] = json!(v),
                    "mode" => this.draft["config"]["mode"] = json!(v),
                    _ => {
                        if let Some(r) = this.draft.pointer_mut(&this.edit) {
                            r[id] = json!(v);
                            if id == "agent" {
                                r["model"] = json!("")
                            }
                            if id == "agent" || id == "model" {
                                r["effort"] = json!("")
                            }
                        }
                    }
                }
                this.reset();
                cx.notify()
            },
            move |this, _, cx| {
                this.selects.get_mut(id).unwrap().close();
                cx.notify()
            },
            window,
            cx,
        );
        if popup.is_some() {
            self.overlay = popup
        }
        h_flex()
            .w_full()
            .on_children_prepainted(capture_child_bounds(select.trigger_bounds.clone(), 0))
            .child(trigger)
            .into_any_element()
    }
    fn machines(&self, inherit: bool) -> Choices {
        let m = &self.data["computers"];
        let name = |v: &Value| {
            let r = pick(&m["rows"], "id", v);
            if r.is_null() {
                if v.is_null() {
                    "Not set".into()
                } else {
                    format!("{} · offline", text(v))
                }
            } else {
                format!(
                    "{}{}",
                    text(&r["name"]),
                    if r["available"] == true {
                        ""
                    } else {
                        " · unavailable"
                    }
                )
            }
        };
        let mut items = vec![];
        if inherit {
            items.push(("".into(), "Use Everything else".into()))
        }
        items.push((
            "default".into(),
            format!("Default computer · {}", name(&m["host"])),
        ));
        items.push((
            "main".into(),
            format!("Main machine · {}", name(&m["main"])),
        ));
        items.extend(
            rows(&m["rows"])
                .iter()
                .map(|r| (text(&r["id"]), format!("Pin to {}", name(&r["id"])))),
        );
        items
    }
    fn choice(&self, r: &Value) -> (String, String) {
        let fb = &self.draft["config"]["fallback"];
        let model = if text(&r["agent"]).is_empty() { fb } else { r };
        let a = pick(&self.data["agents"], "agentId", &model["agent"]);
        let m = pick(&a["models"], "value", &model["model"]);
        let name = if text(&model["agent"]).is_empty() {
            "Shared work settings".into()
        } else if text(&model["model"]).is_empty() {
            text(&a["name"])
        } else if m.is_null() {
            format!("{} · unavailable", text(&model["model"]))
        } else {
            text(&m["label"])
        };
        let mut id = text(&r["computer"]);
        if id.is_empty() {
            id = text(&fb["computer"])
        }
        if id.is_empty() {
            id = "default".into()
        }
        (
            format!("{name}  {}", text(&model["effort"])),
            self.machines(false)
                .into_iter()
                .find(|p| p.0 == id)
                .map(|p| p.1)
                .unwrap_or_else(|| format!("{id} · unavailable")),
        )
    }

    fn rules(&mut self, w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = self.p;
        let mut body = v_flex().gap_3();
        let cfg = self.draft["config"].clone();
        let rules = rows(&cfg["rules"]);
        if self.screen == "try" {
            let mut options: Choices = rules
                .iter()
                .enumerate()
                .map(|(i, r)| (i.to_string(), format!("{}  {}", i + 1, text(&r["when"]))))
                .collect();
            options.push(("fallback".into(), "Everything else".into()));
            options.push(("follow".into(), "Implement the approved design".into()));
            let key = text(&self.aux["test"]);
            body=body.child(self.note("Choose the first case that fits. The coordinator makes this choice for new tasks.")).child(self.menu("test",options,key.clone(),w,cx));
            if key == "follow" {
                body=body.child("Continue with the original designer in the same thread. If unavailable, keep the work waiting until you choose a replacement.")
            } else {
                let r = key
                    .parse::<usize>()
                    .ok()
                    .and_then(|i| rules.get(i))
                    .unwrap_or(&cfg["fallback"]);
                let (m, c) = self.choice(r);
                body = body.child(format!("{m}  ·  {c}")).child(self.note(
                    "A one-time pick takes priority. The target checks availability before launch.",
                ))
            }
            return body
                .child(self.btn("list", "Back to rules", false, |t, _| t.go(""), cx))
                .into_any_element();
        }
        if !self.edit.is_empty() {
            let fallback = self.edit.ends_with("fallback");
            let r = self.draft.pointer(&self.edit).unwrap().clone();
            let i = self
                .edit
                .rsplit('/')
                .next()
                .unwrap()
                .parse::<usize>()
                .unwrap_or(0);
            if !fallback {
                body = body.child("When the task is about").child(self.field(
                    &format!("{}/when", self.edit),
                    text(&r["when"]),
                    w,
                    cx,
                ))
            } else {
                body = body.child("Everything else")
            }
            let agents = &self.data["agents"];
            let a = pick(agents, "agentId", &r["agent"]);
            let m = pick(&a["models"], "value", &r["model"]);
            let mut opts = vec![(
                "".into(),
                if fallback {
                    "Shared work settings".into()
                } else {
                    "Use Everything else".into()
                },
            )];
            opts.extend(
                rows(agents)
                    .iter()
                    .map(|a| (text(&a["agentId"]), text(&a["name"]))),
            );
            body = body
                .child("Agent")
                .child(self.menu("agent", opts, text(&r["agent"]), w, cx));
            if !a.is_null() {
                let mut opts = vec![("".into(), "Agent default".into())];
                opts.extend(
                    rows(&a["models"])
                        .iter()
                        .map(|v| (text(&v["value"]), text(&v["label"]))),
                );
                body =
                    body.child("Model")
                        .child(self.menu("model", opts, text(&r["model"]), w, cx));
                if !rows(&m["efforts"]).is_empty() {
                    let mut opts = vec![("".into(), "Model default".into())];
                    opts.extend(
                        rows(&m["efforts"])
                            .iter()
                            .map(|v| (text(&v["value"]), text(&v["label"]))),
                    );
                    body = body.child("Effort").child(self.menu(
                        "effort",
                        opts,
                        text(&r["effort"]),
                        w,
                        cx,
                    ));
                }
            }
            let mut machine = text(&r["computer"]);
            if fallback && machine.is_empty() {
                machine = "default".into()
            }
            body=body.child("Computer").child(self.menu("computer",self.machines(!fallback),machine,w,cx)).child(self.note("Default follows this coordinator. Main follows Ghostex. A pinned computer stays fixed."));
            let mut actions = h_flex().gap_2();
            if !fallback {
                for (id, label, step) in [("up", "Move up", -1), ("down", "Move down", 1)] {
                    if let Some(j) = i.checked_add_signed(step).filter(|j| *j < rules.len()) {
                        actions = actions.child(self.btn(
                            id,
                            label,
                            false,
                            move |t, _| {
                                t.draft["config"]["rules"]
                                    .as_array_mut()
                                    .unwrap()
                                    .swap(i, j);
                                t.edit = format!("/config/rules/{j}");
                                t.reset()
                            },
                            cx,
                        ))
                    }
                }
                actions = actions.child(self.btn(
                    "remove",
                    "Remove",
                    false,
                    move |t, _| {
                        t.draft["config"]["rules"].as_array_mut().unwrap().remove(i);
                        t.edit.clear();
                        t.reset()
                    },
                    cx,
                ))
            }
            return body
                .child(actions.child(div().flex_1()).child(self.btn(
                    "back",
                    "Back to rules",
                    false,
                    |t, _| {
                        t.edit.clear();
                        t.reset()
                    },
                    cx,
                )))
                .into_any_element();
        }
        let mut bar = h_flex().gap_2().child(self.btn(
            "add",
            "+ Add case",
            false,
            |t, _| {
                let rules = t.draft["config"]["rules"].as_array_mut().unwrap();
                t.edit = format!("/config/rules/{}", rules.len());
                rules.push(json!({"when":"","agent":"","model":"","effort":"","computer":""}));
                t.reset()
            },
            cx,
        ));
        if !self.fresh() {
            bar = bar.child(self.btn("ask", "Ask agent", false, |t, _| t.go("ask"), cx))
        }
        body = body.child(bar.child(div().flex_1()).child(self.btn(
            "try",
            "Try thread",
            false,
            |t, _| t.go("try"),
            cx,
        )));
        let mut list = v_flex()
            .w_full()
            .rounded_lg()
            .overflow_hidden()
            .border_1()
            .border_color(p.hairline)
            .bg(p.panel);
        for (i, r) in rules.iter().chain([&cfg["fallback"]]).enumerate() {
            let (model, computer) = self.choice(r);
            let last = i == rules.len();
            let label = if last {
                "Everything else".into()
            } else {
                format!("{:02}   {}", i + 1, text(&r["when"]))
            };
            list = list.child(
                h_flex()
                    .id(("case", i))
                    .w_full()
                    .cursor_pointer()
                    .hover(move |s| s.bg(p.raised_hover))
                    .px_3()
                    .py_4()
                    .gap_2()
                    .border_b_1()
                    .border_color(p.hairline)
                    .child(div().flex_1().min_w_0().child(label))
                    .child(div().w(px(187.)).child(model))
                    .child(div().w(px(185.)).text_color(p.muted).child(computer))
                    .child("›")
                    .on_click(cx.listener(move |t, _, _, cx| {
                        t.edit = if last {
                            "/config/fallback".into()
                        } else {
                            format!("/config/rules/{i}")
                        };
                        t.reset();
                        cx.notify()
                    })),
            );
        }
        body.child(list)
            .child(
                self.note(
                    "First match wins for new work. Follow-ups stay with their original worker.",
                ),
            )
            .child(self.note("Unavailable picks wait for you. No automatic substitutions."))
            .into_any_element()
    }
    fn editor(&mut self, w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = self.p;
        let d = self.data["defaults"].clone();
        let c = self.draft["config"].clone();
        let mut body = v_flex().gap_3();
        match self.screen {
            "saveAs" => return body.child("Profile name")
                  .child(self.field("@name",text(&self.aux["name"]),w,cx))
                  .child(self.note("Copies rules, prompts and checks. Goal, instructions, memory and first message stay private."))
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
                changes("",&self.data["draft"],&self.draft,&mut diff);
                body=body.child(self.note(if self.proposal{"Proposed by your coordinator. Nothing has been applied."}else{"Only this coordinator will change."}));
                for (k,a,b) in diff{
                    body=body.child(v_flex().rounded_md().bg(p.panel).p_3().gap_1().child(k)
                       .child(self.note(format!("Before   {a}")))
                       .child(div().text_color(p.success).child(format!("After      {b}"))));
                }
                return body.into_any_element()
            }
            _=>{}
        }
        match self.tab {
            0 => return self.rules(w, cx),
            1 => {
                body = body
                    .child("Goal")
                    .child(self.field("/goal", text(&self.draft["goal"]), w, cx))
                    .child("Standing instructions")
                    .child(self.field("/instructions", text(&self.draft["instructions"]), w, cx))
            }
            2 => {
                body = body.child(
                    self.note("Private to this coordinator. Profiles never include memory."),
                );
                for (i, v) in rows(&self.draft["memory"].clone()).iter().enumerate() {
                    body = body.child(
                        h_flex()
                            .gap_2()
                            .child(div().flex_1().child(self.field(
                                &format!("/memory/{i}"),
                                text(v),
                                w,
                                cx,
                            )))
                            .child(
                                div()
                                    .id(("delete-note", i))
                                    .px_2()
                                    .cursor_pointer()
                                    .text_color(p.destructive)
                                    .child("Remove")
                                    .on_click(cx.listener(move |t, _, _, cx| {
                                        t.draft["memory"].as_array_mut().unwrap().remove(i);
                                        t.reset();
                                        cx.notify()
                                    })),
                            ),
                    );
                }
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
                body = body.child(self.menu(
                    "mode",
                    vec![
                        ("".into(), format!("Inherit · {}", text(&d["mode"]))),
                        ("ghostex".into(), "Ghostex".into()),
                        ("custom".into(), "Custom coordinator".into()),
                    ],
                    text(&c["mode"]),
                    w,
                    cx,
                ));
                if effective(&c, &d, "mode") == "custom" {
                    body = body
                        .child("Custom prompt")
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
                        body = body
                            .child(self.menu("section", options, id.clone(), w, cx))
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
                    }
                    body = body
                        .child("Additional rules")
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
                    .child(text(&d["firstLine"]));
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
                        .child(text(&self.draft["firstRequest"]))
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
                for (k, label) in CHECKS {
                    let value = if c[k].is_null() {
                        "inherit"
                    } else if c[k] == true {
                        "on"
                    } else {
                        "off"
                    };
                    body = body.child(h_flex().justify_between().child(label).child(
                        div().w(px(200.)).child(self.menu(
                            k,
                            vec![
                                ("inherit".into(), format!("Inherit · {}", summary(&d[k]))),
                                ("on".into(), "On".into()),
                                ("off".into(), "Off".into()),
                            ],
                            value.into(),
                            w,
                            cx,
                        )),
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
                if self.aux["preview"] == "Worker" {
                    body = body.child(text(&self.aux["worker"]))
                } else {
                    body = body
                        .child(text(&self.draft["goal"]))
                        .child(text(&self.draft["instructions"]))
                        .child(text(&self.aux["guide"]))
                }
            }
        }
        body.into_any_element()
    }
}
impl ModalCornerClose for ControlPanel {
    fn close_from_corner(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if !self.busy {
            (self.host)(PanelAction::Close, cx)
        }
    }
}
impl Render for ControlPanel {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.p;
        let mut head = h_flex()
            .w_full()
            .pr_6()
            .gap_3()
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(17.))
                    .child("Control panel"),
            )
            .child(self.note(if self.fresh() {
                "New coordinator"
            } else {
                "Running coordinator"
            }))
            .child(div().flex_1());
        let dirty = self.data["draft"] != self.draft;
        let pending = self.data["pending"]["id"].is_string() && !self.proposal;
        let mut body = h_flex().items_start().w_full().gap_5().min_h(px(460.));
        let mut footer = h_flex().w_full().gap_2();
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
                    head = head.child(
                        div()
                            .w(px(210.))
                            .child(self.menu("profile", items, current, w, cx)),
                    )
                }
                head =
                    head.child(self.btn("save-as", "Save as…", false, |t, _| t.go("saveAs"), cx));
            }
            let mut rail = v_flex()
                .w(px(186.))
                .flex_shrink_0()
                .gap_1()
                .bg(p.panel)
                .p_2()
                .rounded_lg();
            for (i, title) in TABS.iter().enumerate() {
                if [0, 3, 6].contains(&i) {
                    rail = rail.child(
                        self.note(match i {
                            0 => "Coordinator",
                            3 => "Instructions",
                            _ => "Advanced",
                        })
                        .pl_2()
                        .pt_2(),
                    )
                }
                let active = i == self.tab && self.screen != "review";
                let label = if i == 2 {
                    format!("Memory     {}", rows(&self.draft["memory"]).len())
                } else {
                    title.to_string()
                };
                rail = rail.child(
                    div()
                        .id(("tab", i))
                        .rounded_md()
                        .px_2()
                        .py_2()
                        .cursor_pointer()
                        .bg(if active { p.raised_hover } else { p.panel })
                        .text_color(if active { p.foreground } else { p.muted })
                        .hover(move |s| s.bg(p.raised_hover))
                        .child(label)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if this.busy {
                                return;
                            }
                            this.tab = i;
                            this.edit.clear();
                            this.go("");
                            if i == 7 {
                                this.request("preview", cx)
                            }
                            cx.notify()
                        })),
                );
            }
            let title = match self.screen {
                "review" => "Review changes",
                "saveAs" => "Save as profile",
                "try" => "Try a thread",
                "ask" => "Ask agent",
                _ => TABS[self.tab],
            };
            let mut content = v_flex().flex_1().min_w_0().gap_4().child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(19.))
                    .child(title),
            );
            if pending {
                let stale = self.data["pending"]["revision"] != self.data["revision"];
                let mut line = h_flex()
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
            content = content.child(self.editor(w, cx));
            body = body.child(rail).child(content);
            footer = footer
                .child(self.note(if self.fresh() {
                    "Applies when you start this coordinator."
                } else {
                    "This coordinator only · Active work continues."
                }))
                .child(div().flex_1());
            if self.screen == "review" {
                footer = footer
                    .child(self.btn("back-review", "Back", false, |t, _| t.go(""), cx))
                    .child(self.btn(
                        "apply",
                        if self.fresh() {
                            "Use for launch"
                        } else {
                            "Apply changes"
                        },
                        true,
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
                        t.edit.clear();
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
        }
        if self.busy {
            head = head.child(self.note("Working…"))
        }
        let mut top = v_flex().gap_2().child(head);
        if !self.error.is_empty() {
            top = top.child(
                h_flex()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .text_color(p.destructive)
                            .child(self.error.clone()),
                    )
                    .child(self.btn(
                        "reload",
                        "Discard and reload",
                        false,
                        |t, cx| t.request("read", cx),
                        cx,
                    )),
            )
        }
        modal_shell_scrolling(
            &p,
            "coordinator-controls",
            "control-body",
            &self.focus,
            &self.fit,
            |this: &mut Self, e, w, cx| {
                if e.keystroke.key == "escape" {
                    this.close_from_corner(w, cx)
                }
            },
            top.into_any_element(),
            body.into_any_element(),
            Some(footer.into_any_element()),
            self.overlay.take(),
            cx,
        )
    }
}
