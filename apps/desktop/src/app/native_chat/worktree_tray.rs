//! The bar on top of a new chat's message box: the project, where the chat starts and its branch at
//! the left, the computer at the right end, with each choice's shortcut shown in its hover tooltip.
//! The draft's "No project" and "Coordinator" toggle pills live in the composer's own top strip
//! (`pills_strip.rs`). gx-chat-core decides the worktree/branch parts
//! (`packages/gx-chat-core/src/menus/draft_worktree.rs`); this file measures the parts, draws them
//! and opens their menus. The phone draws the worktree bar in
//! `apps/mobile/app/src/chat/native/composer/WorktreeTray.tsx`.
//!
//! The project and computer parts, and the base branch and worktree lists, open the search card
//! in `draft_project_picker.rs`; the Cloud Box boot card is
//! `box_picker.rs`; the hotkeys that open each part are `tray_hotkeys.rs`.
//!
//! CDXC:Worktrees 2026-10-31 DECISION:
//! User (Q828): the tray sits on top of the message box, attached to it like a tab, while the chat is
//! new.
//!
//! CDXC:Worktrees 2026-12-26 DECISION:
//! User, of the bar holding only the computer in Ghostex Flow: "i dont like how this bar above the pills looks like in this case and i'm not sure why it's not showing me the stuff about where the session should start". They picked "B. Full bar, computer on the right" (Q2955): the bar keeps its full width, project, folder or worktree and branch at its left, the computer at its right, each with a small arrow, the same in Ghostex Classic and Flow. Without a project Flow says No project there (Classic has the No project pill below), and a computer left alone reads "Starts on m7-arch". It replaces the › line of 2026-11-04 (Q1227), whose parts still have no border of their own, and its two rows on a narrow bar: there the computer, then the folder, go down to their icons, with their words in the tooltip.
use super::tray_layout::{BarPart, fit_bar};
use super::{appearance::ChatAppearance, composer::hotkey_chord, state::NativeChatView};
use crate::app::native_chat::cursor::ChatCursor as _;
use crate::app::window::native_modal_kit::ComputerGlyph;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Bounds, Context, InteractiveElement as _, IntoElement, ParentElement as _, Pixels,
    StatefulInteractiveElement as _, Styled as _, Window, div, px, rgb, svg,
};
use gpui_component::ElementExt as _;
use serde_json::{Value, json};
use std::cell::Cell;
use std::rc::Rc;

const PROJECT_PART: &str = "chat-draft-project";
const COMPUTER_PART: &str = "chat-draft-machine";
const WHERE_TRIGGER: &str = "chat-worktree-where";
const DETAIL_TRIGGER: &str = "chat-worktree-detail";
const REPOS_TRIGGER: &str = "chat-worktree-repos";
const CLOUD_TRIGGER: &str = "chat-cloud-box-picker";
const FAILED_COLOR: u32 = 0xef4444;
const STAR_COLOR: u32 = 0xf5b301;
const MENU_WIDTH: f32 = 280.0;
/// The message box's corner radius (`composer.rs`), which the tray is inset by.
/// The gap the composer's footer leaves between the tray and the box (`composer.rs`).
const FOOTER_GAP: f32 = 8.0;
/// The tray's own padding at its sides.
const TRAY_PADDING: f32 = 8.0;
/// A part: its height, the hover wash's inset at each side, its icon and the gap after it.
const PART_HEIGHT: f32 = 24.0;
const PART_PADDING: f32 = 6.0;
const ICON: f32 = 13.0;
const GAP: f32 = 5.0;
const FONT: f32 = 13.0;
/// The arrow of a part that opens something.
const ARROW: f32 = 11.0;
/// What a computer that is all the bar has to say reads.
const ALONE: &str = "Starts on";
/// The least a cut part keeps of its words.
const MIN_WORDS: f32 = 36.0;

