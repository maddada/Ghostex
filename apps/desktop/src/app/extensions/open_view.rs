//! Opening an extension's view in a project's side panel, the one path for `ghostex extensions
//! open`, an extension's own `openView`, the switch toast's Open and a rail pin's click.
//!
//! CDXC:Extensions 2026-11-26 WHY:
//! gxserver decides who may open what and whether the user is asked first (server/src/extensions/open_view.rs); only the app knows which view is in front of which project, so it answers `alreadyShowing` for a view the user is already looking at (no toast for it) and does the open. A background open adds the tab to the project, on screen or parked, without showing it, as an agent's background Browser page does.
//!
//! CDXC:Extensions 2026-12-29 DECISION:
//! User (#3257): in Ghostex Flow the view an agent opens is right of the chat that asked, on screen or in the background; "It stays where you put it, and Flow scrolls to it" for one that is open already, and "The chat and the view" for what is in view when Flow goes to one that has just opened (Q3664). A background open changes nothing the user looks at.
//!
//! CDXC:Extensions 2026-12-29 DECISION:
//! User: "we need a toast always when chat opens a view for me without me clicking on anything right then". Whatever opens, scrolls to or brings to the front a view without the user's click says so in a toast, in Flow and Classic, for an agent's chat and for an extension's own server. Open on the switch toast and a pin are the user's click, and a view that is open and stays where it is says nothing. One toast per view: a new one takes the old one's place. Show on it goes to a view that isn't in view.
//! SEE-ALSO: packages/gx-core/src/renderer_commands/verbs.rs (`OpenExtensionView`), app/sidebar_rail/ (`ext:<id>` pins).

use std::rc::Rc;

use ghostex_gx_core::{ExtensionViewAskedBy, ExtensionViewOpenMode};
use ghostex_i18n::{tr, tr_args};
use serde_json::{Value, json};

use crate::app::core::*;
use crate::app::helpers::titlebar::mode_switcher::*;
use crate::app::model::project_editor_shell::*;
use crate::app::model::titlebar_mode::*;
use crate::app::screenshot_mode::masked_string;
use crate::app::view_scopes::*;
use crate::app::window::{
    GPUI_APP_TOAST_DEFAULT_DURATION_MS, GpuiAppToast, GpuiAppToastAction, GpuiAppToastLevel,
    GpuiChatUndoToast,
};
use crate::prelude::*;

/// Where and how an extension's view opens.
pub(crate) struct ExtensionViewOpen {
    /// The project on screen when `None`.
    pub(crate) project_id: Option<String>,
    /// The chat it opens beside in Flow, while that is in the strip.
    pub(crate) session_id: Option<String>,
    pub(crate) mode: ExtensionViewOpenMode,
    /// Brings another project on screen first.
    pub(crate) switch_project: bool,
    /// Who opens it, when it isn't the user.
    pub(crate) asked_by: Option<ExtensionViewAskedBy>,
}

impl ExtensionViewOpen {
    /// A click of the user's.
    pub(crate) fn clicked(project_id: Option<String>, session_id: Option<String>) -> Self {
        Self {
            switch_project: project_id.is_some(),
            project_id,
            session_id,
            mode: ExtensionViewOpenMode::Show,
            asked_by: None,
        }
    }
}

impl GhostexGpuiApp {
    /// Whether this app can show `id` as a side panel view at all: an enabled `view` extension,
    /// or a sidebar extension's side panel view.
    pub(crate) fn extension_view_installed(&self, id: ExtensionId) -> bool {
        (self.installed_extension_view(id).is_some()
            && gpui_extension_view_presentation(id).is_some())
            || self.extension_side_panel_offered(id)
    }

    /// The title an extension's view goes by (its tab's), or its id.
    pub(crate) fn extension_view_title(&self, id: ExtensionId) -> String {
        gpui_extension_view_presentation(id)
            .map(|presentation| presentation.title.to_string())
            .or_else(|| {
                self.extensions_snapshot
                    .installed
                    .get(id.as_str())
                    .map(|extension| extension.title.clone())
            })
            .unwrap_or_else(|| id.as_str().to_string())
    }

