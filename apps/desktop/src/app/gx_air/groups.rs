//! The groups of the sidebar's list: GBots, every Space, and the projects in none. Each has a
//! heading that folds it, and all of them fold together from the menu at the bottom.

use std::collections::BTreeSet;

use ghostex_gx_air_core::{AirDot, AirGroup, AirList, GBOTS_GROUP, OTHER_GROUP, PROJECTS_GROUP};
use ghostex_gx_core::{fold_all_look, toggle_fold_all};
use ghostex_i18n::tr;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement as _, MouseButton,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, div, px,
};
use gpui_component::{ElementExt as _, h_flex, v_flex};
use serde_json::{Value, json};

use super::list::OpenChat;
use super::rows::{INNER, dot, dot_words};
use super::sidebar::{ROW_RADIUS, gx_air_row_fill, label};
use crate::GhostexGpuiApp;
use crate::app::consts::{COMMAND_ICON_CHEVRON_DOWN, COMMAND_ICON_CHEVRON_RIGHT};
use crate::app::helpers::titlebar_svg_icon;
use crate::app::native_sidebar::appearance::SidebarAppearance;
use crate::app::native_sidebar::focus_order::SidebarStopPlace;
use crate::app::native_sidebar::gbots_rows::gbots_on;
use crate::app::native_sidebar::menus::{MenuOwner, record_menu_owner};
use crate::app::screenshot_mode::masked_string;

/// Which groups are folded.
#[derive(Default)]
pub(super) struct GroupFolds {
    folded: BTreeSet<String>,
    /// Those that were open when all were folded, which the next press opens again.
    previous: Vec<String>,
}

impl GroupFolds {
    pub(super) fn read(saved: &Value) -> Self {
        let keys = |name: &str| {
            let keys = saved[name].as_array().into_iter().flatten();
            keys.filter_map(|key| key.as_str().map(str::to_string))
        };
        Self {
            folded: keys("foldedGroups").collect(),
            previous: keys("openGroupsBefore").collect(),
        }
    }

    pub(super) fn untouched(&self) -> bool {
        self.folded.is_empty()
    }

    pub(super) fn write(&self, saved: &mut Value) {
        saved["foldedGroups"] = json!(self.folded);
        saved["openGroupsBefore"] = json!(self.previous);
    }

    /// What a press on the menu's row does now: its name and icon.
    pub(super) fn next_press(&self, list: &AirList) -> (&'static str, &'static str) {
        fold_all_look(keys(list).any(|key| !self.folded.contains(key)))
    }
}

/// The groups that show, GBots always first.
fn keys(list: &AirList) -> impl Iterator<Item = &str> {
    let bots = gbots_on().then_some(GBOTS_GROUP);
    let spaces = list.groups.iter().map(|group| group.key.as_str());
    bots.into_iter().chain(spaces)
}

fn name_of(group: &AirGroup) -> String {
    match group.key.as_str() {
        PROJECTS_GROUP => tr("Projects").to_string(),
        OTHER_GROUP => tr("Other").to_string(),
        _ => masked_string(group.name.clone()),
    }
}

/// One heading.
struct Heading<'a> {
    key: &'a str,
    name: SharedString,
    dot: Option<AirDot>,
    /// The open chat is in it.
    holds_open: bool,
    first: bool,
    menu: Option<Value>,
}

impl GhostexGpuiApp {
    /// The fold's motion of every group that shows (native_sidebar/disclosure.rs).
    pub(super) fn track_gx_air_folds(&mut self) {
        let duration = self.native_sidebar_fold_duration();
        let sidebar = &self.gx_air.sidebar;
        let groups: Vec<(String, bool)> = keys(&sidebar.list)
            .map(|key| (key.to_string(), sidebar.groups.folded.contains(key)))
            .collect();
        let disclosures = &mut self.native_sidebar.disclosures;
        disclosures.track_gx_air(groups, duration);
    }

