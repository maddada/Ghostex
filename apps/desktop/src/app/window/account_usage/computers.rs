//! The usage pop-up's Computers card: where the account is signed out, signed in, can't be reached
//! and, until the pop-up closes, the computers just marked "Not used".

use super::super::resources_style::RESOURCE_CONTROL_RADIUS;
use super::panel::{AccountUsagePanel, SECTION_GAP, SECTION_LABEL_HEIGHT, section_label};
use super::{data::*, style::*};
use crate::*;
use gpui::SharedString;
use serde_json::Value;
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum ComputerState {
    SignedOut,
    /// The user said the account isn't used there (`ignored`); shown only in the pop-up it was
    /// said in.
    NotUsed,
    Unreachable,
    SignedIn,
}

#[derive(Debug, PartialEq)]
pub(super) struct ComputerRow {
    /// "This computer", "Mac Studio".
    pub name: String,
    /// "here", "on Mac Studio": the x's tooltip words.
    pub place: String,
    pub state: ComputerState,
    /// The account to sign in, and the remote computer it is on (`None` here).
    pub account: Option<String>,
    pub machine: Option<String>,
    /// The computer's id (`local` here), unique per row.
    pub key: String,
}

#[derive(Debug, PartialEq)]
pub(super) struct ComputersCard {
    pub rows: Vec<ComputerRow>,
}

impl ComputersCard {
    /// "Signed in on 1 of 4".
    fn summary(&self) -> String {
        let signed_in = self
            .rows
            .iter()
            .filter(|row| row.state == ComputerState::SignedIn)
            .count();
        format!("Signed in on {signed_in} of {}", self.rows.len())
    }
}

/// CDXC:AgentProviders 2026-12-13 DECISION:
/// User, of the amber box at the top of the usage pop-up ("Signed out on <computer> [Sign in again] x", "Not used on <computer> · Undo", "Signed in here and on …"): "the sign in area is very ugly now and i hate how it's showing there", and of the "Not used" rows: "i hate how these stay here all the time". Built the recommended pair from the design page (Q1481 A, Q1482 E): a plain COMPUTERS card shaped like the limits card, one row per computer, only the words "Signed out" amber, Sign in one click, and the "Don't use" x shown when the pointer is on its row. A computer marked "Not used" shows ("Not used · Undo") only in the pop-up it was marked in (`kept`); after that the pop-up says nothing about it, and Settings > Accounts > the account > Computers has its "Use here again". The card shows while the account is signed out on some computer. Supersedes the 2026-11-20 amber banner; the 2026-11-20 decisions it carried ("fix it with 1 click", the "Don't use on m7-arch" x that stops the card turning amber) still hold.
///
/// The computers come from `signInComputers` (`usage_popup_account`).
pub(super) fn computers_card(account: &Value, kept: &HashSet<String>) -> Option<ComputersCard> {
    let computers = array(account, "signInComputers");
    let state = |computer: &Value| match text(computer, "state") {
        "signedOut" => Some(ComputerState::SignedOut),
        "ignored" if kept.contains(text(computer, "machine")) => Some(ComputerState::NotUsed),
        "ignored" => None,
        "unreachable" => Some(ComputerState::Unreachable),
        _ => Some(ComputerState::SignedIn),
    };
    if !computers.iter().any(|computer| {
        matches!(
            state(computer),
            Some(ComputerState::SignedOut | ComputerState::NotUsed)
        )
    }) {
        return None;
    }
    let id = text(account, "id");
    let mut rows: Vec<ComputerRow> = computers
        .iter()
        .filter_map(|computer| {
            let here = computer["here"] == true;
            let name = text(computer, "name");
            Some(ComputerRow {
                name: if here {
                    "This computer".into()
                } else {
                    name.to_string()
                },
                place: if here {
                    "here".into()
                } else {
                    format!("on {name}")
                },
                state: state(computer)?,
                account: (!id.is_empty()).then(|| id.to_string()),
                machine: (!here).then(|| text(computer, "machine").to_string()),
                key: text(computer, "machine").to_string(),
            })
        })
        .collect();
    // What needs doing first; the stable sort keeps each group in the sidebar's computer order.
    rows.sort_by_key(|row| row.state);
    Some(ComputersCard { rows })
}

/// The account's own copy is signed out (or not used) here, which the Computers card already
/// says, so the notice under the limits card would only say it again.
pub(super) fn covers_shown(account: &Value) -> bool {
    array(account, "signInComputers").iter().any(|computer| {
        computer["shown"] == true && matches!(text(computer, "state"), "signedOut" | "ignored")
    })
}

