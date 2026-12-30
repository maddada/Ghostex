//! The usage pop-up's Computers dropdown: one bar at the top that says where the account is signed
//! out, and a menu of every computer with Sign in and a way to its page in Settings > Accounts.

use super::super::resources_style::{RESOURCE_CONTROL_RADIUS, RESOURCE_PANEL_RADIUS};
use super::panel::{AccountUsagePanel, BODY_PADDING, BODY_PADDING_TOP, SECTION_GAP};
use super::{data::*, style::*};
use crate::app::window::native_modal_kit::ComputerGlyph;
use crate::*;
use gpui::SharedString;
use gpui_component::ElementExt as _;
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum ComputerState {
    SignedOut,
    Unreachable,
    SignedIn,
}

#[derive(Debug, PartialEq)]
pub(super) struct ComputerRow {
    /// "This computer", "Mac Studio".
    pub name: String,
    pub state: ComputerState,
    /// The account to sign in or open, and the remote computer it is on (`None` here).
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
    /// The bar's words: `(before, count, after)`, "Signed out on " "2" " of 3 computers",
    /// or a quiet "Signed in on 3 computers" with no count.
    fn summary(&self) -> (String, Option<String>, String) {
        let total = self.rows.len();
        let count = |state| self.rows.iter().filter(|row| row.state == state).count();
        let signed_out = count(ComputerState::SignedOut);
        let signed_in = count(ComputerState::SignedIn);
        if signed_out > 0 && total == 1 {
            let place = match self.rows[0].machine {
                None => "this computer".to_string(),
                Some(_) => self.rows[0].name.clone(),
            };
            return (format!("Signed out on {place}"), None, String::new());
        }
        if signed_out > 0 {
            return (
                "Signed out on ".into(),
                Some(signed_out.to_string()),
                format!(" of {total} computers"),
            );
        }
        if signed_in == total {
            (
                format!("Signed in on {total} computers"),
                None,
                String::new(),
            )
        } else {
            (
                format!("Signed in on {signed_in} of {total} computers"),
                None,
                String::new(),
            )
        }
    }

    /// No computer can use the account, the one case the bar warns about.
    fn signed_out_everywhere(&self) -> bool {
        self.rows
            .iter()
            .all(|row| row.state == ComputerState::SignedOut)
    }
}

