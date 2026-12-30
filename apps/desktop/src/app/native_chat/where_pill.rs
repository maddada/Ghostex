//! The where pill at the left end of the chat box's pill strip (pills_strip.rs): one pill split by
//! a hairline, the computer's own icon with the project on the left, the branch on the right.
//! Hovering it shows the card of where the session runs; a click opens the same details
//! above the box, where a click on a value copies it and the Folder row has Copy path and Open
//! folder. gx-chat-core words all of it (`wherePill`,
//! packages/gx-chat-core/src/extras/where_pill.rs, where the user's decision lives).
//!
//! While gxserver offers it (`wherePill.branchMenu`), the branch half is a button of its own with a
//! small chevron: it opens the branch list the new chat's bar opens (draft_project_picker.rs,
//! `DraftListKind::FolderBranch`), and a pick switches the chat's folder (the user's decision is
//! CDXC:Git 2026-11-30 in packages/gx-chat-core/src/extras/branch_picker.rs). The project half
//! still opens the details.
//!
//! The pill counts in the strip's fit (`pills_strip.rs`, `plan_strip_with_where`): hidden pages'
//! pills drop their titles first, then the pill shortens its texts (`WhereTier::Short`), then drops the
//! project (`WhereTier::Icon`), and only then do panel pills go into the "+N" pill. In a
//! band still too narrow it keeps its two icons alone (`WhereTier::Glyphs`).
//!
//! CDXC:SessionChat 2026-11-18 DECISION:
//! User, of the pill reading "Ghostex · This computer | main": "no need to mention the name of the
//! machine here. instead just show the icon of the machine that i set instead of the pc icon shown
//! there on the left". The pill no longer names the computer (the hover card and the details still
//! do); its icon is the computer's own, the one the sidebar draws for it (picked in Settings >
//! Devices, else its system's), and today's plain icons only while that is not known yet.
//!
//! CDXC:SessionChat 2026-12-26 DECISION:
//! User (Q2985, "Yes, all of it: the branch comes back and the computer's name goes"): the pill is
//! the same in Ghostex Flow as in Classic. It replaces the 2026-12-25 pill of Flow alone, which
//! named the computer because the branch was gone from it.

//!
//! CDXC:Chief 2026-12-28 DECISION:
//! User (Q3465), of one Ghostex AI row for all computers: "should show me the ghostex ai of other machines so i swithc in pill above chat box basically that's best way". On a Ghostex AI chat the pill ends in a chevron while another computer has a Ghostex AI, and its details start with those computers: a click opens that one's Ghostex AI, or starts it. The other computers' chats of now are no longer in Earlier Chats. The phone's: apps/mobile/app/src/chat/native/cards/WherePill.tsx.
//!
//! CDXC:Chief 2026-12-30 DECISION:
//! User (Q3689), of the Ghostex AI chat's pill (Ghostex AI's icon and name, the computer's icon, the dot, the chevron): "I don't want to see the Ghostex AI icon. Take that off. Just mention the name of the machine. I can click on the menu to change it", and that the dot stands outside the pill. On that chat the pill is the computer, its icon and name, and the other computers' dot stands after the pill. Every other chat keeps naming no computer (2026-11-18 above).

use super::{appearance::ChatAppearance, cursor::ChatCursor as _, state::NativeChatView};
use crate::app::gx_chat::session_directory::GhostexAiComputer;
use crate::app::native_sidebar::status::{
    STATUS_DOT_SIZE, computer_status_sentence, tile_status_color, tile_status_words,
};
use crate::app::native_sidebar::tooltips::CardInk;
use crate::app::window::native_modal_kit::ComputerGlyph;
use ghostex_gx_core::TileStatus;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, canvas, div, px, svg,
};
use serde_json::{Value, json};

/// The pill's menu id and its menu-toggle key (chat_pills.rs `trigger_id`).
pub(super) const WHERE_MENU: &str = "wherePill";
pub(super) const WHERE_TRIGGER: &str = "chat-pill-where";

/// The details menu's width and the hover card's (unscaled).
pub(super) const WHERE_MENU_WIDTH: f32 = 380.0;
const CARD_WIDTH: f32 = 380.0;

/// A detail row's height and the menu's padding around its rows (unscaled).
const ROW_HEIGHT: f32 = 24.0;
const ROWS_PAD_Y: f32 = 4.0;
/// A computer's row in a Ghostex AI chat's details, and the most of them shown before they scroll
/// (the half says there are more).
const COMPUTER_ROW_HEIGHT: f32 = 30.0;
const COMPUTER_ROWS_MOST: f32 = 8.5;

/// The pill's inner measures (unscaled): each half's side padding, an icon, the gap after it, and
/// the hairline between the halves.
const PAD: f32 = 8.0;
const ICON: f32 = 14.0;
const GAP: f32 = 5.0;
const HAIRLINE: f32 = 1.0;
const BORDER: f32 = 1.0;
/// The chevron after the branch while the branch half opens the branch list.
const CHEVRON: f32 = 11.0;
/// The dot of a Ghostex AI on another computer, and the gap between the pill and it.
const DOT: f32 = STATUS_DOT_SIZE;
const DOT_GAP: f32 = 8.0;
/// The branch half's own element id, the list's anchor.
pub(super) const BRANCH_TRIGGER: &str = "chat-pill-where-branch";

