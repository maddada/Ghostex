//! A project's Linear key row: whose key its Linear tickets come through, and a field for its own
//! (`/api/setLinearApiKey`; `/api/readWorkModeStatus` says which keys exist, never their values;
//! `/api/readWorkspaces` names the workspace whose key it falls back to). Every project shows it:
//! Issues Workflow has no per-project switch and does not need Workspaces (CDXC:WorkMode
//! 2026-10-24 in server/src/work_mode/project.rs).
//!
//! CDXC:WorkMode 2026-10-09 DECISION:
//! User: the Linear key is a "shared key, overridable per project".
//! SEE-ALSO: server/src/server/route_http/work_mode.rs, server/src/work_mode/credentials.rs
//! (project → workspace → shared lookup), settings_modal/tabs/workspaces.rs (the workspace key row).
use super::super::super::fields::{keep_answer, last_answer};
use super::super::super::palette::SettingsPalette;
use super::super::super::store::store_gxserver_rpc;
use super::items::{ProjectItem, parent_of};
use super::own_values::save_for_project_label;
use super::value_row::{
    EditRow, RowControls, TextKind, TextSpec, ValueRow, ValueState, edit_row, page_action,
    row_button, save_button, value_row_until_read,
};
use super::{PAGE, ProjectsTab};
use gpui::{AnyElement, Context, SharedString, Window};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::time::Duration;

const RPC_TIMEOUT: Duration = Duration::from_secs(15);
/// Checking a Linear key is a call to Linear.
const LINEAR_KEY_TIMEOUT: Duration = Duration::from_secs(30);
const DEFAULT_WORKSPACE_ID: &str = "personal";
pub(super) const LABEL: &str = "Linear key";
const HELP: &str = "Lets Ghostex show and update this project's Linear tickets. You make one in Linear, under Settings → Security & access → Personal API keys. A project without its own uses its workspace's key, else the one every project shares.";

/// What the Linear key row reads from gxserver and what it is saving.
#[derive(Default)]
pub(super) struct LinearKeys {
    requested: bool,
    reading: bool,
    /// The last read failed and nothing is known; it stays so until one answers.
    failed: bool,
    /// The keys weren't known when what is on screen was opened (the list, or a project).
    pub(super) came_late: bool,
    /// `linearKeys` from `/api/readWorkModeStatus`.
    keys: Option<Value>,
    /// This visit's own reads answered: `keys`, and `names_read` the workspace names, which say
    /// where a shared key goes. Until then what an earlier visit knew is only drawn.
    own_keys: bool,
    names_read: bool,
    /// Workspace names by id, from `/api/readWorkspaces`.
    workspace_names: HashMap<String, String>,
    /// The projects whose key Linear is checking.
    checking: HashSet<String>,
    /// The Linear account a key was saved for, per project, from this session's saves.
    accounts: HashMap<String, String>,
}

impl LinearKeys {
    /// What an earlier visit read, until this one's read answers.
    pub(super) fn last_known() -> Self {
        let keys: Option<Value> = last_answer(PAGE, None, "linearKeys");
        Self {
            came_late: keys.is_none(),
            keys,
            workspace_names: last_answer(PAGE, None, "workspaceNames").unwrap_or_default(),
            ..Default::default()
        }
    }

    pub(super) fn unread(&self) -> bool {
        self.keys.is_none()
    }

    /// Takes a read of the keys. Known ones make way when this visit never could read them.
    fn take_keys(&mut self, keys: Option<Value>) {
        self.reading = false;
        if keys.is_some() {
            self.own_keys = true;
            self.keys = keys;
        } else if !self.own_keys {
            self.keys = None;
        }
        self.failed = self.keys.is_none();
    }
}

/// Whose key a project without its own uses.
#[derive(Clone, Debug, PartialEq, Eq)]
enum SharedKey {
    Workspace { id: String, name: Option<String> },
    EveryProject,
}

impl SharedKey {
    /// Where "Save for every project" puts a key.
    fn params(&self) -> Value {
        match self {
            Self::Workspace { id, .. } => json!({ "workspaceId": id }),
            Self::EveryProject => json!({}),
        }
    }

