//! The values a project can have of its own, with the shared one used where it has none: what runs
//! in its new worktrees, its extra docs folder and, while Beads is on, its ticket key and Beads
//! folder. A repository's own setup file (`/api/projectFile`) is a third place the worktree command
//! can come from.
use super::super::super::fields::{Wait, keep_answer, last_answer};
use super::super::super::palette::SettingsPalette;
use super::super::super::store::{post_store_message, store_gxserver_rpc};
use super::items::ProjectItem;
use super::value_row::{
    EditRow, RowControls, TextKind, TextSpec, ValueRow, ValueState, edit_row, first_line,
    page_action, row_button, save_button, value_row_until_read,
};
use super::{PAGE, ProjectsTab};
use gpui::{AnyElement, Context, SharedString, Window};
use serde_json::{Value, json};
use std::time::Duration;

/// How long a saved value may take to come back in the project list before the row says it didn't
/// save. Longer than the save itself may take (10 seconds).
const SAVE_ANSWER: Duration = Duration::from_secs(15);
const FILE_TIMEOUT: Duration = Duration::from_secs(15);
/// The longest project name a Save button carries.
const LONGEST_NAME: usize = 22;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum OwnValue {
    WorktreeCommand,
    DocsFolder,
    TicketKey,
    BeadsFolder,
}

/// `value.toUpperCase().replace(/[^A-Z0-9]/gu, '')` limited to `maxLength={3}`.
fn ticket_key(value: &str) -> String {
    value
        .to_uppercase()
        .chars()
        .filter(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit())
        .take(3)
        .collect()
}

impl OwnValue {
    /// The values a project shows: Beads' two only while the extension is on.
    pub(super) fn shown(beads_on: bool) -> &'static [Self] {
        if beads_on {
            &[
                Self::WorktreeCommand,
                Self::DocsFolder,
                Self::TicketKey,
                Self::BeadsFolder,
            ]
        } else {
            &[Self::WorktreeCommand, Self::DocsFolder]
        }
    }

    /// Its row in the settings catalog (packages/settings-catalog/src/pages/projects.rs).
    pub(super) fn row_key(self) -> &'static str {
        match self {
            Self::WorktreeCommand => "worktreeCommand",
            Self::DocsFolder => "docsDirectory",
            Self::TicketKey => "ticketKey",
            Self::BeadsFolder => "beadsDirectory",
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::WorktreeCommand => "Run in new worktrees",
            Self::DocsFolder => "Extra docs folder",
            Self::TicketKey => "Ticket key",
            Self::BeadsFolder => "Beads folder",
        }
    }

    fn help(self) -> &'static str {
        match self {
            Self::WorktreeCommand => {
                "Runs in the folder of every new worktree of this project before an agent starts in it, for example to install what the project needs or copy its .env file."
            }
            Self::DocsFolder => {
                "One more folder the Files view shows for this project, beside the project's own docs. It can be anywhere on this computer."
            }
            Self::TicketKey => {
                "The three letters in front of this project's ticket numbers on the board."
            }
            Self::BeadsFolder => {
                "Where this project's tickets are kept (its .beads folder). With none, it is the project's own folder."
            }
        }
    }

    fn placeholder(self) -> &'static str {
        match self {
            Self::WorktreeCommand => "bun install",
            Self::DocsFolder => "~/Documents/notes",
            Self::TicketKey => "ZMX",
            Self::BeadsFolder => "~/code/my-repo/.beads",
        }
    }

    /// The line of a row with no value, own or shared.
    fn nothing(self) -> &'static str {
        match self {
            Self::WorktreeCommand => "Nothing yet",
            Self::DocsFolder | Self::TicketKey => "None",
            Self::BeadsFolder => "In the project's own folder",
        }
    }

    fn add_label(self) -> &'static str {
        match self {
            Self::WorktreeCommand => "Add command",
            Self::DocsFolder | Self::BeadsFolder => "Add folder",
            Self::TicketKey => "Add key",
        }
    }

    pub(super) fn saved(self, project: &ProjectItem) -> &str {
        match self {
            Self::WorktreeCommand => &project.worktree_command,
            Self::DocsFolder => &project.docs_directory,
            Self::TicketKey => &project.beads_display_key,
            Self::BeadsFolder => &project.beads_directory,
        }
        .trim()
    }

    /// The setting every project shares.
    pub(super) fn shared_key(self) -> &'static str {
        match self {
            Self::WorktreeCommand => "globalWorktreeCommand",
            Self::DocsFolder => "globalDocsDirectory",
            Self::TicketKey => "globalBeadsDisplayKey",
            Self::BeadsFolder => "globalBeadsDirectory",
        }
    }

    fn save_message(self, project_id: &str, value: &str) -> Value {
        match self {
            Self::WorktreeCommand => {
                json!({ "type": "setProjectWorktreeCommand", "projectId": project_id, "command": value })
            }
            Self::DocsFolder => {
                json!({ "type": "setProjectDocsDirectory", "projectId": project_id, "directory": value })
            }
            Self::TicketKey => {
                json!({ "type": "setProjectBeadsDisplayKey", "projectId": project_id, "displayKey": value })
            }
            Self::BeadsFolder => {
                json!({ "type": "setProjectBeadsDirectory", "projectId": project_id, "directory": value })
            }
        }
    }

    fn text_spec(self) -> TextSpec<'static> {
        TextSpec {
            kind: match self {
                Self::WorktreeCommand => TextKind::Lines,
                Self::TicketKey => TextKind::Line {
                    width: Some(96.0),
                    secret: false,
                },
                Self::DocsFolder | Self::BeadsFolder => TextKind::Line {
                    width: None,
                    secret: false,
                },
            },
            placeholder: self.placeholder(),
            normalize: (self == Self::TicketKey).then_some(ticket_key as fn(&str) -> String),
        }
    }
}

