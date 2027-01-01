//! What the library's buttons do: moving between views, reading and saving files, a skill's
//! mode, comparing and removing copies, adding skills and the one-click fixes. Each is one
//! gxserver call (server/src/agents_hub/), then the library is read again.
use super::model::*;
use super::window::{
    AddStep, GpuiAgentsHubModalWindow, HubAddDialog, HubDialog, HubFileState, LeftAt,
};
use gpui::{Context, FocusHandle, Focusable as _, Window, point, px};
use serde_json::{Value, json};
use std::time::Duration;

/// How long Add skill's search waits after the last keystroke.
const SEARCH_DELAY: Duration = Duration::from_millis(350);

/// The id the hook routes know an agent by (`hermes-agent` for Hermes).
fn hook_agent_id(agent_id: &str) -> &str {
    match agent_id {
        "hermes" => "hermes-agent",
        other => other,
    }
}

fn parse<T: serde::de::DeserializeOwned>(result: Result<Value, String>) -> Result<T, String> {
    result.and_then(|value| serde_json::from_value(value).map_err(|error| error.to_string()))
}

fn names_of(value: &Value) -> Vec<String> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

impl GpuiAgentsHubModalWindow {
    // ---- views ------------------------------------------------------------------------------

    /// Where the part on screen is among the views; `None` on Home.
    pub(crate) fn part_index(&self) -> Option<usize> {
        self.views.iter().rposition(HubView::is_part)
    }

    pub(crate) fn current_part(&self) -> &HubView {
        self.part_index()
            .and_then(|index| self.views.get(index))
            .unwrap_or(&HubView::Home)
    }

    /// Shows `view`: a part, something a part's list holds (its part comes along), or a page over the
    /// one on screen.
    pub(crate) fn open_view(&mut self, view: HubView, window: &mut Window, cx: &mut Context<Self>) {
        if view.is_part() {
            return self.show_in_part(view, None, window, cx);
        }
        let place = match &view {
            HubView::Skill(_) => Some((HubView::Skills { project: false }, view.clone())),
            HubView::BuiltInSkill(target) => {
                Some((HubView::BuiltIn(target.agent_id.clone()), view.clone()))
            }
            HubView::File(target) if target.place.is_none() => {
                let listed = self
                    .library
                    .as_ref()
                    .and_then(|library| library.instructions_at(&target.path))
                    .map(|file| HubFileTarget {
                        line: target.line,
                        ..file
                    });
                listed
                    .or_else(|| target.instructions.then(|| target.clone()))
                    .map(|file| (HubView::Instructions, HubView::File(file)))
            }
            _ => None,
        };
        match place {
            Some((part, view)) => self.show_in_part(part, Some(view), window, cx),
            None => self.push_view(view, window, cx),
        }
    }

    /// Shows `part` with `entry` picked, or with the first thing in its list. Home closes what is
    /// over it. An edited file asks first.
    ///
    /// Back goes to where the part was opened from: Home, or Needs attention.
    pub(crate) fn show_in_part(
        &mut self,
        part: HubView,
        entry: Option<HubView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if *self.current_part() == part && entry.as_ref() == Some(self.current_view()) {
            return;
        }
        if self.editor_dirty() {
            self.leaving_for = Some((part, entry));
            self.dialog = Some(HubDialog::Unsaved);
            cx.notify();
            return;
        }
        if part == HubView::Home {
            if self.views.len() > 1 {
                self.close_views(1, window, cx);
            }
            return;
        }
        let from_attention = entry.is_some() && *self.current_view() == HubView::Attention;
        let keep = if from_attention { self.views.len() } else { 1 };
        let changes = *self.current_part() != part;
        if self.views.len() == keep {
            let here = self.left_here(window, cx);
            self.left_at.push(here);
        } else {
            self.drop_views(keep, window, cx);
            self.left_at.truncate(keep);
        }
        self.views.push(part.clone());
        if part == HubView::Sharing {
            self.request_sync_report_if_needed(cx);
            self.ensure_sync_filter();
        }
        let entry = entry.or_else(|| {
            let library = self.library.as_ref()?;
            self.side_by_side(&part)
                .then(|| self.first_in_part(library, &part))?
        });
        if changes && self.query.trim().is_empty() {
            self.columns.list_scroll.set_offset(point(px(0.0), px(0.0)));
        }
        match entry {
            Some(entry) => self.push_view(entry, window, cx),
            None => self.arrive(window, cx),
        }
    }

