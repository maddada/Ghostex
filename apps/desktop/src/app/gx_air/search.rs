//! The small search window: projects, GBots, chats and Live pages by name. It asks the computers for their
//! pages with the same call Gx Max's search does, and opens what it finds the way the sidebar does.

use std::collections::HashSet;
use std::rc::Rc;

use ghostex_gx_air_core::{AirFound, AirSearch};
use ghostex_i18n::tr;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, EntityInputHandler as _, FocusHandle,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Render, ScrollHandle,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, px,
};
use gpui_component::input::{InputEvent, InputState};
use gpui_component::{h_flex, v_flex};
use serde_json::{Value, json};

use super::faces::{BigFace, Face, coordinator_face, gx_ai_face};
use crate::GhostexGpuiApp;
use crate::app::gx_store::gx_rpc;
use crate::app::helpers::GpuiRemoteProjectReference;
use crate::app::hotkeys::RunConfiguredGhostexHotkey;
use crate::app::model::{
    AIR_SEARCH_HEIGHT, AIR_SEARCH_WIDTH, GpuiAppModalKind, GpuiRemoteGxserverRequestTarget,
};
use crate::app::native_sidebar::gbots_rows::GbotLook;
use crate::app::native_sidebar::gbots_space::gbot_face;
use crate::app::screenshot_mode::masked_string;
use crate::app::window::native_modal_kit::{
    MODAL_UI_FONT, ModalCornerClose, ModalPalette, PressExt as _, hsla, modal_edge_scrollbar,
    modal_icon,
};
use crate::app::window::popup_dismissal::{dismiss_on_focus_loss, observe_main_window_press};
use crate::app::window::quick_access::chrome::quick_access_search_bar;
use crate::app::window::quick_access::palette::QuickAccessPalette;

const NAMES_PATH: &str = "/api/readSearchNames";
const ROW_HEIGHT: f32 = 48.0;
const FACE: f32 = 24.0;
const GROUPS: [&str; 4] = ["Projects", "GBots", "Chats", "Live pages"];

pub(super) enum SearchCommand {
    /// The project or GBot of a group in the sidebar.
    Project(String),
    /// The chat of a row in the sidebar.
    Chat(String),
    /// A Live page's address, and the other computer it is on.
    Page(String, Option<String>),
    Close,
}

type SearchHost = Rc<dyn Fn(SearchCommand, &mut App)>;

pub(crate) struct GpuiAirSearchWindow {
    search: AirSearch,
    host: SearchHost,
    palette: ModalPalette,
    big: BigFace,
    input: Entity<InputState>,
    query: String,
    found: [Vec<AirFound>; 4],
    selected: Option<usize>,
    /// How many computers have not answered with their pages yet.
    waiting: usize,
    was_active: bool,
    scroll: ScrollHandle,
    focus_handle: FocusHandle,
    _subscriptions: [Subscription; 3],
}

