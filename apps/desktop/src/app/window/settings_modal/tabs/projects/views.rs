//! The custom views on a project's page, one row each: what the view opens in this project and
//! whether that is the project's own choice. Change opens its fields in the row (the address, or
//! the command, folder and ready address of a view that runs one), saved into
//! `customViews[..].projectBindings[projectId]`; a view shown only in picked projects has a switch
//! that saves at once. The views themselves are made in Settings > Extensions.
use super::super::super::super::native_modal_kit::*;
use super::super::super::fields::{
    FieldStates, RowCardTone, row_card, settings_text_input, switch_control, toggle_from_row,
};
use super::super::super::palette::SettingsPalette;
use super::ProjectsTab;
use super::items::{ProjectItem, parent_of};
use super::value_row::{
    EditRow, ValueRow, ValueState, edit_row, first_line, page_action, row_button, save_button,
    value_row,
};
use gpui::{
    AnyElement, Context, IntoElement, ParentElement as _, SharedString, Styled as _, Window, div,
    px,
};
use gpui_component::{h_flex, v_flex};
use serde_json::{Map, Value, json};

type Binding = Map<String, Value>;

/// The fields of one view open for editing.
#[derive(Clone, Debug, Default)]
pub(super) struct ViewDraft {
    binding: Binding,
    /// What the fields held when they opened.
    seeded: Binding,
    /// Why Save refused: the address isn't a complete one.
    error: String,
    focus: bool,
}

/// A custom view with a source, as the settings store it.
struct SourceView {
    id: String,
    name: String,
    url: String,
    /// It shows only in the projects picked for it (`projectIds`).
    only_picked: bool,
    kind: String,
    destination: String,
    discovery: String,
    command: String,
    cwd: String,
    readiness_url: String,
    value: Value,
}

fn text(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

/// The views with a `source` (`views.filter((view) => view.source)`).
fn source_views(custom_views: &Value) -> Vec<SourceView> {
    custom_views
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|view| {
            let source = view.get("source").filter(|source| source.is_object())?;
            Some(SourceView {
                id: text(view, "id"),
                name: text(view, "name"),
                url: text(view, "url"),
                only_picked: text(view, "availability") == "selected",
                kind: text(source, "kind"),
                destination: text(source, "destination"),
                discovery: text(source, "discovery"),
                command: text(source, "command"),
                cwd: text(source, "cwd"),
                readiness_url: text(source, "readinessUrl"),
                value: view.clone(),
            })
        })
        .collect()
}

impl SourceView {
    fn binding(&self, project_id: &str) -> Binding {
        self.value
            .get("projectBindings")
            .and_then(|bindings| bindings.get(project_id))
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default()
    }

    /// What a worktree takes over from its project, unless that project keeps it to itself.
    fn inherited(&self, parent: Option<&ProjectItem>) -> Binding {
        parent
            .map(|parent| self.binding(&parent.project_id))
            .filter(|binding| binding.get("inherit") != Some(&json!(false)))
            .unwrap_or_default()
    }

    fn on_in(&self, project_id: &str) -> bool {
        !self.only_picked
            || self
                .value
                .get("projectIds")
                .and_then(Value::as_array)
                .is_some_and(|ids| ids.iter().any(|id| id.as_str() == Some(project_id)))
    }

    /// The fields its editor shows: `(binding key, label, what it is with none, help)`.
    fn fields(&self) -> Vec<(&'static str, &'static str, String, Option<&'static str>)> {
        if self.kind == "website" {
            return vec![
                if matches!(self.destination.as_str(), "project" | "fixed") {
                    let empty = if self.url.is_empty() {
                        "https://example.com".to_string()
                    } else {
                        self.url.clone()
                    };
                    (
                        "url",
                        "Address",
                        empty,
                        Some("The exact page to open: a project, a workspace or a filtered list."),
                    )
                } else {
                    (
                        "repositoryUrl",
                        "Repository address",
                        "The GitHub repository it finds by itself".to_string(),
                        None,
                    )
                },
            ];
        }
        let command = if self.discovery == "storybook" {
            "Finds the Storybook script by itself".to_string()
        } else {
            self.command.clone()
        };
        let mut fields = vec![
            ("command", "Command", command, None),
            (
                "cwd",
                "Folder it runs in",
                self.cwd.clone(),
                Some("Inside the project, for example one package of several."),
            ),
        ];
        if self.kind == "dev-server" {
            let ready = if self.readiness_url.is_empty() {
                "Found from the Storybook script".to_string()
            } else {
                self.readiness_url.clone()
            };
            fields.push((
                "readinessUrl",
                "Address it opens when it is ready",
                ready,
                Some(
                    "With the port from this project's command, or {port} here and in the command.",
                ),
            ));
        }
        fields
    }
}

