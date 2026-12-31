use super::super::appearance::ChatAppearance;
use crate::app::helpers::menu_letters::{
    hotkey_waits_for_pointer, menu_row_key, width_with_hidden_hotkeys,
};
use ghostex_gx_core::menu_letters::{MenuLetter, MenuRowLetters};
use gpui::{App, TextRun, WindowTextSystem, px};
use serde_json::Value;

/// A switch row's switch, unscaled (`SwitchShape::REGULAR`).
const SWITCH_WIDTH: f32 = 32.0;
/// A pick-several ask's box (render.rs), unscaled.
const PICK_BOX: f32 = 13.0;
/// The foot of a pick-several ask's Choices menu: its 2px gap and hairline, 6px above its 26px
/// Send and 2px under it (render.rs `render_pick_send`).
const PICK_SEND_HEIGHT: f32 = 37.0;
/// Its button's 10px sides and the foot's own 4px ones.
const PICK_SEND_SIDES: f32 = 28.0;

/// The box sizes of a menu panel's plain rows, in unscaled pixels.
#[derive(Clone, Copy)]
pub(super) struct MenuMetrics {
    pub(super) padding: f32,
    pub(super) gap: f32,
    pub(super) radius: f32,
    pub(super) text: f32,
    pub(super) line: f32,
    pub(super) row_x: f32,
    pub(super) row_y: f32,
    pub(super) row_radius: f32,
    pub(super) row_gap: f32,
    pub(super) icon: f32,
    pub(super) heading_min: f32,
    pub(super) separator: f32,
}

impl MenuMetrics {
    pub(super) const REGULAR: Self = Self {
        padding: 6.0,
        gap: 2.0,
        radius: 8.0,
        text: 13.0,
        line: 18.2,
        row_x: 10.0,
        row_y: 8.0,
        row_radius: 6.0,
        row_gap: 8.0,
        icon: 14.0,
        heading_min: 28.0,
        separator: 13.0,
    };

    /**
    CDXC:SessionChat 2026-09-21 DECISION: "The context menu that we show in the gpui chat view" must look like the context menu in the GPUI sidebar (`native_sidebar/menus.rs`). Menus opened at the pointer use that menu's box: 13px text, 34px rows, 16px icons, 8px corners, a width fitted to the longest row from the same 178px floor, and no window shadow or system frame (`app/window/popup_frame.rs`).
    */
    pub(super) const CONTEXT: Self = Self {
        icon: 16.0,
        ..Self::REGULAR
    };

    /// The panel's own padding and 1px border on both sides.
    pub(super) fn chrome(&self) -> f32 {
        self.padding * 2.0 + 2.0
    }
}

/// The narrowest width from the sidebar menu's 178px floor, up to `max`, that shows every row of a pointer menu unclipped.
pub(super) fn fit_width(rows: &[Value], max: f32, appearance: &ChatAppearance, cx: &App) -> f32 {
    if let Some(width) = snooze_picker_width(rows) {
        return width;
    }
    // CDXC:AgentProviders 2026-12-27 WHY: these draw a panel of their own and have no label to fit.
    // Measured as rows, Accounts & limits opened at the 178px floor from the limit card's menu, its
    // buttons and account names cut off.
    if rows.iter().any(|row| {
        ["switchModesCard", "rowHint", "accounts", "context"]
            .iter()
            .any(|panel| row[*panel].is_object())
    }) {
        return max;
    }
    // An ask's answers are as narrow as their words, down to the button they open from
    // (`MenuSide::Under`).
    let floor = if rows.iter().any(|row| row["answer"] == true) {
        0.0
    } else {
        178.0_f32
    };
    let (resting, lit) = natural_width(rows, rows.iter().any(has_right_mark), appearance, cx);
    width_with_hidden_hotkeys(resting.clamp(floor.min(max), max), lit).min(max)
}

/// The width of a panel that is Snooze's Custom… picker, whatever its rows asked for.
fn snooze_picker_width(rows: &[Value]) -> Option<f32> {
    rows.first()?.get("snoozePicker")?;
    Some(crate::app::window::snooze_picker::SNOOZE_PICKER_WIDTH + MenuMetrics::REGULAR.chrome())
}

