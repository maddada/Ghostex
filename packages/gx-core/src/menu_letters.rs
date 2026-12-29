//! The letter of a menu's common actions, shown at the right of their rows, and which row a pressed letter runs.
//!
//! CDXC:ContextMenus 2026-12-24 DECISION:
//! User: "yo i dont get why we show s here, pressing s also does nothing. we need to show letters for the common ones when i right click and see context menu we show letters underlined in the context menu and pressing that key does the action basically like slack has, so we don't need to use mouse pointer to pick". So every right-click and ⋯ menu gives its common actions one letter each, and that key, while the menu is open, does what a click on the row does: it opens a submenu, and a row that asks "Are you sure?" still asks. A rare action has no letter. The greyed S at the right of the Inbox's Snooze was the Inbox list's own hotkey, which an open menu never received; it is gone.
//! User, of the underlined letters and a picture of Slack's menu: "I prefer how these guys do it honestly", and of the mockup: "if we have arrow for sub menu then all the hotkeys need to shift so they all align on the right there". So the letter stands at the right of the row in gray instead of underlined in its label, a row with a hotkey of its own shows only that, and a menu with an arrow in any row keeps the arrow's column in every row.
//! SEE-ALSO: the menus that draw and read these letters: apps/desktop/src/app/helpers/menu_letters.rs
//! (drawing), native_sidebar/menus.rs, native_chat/option_menu/render.rs, context_menu.rs,
//! native_chat/coordinator_board/ and window/visual_page_modal/more_menu_panel.rs.

use serde_json::Value;