/// How much of the pill shows, widest first (`plan_strip_with_where`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum WhereTier {
    /// Project | branch.
    #[default]
    Full,
    /// Project | branch, shorter.
    Short,
    /// The computer's icon | branch, shorter.
    Icon,
    /// The computer's icon | the branch's icon, in a band too narrow for anything more
    /// (pills_strip.rs `plan_band`).
    Glyphs,
}

impl WhereTier {
    pub(super) const ALL: [WhereTier; 4] = [
        WhereTier::Full,
        WhereTier::Short,
        WhereTier::Icon,
        WhereTier::Glyphs,
    ];

    pub(super) fn index(self) -> usize {
        match self {
            WhereTier::Full => 0,
            WhereTier::Short => 1,
            WhereTier::Icon => 2,
            WhereTier::Glyphs => 3,
        }
    }

    /// The widest the place (the project, on a Ghostex AI chat the computer) and the branch may be
    /// (unscaled); 0 hides one. A computer's name is all that pill says, so it stays longer.
    fn caps(self, ghostex_ai: bool) -> (f32, f32) {
        match self {
            WhereTier::Icon if ghostex_ai => (90.0, 110.0),
            WhereTier::Full => (170.0, 220.0),
            WhereTier::Short => (130.0, 150.0),
            WhereTier::Icon => (0.0, 110.0),
            WhereTier::Glyphs => (0.0, 0.0),
        }
    }
}

/// The pill's texts, measured (unscaled).
struct Measured {
    /// The project's name, on a Ghostex AI chat the computer's.
    place: f32,
    ghostex_ai: bool,
    branch: Option<f32>,
    /// The branch half opens the branch list, so it ends in a chevron.
    switchable: bool,
    /// The pill switches between the computers' Ghostex AI, so it ends in a chevron.
    switches_computer: bool,
    /// A dot for the other computers' stands after the pill.
    elsewhere: bool,
}

/// The texts' widths at `tier` for the strip's fit: each measured width (a pixel over) under its
/// cap. The drawn labels take their text's own width under the same cap (`where_pill_element`).
fn text_widths(measured: &Measured, tier: WhereTier) -> (f32, Option<f32>) {
    let (place, branch) = tier.caps(measured.ghostex_ai);
    let fit = |width: f32, cap: f32| {
        if cap <= 0.0 {
            0.0
        } else {
            (width + 1.0).min(cap)
        }
    };
    (
        fit(measured.place, place),
        measured.branch.map(|width| fit(width, branch)),
    )
}

/// The width at `tier` (unscaled) of the pill's border box and the dot after it, the sum of what
/// `where_pill_element` draws.
fn pill_width(measured: &Measured, tier: WhereTier) -> f32 {
    let (place, branch) = text_widths(measured, tier);
    let mut width = 2.0 * BORDER + PAD + ICON + PAD;
    if place > 0.0 {
        width += GAP + place;
    }
    if measured.switches_computer {
        width += GAP + CHEVRON;
    }
    if measured.elsewhere {
        width += DOT_GAP + DOT;
    }
    if let Some(branch) = branch {
        width += HAIRLINE + PAD + ICON + PAD;
        if branch > 0.0 {
            width += GAP + branch;
        }
        if measured.switchable {
            width += GAP + CHEVRON;
        }
    }
    width
}

fn icon_path(name: &str) -> String {
    format!("titlebar/{name}.svg")
}

/// The computer's icon: this computer's own and the remote computer's own mark (picked for it, else
/// its system's), a Cloud Box's cloud or a box's.
fn machine_icon(pill: &Value) -> ComputerGlyph {
    let machine = &pill["machine"];
    match machine["kind"].as_str() {
        Some("cloudBox") => ComputerGlyph::bare("titlebar/computers/cloud.svg"),
        Some("box") => ComputerGlyph::bare("titlebar/box.svg"),
        Some("remote") => machine["serverId"]
            .as_str()
            .map(crate::app::gx_chat::session_directory::computer_icon)
            // An unknown computer's mark is the plain desktop, which reads as this computer.
            .filter(|icon| *icon != ComputerGlyph::PLAIN)
            .unwrap_or(ComputerGlyph::bare("titlebar/computers/server.svg")),
        _ => crate::app::gx_chat::session_directory::this_computer_icon()
            .unwrap_or(ComputerGlyph::PLAIN),
    }
}

/// The session runs on the computer you're on, beside another computer the sidebar lists: its icon
/// has its dot (native_sidebar/computer_mark.rs `with_here_dot`). A Cloud Box or a box is not the
/// computer, so it wears none.
fn here(pill: &Value) -> bool {
    !matches!(
        pill["machine"]["kind"].as_str(),
        Some("cloudBox" | "box" | "remote")
    ) && crate::app::gx_chat::session_directory::mark_this_computer()
}

/// The name in the pill's place half: the project, on a Ghostex AI chat the computer (the project
/// while the computer has no name).
fn place_name(pill: &Value) -> String {
    let computer = if is_ghostex_ai(pill) {
        text(&pill["machine"], "name")
    } else {
        String::new()
    };
    if computer.is_empty() {
        text(pill, "project")
    } else {
        computer
    }
}

fn is_ghostex_ai(pill: &Value) -> bool {
    pill["mainHub"] == true
}

/// The computers a Ghostex AI chat's pill switches between; none on any other chat, nor on one that
/// can still move, whose header picks its computer.
fn ghostex_ai_computers(pill: &Value) -> Vec<GhostexAiComputer> {
    if is_ghostex_ai(pill) && pill["movable"] != true {
        crate::app::gx_chat::session_directory::ghostex_ai_computers()
    } else {
        Vec::new()
    }
}