/// CDXC:AgentProviders 2026-12-14 DECISION:
/// User, of the amber box at the top of the usage pop-up: "the sign in area is very ugly now and i hate how it's showing there"; of the card that replaced it: "this empty space here is ugly!! i don't see a point of showing the x button there. instead we can have a setting button next to login button so we can see all stats for this account on that machine pls in settings. and also no need to say "signed out" on each one please!"; then "please make this whole accounts area at the top a dropdown instead of what ur showing now" (design page Q1537, the slim bar, recommended). So the top of the pop-up is one bar, "Signed out on 2 of 3 computers", or a quiet "Signed in on 3 computers"; clicking it opens a menu inside the pop-up, over the limits, with one row per computer: Sign in where it is signed out, "Can't reach" where it didn't answer, and on every row a settings button that opens Settings > Accounts on this account on that computer. The bar shows while the account is saved on two or more computers or is signed out somewhere. There is no "Don't use" x: a computer marked Not used never shows here, and Settings > Accounts > the account > Computers has "Don't use there" and "Use here again". Supersedes the 2026-12-13 card and the 2026-11-20 amber banner; the 2026-11-20 "fix it with 1 click" still holds (Sign in is two clicks now, the user's choice). Since 2026-12-23 (the calmer accounts list, Q2389 A: "It's not an issue if I'm not signed on all of the accounts") the bar is quiet, without the amber dot and count, unless the account is signed out on every computer.
///
/// The computers come from `signInComputers` (`usage_popup_account`).
pub(super) fn computers_card(account: &Value) -> Option<ComputersCard> {
    let computers = array(account, "signInComputers");
    let state = |computer: &Value| match text(computer, "state") {
        "signedOut" => Some(ComputerState::SignedOut),
        "ignored" => None,
        "unreachable" => Some(ComputerState::Unreachable),
        _ => Some(ComputerState::SignedIn),
    };
    let shown = computers
        .iter()
        .filter(|computer| state(computer).is_some());
    if shown.clone().count() < 2
        && !computers
            .iter()
            .any(|computer| state(computer) == Some(ComputerState::SignedOut))
    {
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
const BAR_HEIGHT: f32 = 30.0;
const MENU_PADDING: f32 = 4.0;

/// The bar's height with the gap under it, 0 without one. The open menu lies over the limits and
/// adds nothing.
pub(super) fn computers_card_height(account: &Value) -> f32 {
    if computers_card(account).is_none() {
        return 0.0;
    }
    BAR_HEIGHT + SECTION_GAP
}

/// A laptop's icon for a name that says so, else a desktop's.
fn device_icon(name: &str) -> &'static str {
    let name = name.to_lowercase();
    if ["book", "laptop", "notebook", "thinkpad"]
        .iter()
        .any(|word| name.contains(word))
    {
        "titlebar/computers/device-laptop.svg"
    } else {
        "titlebar/computers/device-desktop.svg"
    }
}

/// The computer's own icon with its letters, or the picture its name suggests while that is not
/// known.
fn row_icon(row: &ComputerRow) -> ComputerGlyph {
    let machine = row
        .machine
        .as_deref()
        .unwrap_or(ghostex_gx_core::LOCAL_MACHINE_ID);
    let icon = crate::app::gx_chat::session_directory::machine_icon(machine);
    if icon == ComputerGlyph::PLAIN {
        ComputerGlyph::bare(device_icon(&row.name))
    } else {
        icon
    }
}

impl AccountUsagePanel {
    pub(super) fn render_computers(
        &self,
        card: ComputersCard,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let p = self.palette;
        let open = self.computers_open;
        let warns = card.signed_out_everywhere();
        let (before, count, after) = card.summary();
        let words = h_flex()
            .min_w_0()
            .flex_1()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_size(px(12.5))
            .text_color(if warns { p.ink } else { p.muted })
            .child(before)
            .children(count.map(|count| {
                div()
                    .when(warns, |this| {
                        this.font_weight(FontWeight::SEMIBOLD).text_color(amber())
                    })
                    .child(count)
            }))
            .child(after);
        let bar = h_flex()
            .id("account-usage-computers")
            .relative()
            .w_full()
            .h(px(BAR_HEIGHT))
            .px(px(10.0))
            .gap(px(7.0))
            .items_center()
            .rounded(px(RESOURCE_CONTROL_RADIUS))
            .border_1()
            .border_color(if open {
                chrome_ink().opacity(0.28).into()
            } else {
                p.line
            })
            .bg(super::super::resources_style::resource_card_fill())
            .cursor_pointer()
            .hover(|this| this.bg(chrome_ink().opacity(0.06)))
            .tab_index(0)
            .focus_visible(|this| this.shadow(focus_ring()))
            .on_prepaint({
                let bounds = self.computers_bar_bounds.clone();
                move |rect, _, _| bounds.set(rect)
            })
            .on_click(cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                this.toggle_computers(cx);
            }))
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    cx.stop_propagation();
                    this.toggle_computers(cx);
                }
            }))
            .when(warns, |this| {
                this.child(
                    div()
                        .flex_shrink_0()
                        .size(px(7.0))
                        .rounded_full()
                        .bg(amber()),
                )
            })
            .child(words)
            .child(chevron(!open, open, p.muted));
        let menu = open.then(|| {
            let rows = card
                .rows
                .into_iter()
                .map(|row| self.render_computer_row(row));
            let max_menu_height =
                (self.viewport - BODY_PADDING_TOP - BAR_HEIGHT - 4.0 - BODY_PADDING)
                    .max(ROW_HEIGHT + MENU_PADDING * 2.0);
            // Must sit above `in_window_popup::IN_WINDOW_POPUP_PRIORITY` (25): GPUI paints all
            // deferred draws in global ascending priority order, so priority 1 painted this menu
            // underneath the in-window usage popover (always used in Flow and windowless Classic).
            gpui::deferred(
                div()
                    .id("account-usage-computers-menu")
                    .absolute()
                    .top(px(BAR_HEIGHT + 4.0))
                    .left_0()
                    .right_0()
                    .rounded(px(RESOURCE_PANEL_RADIUS))
                    .border_1()
                    .border_color(titlebar_popup_menu_border_color())
                    .bg(popup_window_panel_surface(titlebar_background()))
                    .shadow(vec![shadow(0.0, 8.0, 24.0, gpui::black().opacity(0.45))])
                    .occlude()
                    .on_mouse_down_out(cx.listener(|this, event: &gpui::MouseDownEvent, _, cx| {
                        // Leave a press on the bar to the bar's own click handler so a second
                        // click closes the menu cleanly even in a standalone popup window without
                        // `watch_presses`.
                        if this.computers_bar_bounds.get().contains(&event.position) {
                            return;
                        }
                        crate::app::window::menu_press::note_menu_closed(
                            super::panel::COMPUTERS_BUTTON,
                        );
                        this.set_computers_open(false, cx);
                    }))
                    .child(
                        v_flex()
                            .id("account-usage-computers-menu-list")
                            .w_full()
                            .p(px(MENU_PADDING))
                            .gap(px(1.0))
                            .when(self.viewport > 0.0, |this| {
                                this.max_h(px(max_menu_height)).overflow_y_scroll()
                            })
                            .children(rows),
                    ),
            )
            .with_priority(crate::app::titlebar::in_window_popup::IN_WINDOW_POPUP_MENU_PRIORITY)
        });
        div()
            .relative()
            .w_full()
            .flex_shrink_0()
            .mb(px(SECTION_GAP))
            .child(bar)
            .children(menu)
            .into_any_element()
    }

    fn render_computer_row(&self, row: ComputerRow) -> AnyElement {
        let p = self.palette;
        let open = |sign_in: bool| {
            let (id, app) = (self.id, self.main_app.clone());
            let (account, machine) = (row.account.clone(), row.machine.clone());
            std::rc::Rc::new(move |cx: &mut App| {
                let (app, account, machine) = (app.clone(), account.clone(), machine.clone());
                cx.defer(move |cx| {
                    let _ = app.update(cx, |app, cx| match (sign_in, account) {
                        (true, account) => {
                            app.open_accounts_from_usage_popup(id, account, machine, cx)
                        }
                        (false, Some(account)) => {
                            app.open_account_from_usage_popup(id, account, machine, cx)
                        }
                        (false, None) => {}
                    });
                });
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
            .child(row.name.clone());
        let mut line = h_flex()
            .w_full()
            .min_h(px(ROW_HEIGHT))
            .px(px(8.0))
            .items_center()
            .gap(px(8.0))
            .rounded(px(RESOURCE_CONTROL_RADIUS))
            .hover(|this| this.bg(chrome_ink().opacity(0.06)))
            .child(row_icon(&row).element(13.0, 1.0, p.muted.into()))
            .child(name);
        line = match row.state {
            ComputerState::SignedOut => {
                let run = open(true);
                let key_run = run.clone();
                line.child(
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
            }
            ComputerState::Unreachable => line.child(
                div()
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .text_size(px(12.0))
                    .text_color(p.muted)
                    .child(ghostex_i18n::tr("Can't reach")),
            ),
            ComputerState::SignedIn => line,
        };
        if row.account.is_some() {
            let run = open(false);
            let key_run = run.clone();
            let words: SharedString = if row.machine.is_some() {
                format!("This account on {} in Settings", row.name).into()
            } else {
                "This account in Settings".into()
            };
            line = line.child(
                div()
                    .id(SharedString::from(format!(
                        "account-usage-computer-settings-{}",
                        row.key
                    )))
                    .flex_shrink_0()
                    .size(px(CONTROL_HEIGHT))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(RESOURCE_CONTROL_RADIUS))
                    .cursor_pointer()
                    .tab_index(0)
                    .focus_visible(|this| this.shadow(focus_ring()))
                    .hover(|this| this.bg(chrome_ink().opacity(0.12)))
                    .tooltip(move |window, cx| {
                        crate::app::screenshot_mode::tooltip(words.clone()).build(window, cx)
                    })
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
                    .child(titlebar_svg_icon(
                        "titlebar/settings.svg",
                        13.0,
                        chrome_ink().opacity(0.70).into(),
                    )),
            );
        }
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
        let card = computers_card(&sp).unwrap();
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
        assert_eq!(
            card.summary(),
            (
                "Signed out on ".to_string(),
                Some("1".to_string()),
                " of 3 computers".to_string()
            )
        );
        // Signed in on one of them: the bar stays quiet.
        assert!(!card.signed_out_everywhere());
        assert!(!covers_shown(&sp));
    }

    #[test]
    fn the_bar_shows_quietly_while_every_computer_is_signed_in() {
        let sp = account(vec![
            computer("local", "m7-arch", "signedIn", true),
            computer("remote-1", "M7-Desktop", "signedIn", false),
        ]);
        let card = computers_card(&sp).unwrap();
        assert!(!card.signed_out_everywhere());
        assert_eq!(card.summary().0, "Signed in on 2 computers");
        let alone = account(vec![computer("local", "m7-arch", "signedIn", true)]);
        assert_eq!(computers_card(&alone), None);
    }

    #[test]
    fn a_not_used_computer_never_shows() {
        let sp = account(vec![
            computer("local", "m7-arch", "signedIn", true),
            computer("remote-1", "M7-Desktop", "ignored", false),
        ]);
        assert_eq!(computers_card(&sp), None);
        // Not used here: no card, and no notice under the limits either.
        let here = account(vec![computer("local", "m7-arch", "ignored", true)]);
        assert_eq!(computers_card(&here), None);
        assert!(covers_shown(&here));
    }
}