/// A saved value the project list doesn't show yet. The row shows it at once.
pub(super) struct ValueOnItsWay {
    text: String,
    /// The value it replaces, which comes back when the save fails.
    before: String,
    number: u64,
}

/// A repository's own setup file (server/src/project_file.rs).
#[derive(Clone, Debug, PartialEq)]
pub(super) struct SetupFile {
    name: String,
    command: String,
    trusted: bool,
}

fn setup_file(answer: &Value) -> Option<SetupFile> {
    let file = answer.get("file").filter(|file| file.is_object())?;
    let command = file
        .get("setup")
        .and_then(Value::as_array)?
        .iter()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>()
        .join("\n");
    (!command.trim().is_empty()).then(|| SetupFile {
        name: file
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        command,
        trusted: answer.get("trusted").and_then(Value::as_bool) == Some(true),
    })
}

fn setup_file_key(project_id: &str) -> String {
    format!("setupFile:{project_id}")
}

/// "Save for Ghostex", or "Save for this project" when the name is too long for a button.
pub(super) fn save_for_project_label(project: &ProjectItem) -> SharedString {
    if project.name.is_empty() || project.name.chars().count() > LONGEST_NAME {
        return ghostex_i18n::tr("Save for this project").to_string().into();
    }
    let name = crate::app::screenshot_mode::masked_string(project.name.clone());
    ghostex_i18n::tr_args("Save for {project}", &[("project", &name)]).into()
}

impl ProjectsTab {
    /// This project's own value: the one just saved, else the project list's.
    pub(super) fn own_value(&self, project: &ProjectItem, value: OwnValue) -> String {
        self.on_their_way
            .get(&(project.project_id.clone(), value))
            .map(|save| save.text.clone())
            .unwrap_or_else(|| value.saved(project).to_string())
    }