/// The width a panel needs for its rows' hotkeys (`detail`): a fixed panel width was sized for the
/// macOS glyphs, and Windows spells a chord out (`Ctrl+Alt+Shift+F`), which ran into the labels.
/// Never narrower than `width`.
pub(super) fn width_for_details(
    rows: &[Value],
    width: f32,
    appearance: &ChatAppearance,
    cx: &App,
) -> f32 {
    if let Some(width) = snooze_picker_width(rows) {
        return width;
    }
    let detailed: Vec<Value> = rows
        .iter()
        .filter(|row| row["detail"].is_string())
        .cloned()
        .collect();
    if detailed.is_empty() {
        return width;
    }
    let marks = rows.iter().any(has_right_mark);
    let (resting, lit) = natural_width(&detailed, marks, appearance, cx);
    width_with_hidden_hotkeys(width.max(resting), lit)
}

/// An answer's star after its name: 10px after a 6px gap.
const STAR_ROOM: f32 = 16.0;

/// Whether a row's name ends in the recommended star (an ask's answers, work_actions.rs).
pub(super) fn starred(row: &Value) -> bool {
    row["recommended"] == true && (row["pick"] == true || row["answer"] == true)
}

/// The height (unscaled) of `text` wrapped at `room` (unscaled), at the menu's zoom.
fn wrapped_height(
    text: &str,
    text_size: f32,
    line_height: f32,
    room: f32,
    appearance: &ChatAppearance,
    cx: &App,
) -> anyhow::Result<f32> {
    let scale = appearance.scale;
    let run = TextRun {
        len: text.len(),
        font: gpui::font(appearance.font.clone()),
        ..Default::default()
    };
    let lines = WindowTextSystem::new(cx.text_system().clone()).shape_text(
        text.to_owned().into(),
        px(text_size * scale),
        &[run],
        Some(px(room.max(1.0) * scale)),
        None,
    )?;
    Ok(lines
        .iter()
        .map(|line| f32::from(line.size(px(line_height * scale)).height) / scale)
        .sum())
}

/// How many lines an answer's `description` takes under its name in a menu `width` wide
/// (unscaled), with or without a tick box before it.
pub(in crate::app::native_chat) fn answer_description_lines(
    description: &str,
    width: f32,
    pick: bool,
    appearance: &ChatAppearance,
    cx: &App,
) -> usize {
    let m = MenuMetrics::CONTEXT;
    let icon = if pick { PICK_BOX + m.row_gap } else { 0.0 };
    let room = width - m.chrome() - m.row_x * 2.0 - icon;
    wrapped_height(description, 12.0, 16.0, room, appearance, cx)
        .map_or(1, |height| (height / 16.0).round() as usize)
}

/// How wide a `wrap` row's line may make the menu before it wraps (the Inbox header's Clear Inbox).
const WRAP_LINE_MAX: f32 = 280.0;

/// Whether a row opens a submenu: its arrow's column is then kept in every row of its menu, so the
/// keys line up. Without an arrow they end at the right edge, and a ticked row's tick stands before
/// its key (helpers/menu_letters.rs `menu_key_cell`).
pub(super) fn has_arrow(row: &Value) -> bool {
    row["heading"] != true && row["toggle"] != true && row["children"].is_array()
}

/// Whether a row ends in an arrow or a tick.
pub(super) fn has_right_mark(row: &Value) -> bool {
    row["heading"] != true
        && row["toggle"] != true
        && (row["checked"] == true || row["children"].is_array())
}

/// The hotkey a row shows in its key column (`detail`, which `open_panel_at` fills in for a row with
/// a `hotkeyAction`).
pub(super) fn row_hotkey(row: &Value) -> Option<&str> {
    row["detail"]
        .as_str()
        .filter(|_| row["hotkeyAction"].is_string())
}

/// The key a row shows while the pointer is elsewhere: no hotkey with a modifier.
fn resting_key(row: &Value, letter: Option<MenuLetter>) -> Option<gpui::SharedString> {
    let hotkey = row_hotkey(row);
    if hotkey_waits_for_pointer(hotkey) {
        None
    } else {
        menu_row_key(letter, hotkey)
    }
}

/// The value a row shows before its key ("Normal" on View): a `detail` that is no hotkey.
pub(super) fn row_value(row: &Value) -> Option<&str> {
    row["detail"]
        .as_str()
        .filter(|_| !row["hotkeyAction"].is_string())
}

/// The gap `menu_key_cell` keeps before its key.
const KEY_GAP: f32 = 8.0;