    /// Opens `extension_id`'s view in a project's side panel, or in its strip in Flow, as `open`
    /// says.
    pub(crate) fn open_extension_view_in_side_panel(
        &mut self,
        extension_id: &str,
        open: ExtensionViewOpen,
        cx: &mut gpui::Context<Self>,
    ) -> Result<Value, String> {
        let ExtensionViewOpen {
            project_id,
            session_id,
            mode,
            switch_project,
            asked_by,
        } = open;
        let Some(id) = ExtensionId::new(extension_id) else {
            return Err(format!("{extension_id} is not an extension id."));
        };
        let view = TitlebarMode::Extension(id);
        let title = self.extension_view_title(id);
        if !self.extension_view_installed(id) {
            return Err(format!(
                "{title} is off, or has no side panel view, in the Ghostex app."
            ));
        }
        // Flow's strips have a project of their own (CDXC:Islands 2026-12-25 in islands/project.rs).
        let flow = self.wants_strip_project();
        let active_project = match flow {
            true => self.view_project_id().map(str::to_string),
            false => self.agents_workspace_project_id.clone(),
        };
        let project_id = project_id
            .or_else(|| active_project.clone())
            .ok_or_else(|| "No project is open in Ghostex.".to_string())?;
        let on_screen = active_project.as_deref() == Some(project_id.as_str());
        // While the side panel is in a window of its own, views open there (`activate_mode`).
        let strip = flow && self.popped_out_side_panel_app().is_none();
        let by = session_id
            .as_deref()
            .filter(|_| strip)
            .and_then(|session| self.island_of_session(&project_id, session, cx));
        let scope_key = extension_view_scope_key(id.as_str());
        let allowed_here = if on_screen {
            self.in_strip_project(|this| this.titlebar_mode_available(view))
        } else {
            self.view_scope_allows_in_project(&scope_key, &project_id)
        };
        if !allowed_here {
            return Err(format!(
                "{title} is hidden in this project. Show it here from its tab's menu in the side panel, or on its card in Settings > Extensions."
            ));
        }
        let answer = |shown: bool, extra: Value| {
            let mut value = json!({
                "accepted": true,
                "action": "openExtensionView",
                "extensionId": id.as_str(),
                "ok": true,
                "projectId": project_id,
                "shown": shown,
            });
            if let (Some(object), Value::Object(extra)) = (value.as_object_mut(), extra) {
                object.extend(extra);
            }
            value
        };
        let showing = match flow {
            true => self.islands_view_on_screen(view, &project_id, cx),
            false => on_screen && self.active_mode == view,
        };
        if showing {
            return Ok(answer(true, json!({ "alreadyShowing": true })));
        }
        match mode {
            ExtensionViewOpenMode::Ask => Ok(answer(false, json!({ "needsAsk": true }))),
            ExtensionViewOpenMode::Background => {
                let opened = self.add_extension_view_unshown(view, &project_id, by, false, cx)?;
                if let Some(asked_by) = asked_by.filter(|_| opened) {
                    self.extension_view_opened_toast(id, &project_id, session_id, asked_by, cx);
                }
                Ok(answer(false, json!({ "background": true })))
            }
            ExtensionViewOpenMode::Show if on_screen => {
                let opened = match by {
                    Some(by) => self.islands_show_view_beside(view, project_id.clone(), by, cx),
                    None => self.activate_mode(view, cx),
                };
                if !opened {
                    return Err(format!("{title} could not be opened."));
                }
                if let Some(asked_by) = asked_by {
                    self.upsert_gpui_app_toast(
                        extension_view_toast(id, &project_id, &title, &asked_by, false),
                        cx,
                    );
                }
                cx.notify();
                Ok(answer(true, json!({})))
            }
            ExtensionViewOpenMode::Show if switch_project && flow => {
                let key = ghostex_gx_core::ProjectKey::parse_workspace_project_id(&project_id);
                let opened = match (&key, by) {
                    (Some(key), Some(by)) => {
                        let mut available = false;
                        self.in_project_of_strip(project_id.clone(), cx, |this, _| {
                            available = this.titlebar_mode_available(view);
                        });
                        if available {
                            self.islands_opened_group(&key.to_sidebar_group_id());
                        }
                        available && self.islands_show_view_beside(view, project_id.clone(), by, cx)
                    }
                    (Some(key), None) => {
                        self.islands_focus_project(key, cx) && self.activate_mode(view, cx)
                    }
                    (None, _) => false,
                };
                if !opened {
                    return Err("The project could not be opened.".to_string());
                }
                Ok(answer(true, json!({ "switchedProject": true })))
            }
            ExtensionViewOpenMode::Show => {
                // The project's saved view becomes this one, so it is in front when the project
                // comes on screen (now, when asked to switch; else whenever the user goes there).
                let opened = self.add_extension_view_unshown(view, &project_id, by, true, cx)?;
                if switch_project {
                    // The user clicked to see it, so it isn't asleep behind Resume.
                    if let Some(state) = self.project_view_states_by_project.get_mut(&project_id) {
                        state.active_view_awake = true;
                    }
                    if !self.dispatch_gpui_menu_bar_project_activation(&project_id, cx) {
                        return Err("The project could not be opened.".to_string());
                    }
                    cx.notify();
                    return Ok(answer(true, json!({ "switchedProject": true })));
                }
                if opened {
                    // Only an agent or an extension opens one in a project the user isn't in.
                    let asked_by = asked_by.unwrap_or(ExtensionViewAskedBy::Agent(None));
                    self.extension_view_opened_toast(id, &project_id, session_id, asked_by, cx);
                }
                Ok(answer(false, json!({ "openedInProject": true })))
            }
        }
    }

    /// Opens `view` in the project while the user stays where they are. Returns whether that
    /// changed anything: not when it is open already.
    fn add_extension_view_unshown(
        &mut self,
        view: TitlebarMode,
        project_id: &str,
        by: Option<ghostex_islands_core::ContentId>,
        front: bool,
        cx: &mut gpui::Context<Self>,
    ) -> Result<bool, String> {
        if self.wants_strip_project() {
            return self
                .islands_open_view_unshown(view, project_id, by, cx)
                .ok_or_else(|| "Nothing of that project is open in Ghostex.".to_string());
        }
        let opened = self.add_extension_view_tab_unshown(view, project_id, front);
        self.persist_shell_layout_state();
        cx.notify();
        Ok(opened)
    }