/// The most urgent of what the Ghostex AIs on the other computers want, for the pill's dot
/// (CDXC:Chief 2026-12-29 at gx-core `ghostex_ai_status`), and the name of the computer it is on.
fn elsewhere_dot<'a>(
    computers: &'a [GhostexAiComputer],
    here: &str,
) -> Option<(TileStatus, &'a str)> {
    computers
        .iter()
        .filter(|computer| computer.machine_id != here)
        .filter_map(|computer| Some((computer.status()?, computer.name.as_str())))
        .min_by_key(|(status, _)| *status)
}

/// A status dot, the sidebar's in size and colour.
fn status_dot(status: TileStatus, s: f32) -> gpui::Div {
    div()
        .size(px(DOT * s))
        .flex_shrink_0()
        .rounded_full()
        .bg(tile_status_color(status))
}

fn branch_icon(pill: &Value) -> String {
    icon_path(if pill["worktree"].as_bool() == Some(true) {
        "git-fork"
    } else {
        "git-branch"
    })
}

fn text(value: &Value, key: &str) -> String {
    value[key].as_str().unwrap_or_default().to_string()
}

/// The card's header: the project in bold, the computer's icon and name after it, muted.
///
/// CDXC:RemoteMachines 2026-11-19 DECISION:
/// User, of this header reading "This computer": "show the icon of the machine and also say its
/// actual name. Do not say 'this computer' ever." The computer is its icon (the pill's, the one its
/// computer tab draws) and its name, whichever computer it is.
fn card_header(pill: &Value, ink: CardInk, s: f32) -> gpui::Div {
    let card = &pill["card"];
    div()
        .flex()
        .items_center()
        .gap(px(7.0 * s))
        .px(px(2.0 * s))
        .pb(px(7.0 * s))
        .border_b_1()
        .border_color(ink.hairline)
        .text_size(px(13.0 * s))
        .child(
            svg()
                // Main Hub's flower (`card.icon`, packages/gx-chat-core/src/extras/where_pill.rs).
                .path(if card["icon"] == "mainHub" {
                    crate::app::native_sidebar::chief_row_view::FLOWER_ICON.to_string()
                } else {
                    icon_path("folder")
                })
                .size(px(14.0 * s))
                .flex_shrink_0()
                .text_color(ink.secondary),
        )
        .child(
            div()
                .min_w_0()
                .truncate()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(ink.foreground)
                .child(text(card, "title")),
        )
        .child(div().flex_1())
        .child(crate::app::native_sidebar::computer_mark::computer_icon_in(
            machine_icon(pill),
            14.0 * s,
            s,
            ink.secondary,
            here(pill),
            ink.secondary,
            crate::app::native_sidebar::computer_mark::DOT_GAP,
            super::fonts::CHAT_MONO,
        ))
        .child(
            // The computer's name gets most of the row (a chosen name such as "Mohamad's MacBook
            // Pro (2)" fits whole); the project shortens first.
            div()
                .flex_shrink_0()
                .max_w(px(230.0 * s))
                .truncate()
                .text_color(ink.secondary)
                .child(text(card, "subtitle")),
        )
}

/// One detail row's line: an icon, the label, the value and its muted detail, or "Copied" with a
/// check in the detail's place for a moment after a click copied the value.
fn row_line(row: &Value, ink: CardInk, s: f32, copied: bool) -> gpui::Div {
    let icon = icon_path(row["icon"].as_str().unwrap_or("point"));
    let detail = row["detail"].as_str().map(str::to_string);
    let value = div()
        .flex_1()
        .min_w_0()
        .flex()
        .items_center()
        .gap(px(6.0 * s))
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_color(ink.foreground)
                .child(text(row, "value")),
        );
    let value = if copied {
        value.child(
            div()
                .flex()
                .items_center()
                .flex_shrink_0()
                .gap(px(3.0 * s))
                .text_color(ink.secondary)
                .child(
                    svg()
                        .path(icon_path("check"))
                        .size(px(12.0 * s))
                        .text_color(ink.secondary),
                )
                .child("Copied"),
        )
    } else {
        value.when_some(detail, |line, detail| {
            line.child(
                div()
                    .flex_shrink_0()
                    .max_w(px(150.0 * s))
                    .truncate()
                    .text_color(ink.secondary)
                    .child(detail),
            )
        })
    };
    div()
        .h(px(ROW_HEIGHT * s))
        .flex()
        .items_center()
        .gap(px(8.0 * s))
        .px(px(2.0 * s))
        .text_size(px(12.5 * s))
        .child(
            svg()
                .path(icon)
                .size(px(14.0 * s))
                .flex_shrink_0()
                .text_color(ink.secondary),
        )
        .child(
            div()
                .w(px(88.0 * s))
                .flex_shrink_0()
                .truncate()
                .text_color(ink.secondary)
                .child(text(row, "label")),
        )
        .child(value)
}

/// The hover card's rows, which only show.
fn card_rows(pill: &Value, ink: CardInk, s: f32) -> gpui::Div {
    let rows = pill["card"]["rows"].as_array().cloned().unwrap_or_default();
    div()
        .flex()
        .flex_col()
        .py(px(ROWS_PAD_Y * s))
        .children(rows.iter().map(|row| row_line(row, ink, s, false)))
}

/// How long "Copied" stays beside a value or on Copy path.
const COPIED_FOR: std::time::Duration = std::time::Duration::from_millis(1_400);