    /// Picks the first thing in the list on screen when nothing is and there is room to show it
    /// beside it: once the library or the Hub's width is known, and when what was picked is gone.
    pub(crate) fn pick_first(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.columns_on() {
            return;
        }
        let first = self
            .library
            .as_ref()
            .filter(|_| self.current_view().has_list())
            .and_then(|library| self.first_in_part(library, self.current_view()));
        if let Some(first) = first {
            self.push_view(first, window, cx);
        }
    }

    /// A click on one of the strip's icons: the search was about what was on screen, so it ends.
    pub(crate) fn pick_part(&mut self, part: HubView, window: &mut Window, cx: &mut Context<Self>) {
        if !self.query.is_empty() && !self.editor_dirty() {
            self.query.clear();
            self.inputs
                .search
                .update(cx, |input, cx| input.set_value("", window, cx));
        }
        self.show_in_part(part, None, window, cx);
    }

    /// Puts `view` over the one on screen.
    pub(crate) fn push_view(&mut self, view: HubView, window: &mut Window, cx: &mut Context<Self>) {
        match &view {
            HubView::Skill(name) => self.load_skill(name.clone(), cx),
            HubView::File(target) => self.load_file(target.clone(), window, cx),
            HubView::BuiltInSkill(target) => self.load_reading(target, cx),
            _ => {}
        }
        let here = self.left_here(window, cx);
        self.left_at.push(here);
        self.views.push(view);
        self.arrive(window, cx);
    }

    fn left_here(&self, window: &Window, cx: &Context<Self>) -> LeftAt {
        LeftAt {
            scroll: self.page_scroll.offset(),
            focus: self.lasting_focus(window, cx),
        }
    }

    /// A new view starts at its top. What had the keyboard may leave the screen with the last one, and
    /// Escape would go with it; the strip and the list stay.
    fn arrive(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.columns_keep_keyboard(window) {
            self.focus_handle.focus(window, cx);
        }
        self.copied_at = None;
        self.page_scroll.set_offset(point(px(0.0), px(0.0)));
        cx.notify();
    }

    /// What has the keyboard, when Back can give it that again: a row the Hub keeps the handle of, or
    /// the search.
    fn lasting_focus(&self, window: &Window, cx: &Context<Self>) -> Option<FocusHandle> {
        let focused = window.focused(cx)?;
        let search = self.inputs.search.focus_handle(cx);
        let rows = self.row_focus.borrow();
        (focused == search || rows.values().any(|row| *row == focused)).then_some(focused)
    }

    /// Whether Back goes from what a list shows beside it to where the list was opened from.
    fn picked_beside_list(&self) -> bool {
        self.columns_on() && self.part_index() == self.views.len().checked_sub(2)
    }

    /// Whether the page on screen needs a way back drawn over it: the strip and the list beside it
    /// are the way back from what they opened.
    pub(crate) fn has_back(&self) -> bool {
        self.views.len() > 1 && !self.current_view().is_part() && !self.picked_beside_list()
    }

