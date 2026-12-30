//! What the page draws while the list of updates is still on its way (fields/steady.rs): as many
//! skeleton cards, pills and rows as it had the last time, as high as the real ones. Everything else
//! on the page stands from the first frame.
use super::super::super::super::native_modal_kit::*;
use super::super::super::fields::{
    ButtonSize, ButtonVariant, ROW_PADDING_X, settings_button_sized, settings_list_item_wrapped,
    settings_section, skeleton, waiting_bar, waiting_name, waiting_words,
};
use super::super::super::palette::SettingsPalette;
use super::super::extensions::cards::{GRID_GAP, GridCell, card_grid};
use super::card::PILL_HEIGHT;
use super::go_back::muted;
use super::{GROUPS, THIS_COMPUTER, UpdatesTab, computer_of, installing, on_card};
use gpui::{
    AnyElement, App, Context, Div, IntoElement, ParentElement as _, SharedString, Styled as _, div,
    px,
};
use gpui_component::{h_flex, v_flex};
use serde_json::Value;

/// The lists in `SettingsStore::skeleton_rows`, kept for this computer only.
const CARDS: &str = "updates/cards";
/// Rows of cards with more than one line of text, the lines above one in all of them, and rows
/// without any line.
const TALL_ROWS: &str = "updates/tallRows";
const MORE_LINES: &str = "updates/moreLines";
const BARE_ROWS: &str = "updates/bareRows";
/// The lines of the command that updates Ghostex on Linux, on the first card.
const COMMAND_LINES: &str = "updates/commandLines";
/// Up to date: the lines its pills take, and the rows under them.
pub(super) const CURRENT_LINES: &str = "updates/currentLines";
const CURRENT_ROWS: &str = "updates/currentRows";
/// Not installed: the lines its pills take.
pub(super) const MISSING_LINES: &str = "updates/missingLines";
const GO_BACK: &str = "updates/goBack";

/// The gap between two pills, also between two lines of them.
pub(super) const PILL_GAP: f32 = 8.0;
/// Above and below a card's pills.
pub(super) const PILLS_PADDING: f32 = 16.0;

/// A card's height without a line of text: its edge and padding, title, versions, footer and the
/// gaps between them (card.rs).
const BARE_CARD: f32 = 2.0 + 12.0 + 35.0 + 8.0 + 16.0 + 8.0 + 26.0 + 10.0;
const CARD_LINE: f32 = 16.5;
/// The usual card: with one line of text.
const CARD: f32 = BARE_CARD + 8.0 + CARD_LINE;
/// A line of the command, and what its box has around them.
pub(super) const COMMAND_LINE: f32 = 17.0;
const COMMAND_BOX: f32 = 2.0 + 2.0 * 6.0;

/// What the command's box adds to a card.
fn command_height(lines: usize) -> f32 {
    match lines {
        0 => 0.0,
        lines => 8.0 + COMMAND_BOX + lines as f32 * COMMAND_LINE,
    }
}

/// gxserver's list of this computer hasn't come yet, or couldn't be read; the app's own items can
/// be there before it.
pub(super) fn list_unknown(payload: Option<&Value>) -> bool {
    payload.is_none_or(|payload| {
        payload["checkedAt"].is_null() && payload["unchecked"].as_array().is_none_or(Vec::is_empty)
    })
}

/// The list of a group's cards, which decide what the filter has and how wide it is.
fn group_list(group: &str) -> String {
    format!("{CARDS}/{group}")
}

/// How much of each list is still to come.
pub(super) struct Coming {
    pub(super) cards: usize,
    tall_rows: usize,
    more_lines: usize,
    bare_rows: usize,
    command_lines: usize,
    /// The cards of each group in the filter.
    pub(super) groups: [usize; GROUPS.len()],
    current_lines: usize,
    current_rows: usize,
    missing_lines: usize,
}

impl UpdatesTab {
    /// As many as the last time; for another computer the likely ones.
    pub(super) fn coming(&self, this_computer: bool, cx: &App) -> Coming {
        let store = self.store.read(cx);
        let rows = |list: &str, likely: usize| {
            if this_computer {
                store.skeleton_rows(list, likely)
            } else {
                likely
            }
        };
        Coming {
            cards: rows(CARDS, 2),
            tall_rows: rows(TALL_ROWS, 0),
            more_lines: rows(MORE_LINES, 0),
            bare_rows: rows(BARE_ROWS, 0),
            command_lines: rows(COMMAND_LINES, 0),
            groups: GROUPS.map(|(group, _)| rows(&group_list(group), 0)),
            current_lines: rows(CURRENT_LINES, 2),
            current_rows: rows(CURRENT_ROWS, 0),
            missing_lines: rows(MISSING_LINES, 2),
        }
    }

