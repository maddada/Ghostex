//! A menu's quick row of tiles (`MenuItem::quick_row`) on a menu too narrow for all of them.
//!
//! CDXC:ContextMenus 2026-11-29 DECISION:
//! User, of the project menu's tile row cutting its 4th tile ("New Tab") off at the menu's edge:
//! "make the 4th option not cut off like this instead make it show as a regular item when
//! there's no space", for every menu with a tile row, then on the before/after page (Q240): "when
//! thinner than being able to show 3 up top then just show them as regular menu items". A menu
//! wide enough for three tiles at their normal size shows its tiles, and any tile past what fits
//! leaves the row and shows as a regular row (its own label, icon, command and hotkey) right under
//! it, above the menu's other rows. A menu too narrow for three shows no tiles at all: every one
//! is a regular row, in the same place. Never a clipped or squashed tile, and never the same
//! action as a tile and a row. The renderer knows the menu's width; it asks
//! [`quick_tiles_that_fit`] and hands the count to [`fit_quick_rows`], so every menu with a tile
//! row (the sidebar's, the chat box ⋯) moves tiles the same way.

use serde_json::Value;

/// The narrowest a tile gets, before the zoom: a short label ("Copy ID") at 11px.
pub const QUICK_TILE_MIN_WIDTH: f32 = 58.0;
/// The space between two tiles, before the zoom.
pub const QUICK_TILE_GAP: f32 = 4.0;

/// Marks a row that is a tile moved out of the quick row above it, so a later fit can put it back.
const OVERFLOW_KEY: &str = "quickOverflow";

/// The fewest tiles a menu must have room for to show a tile row at all.
pub const QUICK_ROW_MIN_ROOM: usize = 3;

/// How many tiles a quick row keeps in `inner_width` (the menu's width inside its padding and
/// border, before the zoom), each at least [`QUICK_TILE_MIN_WIDTH`] wide: none when fewer than
/// [`QUICK_ROW_MIN_ROOM`] would fit.
pub fn quick_tiles_that_fit(inner_width: f32) -> usize {
    quick_tiles_that_fit_at(inner_width, QUICK_TILE_MIN_WIDTH)
}

/// [`quick_tiles_that_fit`] with each tile at least `min_tile` wide (never under
/// [`QUICK_TILE_MIN_WIDTH`]): a renderer that measures its labels passes the width of the longest
/// word so no label breaks mid-word ("Ren ame") in a font wider than the one 58 was picked for.
pub fn quick_tiles_that_fit_at(inner_width: f32, min_tile: f32) -> usize {
    let min_tile = min_tile.max(QUICK_TILE_MIN_WIDTH);
    let room = ((inner_width + QUICK_TILE_GAP) / (min_tile + QUICK_TILE_GAP))
        .floor()
        .max(0.0) as usize;
    if room < QUICK_ROW_MIN_ROOM {
        0
    } else {
        room
    }
}

/// Whether `item` is a tile [`fit_quick_rows`] moved out of its quick row.
pub fn is_quick_overflow(item: &Value) -> bool {
    item[OVERFLOW_KEY] == true
}

/// Keeps at most `fit` tiles in each quick row of `items` and moves the rest, in order, to regular
/// rows right under it (no tile row is left when none fits). It first puts back what an earlier
/// fit moved, so it can run again whenever the width changes. Returns whether `items` changed.
pub fn fit_quick_rows(items: &mut Vec<Value>, fit: usize) -> bool {
    let mut fitted = Vec::with_capacity(items.len());
    for mut item in restore_quick_rows(items) {
        // `get_mut`, not `item["quick"]`: indexing a row that has none would add a null `quick` to
        // it, and the renderers take a row with that key for tiles (no width, skipped by the arrows).
        let Some(tiles) = item.get_mut("quick").and_then(Value::as_array_mut) else {
            fitted.push(item);
            continue;
        };
        if tiles.len() <= fit {
            fitted.push(item);
            continue;
        }
        let moved = tiles.split_off(fit);
        if !tiles.is_empty() {
            fitted.push(item);
        }
        fitted.extend(moved.into_iter().map(|mut row| {
            row[OVERFLOW_KEY] = Value::Bool(true);
            row
        }));
    }
    if fitted == *items {
        return false;
    }
    *items = fitted;
    true
}

/// `items` with the tiles an earlier fit moved back in their quick row (or a new one, when the
/// whole row had moved).
fn restore_quick_rows(items: &[Value]) -> Vec<Value> {
    let unmark = |row: &Value| {
        let mut row = row.clone();
        if let Some(object) = row.as_object_mut() {
            object.remove(OVERFLOW_KEY);
        }
        row
    };
    let mut out: Vec<Value> = Vec::with_capacity(items.len());
    let mut index = 0;
    while index < items.len() {
        let item = &items[index];
        index += 1;
        let (mut row, mut tiles) = if is_quick_overflow(item) {
            (serde_json::json!({}), vec![unmark(item)])
        } else if let Some(tiles) = item["quick"].as_array() {
            (item.clone(), tiles.clone())
        } else {
            out.push(item.clone());
            continue;
        };
        while let Some(next) = items.get(index).filter(|next| is_quick_overflow(next)) {
            tiles.push(unmark(next));
            index += 1;
        }
        row["quick"] = Value::Array(tiles);
        out.push(row);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fit_leaves_rows_without_tiles_as_they_were() {
        let mut items = vec![
            serde_json::json!({"quick": [{"label": "Rename"}, {"label": "Pin"}]}),
            serde_json::json!({"label": "Add to Favorites"}),
        ];
        assert!(!fit_quick_rows(&mut items, 3));
        assert!(items[1].get("quick").is_none());
        assert!(fit_quick_rows(&mut items, 0));
        assert_eq!(items.len(), 3);
        assert!(items.iter().all(|item| item.get("quick").is_none()));
    }
}