    fn gx_air_folds_changed(&mut self, cx: &mut Context<Self>) {
        self.track_gx_air_folds();
        self.persist_shell_layout_state();
        cx.notify();
    }

    fn gx_air_fold_group(&mut self, key: &str, cx: &mut Context<Self>) {
        let folded = &mut self.gx_air.sidebar.groups.folded;
        if !folded.remove(key) {
            folded.insert(key.to_string());
        }
        self.gx_air_folds_changed(cx);
    }

    /// Shows what was just put in a Space.
    pub(super) fn gx_air_unfold_space(&mut self, space_id: Option<&str>, cx: &mut Context<Self>) {
        let key = ghostex_gx_air_core::group_of_space(space_id);
        if self.gx_air.sidebar.groups.folded.remove(&key) {
            self.gx_air_folds_changed(cx);
        }
    }

    /// Folds every group, or opens those again that were open before.
    pub(crate) fn gx_air_fold_all_groups(&mut self, cx: &mut Context<Self>) {
        let sidebar = &mut self.gx_air.sidebar;
        let sections = keys(&sidebar.list).map(str::to_string).collect();
        let folds = &mut sidebar.groups;
        if toggle_fold_all(&mut folds.folded, sections, &mut folds.previous) {
            self.gx_air_folds_changed(cx);
        }
    }

    /// GBots: Ghostex AI, its older chats that are still open, then the bots. With GBots off,
    /// Ghostex AI's rows alone, without a heading.
    ///
    /// CDXC:GxAir 2026-12-30 WHY: GBots that are off show nowhere (CDXC:GBots 2026-11-09 in gx-core projects.rs), so Ghostex AI can't stand under their name then.
    pub(super) fn render_gx_air_bots(
        &self,
        open: &OpenChat,
        appearance: &SidebarAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let scale = appearance.scale;
        let list = self.gx_air.sidebar.list.clone();
        let rows = |cx: &mut Context<Self>| {
            let chats = list
                .ai_chats
                .iter()
                .map(|chat| self.render_gx_air_chat(chat, None, None, open, appearance, cx))
                .collect::<Vec<_>>();
            v_flex()
                .w_full()
                .child(self.render_gx_air_ai_row(open, appearance, cx))
                .when(!chats.is_empty(), |rows| {
                    let inside = v_flex()
                        .w_full()
                        .pl(px(INNER * scale))
                        .pb(px(6.0 * scale))
                        .children(chats);
                    rows.child(inside)
                })
                .children(
                    list.bots
                        .iter()
                        .map(|bot| self.render_gx_air_project(bot, open, appearance, cx))
                        .collect::<Vec<_>>(),
                )
                .into_any_element()
        };
        if !gbots_on() {
            return rows(cx);
        }
        let heading = Heading {
            key: GBOTS_GROUP,
            name: tr("GBots").into(),
            dot: list.bots_dot(),
            holds_open: open.row_id.as_deref().is_some_and(|id| list.bots_hold(id)),
            first: true,
            menu: Some(crate::app::native_sidebar::gbots_space::space_menu()),
        };
        self.render_gx_air_group(heading, rows, appearance, cx)
    }

    /// A Space and its projects.
    pub(super) fn render_gx_air_space(
        &self,
        group: &AirGroup,
        open: &OpenChat,
        appearance: &SidebarAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let holds_open = open.row_id.as_deref().is_some_and(|id| group.holds(id))
            || (group.projects.iter())
                .any(|project| Some(&project.group_id) == open.starting.as_ref());
        let heading = Heading {
            key: &group.key,
            name: name_of(group).into(),
            dot: group.dot(),
            holds_open,
            first: false,
            menu: None,
        };
        let rows = |cx: &mut Context<Self>| {
            let projects = group
                .projects
                .iter()
                .map(|project| self.render_gx_air_project(project, open, appearance, cx))
                .collect::<Vec<_>>();
            v_flex()
                .w_full()
                .when(projects.is_empty(), |rows| {
                    rows.child(self.render_gx_air_empty_group(group, appearance, cx))
                })
                .children(projects)
                .into_any_element()
        };
        self.render_gx_air_group(heading, rows, appearance, cx)
    }

