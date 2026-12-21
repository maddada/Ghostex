//! Close buttons is found by Settings search at every Experience level, on macOS only
//! (CDXC:Settings 2026-12-22 in power_user_flags.rs).
use ghostex_settings_catalog::power_user_flags::{found_by_search, hidden_keys, page_shown};
use ghostex_settings_catalog::{availability, Platform};

const KEY: &str = "closeButtonsOnRight";

/// A fresh profile on Regular: the page's flags are hidden, and only a search shows this row.
#[test]
fn regular_hides_the_page_and_search_still_finds_the_row() {
    let read = |_: &str| None;
    let unchanged = |_: &str| false;
    assert!(!page_shown(
        "windowLayout",
        false,
        Platform::MacOs,
        &unchanged,
        &read
    ));
    let hidden = hidden_keys(false, Platform::MacOs, &unchanged, &read);
    assert!(hidden.contains(&KEY));
    assert!(found_by_search(KEY));
    assert!(!found_by_search("commandsPanelSide"));
}

/// Changing the row, or picking Advanced, lists the page without a search.
#[test]
fn a_changed_row_or_advanced_shows_the_page() {
    let read = |_: &str| None;
    let changed = |key: &str| key == KEY;
    assert!(page_shown(
        "windowLayout",
        false,
        Platform::MacOs,
        &changed,
        &read
    ));
    assert!(page_shown(
        "windowLayout",
        true,
        Platform::MacOs,
        &|_| false,
        &read
    ));
    assert!(!page_shown(
        "windowLayout",
        false,
        Platform::Linux,
        &changed,
        &read
    ));
}

#[test]
fn only_macos_has_the_row() {
    assert!(!availability::row_hidden(Platform::MacOs, KEY, |_| None));
    assert!(availability::row_hidden(Platform::Windows, KEY, |_| None));
    assert!(availability::row_hidden(Platform::Linux, KEY, |_| None));
}
