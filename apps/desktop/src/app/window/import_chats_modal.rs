//! The Import Chats window (the sidebar menu's Import Chats..., the new user's import card): the
//! chats Claude Code, the Claude desktop app and T3 Code keep on this computer, picked by source,
//! date and project with counts that follow every change, then the import's progress and what it
//! did. gxserver finds, counts and imports them (server/src/chat_import/).
//!
//! CDXC:ChatImport 2026-12-03 DECISION:
//! User (import page Q6004 A "Single screen with live counts"): one window, no steps. Sources with
//! their counts and a switch each, the Claude desktop app's cloud note, Last 7d / Last 30d / All
//! time, Skip duplicates and Active folders, then every project with a checkbox ("All N projects"
//! on top), and Import N chats; pressing it turns the same window into "Importing 22 of 32..." and
//! then the done line with Open sidebar. Q6006 A: Active folders is on by default and hides chats
//! whose folder is gone; off, they come in read-only. Q6007 A: opening it again lists only new
//! chats, so a chat is never imported twice.
//! SEE-ALSO: apps/desktop/src/app/import_chats_lifecycle.rs (opening it, the sidebar card),
//! server/src/server/chat_import_http.rs (the three calls it makes).

use super::native_modal_kit::*;
use crate::app::gx_store::gx_rpc;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Context, FocusHandle, FontWeight, InteractiveElement as _, IntoElement,
    KeyDownEvent, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Task, Window, div, px,
};
use gpui_component::{h_flex, v_flex};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::rc::Rc;
use std::time::Duration;

pub(crate) const IMPORT_CHATS_MODAL_WIDTH: f32 = 560.0;
pub(crate) const IMPORT_CHATS_MODAL_INITIAL_HEIGHT: f32 = 660.0;

const CHECK_ICON: &str = "modals/settings/check.svg";
const CLAUDE_LOGO: &str = "agent-icons/claude.svg";
/// The ChatGPT and Codex apps' chats are Codex chats, drawn with Codex's mark in the text colour.
const CODEX_LOGO: &str = "agent-icons/codex.svg";
/// Claude's own orange, as every Claude logo in the app is drawn.
const CLAUDE_LOGO_COLOR: u32 = 0xd97757;
/// T3 Code's "T3" letters, drawn on a small neutral tile as its logo has them on a black one.
const T3_CODE_LOGO: &str = "modals/import-chats/t3-code.svg";

const SCAN: &str = "/api/scanImportableChats";
const START: &str = "/api/startChatImport";
const PROGRESS: &str = "/api/readChatImportProgress";

/// What the window asks its host to do. The window removes itself before sending `Closed`.
pub(crate) enum ImportChatsCommand {
    /// Closed (Cancel, Escape, the corner X, Open sidebar); `imported` once an import ran, so the
    /// host hides the sidebar's import card.
    Closed { imported: bool },
    /// Read chats from outside Ghostex is off and its card's Turn it on was pressed: save the
    /// setting on. The window counts again until gxserver reads it as on.
    TurnOnOutsideChats,
}

pub(crate) type ImportChatsHost = Rc<dyn Fn(ImportChatsCommand, &mut App)>;

/// The date ranges, as gxserver names them and as the pills say them.
const RANGES: [(&str, &str); 3] = [("7d", "Last 7d"), ("30d", "Last 30d"), ("all", "All time")];

/// The window's filters, sent with every count and with the import itself.
#[derive(Clone)]
pub(crate) struct ImportChatsFilters {
    pub(crate) off_sources: BTreeSet<String>,
    pub(crate) range: &'static str,
    pub(crate) skip_duplicates: bool,
    pub(crate) active_folders: bool,
    pub(crate) excluded_projects: BTreeSet<String>,
}

impl Default for ImportChatsFilters {
    fn default() -> Self {
        Self {
            off_sources: BTreeSet::new(),
            range: "30d",
            skip_duplicates: true,
            active_folders: true,
            excluded_projects: BTreeSet::new(),
        }
    }
}

impl ImportChatsFilters {
    pub(crate) fn params(&self) -> Value {
        // The sources still on, of the four gxserver knows.
        let sources: Vec<&str> = ["claudeCode", "claudeDesktop", "t3Code", "codex"]
            .into_iter()
            .filter(|id| !self.off_sources.contains(*id))
            .collect();
        json!({
            "sources": sources,
            "range": self.range,
            "skipDuplicates": self.skip_duplicates,
            "includeMissingFolders": !self.active_folders,
            "excludeProjects": self.excluded_projects.iter().collect::<Vec<_>>(),
        })
    }
}

