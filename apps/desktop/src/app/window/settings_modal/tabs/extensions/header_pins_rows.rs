//! Which of the controls at the top of a chat are pinned there, on the tab that Customize in its
//! three dots opens (Settings > Extensions > Panels & menus).

use ghostex_settings_catalog::built_in_extensions::{ACTIONS, OPEN_IN, VOICE_AGENT, enabled};
use ghostex_settings_catalog::header_pins::{
    HEADER_PINS, HEADER_PINS_KEY, header_pinned, with_header_pin,
};
use gpui::{AnyElement, Context, IntoElement as _};

use super::super::super::fields::{RowSpec, settings_section, toggle_field_with};
use super::super::super::palette::SettingsPalette;
use super::ExtensionsTab;
use super::cards::card_group_about;

/// As the header's own menu calls them (`HeaderSlot::label`).
fn label(pin: &str) -> &'static str {
    match pin {
        "voice" => "Voice Call",
        "start" => "Start",
        "open" => "Open",
        "commit" => "Commit",
        "sessionDetails" => "Session Details",
        "share" => "Share",
        "popout" => "Popout",
        "newPane" => "New pane",
        "bottomPanel" => "Bottom panel",
        _ => "Side panel",
    }
}

impl ExtensionsTab {
    /// None in the browser, whose header has no pins.
    pub(super) fn header_pins_group(
        &self,
        p: &SettingsPalette,
        first: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if cfg!(ghostex_web) {
            return None;
        }
        let store = self.store.read(cx);
        // Share is there before Collab is, until "Don't show Share" is picked in it.
        let share = store.collab_installed() || store.collab_component()["shareHidden"] == false;
        let values = store.values();
        let settings = values.map();
        // One whose feature is off is nowhere, so it has no row.
        let there = |pin: &str| match pin {
            "voice" => enabled(settings, VOICE_AGENT),
            "start" => enabled(settings, ACTIONS),
            "open" => enabled(settings, OPEN_IN),
            "commit" => enabled(settings, "gitActions"),
            "share" => share,
            "newPane" => enabled(settings, "islands"),
            _ => true,
        };
        let pins = HEADER_PINS.into_iter().filter(|(pin, _)| there(pin));
        let rows = pins.map(|(pin, _)| {
            let row = match pin {
                "sessionDetails" => {
                    RowSpec::new(label(pin)).subtitle("The ring with how full the context is.")
                }
                "newPane" => RowSpec::new(label(pin)).subtitle("Only in Ghostex Flow."),
                "bottomPanel" | "sidePanel" if enabled(settings, "islands") => {
                    RowSpec::new(label(pin)).subtitle("Only in Classic.")
                }
                _ => RowSpec::new(label(pin)),
            };
            toggle_field_with(
                p,
                pin,
                row,
                header_pinned(settings, pin),
                None,
                move |page: &mut Self, pinned, _, cx| {
                    page.store.update(cx, |store, cx| {
                        let pins = with_header_pin(store.settings(), pin, pinned);
                        store.update_setting(HEADER_PINS_KEY, pins, cx);
                    });
                },
                cx,
            )
        });
        let about = "What you turn off here moves to the three dots.";
        let rows = settings_section(p, "", None, None, rows.collect())?;
        let title = "Pinned at the top of a chat";
        Some(card_group_about(
            p,
            title,
            about,
            first,
            rows.into_any_element(),
        ))
    }
}