    fn line(&self) -> String {
        match self {
            Self::Workspace {
                name: Some(name), ..
            } => ghostex_i18n::tr_args("The {workspace} workspace's key", &[("workspace", name)]),
            Self::Workspace { name: None, .. } => {
                ghostex_i18n::tr("Its workspace's key").to_string()
            }
            Self::EveryProject => ghostex_i18n::tr("The key every project uses").to_string(),
        }
    }

    fn save_label(&self) -> SharedString {
        match self {
            Self::Workspace {
                name: Some(name), ..
            } => {
                ghostex_i18n::tr_args("Save for every {workspace} project", &[("workspace", name)])
                    .into()
            }
            Self::Workspace { name: None, .. } => "Save for its workspace".into(),
            Self::EveryProject => "Save for every project".into(),
        }
    }
}

fn edit_key(project_id: &str) -> String {
    format!("{project_id}:linearKey")
}

impl ProjectsTab {
    /// Reads which Linear keys exist and the workspace names, once per page and after each save.
    pub(super) fn read_linear_keys(&mut self, cx: &mut Context<Self>) {
        self.linear.requested = true;
        if !self.store.read(cx).request().gxserver_rpc_available {
            self.linear.take_keys(None);
            return;
        }
        self.linear.reading = true;
        let this = cx.weak_entity();
        store_gxserver_rpc(
            &self.store.clone(),
            "/api/readWorkModeStatus",
            json!({}),
            RPC_TIMEOUT,
            move |result, cx| {
                let _ = this.update(cx, |tab, cx| {
                    // Which keys exist, never the keys.
                    let keys = result
                        .ok()
                        .and_then(|result| result.get("linearKeys").cloned());
                    if let Some(keys) = &keys {
                        keep_answer(PAGE, None, "linearKeys", keys.clone());
                    }
                    tab.linear.take_keys(keys);
                    cx.notify();
                });
            },
            cx,
        );
        let this = cx.weak_entity();
        store_gxserver_rpc(
            &self.store.clone(),
            "/api/readWorkspaces",
            json!({}),
            RPC_TIMEOUT,
            move |result, cx| {
                let _ = this.update(cx, |tab, cx| {
                    if result.is_err() && !tab.linear.names_read {
                        // Without names a project's own workspace counts.
                        tab.linear.workspace_names.clear();
                    }
                    tab.linear.names_read = true;
                    cx.notify();
                    if let Ok(result) = result {
                        let names: HashMap<String, String> = result
                            .pointer("/sidebarWorkspaces/workspaces")
                            .and_then(Value::as_object)
                            .into_iter()
                            .flatten()
                            .filter_map(|(id, workspace)| {
                                let name = workspace.get("name")?.as_str()?.trim();
                                (!name.is_empty()).then(|| (id.clone(), name.to_string()))
                            })
                            .collect();
                        keep_answer(PAGE, None, "workspaceNames", names.clone());
                        tab.linear.workspace_names = names;
                    }
                });
            },
            cx,
        );
    }

    /// Reads the keys the first time the page draws.
    pub(super) fn ensure_linear_keys(&mut self, cx: &mut Context<Self>) {
        if !self.linear.requested {
            self.read_linear_keys(cx);
        }
    }

    fn listed(&self, field: &str, id: &str) -> bool {
        self.linear
            .keys
            .as_ref()
            .and_then(|keys| keys.get(field))
            .and_then(Value::as_array)
            .is_some_and(|ids| ids.iter().any(|entry| entry.as_str() == Some(id)))
    }

    /// Whether the project has a Linear key of its own.
    pub(super) fn has_own_linear_key(&self, project_id: &str) -> bool {
        self.listed("projectOverrides", project_id)
    }

    /// The key a project without its own uses, in the order gxserver looks them up (its
    /// workspace's, then the shared one).
    fn shared_linear_key(
        &self,
        projects: &[ProjectItem],
        project: &ProjectItem,
    ) -> Option<SharedKey> {
        // A worktree uses its parent checkout's workspace, as gxserver does.
        let workspace_id = parent_of(projects, project)
            .and_then(|parent| parent.workspace_id.clone())
            .or_else(|| project.workspace_id.clone())
            .filter(|id| {
                self.linear.workspace_names.is_empty()
                    || self.linear.workspace_names.contains_key(id)
            })
            .unwrap_or_else(|| DEFAULT_WORKSPACE_ID.to_string());
        if workspace_id != DEFAULT_WORKSPACE_ID && self.listed("workspaces", &workspace_id) {
            return Some(SharedKey::Workspace {
                name: self.linear.workspace_names.get(&workspace_id).cloned(),
                id: workspace_id,
            });
        }
        let shared = self
            .linear
            .keys
            .as_ref()
            .and_then(|keys| keys.get("shared"))
            .and_then(Value::as_bool)
            == Some(true);
        shared.then_some(SharedKey::EveryProject)
    }