enum Stage {
    /// The first read of the apps.
    Looking,
    Picking,
    Importing,
    Done,
}

pub(crate) struct GpuiImportChatsWindow {
    host: ImportChatsHost,
    palette: ModalPalette,
    stage: Stage,
    filters: ImportChatsFilters,
    /// gxserver's last counts (`scanImportableChats`).
    scan: Value,
    /// Counting again after a change; the old numbers stay until the new ones arrive.
    counting: bool,
    /// Drops an answer to an older count when a newer change was made since.
    generation: u64,
    progress: Value,
    error: Option<String>,
    imported: bool,
    /// Turn it on was pressed and the window is waiting for gxserver to read the setting as on.
    turning_on: bool,
    /// The setting still read as off after Turn it on.
    turn_on_failed: bool,
    polling: Option<Task<()>>,
    fit: ModalScrollFit,
    focus_handle: FocusHandle,
}

impl GpuiImportChatsWindow {
    pub(crate) fn new(
        palette: ModalPalette,
        host: ImportChatsHost,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);
        let mut this = Self {
            host,
            palette,
            stage: Stage::Looking,
            filters: ImportChatsFilters::default(),
            scan: Value::Null,
            counting: false,
            generation: 0,
            progress: Value::Null,
            error: None,
            imported: false,
            turning_on: false,
            turn_on_failed: false,
            polling: None,
            fit: ModalScrollFit::new(),
            focus_handle,
        };
        this.count(true, window, cx);
        this
    }

    /// Asks gxserver for the counts under the current filters; `refresh` reads the apps again
    /// instead of the last minute's read (the window's first count).
    fn count(&mut self, refresh: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.generation += 1;
        let generation = self.generation;
        self.counting = true;
        let mut params = self.filters.params();
        params["refresh"] = json!(refresh);
        cx.spawn_in(window, async move |this, cx| {
            let result = gx_rpc(None, SCAN, params).await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.generation != generation {
                    return;
                }
                this.counting = false;
                match result {
                    Ok(scan) => {
                        let running = scan["progress"]["state"] == "running";
                        this.scan = scan;
                        this.error = None;
                        if matches!(this.stage, Stage::Looking) {
                            // An import still going from before (the window was closed while it
                            // ran) shows its progress instead of the picker.
                            if running {
                                this.progress = this.scan["progress"].clone();
                                this.stage = Stage::Importing;
                                this.poll(window, cx);
                            } else {
                                this.stage = Stage::Picking;
                            }
                            this.fit = ModalScrollFit::new();
                        }
                    }
                    Err(error) => {
                        this.error = Some(error.message);
                        if matches!(this.stage, Stage::Looking) {
                            this.stage = Stage::Picking;
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn change(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        update: impl FnOnce(&mut ImportChatsFilters),
    ) {
        if !matches!(self.stage, Stage::Picking) {
            return;
        }
        update(&mut self.filters);
        self.count(false, window, cx);
    }

    fn chats(&self) -> u64 {
        self.scan["chats"].as_u64().unwrap_or(0)
    }

    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.stage, Stage::Picking) || self.counting || self.chats() == 0 {
            return;
        }
        self.stage = Stage::Importing;
        self.progress = json!({ "state": "running", "done": 0, "total": self.chats() });
        self.error = None;
        self.fit = ModalScrollFit::new();
        let params = self.filters.params();
        cx.spawn_in(window, async move |this, cx| {
            let result = gx_rpc(None, START, params).await;
            let _ = this.update_in(cx, |this, window, cx| {
                match result {
                    Ok(started) => {
                        this.progress["total"] = started["total"].clone();
                        this.imported = true;
                        this.poll(window, cx);
                    }
                    Err(error) => {
                        this.error = Some(error.message);
                        this.stage = Stage::Picking;
                        this.fit = ModalScrollFit::new();
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Reads the import's progress a few times a second until it ends.
    fn poll(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.polling = Some(cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(300))
                    .await;
                let result = gx_rpc(None, PROGRESS, json!({})).await;
                let ended = this
                    .update_in(cx, |this, _window, cx| {
                        let ended = match result {
                            Ok(progress) => {
                                let ended = progress["state"] != "running";
                                this.progress = progress;
                                ended
                            }
                            Err(error) => {
                                this.error = Some(error.message);
                                false
                            }
                        };
                        if ended {
                            this.stage = Stage::Done;
                            this.imported = true;
                            this.fit = ModalScrollFit::new();
                        }
                        cx.notify();
                        ended
                    })
                    .unwrap_or(true);
                if ended {
                    break;
                }
            }
        }));
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.remove_window();
        (self.host)(
            ImportChatsCommand::Closed {
                imported: self.imported,
            },
            cx,
        );
    }

    /// The setting-off card's Turn it on: saves Read chats from outside Ghostex on, then counts
    /// again until gxserver reads it as on (a few seconds at most), and shows the apps' chats.
    fn turn_on(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.turning_on {
            return;
        }
        self.turning_on = true;
        self.turn_on_failed = false;
        (self.host)(ImportChatsCommand::TurnOnOutsideChats, cx);
        let mut params = self.filters.params();
        params["refresh"] = json!(true);
        cx.spawn_in(window, async move |this, cx| {
            for _ in 0..12 {
                cx.background_executor()
                    .timer(Duration::from_millis(400))
                    .await;
                let Ok(scan) = gx_rpc(None, SCAN, params.clone()).await else {
                    continue;
                };
                if scan["allowed"] == false {
                    continue;
                }
                let _ = this.update_in(cx, |this, _window, cx| {
                    this.turning_on = false;
                    this.generation += 1;
                    this.counting = false;
                    this.scan = scan;
                    this.error = None;
                    this.fit = ModalScrollFit::new();
                    cx.notify();
                });
                return;
            }
            let _ = this.update_in(cx, |this, _window, cx| {
                this.turning_on = false;
                this.turn_on_failed = true;
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "escape" => self.close(window, cx),
            "enter" if !event.is_held => match self.stage {
                Stage::Picking => self.start(window, cx),
                Stage::Done => self.close(window, cx),
                _ => return,
            },
            _ => return,
        }
        cx.stop_propagation();
    }
}

/// "macOS", "Windows" or "Linux" for gxserver's `layout`.
fn os_name(layout: &str) -> &'static str {
    match layout {
        "windows" => "Windows",
        "linux" => "Linux",
        _ => "macOS",
    }
}

/// A source's count line: "18 new · 4 already in Ghostex". It does not count the chats whose
/// agent history is gone apart: they continue in Ghostex like the rest (CDXC:ChatImport
/// 2026-12-05, server/src/chat_import/continued.rs).
fn source_counts(source: &Value) -> String {
    if source["detected"] != true {
        return "Not found on this computer".to_string();
    }
    let number = |key: &str| source[key].as_u64().unwrap_or(0);
    let mut line = format!("{} new", number("new"));
    if number("alreadyImported") > 0 {
        line.push_str(&format!(
            " \u{b7} {} already in Ghostex",
            number("alreadyImported")
        ));
    }
    line
}

fn chats_word(count: u64) -> String {
    if count == 1 {
        "1 chat".to_string()
    } else {
        format!("{count} chats")
    }
}

/// A source's logo, 20px: Claude's mark in its orange (the CLI and the desktop app share it), or
/// T3 Code's letters on a neutral tile.
pub(crate) fn import_source_logo(p: &ModalPalette, source: &str, size: f32) -> AnyElement {
    if source == "t3Code" {
        return div()
            .flex_shrink_0()
            .size(px(size))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(size * 0.22))
            .border_1()
            .border_color(hsla(p.hairline))
            .bg(hsla(p.raised))
            .child(modal_icon(T3_CODE_LOGO, size * 0.8, p.foreground))
            .into_any_element();
    }
    if source == "codex" {
        return div()
            .flex_shrink_0()
            .size(px(size))
            .flex()
            .items_center()
            .justify_center()
            .child(modal_icon(CODEX_LOGO, size * 0.9, p.foreground))
            .into_any_element();
    }
    div()
        .flex_shrink_0()
        .size(px(size))
        .flex()
        .items_center()
        .justify_center()
        .child(modal_icon(
            CLAUDE_LOGO,
            size * 0.9,
            gpui::rgb(CLAUDE_LOGO_COLOR),
        ))
        .into_any_element()
}

/// The checkbox of a project row: a neutral fill, never the accent, and never a near-black fill
/// on glass (the go-back dialog's).
pub(super) fn checkbox(p: &ModalPalette, checked: bool) -> AnyElement {
    let fill = if p.light {
        gpui::rgb(0x5c5c5c)
    } else {
        p.primary
    };
    let check = if p.light {
        gpui::rgb(0xffffff)
    } else {
        p.primary_foreground
    };
    div()
        .flex_shrink_0()
        .size(px(16.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(5.0))
        .border_1()
        .border_color(hsla(if checked { fill } else { p.hairline }))
        .when(checked, |this| {
            this.bg(hsla(fill))
                .child(modal_icon(CHECK_ICON, 13.0, check))
        })
        .into_any_element()
}

/// The progress bar: the ink at low strength for the track, stronger for what is done.
fn progress_bar(p: &ModalPalette, done: u64, total: u64) -> AnyElement {
    let share = if total == 0 {
        0.0
    } else {
        (done as f32 / total as f32).clamp(0.0, 1.0)
    };
    let ink = if p.light { 0x000000 } else { 0xffffff };
    div()
        .w_full()
        .h(px(6.0))
        .rounded(px(3.0))
        .bg(hsla(modal_rgba(ink, 0.10)))
        .overflow_hidden()
        .child(
            div()
                .h_full()
                .w(gpui::relative(share))
                .rounded(px(3.0))
                .bg(hsla(modal_rgba(ink, 0.55))),
        )
        .into_any_element()
}

impl GpuiImportChatsWindow {
    fn sources_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let mut panel = modal_panel(&p);
        let sources: Vec<Value> = self.scan["sources"].as_array().cloned().unwrap_or_default();
        for (index, source) in sources.iter().enumerate() {
            let id = source["id"].as_str().unwrap_or_default().to_string();
            let name = source["name"].as_str().unwrap_or_default().to_string();
            let detected = source["detected"] == true;
            let on = detected && !self.filters.off_sources.contains(&id);
            let row_id = SharedString::from(format!("import-chats-source-{id}"));
            let toggle_id = id.clone();
            panel = panel.child(
                h_flex()
                    .id(row_id)
                    .role(gpui::Role::Switch)
                    .aria_toggled(a11y_toggled(on))
                    .aria_label(SharedString::from(name.clone()))
                    .w_full()
                    .items_center()
                    .gap(px(10.0))
                    .px(px(12.0))
                    .py(px(9.0))
                    .when(index > 0, |row| {
                        row.border_t_1().border_color(hsla(p.hairline))
                    })
                    .when(!detected, |row| row.opacity(0.6))
                    .child(import_source_logo(&p, &id, 20.0))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .line_height(px(18.57))
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(tr_text(name)),
                            )
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .line_height(px(17.14))
                                    .text_color(hsla(p.muted))
                                    .child(tr_text(source_counts(source))),
                            ),
                    )
                    .child(modal_switch(&p, on, !detected))
                    .when(detected, |row| {
                        row.switch_row_press(
                            switch_row_wash(p.foreground),
                            false,
                            bind_press(cx, move |this: &mut Self, window, cx| {
                                let id = toggle_id.clone();
                                this.change(window, cx, |filters| {
                                    if !filters.off_sources.remove(&id) {
                                        filters.off_sources.insert(id);
                                    }
                                });
                            }),
                        )
                    }),
            );
        }
        panel.into_any_element()
    }

    fn options_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let hidden = self.scan["hiddenMissingFolders"].as_u64().unwrap_or(0);
        let folders_hint = if self.filters.active_folders {
            if hidden > 0 {
                format!(
                    "{} whose folder is gone are hidden. Turn off to import them as read-only.",
                    chats_word(hidden)
                )
            } else {
                "Chats whose folder is gone are hidden. Turn off to import them as read-only."
                    .to_string()
            }
        } else {
            "Chats whose folder is gone come in as read-only history.".to_string()
        };
        let skip = self.filters.skip_duplicates;
        let active = self.filters.active_folders;
        modal_panel(&p)
            .child(
                modal_panel_row(
                    &p,
                    "Skip duplicates",
                    Some(if skip {
                        "Chats already in Ghostex are left out."
                    } else {
                        "Chats already in Ghostex get their titles and messages refreshed, never a second copy."
                    }),
                    modal_switch(&p, skip, false),
                    false,
                )
                .id("import-chats-skip-duplicates")
                .role(gpui::Role::Switch)
                .aria_toggled(a11y_toggled(skip))
                .aria_label("Skip duplicates")
                .switch_row_press(
                    switch_row_wash(p.foreground),
                    false,
                    bind_press(cx, |this: &mut Self, window, cx| {
                        this.change(window, cx, |filters| {
                            filters.skip_duplicates = !filters.skip_duplicates
                        })
                    }),
                ),
            )
            .child(
                modal_panel_row(
                    &p,
                    "Active folders",
                    Some(folders_hint),
                    modal_switch(&p, active, false),
                    true,
                )
                .id("import-chats-active-folders")
                .role(gpui::Role::Switch)
                .aria_toggled(a11y_toggled(active))
                .aria_label("Active folders")
                .switch_row_press(
                    switch_row_wash(p.foreground),
                    false,
                    bind_press(cx, |this: &mut Self, window, cx| {
                        this.change(window, cx, |filters| {
                            filters.active_folders = !filters.active_folders
                        })
                    }),
                ),
            )
            .into_any_element()
    }

    fn projects_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let projects: Vec<Value> = self.scan["projects"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let all =
            !projects.is_empty() && projects.iter().all(|project| project["selected"] == true);
        let listed_chats: u64 = projects
            .iter()
            .filter_map(|project| project["chats"].as_u64())
            .sum();
        let keys: Vec<String> = projects
            .iter()
            .filter_map(|project| project["key"].as_str().map(str::to_string))
            .collect();
        let count_label = |text: String| {
            div()
                .flex_shrink_0()
                .text_size(px(12.0))
                .text_color(hsla(p.muted))
                .child(text)
        };
        let mut panel = modal_panel(&p).child(
            h_flex()
                .id("import-chats-all-projects")
                .role(gpui::Role::CheckBox)
                .aria_toggled(a11y_toggled(all))
                .aria_label("All projects")
                .w_full()
                .items_center()
                .gap(px(10.0))
                .px(px(12.0))
                .py(px(9.0))
                .cursor_pointer()
                .hover(|row| row.bg(hsla(switch_row_wash(p.foreground))))
                .on_click(cx.listener(move |this, _, window, cx| {
                    let keys = keys.clone();
                    this.change(window, cx, |filters| {
                        if all {
                            filters.excluded_projects.extend(keys);
                        } else {
                            filters.excluded_projects.clear();
                        }
                    });
                }))
                .child(checkbox(&p, all))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(13.0))
                        .font_weight(FontWeight::MEDIUM)
                        .child(match projects.len() {
                            1 => "All 1 project".to_string(),
                            count => format!("All {count} projects"),
                        }),
                )
                .child(count_label(chats_word(listed_chats))),
        );
        for project in &projects {
            let key = project["key"].as_str().unwrap_or_default().to_string();
            let selected = project["selected"] == true;
            let folder_gone = project["folderExists"] == false;
            let path = project["path"].as_str().unwrap_or_default().to_string();
            let detail = crate::app::screenshot_mode::masked_string(if folder_gone {
                format!("Folder gone, read-only \u{b7} {path}")
            } else {
                path
            });
            panel = panel.child(
                h_flex()
                    .id(SharedString::from(format!("import-chats-project-{key}")))
                    .role(gpui::Role::CheckBox)
                    .aria_toggled(a11y_toggled(selected))
                    .aria_label(SharedString::from(
                        project["name"].as_str().unwrap_or_default().to_string(),
                    ))
                    .w_full()
                    .items_center()
                    .gap(px(10.0))
                    .px(px(12.0))
                    .py(px(7.0))
                    .border_t_1()
                    .border_color(hsla(p.hairline))
                    .cursor_pointer()
                    .hover(|row| row.bg(hsla(switch_row_wash(p.foreground))))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let key = key.clone();
                        this.change(window, cx, |filters| {
                            if !filters.excluded_projects.remove(&key) {
                                filters.excluded_projects.insert(key);
                            }
                        });
                    }))
                    .child(checkbox(&p, selected))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .line_height(px(18.0))
                                    .whitespace_nowrap()
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .child(crate::app::screenshot_mode::masked_string(
                                        project["name"].as_str().unwrap_or_default(),
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .line_height(px(15.0))
                                    .text_color(hsla(p.muted))
                                    .whitespace_nowrap()
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .child(detail),
                            ),
                    )
                    .child(count_label(chats_word(
                        project["chats"].as_u64().unwrap_or(0),
                    ))),
            );
        }
        panel.into_any_element()
    }

    fn picking_body(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let mut body = v_flex().w_full().gap(px(12.0));
        // CDXC:ChatImport 2026-12-05 DECISION: the window's notices are the app's notice card
        // (native_modal_kit/notice_card.rs), as on the phone (ImportChatsScreen.tsx), and the
        // setting-off card's main button turns the setting on right there.
        if self.scan["allowed"] == false {
            return body
                .child(
                    NoticeCard::new(
                        "import-chats-off",
                        "titlebar/eye-off.svg",
                        "Read chats from outside Ghostex is off",
                    )
                    .body(
                        "So Ghostex doesn't read Claude Code, the Claude desktop app or T3 Code. \
                         Turn it on to import their chats.",
                    )
                    .detail(self.turn_on_failed.then_some(
                        "It still reads as off. Try again, or turn it on in Settings > Accounts.",
                    ))
                    .action(
                        NoticeAction::primary(
                            "Turn it on",
                            bind_press(cx, |this: &mut Self, window, cx| this.turn_on(window, cx)),
                        )
                        .busy(self.turning_on),
                    )
                    .render(&NoticeColors::modal(&p)),
                )
                .into_any_element();
        }
        body = body
            .child(self.sources_panel(cx))
            .child(modal_hint(
                &p,
                "Claude desktop app cloud sessions live only on Anthropic's servers, so only \
                 local Code sessions are listed.",
            ))
            .child(modal_segmented_control(
                &p,
                "import-chats-range",
                &RANGES
                    .iter()
                    .map(|(_, label)| ModalSegmentedItem { icon: None, label })
                    .collect::<Vec<_>>(),
                RANGES
                    .iter()
                    .position(|(id, _)| *id == self.filters.range)
                    .unwrap_or(1),
                |this: &mut Self, index, window, cx| {
                    this.change(window, cx, |filters| filters.range = RANGES[index].0)
                },
                cx,
            ))
            .child(self.options_panel(cx));
        if self.scan["projects"]
            .as_array()
            .is_some_and(|projects| !projects.is_empty())
        {
            body = body.child(self.projects_panel(cx));
        } else if self.scan["detected"] == true && self.scan["hasImported"] == true {
            body = body.child(
                NoticeCard::new(
                    "import-chats-nothing-new",
                    "titlebar/circle-check.svg",
                    "Nothing new to import",
                )
                .body("No new chats since your last import.")
                .render(&NoticeColors::modal(&p)),
            );
        } else if self.scan["detected"] == true {
            body = body.child(
                NoticeCard::new(
                    "import-chats-no-match",
                    "titlebar/filter.svg",
                    "No chats match these filters",
                )
                .render(&NoticeColors::modal(&p)),
            );
        } else {
            body = body.child(
                NoticeCard::new(
                    "import-chats-none-found",
                    "titlebar/file-search.svg",
                    "No chats found",
                )
                .body(
                    "No chats from Claude Code, the Claude desktop app or T3 Code were found on \
                     this computer.",
                )
                .render(&NoticeColors::modal(&p)),
            );
        }
        for error in self.scan["errors"].as_array().into_iter().flatten() {
            if let Some(error) = error.as_str() {
                body = body.child(modal_hint(&p, error.to_string()));
            }
        }
        body.into_any_element()
    }

    fn progress_body(&self) -> AnyElement {
        let p = self.palette;
        let number = |key: &str| self.progress[key].as_u64().unwrap_or(0);
        let (done, total) = (number("done"), number("total"));
        let mut body = v_flex().w_full().gap(px(12.0));
        if matches!(self.stage, Stage::Importing) {
            body = body.child(
                modal_panel(&p)
                    .p(px(14.0))
                    .gap(px(10.0))
                    .child(
                        h_flex()
                            .gap(px(8.0))
                            .items_center()
                            .child(modal_spinner(p.foreground))
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .child(format!("Importing {done} of {total}...")),
                            ),
                    )
                    .child(progress_bar(&p, done, total)),
            );
            body = body.child(modal_hint(
                &p,
                "You can close this window; the import keeps going.",
            ));
        } else {
            let imported = number("imported");
            let mut details = Vec::new();
            if number("refreshed") > 0 {
                details.push(format!("{} refreshed", number("refreshed")));
            }
            if number("skipped") > 0 {
                details.push(format!("{} skipped", number("skipped")));
            }
            if number("failed") > 0 {
                details.push(format!("{} failed", number("failed")));
            }
            let headline = if imported == 0 && number("refreshed") > 0 {
                format!("Done: {} refreshed", chats_word(number("refreshed")))
            } else {
                format!("Done: {} imported", chats_word(imported))
            };
            let mut panel = modal_panel(&p)
                .p(px(14.0))
                .gap(px(10.0))
                .child(div().text_size(px(13.0)).child(headline))
                .child(progress_bar(&p, total.max(1), total.max(1)));
            if !details.is_empty() {
                panel = panel.child(modal_hint(&p, details.join(", ")));
            }
            body = body.child(panel).child(modal_hint(
                &p,
                "They are in the sidebar, each in its project. Open one to read it; send a \
                 message to pick it up where it left off.",
            ));
            for error in self.progress["errors"].as_array().into_iter().flatten() {
                if let Some(error) = error.as_str() {
                    body = body.child(modal_error(&p, error.to_string()));
                }
            }
        }
        body.into_any_element()
    }

    fn footer(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        match self.stage {
            Stage::Looking | Stage::Picking => {
                // Off: the card's Turn it on is the window's one main button.
                if self.scan["allowed"] == false {
                    return modal_footer(vec![modal_action_button(
                        &p,
                        "import-chats-cancel",
                        "Cancel",
                        None,
                        ModalButtonTone::Neutral,
                        false,
                        |this: &mut Self, window, cx| this.close(window, cx),
                        cx,
                    )]);
                }
                let chats = self.chats();
                let looking = matches!(self.stage, Stage::Looking);
                modal_footer(vec![
                    modal_action_button(
                        &p,
                        "import-chats-cancel",
                        "Cancel",
                        None,
                        ModalButtonTone::Neutral,
                        false,
                        |this: &mut Self, window, cx| this.close(window, cx),
                        cx,
                    ),
                    modal_action_button(
                        &p,
                        "import-chats-import",
                        if looking {
                            "Looking for chats...".to_string()
                        } else {
                            format!("Import {}", chats_word(chats))
                        },
                        (looking || self.counting).then(|| modal_spinner(p.primary_button_text())),
                        ModalButtonTone::Primary,
                        looking || chats == 0,
                        |this: &mut Self, window, cx| this.start(window, cx),
                        cx,
                    ),
                ])
            }
            Stage::Importing => modal_footer(vec![modal_action_button(
                &p,
                "import-chats-close",
                "Close",
                None,
                ModalButtonTone::Neutral,
                false,
                |this: &mut Self, window, cx| this.close(window, cx),
                cx,
            )]),
            Stage::Done => modal_footer(vec![modal_action_button(
                &p,
                "import-chats-open-sidebar",
                "Open sidebar",
                None,
                ModalButtonTone::Primary,
                false,
                |this: &mut Self, window, cx| this.close(window, cx),
                cx,
            )]),
        }
    }
}

impl Render for GpuiImportChatsWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let place = format!(
            "{} \u{b7} Local",
            os_name(self.scan["layout"].as_str().unwrap_or_default())
        );
        let header = modal_header(&p, "Import Chats", Some(place));
        let mut body = match self.stage {
            Stage::Looking => v_flex()
                .w_full()
                .child(modal_hint(
                    &p,
                    "Looking for chats from Claude Code, the Claude desktop app and T3 Code...",
                ))
                .into_any_element(),
            Stage::Picking => self.picking_body(cx),
            Stage::Importing | Stage::Done => self.progress_body(),
        };
        if let Some(error) = self.error.clone() {
            body = v_flex()
                .w_full()
                .gap(px(12.0))
                .child(body)
                .child(modal_error(&p, error))
                .into_any_element();
        }
        let footer = self.footer(cx);
        modal_shell_scrolling(
            &p,
            "ghostex-gpui-import-chats-modal",
            "ghostex-gpui-import-chats-modal-body",
            &self.focus_handle,
            &self.fit,
            Self::on_key_down,
            header,
            body,
            Some(footer),
            None,
            cx,
        )
    }
}

impl ModalCornerClose for GpuiImportChatsWindow {
    fn close_from_corner(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close(window, cx);
    }
}
