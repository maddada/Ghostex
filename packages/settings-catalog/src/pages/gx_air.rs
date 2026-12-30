use crate::json::opt;
use crate::rows::{row, section, Page, Section};

/// Settings > Bots mode, listed under Extensions in the secondary sidebar while Bots mode is on.
///
/// CDXC:GxAir 2026-12-30 DECISION:
/// User (Q3828): "please set a setting page for this on the 2ndary sidebar". Bots mode's own
/// settings (Big picture, Open Live pages, Archive quiet projects) move off its card in
/// Settings > Extensions onto this page under Extensions.
/// SEE-ALSO: apps/desktop/src/app/window/settings_modal/tabs/gx_air.rs (the page),
/// apps/desktop/src/app/window/settings_modal/air/general.rs (the same three rows in Bots mode's own Settings).
pub(crate) fn page() -> Page {
    Page {
        id: "gxAir",
        title: "Bots mode",
        sections: vec![display()],
    }
}

pub(crate) fn display() -> Section {
    section(
        "gxAir",
        "Bots mode",
        vec![
            row(
                "gxAirShowBig",
                "Big picture",
                "Each project has a ghost and an icon. This picks the big one, for all projects.",
            )
            .options(&[opt("Ghost", "ghost"), opt("Icon", "icon")]),
            row(
                "gxAirOpenPages",
                "Open Live pages",
                "A button at the top of a page moves it from one to the other.",
            )
            .options(&[opt("Popup", "popup"), opt("Beside the chat", "beside")]),
            row(
                "gxAirArchiveAfter",
                "Archive quiet projects",
                "How long after your last message a project goes under Archived.",
            )
            .options(&[
                opt("After 1 day", "1"),
                opt("After 3 days", "3"),
                opt("After 7 days", "7"),
                opt("After 14 days", "14"),
                opt("After 30 days", "30"),
                opt("Never", "never"),
            ]),
        ],
    )
}