fn binding_text(binding: &Binding, key: &str) -> String {
    binding
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string()
}

fn starts_with_project(binding: &Binding) -> Option<bool> {
    binding.get("startOnProjectOpen").and_then(Value::as_bool)
}

/// `binding` without what changes nothing: empty texts, the usual "use it in worktrees", and a
/// start switch set the way it is anyway.
fn meaningful(binding: &Binding, inherited: &Binding) -> Binding {
    binding
        .iter()
        .filter(|(key, value)| match key.as_str() {
            "inherit" => **value == json!(false),
            "startOnProjectOpen" => {
                value.as_bool() != Some(starts_with_project(inherited).unwrap_or(false))
            }
            _ => value.as_str().is_none_or(|text| !text.trim().is_empty()),
        })
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}

/// The views `project` sets its own way, as `(id, name)`.
pub(super) fn changed_views(
    custom_views: &Value,
    parent: Option<&ProjectItem>,
    project: &ProjectItem,
) -> Vec<(String, String)> {
    source_views(custom_views)
        .into_iter()
        .filter(|view| {
            view.on_in(&project.project_id)
                && !meaningful(&view.binding(&project.project_id), &view.inherited(parent))
                    .is_empty()
        })
        .map(|view| (view.id, view.name))
        .collect()
}

/// `normalizeCustomViewUrl`: a complete HTTP or HTTPS URL with a host.
fn is_complete_url(candidate: &str) -> bool {
    url::Url::parse(candidate.trim()).is_ok_and(|url| {
        matches!(url.scheme(), "http" | "https")
            && url.host_str().is_some_and(|host| !host.is_empty())
    })
}

/// `customViews` with view `view_id` changed by `change`.
fn with_view(
    custom_views: &Value,
    view_id: &str,
    change: impl Fn(&mut Map<String, Value>),
) -> Value {
    let mut views = custom_views.as_array().cloned().unwrap_or_default();
    for view in &mut views {
        if view.get("id").and_then(Value::as_str) == Some(view_id)
            && let Some(view) = view.as_object_mut()
        {
            change(view);
        }
    }
    Value::Array(views)
}

/// The views with this project's `binding` for `view_id`; an empty one is taken out.
fn with_binding(custom_views: &Value, view_id: &str, project_id: &str, binding: &Binding) -> Value {
    with_view(custom_views, view_id, |view| {
        let mut bindings = view
            .get("projectBindings")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        if binding.is_empty() {
            bindings.remove(project_id);
        } else {
            bindings.insert(project_id.to_string(), Value::Object(binding.clone()));
        }
        view.insert("projectBindings".to_string(), Value::Object(bindings));
    })
}

/// The views with `view_id` shown in this project or not.
fn with_picked(custom_views: &Value, view_id: &str, project_id: &str, picked: bool) -> Value {
    with_view(custom_views, view_id, |view| {
        let mut ids: Vec<Value> = view
            .get("projectIds")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        ids.retain(|id| id.as_str() != Some(project_id));
        if picked {
            ids.push(json!(project_id));
        }
        view.insert("projectIds".to_string(), Value::Array(ids));
    })
}

/// An address the way a person reads it: no `https://`, no slash at the end.
fn short_url(url: &str) -> String {
    url.trim_start_matches("https://")
        .trim_start_matches("http://")
        .trim_end_matches('/')
        .to_string()
}

/// The line under a view's name: what it opens here.
fn view_line(view: &SourceView, own: &Binding, inherited: &Binding) -> String {
    let (key, _, with_none, _) = view.fields().remove(0);
    let set = [binding_text(own, key), binding_text(inherited, key)]
        .into_iter()
        .find(|text| !text.is_empty());
    if view.kind == "website" {
        return match set {
            Some(url) => short_url(&url),
            None if key == "url" && view.url.is_empty() => {
                ghostex_i18n::tr("No address yet").to_string()
            }
            None if key == "url" => short_url(&view.url),
            None => ghostex_i18n::tr(&with_none).to_string(),
        };
    }
    let runs = first_line(&set.unwrap_or_else(|| ghostex_i18n::tr(&with_none).to_string()));
    if view.kind != "dev-server" {
        return runs;
    }
    let starts = starts_with_project(own)
        .or_else(|| starts_with_project(inherited))
        .unwrap_or(false);
    ghostex_i18n::tr_args(
        if starts {
            "{command} · starts when the project opens"
        } else {
            "{command} · starts when you open it"
        },
        &[("command", &runs)],
    )
}