/// What a part does when it is clicked or its hotkey is pressed.
#[derive(Clone)]
enum PartAction {
    /// Only shown (a computer with nowhere else to go, an unswitchable agent).
    None,
    /// The project search, or the computers that have the project (`draft_project_picker.rs`).
    Place { machines: bool },
    /// The base branch or worktree list in the search card (`draft_project_picker.rs`).
    List {
        kind: super::draft_project_picker::DraftListKind,
        rows: Vec<Value>,
    },
    /// The chat menu with these rows, from the part.
    Menu {
        trigger: &'static str,
        rows: Vec<Value>,
        width: f32,
    },
}

/// The where part of a project on another computer while no place is picked for it.
const WHERE_UNPICKED: &str = "Where it runs";

impl Part {
    fn opens(&self) -> bool {
        !matches!(self.action, PartAction::None)
    }
}

#[derive(Clone)]
struct Part {
    id: &'static str,
    glyph: Option<String>,
    /// The computer the chat starts on, whose own icon the part draws.
    computer: Option<ComputerGlyph>,
    star: bool,
    prefix: Option<String>,
    label: String,
    muted: bool,
    tooltip: String,
    hotkey: Option<&'static str>,
    action: PartAction,
    bounds: Rc<Cell<Bounds<Pixels>>>,
}

/// The chat menu's rows with the core's `glyph` turned into the desktop's icon path.
fn menu_rows(rows: &Value) -> Vec<Value> {
    rows.as_array()
        .into_iter()
        .flatten()
        .map(|row| {
            let mut row = row.clone();
            if let Some(glyph) = row["glyph"].as_str().map(str::to_owned) {
                row["iconPath"] = json!(format!("titlebar/{glyph}.svg"));
            }
            row
        })
        .collect()
}

impl NativeChatView {
    /// Whether this chat is an unsent draft whose setup bar should be visible even before
    /// `/api/draftWorktree` answers (e.g. No project or a slow remote computer).
    fn draft_setup_bar_fallback_active(&self) -> bool {
        self.snapshot["availableAgents"].is_array()
            && !self.snapshot["firstMessageCard"].is_object()
            && !self.pending_send
            && self.snapshot["working"] != true
            && self.items.is_empty()
            && self.snapshot["queue"]["prompts"]
                .as_array()
                .is_none_or(Vec::is_empty)
    }

    /// The `worktreeTray` snapshot object when present, or an empty object for the fallback draft
    /// setup bar while it is still an unsent draft. When the user picked a pending target project
    /// before Send, overlays its prewarmed `/api/draftWorktree` options (or hides stale source
    /// project branches while loading) without moving the session.
    pub(super) fn effective_draft_tray(&self) -> Option<Value> {
        let base = if let Some(tray) = self
            .snapshot
            .get("worktreeTray")
            .filter(|tray| tray.is_object())
        {
            Some(tray.clone())
        } else {
            self.draft_setup_bar_fallback_active().then(|| json!({}))
        }?;
        let Some(target) = self.pending_draft_target.as_ref() else {
            return Some(base);
        };
        if target.is_main_hub {
            return Some(json!({
                "projectName": target.label,
                "busy": false,
                "status": Value::Null,
            }));
        }
        if let Some(pending) = self
            .pending_target_tray
            .as_ref()
            .filter(|pending| pending.project_id == target.project_id)
            && let Some(preview) = ghostex_gx_chat_core::menus::draft_worktree::preview_tray(
                &pending.answer,
                self.pending_worktree_mode.as_deref(),
                pending.base_branch.as_deref(),
                pending.worktree_key.as_deref(),
            )
        {
            return Some(preview);
        }
        // Target project's tray is still loading (or on another computer): show its project/computer
        // immediately without showing the old project's branches/worktrees. A place the user picked
        // stays on screen, without a base branch: only that project knows its own. A project on
        // another computer is read once the chat is there and starts where it remembers, so until
        // a place is picked the bar names none.
        let other_computer = target.machine_id != self.config.machine_id;
        if (self.pending_worktree_mode.is_some() || other_computer)
            && let Some(mut picked) = ghostex_gx_chat_core::menus::draft_worktree::preview_tray(
                &json!({ "available": true, "projectName": target.label }),
                self.pending_worktree_mode.as_deref(),
                None,
                None,
            )
        {
            picked["detail"] = Value::Null;
            if self.pending_worktree_mode.is_none() {
                picked["where"]["label"] = json!(WHERE_UNPICKED);
                for row in picked["where"]["menu"].as_array_mut().into_iter().flatten() {
                    row["checked"] = json!(false);
                }
            }
            return Some(picked);
        }
        Some(json!({
            "projectName": target.label,
            "busy": false,
            "status": Value::Null,
        }))
    }