/// The room `rows` need for their letters, added to a panel width that was picked for labels alone:
/// the letters' column, and the arrow's beside a lettered row that has none.
pub(super) fn letters_width(rows: &[Value]) -> f32 {
    // The widest letter, a W.
    const LETTER: f32 = 13.0;
    let m = MenuMetrics::CONTEXT;
    let letters = MenuRowLetters::new(rows, str::to_owned);
    let mut lettered = rows
        .iter()
        .enumerate()
        .filter(|(index, row)| row_hotkey(row).is_none() && letters.letter(*index, None).is_some())
        .map(|(_, row)| row)
        .peekable();
    if lettered.peek().is_none() {
        return 0.0;
    }
    let arrow = rows.iter().any(has_arrow) && lettered.any(|row| !has_right_mark(row));
    LETTER + KEY_GAP + m.row_gap + if arrow { m.icon + m.row_gap } else { 0.0 }
}

/// The width that shows every row of `rows` unclipped, with no floor or ceiling. `right_marks`:
/// a row of the menu ends in an arrow or a tick (`has_right_mark`). The second width is the one that
/// also shows the hotkeys that wait for the pointer.
fn natural_width(
    rows: &[Value],
    right_marks: bool,
    appearance: &ChatAppearance,
    cx: &App,
) -> (f32, f32) {
    let letters = MenuRowLetters::new(rows, str::to_owned);
    let m = MenuMetrics::CONTEXT;
    let text_system = WindowTextSystem::new(cx.text_system().clone());
    let font = gpui::font(appearance.font.clone());
    let text_width = |text: &str| {
        let run = TextRun {
            len: text.len(),
            font: font.clone(),
            ..Default::default()
        };
        f32::from(
            text_system
                .shape_line(text.to_owned().into(), px(m.text), &[run], None)
                .width,
        )
    };
    let mut lit: f32 = 0.0;
    let widest = rows
        .iter()
        .enumerate()
        .filter(|(_, row)| row["separator"] != true)
        .map(|(index, row)| {
            // The foot's button (`render_pick_send`), wider than short answers: 12px semibold
            // letters, a little wider than the regular ones measured here.
            if row["pickSend"]["intoChat"] == true {
                let words = text_width(super::render::PUT_IN_CHAT) * 12.0 / m.text * 1.08;
                return words + PICK_SEND_SIDES;
            }
            let mut label = text_width(row["label"].as_str().unwrap_or_default());
            // Its question takes the label's place (`confirm_in_place`).
            if row["confirm"] == true {
                label = label.max(text_width(ghostex_gx_core::confirm_in_place::question(row)));
            }
            let description = row["description"].as_str().map(text_width).unwrap_or(0.0);
            let icon = if row["icon"].is_string() || row["iconPath"].is_string() {
                m.icon + m.row_gap
            } else if row["dot"].is_string() {
                6.0 + m.row_gap
            } else if row["pick"] == true {
                PICK_BOX + m.row_gap
            } else {
                0.0
            };
            let detail = resting_key(row, letters.letter(index, None))
                .map_or(0.0, |key| text_width(&key) + KEY_GAP + m.row_gap)
                + row_value(row).map_or(0.0, |value| text_width(value) + m.row_gap);
            let badge = if row["badge"].is_string() {
                super::render::BADGE_SIZE + 6.0
            } else if starred(row) {
                STAR_ROOM
            } else {
                0.0
            };
            let accessory = if row["toggle"] == true {
                SWITCH_WIDTH + m.row_gap
            } else if right_marks {
                m.icon + m.row_gap
            } else {
                0.0
            };
            // A switch row's line wraps (`measure_rows`), so it never widens the menu. A `wrap`
            // row's line wraps too, past `WRAP_LINE_MAX`, so it widens the menu only up to there.
            let description = if row["toggle"] == true {
                0.0
            } else if row["answer"] == true {
                // Drawn at 12px, one under the label's size it was measured at.
                (description * 12.0 / m.text).min(WRAP_LINE_MAX)
            } else if row["wrap"] == true {
                description.min(WRAP_LINE_MAX)
            } else {
                description
            };
            let info = if row["info"].is_string() {
                super::render::INFO_ICON + 4.0 + m.row_gap
            } else {
                0.0
            };
            let width =
                m.row_x * 2.0 + icon + (label + badge).max(description) + info + detail + accessory;
            if let Some(hotkey) = row_hotkey(row).filter(|key| hotkey_waits_for_pointer(Some(key)))
            {
                // It takes the arrow's column in a row with no arrow (`render.rs`).
                let spare = if has_right_mark(row) { 0.0 } else { accessory };
                lit = lit.max(width - spare + text_width(hotkey) + KEY_GAP + m.row_gap);
            }
            width
        })
        .fold(0.0, f32::max);
    // Room for a trailing glyph's rounding, so the label never ellipsizes at its own width.
    let whole = |width: f32| width.ceil() + 2.0 + m.chrome();
    (whole(widest), whole(lit))
}