    /// Keeps how long the lists are, for the next first visit: only the numbers.
    pub(super) fn remember_lengths(&self, cx: &mut Context<Self>) {
        let store = self.store.read(cx);
        let Some(payload) = store.host_payload("updatesState") else {
            return;
        };
        let mut lists = vec![(
            GO_BACK.to_string(),
            usize::from(payload["goBack"].is_object()),
        )];
        if !list_unknown(Some(payload)) {
            let items: Vec<&Value> = (payload["items"].as_array().into_iter().flatten())
                .filter(|item| computer_of(item) == THIS_COMPUTER)
                .collect();
            let cards: Vec<&&Value> = items.iter().filter(|item| on_card(item)).collect();
            for (group, _) in GROUPS {
                let cards = cards.iter().filter(|item| item["group"] == group);
                lists.push((group_list(group), cards.count()));
            }
            let in_state = |state: &str| items.iter().filter(|item| item["state"] == state).count();
            lists.extend([
                (CARDS.to_string(), cards.len()),
                (CURRENT_ROWS.to_string(), in_state("unknown")),
            ]);
            // What isn't drawn has no lines to count (`keep_pill_lines`, `keep_command_lines`).
            if !(cards.iter()).any(|item| item["linuxUpdate"]["command"].is_string()) {
                lists.push((COMMAND_LINES.to_string(), 0));
            }
            if in_state("upToDate") == 0 {
                lists.push((CURRENT_LINES.to_string(), 0));
            }
            if in_state("notInstalled") == 0 && !items.iter().any(|item| installing(item)) {
                lists.push((MISSING_LINES.to_string(), 0));
            }
        }
        self.store.update(cx, |store, cx| {
            for (list, count) in lists {
                store.remember_rows(&list, count, cx);
            }
        });
    }

    /// What is drawn now is this computer's whole list.
    fn whole_list(&self, cx: &App) -> bool {
        let store = self.store.read(cx);
        self.filter == "all" && store.picked_machine().is_none() && !store.is_searching()
    }

    /// `pills`, whose lines `list` counts once they are laid out.
    pub(super) fn keep_pill_lines(
        &self,
        list: &'static str,
        pills: AnyElement,
        cx: &App,
    ) -> AnyElement {
        if !self.whole_list(cx) {
            return pills;
        }
        let store = self.store.clone();
        div()
            .w_full()
            .on_children_prepainted(move |parts, _, cx| {
                let Some(pills) = parts.first() else {
                    return;
                };
                let lines = f32::from(pills.size.height) - 2.0 * PILLS_PADDING + PILL_GAP;
                let lines = (lines / (PILL_HEIGHT + PILL_GAP)).round().max(0.0) as usize;
                store.update(cx, |store, cx| store.remember_rows(list, lines, cx));
            })
            .child(pills)
            .into_any_element()
    }

    /// The command's box, whose lines are counted once it is laid out.
    pub(super) fn keep_command_lines(&self, command: Div, cx: &App) -> Div {
        if !self.whole_list(cx) {
            return command;
        }
        let store = self.store.clone();
        command.on_children_prepainted(move |parts, _, cx| {
            if let Some(words) = parts.first() {
                let lines = (f32::from(words.size.height) / COMMAND_LINE).round() as usize;
                store.update(cx, |store, cx| {
                    store.remember_rows(COMMAND_LINES, lines, cx)
                });
            }
        })
    }

    /// The grid of the cards. `known`: they are the real ones, and how high their rows are is kept.
    pub(super) fn update_grid(
        &self,
        cards: Vec<GridCell>,
        columns: usize,
        known: bool,
        cx: &App,
    ) -> AnyElement {
        let mut cards = cards.into_iter().peekable();
        let mut rows: Vec<AnyElement> = Vec::new();
        while cards.peek().is_some() {
            let row = cards.by_ref().take(columns).collect();
            rows.push(card_grid(row, None, columns));
        }
        let grid = v_flex().w_full().gap(px(GRID_GAP));
        if !known || !self.whole_list(cx) {
            return grid.children(rows).into_any_element();
        }
        let store = self.store.clone();
        grid.on_children_prepainted(move |rows, _, cx| {
            let command = command_height(store.read(cx).skeleton_rows(COMMAND_LINES, 0));
            // Lines of text above or below the usual one, by row.
            let lines = rows.iter().enumerate().map(|(index, row)| {
                let command = if index == 0 { command } else { 0.0 };
                let lines = (f32::from(row.size.height) - command - CARD) / CARD_LINE;
                lines.round() as i32
            });
            let tall = lines.clone().filter(|lines| *lines > 0);
            let counts = [
                (TALL_ROWS, tall.clone().count()),
                (MORE_LINES, tall.sum::<i32>() as usize),
                (BARE_ROWS, lines.filter(|lines| *lines < 0).count()),
            ];
            store.update(cx, |store, cx| {
                for (list, count) in counts {
                    store.remember_rows(list, count, cx);
                }
            });
        })
        .children(rows)
        .into_any_element()
    }

