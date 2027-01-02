//! The words of every Copy Path: the menu row, the button and the notice after copying.
//!
//! CDXC:RemoteMachines 2026-12-28 DECISION:
//! User: "when i copy path, say copy path on m7-arch so i know it's not path on my current machine". Every place that copies the path of a file or folder on another computer says that computer's name, as its sidebar tab shows it, on the row, on the button and in the notice after copying. A path of the computer the app runs on stays "Copy Path". What is copied is the plain path.

use ghostex_i18n::{tr, tr_args};

/// The start of the English row and button, by which a menu knows its Copy Path row
/// (`menu_letters.rs`).
pub(crate) const COPY_PATH_ON: &str = "copy path on ";

fn named(computer: Option<&str>) -> Option<&str> {
    computer.map(str::trim).filter(|name| !name.is_empty())
}

/// A menu row's label. `computer` is the other computer the file is on, `None` for this one. The
/// plain label is English, as every menu row is until it is drawn.
pub fn copy_path_row(computer: Option<&str>) -> String {
    match named(computer) {
        Some(computer) => tr_args("Copy Path on {computer}", &[("computer", computer)]),
        None => "Copy Path".to_string(),
    }
}

/// The same for a button, in the current language.
pub fn copy_path_button(computer: Option<&str>) -> String {
    match named(computer) {
        Some(computer) => tr_args("Copy path on {computer}", &[("computer", computer)]),
        None => tr("Copy path").to_string(),
    }
}

/// The notice after copying a path of another computer; `None` for this one, whose copies say
/// only that they landed.
pub fn copied_path_notice(computer: Option<&str>) -> Option<String> {
    named(computer).map(|computer| tr_args("Copied path on {computer}", &[("computer", computer)]))
}