pub(super) fn measure_rows(
    rows: &[Value],
    width: f32,
    metrics: MenuMetrics,
    appearance: &ChatAppearance,
    cx: &App,
) -> anyhow::Result<Vec<f32>> {
    let m = metrics;
    let scale = appearance.scale;
    let text_system = WindowTextSystem::new(cx.text_system().clone());
    let font = gpui::font(appearance.font.clone());
    let text_width = |text: &str| {
        let run = TextRun {
            len: text.len(),
            font: font.clone(),
            ..Default::default()
        };
        f32::from(
            text_system
                .shape_line(text.to_owned().into(), px(12.0 * scale), &[run], None)
                .width,
        ) / scale
    };
    let letters = MenuRowLetters::new(rows, str::to_owned);
    let arrows = rows.iter().any(has_arrow);
    rows.iter()
        .enumerate()
        .map(|(index, row)| {
            if row["context"].is_object() {
                return super::context::height(&row["context"], width, appearance, cx);
            }
            if row["accounts"].is_object() {
                return super::accounts::height(
                    &row["accounts"],
                    width,
                    row["customize"] == true,
                    appearance,
                    cx,
                );
            }
            if row["modelMenu"].is_object() {
                return Ok(super::model_menu::menu_height(&row["modelMenu"]));
            }
            if row["pillMenu"].is_object() {
                return Ok(row["pillMenu"]["height"].as_f64().unwrap_or(0.0) as f32);
            }
            if row["snoozePicker"].is_object() {
                return Ok(crate::app::window::snooze_picker::SNOOZE_PICKER_HEIGHT);
            }
            if row["switchModesCard"].is_object() {
                return Ok(row["switchModesCard"]["height"].as_f64().unwrap_or(0.0) as f32);
            }
            if let Some(hint) = row["rowHint"]["text"].as_str() {
                return super::row_hints::row_hint_height(
                    hint,
                    width,
                    m,
                    &font,
                    &text_system,
                    scale,
                );
            }
            if row["modelMenuFlyout"].is_object() {
                let size = px(crate::app::window::native_modal_kit::SIDE_LIST_NOTE_TEXT * scale);
                let lines = |text: &str, room: f32| {
                    let run = TextRun {
                        len: text.len(),
                        font: font.clone(),
                        ..Default::default()
                    };
                    text_system
                        .shape_text(
                            text.to_owned().into(),
                            size,
                            &[run],
                            Some(px(room * scale)),
                            None,
                        )
                        .map_or(1, |lines| {
                            lines
                                .iter()
                                .map(|line| line.wrap_boundaries().len() + 1)
                                .sum()
                        })
                };
                return Ok(super::model_menu::flyout_height(
                    &row["modelMenuFlyout"],
                    &lines,
                ));
            }
            if row["separator"] == true {
                return Ok(m.separator);
            }
            if row["pickSend"].is_object() {
                return Ok(PICK_SEND_HEIGHT);
            }
            if let Some(tiles) = row["quick"].as_array() {
                let inner = width - m.chrome();
                return Ok(quick_row_height(tiles, inner, |label| {
                    text_width(label) * QUICK_TILE_TEXT / 12.0
                }));
            }
            let heading = row["heading"] == true;
            let accessory = if row["toggle"] == true {
                SWITCH_WIDTH + m.row_gap
            } else if !heading && (arrows || has_right_mark(row)) {
                m.icon + m.row_gap
            } else {
                0.0
            };
            let icon = if row["icon"].is_string() || row["iconPath"].is_string() {
                m.icon + m.row_gap
            } else if row["dot"].is_string() {
                6.0 + m.row_gap
            } else if row["pick"] == true {
                PICK_BOX + m.row_gap
            } else {
                0.0
            };
            let detail = resting_key(row, letters.letter(index, None))
                .map_or(0.0, |key| text_width(&key) + KEY_GAP + m.row_gap)
                + row_value(row).map_or(0.0, |value| text_width(value) + m.row_gap);
            let content_width =
                (width - m.chrome() - m.row_x * 2.0 - accessory - icon - detail).max(1.0) * scale;
            // A greyed row's line is how to turn it on, so it is read whole (chat core's
            // `unavailable_modes`).
            // A switch row's line says what the switch is waiting on, so it is read whole too.
            // A `wrap` row's line explains what the row does (the Inbox header's Clear Inbox), so
            // it is read whole too.
            let wraps =
                heading || row["disabled"] == true || row["toggle"] == true || row["wrap"] == true;
            let description_height = if row["description"].is_string() && !wraps {
                // A row's subtitle is one truncated 16px line under a 2px gap (`render.rs`). Its
                // shaped text is one wrapped line whose height counts every wrap, so a subtitle
                // longer than the row (the Skills list's) measured several lines too tall.
                16.0 + 2.0
            } else if let Some(description) = row["description"].as_str() {
                let run = TextRun {
                    len: description.len(),
                    font: font.clone(),
                    ..Default::default()
                };
                let lines = text_system.shape_text(
                    description.to_owned().into(),
                    px(if heading { 11.0 } else { 12.0 } * scale),
                    &[run],
                    Some(px(content_width)),
                    None,
                )?;
                lines
                    .iter()
                    // A row's subtitle is one truncated line (`render.rs`); only a heading wraps.
                    .take(if wraps { usize::MAX } else { 1 })
                    .map(|line| f32::from(line.size(px(16.0 * scale)).height) / scale)
                    .sum::<f32>()
                    + 2.0
            } else {
                0.0
            };
            // An answer's name is read whole too, on more lines when it is long.
            let label_height = if row["answer"] == true {
                let star = if starred(row) { STAR_ROOM } else { 0.0 };
                let info = if row["info"].is_string() {
                    super::render::INFO_ICON + 4.0 + m.row_gap
                } else {
                    0.0
                };
                wrapped_height(
                    row["label"].as_str().unwrap_or_default(),
                    m.text,
                    m.line,
                    content_width / scale - star - info,
                    appearance,
                    cx,
                )?
                .max(m.line)
            } else {
                m.line
            };
            Ok(if heading {
                (m.line + 6.0 + description_height).max(m.heading_min)
            } else {
                label_height + m.row_y * 2.0 + description_height
            })
        })
        .collect()
}

