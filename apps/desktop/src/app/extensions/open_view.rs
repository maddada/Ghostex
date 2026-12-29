//! Opening an extension's view in a project's side panel, the one path for `ghostex extensions
//! open`, an extension's own `openView`, the switch toast's Open and a rail pin's click.
//!
//! CDXC:Extensions 2026-11-26 WHY:
//! gxserver decides who may open what and whether the user is asked first (server/src/extensions/open_view.rs); only the app knows which view is in front of which project, so it answers `alreadyShowing` for a view the user is already looking at (no toast for it) and does the open. A background open adds the tab to the project, on screen or parked, without showing it, as an agent's background Browser page does.
//! SEE-ALSO: packages/gx-core/src/renderer_commands/verbs.rs (`OpenExtensionView`), app/sidebar_rail/ (`ext:<id>` pins).

use ghostex_gx_core::ExtensionViewOpenMode;
use serde_json::{Value, json};

use crate::app::core::*;
use crate::app::helpers::titlebar::mode_switcher::*;
use crate::app::model::project_editor_shell::*;
use crate::app::model::titlebar_mode::*;
use crate::app::view_scopes::*;
use crate::app::window::{GPUI_APP_TOAST_DEFAULT_DURATION_MS, GpuiAppToast, GpuiAppToastLevel};
use crate::prelude::*;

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

    /// Opens `extension_id`'s view in `project_id`'s side panel (the project on screen when
    /// `None`) as `mode` says. `switch_project` brings another project on screen first.
    pub(crate) fn open_extension_view_in_side_panel(
        &mut self,
        extension_id: &str,
        project_id: Option<&str>,
        session_id: Option<&str>,
        mode: ExtensionViewOpenMode,
        switch_project: bool,
        cx: &mut gpui::Context<Self>,
    ) -> Result<Value, String> {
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
            .map(str::to_string)
            .or_else(|| active_project.clone())
            .ok_or_else(|| "No project is open in Ghostex.".to_string())?;
        let on_screen = active_project.as_deref() == Some(project_id.as_str());
        let by = flow
            .then(|| self.island_of_session(&project_id, session_id?, cx))
            .flatten();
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
            true => self.islands_view_on_screen(view, &project_id, by, cx),
            false => on_screen && self.active_mode == view,
        };
        if showing {
            return Ok(answer(true, json!({ "alreadyShowing": true })));
        }
        match mode {
            ExtensionViewOpenMode::Ask => Ok(answer(false, json!({ "needsAsk": true }))),
            ExtensionViewOpenMode::Background if flow => {
                if !self.islands_open_view_unshown(view, &project_id, by, cx) {
                    return Err("Nothing of that project is open in Ghostex.".to_string());
                }
                Ok(answer(false, json!({ "background": true })))
            }
            ExtensionViewOpenMode::Background => {
                self.add_extension_view_tab_unshown(view, &project_id, false);
                self.persist_shell_layout_state();
                cx.notify();
                Ok(answer(false, json!({ "background": true })))
            }
            ExtensionViewOpenMode::Show if on_screen => {
                let opened = match flow {
                    true => self.islands_show_view_beside(view, Some(project_id.clone()), by, cx),
                    false => self.activate_mode(view, cx),
                };
                if !opened {
                    return Err(format!("{title} could not be opened."));
                }
                cx.notify();
                Ok(answer(true, json!({})))
            }
            ExtensionViewOpenMode::Show => {
                // The project's saved view becomes this one, so it is in front when the project
                // comes on screen (now, when asked to switch; else whenever the user goes there).
                if flow {
                    let key = ghostex_gx_core::ProjectKey::parse_workspace_project_id(&project_id);
                    if switch_project {
                        if let Some(by) = by {
                            let mut available = false;
                            self.in_project_of_strip(project_id.clone(), cx, |this, _| {
                                available = this.titlebar_mode_available(view);
                            });
                            if !available {
                                return Err(format!("{title} could not be opened."));
                            }
                            if let Some(key) = &key {
                                self.islands_opened_group(&key.to_sidebar_group_id());
                            }
                            if !self.islands_show_view_beside(
                                view,
                                Some(project_id.clone()),
                                Some(by),
                                cx,
                            ) {
                                return Err(format!("{title} could not be opened."));
                            }
                            return Ok(answer(true, json!({ "switchedProject": true })));
                        }
                        if !key.is_some_and(|key| self.islands_focus_project(&key, cx))
                            || !self.activate_mode(view, cx)
                        {
                            return Err("The project could not be opened.".to_string());
                        }
                        return Ok(answer(true, json!({ "switchedProject": true })));
                    }
                    if !self.islands_open_view_unshown(view, &project_id, by, cx) {
                        return Err("Nothing of that project is open in Ghostex.".to_string());
                    }
                } else {
                    self.add_extension_view_tab_unshown(view, &project_id, true);
                    self.persist_shell_layout_state();
                }
                if switch_project {
                    if !self.dispatch_gpui_menu_bar_project_activation(&project_id, cx) {
                        return Err("The project could not be opened.".to_string());
                    }
                    cx.notify();
                    return Ok(answer(true, json!({ "switchedProject": true })));
                }
                let project_title = self
                    .parked_project_title(&project_id)
                    .unwrap_or_else(|| "another project".to_string());
                self.upsert_gpui_app_toast(
                    GpuiAppToast {
                        copy_text: None,
                        id: format!("gpui-extension-view-opened-in-project-{project_id}"),
                        level: GpuiAppToastLevel::from_raw(Some("info")),
                        title: format!("{title} opened in {project_title}"),
                        description: None,
                        loading: false,
                        persistent: false,
                        duration_ms: GPUI_APP_TOAST_DEFAULT_DURATION_MS,
                        action: None,
                        epoch: 0,
                    },
                    cx,
                );
                cx.notify();
                Ok(answer(false, json!({ "openedInProject": true })))
            }
        }
    }

    /// Adds `view`'s tab to `project_id`'s side panel without showing it: the project on screen
    /// gets the tab in its strip, a parked one in its saved view. `front` makes it the parked
    /// project's view to show when it comes back on screen.
    fn add_extension_view_tab_unshown(
        &mut self,
        view: TitlebarMode,
        project_id: &str,
        front: bool,
    ) {
        if self.agents_workspace_project_id.as_deref() == Some(project_id) {
            if !self.open_views.contains(&view) {
                // Shown later by a click on its tab, so it starts asleep like a restored tab.
                self.project_editor_shell.mark_mode_sleeping(view);
                self.record_open_view_tab(view);
            }
            return;
        }
        let ratio = self.project_editor_shell.workarea_split_ratio;
        let state = self
            .project_view_states_by_project
            .entry(project_id.to_string())
            .or_insert_with(|| GpuiProjectViewState::closed(ratio));
        if !state.open_views.contains(&view) {
            state.open_views.push(view);
        }
        if front {
            state.active_mode = view;
            state.last_view_mode = Some(view);
            state.active_view_awake = false;
        }
    }
}