    /// Whether the bar is on screen (the hotkeys act only then).
    pub(super) fn worktree_tray_shown(&self) -> bool {
        self.effective_draft_tray().is_some()
    }

    /// Whether the draft's "No project" and "Coordinator" toggle pills should show in the
    /// composer's pill strip (`pills_strip.rs`): while this draft is unsent and idle.
    pub(super) fn draft_toggle_pills_shown(&self) -> bool {
        self.effective_draft_tray()
            .is_some_and(|tray| tray["busy"] != true && tray["status"].is_null())
    }

    /// Toggles Coordinator mode on this draft, showing the coordinator first-message card and a
    /// toast prompting the user to pick model/effort and click Send.
    pub(super) fn toggle_draft_coordinator(&mut self, cx: &mut Context<Self>) {
        self.draft_coordinator_mode = !self.draft_coordinator_mode;
        self.draft_setup_changed = true;
        if self.draft_coordinator_mode {
            if let Some(app) = self.config.app.as_ref().and_then(|app| app.upgrade()) {
                cx.defer(move |cx| {
                    app.update(cx, |app, cx| {
                        app.gx_store_create_toast(
                            "info",
                            "Coordinator",
                            Some(
                                "Pick a model and effort, then click Send to start this coordinator.",
                            ),
                            cx,
                        );
                    });
                });
            }
        }
        cx.notify();
    }

    /// Tells the chat core when the draft's Coordinator switch moved, so the Reasoning list dims
    /// the levels a coordinator can't run on at once (gx-chat-core menus/draft_coordinator.rs).
    /// Checked on every frame because the switch also turns on with the chat (New coordinator) and
    /// a new session's core has heard nothing yet. Send turns the switch off here while the chat
    /// becomes a coordinator, which the core is not told, so nothing lights up in between.
    pub(super) fn sync_draft_coordinator(&mut self, cx: &mut Context<Self>) {
        let on = self.draft_coordinator_mode;
        if self.draft_coordinator_sent == Some(on) || (!on && !self.draft_toggle_pills_shown()) {
            return;
        }
        self.draft_coordinator_sent = Some(on);
        self.invoke(json!({ "type": "setDraftCoordinator", "on": on }), cx);
    }

