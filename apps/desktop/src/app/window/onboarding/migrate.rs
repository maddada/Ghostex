//! Bring your chats to Ghostex: the apps on this computer that have chats (of Claude Code, the Claude
//! desktop app, T3 Code, the ChatGPT and Codex apps), each with a switch and its count, and the date
//! range. The scan starts on Permissions, so a computer without chats skips this screen. Continue imports the picked ones through Import Chats (`/api/startChatImport`).
//!
//! CDXC:Onboarding 2026-12-10 DECISION:
//! User, on the new flow page (step 7): "i want this page to be about bringing your claude and
//! t3code sessions from those applications to ghostex and we need to do chatgpt app also. user can
//! pick which ones he wants to pick. please keep in mind we need to bring from all the accounts not
//! just 1 claude account". Replaces the reference's Migrate your config step (the terminal-setup
//! prompt and Run in a chat are gone). Every account's chats come in: gxserver reads each saved
//! account's folder (CDXC:ChatImport 2026-12-10 in server/src/chat_import/accounts.rs). The import
//! keeps Import Chats' own rules (each chat in its project folder, never twice, folders that still
//! exist).
use super::super::native_modal_kit::words::tr_text;
use super::super::native_modal_kit::{
    ModalSegmentedItem, SwitchRowExt as _, bind_press, hsla, modal_icon, modal_panel,
    modal_segmented_control, modal_switch, switch_row_wash,
};
use super::{GpuiOnboardingWindow, OnboardingCommand, Screen, footer_row, ui};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, Styled as _, div, px,
};
use serde_json::{Value, json};
use std::collections::BTreeSet;

/// The apps gxserver reads, in the order they show.
const SOURCES: [&str; 4] = ["claudeCode", "claudeDesktop", "t3Code", "codex"];
const RANGES: [(&str, &str); 3] = [
    ("7d", "Last 7 days"),
    ("30d", "Last 30 days"),
    ("all", "All time"),
];

#[derive(Default)]
pub(crate) struct ChatsState {
    /// The last scan's answer (`/api/scanImportableChats`).
    scan: Option<Value>,
    scanning: bool,
    failed: Option<String>,
    /// Apps a scan found new chats in: they stay listed when a shorter range has none.
    found: BTreeSet<String>,
    /// Apps the user switched off.
    pub(super) off: BTreeSet<String>,
    /// `7d`, `30d` or `all`; empty is Import Chats' default, 30 days.
    pub(super) range: String,
    /// The import started: how many chats it takes.
    pub(super) started: Option<u64>,
    starting: bool,
}

impl ChatsState {
    fn range(&self) -> &str {
        if self.range.is_empty() {
            "30d"
        } else {
            &self.range
        }
    }

    fn source(&self, id: &str) -> Option<&Value> {
        self.scan
            .as_ref()?
            .get("sources")?
            .as_array()?
            .iter()
            .find(|source| source["id"] == id)
    }

    fn new_count(&self, id: &str) -> u64 {
        self.source(id)
            .and_then(|source| source["new"].as_u64())
            .unwrap_or(0)
    }

    fn picked(&self) -> Vec<&'static str> {
        SOURCES
            .into_iter()
            .filter(|id| self.new_count(id) > 0 && !self.off.contains(*id))
            .collect()
    }

    fn picked_count(&self) -> u64 {
        self.picked().iter().map(|id| self.new_count(id)).sum()
    }

    fn allowed(&self) -> bool {
        self.scan
            .as_ref()
            .is_none_or(|scan| scan["allowed"] != false)
    }
}

impl GpuiOnboardingWindow {
    pub(super) fn enter_migrate(&mut self, cx: &mut Context<Self>) {
        if self.chats.scan.is_none() && !self.chats.scanning && self.chats.started.is_none() {
            self.scan_chats(cx);
        }
    }

    fn scan_chats(&mut self, cx: &mut Context<Self>) {
        self.chats.scanning = true;
        self.chats.failed = None;
        let params = json!({ "range": self.chats.range() });
        self.send(OnboardingCommand::ScanChats(params), cx);
        cx.notify();
    }

    /// Whether there are chats to bring. `None` until the scan answered, and when it could not say.
    pub(super) fn chats_found(&self) -> Option<bool> {
        let chats = &self.chats;
        if chats.scanning || chats.scan.is_none() || chats.failed.is_some() || !chats.allowed() {
            return None;
        }
        Some(!chats.found.is_empty() || chats.started.is_some())
    }

    /// Bring your chats, or the last screen when no app here has any.
    pub(super) fn go_to_chats(&mut self, cx: &mut Context<Self>) {
        let next = if self.chats_found() == Some(false) {
            Screen::Done
        } else {
            Screen::Migrate
        };
        self.go(next, cx);
    }