    /// Back one view; an edited file asks first.
    pub(crate) fn go_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editor_dirty() {
            self.leaving_for = None;
            self.dialog = Some(HubDialog::Unsaved);
            cx.notify();
            return;
        }
        self.pop_view(window, cx);
    }

    pub(crate) fn pop_view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let steps = if self.picked_beside_list() { 2 } else { 1 };
        if self.views.len() > steps {
            self.close_views(self.views.len() - steps, window, cx);
        }
    }

    /// Closes the views over the first `keep`, leaving the last of those as it was left.
    fn close_views(&mut self, keep: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.drop_views(keep, window, cx);
        // A skill's page shows what may have changed under it (a file saved, a copy replaced).
        if let Some(HubView::Skill(name)) = self.views.last().cloned() {
            self.load_skill(name, cx);
        }
        self.copied_at = None;
        // The view shows where it was left, with the keyboard on what opened the one above it.
        self.left_at.truncate(keep);
        let left = self.left_at.pop();
        let scroll = left.as_ref().map(|left| left.scroll);
        self.page_scroll
            .set_offset(scroll.unwrap_or_else(|| point(px(0.0), px(0.0))));
        left.and_then(|left| left.focus)
            .unwrap_or_else(|| self.focus_handle.clone())
            .focus(window, cx);
        cx.notify();
    }

    fn drop_views(&mut self, keep: usize, window: &mut Window, cx: &mut Context<Self>) {
        while self.views.len() > keep.max(1) {
            match self.views.pop() {
                Some(HubView::File(_)) => self.file = None,
                Some(HubView::BuiltInSkill(_)) => self.reading = None,
                Some(HubView::Sharing) => {
                    self.sync.reset_view();
                    self.sync_search
                        .update(cx, |input, cx| input.set_value("", window, cx));
                }
                _ => {}
            }
        }
    }

    pub(crate) fn close_dialog(&mut self, cx: &mut Context<Self>) {
        self.dialog = None;
        self.leaving_for = None;
        cx.notify();
    }

    /// Leaves the edited file for where the person was going when the Hub asked.
    pub(crate) fn leave_without_saving(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dialog = None;
        if let Some(editor) = self.editor.as_mut() {
            editor.dirty = false;
        }
        match self.leaving_for.take() {
            Some((part, entry)) => self.show_in_part(part, entry, window, cx),
            None => self.pop_view(window, cx),
        }
    }

    // ---- files ------------------------------------------------------------------------------

    fn load_file(&mut self, target: HubFileTarget, window: &mut Window, cx: &mut Context<Self>) {
        let HubFileTarget {
            path, line, place, ..
        } = target;
        self.file_openings += 1;
        let opening = self.file_openings;
        self.file = Some(HubFileState {
            opening,
            path: path.clone(),
            place: place.clone(),
            loading: true,
            ..HubFileState::default()
        });
        // The editor keeps the last file's text until this one's arrives: blank it now.
        if let Some(editor) = self.editor.as_ref() {
            let state = editor.state.clone();
            state.update(cx, |state, cx| state.set_value("", window, cx));
        }
        let params = self.with_project_at(place.as_ref(), json!({ "path": path }));
        self.rpc_at(
            place.as_ref(),
            "/api/readAgentsHubFile",
            params,
            move |this, result, window, cx| {
                let Some(file) = this.file.as_mut().filter(|file| file.opening == opening) else {
                    return;
                };
                file.loading = false;
                match result {
                    Ok(answer) => {
                        file.revision = answer["revision"].as_str().unwrap_or("").to_string();
                        file.exists = answer["exists"].as_bool().unwrap_or(false);
                        let content = answer["content"].as_str().unwrap_or("").to_string();
                        this.set_editor_text(&path, content, window, cx);
                        if let Some(line) = line {
                            this.show_editor_line(line, window, cx);
                        }
                    }
                    Err(error) => file.error = Some(error),
                }
            },
            cx,
        );
    }

    /// CDXC:AgentLauncher 2026-12-21 WHY:
    /// A save names the revision the file was opened at, so a change made on this computer (or from the phone) since then is never written over: gxserver answers with the file as it is now and the Hub shows both, and the person picks.
    pub(crate) fn save_file(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let (Some(file), Some(editor)) = (self.file.as_ref(), self.editor.as_ref()) else {
            return;
        };
        if file.saving || file.loading || file.error.is_some() {
            return;
        }
        let content = editor.state.read(cx).value().to_string();
        if content == editor.saved && file.exists {
            return;
        }
        let (path, opening) = (file.path.clone(), file.opening);
        let place = file.place.clone();
        let params = self.with_project_at(
            place.as_ref(),
            json!({
                "path": path,
                "content": content,
                "baseRevision": file.revision,
            }),
        );
        if let Some(file) = self.file.as_mut() {
            file.saving = true;
        }
        self.rpc_at(
            place.as_ref(),
            "/api/saveAgentsHubFile",
            params,
            move |this, result, _window, cx| {
                let Some(file) = this.file.as_mut().filter(|file| file.opening == opening) else {
                    return;
                };
                file.saving = false;
                match result {
                    Ok(answer) if answer["conflict"].as_bool() == Some(true) => {
                        file.conflict = Some((
                            answer["content"].as_str().unwrap_or("").to_string(),
                            answer["revision"].as_str().unwrap_or("").to_string(),
                        ));
                    }
                    Ok(answer) => {
                        file.revision = answer["revision"].as_str().unwrap_or("").to_string();
                        file.exists = true;
                        file.conflict = None;
                        if let Some(editor) = this.editor.as_mut() {
                            editor.saved = content;
                            editor.dirty = false;
                        }
                        this.reload(cx);
                    }
                    Err(error) => this.toast("warning", "Couldn't save the file", &error, cx),
                }
            },
            cx,
        );
        cx.notify();
    }

    /// The file changed on disk: write this text over it anyway.
    pub(crate) fn keep_my_version(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(file) = self.file.as_mut()
            && let Some((_, revision)) = file.conflict.take()
        {
            file.revision = revision;
        }
        self.save_file(window, cx);
    }

    /// The file changed on disk: drop this text and show the disk's.
    pub(crate) fn take_disk_version(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(file) = self.file.as_mut() else {
            return;
        };
        let Some((content, revision)) = file.conflict.take() else {
            return;
        };
        file.revision = revision;
        let path = file.path.clone();
        self.set_editor_text(&path, content, window, cx);
        cx.notify();
    }

    // ---- skills -----------------------------------------------------------------------------

    pub(crate) fn load_skill(&mut self, name: String, cx: &mut Context<Self>) {
        let params = self.with_project(json!({ "name": name }));
        self.rpc(
            "/api/readAgentsHubSkill",
            params,
            move |this, result, _window, _cx| {
                if *this.current_view() != HubView::Skill(name) {
                    return;
                }
                match parse::<HubSkillDetail>(result) {
                    Ok(detail) => this.skill_detail = Some(detail),
                    Err(_) => this.skill_detail = None,
                }
            },
            cx,
        );
    }

    /// When agents use the skill: `auto`, `typed` or `off`, for every agent or one.
    pub(crate) fn set_skill_mode(
        &mut self,
        name: String,
        mode: &'static str,
        agent_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if !self.busy.insert("mode".into()) {
            return;
        }
        let mut params = json!({ "name": name, "mode": mode });
        if let Some(agent_id) = agent_id {
            params["agentId"] = Value::String(agent_id);
        }
        let params = self.with_project(params);
        self.rpc(
            "/api/setAgentsHubSkillMode",
            params,
            move |this, result, _window, cx| {
                this.busy.remove("mode");
                match result {
                    Ok(answer) => {
                        let missed = names_of(&answer["notReached"]);
                        if !missed.is_empty() {
                            this.toast(
                                "info",
                                &format!("{} keep {name}", join_names(&missed)),
                                "They can't turn single skills off, so they still use it.",
                                cx,
                            );
                        }
                    }
                    Err(error) => {
                        this.toast("warning", &format!("Couldn't change {name}"), &error, cx)
                    }
                }
                this.load_skill(name, cx);
                this.reload(cx);
            },
            cx,
        );
        cx.notify();
    }

    pub(crate) fn open_compare(&mut self, skill: String, agent_id: String, cx: &mut Context<Self>) {
        self.dialog = Some(HubDialog::Compare {
            skill: skill.clone(),
            agent_id: agent_id.clone(),
            answer: None,
            error: None,
        });
        let params = self.with_project(json!({ "name": skill, "agentId": agent_id }));
        self.rpc(
            "/api/compareAgentsHubSkill",
            params,
            |this, result, _window, _cx| {
                if let Some(HubDialog::Compare { answer, error, .. }) = this.dialog.as_mut() {
                    match parse::<HubCompare>(result) {
                        Ok(compare) => *answer = Some(compare),
                        Err(message) => *error = Some(message),
                    }
                }
            },
            cx,
        );
        cx.notify();
    }

    /// Give `agent_id` the shared copy; its own goes to the backup folder.
    pub(crate) fn use_shared_copy(
        &mut self,
        skill: String,
        agent_id: String,
        cx: &mut Context<Self>,
    ) {
        if !self.busy.insert("useShared".into()) {
            return;
        }
        let agent_name = self
            .library
            .as_ref()
            .map_or_else(|| agent_id.clone(), |library| library.agent_name(&agent_id));
        let params = self.with_project(json!({ "name": skill, "agentId": agent_id }));
        self.rpc(
            "/api/useSharedAgentsHubSkill",
            params,
            move |this, result, _window, cx| {
                this.busy.remove("useShared");
                this.dialog = None;
                match result {
                    Ok(_) => this.toast(
                        "success",
                        &format!("{agent_name} uses the shared copy"),
                        "Its own copy is in a backup folder.",
                        cx,
                    ),
                    Err(error) => this.toast("warning", "Couldn't replace the copy", &error, cx),
                }
                this.load_skill(skill, cx);
                this.reload(cx);
            },
            cx,
        );
        cx.notify();
    }

    pub(crate) fn remove_skill(
        &mut self,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.busy.insert("remove".into()) {
            return;
        }
        let params = self.with_project(json!({ "name": name }));
        self.rpc(
            "/api/removeAgentsHubSkill",
            params,
            move |this, result, window, cx| {
                this.busy.remove("remove");
                this.dialog = None;
                match result {
                    Ok(_) => {
                        this.toast(
                            "success",
                            &format!("{name} removed"),
                            "It's in a backup folder, in case you want it back.",
                            cx,
                        );
                        if let Some(library) = this.library.as_mut() {
                            library.skills.retain(|skill| skill.name != name);
                        }
                        if *this.current_view() == HubView::Skill(name.clone()) {
                            this.close_views(this.views.len() - 1, window, cx);
                            this.pick_first(window, cx);
                        }
                    }
                    Err(error) => {
                        this.toast("warning", &format!("Couldn't remove {name}"), &error, cx)
                    }
                }
                this.reload(cx);
            },
            cx,
        );
        let _ = window;
        cx.notify();
    }

    // ---- needs attention and instructions ---------------------------------------------------

    /// A Needs attention row's button.
    pub(crate) fn run_problem_action(&mut self, problem: HubProblem, cx: &mut Context<Self>) {
        match problem.action.as_deref() {
            Some("repairHooks") => {
                let Some(agent_id) = problem.agent_id.clone() else {
                    return;
                };
                if !self.busy.insert(problem.id.clone()) {
                    return;
                }
                let id = problem.id.clone();
                self.rpc(
                    "/api/installAgentHooks",
                    json!({ "agentIds": [hook_agent_id(&agent_id)] }),
                    move |this, result, _window, cx| {
                        this.busy.remove(&id);
                        if let Err(error) = result {
                            this.toast("warning", "Couldn't set up the hooks", &error, cx);
                        }
                        this.reload(cx);
                    },
                    cx,
                );
            }
            Some("addClaudeImport") => self.dialog = Some(HubDialog::FixClaude(problem)),
            Some(action) => {
                let action = action.to_string();
                self.fix(action, None, cx);
            }
            None => {}
        }
        cx.notify();
    }

    /// One of gxserver's fixes (`/api/fixAgentsHubProblem`).
    pub(crate) fn fix(&mut self, action: String, id: Option<String>, cx: &mut Context<Self>) {
        self.fix_at(None, action, id, cx);
    }

    /// [`Self::fix`] on the computer `place` names.
    pub(crate) fn fix_at(
        &mut self,
        place: Option<&HubPlace>,
        action: String,
        id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if !self.busy.insert(action.clone()) {
            return;
        }
        let mut params = json!({ "action": action });
        if let Some(id) = id {
            params["id"] = Value::String(id);
        }
        let params = self.with_project_at(place, params);
        self.rpc_at(
            place,
            "/api/fixAgentsHubProblem",
            params,
            move |this, result, _window, cx| {
                this.busy.remove(&action);
                this.dialog = None;
                if let Err(error) = result {
                    this.toast("warning", "Couldn't fix it", &error, cx);
                }
                this.reload(cx);
            },
            cx,
        );
        cx.notify();
    }

    /// Rules for every project › Create: gxserver starts the file and points every agent at it,
    /// then it opens in the editor.
    pub(crate) fn create_every_project_rules(&mut self, cx: &mut Context<Self>) {
        let action = "createEveryProjectRules".to_string();
        if !self.busy.insert(action.clone()) {
            return;
        }
        self.rpc(
            "/api/fixAgentsHubProblem",
            json!({ "action": action }),
            move |this, result, window, cx| {
                this.busy.remove(&action);
                match result {
                    Ok(answer) => {
                        let failed = names_of(&answer["failed"]);
                        if let Some(first) = failed.first() {
                            this.toast("warning", "Some agents weren't set up", first, cx);
                        }
                        let readers = this
                            .library
                            .as_ref()
                            .map(|library| {
                                library
                                    .agents
                                    .iter()
                                    .map(|agent| agent.id.clone())
                                    .collect()
                            })
                            .unwrap_or_default();
                        let path = answer["path"].as_str().unwrap_or("").to_string();
                        this.open_view(
                            HubView::File(
                                HubEveryProject {
                                    path,
                                    readers,
                                    ..HubEveryProject::default()
                                }
                                .target(),
                            ),
                            window,
                            cx,
                        );
                    }
                    Err(error) => this.toast("warning", "Couldn't create the rules", &error, cx),
                }
                this.reload(cx);
            },
            cx,
        );
        cx.notify();
    }

    // ---- add a skill ------------------------------------------------------------------------

    pub(crate) fn open_add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for input in [
            self.inputs.add_query.clone(),
            self.inputs.add_link.clone(),
            self.inputs.new_name.clone(),
            self.inputs.new_description.clone(),
        ] {
            input.update(cx, |input, cx| input.set_value("", window, cx));
        }
        self.dialog = Some(HubDialog::Add(HubAddDialog::new()));
        let query = self.inputs.add_query.clone();
        query.update(cx, |input, cx| input.focus(window, cx));
        cx.notify();
    }

    pub(crate) fn add_dialog(&mut self) -> Option<&mut HubAddDialog> {
        match self.dialog.as_mut() {
            Some(HubDialog::Add(add)) => Some(add),
            _ => None,
        }
    }

    pub(crate) fn set_add_step(
        &mut self,
        step: AddStep,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(add) = self.add_dialog() {
            add.step = step;
            add.error = None;
        }
        let focus = match step {
            AddStep::Search => Some(self.inputs.add_query.clone()),
            AddStep::Link => Some(self.inputs.add_link.clone()),
            AddStep::Write => Some(self.inputs.new_name.clone()),
            AddStep::Review => None,
        };
        if let Some(input) = focus {
            input.update(cx, |input, cx| input.focus(window, cx));
        }
        cx.notify();
    }

    /// Searches once typing pauses.
    pub(crate) fn search_skills_soon(&mut self, query: String, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SEARCH_DELAY).await;
            let _ = this.update(cx, |this, cx| {
                if this.inputs.add_query.read(cx).value().as_ref() == query {
                    this.search_skills(query, cx);
                }
            });
        })
        .detach();
    }

    pub(crate) fn search_skills(&mut self, query: String, cx: &mut Context<Self>) {
        let query = query.trim().to_string();
        let Some(add) = self.add_dialog() else {
            return;
        };
        if query == add.searched && (add.searching || !add.results.is_empty()) {
            return;
        }
        add.searched = query.clone();
        if query.chars().count() < 2 {
            add.results.clear();
            add.searching = false;
            cx.notify();
            return;
        }
        add.searching = true;
        add.error = None;
        self.rpc(
            "/api/searchAgentsHubSkills",
            json!({ "query": query }),
            move |this, result, _window, _cx| {
                let Some(add) = this.add_dialog() else {
                    return;
                };
                if add.searched != query {
                    return;
                }
                add.searching = false;
                match result {
                    Ok(answer) => {
                        add.results =
                            serde_json::from_value(answer["results"].clone()).unwrap_or_default();
                    }
                    Err(error) => add.error = Some(error),
                }
            },
            cx,
        );
        cx.notify();
    }

    pub(crate) fn preview_result(&mut self, id: String, cx: &mut Context<Self>) {
        self.preview(json!({ "kind": "skillsSh", "id": id }), cx);
    }

    pub(crate) fn preview_link(&mut self, cx: &mut Context<Self>) {
        let url = self.inputs.add_link.read(cx).value().trim().to_string();
        if url.is_empty() {
            return;
        }
        self.preview(json!({ "kind": "url", "url": url }), cx);
    }

    fn preview(&mut self, source: Value, cx: &mut Context<Self>) {
        let Some(add) = self.add_dialog() else {
            return;
        };
        if add.previewing {
            return;
        }
        add.previewing = true;
        add.error = None;
        add.source = Some(source.clone());
        self.rpc(
            "/api/previewAgentsHubSkill",
            json!({ "source": source }),
            |this, result, _window, _cx| {
                let Some(add) = this.add_dialog() else {
                    return;
                };
                add.previewing = false;
                match parse::<HubPreview>(result) {
                    Ok(preview) if !preview.skills.is_empty() => {
                        add.preview = Some(preview);
                        add.chosen = 0;
                        add.step = AddStep::Review;
                    }
                    Ok(_) => {
                        add.error =
                            Some("There's no SKILL.md there, so there's no skill to add.".into())
                    }
                    Err(error) => add.error = Some(error),
                }
            },
            cx,
        );
        cx.notify();
    }

    /// Adds the reviewed skill where the dialog says (every project, or this one).
    pub(crate) fn add_chosen(&mut self, cx: &mut Context<Self>) {
        let Some(add) = self.add_dialog() else {
            return;
        };
        let (Some(source), Some(preview)) = (add.source.clone(), add.preview.as_ref()) else {
            return;
        };
        let Some(chosen) = preview.skills.get(add.chosen) else {
            return;
        };
        if add.adding {
            return;
        }
        add.adding = true;
        let params = json!({
            "source": source,
            "folder": chosen.folder,
            "where": if add.for_project { "project" } else { "shared" },
        });
        let params = self.with_project(params);
        self.rpc(
            "/api/addAgentsHubSkill",
            params,
            |this, result, window, cx| match result {
                Ok(answer) => {
                    let name = answer["name"].as_str().unwrap_or("").to_string();
                    this.dialog = None;
                    this.toast(
                        "success",
                        &format!("{name} is ready"),
                        &format!(
                            "Type /{name} in any chat, or let an agent pick it when a task fits."
                        ),
                        cx,
                    );
                    this.reload(cx);
                    this.open_view(HubView::Skill(name), window, cx);
                }
                Err(error) => {
                    if let Some(add) = this.add_dialog() {
                        add.adding = false;
                        add.error = Some(error);
                    }
                }
            },
            cx,
        );
        cx.notify();
    }

    /// Write your own: a SKILL.md with the parts filled in, opened in the editor.
    pub(crate) fn write_new_skill(&mut self, cx: &mut Context<Self>) {
        let name = self.inputs.new_name.read(cx).value().trim().to_string();
        let description = self
            .inputs
            .new_description
            .read(cx)
            .value()
            .trim()
            .to_string();
        let Some(add) = self.add_dialog() else {
            return;
        };
        if add.adding || name.is_empty() {
            return;
        }
        add.adding = true;
        let params = json!({
            "source": { "kind": "new", "name": name, "description": description },
            "where": if add.for_project { "project" } else { "shared" },
        });
        let params = self.with_project(params);
        self.rpc(
            "/api/addAgentsHubSkill",
            params,
            |this, result, window, cx| match result {
                Ok(answer) => {
                    let name = answer["name"].as_str().unwrap_or("").to_string();
                    let path = answer["skillFile"].as_str().unwrap_or("").to_string();
                    this.dialog = None;
                    this.reload(cx);
                    this.open_view(HubView::Skill(name.clone()), window, cx);
                    this.open_view(
                        HubView::File(HubFileTarget {
                            path,
                            title: "SKILL.md".into(),
                            subtitle: name,
                            readers: Vec::new(),
                            instructions: false,
                            ..HubFileTarget::default()
                        }),
                        window,
                        cx,
                    );
                }
                Err(error) => {
                    if let Some(add) = this.add_dialog() {
                        add.adding = false;
                        add.error = Some(error);
                    }
                }
            },
            cx,
        );
        cx.notify();
    }
}