fn draft_key(project_id: &str, view_id: &str) -> String {
    format!("{project_id}:view:{view_id}")
}

fn field_id(key: &str, field: &str) -> SharedString {
    format!("projects-edit-{key}-{field}").into()
}

impl ProjectsTab {
    fn save_views(&mut self, views: Value, cx: &mut Context<Self>) {
        self.store.update(cx, |store, cx| {
            store.update_setting("customViews", views, cx)
        });
    }

    fn close_view(&mut self, key: &str, cx: &mut Context<Self>) {
        self.view_drafts.remove(key);
        let fields = format!("projects-edit-{key}-");
        self.fields
            .texts
            .retain(|id, _| !id.starts_with(fields.as_str()));
        cx.notify();
    }

    /// Fields of a view changed and not saved yet.
    pub(super) fn holds_view_draft(&self) -> bool {
        self.view_drafts
            .values()
            .any(|draft| draft.binding != draft.seeded)
    }

    /// Takes this project's own choices for `views` away.
    pub(super) fn put_views_back(
        &mut self,
        views: &[String],
        project_id: &str,
        cx: &mut Context<Self>,
    ) {
        if views.is_empty() {
            return;
        }
        let before = self.store.read(cx).value("customViews");
        let after = views.iter().fold(before, |all, view_id| {
            with_binding(&all, view_id, project_id, &Binding::new())
        });
        self.save_views(after, cx);
    }

    /// Saves the open fields of a view, once every address in them is complete.
    fn save_view(
        &mut self,
        key: &str,
        view_id: &str,
        project_id: &str,
        inherited: &Binding,
        cx: &mut Context<Self>,
    ) {
        let Some(draft) = self.view_drafts.get_mut(key) else {
            return;
        };
        let incomplete = ["url", "repositoryUrl"].iter().any(|field| {
            let url = binding_text(&draft.binding, field);
            !url.is_empty() && !is_complete_url(&url)
        });
        if incomplete {
            draft.error = "It has to start with http:// or https://.".to_string();
            cx.notify();
            return;
        }
        let binding = meaningful(&draft.binding, inherited);
        let views = with_binding(
            &self.store.read(cx).value("customViews"),
            view_id,
            project_id,
            &binding,
        );
        self.save_views(views, cx);
        self.close_view(key, cx);
    }