    /// The host's answer to `ScanChats`.
    pub(crate) fn receive_chat_scan(
        &mut self,
        result: Result<Value, String>,
        cx: &mut Context<Self>,
    ) {
        self.chats.scanning = false;
        match result {
            Ok(scan) => {
                self.chats.scan = Some(scan);
                for id in SOURCES {
                    if self.chats.new_count(id) > 0 {
                        self.chats.found.insert(id.to_string());
                    }
                }
                // Nothing in the last 30 days: older chats count too before the screen is skipped.
                if self.chats.found.is_empty()
                    && self.chats.range.is_empty()
                    && self.chats.allowed()
                {
                    self.chats.range = "all".to_string();
                    self.scan_chats(cx);
                    return;
                }
            }
            Err(error) => self.chats.failed = Some(error),
        }
        cx.notify();
    }

    /// The host's answer to `ImportChats`.
    pub(crate) fn receive_chat_import(
        &mut self,
        result: Result<Value, String>,
        cx: &mut Context<Self>,
    ) {
        self.chats.starting = false;
        match result {
            Ok(answer) => {
                self.chats.started = Some(answer["total"].as_u64().unwrap_or(0));
                self.go(Screen::Done, cx);
            }
            Err(error) => self.chats.failed = Some(error),
        }
        cx.notify();
    }

    fn set_chats_range(&mut self, range: &str, cx: &mut Context<Self>) {
        if self.chats.range() != range {
            self.chats.range = range.to_string();
            self.checkpoint();
            self.scan_chats(cx);
        }
    }

    fn toggle_chats_source(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.chats.off.remove(id) {
            self.chats.off.insert(id.to_string());
        }
        self.checkpoint();
        cx.notify();
    }

    /// Continue: import the picked apps' chats, or move on when there is nothing to import.
    pub(super) fn continue_from_chats(&mut self, cx: &mut Context<Self>) {
        if self.chats.starting || self.chats.scanning {
            return;
        }
        let picked = self.chats.picked();
        if self.chats.started.is_some() || picked.is_empty() {
            self.go(Screen::Done, cx);
            return;
        }
        self.chats.starting = true;
        self.chats.failed = None;
        let params = json!({ "sources": picked, "range": self.chats.range() });
        self.send(OnboardingCommand::ImportChats(params), cx);
        cx.notify();
    }

    /// Preview: a scan answered with `scan`, and the import started when `started`.
    #[allow(dead_code)]
    pub(crate) fn preview_chats(
        &mut self,
        scan: Value,
        started: Option<u64>,
        cx: &mut Context<Self>,
    ) {
        self.receive_chat_scan(Ok(scan), cx);
        self.chats.started = started;
    }