    /// Saves the typed key: as this project's own, or (`shared`) as the one it shares, after which
    /// its own one goes.
    fn save_typed_linear_key(
        &mut self,
        project_id: String,
        shared: Option<SharedKey>,
        cx: &mut Context<Self>,
    ) {
        let key = self.typed(&edit_key(&project_id)).unwrap_or_default();
        if key.is_empty() || !self.linear.checking.insert(project_id.clone()) {
            return;
        }
        cx.notify();
        let for_every_project = shared.is_some();
        let mut params = shared
            .map(|shared| shared.params())
            .unwrap_or_else(|| json!({ "projectId": project_id }));
        params["apiKey"] = json!(key);
        let this = cx.weak_entity();
        store_gxserver_rpc(
            &self.store.clone(),
            "/api/setLinearApiKey",
            params,
            LINEAR_KEY_TIMEOUT,
            move |result, cx| {
                let _ = this.update(cx, |tab, cx| {
                    tab.linear.checking.remove(&project_id);
                    match result {
                        Ok(result) => {
                            tab.close_text(&edit_key(&project_id), cx);
                            if for_every_project {
                                if tab.has_own_linear_key(&project_id) {
                                    tab.remove_own_linear_key(project_id, cx);
                                    return;
                                }
                            } else if let Some(account) = linear_account_label(&result) {
                                tab.linear.accounts.insert(project_id, account);
                            }
                        }
                        Err(error) => tab.toast_error("Couldn't save the Linear key", &error, cx),
                    }
                    tab.read_linear_keys(cx);
                    cx.notify();
                });
            },
            cx,
        );
    }

    /// Takes the project's own key away, so it uses the shared one again.
    pub(super) fn remove_own_linear_key(&mut self, project_id: String, cx: &mut Context<Self>) {
        self.linear.accounts.remove(&project_id);
        let this = cx.weak_entity();
        store_gxserver_rpc(
            &self.store.clone(),
            "/api/setLinearApiKey",
            json!({ "projectId": project_id, "apiKey": "" }),
            RPC_TIMEOUT,
            move |result, cx| {
                let _ = this.update(cx, |tab, cx| {
                    if let Err(error) = result {
                        tab.toast_error("Couldn't remove the Linear key", &error, cx);
                    }
                    tab.read_linear_keys(cx);
                });
            },
            cx,
        );
    }