impl GpuiAirSearchWindow {
    fn new(
        search: AirSearch,
        computers: usize,
        big: BigFace,
        palette: ModalPalette,
        host: SearchHost,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(tr("Search projects, chats and pages"))
        });
        let typed = cx.subscribe_in(
            &input,
            window,
            |this: &mut Self, input, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    this.query = input.read(cx).value().to_string();
                    this.selected = Some(0);
                    this.scroll.scroll_to_item(0);
                    this.find(cx);
                }
            },
        );
        let left = cx.observe_window_activation(window, |this: &mut Self, window, cx| {
            if window.is_window_active() {
                this.was_active = true;
            } else if this.was_active {
                dismiss_on_focus_loss(this, window, cx, Self::close);
            }
        });
        let pressed = observe_main_window_press(window, cx, Self::close);
        input.update(cx, |input, cx| input.focus(window, cx));
        Self {
            found: search.find(""),
            search,
            host,
            palette,
            big,
            input,
            query: String::new(),
            selected: Some(0),
            waiting: computers,
            was_active: false,
            scroll: ScrollHandle::new(),
            focus_handle: cx.focus_handle(),
            _subscriptions: [typed, left, pressed],
        }
    }

    fn find(&mut self, cx: &mut Context<Self>) {
        self.found = self.search.find(&self.query);
        cx.notify();
    }

    /// One computer's names. What is chosen stays chosen: the pages come last in the list.
    fn receive(&mut self, machine: Option<&str>, answer: &Value, cx: &mut Context<Self>) {
        self.waiting = self.waiting.saturating_sub(1);
        self.search.add_pages(machine, answer);
        let chosen = self.selected.and_then(|at| self.rows().nth(at));
        self.find(cx);
        // Another computer's newer pages moved the page that was chosen.
        if self.selected.and_then(|at| self.rows().nth(at)) != chosen {
            let last = self.rows().count().saturating_sub(1);
            self.selected = self.selected.map(|at| at.min(last));
        }
    }

    fn rows(&self) -> impl Iterator<Item = AirFound> + '_ {
        self.found.iter().flatten().copied()
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.remove_window();
        (self.host)(SearchCommand::Close, cx);
    }

    fn open(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let command = self.rows().nth(at).and_then(|found| match found {
            AirFound::Project(at) => {
                let project = self.search.project(at)?;
                Some(SearchCommand::Project(project.group_id.clone()))
            }
            AirFound::Chat { project, chat } => {
                let chat = self.search.chat(project, chat)?;
                Some(SearchCommand::Chat(chat.row_id.clone()))
            }
            AirFound::AiChat(at) => {
                let chat = self.search.ai_chat(at)?;
                Some(SearchCommand::Chat(chat.row_id.clone()))
            }
            AirFound::Page(at) => {
                let page = self.search.page(at)?;
                Some(SearchCommand::Page(page.url.clone(), page.machine.clone()))
            }
        });
        if let Some(command) = command {
            window.remove_window();
            (self.host)(command, cx);
        }
    }

    /// The child of the scrolled list a row is: each group has its title before its rows.
    fn child_of_row(&self, row: usize) -> usize {
        let mut before = 0;
        for (group, rows) in self
            .found
            .iter()
            .filter(|rows| !rows.is_empty())
            .enumerate()
        {
            before += rows.len();
            if row < before {
                return row + group + 1;
            }
        }
        0
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // A word still being written in an input method keeps its keys.
        let writing = self
            .input
            .update(cx, |input, cx| input.marked_text_range(window, cx));
        if event.keystroke.modifiers.modified() || writing.is_some() {
            return;
        }
        let rows = self.rows().count();
        match event.keystroke.key.as_str() {
            "escape" => self.close(window, cx),
            "enter" if !event.is_held => {
                if let Some(at) = self.selected {
                    self.open(at, window, cx);
                }
            }
            key @ ("up" | "down") if rows > 0 => {
                let step = if key == "down" { 1 } else { rows - 1 };
                let at = (self
                    .selected
                    .unwrap_or(if key == "down" { rows - 1 } else { 0 })
                    + step)
                    % rows;
                self.selected = Some(at);
                self.scroll.scroll_to_item(match at {
                    0 => 0,
                    row => self.child_of_row(row),
                });
                cx.notify();
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    fn render_row(&self, at: usize, found: AirFound, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self.palette;
        let selected = Some(at) == self.selected;
        let (face, name, side) = match found {
            AirFound::Project(at) => {
                let project = self.search.project(at)?;
                let behind = hsla(p.solid_surface);
                let face = match &project.bot {
                    Some(bot) => gbot_face(&GbotLook::of(bot), FACE),
                    None => Face::of(project).draw(self.big, p.light, behind, FACE),
                };
                (face, &project.title, project.computer.as_ref())
            }
            AirFound::Chat { project, chat } => {
                let chat = self.search.chat(project, chat)?;
                let project = self.search.project(project)?;
                let face = match &project.bot {
                    Some(bot) => gbot_face(&GbotLook::of(bot), FACE),
                    None => coordinator_face(project, &chat.row_id, FACE),
                };
                (face, &chat.title, Some(&project.title))
            }
            AirFound::AiChat(at) => {
                let chat = self.search.ai_chat(at)?;
                let face = gx_ai_face(hsla(p.foreground), hsla(p.solid_surface), FACE);
                (face, &chat.title, None)
            }
            AirFound::Page(at) => {
                let page = self.search.page(at)?;
                let icon = modal_icon("titlebar/file-text.svg", 19.0, p.muted).into_any_element();
                (icon, &page.title, page.project.as_ref())
            }
        };
        let name = masked_string(name.clone());
        let side = side.map(|side| masked_string(side.clone()));
        let row = h_flex()
            .id(format!("gx-air-search-row-{found:?}"))
            .role(gpui::Role::ListBoxOption)
            .aria_label(match &side {
                Some(side) => format!("{name}, {side}"),
                None => name.clone(),
            })
            .aria_selected(selected)
            .w_full()
            .h(px(ROW_HEIGHT))
            .flex_shrink_0()
            .px(px(12.0))
            .gap(px(14.0))
            .rounded(px(10.0))
            .cursor_pointer()
            .map(|row| match selected {
                true => row.bg(hsla(p.raised)),
                false => row.hover(move |row| row.bg(hsla(p.raised).opacity(0.6))),
            })
            .active(move |row| row.bg(hsla(p.raised_hover)))
            .child(
                div()
                    .size(px(FACE + 4.0))
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .justify_center()
                    .child(face),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(14.5))
                    .child(name),
            )
            .children(side.map(|side| {
                div()
                    .max_w(px(180.0))
                    .flex_shrink_0()
                    .truncate()
                    .text_size(px(13.0))
                    .text_color(hsla(p.muted))
                    .child(side)
            }))
            .on_press(cx, move |this, window, cx| {
                if this.rows().nth(at) == Some(found) {
                    this.open(at, window, cx);
                }
            });
        Some(row.into_any_element())
    }

    fn render_list(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let mut at = 0;
        let mut children = Vec::new();
        for (title, rows) in GROUPS.into_iter().zip(&self.found) {
            if rows.is_empty() {
                continue;
            }
            children.push(
                div()
                    .px(px(12.0))
                    .pt(px(if children.is_empty() { 6.0 } else { 14.0 }))
                    .pb(px(6.0))
                    .flex_shrink_0()
                    .text_size(px(12.0))
                    .text_color(hsla(p.muted))
                    .child(tr(title))
                    .into_any_element(),
            );
            for found in rows {
                children.extend(self.render_row(at, *found, cx));
                at += 1;
            }
        }
        if children.is_empty() {
            let line = match (self.query.trim().is_empty(), self.waiting == 0) {
                (true, _) => "Nothing here yet",
                (false, false) => "Searching…",
                (false, true) => "Nothing found",
            };
            children.push(
                div()
                    .w_full()
                    .py(px(48.0))
                    .text_center()
                    .text_color(hsla(p.muted))
                    .child(tr(line))
                    .into_any_element(),
            );
        }
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .child(
                v_flex()
                    .id("gx-air-search-list")
                    .role(gpui::Role::ListBox)
                    .aria_label(tr("Search"))
                    .size_full()
                    .p(px(10.0))
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .children(children),
            )
            .child(modal_edge_scrollbar(&self.scroll))
            .into_any_element()
    }
}

impl Render for GpuiAirSearchWindow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let bar = quick_access_search_bar(
            &QuickAccessPalette::current(p.glass),
            &self.input,
            !self.query.is_empty(),
            Vec::new(),
            |this: &mut Self, window, cx| {
                this.input.update(cx, |input, cx| {
                    input.set_value(SharedString::default(), window, cx);
                    input.focus(window, cx);
                });
                this.query.clear();
                this.selected = Some(0);
                this.find(cx);
            },
            cx,
        );
        v_flex()
            .id("ghostex-gpui-air-search-modal")
            .size_full()
            .overflow_hidden()
            .bg(hsla(p.surface))
            .font_family(MODAL_UI_FONT)
            .text_size(px(14.0))
            .line_height(px(20.0))
            .text_color(hsla(p.foreground))
            .track_focus(&self.focus_handle)
            .capture_key_down(cx.listener(Self::on_key_down))
            .on_action(
                cx.listener(|this, action: &RunConfiguredGhostexHotkey, window, cx| {
                    match action.action_id.as_str() {
                        "openSearch" => this.close(window, cx),
                        _ => cx.propagate(),
                    }
                }),
            )
            .child(bar)
            .child(self.render_list(cx))
    }
}