    /// The bar's parts from left to right, the computer last.
    ///
    /// CDXC:Worktrees 2026-11-25 DECISION:
    /// User: "no need to be able to pick the model again here wtf. it's already there bottom left of
    /// the chat box". The bar carries no model or effort part; Option+P opens the model pop-up from
    /// the chat box's own model pill (`option_pills.rs`).
    fn tray_parts(&self, tray: &Value, cx: &Context<Self>) -> Vec<Part> {
        let mut parts = Vec::new();
        let no_project = self.draft_is_no_project(cx);
        let project_name = if no_project {
            // Classic says it with the No project pill of the strip below, which Flow leaves out.
            self.config
                .in_flow
                .then(|| ghostex_gx_core::NO_PROJECT_NAME.to_owned())
        } else {
            tray["projectName"]
                .as_str()
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .map(str::to_owned)
                .or_else(|| self.draft_choice(cx).map(|choice| choice.label))
        };
        let computer = (no_project || project_name.is_some())
            .then(|| self.draft_machine_part(cx))
            .flatten();
        if let Some(name) = project_name {
            parts.push(Part {
                id: PROJECT_PART,
                glyph: Some(if no_project { "message" } else { "folder" }.into()),
                computer: None,
                star: false,
                prefix: None,
                tooltip: format!("Project: {name}"),
                label: name,
                muted: false,
                hotkey: Some("newChatPickProject"),
                action: PartAction::Place { machines: false },
                bounds: self.draft_project_chip_bounds.clone(),
            });
        }
        if !no_project {
            let place_of = &tray["where"];
            if let Some(label) = place_of["label"].as_str() {
                parts.push(Part {
                    id: WHERE_TRIGGER,
                    glyph: Some(place_of["glyph"].as_str().unwrap_or("folder-open").into()),
                    computer: None,
                    star: false,
                    prefix: None,
                    label: label.to_owned(),
                    muted: false,
                    tooltip: if label == WHERE_UNPICKED {
                        label.to_string()
                    } else {
                        format!("Where it runs: {label}")
                    },
                    hotkey: Some("newChatPickWhere"),
                    action: PartAction::Menu {
                        trigger: WHERE_TRIGGER,
                        rows: menu_rows(&place_of["menu"]),
                        width: MENU_WIDTH,
                    },
                    bounds: self.worktree_tray_where_bounds.clone(),
                });
            }
            let detail = &tray["detail"];
            if let Some(label) = detail["label"].as_str() {
                let cloud = detail["kind"] == "cloudBox";
                let has_menu = detail["menu"].is_array();
                let list_kind = match detail["kind"].as_str() {
                    Some("baseBranch") => {
                        Some(super::draft_project_picker::DraftListKind::BaseBranch)
                    }
                    Some("worktree") => Some(super::draft_project_picker::DraftListKind::Worktree),
                    Some("folderBranch") => {
                        Some(super::draft_project_picker::DraftListKind::FolderBranch)
                    }
                    _ => None,
                };
                parts.push(Part {
                    id: if cloud { CLOUD_TRIGGER } else { DETAIL_TRIGGER },
                    glyph: Some(detail["glyph"].as_str().unwrap_or("git-branch").into()),
                    computer: None,
                    star: detail["star"] == true,
                    prefix: detail["prefix"].as_str().map(str::to_owned),
                    label: label.to_owned(),
                    muted: !has_menu || detail["placeholder"] == true,
                    tooltip: detail["tooltip"].as_str().unwrap_or(label).to_owned(),
                    hotkey: has_menu.then_some("newChatPickBranch"),
                    action: if let (true, Some(kind)) = (has_menu, list_kind) {
                        let mut rows = menu_rows(&detail["menu"]);
                        // The search's "Create <typed> from <branch>" (This folder's branch only).
                        if let Some(from) = detail["create"]["from"].as_str() {
                            rows.push(json!({
                                "createFrom": from,
                                "command": detail["create"]["command"].clone(),
                            }));
                        }
                        PartAction::List { kind, rows }
                    } else if has_menu {
                        PartAction::Menu {
                            trigger: if cloud { CLOUD_TRIGGER } else { DETAIL_TRIGGER },
                            rows: menu_rows(&detail["menu"]),
                            width: detail["menuWidth"]
                                .as_f64()
                                .map_or(MENU_WIDTH, |w| w as f32),
                        }
                    } else {
                        PartAction::None
                    },
                    bounds: self.worktree_tray_detail_bounds.clone(),
                });
            }
            // A new worktree of a project with several repos: which repos go in it (chat core
            // `menus/draft_worktree.rs` `repos_part`).
            let repos = &tray["repos"];
            if let Some(label) = repos["label"].as_str() {
                parts.push(Part {
                    id: REPOS_TRIGGER,
                    glyph: Some(repos["glyph"].as_str().unwrap_or("folders").into()),
                    computer: None,
                    star: false,
                    prefix: None,
                    label: label.to_owned(),
                    muted: false,
                    tooltip: repos["tooltip"].as_str().unwrap_or(label).to_owned(),
                    hotkey: None,
                    action: PartAction::Menu {
                        trigger: REPOS_TRIGGER,
                        rows: menu_rows(&repos["menu"]),
                        width: MENU_WIDTH,
                    },
                    bounds: self.worktree_tray_repos_bounds.clone(),
                });
            }
        }
        if let Some((label, icon, pickable)) = computer {
            parts.push(Part {
                id: COMPUTER_PART,
                glyph: None,
                computer: Some(icon),
                star: false,
                prefix: parts.is_empty().then(|| ALONE.to_owned()),
                tooltip: format!("Computer: {label}"),
                // The name a running chat's pill gives it (`where_pill.rs`).
                label: ghostex_gx_core::computer_short_names::computer_short_name(
                    &label,
                    crate::app::gx_store::computer_picked_short_name(
                        self.effective_draft_target().0,
                    )
                    .as_deref(),
                ),
                muted: !pickable,
                hotkey: pickable.then_some("newChatPickComputer"),
                action: if pickable {
                    PartAction::Place { machines: true }
                } else {
                    PartAction::None
                },
                bounds: self.draft_machine_chip_bounds.clone(),
            });
        }
        // CDXC:Drafts 2026-11-30 DECISION: User: "We shouldn't have two places where I can click to set the agent. Please only let me set the agent from the bottom left there in the chat box. I don't like having it also above the chat box." The bar has no agent part: a new chat's agent is picked on the model picker's agent tabs (gx-chat-core `picker::agent_tabs`), and New Chat: Agent (Option+A) opens that picker.
        parts
    }