/// The narrowest a quick row's tile may get, before the zoom: its padding plus the longest word of
/// any tile label at the tile's text size, so a label wraps only between words ("Files & Links")
/// and never mid-word ("Ren ame") when the font is wider than the one the fixed floor assumed (the
/// web build's).
pub(super) fn quick_tile_min_width(rows: &[Value], appearance: &ChatAppearance, cx: &App) -> f32 {
    let scale = appearance.scale;
    let text_system = WindowTextSystem::new(cx.text_system().clone());
    let font = gpui::font(appearance.font.clone());
    let longest_word = rows
        .iter()
        .flat_map(|row| match row["quick"].as_array() {
            Some(tiles) => tiles.iter().collect::<Vec<_>>(),
            // A tile an earlier fit moved out of its row counts too, so a refit can put it back.
            None if ghostex_gx_core::quick_tiles::is_quick_overflow(row) => vec![row],
            None => Vec::new(),
        })
        .filter_map(|tile| tile["label"].as_str())
        .flat_map(str::split_whitespace)
        .map(|word| {
            let run = TextRun {
                len: word.len(),
                font: font.clone(),
                ..Default::default()
            };
            f32::from(
                text_system
                    .shape_line(
                        word.to_owned().into(),
                        px(QUICK_TILE_TEXT * scale),
                        &[run],
                        None,
                    )
                    .width,
            ) / scale
        })
        .fold(0.0_f32, f32::max);
    // The tile's 4px side padding, plus a pixel so a word exactly as wide as the room still fits.
    (longest_word + 8.0 + 1.0).ceil()
}

/// A session menu's quick row (gx-core sidebar_menu/layout.rs): tiles side by side, an icon over a
/// label of up to two lines.
pub(super) const QUICK_TILE_GAP: f32 = ghostex_gx_core::quick_tiles::QUICK_TILE_GAP;
pub(super) const QUICK_TILE_TEXT: f32 = 11.0;
const QUICK_TILE_HEIGHT: f32 = 54.0;
const QUICK_TILE_LINE: f32 = 14.0;
const QUICK_TILE_ROW_BOTTOM: f32 = 4.0;

/// One line of labels, or two when any label is wider than its tile ("Files & Links").
pub(super) fn quick_row_height(
    tiles: &[Value],
    inner_width: f32,
    label_width: impl Fn(&str) -> f32,
) -> f32 {
    let count = tiles.len().max(1) as f32;
    let tile = (inner_width - QUICK_TILE_GAP * (count - 1.0)) / count - 8.0;
    let two_lines = tiles
        .iter()
        .any(|tile_row| label_width(tile_row["label"].as_str().unwrap_or_default()) > tile);
    QUICK_TILE_HEIGHT + QUICK_TILE_ROW_BOTTOM + if two_lines { QUICK_TILE_LINE } else { 0.0 }
}