    /// Go back's own row while the app hasn't said yet whether there is a version to go back to.
    pub(super) fn go_back_to_come(
        &self,
        p: &SettingsPalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.store.read(cx).skeleton_rows(GO_BACK, 0) == 0 {
            return None;
        }
        let likely = ghostex_i18n::tr_args(
            "The version you had before {current}, if something isn't working right. Your chats, projects and settings stay as they are.",
            &[("current", env!("GHOSTEX_BUILD_MARKETING_VERSION"))],
        );
        let button = settings_button_sized(
            p,
            "updates-go-back",
            "Go back…",
            None,
            ButtonVariant::Default,
            ButtonSize::Sm,
            false,
            None,
            |_: &mut Self, _, _| {},
            cx,
        );
        Some(settings_list_item_wrapped(
            p,
            waiting_bar(p, 116.0, 18.9),
            waiting_words(p, muted(p, likely), 420.0, 18.2).into_any_element(),
            Some(skeleton(p, button).into_any_element()),
        ))
    }
}

impl Coming {
    /// The cards still to come beside `known` ones the app has by itself, of which `before` stand
    /// before them.
    pub(super) fn cards(
        &self,
        p: &SettingsPalette,
        columns: usize,
        before: usize,
        known: usize,
    ) -> Vec<GridCell> {
        let rows = self.cards.max(known).div_ceil(columns);
        (0..self.cards.saturating_sub(known))
            .map(|index| {
                let place = before + index;
                let lines = self.lines_in_row(place / columns, rows);
                let command = if place == 0 { self.command_lines } else { 0 };
                GridCell::card(card_to_come(p, index, lines, command))
            })
            .collect()
    }

    /// The lines of text in `row`: what failed or needs the user leads the list and says the most.
    fn lines_in_row(&self, row: usize, rows: usize) -> usize {
        match row {
            0 if self.tall_rows > 0 => 2 + self.more_lines.saturating_sub(self.tall_rows),
            row if row < self.tall_rows => 2,
            row if row + self.bare_rows >= rows => 0,
            _ => 1,
        }
    }

    /// Up to date.
    pub(super) fn current(&self, p: &SettingsPalette) -> Option<AnyElement> {
        let pills = pills_to_come(p, self.current_lines, 0.0);
        let rows = (0..self.current_rows).map(|index| row_to_come(p, index));
        settings_section(
            p,
            "Up to date",
            None,
            None,
            pills.into_iter().chain(rows).collect(),
        )
        .map(IntoElement::into_any_element)
    }

    /// Not installed. Its pills have no version.
    pub(super) fn missing(&self, p: &SettingsPalette) -> Option<AnyElement> {
        let pills = pills_to_come(p, self.missing_lines, 44.0);
        settings_section(p, "Not installed", None, None, pills.into_iter().collect())
            .map(IntoElement::into_any_element)
    }
}

fn block(p: &SettingsPalette, width: f32, height: f32) -> Div {
    skeleton(p, div().w(px(width)).h(px(height))).flex_shrink_0()
}