impl NativeChatView {
    /// The `wherePill` value, while the session has one.
    pub(super) fn where_pill(&self) -> Option<&Value> {
        Some(&self.snapshot["wherePill"]).filter(|pill| pill.is_object())
    }

    /// CDXC:Titlebar 2026-11-18 DECISION:
    /// User, of the header reading "Ghostex / Big Chungus": "no need for the name of the project
    /// in titlebar since we now show it in a pill above the composer", and for when, they picked
    /// "Only while the where pill shows it". The work area header leaves out "<project> /" while
    /// the chat it names has this pill on screen naming the project; terminal view, a hidden strip
    /// and the `WhereTier::Icon` tier (which drops the project at narrow widths) keep it
    /// (`workarea_header_where_pill_shows_project`). The app does not redraw for the chat's own
    /// changes, so a flip is told to it (`NativeChatEvent::WherePillProject`).
    pub(super) fn set_where_pill_shows_project(&mut self, shows: bool, cx: &mut Context<Self>) {
        if self.where_pill_shows_project != shows {
            self.where_pill_shows_project = shows;
            cx.emit(super::state::NativeChatEvent::WherePillProject);
        }
    }

    /// The pill's border box width at each tier (unscaled), before it is drawn, for the strip's
    /// fit (`plan_strip_with_where`).
    pub(super) fn where_pill_widths(&self, p: &ChatAppearance, cx: &gpui::App) -> Option<[f32; 4]> {
        let pill = self.where_pill()?;
        let width = |label: &str| {
            super::fonts::label_width(label, &p.font, FontWeight::NORMAL, 13.0 * p.scale, cx)
                / p.scale
        };
        let computers = ghostex_ai_computers(pill);
        let measured = Measured {
            place: width(&place_name(pill)),
            ghostex_ai: is_ghostex_ai(pill),
            branch: pill["branch"].as_str().map(width),
            switchable: pill["branchMenu"].is_object(),
            switches_computer: !computers.is_empty(),
            elsewhere: elsewhere_dot(&computers, &self.config.machine_id).is_some(),
        };
        Some(WhereTier::ALL.map(|tier| pill_width(&measured, tier)))
    }