/// The common actions, by their English label (lower case, without a closing "…"), with the letters
/// each may take in the order it prefers them. The first letter is the action's own and is the same
/// in every menu; the others are for a menu where an action further up this list already has it, so
/// the list's order says who keeps a letter two actions want. Every letter is one of the label's.
const COMMON_ACTIONS: &[(&[&str], &str)] = &[
    // What the user named, and what every list of things to handle has.
    (&["snooze", "unsnooze"], "s"),
    (&["dismiss", "dismiss the decision"], "d"),
    (&["seen"], "e"),
    (&["archive"], "v"),
    (&["done", "mark done", "mark thread done"], "dn"),
    (&["mark answered"], "a"),
    // Never in one menu with Mark answered: Review's and Pings' own.
    (&["approve"], "a"),
    (&["mark unread", "mark as unread"], "u"),
    (&["mark read", "mark as read"], "r"),
    // The clipboard and text.
    (
        &[
            "copy",
            "copy message",
            "copy image",
            "copy full path",
            "copy url",
            "copy link address",
            "copy address",
            "copy command",
        ],
        "c",
    ),
    (&["copy path", "copy relative path"], "cpa"),
    (&["copy as markdown"], "m"),
    (&["copy reference"], "y"),
    (&["paste"], "p"),
    (&["cut"], "t"),
    (&["select all"], "a"),
    (&["undo"], "u"),
    (&["redo"], "r"),
    // Names, places and marks.
    // Edit Project keeps the letter it had as Rename Project; E is Sleep's in the same menu.
    (
        &["rename", "rename group", "rename worktree", "edit project"],
        "r",
    ),
    (&["pin", "pin tab", "pin selected", "pin sessions"], "p"),
    (
        &["unpin", "unpin tab", "unpin selected", "unpin sessions"],
        "p",
    ),
    (&["pin to header", "unpin from header"], "p"),
    (&["pin to rail", "unpin from rail"], "p"),
    (&["tag as", "tags", "tag selected as", "tag sessions"], "t"),
    (&["star page", "unstar page"], "t"),
    (&["note"], "n"),
    (&["move to group"], "g"),
    (&["hide", "unhide", "hide group", "unhide group"], "h"),
    // Sessions, projects and tabs.
    (
        &[
            "sleep",
            "sleep inactive",
            "sleep selected",
            "sleep sessions",
            "sleep all",
            "sleep browser",
        ],
        "e",
    ),
    (&["wake", "wake selected", "wake sessions"], "w"),
    (
        &[
            "close",
            "close tab",
            "close pane",
            "close project",
            "close selected",
        ],
        "l",
    ),
    (&["close others"], "t"),
    (&["close all"], "a"),
    (&["close inactive"], "v"),
    (&["fork", "fork from here"], "f"),
    (&["park", "unpark", "park selected", "unpark selected"], "k"),
    (
        &["delayed send", "edit delayed send", "disable delayed send"],
        "y",
    ),
    (&["switch account"], "a"),
    (&["export"], "x"),
    (&["files & links"], "i"),
    (&["bring back", "bring back to parent"], "b"),
    (&["view"], "v"),
    (&["add worktree"], "w"),
    (&["add project"], "a"),
    (&["new chat"], "n"),
    (&["reload"], "r"),
    (&["pop out"], "o"),
    (&["back"], "b"),
    (&["forward"], "f"),
    // Chat messages and pages.
    (&["reply"], "r"),
    (&["reply by annotating"], "a"),
    (&["edit", "edit message"], "e"),
    (&["rewind to here"], "w"),
    (&["jump to message"], "j"),
    (&["put back in the chat box"], "p"),
    (&["save to markdown", "save image"], "s"),
    (&["mark up"], "m"),
    (&["reference in chat", "reference in session"], "i"),
    (&["show in chat", "add to chat"], "h"),
    (&["ask for changes", "ask the agent"], "k"),
    (&["export page"], "e"),
    (&["find in page"], "f"),
    (&["share link"], "l"),
    (&["take back answer", "put answer back"], "b"),
    (&["reset zoom"], "r"),
    // The header's ⋯ menu.
    (&["work"], "w"),
    (&["session details"], "d"),
    (&["share"], "s"),
    (&["popout"], "po"),
    (&["add to favorites", "remove from favorites"], "fv"),
    (&["start"], "t"),
    (&["voice call"], "v"),
    (&["bottom panel"], "b"),
    (&["side panel"], "i"),
    // Opening things.
    (
        &[
            "open",
            "open link",
            "open thread",
            "open approval",
            "open folder",
            "open with",
            "open image location",
            "open in browser",
            "open in default browser",
            "open in external browser",
            "open link in default browser",
        ],
        "o",
    ),
    (&["open externally"], "x"),
    (&["open in side panel", "open in embedded browser"], "pd"),
    (&["open in"], "i"),
    (&["reopen", "reopen thread"], "o"),
    // Files.
    (&["new file here"], "n"),
    (&["new folder here"], "f"),
    (&["duplicate"], "u"),
    // A delete keeps the confirmation it has; D is Dismiss's and Done's first.
    (
        &[
            "delete",
            "delete message",
            "delete group",
            "delete worktree",
        ],
        "dl",
    ),
    // Git.
    (&["commit"], "c"),
    (&["push"], "p"),
    (&["pull"], "l"),
    (&["commit & push"], "m"),
    (&["create pr", "view pr", "create mr", "view mr"], "r"),
    (&["sync with main"], "s"),
    // Snooze's lengths.
    (&["1 hour"], "h"),
    (&["1 day"], "d"),
    (&["indefinite"], "i"),
    (&["custom"], "c"),
    (&["tomorrow"], "t"),
    (&["next week"], "n"),
    (&["pick a date"], "p"),
    // Last, so an action always wins a letter over the row that only opens further rows.
    (&["more"], "m"),
];

/// A menu row's label: the English words that say which action it is, and the words the menu draws
/// (translated), which hold the letter.
#[derive(Clone, Copy, Debug)]
pub struct MenuLabel<'a> {
    pub english: &'a str,
    pub drawn: &'a str,
}

impl<'a> MenuLabel<'a> {
    /// A label drawn in the words it was written in.
    pub fn english(label: &'a str) -> Self {
        Self {
            english: label,
            drawn: label,
        }
    }
}

/// The letter of one row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MenuLetter {
    /// Lower case, `a` to `z`.
    pub letter: char,
}