/// An update's card that is still to come (card.rs), with `lines` of text and `command` lines of a
/// command.
fn card_to_come(p: &SettingsPalette, index: usize, lines: usize, command: usize) -> AnyElement {
    let text = (lines > 0).then(|| {
        v_flex().w_full().children(
            (0..lines).map(|line| waiting_bar(p, if line == 0 { 336.0 } else { 280.0 }, CARD_LINE)),
        )
    });
    v_flex()
        .w_full()
        .min_w_0()
        .min_h(px(BARE_CARD))
        .pt(px(12.0))
        .px(px(12.0))
        .pb(px(10.0))
        .gap(px(8.0))
        .rounded(px(MODAL_RADIUS_SECTION))
        .border_1()
        .border_color(hsla(p.hairline))
        .bg(hsla(p.raised))
        .child(title_to_come(p, index, 10.0))
        .child(waiting_bar(p, 104.0, 16.0))
        .children(text)
        .children((command > 0).then(|| {
            v_flex()
                .w_full()
                .px(px(8.0))
                .py(px(6.0))
                .rounded(px(6.0))
                .border_1()
                .border_color(hsla(p.hairline))
                .bg(hsla(p.surface))
                .children((0..command).map(|_| waiting_bar(p, 384.0, COMMAND_LINE)))
        }))
        .child(
            h_flex()
                .mt_auto()
                .w_full()
                .h(px(26.0))
                .items_center()
                .justify_between()
                .child(waiting_bar(p, 100.0, 16.0))
                .child(block(p, 70.0, 24.0)),
        )
        .into_any_element()
}

/// The logo, the name and the line under it.
fn title_to_come(p: &SettingsPalette, index: usize, gap: f32) -> Div {
    h_flex()
        .w_full()
        .min_w_0()
        .h(px(35.0))
        .items_center()
        .gap(px(gap))
        .child(block(p, 30.0, 30.0))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(waiting_name(p, index, 19.0))
                .child(waiting_bar(p, 84.0, 16.0)),
        )
}

/// A row under the pills (`up_to_date_row`).
fn row_to_come(p: &SettingsPalette, index: usize) -> AnyElement {
    h_flex()
        .w_full()
        .min_w_0()
        .items_center()
        .gap(px(12.0))
        .px(px(ROW_PADDING_X))
        .py(px(12.0))
        .child(title_to_come(p, index, 12.0))
        .child(block(p, 122.0, 24.0))
        .into_any_element()
}

/// Usual widths of the pills of Up to date.
const PILL_WIDTHS: [f32; 9] = [105.0, 123.0, 156.0, 145.0, 183.0, 122.0, 86.0, 133.0, 156.0];

/// `lines` full lines of pills, each `shorter` than those of Up to date. A pill that doesn't fit
/// wraps out of its line and isn't seen.
fn pills_to_come(p: &SettingsPalette, lines: usize, shorter: f32) -> Option<AnyElement> {
    let pill = |width: f32| {
        div()
            .flex_shrink_0()
            .w(px(width - shorter))
            .h(px(PILL_HEIGHT))
            .rounded_full()
            .bg(hsla(p.foreground_alpha(0.07)))
    };
    let line = |line: usize| {
        let widths = PILL_WIDTHS.iter().cycle().skip(line * 6);
        h_flex()
            .w_full()
            .h(px(PILL_HEIGHT))
            .overflow_hidden()
            .flex_wrap()
            .items_start()
            .gap(px(PILL_GAP))
            // The last line ends early, as a real one mostly does.
            .children(
                widths
                    .take(if line + 1 == lines && lines > 1 {
                        3
                    } else {
                        18
                    })
                    .map(|width| pill(*width)),
            )
    };
    (lines > 0).then(|| {
        v_flex()
            .w_full()
            .gap(px(PILL_GAP))
            .px(px(ROW_PADDING_X))
            .py(px(PILLS_PADDING))
            .children((0..lines).map(line))
            .into_any_element()
    })
}

/// The one line of a page without cards, still to come.
pub(super) fn line_to_come(p: &SettingsPalette, likely: &'static str) -> Div {
    let words = SharedString::from(ghostex_i18n::tr(likely).to_string());
    waiting_words(p, div().child(words), 276.0, 18.85)
}

#[cfg(test)]
mod tests {
    use super::list_unknown;
    use serde_json::{Value, json};

    #[test]
    fn the_list_is_unknown_until_gxserver_answered_once() {
        let sent = |checked: Value, unchecked: Value, error: Value| {
            json!({
                "items": [{ "id": "app" }],
                "checkedAt": checked,
                "unchecked": unchecked,
                "error": error,
            })
        };
        assert!(list_unknown(None));
        // Only the app's own items, and a read that failed: what else there is isn't known.
        for unknown in [
            sent(json!(null), json!([]), json!(null)),
            sent(json!(null), json!([]), json!("no answer")),
        ] {
            assert!(list_unknown(Some(&unknown)), "{unknown}");
        }
        // Checked, also when a later check failed, or not checked by choice.
        for known in [
            sent(json!(1), json!([]), json!(null)),
            sent(json!(1), json!([]), json!("no answer")),
            sent(json!(null), json!(["agents"]), json!(null)),
        ] {
            assert!(!list_unknown(Some(&known)), "{known}");
        }
    }
}