    /// Opens what a part opens, from a click or its hotkey.
    fn open_tray_part(
        &mut self,
        action: &PartAction,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            PartAction::None => {}
            PartAction::Place { machines } => self.toggle_draft_place_picker(*machines, window, cx),
            PartAction::List { kind, rows } => {
                self.toggle_draft_list_picker(*kind, rows.clone(), bounds, window, cx)
            }
            PartAction::Menu {
                trigger,
                rows,
                width,
            } => {
                if self.chat_menu_toggled_shut(trigger, cx) {
                    return;
                }
                // Menus open upward from their part with their left edges lined up, as a composer
                // menu does, instead of the side panel's place that put them below the bar over the
                // chat box (CDXC:Worktrees 2026-11-10 in draft_project_picker.rs).
                self.menu_side = Some(super::option_menu::MenuSide::Left);
                self.show_chat_menu(rows.clone(), bounds, *width, window, cx);
            }
        }
    }

    /// A bar hotkey (`tray_hotkeys.rs`): opens its part's menu. A part the bar does not have
    /// (no other computer, nothing to pick next) does nothing.
    pub(super) fn run_tray_hotkey(
        &mut self,
        action_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tray) = self.effective_draft_tray() else {
            return;
        };
        if tray["busy"] == true {
            return;
        }
        // The agent is picked on the model picker's agent tabs (`tray_parts`).
        if action_id == "newChatPickAgent" {
            self.toggle_model_menu(None, window, cx);
            return;
        }
        let parts = self.tray_parts(&tray, cx);
        if let Some(part) = parts
            .iter()
            .find(|part| part.hotkey == Some(action_id))
            .cloned()
        {
            self.open_tray_part(&part.action, part.bounds.get(), window, cx);
        } else if action_id == "newChatPickProject" && self.draft_is_no_project(cx) {
            self.toggle_draft_place_picker(false, window, cx);
        }
    }

    /// A part's width whole, as its icon alone, and the least its words may be cut to, at the
    /// chat's zoom.
    fn measure_tray_part(&self, part: &Part, p: &ChatAppearance, window: &Window) -> BarPart {
        let s = p.scale;
        let mut style = window.text_style();
        style.font_family = p.font.clone().into();
        let text_width = |text: &str| {
            window
                .text_system()
                .shape_line(
                    text.to_owned().into(),
                    px(FONT * s),
                    &[style.to_run(text.len())],
                    None,
                )
                .width
                .as_f32()
        };
        // Every part has an icon, a computer's at its own width.
        let icon = part
            .computer
            .map_or(ICON * s, |computer| computer.width(ICON * s, s));
        let mut chrome = PART_PADDING * 2.0 * s + icon + GAP * s;
        if part.opens() {
            chrome += (ARROW + GAP) * s;
        }
        if let Some(prefix) = part.prefix.as_deref() {
            chrome += text_width(prefix) + GAP * s;
        }
        // A pixel of slack so a part measured whole is never drawn cut by rounding.
        let words = text_width(&part.label).ceil() + 1.0;
        BarPart {
            natural: chrome + words,
            min: chrome + words.min(MIN_WORDS * s),
            icon_only: chrome - GAP * s,
        }
    }

    fn render_tray_part(
        &self,
        part: Part,
        width: f32,
        size: BarPart,
        p: &ChatAppearance,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let opens = part.opens();
        let clickable = !busy && opens;
        let cut = width + 0.5 < size.natural;
        let icon_only = width < size.min;
        let bounds = part.bounds.clone();
        let visible = if cut { "" } else { part.label.as_str() };
        let title = part
            .tooltip
            .rsplit_once(": ")
            .filter(|(_, value)| !cut && *value == visible)
            .map_or(part.tooltip.as_str(), |(kind, _)| kind);
        let tooltip = crate::app::window::native_modal_kit::button_tooltip(
            visible,
            title,
            &hotkey_chord(part.hotkey),
        );
        let action = part.action.clone();
        let mut icon = if let Some(computer) = part.computer {
            Some(computer.element_in(ICON * s, s, p.muted, super::fonts::CHAT_MONO))
        } else {
            part.glyph.as_deref().map(|glyph| {
                svg()
                    .path(format!("titlebar/{glyph}.svg"))
                    .size(px(ICON * s))
                    .flex_shrink_0()
                    .text_color(if part.star {
                        rgb(STAR_COLOR).into()
                    } else {
                        p.muted
                    })
                    .into_any_element()
            })
        };
        div()
            .on_prepaint(move |painted, _, _| bounds.set(painted))
            .id(part.id)
            .role(gpui::Role::Button)
            .aria_label(part.tooltip.clone())
            .flex_shrink_0()
            .when(cut, |this| this.w(px(width)))
            .h(px(PART_HEIGHT * s))
            .px(px(PART_PADDING * s))
            .flex()
            .items_center()
            .gap(px(GAP * s))
            .rounded(px(6.0 * s))
            .text_size(px(FONT * s))
            .when(clickable, |this| {
                let trigger = part.bounds.clone();
                this.chat_cursor_pointer()
                    .hover(|style| style.bg(p.border))
                    .on_click(cx.listener(move |chat, _, window, cx| {
                        chat.open_tray_part(&action, trigger.get(), window, cx);
                    }))
            })
            .when_some(tooltip, |part, tip| part.tooltip(tip))
            // "Starts on" comes before the computer's icon, "from" after the branch's.
            .when(part.computer.is_none(), |this| this.children(icon.take()))
            .when_some(part.prefix, |this, prefix| {
                this.child(div().flex_shrink_0().text_color(p.muted).child(prefix))
            })
            .children(icon)
            .when(!icon_only, |this| {
                this.child(
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .text_color(if part.muted { p.muted } else { p.primary })
                        .child(part.label),
                )
            })
            .when(opens, |this| {
                this.child(
                    svg()
                        .path("titlebar/chevron-down.svg")
                        .size(px(ARROW * s))
                        .flex_shrink_0()
                        .text_color(p.muted),
                )
            })
            .into_any_element()
    }

    /// The bar's one row: the parts at its left, the computer at its right end.
    fn render_tray_row(
        &self,
        tray: &Value,
        p: &ChatAppearance,
        busy: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let s = p.scale;
        let parts = self.tray_parts(tray, cx);
        if parts.is_empty() {
            return None;
        }
        let sizes: Vec<BarPart> = parts
            .iter()
            .map(|part| self.measure_tray_part(part, p, window))
            .collect();
        // The room inside the tray: the box's width less the tray's inset, padding and border.
        let composer = self.composer_bounds.get().size.width.as_f32();
        let available = if composer > 0.0 {
            composer - (super::composer_rows::COMPOSER_RADIUS + TRAY_PADDING) * 2.0 * s - 2.0
        } else {
            0.0
        };
        // The computer says the least by its name, then the folder.
        let icons_first: Vec<usize> = [COMPUTER_PART, WHERE_TRIGGER]
            .into_iter()
            .filter_map(|id| parts.iter().position(|part| part.id == id))
            .collect();
        let widths = fit_bar(&sizes, &icons_first, available);
        let alone = parts.len() == 1;
        let mut left = Vec::new();
        let mut right = None;
        for (index, part) in parts.into_iter().enumerate() {
            let at_right = part.id == COMPUTER_PART && !alone;
            let part = self.render_tray_part(part, widths[index], sizes[index], p, busy, cx);
            if at_right {
                right = Some(part);
            } else {
                left.push(part);
            }
        }
        Some(
            div()
                .id("chat-worktree-breadcrumb")
                .role(gpui::Role::Toolbar)
                .aria_label("New chat setup")
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .child(div().flex().items_center().children(left))
                .children(right)
                .when(busy, |this| this.opacity(0.6))
                .into_any_element(),
        )
    }

    pub(crate) fn render_worktree_tray(
        &self,
        p: &ChatAppearance,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let tray = self.effective_draft_tray()?;
        // No folder or branch to pick in Gx Air, whose box has no pills; it shows how it goes when
        // the chat gets a worktree.
        if self.in_gx_air && tray["busy"] != true && tray["status"].is_null() {
            return None;
        }
        let s = p.scale;
        let busy = tray["busy"] == true;
        let row = self.render_tray_row(&tray, p, busy, window, cx);
        let status = &tray["status"];
        let status_line = match status["state"].as_str() {
            Some("creating") | Some("opened") => Some(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0 * s))
                    .min_w_0()
                    .px(px(PART_PADDING * s))
                    .text_size(px(12.5 * s))
                    .text_color(p.muted)
                    .child(
                        svg()
                            .path("titlebar/loader2.svg")
                            .size(px(13.0 * s))
                            .flex_shrink_0()
                            .text_color(p.muted),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .child(status["label"].as_str().unwrap_or_default().to_owned()),
                    )
                    .into_any_element(),
            ),
            Some("failed") => {
                let message = status["message"].as_str().unwrap_or_default().to_owned();
                // A line of its own, like the boot card, so the reason is never cut to a word.
                Some(
                    div()
                        .id("chat-worktree-failure")
                        .flex()
                        .w_full()
                        .items_center()
                        .gap(px(6.0 * s))
                        .min_w_0()
                        .px(px(PART_PADDING * s))
                        .text_size(px(12.5 * s))
                        .text_color(rgb(FAILED_COLOR))
                        .child(
                            svg()
                                .path("titlebar/alert-triangle.svg")
                                .size(px(13.0 * s))
                                .flex_shrink_0()
                                .text_color(rgb(FAILED_COLOR)),
                        )
                        .child(
                            div()
                                .id("chat-worktree-failure-message")
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .text_ellipsis()
                                .whitespace_nowrap()
                                .child(message.clone())
                                .tooltip(move |window, cx| {
                                    crate::app::screenshot_mode::tooltip(message.clone())
                                        .build(window, cx)
                                }),
                        )
                        .child(
                            div()
                                .id("chat-worktree-retry")
                                .role(gpui::Role::Button)
                                .aria_label("Try again")
                                .flex_shrink_0()
                                .h(px(PART_HEIGHT * s))
                                .px(px(10.0 * s))
                                .flex()
                                .items_center()
                                .rounded(px(6.0 * s))
                                .text_color(p.primary)
                                .chat_cursor_pointer()
                                .hover(|style| style.bg(p.border))
                                .child("Try again")
                                .on_click(cx.listener(|chat, _, window, cx| {
                                    chat.submit("send", window, cx);
                                })),
                        )
                        .into_any_element(),
                )
            }
            _ => None,
        };
        let folder_prompt = self.render_folder_prompt(&tray["folderPrompt"], p, cx);
        if row.is_none()
            && status_line.is_none()
            && folder_prompt.is_none()
            && !status["card"].is_object()
        {
            return None;
        }
        /*
        CDXC:Worktrees 2026-10-31 DECISION:
        User: "the bar above the composer must be transparent like it". The tray is part of the
        message box: the box's own fill and border (`composer_background`, which window glass turns
        into the bubble's wash), never the pane's solid background. It ends exactly on the box's top
        edge instead of reaching over its border, because two translucent fills stacked there read
        darker; the box's top border is the seam. It is inset by the box's corner radius so its sides
        meet the straight part of that edge, and the parts on it draw no fill of their own.
        */
        Some(
            div()
                .w_full()
                .relative()
                .px(px(super::composer_rows::COMPOSER_RADIUS * s))
                .mb(px(-FOOTER_GAP * s))
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(px(2.0 * s))
                        .px(px(TRAY_PADDING * s))
                        .pt(px(5.0 * s))
                        .pb(px(6.0 * s))
                        .rounded_t(px(12.0 * s))
                        .border_1()
                        .border_b_0()
                        .border_color(p.composer_border)
                        .bg(p.composer_background)
                        .children(row)
                        .children(status_line)
                        .children(folder_prompt)
                        .when(status["card"].is_object(), |tray| {
                            tray.child(self.render_cloud_box_card(&status["card"], p, cx))
                        }),
                )
                .into_any_element(),
        )
    }
}