    /// The toast for a view that opened where the user isn't, with Show when it isn't in view.
    fn extension_view_opened_toast(
        &mut self,
        id: ExtensionId,
        project_id: &str,
        session_id: Option<String>,
        asked_by: ExtensionViewAskedBy,
        cx: &mut gpui::Context<Self>,
    ) {
        let title = self.extension_view_title(id);
        let flow = self.wants_strip_project();
        let view = TitlebarMode::Extension(id);
        let in_view = flow && self.islands_view_on_screen(view, project_id, cx);
        let mut toast = extension_view_toast(id, project_id, &title, &asked_by, !in_view);
        let here = match flow {
            true => self.view_project_id(),
            false => self.agents_workspace_project_id.as_deref(),
        };
        if here != Some(project_id) {
            toast.description = self.parked_project_title(project_id).map(masked_string);
        }
        if !in_view {
            let app = cx.weak_entity();
            let project = project_id.to_string();
            let command = json!({ "showExtensionView": id.as_str(), "projectId": project_id });
            toast.action = Some(GpuiAppToastAction::ChatUndo(Box::new(GpuiChatUndoToast {
                chat: gpui::WeakEntity::new_invalid(),
                command,
                label: Some(tr("Show").to_string()),
                clock: Default::default(),
                run: Some(Rc::new(move |cx| {
                    let open =
                        ExtensionViewOpen::clicked(Some(project.clone()), session_id.clone());
                    let _ = app.update(cx, |app, cx| {
                        let opened = app.open_extension_view_in_side_panel(id.as_str(), open, cx);
                        if let Err(error) = opened {
                            log::warn!(
                                "Could not show the extension view {}: {error}",
                                id.as_str()
                            );
                        }
                    });
                })),
                clock: Default::default(),
            })));
        }
        self.upsert_gpui_app_toast(toast, cx);
    }

    /// Adds `view`'s tab to `project_id`'s side panel without showing it: the project on screen
    /// gets the tab in its strip, a parked one in its saved view. `front` makes it the parked
    /// project's view to show when it comes back on screen. Returns whether that changed anything.
    fn add_extension_view_tab_unshown(
        &mut self,
        view: TitlebarMode,
        project_id: &str,
        front: bool,
    ) -> bool {
        if self.agents_workspace_project_id.as_deref() == Some(project_id) {
            let new = !self.open_views.contains(&view);
            if new {
                // Shown later by a click on its tab, so it starts asleep like a restored tab.
                self.project_editor_shell.mark_mode_sleeping(view);
                self.record_open_view_tab(view);
            }
            return new;
        }
        let ratio = self.project_editor_shell.workarea_split_ratio;
        let state = self
            .project_view_states_by_project
            .entry(project_id.to_string())
            .or_insert_with(|| GpuiProjectViewState::closed(ratio));
        let new = !state.open_views.contains(&view);
        if new {
            state.open_views.push(view);
        }
        let comes_to_front = front && state.active_mode != view;
        if front {
            state.active_mode = view;
            state.last_view_mode = Some(view);
            state.active_view_awake = false;
        }
        new || comes_to_front
    }
}

/// So many characters fit on a toast's one line beside a button.
const BESIDE_BUTTON: usize = 34;

/// Says who opened the view. One per view of a project: a new one takes the old one's place, so an
/// agent in a loop can't fill the screen.
fn extension_view_toast(
    id: ExtensionId,
    project_id: &str,
    view: &str,
    asked_by: &ExtensionViewAskedBy,
    has_button: bool,
) -> GpuiAppToast {
    let title = match asked_by {
        ExtensionViewAskedBy::Agent(Some(chat)) => {
            let chat = masked_string(chat.as_str());
            let says =
                |chat: &str| tr_args("{chat} opened {view}", &[("view", view), ("chat", chat)]);
            let over = says(&chat).chars().count().saturating_sub(BESIDE_BUTTON);
            let letters = chat.chars().count();
            let keep = letters.saturating_sub(over + 1).max(8);
            if has_button && over > 0 && keep < letters {
                // The end of the line is what opened, so a long chat title gives way.
                let short: String = chat.chars().take(keep).collect();
                says(&format!("{}…", short.trim_end()))
            } else {
                says(&chat)
            }
        }
        ExtensionViewAskedBy::Agent(None) => tr_args("An agent opened {view}", &[("view", view)]),
        ExtensionViewAskedBy::Extension => tr_args("{view} opened its view", &[("view", view)]),
    };
    GpuiAppToast {
        copy_text: None,
        id: format!("gpui-extension-view-opened-{}-{project_id}", id.as_str()),
        level: GpuiAppToastLevel::from_raw(Some("info")),
        title,
        description: None,
        loading: false,
        persistent: false,
        duration_ms: GPUI_APP_TOAST_DEFAULT_DURATION_MS,
        action: None,
        epoch: 0,
    }
}
