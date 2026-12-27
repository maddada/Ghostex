//! The looks the cards and the Inbox share: a status's glyph, pills, group lines and row marks.

use super::*;

/// A status's glyph and colour, the board's (coordinator_board/look.rs `group_look`), so a card reads as
/// its row in the Work panel does.
pub(in crate::app::native_chat) fn status_look(
    status: &str,
    p: &ChatAppearance,
) -> (&'static str, gpui::Hsla) {
    if status == "approved" {
        return ("titlebar/shield-check.svg", gpui::rgb(0x2fa865).into());
    }
    if status == "denied" {
        return (
            "titlebar/shield-x.svg",
            gpui::rgb(crate::app::native_sidebar::status::APPROVAL_COLOR).into(),
        );
    }
    let group = match status {
        "waiting" => "hold",
        "finished" => "done",
        other => other,
    };
    if status == "dropped" {
        return ("titlebar/circle-x.svg", p.muted);
    }
    let (icon, color) = super::coordinator_board::group_look(group);
    (icon, color.map_or(p.muted, |color| gpui::rgb(color).into()))
}

/// An item pill's sides and dot (unscaled).
pub(super) const PILL_PAD: f32 = 7.0;
pub(super) const PILL_DOT: f32 = 6.0;

/// How an opened row's item pills fit before its answers: whole (dot and id), dots only, or one
/// "+N" pill.
#[derive(Clone, Copy, PartialEq)]
pub(in crate::app::native_chat) enum PillFit {
    Full,
    Dots,
    Plus,
}

/// The item pills' widths (unscaled), each with the 6px gap to the answers after them: whole,
/// dots only, and as one "+N" pill. All 0 with no pills.
pub(in crate::app::native_chat) fn pill_widths(
    pills: &[Value],
    p: &ChatAppearance,
    cx: &gpui::App,
) -> (f32, f32, f32) {
    if pills.is_empty() {
        return (0.0, 0.0, 0.0);
    }
    let gaps = 6.0 * pills.len() as f32;
    let full: f32 = pills
        .iter()
        .map(|pill| {
            PILL_PAD * 2.0
                + PILL_DOT
                + 4.0
                + dock_text_width(&text(pill, "id"), PROSE_SIZE, p, cx)
                + 2.0
        })
        .sum();
    let dots = (PILL_PAD * 2.0 + PILL_DOT + 2.0) * pills.len() as f32;
    let plus =
        PILL_PAD * 2.0 + dock_text_width(&format!("+{}", pills.len()), PROSE_SIZE, p, cx) + 2.0;
    (full + gaps, dots + gaps, plus + 6.0)
}

/// The fit for `room` (unscaled) left beside the answers.
pub(in crate::app::native_chat) fn pill_fit(widths: (f32, f32, f32), room: f32) -> PillFit {
    if widths.0 <= room {
        PillFit::Full
    } else if widths.1 <= room {
        PillFit::Dots
    } else {
        PillFit::Plus
    }
}

/// The thin divider that sets an opened row's Reply apart from its answers.
pub(in crate::app::native_chat) fn answers_divider(p: &ChatAppearance) -> AnyElement {
    div()
        .flex_shrink_0()
        .w(px(1.0))
        .h(px(16.0 * p.scale))
        .mx(px(3.0 * p.scale))
        .bg(p.foreground.opacity(0.10))
        .into_any_element()
}

/// The hairline across the Inbox drawer along an open Snoozed or Recent group header's top edge
/// (Q4969 C), in the open header's divider colour and reaching the drawer's sides past the rows'
/// inset. Drawn over the header, it takes no room: the headers sit as close as any two rows, and
/// opening or closing a group never moves its header.
pub(in crate::app::native_chat) fn dock_group_line(p: &ChatAppearance) -> AnyElement {
    let s = p.scale;
    div()
        .absolute()
        .top_0()
        .left(px(-DOCK_LIST_PAD * s))
        .right(px(-DOCK_LIST_PAD * s))
        .h(px(1.0))
        .bg(p.composer_border)
        .into_any_element()
}

/// A Snoozed or Recent group header's label: the size and weight of a Needs you row's title, in
/// the header's muted colour, written as is ("Snoozed", "Recent"): the user doesn't want all caps
/// (26 Nov).
///
/// CDXC:Coordinators 2026-11-26 DECISION: User, of the Snoozed and Recent headers and their rows:
/// "please make the font size for snoozed and recnt same as font size for regualr needs you items
/// ... same for the ones under them (only change the dimming of the text color please". Supersedes
/// Q4969 C's small label and D's smaller row titles: only the colour sets them apart.
///
/// CDXC:Coordinators 2026-12-13 DECISION: User, of the Inbox section headers: no icons on the
/// headers ("we keep icons for the items inside each section just remove icons for the headers"),
/// and colour only on the count: Pings pink, Finished green, Suggestions, Snoozed and Recent gray;
/// blocked rows keep their red icon under Pings. Supersedes the green check on Recent (2026-11-24).
pub(in crate::app::native_chat) fn dock_group_label(label: &str, p: &ChatAppearance) -> gpui::Div {
    div()
        .text_size(px(PROSE_SIZE * p.scale))
        .font_weight(FontWeight::NORMAL)
        .child(label.to_string())
}

/// Whether an agent asks for permission with `row`: its approval, or what only the user may allow,
/// such as a step Autopilot held. It has the red shield (CDXC:SessionStatus 2026-12-26 in
/// server/src/session_approval.rs).
pub(in crate::app::native_chat) fn asks_permission(row: &Value) -> bool {
    row["kind"] == "approval" || row["kind"] == ghostex_gx_chat_core::extras::owner_asks::KIND
}

