//! The Git menu in the page. The desktop draws it as a titlebar popup window from the state `gx_store/git/hud.rs` publishes (`titlebar_git_menu_state`); the page draws the same sections and rows as a dropdown under the header's Commit button, and every row runs the desktop's Git action through `gx_store_git_titlebar_action`. It opens with the last state read and asks for a fresh one, as the desktop's does.
use gpui::{
    AnyElement, Context, Hsla, IntoElement, SharedString, Window, deferred, div, prelude::*, px,
};

use crate::GhostexGpuiApp;
use crate::app::consts::GPUI_TITLEBAR_GIT_ACTION_REFRESH_SELECTOR;
use crate::app::helpers::menu_letters::{menu_key_cell, menu_letter_reader, menu_row_key};
use crate::app::helpers::*;
use ghostex_gx_core::menu_letters::{MenuLabel, MenuLetter, menu_letters};

const MENU_WIDTH: f32 = 240.0;
const ROW_HEIGHT: f32 = 30.0;

impl GhostexGpuiApp {
    /// The Git state follows the active project, as the desktop's workspace reconcile does: after
    /// each store update and each opened session. The header's Commit button draws from it.
    ///
    /// CDXC:Git 2026-11-25 WHY:
    /// A page opened on a session (`?session=`) focuses it before the store has loaded its project,
    /// so the project's Git scope is unknown at that moment. Recording the project then meant its
    /// Git state was never read and the Commit button stayed "Commit" until another session was
    /// opened; the project is recorded only once its read can start.
    pub(crate) fn web_sync_git_active_project(&mut self, cx: &mut Context<Self>) {
        let active = self.gpui_app_modal_active_project_id();
        if active == self.web_host.git_active_project {
            return;
        }
        if active
            .as_deref()
            .is_some_and(|project| self.git_scope_for_project(project).is_err())
        {
            return;
        }
        self.web_host.git_active_project = active;
        self.gx_store_git_active_project_changed(cx);
    }

    /// The header's Commit button.
    pub(crate) fn web_toggle_git_menu(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.web_host.git_menu_open = !self.web_host.git_menu_open;
        if self.web_host.git_menu_open {
            self.gx_store_git_titlebar_action(GPUI_TITLEBAR_GIT_ACTION_REFRESH_SELECTOR, cx);
        }
        cx.notify();
    }

    /// The page's header always has its Commit button.
    pub(crate) fn git_button_shown(&self, _cx: &gpui::App) -> bool {
        true
    }

    /// The desktop's name for "the Git state changed while the menu is open": the dropdown redraws from the new state.
    pub(crate) fn refresh_open_git_popup(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.web_host.git_menu_open {
            cx.notify();
        }
    }