const ROW_HEIGHT: f32 = 30.0;
const CARD_PADDING_Y: f32 = 4.0;

/// The card's height with its label and the gap under it, 0 without one: the pop-up opens before
/// anything was marked "Not used", so only its signed-out rows count.
pub(super) fn computers_card_height(account: &Value) -> f32 {
    let Some(card) = computers_card(account, &HashSet::new()) else {
        return 0.0;
    };
    let rows = card.rows.len() as f32;
    SECTION_LABEL_HEIGHT + CARD_PADDING_Y * 2.0 + 2.0 + rows * ROW_HEIGHT + SECTION_GAP
}

/// A laptop's icon for a name that says so, else a desktop's.
fn device_icon(name: &str) -> &'static str {
    let name = name.to_lowercase();
    if ["book", "laptop", "notebook", "thinkpad"]
        .iter()
        .any(|word| name.contains(word))
    {
        "titlebar/device-laptop.svg"
    } else {
        "titlebar/device-desktop.svg"
    }
}

impl AccountUsagePanel {
    pub(super) fn render_computers(
        &self,
        card: ComputersCard,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let p = self.palette;
        let summary = card.summary();
        let count = card.rows.len();
        let rows = card
            .rows
            .into_iter()
            .enumerate()
            .map(|(index, row)| self.render_computer_row(row, index + 1 < count, cx));
        v_flex()
            .w_full()
            .flex_shrink_0()
            .mb(px(SECTION_GAP))
            .child(
                section_label("COMPUTERS").child(
                    div()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .text_size(px(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.muted)
                        .child(summary),
                ),
            )
            .child(p.card().py(px(CARD_PADDING_Y)).children(rows))
            .into_any_element()
    }

    fn render_computer_row(
        &self,
        row: ComputerRow,
        divided: bool,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let p = self.palette;
        let group: SharedString = format!("account-usage-computer-{}", row.key).into();
        // "Don't use <place>" (the row's x) and Undo: the flag on that computer. A computer marked
        // here keeps its row, as "Not used · Undo", until the pop-up closes.
        let flag = |ignored: bool| {
            let (key, account, machine) = (
                row.key.clone(),
                row.account.clone().unwrap_or_default(),
                row.machine.clone().unwrap_or_else(|| "local".into()),
            );
            cx.listener(move |this: &mut Self, _: &gpui::ClickEvent, _, cx| {
                cx.stop_propagation();
                if ignored {
                    this.kept_not_used.insert(key.clone());
                }
                let (app, account, machine) =
                    (this.main_app.clone(), account.clone(), machine.clone());
                cx.defer(move |cx| {
                    let _ = app.update(cx, |app, cx| {
                        app.set_account_sign_in_ignored(account, machine, ignored, cx);
                    });
                });
                cx.notify();
            })
        };
        let name = div()
            .min_w_0()
            .flex_1()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .text_size(px(13.0))
            .text_color(p.ink)
            .when(row.state == ComputerState::NotUsed, |this| {
                this.opacity(0.55)
            })
            .child(row.name.clone());
        let status = |words: &'static str, color: Hsla| {
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .text_size(px(12.0))
                .text_color(color)
                .child(ghostex_i18n::tr(words))
        };
        let mut line = h_flex()
            .id(group.clone())
            .group(group.clone())
            .w_full()
            .min_h(px(ROW_HEIGHT))
            .items_center()
            .gap(px(8.0))
            .when(divided, |this| this.border_b_1().border_color(p.line))
            .child(titlebar_svg_icon(device_icon(&row.name), 13.0, p.muted))
            .child(name);
        line = match row.state {
            ComputerState::SignedOut => {
                let run = {
                    let (id, app) = (self.id, self.main_app.clone());
                    let (account, machine) = (row.account.clone(), row.machine.clone());
                    std::rc::Rc::new(move |cx: &mut App| {
                        let (app, account, machine) =
                            (app.clone(), account.clone(), machine.clone());
                        cx.defer(move |cx| {
                            let _ = app.update(cx, |app, cx| {
                                app.open_accounts_from_usage_popup(id, account, machine, cx);
                            });
                        });
                    })
                };
                let key_run = run.clone();
                let dismiss_words: SharedString = format!(
                    "Don't use {}: hides this until it signs in there",
                    row.place
                )
                .into();
                line.child(status("Signed out", amber()).font_weight(FontWeight::MEDIUM))
                    .child(
                        p.control(SharedString::from(format!(
                            "account-usage-sign-in-{}",
                            row.key
                        )))
                        .tab_index(0)
                        .focus_visible(|this| this.shadow(focus_ring()))
                        .on_click(move |_, _, cx| {
                            cx.stop_propagation();
                            run(cx);
                        })
                        .on_key_down(move |event, _, cx| {
                            if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                                cx.stop_propagation();
                                key_run(cx);
                            }
                        })
                        .child(ghostex_i18n::tr("Sign in")),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!(
                                "account-usage-sign-in-ignore-{}",
                                row.key
                            )))
                            .flex_shrink_0()
                            .size(px(CONTROL_HEIGHT))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(RESOURCE_CONTROL_RADIUS))
                            .cursor_pointer()
                            .invisible()
                            .group_hover(group.clone(), |this| this.visible())
                            .hover(|this| this.bg(chrome_ink().opacity(0.12)))
                            .tooltip(move |window, cx| {
                                Tooltip::new(dismiss_words.clone()).build(window, cx)
                            })
                            .on_click(flag(true))
                            .child(titlebar_svg_icon(
                                "titlebar/x.svg",
                                12.0,
                                chrome_ink().opacity(0.70).into(),
                            )),
                    )
            }
            ComputerState::NotUsed => line.child(
                h_flex()
                    .flex_shrink_0()
                    .gap(px(4.0))
                    .text_size(px(12.0))
                    .text_color(p.muted)
                    .child(ghostex_i18n::tr("Not used"))
                    .child("·")
                    .child(
                        div()
                            .id(SharedString::from(format!(
                                "account-usage-sign-in-undo-{}",
                                row.key
                            )))
                            .cursor_pointer()
                            .text_color(p.ink)
                            .hover(|this| this.underline())
                            .on_click(flag(false))
                            .child(ghostex_i18n::tr("Undo")),
                    ),
            ),
            ComputerState::Unreachable => line.child(status("Can't reach", p.muted)),
            ComputerState::SignedIn => line.child(status("Signed in", p.muted)),
        };
        line.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn computer(machine: &str, name: &str, state: &str, shown: bool) -> Value {
        json!({"machine": machine, "name": name, "here": machine == "local", "shown": shown, "state": state})
    }

    fn account(computers: Vec<Value>) -> Value {
        json!({
            "id": "claude-sp", "status": "ready", "titlebarMachine": "local",
            "signInComputers": computers,
        })
    }

    #[test]
    fn the_card_lists_every_computer_signed_out_ones_first() {
        let sp = account(vec![
            computer("local", "m7-arch", "signedIn", true),
            computer("remote-1", "M7-Desktop", "signedOut", false),
            computer("remote-2", "m7-old", "ignored", false),
            computer("remote-3", "Work PC", "unreachable", false),
        ]);
        let card = computers_card(&sp, &HashSet::new()).unwrap();
        let rows: Vec<(&str, ComputerState)> = card
            .rows
            .iter()
            .map(|row| (row.name.as_str(), row.state))
            .collect();
        assert_eq!(
            rows,
            vec![
                ("M7-Desktop", ComputerState::SignedOut),
                ("Work PC", ComputerState::Unreachable),
                ("This computer", ComputerState::SignedIn),
            ]
        );
        assert_eq!(card.rows[0].machine.as_deref(), Some("remote-1"));
        assert_eq!(card.rows[0].place, "on M7-Desktop");
        assert_eq!(card.summary(), "Signed in on 1 of 3");
        assert!(!covers_shown(&sp));
    }

    #[test]
    fn a_not_used_computer_shows_only_in_the_pop_up_it_was_marked_in() {
        let sp = account(vec![
            computer("local", "m7-arch", "signedIn", true),
            computer("remote-1", "M7-Desktop", "ignored", false),
        ]);
        assert_eq!(computers_card(&sp, &HashSet::new()), None);
        let kept = HashSet::from(["remote-1".to_string()]);
        let card = computers_card(&sp, &kept).unwrap();
        assert_eq!(card.rows[0].state, ComputerState::NotUsed);
        assert_eq!(card.rows.len(), 2);
        // Not used here: no card, and no notice under the limits either.
        let here = account(vec![computer("local", "m7-arch", "ignored", true)]);
        assert_eq!(computers_card(&here, &HashSet::new()), None);
        assert!(covers_shown(&here));
    }
}