/// A dock row's mark: a Ghostex page that needs him is a plain page in the need-you pink (`page`
/// on the row, from gx-chat-core), a question form that needs him the checklist in that pink;
/// everything else its status's mark (`status_look`). Every row
/// that is a page takes its mark here.
///
/// CDXC:Coordinators 2026-11-11 DECISION:
/// User: "please change the icon of the ones that need me but are html page to a page icon
/// (without html written there in the icon) but colored pink". A question keeps its circle.
pub(in crate::app::native_chat) fn row_mark(
    row: &Value,
    p: &ChatAppearance,
) -> (&'static str, gpui::Hsla) {
    let status = text(row, "status");
    let kind = text(row, "kind");
    let (icon, color) = status_look(&status, p);
    if kind == "computer" {
        return (
            "titlebar/unlink.svg",
            gpui::rgb(if p.light { 0xb45309 } else { 0xf5a524 }).into(),
        );
    }
    if kind == "threadWait" {
        return match text(row, "waitKind").as_str() {
            "secret" => (
                "titlebar/lock.svg",
                gpui::rgb(crate::app::native_sidebar::status::APPROVAL_COLOR).into(),
            ),
            "approval" => (
                "titlebar/shield-alert.svg",
                gpui::rgb(crate::app::native_sidebar::status::APPROVAL_COLOR).into(),
            ),
            "signIn" | "usageLimit" => (
                "titlebar/alert-triangle.svg",
                gpui::rgb(crate::app::native_sidebar::status::WORKING_COLOR).into(),
            ),
            _ if row["needsApproval"] == true => (
                "titlebar/shield-alert.svg",
                gpui::rgb(crate::app::native_sidebar::status::APPROVAL_COLOR).into(),
            ),
            _ => (icon, color),
        };
    }
    if kind == "secret" {
        return (
            "titlebar/lock.svg",
            gpui::rgb(crate::app::native_sidebar::status::APPROVAL_COLOR).into(),
        );
    }
    if asks_permission(row) {
        return (
            "titlebar/shield-alert.svg",
            gpui::rgb(crate::app::native_sidebar::status::APPROVAL_COLOR).into(),
        );
    }
    if kind == "approvalSettled" {
        return if status == "denied" || status == "dropped" {
            (
                "titlebar/shield-x.svg",
                gpui::rgb(crate::app::native_sidebar::status::APPROVAL_COLOR).into(),
            )
        } else {
            ("titlebar/shield-check.svg", gpui::rgb(0x2fa865).into())
        };
    }
    // Only a reminder of something already asked (gx-chat-core `work_cards::reminder_of`, where
    // the user's decision is): a clock in the same pink, in place of its page or question mark.
    if row["reminder"] == true && status == "needs" {
        return ("titlebar/clock.svg", color);
    }
    if row["page"] == true && status == "needs" {
        return ("titlebar/file.svg", color);
    }
    // A status: the same mark and colour as its Inbox row (inbox_statuses.rs `status_row_mark`).
    if kind == "status" {
        return super::inbox_statuses::status_row_mark(
            row,
            super::inbox_statuses::status_row_in_finished(row),
            p,
        );
    }
    // A question form that needs him: the visuals list's checklist (questions_list.rs
    // `kind_icon`), in the same pink.
    //
    // CDXC:Coordinators 2026-11-12 DECISION:
    // User, of a form's row that showed the question ring: "use this icon for this one when it's
    // a question form (keep pink color)". Work item asks and pages keep theirs.
    if kind == "form" && row["page"] != true && status == "needs" {
        return ("titlebar/list-check.svg", color);
    }
    // Q4761 all-literal left type icons: to-dos get a checkbox, questions get a help-circle.
    if status == "needs" && (row["needsYou"] == true || text(row, "key").starts_with("needs-you:"))
    {
        return ("titlebar/checkbox.svg", color);
    }
    if status == "needs" {
        return ("titlebar/help-circle.svg", color);
    }
    (icon, color)
}

/// A dock row's mark as its row draws it, shared by the row and the card it opens so the two
/// always match: `row_mark`, a thread's agent logo, and a Recent row's gray.
///
/// CDXC:Coordinators 2026-12-15 DECISION:
/// User (Q1606), after the Finished card's gray checkbox was made green: "do same for pink and red
/// etc icons inside the floating cards of the other statuses". A row and its card take their mark
/// from here.
pub(in crate::app::native_chat) fn dock_row_mark(
    row: &Value,
    p: &ChatAppearance,
) -> (gpui::SharedString, gpui::Hsla) {
    let (icon, color) = row_mark(row, p);
    // A thread (only a Work panel card, `BoardRow::dock`) is marked by its agent's logo, as
    // the panel's agent button and the Moving list's Who are.
    let agent = text(row, "agentIcon");
    let (icon, color): (gpui::SharedString, gpui::Hsla) =
        if text(row, "kind") == "thread" && !agent.is_empty() {
            (
                format!("agent-icons/{agent}.svg").into(),
                super::new_session_welcome::brand_logo_color(&agent, p),
            )
        } else {
            (icon.into(), color)
        };
    let color = if row[RECENT_ROW_FLAG] == true {
        p.card_muted
    } else if text(row, "kind") == "secret" {
        crate::app::native_chat::secret_lock_color(p.light).unwrap_or(color)
    } else {
        color
    };
    (icon, color)
}
