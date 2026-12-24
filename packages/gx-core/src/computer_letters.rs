//! The letters a computer's icon carries: up to two characters drawn over the icon, like the letters on an account's logo.
//!
//! CDXC:RemoteMachines 2026-12-24 DECISION:
//! User: "i now have 2 mac machines (14 and 16) wish we can add 2 characters to indicate each one like we do for accounts (exactly same look as that but for machine icons this time)". A computer's letters are set beside its icon in Settings > Devices (desktop and phone), are empty until the user sets them, and show wherever its icon shows. They belong to the computer and are kept by its gxserver (`/api/setComputerLetters`, server/src/computer_icon.rs), so every device shows the same ones. When two computers wear the same icon, Settings suggests letters made from their names and never fills them in by itself.
//! SEE-ALSO: apps/desktop/src/app/window/native_modal_kit/lettered_mark.rs (the one drawing accounts and computers share), apps/desktop/src/app/gx_store/computer_icons.rs (where the desktop reads them), apps/mobile/app (the phone's copy of [`letters_for_same_icons`]).

use std::collections::HashMap;

use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

/// How much room the letters have, in the width of one Latin letter. A wide character (an emoji, a
/// Chinese or Japanese one) takes both places, so the letters always fit on the icon.
pub const COMPUTER_LETTERS_WIDTH: usize = 2;

/// The most bytes one character may take: the longest real emoji (a flag of a region, a family)
/// fits, a letter with endless accents piled on it does not.
const CHARACTER_BYTES_MAX: usize = 40;

/// Letters as typed: without spaces and control characters, cut to what fits on the icon.
pub fn clean_computer_letters(value: &str) -> String {
    let mut letters = String::new();
    let mut width = 0;
    for character in value.graphemes(true) {
        let character_width = character.width();
        // A character that draws nothing (a space, a control or joining character) is left out.
        if character_width == 0
            || character.len() > CHARACTER_BYTES_MAX
            || character
                .chars()
                .any(|ch| ch.is_whitespace() || ch.is_control())
        {
            continue;
        }
        let character_width = character_width.min(COMPUTER_LETTERS_WIDTH);
        if width + character_width > COMPUTER_LETTERS_WIDTH {
            break;
        }
        width += character_width;
        letters.push_str(character);
    }
    letters
}

/// One computer as [`letters_for_same_icons`] reads it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ComputerLettersInput {
    pub id: String,
    pub name: String,
    /// The drawing it wears.
    pub icon: String,
    /// The letters set on it, empty when none.
    pub letters: String,
}

/// The number of one or two digits in `name` that tells it from others best: a two-digit one
/// ("MacBook Pro 14", "Mac16") before a single digit ("Mac (2)").
fn number_in(name: &str) -> Option<String> {
    let numbers: Vec<&str> = name
        .split(|ch: char| !ch.is_ascii_digit())
        .filter(|number| !number.is_empty())
        .collect();
    numbers
        .iter()
        .rfind(|number| number.len() == 2)
        .or_else(|| numbers.iter().rfind(|number| number.len() == 1))
        .map(|number| number.to_string())
}

/// Letters to suggest, by computer id, for every computer without letters that wears the same icon
/// as another one: the number in its name, else letters of its name, never ones another computer
/// with that icon has or is suggested.
pub fn letters_for_same_icons(computers: &[ComputerLettersInput]) -> HashMap<String, String> {
    let mut suggested: HashMap<String, String> = HashMap::new();
    for computer in computers {
        let mut same_icon = computers
            .iter()
            .filter(|other| other.id != computer.id && other.icon == computer.icon)
            .peekable();
        if !clean_computer_letters(&computer.letters).is_empty() || same_icon.peek().is_none() {
            continue;
        }
        let taken: Vec<String> = same_icon
            .filter_map(|other| {
                let set = clean_computer_letters(&other.letters);
                if set.is_empty() {
                    suggested.get(&other.id).cloned()
                } else {
                    Some(set)
                }
            })
            .map(|letters| letters.to_uppercase())
            .collect();
        let letters = number_in(&computer.name)
            .into_iter()
            .chain(crate::machine_short_names::candidates(&computer.name))
            .map(|letters| clean_computer_letters(&letters))
            .find(|letters| !letters.is_empty() && !taken.contains(&letters.to_uppercase()));
        if let Some(letters) = letters {
            suggested.insert(computer.id.clone(), letters);
        }
    }
    suggested
}

#[cfg(test)]
mod tests {
    use super::*;

    fn computer(id: &str, name: &str, icon: &str, letters: &str) -> ComputerLettersInput {
        ComputerLettersInput {
            id: id.into(),
            name: name.into(),
            icon: icon.into(),
            letters: letters.into(),
        }
    }

    #[test]
    fn letters_keep_two_characters_and_drop_the_rest() {
        assert_eq!(clean_computer_letters("14"), "14");
        assert_eq!(clean_computer_letters(" 1 4 6 "), "14");
        assert_eq!(clean_computer_letters("Mac"), "Ma");
        assert_eq!(clean_computer_letters("é1x"), "é1");
        assert_eq!(clean_computer_letters("e\u{301}1x"), "e\u{301}1");
        assert_eq!(clean_computer_letters("W"), "W");
        assert_eq!(clean_computer_letters(" \t\n"), "");
        assert_eq!(clean_computer_letters("\u{200d}\u{7}"), "");
    }

    #[test]
    fn an_emoji_or_a_wide_character_takes_both_places() {
        for wide in ["🚀", "漢", "한", "👩‍💻", "🇪🇬", "👍🏽", "❤️"] {
            assert_eq!(clean_computer_letters(wide), wide);
            assert_eq!(clean_computer_letters(&format!("{wide}{wide}")), wide);
            assert_eq!(clean_computer_letters(&format!("{wide}1")), wide);
            assert_eq!(clean_computer_letters(&format!("1{wide}")), "1");
        }
    }

    #[test]
    fn piled_accents_cannot_grow_the_letters_without_end() {
        let piled = format!("a{}", "\u{301}".repeat(5000));
        assert_eq!(clean_computer_letters(&format!("{piled}14")), "14");
    }

    #[test]
    fn two_macs_get_the_numbers_in_their_names() {
        let suggested = letters_for_same_icons(&[
            computer("local", "m7-arch", "arch", ""),
            computer("a", "MacBook Pro 14", "apple", ""),
            computer("b", "Mac16", "apple", ""),
        ]);
        assert_eq!(suggested.get("a").map(String::as_str), Some("14"));
        assert_eq!(suggested.get("b").map(String::as_str), Some("16"));
        assert_eq!(suggested.get("local"), None);
    }

    #[test]
    fn suggestions_differ_and_leave_set_letters_alone() {
        let suggested = letters_for_same_icons(&[
            computer("a", "MacBook Pro 14", "apple", "14"),
            computer("b", "MacBook Pro 14", "apple", ""),
            computer("c", "Mac Studio", "apple", ""),
            computer("d", "Mac Studio", "apple", ""),
        ]);
        assert_eq!(suggested.get("a"), None);
        assert_eq!(suggested.get("b").map(String::as_str), Some("MP"));
        assert_eq!(suggested.get("c").map(String::as_str), Some("MS"));
        let last = suggested.get("d").expect("a suggestion");
        assert!(!["14", "MP", "MS"].contains(&last.as_str()));
    }
}
