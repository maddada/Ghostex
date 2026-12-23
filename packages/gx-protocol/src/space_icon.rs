//! What a Space's icon is: the kinds the Space editor's dropdown offers, and how the choice is
//! stored beside the Space's `icon` and `logo`.

use crate::SPACE_COLOR_TILE_ICON;

/// The longest stored `iconSource`; only a value nobody wrote is longer.
const MAX_ICON_SOURCE_CHARS: usize = 64;

const FIRST_PROJECT: &str = "firstProject";

/// The Space's own look, which a Space following its first project falls back to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SpaceOwnIcon {
    /// The picked glyph in the Space's colour.
    #[default]
    Icon,
    /// A plain tile of the Space's colour.
    Color,
    /// The uploaded logo.
    Logo,
}

impl SpaceOwnIcon {
    fn name(self) -> &'static str {
        match self {
            Self::Icon => "icon",
            Self::Color => "color",
            Self::Logo => "logo",
        }
    }

    fn from_name(name: &str) -> Option<Self> {
        [Self::Icon, Self::Color, Self::Logo]
            .into_iter()
            .find(|own| own.name() == name)
    }
}

/// A Space's icon choice, read from its stored `iconSource`, `icon` and `logo`.
///
/// CDXC:Spaces 2026-12-22 DECISION:
/// User: "add setting to a space as dropdown on what to use for the icon/logo of the space, one of the options is just to use the favicon of the first project in that space in terms of ordering. when this is enabled let's not show any icons for projects inside that space that has this setting enabled basically (so we don't see the same icon twice in the sidbar when going to that space". The dropdown lists every kind (Icon, Color only, Uploaded logo, First project's icon), so Color only left the icon list it joined on 2026-12-09. A first project without an icon falls back to the Space's own look, never to the next project's icon; project icons stay hidden in that Space either way.
///
/// CDXC:Spaces 2026-12-22 WHY:
/// The choice is its own optional field and never touches `icon` or `logo`, so switching back finds what the Space had, and a desktop, phone or gxserver older than it draws the Space's own icon or logo. It is stored only when `icon` and `logo` do not already say it (a logo wins over the icon, `colorTile` is Color only), so an untouched Space's document is unchanged. The grammar is `icon`, `color`, `logo`, or `firstProject` with an optional `:<own look>` for the look to fall back to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct SpaceIconChoice {
    pub own: SpaceOwnIcon,
    pub first_project: bool,
}

impl SpaceIconChoice {
    pub fn read(source: Option<&str>, icon: &str, logo: Option<&str>) -> Self {
        let source = source.unwrap_or_default();
        let (first_project, own) = match source.strip_prefix(FIRST_PROJECT) {
            Some("") => (true, None),
            Some(rest) => match rest.strip_prefix(':') {
                Some(own) => (true, SpaceOwnIcon::from_name(own)),
                None => (false, None),
            },
            None => (false, SpaceOwnIcon::from_name(source)),
        };
        let said = said_by_fields(icon, logo);
        let own = match own {
            // The logo was removed, by an older client or on another computer.
            Some(SpaceOwnIcon::Logo) if logo.is_none() => said,
            Some(SpaceOwnIcon::Icon) if icon == SPACE_COLOR_TILE_ICON => SpaceOwnIcon::Color,
            Some(own) => own,
            None => said,
        };
        Self { own, first_project }
    }

    /// Whether this version knows what a stored `iconSource` says. One it does not know is a newer
    /// version's choice, which an edit that leaves the choice alone keeps as it is.
    pub fn knows(source: &str) -> bool {
        let own = source
            .strip_prefix(FIRST_PROJECT)
            .map_or(Some(source), |rest| match rest {
                "" => None,
                rest => Some(rest.strip_prefix(':').unwrap_or_default()),
            });
        own.is_none_or(|own| SpaceOwnIcon::from_name(own).is_some())
    }

    /// The `iconSource` to store with this `icon` and `logo`; `None` when they already say it.
    pub fn stored(self, icon: &str, logo: Option<&str>) -> Option<String> {
        let own = Self::read(Some(self.own.name()), icon, logo).own;
        let own = (own != said_by_fields(icon, logo)).then(|| own.name());
        match (self.first_project, own) {
            (false, own) => own.map(str::to_string),
            (true, None) => Some(FIRST_PROJECT.to_string()),
            (true, Some(own)) => Some(format!("{FIRST_PROJECT}:{own}")),
        }
    }