    fn web_git_menu_row(
        &self,
        id: SharedString,
        label: String,
        letter: Option<MenuLetter>,
        selector: Option<&'static str>,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let text: Hsla = titlebar_popup_menu_foreground();
        let row = div()
            .id(id)
            .h(px(ROW_HEIGHT))
            .px(px(10.0))
            .mx(px(4.0))
            .flex()
            .items_center()
            .rounded(px(6.0))
            .text_size(px(12.5))
            .text_color(if disabled { text.opacity(0.45) } else { text })
            .child(div().flex_1().min_w_0().truncate().child(label))
            .children(
                menu_row_key(letter.filter(|_| !disabled), None)
                    .map(|key| menu_key_cell(key, text, 1.0)),
            );
        match selector.filter(|_| !disabled) {
            Some(selector) => row
                .cursor_pointer()
                .hover(|row| row.bg(titlebar_popup_menu_hover_color()))
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.web_host.git_menu_open = false;
                    app.gx_store_git_titlebar_action(selector, cx);
                    cx.notify();
                }))
                .into_any_element(),
            None => row.into_any_element(),
        }
    }

    /// The desktop's Changes row (helpers/titlebar/popup_rows.rs).
    fn web_git_menu_changes_row(added: u64, removed: u64) -> AnyElement {
        use crate::app::native_sidebar::project_status::commit_lines;
        let text = titlebar_popup_menu_foreground().opacity(0.45);
        let lines = commit_lines(added, removed, 12.0, |lines| lines.to_string());
        div()
            .id("web-git-changes")
            .h(px(ROW_HEIGHT))
            .px(px(10.0))
            .mx(px(4.0))
            .flex()
            .items_center()
            .text_size(px(12.5))
            .text_color(text)
            .child(div().flex_1().child("Changes"))
            .child(lines.unwrap_or_else(|| div().child("None")))
            .into_any_element()
    }

    /// The letters of the open menu's actions (gx-core menu_letters.rs).
    fn web_git_menu_letters(&self) -> Vec<Option<MenuLetter>> {
        let rows = self
            .titlebar_git_menu_state
            .iter()
            .flat_map(|state| &state.rows);
        let labels: Vec<_> = rows
            .map(|row| Some(MenuLabel::english(&row.label)))
            .collect();
        menu_letters(&labels)
    }

    /// An action's letter pressed while the menu is open: what a click on its row does.
    fn web_pick_git_menu_letter(&mut self, letter: char, cx: &mut Context<Self>) {
        let picked = self
            .web_git_menu_letters()
            .iter()
            .position(|row| row.is_some_and(|row| row.letter == letter));
        let selector = self
            .titlebar_git_menu_state
            .as_ref()
            .filter(|state| self.web_host.git_menu_open && state.is_repo)
            .and_then(|state| state.rows.get(picked?))
            .filter(|row| !row.disabled)
            .map(|row| row.action.selector());
        if let Some(selector) = selector {
            self.web_host.git_menu_open = false;
            self.gx_store_git_titlebar_action(selector, cx);
            cx.notify();
        }
    }

    fn web_git_menu_heading(label: &'static str) -> AnyElement {
        div()
            .h(px(24.0))
            .px(px(14.0))
            .flex()
            .items_end()
            .pb(px(3.0))
            .text_size(px(11.0))
            .text_color(titlebar_popup_menu_foreground().opacity(0.55))
            .child(label)
            .into_any_element()
    }

    /// The open dropdown, right-aligned under the Commit button; nothing while it is closed.
    pub(crate) fn render_web_git_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.web_host.git_menu_open {
            return None;
        }
        let trigger = self.web_host.git_button_bounds.get()?;
        let mut rows: Vec<AnyElement> = Vec::new();
        // While a read or an action runs the state it has stays drawn, as on the desktop
        // (`CDXC:Git 2026-12-03`, titlebar/popup_menu_builders.rs).
        match self.titlebar_git_menu_state.as_ref() {
            Some(state) if state.is_repo => {
                rows.push(Self::web_git_menu_heading("Status"));
                rows.push(
                    self.web_git_menu_row(
                        "web-git-branch".into(),
                        state
                            .branch
                            .clone()
                            .unwrap_or_else(|| "(detached HEAD)".to_string()),
                        None,
                        None,
                        true,
                        cx,
                    ),
                );
                rows.push(Self::web_git_menu_changes_row(
                    state.additions,
                    state.deletions,
                ));
                let sync_disabled = state.sync_remote_disabled
                    || (state.ahead_count == 0 && state.behind_count == 0);
                rows.push(self.web_git_menu_row(
                    "web-git-commits".into(),
                    format!("{} ahead, {} behind", state.ahead_count, state.behind_count),
                    None,
                    Some("syncRemote"),
                    sync_disabled,
                    cx,
                ));
                rows.push(
                    div()
                        .h(px(1.0))
                        .my(px(6.0))
                        .mx(px(8.0))
                        .bg(titlebar_popup_menu_border_color())
                        .into_any_element(),
                );
                rows.push(Self::web_git_menu_heading("Actions"));
                let letters = self.web_git_menu_letters();
                for (index, (row, letter)) in state.rows.iter().zip(letters).enumerate() {
                    rows.push(self.web_git_menu_row(
                        SharedString::from(format!("web-git-action-{index}")),
                        row.label.clone(),
                        letter,
                        Some(row.action.selector()),
                        row.disabled,
                        cx,
                    ));
                }
            }
            Some(state) if !state.is_busy => rows.push(self.web_git_menu_row(
                "web-git-not-repo".into(),
                "Not a Git repository".to_string(),
                None,
                None,
                true,
                cx,
            )),
            _ => rows.push(self.web_git_menu_row(
                "web-git-loading".into(),
                "Loading Git state...".to_string(),
                None,
                None,
                true,
                cx,
            )),
        }
        let left = trigger.right() - px(MENU_WIDTH);
        let top = trigger.bottom() + px(5.0);
        Some(
            deferred(
                div()
                    .id("web-git-menu")
                    .absolute()
                    .left(left)
                    .top(top)
                    .w(px(MENU_WIDTH))
                    .py(px(4.0))
                    .flex()
                    .flex_col()
                    .rounded(px(10.0))
                    .border_1()
                    .border_color(titlebar_popup_menu_border_color())
                    .bg(titlebar_popup_menu_background())
                    .children(floating_glass_backdrop(
                        gpui::Corners::all(px(10.0)),
                        titlebar_popup_menu_background(),
                        chrome_uses_light_appearance(),
                    ))
                    .shadow_lg()
                    .occlude()
                    .on_mouse_down_out(cx.listener(|app, _, window, cx| {
                        // A press on the Commit button itself is its own toggle.
                        let on_trigger = app
                            .web_host
                            .git_button_bounds
                            .get()
                            .is_some_and(|bounds| bounds.contains(&window.mouse_position()));
                        if !on_trigger {
                            app.web_host.git_menu_open = false;
                            cx.notify();
                        }
                    }))
                    .child(menu_letter_reader("web-git-menu-letters", {
                        let app = cx.weak_entity();
                        move |letter, _, cx| {
                            let _ = app.update(cx, |app, cx| {
                                app.web_pick_git_menu_letter(letter, cx);
                            });
                        }
                    }))
                    .children(rows),
            )
            .with_priority(30)
            .into_any_element(),
        )
    }
}