    pub(super) fn linear_key_row(
        &mut self,
        p: &SettingsPalette,
        projects: &[ProjectItem],
        project: &ProjectItem,
        several: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let project_id = project.project_id.clone();
        let key = edit_key(&project_id);
        let shared = self.shared_linear_key(projects, project);
        let several = several || shared.is_some();
        if self.typed(&key).is_some() {
            return self.linear_key_edit(p, project, several, &key, shared, window, cx);
        }
        let own = self.has_own_linear_key(&project_id);
        let mut controls = Vec::new();
        let mut may_come: Vec<RowControls> = Vec::new();
        let (value, state) = if self.linear.keys.is_none() {
            if self.linear.failed {
                controls.push(row_button(
                    p,
                    format!("{key}-again"),
                    "Try again",
                    self.linear.reading,
                    |tab, _window, cx| {
                        tab.read_linear_keys(cx);
                        cx.notify();
                    },
                    cx,
                ));
                ("Ghostex couldn't read your keys".to_string(), None)
            } else {
                for (state, label) in [(None, "Add key"), (Some(ValueState::Shared), "Change")] {
                    let id = format!("{key}-room");
                    let button = row_button(p, id, label, false, |_, _, _| {}, cx);
                    may_come.push((state, vec![button]));
                }
                (String::new(), None)
            }
        } else if own {
            let line = match self.linear.accounts.get(&project_id) {
                Some(account) => account.clone(),
                None => "This project's own key".to_string(),
            };
            (line, several.then_some(ValueState::OnlyHere))
        } else if let Some(shared) = &shared {
            (shared.line(), Some(ValueState::Shared))
        } else {
            (
                "None yet. Linear tickets show once there is one.".to_string(),
                None,
            )
        };
        if self.linear.keys.is_some() {
            let read = self.linear.own_keys && self.linear.names_read;
            let waiting = self.wait.off(read, false, cx);
            if own {
                let project_id = project_id.clone();
                controls.push(row_button(
                    p,
                    format!("{key}-put-back"),
                    if shared.is_some() {
                        "Put back"
                    } else {
                        "Remove"
                    },
                    waiting,
                    move |tab, _window, cx| tab.remove_own_linear_key(project_id.clone(), cx),
                    cx,
                ));
            }
            let owner = key.clone();
            controls.push(row_button(
                p,
                format!("{key}-change"),
                if own || shared.is_some() {
                    "Change"
                } else {
                    "Add key"
                },
                waiting,
                move |tab, _window, cx| tab.open_text(&owner, String::new(), cx),
                cx,
            ));
        }
        value_row_until_read(
            p,
            ValueRow {
                key: key.into(),
                label: LABEL.into(),
                help: Some(HELP.into()),
                value: ghostex_i18n::tr(&value).to_string(),
                full: None,
                state,
                controls,
            },
            may_come,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn linear_key_edit(
        &mut self,
        p: &SettingsPalette,
        project: &ProjectItem,
        several: bool,
        key: &str,
        shared: Option<SharedKey>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let spec = TextSpec {
            kind: TextKind::Line {
                width: None,
                secret: true,
            },
            placeholder: "lin_api_…",
            normalize: None,
        };
        let field = self.text_field(p, key, spec, window, cx);
        let checking = self.linear.checking.contains(&project.project_id);
        let blocked = checking || self.typed(key).is_none_or(|text| text.is_empty());
        let save = {
            let project_id = project.project_id.clone();
            page_action(move |tab, _window, cx| {
                tab.save_typed_linear_key(project_id.clone(), None, cx)
            })
        };
        let mut buttons = Vec::new();
        if several {
            let target = shared.clone().unwrap_or(SharedKey::EveryProject);
            let project_id = project.project_id.clone();
            buttons.push(save_button(
                p,
                format!("{key}-save-shared"),
                target.save_label(),
                false,
                blocked,
                page_action(move |tab, _window, cx| {
                    tab.save_typed_linear_key(project_id.clone(), Some(target.clone()), cx)
                }),
                cx,
            ));
        }
        buttons.push(save_button(
            p,
            format!("{key}-save"),
            if several {
                save_for_project_label(project)
            } else {
                "Save".into()
            },
            true,
            blocked,
            save.clone(),
            cx,
        ));
        let note = if checking {
            Some(ghostex_i18n::tr("Checking the key with Linear…").to_string())
        } else {
            shared.map(|shared| {
                ghostex_i18n::tr_args("Shared: {value}", &[("value", &shared.line())])
            })
        };
        let cancel = {
            let key = key.to_string();
            page_action(move |tab, _window, cx| tab.close_text(&key, cx))
        };
        edit_row(
            p,
            EditRow {
                key: key.to_string().into(),
                label: LABEL.into(),
                help: Some(HELP.into()),
                fields: vec![field],
                note,
                cancel,
                save,
                enter_is_a_new_line: false,
                buttons,
            },
            cx,
        )
    }
}

/// "Name @ Organization" from a `/api/setLinearApiKey` answer.
fn linear_account_label(result: &Value) -> Option<String> {
    let account = result.get("account")?;
    let name = account.get("name").and_then(Value::as_str)?;
    let organization = account.get("organization").and_then(Value::as_str);
    Some(match organization {
        Some(organization) => format!("{name} @ {organization}"),
        None => name.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::LinearKeys;
    use serde_json::json;

    #[test]
    fn known_keys_make_way_when_the_first_read_fails() {
        let known = || LinearKeys {
            keys: Some(json!({ "shared": true })),
            ..Default::default()
        };
        let mut keys = known();
        keys.take_keys(None);
        assert!(keys.failed && keys.keys.is_none());

        // What this visit read itself stays when a later read fails.
        let mut keys = known();
        keys.take_keys(Some(json!({ "shared": false })));
        keys.take_keys(None);
        assert!(keys.own_keys && !keys.failed);
        assert_eq!(keys.keys, Some(json!({ "shared": false })));
    }
}