impl ModalCornerClose for GpuiAirSearchWindow {
    fn close_from_corner(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close(window, cx);
    }
}

impl GhostexGpuiApp {
    /// Air also lists coordinators led by other coordinators. Only the original rows know
    /// which chats the user owns, even when their titles and the drawn list did not change.
    fn air_short_id_targets(&self) -> HashSet<String> {
        if !self
            .gx_store
            .sidebar_list
            .last_inputs
            .settings
            .show_short_session_ids
        {
            return HashSet::new();
        }
        self.gx_store
            .unified_sidebar
            .machine_groups()
            .flat_map(|(_, rows)| rows)
            .filter(|row| row.is_users_own())
            .map(|row| row.sidebar_session_id.clone())
            .collect()
    }

    pub(super) fn refresh_air_search_ids(&mut self, cx: &mut Context<Self>) {
        if self.native_app_modal_kind() != Some(GpuiAppModalKind::AirSearch) {
            return;
        }
        let targets = self.air_short_id_targets();
        self.update_native_app_modal(
            GpuiAppModalKind::AirSearch,
            cx,
            |modal: &mut GpuiAirSearchWindow, _, cx| {
                if modal.search.set_short_id_targets(targets) {
                    let chosen = modal.selected.and_then(|at| modal.rows().nth(at));
                    modal.find(cx);
                    modal.selected = chosen.and_then(|key| modal.rows().position(|row| row == key));
                }
            },
        );
    }

