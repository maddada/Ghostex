use crate::rows::{row, section, Page, Section};

/// Settings › Browser Profiles: the embedded Browser's profiles, each with its own sign-ins,
/// renamed, given an icon or deleted. Every row is a UI row with no stored value: each window keeps
/// its profiles in its own layout.
///
/// CDXC:Browser 2026-12-06 SEE-ALSO:
/// apps/desktop/src/app/window/settings_modal/tabs/browser_profiles.rs draws these rows; apps/desktop/src/app/browser_profile_settings.rs renames and deletes (the DECISION is at `BrowserProfileModel` in apps/desktop/src/app/model/browser_profiles.rs).
pub(crate) fn page() -> Page {
    Page {
        id: "browserProfiles",
        title: "Browser Profiles",
        sections: vec![profiles()],
    }
}

pub(crate) fn profiles() -> Section {
    section(
        "profiles",
        "Profiles",
        vec![
            row("browserProfilesList", "Browser profiles", "Each Browser profile keeps its own cookies, sign-ins and history, so you can be signed in to a site as two different accounts. Rename a profile or pick an icon for it; the icon shows on its pages' tabs and on the toolbar's Profile button. The toolbar's Profile menu switches a page's profile, and its Modify... row opens this page."),
            row("browserProfileDelete", "Delete a profile", "Removes a profile with its cookies, sign-ins and history. It asks first and names the projects and links still using it; their pages move to the Default profile. Default can't be deleted."),
        ],
    )
}