/// The letter each of a menu's rows gets, `None` for one that has none: a rare action, and the
/// entries that are no action (`None` in `labels`). No two rows share a letter.
pub fn menu_letters(labels: &[Option<MenuLabel<'_>>]) -> Vec<Option<MenuLetter>> {
    letters_beside(labels, vec![None; labels.len()])
}

/// The same for a menu where some rows have a letter of their own already (`letters`), which they
/// keep and no other row gets.
fn letters_beside(
    labels: &[Option<MenuLabel<'_>>],
    mut letters: Vec<Option<MenuLetter>>,
) -> Vec<Option<MenuLetter>> {
    let mut rows: Vec<(usize, usize, MenuLabel<'_>)> = labels
        .iter()
        .enumerate()
        .filter(|(row, _)| letters[*row].is_none())
        .filter_map(|(row, label)| {
            let label = (*label)?;
            Some((common_action(label.english)?, row, label))
        })
        .collect();
    rows.sort_by_key(|(action, row, _)| (*action, *row));
    let mut taken: Vec<char> = letters.iter().flatten().map(|own| own.letter).collect();
    for (action, row, label) in rows {
        // A translated label may hold none of the action's letters; it takes one of its own then.
        let own = (label.drawn != label.english)
            .then(|| label.drawn.chars())
            .into_iter()
            .flatten()
            .map(|letter| letter.to_ascii_lowercase())
            .filter(char::is_ascii_lowercase);
        letters[row] = COMMON_ACTIONS[action]
            .1
            .chars()
            .chain(own)
            .filter(|letter| !taken.contains(letter))
            .find(|letter| label.drawn.to_ascii_lowercase().contains(*letter))
            .map(|letter| MenuLetter { letter });
        taken.extend(letters[row].map(|letter: MenuLetter| letter.letter));
    }
    letters
}

/// The letter a key press picks a row with, `None` for any other key.
pub fn pressed_letter(key: &str) -> Option<char> {
    let mut chars = key.chars();
    let letter = chars.next()?.to_ascii_lowercase();
    (chars.next().is_none() && letter.is_ascii_lowercase()).then_some(letter)
}

fn common_action(english: &str) -> Option<usize> {
    let label = english
        .trim()
        .trim_end_matches(['…', '.'])
        .trim_end()
        .to_lowercase();
    // Copy Path keeps its letter where it names the other computer.
    let label = if label.starts_with(crate::copy_path::COPY_PATH_ON) {
        "copy path".to_string()
    } else {
        label
    };
    COMMON_ACTIONS
        .iter()
        .position(|(labels, _)| labels.contains(&label.as_str()))
}

/// The letters of a menu whose rows are JSON (the sidebar's and the chat's menus), a quick row's
/// tiles included.
#[derive(Clone, Debug, Default)]
pub struct MenuRowLetters {
    rows: Vec<RowLetter>,
}

#[derive(Clone, Copy, Debug)]
struct RowLetter {
    row: usize,
    tile: Option<usize>,
    letter: MenuLetter,
    disabled: bool,
}

impl MenuRowLetters {
    /// The letters of `rows`, whose labels the menu draws as `drawn` turns them (its translation).
    pub fn new(rows: &[Value], drawn: impl Fn(&str) -> String) -> Self {
        let mut entries: Vec<(usize, Option<usize>, &Value)> = Vec::new();
        for (index, row) in rows.iter().enumerate() {
            // A pick-several box is an agent's own words, not an action.
            if row["separator"] == true || row["heading"] == true || row["pick"] == true {
                continue;
            }
            match row["quick"].as_array() {
                Some(tiles) => entries.extend(
                    tiles
                        .iter()
                        .enumerate()
                        .map(|(tile, button)| (index, Some(tile), button)),
                ),
                None => entries.push((index, None, row)),
            }
        }
        let words: Vec<Option<(&str, String)>> = entries
            .iter()
            .map(|(_, _, entry)| entry["label"].as_str().map(|label| (label, drawn(label))))
            .collect();
        let labels: Vec<Option<MenuLabel<'_>>> = words
            .iter()
            .map(|words| {
                words
                    .as_ref()
                    .map(|(english, drawn)| MenuLabel { english, drawn })
            })
            .collect();
        // A row that names its letter itself (sidebar_menu `MenuItem::letter`).
        let own = entries
            .iter()
            .map(|(_, _, entry)| {
                let letter = entry["letter"].as_str().and_then(pressed_letter)?;
                Some(MenuLetter { letter })
            })
            .collect();
        Self {
            rows: entries
                .iter()
                .zip(letters_beside(&labels, own))
                .filter_map(|((row, tile, entry), letter)| {
                    Some(RowLetter {
                        row: *row,
                        tile: *tile,
                        letter: letter?,
                        disabled: entry["disabled"] == true,
                    })
                })
                .collect(),
        }
    }

    /// The letter shown in a row (`tile` for a button of a quick row). A row that can't be
    /// picked now shows none, and keeps its letter from the others, which don't move when it can.
    pub fn letter(&self, row: usize, tile: Option<usize>) -> Option<MenuLetter> {
        self.rows
            .iter()
            .find(|entry| entry.row == row && entry.tile == tile && !entry.disabled)
            .map(|entry| entry.letter)
    }

    /// The row, and the button of a quick row, that `letter` picks.
    pub fn picks(&self, letter: char) -> Option<(usize, Option<usize>)> {
        self.rows
            .iter()
            .find(|entry| entry.letter.letter == letter && !entry.disabled)
            .map(|entry| (entry.row, entry.tile))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// The labels with their letter in brackets, where it is in the label.
    fn marked(labels: &[&str]) -> Vec<String> {
        let rows: Vec<_> = labels
            .iter()
            .map(|label| Some(MenuLabel::english(label)))
            .collect();
        labels
            .iter()
            .zip(menu_letters(&rows))
            .map(|(label, letter)| match letter {
                Some(letter) => {
                    let range = letter_at(label, letter.letter);
                    format!(
                        "{}[{}]{}",
                        &label[..range.start],
                        &label[range.clone()],
                        &label[range.end..]
                    )
                }
                None => label.to_string(),
            })
            .collect()
    }

    /// Where `letter` is in `label`: at the start of a word if any word starts with it.
    fn letter_at(label: &str, letter: char) -> std::ops::Range<usize> {
        let label = label.to_ascii_lowercase();
        let at = if label.starts_with(letter) {
            Some(0)
        } else {
            label.find(&format!(" {letter}")).map(|at| at + 1)
        };
        let at = at
            .or_else(|| label.find(letter))
            .expect("the label holds its letter");
        at..at + 1
    }

    /// Fails when two of a menu's rows share a letter, or one of `labels` has none.
    fn all_have_their_own(labels: &[&str]) {
        let rows: Vec<_> = labels
            .iter()
            .map(|label| Some(MenuLabel::english(label)))
            .collect();
        let mut seen = std::collections::HashMap::new();
        for (label, letter) in labels.iter().zip(menu_letters(&rows)) {
            let letter = letter.unwrap_or_else(|| panic!("{label} has no letter"));
            if let Some(other) = seen.insert(letter.letter, label) {
                panic!("{label} and {other} share {}", letter.letter);
            }
        }
    }

    #[test]
    fn every_action_lists_letters_of_its_own_label_once() {
        let mut seen = std::collections::HashSet::new();
        for (labels, letters) in COMMON_ACTIONS {
            for label in *labels {
                assert!(seen.insert(*label), "{label} is listed twice");
                for letter in letters.chars() {
                    assert!(
                        label.to_ascii_lowercase().contains(letter),
                        "{label} has no {letter}"
                    );
                }
            }
        }
    }

    #[test]
    fn an_inbox_row_has_a_letter_on_every_action() {
        assert_eq!(
            marked(&[
                "Reply…",
                "Ask for changes…",
                "Mark answered",
                "Snooze",
                "Dismiss",
                "Copy command",
                "Show in chat",
                "Copy reference",
            ]),
            [
                "[R]eply…",
                "As[k] for changes…",
                "Mark [a]nswered",
                "[S]nooze",
                "[D]ismiss",
                "[C]opy command",
                "S[h]ow in chat",
                "Cop[y] reference",
            ]
        );
    }

    #[test]
    fn the_everyday_menus_have_no_clash() {
        // A session's menu.
        all_have_their_own(&[
            "Rename",
            "Pin",
            "Copy",
            "Tag As",
            "Sleep",
            "Snooze",
            "Mark Unread",
            "Fork",
            "Park",
            "Note",
            "Delayed Send",
            "Mark Thread Done",
            "Switch Account",
            "Export",
            "Files & Links",
            "Move to Group",
            "View",
            "Bring Back to Parent",
            "Close",
            "More",
        ]);
        // A project's.
        all_have_their_own(&[
            "Edit Project",
            "Add Worktree",
            "Copy Path",
            "Open Folder",
            "Open in",
            "Hide",
            "Sleep Inactive",
            "Close Inactive",
            "Close Project",
            "Delete Worktree",
        ]);
        // A chat message's.
        all_have_their_own(&[
            "Copy message",
            "Copy reference",
            "Reference in chat",
            "Reply",
            "Reply by Annotating",
            "Edit message",
            "Fork from here",
            "Rewind to here",
            "Save to Markdown",
            "Delete message",
        ]);
        // A tab's.
        all_have_their_own(&[
            "Pin Tab",
            "Pop Out",
            "Reload",
            "Sleep",
            "Wake",
            "Close Others",
            "Close All",
            "Close Tab",
        ]);
        // A file's.
        all_have_their_own(&[
            "Open With",
            "Open Externally",
            "Reference in Session",
            "Copy Full Path",
            "Copy Relative Path",
            "New File Here",
            "New Folder Here",
            "Duplicate",
            "Rename",
            "Delete",
        ]);
        // The header's ⋯ menu and its Git menu.
        all_have_their_own(&[
            "Work",
            "Session Details",
            "Share",
            "Popout",
            "Start",
            "Open",
            "Commit",
            "Voice Call",
            "Bottom panel",
            "Side panel",
        ]);
        all_have_their_own(&["Commit", "Push", "Pull", "Sync with main"]);
        // Snooze's submenu.
        all_have_their_own(&["1 hour", "1 day", "Indefinite", "Custom…"]);
    }

    #[test]
    fn a_letter_two_actions_want_goes_to_the_one_listed_first() {
        assert_eq!(
            marked(&["Delete", "Dismiss"]),
            ["De[l]ete", "[D]ismiss"],
            "the order in the menu does not matter"
        );
        // Nothing left: the action goes without, rather than share.
        assert_eq!(marked(&["Sleep", "Edit"]), ["Sl[e]ep", "Edit"]);
        // The same action twice in one menu.
        assert_eq!(marked(&["Copy", "Copy"]), ["[C]opy", "Copy"]);
    }

    #[test]
    fn a_rare_action_has_no_letter() {
        assert_eq!(marked(&["Kill Session"]), ["Kill Session"]);
        assert_eq!(menu_letters(&[None]), [None]);
    }

    #[test]
    fn the_letter_is_one_of_the_translated_label() {
        let letters = menu_letters(&[
            Some(MenuLabel {
                english: "Rename",
                drawn: "Umbenennen",
            }),
            Some(MenuLabel {
                english: "Close",
                drawn: "Schließen",
            }),
            Some(MenuLabel {
                english: "Snooze",
                drawn: "Отложить",
            }),
        ]);
        // No R in it: the first letter it has that nothing took.
        assert_eq!(letters[0], Some(MenuLetter { letter: 'u' }));
        assert_eq!(letters[1], Some(MenuLetter { letter: 'l' }));
        assert_eq!(letters[2], None);
    }

    #[test]
    fn only_a_plain_letter_key_picks() {
        assert_eq!(pressed_letter("s"), Some('s'));
        assert_eq!(pressed_letter("S"), Some('s'));
        for key in ["1", "enter", "f1", "", "ß", "/"] {
            assert_eq!(pressed_letter(key), None, "{key}");
        }
    }

    #[test]
    fn a_row_keeps_the_letter_it_names() {
        let rows = [
            json!({"label": "Copy"}),
            json!({"label": "Antigravity Session ID", "letter": "c"}),
            json!({"label": "Ghostex Details", "letter": "d", "disabled": true}),
            json!({"label": "Dismiss"}),
        ];
        let letters = MenuRowLetters::new(&rows, str::to_string);
        assert_eq!(letters.picks('c'), Some((1, None)));
        assert_eq!(letters.letter(0, None), None, "C is taken");
        assert_eq!(letters.picks('d'), None, "nobody else gets a dead letter");
    }

    #[test]
    fn a_menus_rows_and_tiles_are_picked_by_their_letter() {
        let rows = [
            json!({"quick": [{"label": "Rename"}, {"label": "Pin", "disabled": true}]}),
            json!({"separator": true}),
            json!({"label": "Copy", "heading": true}),
            json!({"label": "Copy", "children": []}),
            json!({"label": "Push"}),
            json!({"label": "Snooze", "pick": true}),
        ];
        let letters = MenuRowLetters::new(&rows, str::to_string);
        assert_eq!(letters.picks('r'), Some((0, Some(0))));
        assert_eq!(letters.picks('c'), Some((3, None)));
        assert_eq!(letters.letter(3, None).map(|c| c.letter), Some('c'));
        assert_eq!(letters.letter(2, None), None, "a heading");
        assert_eq!(letters.picks('s'), None, "an agent's own answer");
        // Neither shown nor picked while the row is disabled, and nobody else gets it.
        assert_eq!(letters.letter(0, Some(1)), None);
        assert_eq!(letters.picks('p'), None);
    }
}