    pub(crate) fn open_gx_air_search(&mut self, cx: &mut Context<Self>) {
        let host = self.native_app_modal_host(cx, |app, command, cx| {
            app.release_native_app_modal_window(GpuiAppModalKind::AirSearch, cx);
            match command {
                SearchCommand::Project(group_id) => app.gx_air_open_project(&group_id, cx),
                SearchCommand::Chat(row_id) => app.gx_air_open_chat(&row_id, cx),
                SearchCommand::Page(url, machine) => {
                    let remote = machine.map(|machine| GpuiRemoteProjectReference {
                        remote_machine_id: machine,
                        project_id: String::new(),
                    });
                    app.open_visual_page_link(url, remote, cx);
                }
                SearchCommand::Close => {}
            }
        });
        let asked = self.gx_air_search_computers();
        let computers = asked.len();
        let mut search = AirSearch::new(self.gx_air.sidebar.list.clone());
        search.set_short_id_targets(self.air_short_id_targets());
        let palette = self.gpui_native_dialog_palette();
        let big = self.gx_air.big_face;
        self.open_native_app_modal(
            GpuiAppModalKind::AirSearch,
            AIR_SEARCH_WIDTH,
            AIR_SEARCH_HEIGHT,
            move |window, cx| {
                cx.new(|cx| {
                    GpuiAirSearchWindow::new(search, computers, big, palette, host, window, cx)
                })
            },
            cx,
        );
        for (machine, target) in asked {
            cx.spawn(async move |app, cx| {
                let answer = gx_rpc(target, NAMES_PATH, json!({})).await;
                let answer = answer.unwrap_or_default();
                let _ = app.update(cx, |app, cx| {
                    app.update_native_app_modal(
                        GpuiAppModalKind::AirSearch,
                        cx,
                        |modal: &mut GpuiAirSearchWindow, _, cx| {
                            modal.receive(machine.as_deref(), &answer, cx);
                        },
                    );
                });
            })
            .detach();
        }
    }

    /// This computer and every connected one, with where to ask it.
    fn gx_air_search_computers(
        &mut self,
    ) -> Vec<(Option<String>, Option<GpuiRemoteGxserverRequestTarget>)> {
        let mut asked = vec![(None, None)];
        for machine in self.quick_access_machines() {
            let target = self.gpui_remote_gxserver_request_target(&machine.id);
            if let Some(target) = target.filter(|_| machine.online) {
                asked.push((Some(machine.id), Some(target)));
            }
        }
        asked
    }
}
