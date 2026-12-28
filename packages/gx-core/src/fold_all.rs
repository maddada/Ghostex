//! One press that folds every section of a list, or opens them again: the sidebar's Collapse All
//! and Expand Previous over its projects (`sidebar_ui/store.rs`), and the same button on the Inbox
//! page over its sections (apps/desktop/src/app/native_inbox/folds.rs).

use std::collections::BTreeSet;

use crate::sidebar_menu::{COLLAPSE_ALL_ICON, EXPAND_ALL_ICON};

/// What the next press does, by whether any section is open: its name and its icon.
pub fn fold_all_look(any_open: bool) -> (&'static str, &'static str) {
    if any_open {
        ("Collapse All", COLLAPSE_ALL_ICON)
    } else {
        ("Expand Previous", EXPAND_ALL_ICON)
    }
}

/// Folds every one of `sections` when any is open, and notes in `previous` which were. With all of
/// them folded, opens those again, or every section when none of them is listed any more. Returns
/// whether anything moved.
pub fn toggle_fold_all(
    folded: &mut BTreeSet<String>,
    sections: Vec<String>,
    previous: &mut Vec<String>,
) -> bool {
    let open: Vec<String> = (sections.iter())
        .filter(|section| !folded.contains(*section))
        .cloned()
        .collect();
    let before = folded.len();
    if open.is_empty() {
        let back = if previous.iter().any(|section| sections.contains(section)) {
            &*previous
        } else {
            &sections
        };
        for section in back {
            folded.remove(section);
        }
    } else {
        folded.extend(sections);
        *previous = open;
    }
    folded.len() != before
}