    /// What an open group without a row says. The first project is one press away while there is none.
    fn render_gx_air_empty_group(
        &self,
        group: &AirGroup,
        appearance: &SidebarAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let scale = appearance.scale;
        if group.key == PROJECTS_GROUP && group.archived == 0 {
            return self.render_gx_air_empty(appearance, cx);
        }
        let line = match group.archived {
            0 => tr("No projects yet"),
            _ => tr("Its projects are archived"),
        };
        label(line, appearance)
            .px(px(12.0 * scale))
            .py(px(6.0 * scale))
            .into_any_element()
    }

    fn render_gx_air_group(
        &self,
        heading: Heading<'_>,
        rows: impl FnOnce(&mut Context<Self>) -> AnyElement,
        appearance: &SidebarAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let folded = self.gx_air.sidebar.groups.folded.contains(heading.key);
        let motion = crate::app::native_sidebar::disclosure::gx_air_key(heading.key);
        let shows = self.native_sidebar.disclosures.present(&motion, folded);
        let body = shows.then(|| {
            let rows = rows(cx);
            self.render_native_disclosure(motion, rows, cx)
        });
        v_flex()
            .w_full()
            .flex_shrink_0()
            .child(self.render_gx_air_heading(heading, folded, appearance, cx))
            .children(body)
            .into_any_element()
    }

    fn render_gx_air_heading(
        &self,
        heading: Heading<'_>,
        folded: bool,
        appearance: &SidebarAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let scale = appearance.scale;
        let Heading {
            key,
            name,
            dot: group_dot,
            holds_open,
            first,
            menu,
        } = heading;
        // Open, each of its rows has its own.
        let group_dot = group_dot.filter(|_| folded);
        let fold = key.to_string();
        let owner = MenuOwner::default();
        let menu_owner = owner.clone();
        let row = h_flex()
            .id(format!("gx-air-group-{key}"))
            .on_prepaint(record_menu_owner(&owner))
            .role(gpui::Role::Button)
            .aria_label(format!("{name}{}", dot_words(group_dot)))
            .aria_expanded(!folded)
            .w_full()
            .flex_shrink_0()
            .mt(px(if first { 0.0 } else { 8.0 } * scale))
            .h(px(32.0 * scale))
            .pl(px(12.0 * scale))
            .pr(px(10.0 * scale))
            .gap(px(8.0 * scale))
            .rounded(px(ROW_RADIUS * scale))
            .text_size(px(12.5 * scale))
            .font_weight(FontWeight::MEDIUM)
            .text_color(appearance.muted)
            // Folded, it stands for every chat in it, as a folded project does.
            .map(|row| gx_air_row_fill(row, folded && holds_open, appearance))
            .child(div().flex_1().min_w_0().truncate().child(name))
            .children(dot(group_dot, scale))
            .child(titlebar_svg_icon(
                match folded {
                    true => COMMAND_ICON_CHEVRON_RIGHT,
                    false => COMMAND_ICON_CHEVRON_DOWN,
                },
                14.0 * scale,
                appearance.muted,
            ))
            .on_click(cx.listener(move |app, _, _, cx| {
                cx.stop_propagation();
                app.gx_air_fold_group(&fold, cx);
            }))
            .when_some(menu, |row, menu| {
                row.on_mouse_down(MouseButton::Right, move |event, window, cx| {
                    cx.stop_propagation();
                    Self::show_native_sidebar_context_menu(
                        &menu,
                        menu_owner.get(),
                        event.position,
                        scale,
                        window,
                        cx,
                    );
                })
            });
        self.sidebar_focus_stop(
            row,
            format!("gx-air-group:{key}"),
            SidebarStopPlace::List,
            appearance,
            cx,
        )
        .into_any_element()
    }
}