    fn chats_row(&self, index: usize, id: &'static str, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let count = self.chats.new_count(id);
        let usable = count > 0 && self.chats.started.is_none();
        let on = count > 0 && !self.chats.off.contains(id);
        let name = self
            .chats
            .source(id)
            .and_then(|source| source["name"].as_str())
            .unwrap_or(source_name(id))
            .to_string();
        let range = RANGES
            .iter()
            .find(|(key, _)| *key == self.chats.range())
            .map(|(_, label)| label.to_lowercase())
            .unwrap_or_default();
        let detail = if count == 0 {
            format!("No new chats from the {range}")
        } else if count == 1 {
            format!("1 chat from the {range}")
        } else {
            format!("{count} chats from the {range}")
        };
        div()
            .id(SharedString::from(format!("onboarding-chats-{id}")))
            .w_full()
            .flex()
            .items_center()
            .gap(px(12.0))
            .px(px(16.0))
            .py(px(12.0))
            .when(index > 0, |row| {
                row.border_t_1().border_color(hsla(p.hairline))
            })
            .when(!usable && count == 0, |row| row.opacity(0.6))
            .child(source_logo(&p, id))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(
                        div()
                            .text_size(px(14.0))
                            .line_height(px(19.0))
                            .font_weight(FontWeight::MEDIUM)
                            .child(tr_text(name)),
                    )
                    .child(
                        div()
                            .text_size(px(12.0))
                            .line_height(px(17.0))
                            .text_color(hsla(p.muted))
                            .child(tr_text(detail)),
                    ),
            )
            .child(modal_switch(&p, on, !usable))
            .when(usable, |row| {
                row.switch_row_press(
                    switch_row_wash(p.foreground),
                    false,
                    bind_press(cx, move |this: &mut Self, _, cx| {
                        this.toggle_chats_source(id, cx)
                    }),
                )
            })
            .into_any_element()
    }

    pub(super) fn render_migrate(&mut self, cx: &mut Context<Self>) -> (AnyElement, AnyElement) {
        let p = self.palette;
        let mut panel = modal_panel(&p).w_full().max_w(px(560.0));
        let shown: Vec<&'static str> = SOURCES
            .into_iter()
            .filter(|id| self.chats.found.contains(*id))
            .collect();
        for (index, id) in shown.iter().enumerate() {
            panel = panel.child(self.chats_row(index, id, cx));
        }
        let range_items: Vec<ModalSegmentedItem> = RANGES
            .iter()
            .map(|(_, label)| ModalSegmentedItem { icon: None, label })
            .collect();
        let selected = RANGES
            .iter()
            .position(|(key, _)| *key == self.chats.range())
            .unwrap_or(1);
        let range = div()
            .flex_none()
            .min_w(px(360.0))
            .when(self.chats.started.is_some(), |this| this.opacity(0.6))
            .child(modal_segmented_control(
                &p,
                "onboarding-chats-range",
                &range_items,
                selected,
                |this: &mut Self, index, _, cx| {
                    if this.chats.started.is_none()
                        && let Some((key, _)) = RANGES.get(index)
                    {
                        this.set_chats_range(key, cx);
                    }
                },
                cx,
            ));
        let status = if !self.chats.allowed() {
            Some("Reading chats from outside Ghostex is off in Settings > Accounts.".to_string())
        } else if let Some(error) = &self.chats.failed {
            Some(error.clone())
        } else if let Some(total) = self.chats.started {
            Some(if total == 1 {
                "Importing 1 chat. It shows up in the sidebar in its project.".to_string()
            } else {
                format!("Importing {total} chats. They show up in the sidebar in their projects.")
            })
        } else if shown.is_empty() {
            Some(if self.chats.scanning {
                "Looking for chats…".to_string()
            } else {
                "No chats found on this computer.".to_string()
            })
        } else {
            Some("Includes every account signed in on this computer.".to_string())
        };
        let body = div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .child(ui::title("Bring your chats to Ghostex"))
            .child(
                ui::subtitle(
                    &p,
                    "Pick the apps whose chats you want to keep working on here.",
                )
                .mt(px(6.0)),
            )
            .child(div().mt(px(24.0)).child(range))
            .child(
                div()
                    .mt(px(14.0))
                    .w_full()
                    .flex()
                    .justify_center()
                    .when(!shown.is_empty(), |list| list.child(panel)),
            )
            .when_some(status, |this, status| {
                this.child(
                    div()
                        .mt(px(14.0))
                        .max_w(px(560.0))
                        .text_center()
                        .text_size(px(13.0))
                        .line_height(px(19.0))
                        .text_color(hsla(p.muted))
                        .child(tr_text(status)),
                )
            })
            .into_any_element();
        let back = ui::back_button(
            &p,
            "onboarding-migrate-back",
            bind_press(cx, |this: &mut Self, _, cx| this.back(cx)),
        );
        let count = self.chats.picked_count();
        let label = if self.chats.started.is_none() && count > 0 && self.chats.allowed() {
            if count == 1 {
                "Import 1 chat".to_string()
            } else {
                format!("Import {count} chats")
            }
        } else {
            "Continue".to_string()
        };
        let next = ui::continue_button(
            &p,
            "onboarding-migrate-next",
            label,
            self.chats.starting,
            self.chats.scanning || self.chats.starting,
            bind_press(cx, |this: &mut Self, _, cx| this.continue_from_chats(cx)),
        );
        (body, footer_row(Some(back), vec![next]))
    }
}

fn source_name(id: &str) -> &'static str {
    match id {
        "claudeCode" => "Claude Code",
        "claudeDesktop" => "Claude desktop app",
        "t3Code" => "T3 Code",
        _ => "ChatGPT and Codex",
    }
}

/// An app's logo: Claude's mark in its orange, T3 Code's letters on a tile, Codex's mark.
fn source_logo(p: &super::super::native_modal_kit::ModalPalette, id: &str) -> AnyElement {
    let frame = div()
        .flex_shrink_0()
        .size(px(32.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(8.0))
        .border_1()
        .border_color(hsla(p.hairline))
        .bg(hsla(p.raised));
    match id {
        "t3Code" => frame
            .child(modal_icon(
                "modals/import-chats/t3-code.svg",
                20.0,
                p.foreground,
            ))
            .into_any_element(),
        "codex" => frame
            .child(modal_icon("agent-icons/codex.svg", 20.0, p.foreground))
            .into_any_element(),
        _ => frame
            .child(modal_icon(
                "agent-icons/claude.svg",
                20.0,
                gpui::rgb(0xd97757),
            ))
            .into_any_element(),
    }
}
