//! What an account's sidebar tile shows where its numbers go, and when it shows the reset arrow.
//!
//! CDXC:AgentProviders 2026-12-27 DECISION:
//! User, of the tiles' yellow dots and reset arrows: "They make them look very busy" and "It's not an issue if I'm not signed on all of the accounts"; then look A, "Same tiles, tidied" (Q2389), and the arrow "Only when it's useful" (Q2390). A tile wears no dot. An account signed out on some computers looks like any other, with the numbers of a computer that is signed in; one signed out everywhere says "Sign in" where its numbers go. A number at its limit looks like every other number: "if an account ran out no need to show the text for it in red, it's enough to just show 100%" (supersedes its red of 2026-12-23). The arrow shows only while a shown limit is reached or a saved reset expires within two days. An account without numbers says why: two grey bars while it is first read, "Offline" or "No usage". Supersedes the dot of 2026-11-21 on the tiles, and the arrow for every saved reset of 2026-12-12 (Q21).

use serde_json::Value;

/// One percentage on a tile.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TileNumber {
    pub(crate) text: String,
    /// The limit is reached.
    pub(crate) full: bool,
}

impl TileNumber {
    pub(super) fn new(used_percent: f64) -> Self {
        let shown = used_percent.round();
        Self {
            text: format!("{shown:.0}%"),
            full: shown >= 100.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TileWord {
    SignIn,
    Offline,
    NoUsage,
}

impl TileWord {
    pub(crate) fn label(self) -> gpui::SharedString {
        match self {
            Self::SignIn => ghostex_i18n::tr("Sign in").into(),
            Self::Offline => ghostex_i18n::tr("Offline").into(),
            Self::NoUsage => ghostex_i18n::tr("No usage").into(),
        }
    }

    /// Drawn instead of the word on a tile too narrow for it.
    pub(crate) fn icon(self) -> &'static str {
        match self {
            Self::SignIn => "titlebar/login-2.svg",
            Self::Offline => "titlebar/wifi-off.svg",
            Self::NoUsage => "titlebar/minus.svg",
        }
    }
}

/// The right side of a tile.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum TileFill {
    /// One or two limits, faded when they are an old reading.
    Numbers {
        lines: Vec<TileNumber>,
        faded: bool,
    },
    Loading,
    Word(TileWord),
}

pub(super) fn tile_fill(
    signed_out_everywhere: bool,
    lines: Vec<TileNumber>,
    unreachable: bool,
    outdated: bool,
    loading: bool,
) -> TileFill {
    if signed_out_everywhere {
        TileFill::Word(TileWord::SignIn)
    } else if !lines.is_empty() {
        TileFill::Numbers {
            lines,
            faded: unreachable || outdated,
        }
    } else if unreachable {
        TileFill::Word(TileWord::Offline)
    } else if loading {
        TileFill::Loading
    } else {
        TileFill::Word(TileWord::NoUsage)
    }
}

/// How close a saved reset's expiry has to be for the tile to show the arrow.
const RESET_EXPIRES_SOON_MS: i64 = 2 * 24 * 60 * 60 * 1000;

/// Whether `account`'s saved resets are worth a mark on its tile now.
pub(super) fn reset_worth_showing(account: &Value, fill: &TileFill, now: i64) -> bool {
    let TileFill::Numbers { lines, .. } = fill else {
        return false;
    };
    if !matches!(account["provider"].as_str(), Some("codex" | "claude"))
        || account["resetCredits"].as_u64().unwrap_or(0) == 0
    {
        return false;
    }
    lines.iter().any(|line| line.full)
        || account["resetCreditDetails"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|credit| credit["expiresAt"].as_str())
            .filter_map(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
            .map(|at| at.timestamp_millis() - now)
            .any(|left| left > 0 && left <= RESET_EXPIRES_SOON_MS)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn numbers(used: &[f64]) -> TileFill {
        tile_fill(
            false,
            used.iter().copied().map(TileNumber::new).collect(),
            false,
            false,
            false,
        )
    }

    #[test]
    fn a_tile_without_numbers_says_why() {
        let old = vec![TileNumber::new(40.0)];
        assert_eq!(
            tile_fill(true, old.clone(), false, false, false),
            TileFill::Word(TileWord::SignIn)
        );
        assert_eq!(
            tile_fill(false, vec![], true, false, false),
            TileFill::Word(TileWord::Offline)
        );
        assert_eq!(
            tile_fill(false, vec![], false, false, true),
            TileFill::Loading
        );
        assert_eq!(
            tile_fill(false, vec![], false, false, false),
            TileFill::Word(TileWord::NoUsage)
        );
        assert!(matches!(
            tile_fill(false, old, true, false, false),
            TileFill::Numbers { faded: true, .. }
        ));
    }

    #[test]
    fn the_arrow_waits_for_a_reached_limit_or_a_reset_about_to_expire() {
        let now = chrono::DateTime::parse_from_rfc3339("2026-12-23T12:00:00Z")
            .unwrap()
            .timestamp_millis();
        let account = |expires: &str| {
            json!({
                "provider": "claude", "resetCredits": 1,
                "resetCreditDetails": [{"id": "a", "expiresAt": expires}],
            })
        };
        let later = account("2026-12-30T12:00:00Z");
        assert!(!reset_worth_showing(&later, &numbers(&[4.0, 99.0]), now));
        assert!(reset_worth_showing(&later, &numbers(&[4.0, 100.0]), now));
        let soon = account("2026-12-25T11:00:00Z");
        assert!(reset_worth_showing(&soon, &numbers(&[4.0]), now));
        let gone = account("2026-12-23T11:00:00Z");
        assert!(!reset_worth_showing(&gone, &numbers(&[4.0]), now));
        let none = json!({"provider": "claude", "resetCredits": 0});
        assert!(!reset_worth_showing(&none, &numbers(&[100.0]), now));
        assert!(!reset_worth_showing(
            &soon,
            &TileFill::Word(TileWord::SignIn),
            now
        ));
    }
}