    /// The Space's own look as the `icon` and `logo` a tile draws.
    pub fn own_look<'a>(self, icon: &'a str, logo: Option<&'a str>) -> (&'a str, Option<&'a str>) {
        match self.own {
            SpaceOwnIcon::Icon => (icon, None),
            SpaceOwnIcon::Color => (SPACE_COLOR_TILE_ICON, None),
            SpaceOwnIcon::Logo => (icon, logo),
        }
    }
}

/// What `icon` and `logo` say alone, which is all an older client reads.
fn said_by_fields(icon: &str, logo: Option<&str>) -> SpaceOwnIcon {
    if logo.is_some() {
        SpaceOwnIcon::Logo
    } else if icon == SPACE_COLOR_TILE_ICON {
        SpaceOwnIcon::Color
    } else {
        SpaceOwnIcon::Icon
    }
}

/// `value` as a storable `iconSource`: a short word, kept even when this version does not know it,
/// so a newer version's choice survives a write here.
pub fn space_icon_source(value: &str) -> Option<&str> {
    let value = value.trim();
    (!value.is_empty()
        && value.len() <= MAX_ICON_SOURCE_CHARS
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b':' | b'-' | b'_')))
    .then_some(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOGO: Option<&str> = Some("data:image/png;base64,iVBORw0KGgo");

    #[test]
    fn a_newer_versions_choice_is_told_apart() {
        for known in [
            "icon",
            "color",
            "logo",
            "firstProject",
            "firstProject:color",
        ] {
            assert!(SpaceIconChoice::knows(known), "{known}");
        }
        for newer in ["emoji", "firstProject:emoji", "firstProjects"] {
            assert!(!SpaceIconChoice::knows(newer), "{newer}");
        }
    }

    #[test]
    fn a_space_without_the_field_reads_as_it_always_drew() {
        let own = |icon, logo| SpaceIconChoice::read(None, icon, logo);
        assert_eq!(own("rocket", None).own, SpaceOwnIcon::Icon);
        assert_eq!(own(SPACE_COLOR_TILE_ICON, None).own, SpaceOwnIcon::Color);
        assert_eq!(own("rocket", LOGO).own, SpaceOwnIcon::Logo);
        assert!(!own("rocket", LOGO).first_project);
    }

    #[test]
    fn every_choice_reads_back_and_only_what_the_fields_do_not_say_is_stored() {
        for icon in ["rocket", SPACE_COLOR_TILE_ICON] {
            for logo in [None, LOGO] {
                for own in [SpaceOwnIcon::Icon, SpaceOwnIcon::Color, SpaceOwnIcon::Logo] {
                    // A look the Space has nothing for cannot be picked.
                    if (own == SpaceOwnIcon::Logo && logo.is_none())
                        || (own == SpaceOwnIcon::Icon && icon == SPACE_COLOR_TILE_ICON)
                    {
                        continue;
                    }
                    for first_project in [false, true] {
                        let choice = SpaceIconChoice { own, first_project };
                        let stored = choice.stored(icon, logo);
                        assert_eq!(SpaceIconChoice::read(stored.as_deref(), icon, logo), choice);
                    }
                }
            }
        }
        let plain = SpaceIconChoice::default();
        assert_eq!(plain.stored("rocket", None), None);
        assert_eq!(plain.stored("rocket", LOGO).as_deref(), Some("icon"));
    }

    #[test]
    fn leaving_first_project_finds_the_look_from_before() {
        let before = SpaceIconChoice::read(Some("icon"), "rocket", LOGO);
        let following = SpaceIconChoice {
            first_project: true,
            ..before
        };
        let stored = following.stored("rocket", LOGO);
        assert_eq!(stored.as_deref(), Some("firstProject:icon"));
        let read = SpaceIconChoice::read(stored.as_deref(), "rocket", LOGO);
        assert_eq!(read.own_look("rocket", LOGO), ("rocket", None));
    }

    #[test]
    fn a_removed_logo_falls_back_to_the_icon() {
        let read = SpaceIconChoice::read(Some("firstProject:logo"), "rocket", None);
        assert!(read.first_project);
        assert_eq!(read.own, SpaceOwnIcon::Icon);
    }

    #[test]
    fn a_newer_versions_choice_is_kept_and_draws_the_own_look() {
        assert_eq!(space_icon_source(" newKind "), Some("newKind"));
        assert_eq!(space_icon_source("two words"), None);
        assert_eq!(space_icon_source(""), None);
        assert_eq!(
            SpaceIconChoice::read(Some("firstProjectish"), "rocket", None),
            SpaceIconChoice::default()
        );
    }
}