impl NativeChatView {
    /// The line under the bar about This folder's branch switch (`menus/folder_branch.rs` in
    /// gx-chat-core): how it went, or why it waits, with the ways on as buttons. Its words wrap
    /// instead of being cut, so the reason always reads whole.
    fn render_folder_prompt(
        &self,
        prompt: &Value,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let message = prompt["message"].as_str()?.to_owned();
        let s = p.scale;
        let tone = prompt["tone"].as_str().unwrap_or_default();
        let (icon, color) = match tone {
            "busy" => ("titlebar/loader2.svg", p.muted),
            "done" => ("titlebar/check.svg", p.muted),
            "error" => ("titlebar/alert-triangle.svg", rgb(FAILED_COLOR).into()),
            _ => ("titlebar/alert-triangle.svg", p.muted),
        };
        let actions: Vec<AnyElement> = prompt["actions"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
            .filter_map(|(index, action)| {
                let label = action["label"].as_str()?.to_owned();
                let command = action["command"].clone();
                Some(
                    div()
                        .id(("chat-folder-branch-action", index))
                        .role(gpui::Role::Button)
                        .aria_label(label.clone())
                        .flex_shrink_0()
                        .h(px(PART_HEIGHT * s))
                        .px(px(8.0 * s))
                        .flex()
                        .items_center()
                        .rounded(px(6.0 * s))
                        .text_color(if index == 0 { p.primary } else { p.foreground })
                        .chat_cursor_pointer()
                        .hover(|style| style.bg(p.border))
                        .child(label)
                        .on_click(cx.listener(move |chat, _, window, cx| {
                            chat.handle_action(
                                &super::actions::NativeChatAction {
                                    command: command.clone(),
                                },
                                window,
                                cx,
                            );
                        }))
                        .into_any_element(),
                )
            })
            .collect();
        Some(
            div()
                .id("chat-folder-branch-prompt")
                .w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(4.0 * s))
                .px(px(PART_PADDING * s))
                .text_size(px(12.5 * s))
                .child(
                    div()
                        .flex()
                        .items_start()
                        .gap(px(6.0 * s))
                        .min_w_0()
                        .flex_1()
                        .py(px(4.0 * s))
                        .text_color(if tone == "error" { color } else { p.muted })
                        .child(
                            svg()
                                .path(icon)
                                .size(px(13.0 * s))
                                .mt(px(1.0 * s))
                                .flex_shrink_0()
                                .text_color(color),
                        )
                        .child(div().min_w_0().child(message)),
                )
                .children(actions)
                .into_any_element(),
        )
    }
}