    /// The rows of the Views group.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn view_rows(
        &mut self,
        p: &SettingsPalette,
        projects: &[ProjectItem],
        project: &ProjectItem,
        alone: bool,
        custom_views: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let parent = parent_of(projects, project);
        source_views(custom_views)
            .iter()
            .map(|view| {
                let inherited = view.inherited(parent);
                let key = draft_key(&project.project_id, &view.id);
                if self.view_drafts.contains_key(&key) {
                    self.view_edit(
                        p,
                        view,
                        project,
                        parent.is_some(),
                        inherited,
                        &key,
                        window,
                        cx,
                    )
                } else {
                    self.view_row(p, view, project, alone, &inherited, &key, cx)
                }
            })
            .collect()
    }

    #[allow(clippy::too_many_arguments)]
    fn view_row(
        &mut self,
        p: &SettingsPalette,
        view: &SourceView,
        project: &ProjectItem,
        alone: bool,
        inherited: &Binding,
        key: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let on = view.on_in(&project.project_id);
        let own = view.binding(&project.project_id);
        let changed = on && !meaningful(&own, inherited).is_empty();
        let mut controls = Vec::new();
        if changed {
            let (view_id, project_id) = (view.id.clone(), project.project_id.clone());
            controls.push(row_button(
                p,
                format!("{key}-put-back"),
                "Put back",
                false,
                move |tab, _window, cx| {
                    tab.put_views_back(std::slice::from_ref(&view_id), &project_id, cx)
                },
                cx,
            ));
        }
        if on {
            let (key, own) = (key.to_string(), own.clone());
            controls.push(row_button(
                p,
                format!("{key}-change"),
                "Change",
                false,
                move |tab, _window, cx| {
                    tab.view_drafts.insert(
                        key.clone(),
                        ViewDraft {
                            binding: own.clone(),
                            seeded: own.clone(),
                            error: String::new(),
                            focus: true,
                        },
                    );
                    cx.notify();
                },
                cx,
            ));
        }
        let mut press = None;
        if view.only_picked {
            // The buttons beside the switch are not part of its row-wide press.
            if !controls.is_empty() {
                let buttons = h_flex().items_center().gap(px(12.0)).children(controls);
                controls = vec![click_shield(buttons)];
            }
            let (view_id, project_id) = (view.id.clone(), project.project_id.clone());
            let switch = switch_control(
                p,
                SharedString::from(format!("{key}-switch")),
                view.name.clone(),
                on,
                false,
                None,
                move |tab: &mut Self, next, _window, cx| {
                    let views = with_picked(
                        &tab.store.read(cx).value("customViews"),
                        &view_id,
                        &project_id,
                        next,
                    );
                    tab.save_views(views, cx);
                },
                cx,
            );
            let (switch, toggle) = switch.into_row_parts();
            controls.push(switch);
            press = Some(toggle);
        }
        let state = if alone || !on {
            None
        } else if changed {
            Some(ValueState::OnlyHere)
        } else {
            Some(ValueState::Shared)
        };
        let row = value_row(
            p,
            ValueRow {
                key: key.to_string().into(),
                label: view.name.clone().into(),
                help: None,
                value: if on {
                    view_line(view, &own, inherited)
                } else {
                    ghostex_i18n::tr("Off in this project").to_string()
                },
                full: None,
                state,
                controls,
            },
        );
        match press {
            Some(toggle) => {
                toggle_from_row(p, SharedString::from(format!("{key}-toggle")), row, toggle)
            }
            None => row,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn view_edit(
        &mut self,
        p: &SettingsPalette,
        view: &SourceView,
        project: &ProjectItem,
        worktree: bool,
        inherited: Binding,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let draft = self
            .view_drafts
            .get_mut(key)
            .map(|draft| {
                let shown = draft.clone();
                draft.focus = false;
                shown
            })
            .unwrap_or_default();
        let mut fields: Vec<AnyElement> = Vec::new();
        for (index, (field, label, with_none, help)) in view.fields().into_iter().enumerate() {
            let placeholder = Some(binding_text(&inherited, field))
                .filter(|text| !text.is_empty())
                .unwrap_or(with_none);
            let owner = key.to_string();
            let state = FieldStates::text_state(
                self,
                &field_id(key, field),
                &binding_text(&draft.binding, field),
                Some(ghostex_i18n::tr(&placeholder)),
                move |tab: &mut Self, typed, _window, cx| {
                    if let Some(draft) = tab.view_drafts.get_mut(&owner)
                        && binding_text(&draft.binding, field) != typed.trim()
                    {
                        draft.binding.insert(field.to_string(), json!(typed));
                        draft.error.clear();
                        cx.notify();
                    }
                },
                window,
                cx,
            );
            if index == 0 && draft.focus {
                state.update(cx, |input, cx| {
                    input.focus(window, cx);
                    let end = input.value().len();
                    input.set_selected_range(end..end, cx);
                });
            }
            let input = settings_text_input(p, &state, None, false, window, cx);
            fields.push(labelled_field(p, label, help, input));
            if index == 0 && !draft.error.is_empty() {
                fields.push(
                    row_card(
                        format!("{key}-error"),
                        RowCardTone::Error,
                        "Address isn't complete",
                    )
                    .body(draft.error.clone())
                    .render(p),
                );
            }
        }
        if view.kind == "dev-server" {
            let starts = starts_with_project(&draft.binding)
                .or_else(|| starts_with_project(&inherited))
                .unwrap_or(false);
            fields.push(self.view_switch(
                p,
                key,
                "startOnProjectOpen",
                "Start when the project opens",
                starts,
                cx,
            ));
        }
        // Only a project has worktrees to hand its choices to.
        if !worktree {
            let used = draft.binding.get("inherit") != Some(&json!(false));
            fields.push(self.view_switch(p, key, "inherit", "Use in its worktrees too", used, cx));
        }
        let save = {
            let (key, view_id, project_id) =
                (key.to_string(), view.id.clone(), project.project_id.clone());
            page_action(move |tab, _window, cx| {
                tab.save_view(&key, &view_id, &project_id, &inherited, cx)
            })
        };
        let button = save_button(
            p,
            format!("{key}-save"),
            "Save",
            true,
            false,
            save.clone(),
            cx,
        );
        let cancel = {
            let key = key.to_string();
            page_action(move |tab, _window, cx| tab.close_view(&key, cx))
        };
        edit_row(
            p,
            EditRow {
                key: key.to_string().into(),
                label: view.name.clone().into(),
                help: None,
                fields,
                note: None,
                cancel,
                save,
                enter_is_a_new_line: false,
                buttons: vec![button],
            },
            cx,
        )
    }

    fn view_switch(
        &mut self,
        p: &SettingsPalette,
        key: &str,
        field: &'static str,
        label: &'static str,
        on: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let owner = key.to_string();
        let switch = switch_control(
            p,
            SharedString::from(format!("{key}-{field}-switch")),
            label,
            on,
            false,
            None,
            move |tab: &mut Self, next, _window, cx| {
                if let Some(draft) = tab.view_drafts.get_mut(&owner) {
                    draft.binding.insert(field.to_string(), json!(next));
                    cx.notify();
                }
            },
            cx,
        );
        let (switch, toggle) = switch.into_row_parts();
        let row = h_flex()
            .w_full()
            .min_h(px(32.0))
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .child(field_label(p, label))
            .child(switch)
            .into_any_element();
        toggle_from_row(p, SharedString::from(format!("{key}-{field}")), row, toggle)
    }
}

fn field_label(p: &SettingsPalette, label: &str) -> gpui::Div {
    div()
        .min_w_0()
        .text_size(px(13.0))
        .line_height(px(18.0))
        .text_color(hsla(p.foreground))
        .child(ghostex_i18n::tr(label).to_string())
}

/// A field of an open view under its label, with a quiet line under it when it needs one.
fn labelled_field(
    p: &SettingsPalette,
    label: &str,
    help: Option<&'static str>,
    input: AnyElement,
) -> AnyElement {
    v_flex()
        .w_full()
        .gap(px(6.0))
        .child(field_label(p, label))
        .child(div().w_full().flex().child(input))
        .children(help.map(|help| {
            div()
                .text_size(px(12.0))
                .line_height(px(16.0))
                .text_color(hsla(p.muted))
                .child(ghostex_i18n::tr(help))
        }))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(id: &str) -> ProjectItem {
        ProjectItem {
            project_id: id.to_string(),
            ..Default::default()
        }
    }

    fn views(binding: Value) -> Value {
        json!([{
            "id": "v1", "name": "Components", "availability": "matching",
            "projectBindings": { "p1": binding },
            "source": { "kind": "dev-server" },
        }])
    }

    #[test]
    fn only_a_choice_that_changes_something_counts() {
        let changed = |binding| changed_views(&views(binding), None, &project("p1")).len();
        assert_eq!(changed(json!({})), 0);
        assert_eq!(
            changed(json!({ "command": " ", "inherit": true, "startOnProjectOpen": false })),
            0
        );
        assert_eq!(changed(json!({ "command": "bun run stories" })), 1);
        assert_eq!(changed(json!({ "inherit": false })), 1);
        assert_eq!(changed(json!({ "startOnProjectOpen": true })), 1);
    }

    #[test]
    fn putting_a_view_back_takes_only_this_project_out() {
        let both = json!([{
            "id": "v1",
            "projectBindings": { "p1": { "url": "https://a.example" }, "p2": { "url": "https://b.example" } },
        }]);
        let after = with_binding(&both, "v1", "p1", &Binding::new());
        assert_eq!(
            after[0]["projectBindings"],
            json!({ "p2": { "url": "https://b.example" } })
        );
    }

    #[test]
    fn a_picked_view_is_listed_once() {
        let once = with_picked(&json!([{ "id": "v1" }]), "v1", "p1", true);
        let twice = with_picked(&once, "v1", "p1", true);
        assert_eq!(twice[0]["projectIds"], json!(["p1"]));
        let off = with_picked(&twice, "v1", "p1", false);
        assert_eq!(off[0]["projectIds"], json!([]));
    }
}