    /// The pill at `tier`.
    pub(super) fn where_pill_element(
        &self,
        tier: WhereTier,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let pill = self.where_pill()?.clone();
        let s = p.scale;
        let place = place_name(&pill);
        let ghostex_ai = is_ghostex_ai(&pill);
        let branch = pill["branch"].as_str().map(str::to_string);
        // CDXC:SessionChat 2026-11-18 WHY:
        // User, of "ghost… | ma…" for "ghostex | main": "why the pill is truncated now?". Each
        // label was exactly as wide as its measured text, so any measure short of the drawn text (a
        // picked app font measured as the chat font, fonts.rs `label_width`) cut even a short
        // name. A label takes its text's own width and only its tier's cap cuts it.
        let (place_w, branch_w) = tier.caps(ghostex_ai);
        let branch_w = branch.as_ref().map(|_| branch_w);
        let open = self.chat_menu_is_open(WHERE_TRIGGER);
        let bounds = self.pill_bounds.cell(WHERE_MENU);
        let measured_bounds = bounds.clone();
        // The branch half is its own button while gxserver offers the branch list.
        let branch_menu = Some(&pill["branchMenu"]).filter(|menu| menu.is_object());
        let switchable = branch_menu.is_some();
        let detached = pill["detached"] == true;
        let branch_busy = branch_menu.is_some_and(|menu| menu["busy"] == true);
        let branch_open = self.pending_branch_picker.is_some() || self.draft_card_open();
        let branch_bounds = self.where_branch_bounds.clone();
        let label = |content: String, cap: f32, color: Hsla| {
            div()
                .max_w(px(cap * s))
                .flex_shrink_0()
                .truncate()
                .text_color(color)
                .child(content)
        };
        let half = || {
            div()
                .flex()
                .items_center()
                .flex_shrink_0()
                .gap(px(GAP * s))
                .px(px(PAD * s))
                .py(px(2.0 * s))
        };
        let icon = |path: String, color: Hsla| {
            svg()
                .path(path)
                .size(px(ICON * s))
                .flex_shrink_0()
                .text_color(color)
        };
        let computers = ghostex_ai_computers(&pill);
        let elsewhere = elsewhere_dot(&computers, &self.config.machine_id)
            .map(|(status, name)| (status, computer_status_sentence(name, status)));
        // The fills of the pill's halves end inside its border.
        let inner_radius = px((super::chat_pills::PILL_RADIUS - BORDER) * s);
        let details = |this: &mut Self, window: &mut gpui::Window, cx: &mut Context<Self>| {
            this.look_at_where_card(cx);
            this.toggle_pill_menu(
                WHERE_MENU,
                this.pill_bounds.cell(WHERE_MENU).get(),
                window,
                cx,
            );
        };
        let left = half()
            .id("chat-pill-where-place")
            .h_full()
            .rounded_l(inner_radius)
            .when(branch.is_none(), |half| half.rounded_r(inner_radius))
            .hover(|style| style.bg(p.foreground.opacity(0.06)))
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                details(this, window, cx);
            }))
            .child(crate::app::native_sidebar::computer_mark::computer_icon_in(
                machine_icon(&pill),
                ICON * s,
                s,
                p.card_muted,
                // Beside its name the computer needs no mark that it is this one.
                !ghostex_ai && here(&pill),
                p.card_muted,
                // The pill is short: the dot sits 1px under the icon to clear its edge.
                1.0,
                super::fonts::CHAT_MONO,
            ))
            .when(place_w > 0.0, |half| {
                half.child(label(place.clone(), place_w, p.foreground))
            })
            .when(!computers.is_empty(), |half| {
                half.child(
                    svg()
                        .path(icon_path("chevron-down"))
                        .size(px(CHEVRON * s))
                        .flex_shrink_0()
                        .text_color(p.card_muted),
                )
            });
        let right = branch.clone().zip(branch_w).map(|(branch, branch_w)| {
            let name = branch.clone();
            half()
                .id(BRANCH_TRIGGER)
                .h_full()
                .rounded_r(inner_radius)
                .hover(|style| style.bg(p.foreground.opacity(0.06)))
                .when(switchable, |half| {
                    half.role(gpui::Role::Button)
                        // Off a branch the half reads "No branch" (the core's `detached`).
                        .aria_label(if detached {
                            "Pick a branch, the folder is on none".to_string()
                        } else {
                            format!("Switch branch, now on {name}")
                        })
                        .aria_expanded(branch_open)
                        .when(branch_open, |half| half.bg(p.foreground.opacity(0.08)))
                })
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    if switchable {
                        this.press_branch_chip(window, cx);
                    } else {
                        details(this, window, cx);
                    }
                }))
                // A switch in flight shows on the chip it started from.
                .child(if branch_busy {
                    icon(icon_path("loader2"), p.card_muted)
                } else {
                    icon(branch_icon(&pill), p.card_muted)
                })
                .when(branch_w > 0.0, |half| {
                    half.child(label(branch, branch_w, p.foreground))
                })
                .when(switchable, |half| {
                    half.child(
                        svg()
                            .path(icon_path("chevron-down"))
                            .size(px(CHEVRON * s))
                            .flex_shrink_0()
                            .text_color(p.card_muted),
                    )
                })
                .child(
                    canvas(
                        move |painted, _, _| branch_bounds.set(painted),
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .inset_0(),
                )
        });
        let card = pill.clone();
        let chat = cx.weak_entity();
        // The other computers' dot stands outside the pill, which is about this one.
        let dot = elsewhere.clone().map(|(status, sentence)| {
            div()
                .id("chat-pill-where-elsewhere")
                .flex()
                .items_center()
                .flex_shrink_0()
                .h(px(super::chat_pills::PILL_HEIGHT * s))
                .child(status_dot(status, s))
                .tooltip(move |window, cx| {
                    crate::app::screenshot_mode::tooltip(sentence.clone()).build(window, cx)
                })
        });
        Some(
            div()
                .flex()
                .items_center()
                .flex_shrink_0()
                .gap(px(DOT_GAP * s))
                .child(
                    div()
                        .id(WHERE_TRIGGER)
                        .relative()
                        .role(gpui::Role::Button)
                        .aria_label(match &elsewhere {
                            Some((_, sentence)) => {
                                format!("{}, {sentence}", text(&pill, "ariaLabel"))
                            }
                            None => text(&pill, "ariaLabel"),
                        })
                        .aria_expanded(open)
                        .flex()
                        .items_center()
                        .flex_shrink_0()
                        .h(px(super::chat_pills::PILL_HEIGHT * s))
                        .rounded(px(super::chat_pills::PILL_RADIUS * s))
                        .border(px(BORDER * s))
                        .border_color(p.foreground.opacity(0.1))
                        .text_size(px(13.0 * s))
                        .line_height(px(19.0 * s))
                        .whitespace_nowrap()
                        .chat_cursor_pointer()
                        .when(open, |pill| pill.bg(p.foreground.opacity(0.08)))
                        .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                            if *hovered {
                                this.look_at_where_card(cx);
                            }
                        }))
                        .child(left)
                        .when_some(right, |pill, right| {
                            pill.child(
                                div()
                                    .w(px(HAIRLINE))
                                    .h(px(23.0 * s))
                                    .flex_shrink_0()
                                    .bg(p.foreground.opacity(0.1)),
                            )
                            .child(right)
                        })
                        // The hover card, A's card from the mockups; not while the details or the branch
                        // list are open.
                        .when(!open && !branch_open, |element| {
                            element.tooltip(move |window, cx| {
                                let (card, chat) = (card.clone(), chat.clone());
                                crate::app::native_sidebar::tooltips::frosted_element_tooltip(
                                    move |ink, _, cx| {
                                        // The counts asked for as the pointer came
                                        // (`look_at_where_card`) land while the card is up.
                                        let chat = chat.upgrade();
                                        let now = chat
                                            .and_then(|chat| chat.read(cx).where_pill().cloned());
                                        let card = now.unwrap_or_else(|| card.clone());
                                        div()
                                            .flex()
                                            .flex_col()
                                            .child(card_header(&card, ink, 1.0))
                                            .child(card_rows(&card, ink, 1.0))
                                    },
                                    CARD_WIDTH,
                                    window,
                                    cx,
                                )
                            })
                        })
                        .child(
                            canvas(
                                move |painted, _, _| measured_bounds.set(painted),
                                |_, _, _, _| {},
                            )
                            .absolute()
                            .inset(px(-s)),
                        ),
                )
                .children(dot)
                .into_any_element(),
        )
    }

    /// The hover card or the details are about to show: their changed files and lines, which only
    /// they have, are read now (`{do: "look"}`, gx-chat-core extras/where_pill.rs).
    fn look_at_where_card(&mut self, cx: &mut Context<Self>) {
        self.invoke(json!({"type": "wherePill", "do": "look"}), cx);
    }

    /// The branch half was pressed: the list is read again from gxserver and opens when the answer
    /// lands (`open_pending_branch_picker`), so its rows are the folder's branches now. A press
    /// while the list is open closes it.
    fn press_branch_chip(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        if self.draft_card_toggled_shut(cx) || self.pending_branch_picker.take().is_some() {
            cx.notify();
            return;
        }
        let revision = self
            .where_pill()
            .and_then(|pill| pill["branchMenu"]["revision"].as_u64())
            .unwrap_or(0);
        self.pending_branch_picker = Some((revision, window.window_handle()));
        self.close_pill_menu(cx);
        self.invoke(json!({"type": "wherePill", "do": "branches"}), cx);
        cx.notify();
    }

    /// Opens the branch list once the read the press asked for was answered: the new chat's branch
    /// card (draft_project_picker.rs), above the branch half, with the core's rows.
    pub(super) fn open_pending_branch_picker(&mut self, cx: &mut Context<Self>) {
        let Some((asked_at, handle)) = self.pending_branch_picker else {
            return;
        };
        let menu = self
            .where_pill()
            .map(|pill| pill["branchMenu"].clone())
            .filter(Value::is_object);
        let Some(menu) = menu else {
            self.pending_branch_picker = None;
            return;
        };
        if menu["revision"].as_u64().unwrap_or(0) <= asked_at {
            return;
        }
        self.pending_branch_picker = None;
        let mut rows = menu["rows"].as_array().cloned().unwrap_or_default();
        if self.pane_hidden || rows.is_empty() {
            return;
        }
        // The search's "Create <typed> from <branch>".
        if let Some(from) = menu["create"]["from"].as_str() {
            rows.push(json!({
                "createFrom": from,
                "command": menu["create"]["command"].clone(),
            }));
        }
        let chip = self.where_branch_bounds.get();
        let chat = cx.entity();
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, cx| {
                chat.update(cx, |chat, cx| {
                    chat.toggle_draft_list_picker(
                        super::draft_project_picker::DraftListKind::FolderBranch,
                        rows,
                        chip,
                        window,
                        cx,
                    );
                    cx.notify();
                });
            });
        });
    }

    /// The details menu's content height (unscaled), or `None` once the pill is gone, which closes
    /// an open menu (pill_menu.rs `pill_menu_changed`).
    pub(super) fn where_menu_height(&self) -> Option<f32> {
        let pill = self.where_pill()?;
        let rows = pill["card"]["rows"].as_array().map_or(0, Vec::len) as f32;
        let computers = ghostex_ai_computers(pill).len() as f32;
        // The computers' rows stand in the header's place (`where_menu_body`).
        let top = if computers > 0.0 {
            computers.min(COMPUTER_ROWS_MOST) * COMPUTER_ROW_HEIGHT + 2.0 * ROWS_PAD_Y + HAIRLINE
        } else {
            super::chat_pills::MENU_HEADER_HEIGHT
        };
        Some(top + super::chat_pills::MENU_SECTION_GAP + rows * ROW_HEIGHT + 2.0 * ROWS_PAD_Y)
    }

    /// Shows "Copied" for `id` (a row's id, or `copyPath`) for a moment.
    fn note_where_copied(&mut self, id: String, cx: &mut Context<Self>) {
        self.where_copied = Some(id.clone());
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COPIED_FOR).await;
            let _ = this.update(cx, |this, cx| {
                if this.where_copied.as_deref() == Some(id.as_str()) {
                    this.where_copied = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Opens the project or the computer list in the details' place, above the pill. The details are
    /// a window of their own that closes here, so the list opens from the window the chat is drawn
    /// in once that one is gone, or the focus it hands back would close the list.
    fn open_place_list(&mut self, machines: bool, cx: &mut Context<Self>) {
        let Some(main) = self.open_main_window(cx) else {
            return;
        };
        let pill = self.pill_bounds.cell(WHERE_MENU).get();
        self.draft_machine_chip_bounds.set(pill);
        self.draft_project_chip_bounds.set(pill);
        self.close_pill_menu(cx);
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(16))
                .await;
            let _ = main.update(cx, |_, window, cx| {
                this.update(cx, |this, cx| {
                    this.toggle_draft_place_picker(machines, window, cx);
                    cx.notify();
                })
            });
        })
        .detach();
    }

    /// The details' header while the chat can move: the project and the computer are the two lists a
    /// new chat's bar has (draft_project_picker.rs), and a pick moves the chat there.
    ///
    /// CDXC:SessionChat 2026-12-23 DECISION:
    /// User: "to actually switch between machines or switch agents it's all done from the machine
    /// picker pill or the model picker ui".
    fn movable_header(
        &self,
        pill: &Value,
        ink: CardInk,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let s = p.scale;
        let wash = p.foreground.opacity(0.06);
        // With no other computer to go to, its name stays the plain fact it was.
        let elsewhere = self
            .draft_machine_part(cx)
            .is_some_and(|(_, _, others)| others);
        let list = |machines: bool, name: String| {
            // Flow moves a chat between projects in the sidebar.
            let opens = if machines {
                elsewhere
            } else {
                !self.config.in_flow
            };
            let place_icon = if machines {
                machine_icon(pill)
            } else {
                ComputerGlyph::bare("titlebar/folder.svg")
            };
            div()
                .id(if machines {
                    "where-pill-computer"
                } else {
                    "where-pill-project"
                })
                .flex()
                .items_center()
                .min_w_0()
                .gap(px(6.0 * s))
                .px(px(4.0 * s))
                .py(px(2.0 * s))
                .rounded(px(6.0 * s))
                .when(opens, |list| {
                    list.role(gpui::Role::Button)
                        .aria_label(if machines {
                            format!("Move to another computer, now on {name}")
                        } else {
                            format!("Move to another project, now in {name}")
                        })
                        .chat_cursor_pointer()
                        .hover(move |style| style.bg(wash))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.open_place_list(machines, cx);
                        }))
                })
                .child(place_icon.element_in(14.0 * s, s, ink.secondary, super::fonts::CHAT_MONO))
                .child(
                    div()
                        .min_w_0()
                        .max_w(px(if machines { 200.0 } else { 150.0 } * s))
                        .truncate()
                        .when(!machines, |name| name.font_weight(FontWeight::SEMIBOLD))
                        .text_color(if machines {
                            ink.secondary
                        } else {
                            ink.foreground
                        })
                        .child(name),
                )
                .when(opens, |list| {
                    list.child(
                        svg()
                            .path(icon_path("chevron-down"))
                            .size(px(CHEVRON * s))
                            .flex_shrink_0()
                            .text_color(ink.secondary),
                    )
                })
        };
        div()
            .flex()
            .items_center()
            .gap(px(6.0 * s))
            .pb(px(4.0 * s))
            .border_b_1()
            .border_color(ink.hairline)
            .text_size(px(13.0 * s))
            .children(
                Some(text(&pill["card"], "title"))
                    .filter(|title| !title.is_empty())
                    .map(|title| list(false, title)),
            )
            .child(div().flex_1())
            .child(list(true, text(&pill["card"], "subtitle")))
    }

    /// The details' first rows on a Ghostex AI chat: each computer, a check on the one this chat is
    /// on, and beside the others what their Ghostex AI does. An offline one stays, greyed.
    fn ghostex_ai_rows(
        &self,
        pill: &Value,
        ink: CardInk,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let computers = ghostex_ai_computers(pill);
        if computers.is_empty() {
            return None;
        }
        let s = p.scale;
        let wash = p.foreground.opacity(0.06);
        let here = self.config.machine_id.clone();
        let rows = computers.into_iter().map(|computer| {
            let on = computer.machine_id == here;
            let wants = computer.status().filter(|_| !on);
            let words = if on {
                None
            } else if computer.offline {
                Some("Offline")
            } else {
                computer.activity.map(tile_status_words)
            }
            .map(ghostex_i18n::tr);
            let GhostexAiComputer {
                machine_id: machine,
                name,
                offline,
                ..
            } = computer;
            // The open one stays pickable: from an earlier chat it leads back to the one of now.
            let opens = on || !offline;
            div()
                .id(gpui::ElementId::Name(
                    format!("where-pill-ghostex-ai-{machine}").into(),
                ))
                .role(gpui::Role::Button)
                .aria_label(match words {
                    Some(words) => format!("Ghostex AI on {name}, {words}"),
                    None => format!("Ghostex AI on {name}"),
                })
                .h(px(COMPUTER_ROW_HEIGHT * s))
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(8.0 * s))
                .px(px(4.0 * s))
                .rounded(px(6.0 * s))
                .text_size(px(13.0 * s))
                .when(on, |row| row.bg(wash))
                .when(!opens, |row| row.opacity(0.5))
                .child(
                    crate::app::gx_chat::session_directory::place_icon(&machine).element_in(
                        14.0 * s,
                        s,
                        ink.secondary,
                        super::fonts::CHAT_MONO,
                    ),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(ink.foreground)
                        .child(name),
                )
                .when(on, |row| {
                    row.child(
                        svg()
                            .path(icon_path("check"))
                            .size(px(14.0 * s))
                            .flex_shrink_0()
                            .text_color(ink.secondary),
                    )
                })
                .children(words.map(|words| {
                    div()
                        .flex_shrink_0()
                        .text_size(px(12.0 * s))
                        .text_color(ink.secondary)
                        .child(words)
                }))
                .children(wants.map(|status| status_dot(status, s)))
                .when(opens, |row| {
                    row.chat_cursor_pointer()
                        .hover(move |style| style.bg(wash))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.close_pill_menu(cx);
                            this.host("openGhostexAi", json!({ "machineId": machine }), cx);
                        }))
                })
        });
        Some(
            div()
                .border_b(px(HAIRLINE))
                .border_color(ink.hairline)
                .child(
                    div()
                        .id("where-pill-computers")
                        .flex()
                        .flex_col()
                        .max_h(px((COMPUTER_ROWS_MOST * COMPUTER_ROW_HEIGHT
                            + 2.0 * ROWS_PAD_Y)
                            * s))
                        .overflow_y_scroll()
                        .py(px(ROWS_PAD_Y * s))
                        .children(rows),
                )
                .into_any_element(),
        )
    }

    /// CDXC:SessionChat 2026-11-18 DECISION:
    /// User: "remove the buttons at the bottom, instead make clicking on different values there copy
    /// them also make folder have 2 buttons next to it for copy path and open folder". The details
    /// are the card's header and rows in the chat's own colours; a row with something to copy
    /// lights under the pointer and a click copies it, saying "Copied" in its detail's place, and
    /// the Folder row ends in Copy path and Open folder icon buttons. The menu stays open.
    /// Open folder reveals the folder in the system file manager (Finder, Explorer), so the core
    /// leaves that button out for a session on another computer: only Copy path is drawn there.
    pub(super) fn where_menu_body(
        &mut self,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let pill = self.where_pill()?.clone();
        let s = p.scale;
        let ink = CardInk {
            foreground: p.foreground,
            secondary: p.card_muted,
            hairline: p.foreground.opacity(0.08),
        };
        let header = div()
            .h(px(super::chat_pills::MENU_HEADER_HEIGHT * s))
            .flex()
            .flex_col()
            .justify_end()
            .px(px(4.0 * s))
            .child(if pill["movable"] == true {
                self.movable_header(&pill, ink, p, cx)
            } else {
                card_header(&pill, ink, s).pb(px(6.0 * s))
            })
            .into_any_element();
        let group_id = {
            let key = if self.config.machine_id == crate::app::gx_chat::LOCAL_MACHINE_ID {
                ghostex_gx_core::ProjectKey::local(self.config.project_id.clone())
            } else {
                ghostex_gx_core::ProjectKey::remote(
                    self.config.machine_id.clone(),
                    self.config.project_id.clone(),
                )
            };
            key.to_sidebar_group_id()
        };
        let copied = self.where_copied.clone();
        // A Ghostex AI chat's computers stand in the header's place: it would only say the chat's
        // name and the picked computer once more.
        let header = self.ghostex_ai_rows(&pill, ink, p, cx).unwrap_or(header);
        let rows = pill["card"]["rows"].as_array().cloned().unwrap_or_default();
        let rows = div()
            .flex()
            .flex_col()
            .py(px(ROWS_PAD_Y * s))
            .px(px(2.0 * s))
            .children(rows.into_iter().map(|row| {
                let id = text(&row, "id");
                let buttons = row["buttons"].as_array().cloned().unwrap_or_default();
                let line = row_line(&row, ink, s, copied.as_deref() == Some(id.as_str()));
                // The folder's path is copied here, not by the core: the notice names the computer
                // it is on (file_actions.rs `copy_file_path`).
                let folder = (id == "folder")
                    .then(|| row["copy"].as_str().map(str::to_owned))
                    .flatten();
                let line = if row["copy"].as_str().is_some() {
                    let row_id = id.clone();
                    let folder = folder.clone();
                    line.id(gpui::ElementId::Name(format!("where-pill-row-{id}").into()))
                        .flex_1()
                        .min_w_0()
                        .rounded(px(6.0 * s))
                        .role(gpui::Role::Button)
                        .aria_label(format!("Copy {}", text(&row, "label").to_lowercase()))
                        .chat_cursor_pointer()
                        .hover(|style| style.bg(p.foreground.opacity(0.06)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            if let Some(folder) = &folder {
                                this.copy_file_path(folder, cx);
                            } else {
                                this.invoke(
                                    json!({"type": "wherePill", "do": "copy", "row": row_id}),
                                    cx,
                                );
                            }
                            this.note_where_copied(row_id.clone(), cx);
                        }))
                        .into_any_element()
                } else {
                    line.flex_1().min_w_0().into_any_element()
                };
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.0 * s))
                    .child(line)
                    .children(buttons.into_iter().map(|button| {
                        let folder = folder.clone();
                        let mut command = button["action"].clone();
                        let button_id = text(&button, "id");
                        let opens = command["do"] == "openFolder";
                        if opens {
                            command["groupId"] = json!(group_id);
                        }
                        let done = !opens && copied.as_deref() == Some(button_id.as_str());
                        // The core names no computer: it has no translations.
                        let label = if button_id == "copyPath" {
                            ghostex_gx_core::copy_path::copy_path_button(
                                self.file_computer().as_deref(),
                            )
                        } else {
                            text(&button, "label")
                        };
                        let icon = if done {
                            icon_path("check")
                        } else {
                            icon_path(button["icon"].as_str().unwrap_or("point"))
                        };
                        div()
                            .id(gpui::ElementId::Name(
                                format!("where-pill-{button_id}").into(),
                            ))
                            .role(gpui::Role::Button)
                            .aria_label(if done {
                                "Copied".to_string()
                            } else {
                                label.clone()
                            })
                            .size(px(ROW_HEIGHT * s))
                            .flex()
                            .items_center()
                            .justify_center()
                            .flex_shrink_0()
                            .rounded(px(6.0 * s))
                            .hover(|style| style.bg(p.foreground.opacity(0.08)))
                            .chat_cursor_pointer()
                            .child(svg().path(icon).size(px(14.0 * s)).text_color(p.card_muted))
                            .tooltip(move |window, cx| {
                                crate::app::screenshot_mode::tooltip(label.clone())
                                    .build(window, cx)
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                if opens {
                                    this.close_pill_menu(cx);
                                    this.invoke(command.clone(), cx);
                                } else {
                                    if let Some(folder) = &folder {
                                        this.copy_file_path(folder, cx);
                                    } else {
                                        this.invoke(command.clone(), cx);
                                    }
                                    this.note_where_copied(button_id.clone(), cx);
                                }
                            }))
                    }))
            }));
        let rows = rows.into_any_element();
        Some(super::chat_pills::pill_menu_column(
            "chat-where-pill-menu",
            "Where this chat runs",
            header,
            Some(rows),
            None,
            p,
        ))
    }
}