    /// Saves `text` as this project's own value; an empty one goes back to the shared one.
    pub(super) fn save_own_value(
        &mut self,
        project: &ProjectItem,
        value: OwnValue,
        text: &str,
        cx: &mut Context<Self>,
    ) {
        let text = text.trim();
        if self.own_value(project, value) == text {
            return;
        }
        self.save_number += 1;
        let number = self.save_number;
        let key = (project.project_id.clone(), value);
        self.on_their_way.insert(
            key.clone(),
            ValueOnItsWay {
                text: text.to_string(),
                before: value.saved(project).to_string(),
                number,
            },
        );
        post_store_message(
            &self.store,
            value.save_message(&project.project_id, text),
            cx,
        );
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SAVE_ANSWER).await;
            let _ = this.update(cx, |tab, cx| tab.give_up_on_save(&key, number, cx));
        })
        .detach();
    }

    fn give_up_on_save(&mut self, key: &(String, OwnValue), number: u64, cx: &mut Context<Self>) {
        if self.on_their_way.get(key).map(|save| save.number) != Some(number) {
            return;
        }
        let Some(save) = self.on_their_way.remove(key) else {
            return;
        };
        let shown = super::items::projects_from_hud(self.store.read(cx).hud())
            .iter()
            .find(|project| project.project_id == key.0)
            .map(|project| key.1.saved(project).to_string());
        // A value the server wrote its own way (a trimmed folder) did save.
        if shown.as_deref() == Some(save.before.as_str()) {
            self.toast_error(
                &ghostex_i18n::tr_args(
                    "Couldn't save {setting}",
                    &[("setting", ghostex_i18n::tr(key.1.label()))],
                ),
                "The old value is back. Try again.",
                cx,
            );
        }
        cx.notify();
    }

    /// Forgets the saves the project list shows by now.
    pub(super) fn settle_saves(&mut self, projects: &[ProjectItem]) {
        self.on_their_way.retain(|(project_id, value), save| {
            projects
                .iter()
                .find(|project| &project.project_id == project_id)
                .is_some_and(|project| value.saved(project) != save.text)
        });
    }

    /// Reads whether the project's folder has a setup file, once per project each time the page
    /// opens. What it said the last time shows until then.
    pub(super) fn read_setup_file(&mut self, project_id: &str, cx: &mut Context<Self>) {
        if !self.store.read(cx).request().gxserver_rpc_available
            || !self.setup_files_asked.insert(project_id.to_string())
        {
            return;
        }
        self.setup_files_wait = Wait::begin(cx);
        let id = project_id.to_string();
        if let Some(file) = last_answer(PAGE, None, &setup_file_key(&id)) {
            self.setup_files.insert(id.clone(), file);
        }
        let this = cx.weak_entity();
        store_gxserver_rpc(
            &self.store.clone(),
            "/api/projectFile",
            json!({ "projectId": id, "action": "status" }),
            FILE_TIMEOUT,
            move |result, cx| {
                let _ = this.update(cx, |tab, cx| {
                    tab.setup_files_read.insert(id.clone());
                    match result {
                        Ok(answer) => {
                            let file = setup_file(&answer);
                            keep_answer(PAGE, None, &setup_file_key(&id), file.clone());
                            tab.setup_files.insert(id, file);
                        }
                        Err(_) => {
                            tab.setup_files.insert(id, None);
                        }
                    }
                    cx.notify();
                });
            },
            cx,
        );
    }

    /// The row of one value of `project`. `several`: there are other projects to share it with.
    pub(super) fn own_value_row(
        &mut self,
        p: &SettingsPalette,
        project: &ProjectItem,
        several: bool,
        value: OwnValue,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let own = self.own_value(project, value);
        let shared = self
            .store
            .read(cx)
            .string(value.shared_key())
            .trim()
            .to_string();
        let file = (value == OwnValue::WorktreeCommand)
            .then(|| self.setup_files.get(&project.project_id).cloned().flatten())
            .flatten();
        let key = format!("{}:{}", project.project_id, value.row_key());
        // With one project and nothing shared, there is no "only here" to tell apart.
        let several = several || !shared.is_empty();
        if self.typed(&key).is_some() {
            return self.own_value_edit(
                p, project, several, value, &key, own, shared, &file, window, cx,
            );
        }
        // Until the setup file is read it may still change the value of a project without its own,
        // and whether there is something to go back to.
        let unread = value == OwnValue::WorktreeCommand
            && self.setup_files_asked.contains(&project.project_id)
            && !self.setup_files.contains_key(&project.project_id)
            && (own.is_empty() || shared.is_empty());
        let from_file = file.as_ref().filter(|file| file.trusted && own.is_empty());
        let (shown, mut state) = if !own.is_empty() {
            (own.clone(), several.then_some(ValueState::OnlyHere))
        } else if let Some(file) = from_file {
            (file.command.clone(), Some(ValueState::OwnFile))
        } else if !shared.is_empty() {
            (shared.clone(), Some(ValueState::Shared))
        } else {
            (String::new(), None)
        };
        let mut line = if shown.is_empty() && unread {
            String::new()
        } else if shown.is_empty() {
            ghostex_i18n::tr(value.nothing()).to_string()
        } else {
            first_line(&shown)
        };
        if let Some(file) = &file
            && own.is_empty()
        {
            let words = if file.trusted {
                "{value} · from {file}"
            } else {
                "{value} · {file} isn't trusted yet"
            };
            line = ghostex_i18n::tr_args(words, &[("value", &line), ("file", &file.name)]);
        }
        let full = (!shown.is_empty()).then(|| shown.clone());
        let mut controls = Vec::new();
        if !own.is_empty() {
            let project = project.clone();
            let falls_back = !shared.is_empty() || file.as_ref().is_some_and(|file| file.trusted);
            controls.push(row_button(
                p,
                format!("{key}-put-back"),
                if falls_back { "Put back" } else { "Remove" },
                false,
                move |tab, _window, cx| tab.save_own_value(&project, value, "", cx),
                cx,
            ));
        }
        // An earlier visit's file is only shown.
        let read = from_file.is_none() || self.setup_files_read.contains(&project.project_id);
        let waiting = self.setup_files_wait.off(read, false, cx);
        controls.push({
            let (key, seed) = (key.clone(), shown.clone());
            row_button(
                p,
                format!("{key}-change"),
                if shown.is_empty() {
                    value.add_label()
                } else {
                    "Change"
                },
                waiting,
                move |tab, _window, cx| tab.open_text(&key, seed.clone(), cx),
                cx,
            )
        });
        let mut may_come: Vec<RowControls> = Vec::new();
        if unread && own.is_empty() {
            let change = row_button(p, format!("{key}-room"), "Change", false, |_, _, _| {}, cx);
            may_come.push((Some(ValueState::OwnFile), vec![change]));
        } else if unread {
            // Whether its first button says Put back or Remove: it comes with the answer.
            let known = controls.split_off(1);
            let change = row_button(p, format!("{key}-room"), "Change", false, |_, _, _| {}, cx);
            controls.push(change);
            may_come.push((state.take(), std::mem::replace(&mut controls, known)));
        }
        value_row_until_read(
            p,
            ValueRow {
                key: key.into(),
                label: value.label().into(),
                help: Some(value.help().into()),
                value: line,
                full,
                state,
                controls,
            },
            may_come,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn own_value_edit(
        &mut self,
        p: &SettingsPalette,
        project: &ProjectItem,
        several: bool,
        value: OwnValue,
        key: &str,
        own: String,
        shared: String,
        file: &Option<SetupFile>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let field = self.text_field(p, key, value.text_spec(), window, cx);
        let empty = self.typed(key).is_none_or(|text| text.is_empty());
        let save = {
            let (project, key) = (project.clone(), key.to_string());
            page_action(move |tab, _window, cx| {
                if let Some(text) = tab.typed(&key) {
                    tab.save_own_value(&project, value, &text, cx);
                }
                tab.close_text(&key, cx);
            })
        };
        let mut buttons = Vec::new();
        // The project's own file comes before the shared command, so sharing it from here would
        // change every project but this one.
        let file_wins = file.as_ref().is_some_and(|file| file.trusted);
        if several && !file_wins {
            let (project, owner) = (project.clone(), key.to_string());
            buttons.push(save_button(
                p,
                format!("{key}-save-shared"),
                "Save for every project",
                false,
                empty && shared.is_empty(),
                page_action(move |tab, _window, cx| {
                    if let Some(text) = tab.typed(&owner) {
                        tab.save_setting(value.shared_key(), text, cx);
                        tab.save_own_value(&project, value, "", cx);
                    }
                    tab.close_text(&owner, cx);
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
            empty && own.is_empty(),
            save.clone(),
            cx,
        ));
        let cancel = {
            let key = key.to_string();
            page_action(move |tab, _window, cx| tab.close_text(&key, cx))
        };
        let note = (several && !shared.is_empty())
            .then(|| ghostex_i18n::tr_args("Shared: {value}", &[("value", &first_line(&shared))]));
        edit_row(
            p,
            EditRow {
                key: key.to_string().into(),
                label: value.label().into(),
                help: Some(value.help().into()),
                fields: vec![field],
                note,
                cancel,
                save,
                enter_is_a_new_line: value == OwnValue::WorktreeCommand,
                buttons,
            },
            cx,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_setup_file_counts_only_with_a_command_in_it() {
        let status = |setup: Value, trusted: bool| json!({ "file": { "name": ".cursor/worktrees.json", "setup": setup }, "trusted": trusted });
        assert_eq!(setup_file(&json!({ "file": null, "trusted": false })), None);
        assert_eq!(setup_file(&status(json!([]), true)), None);
        let file = setup_file(&status(json!(["pnpm install", "cp ../.env ."]), true)).unwrap();
        assert_eq!(file.command, "pnpm install\ncp ../.env .");
        assert!(file.trusted);
    }
}
