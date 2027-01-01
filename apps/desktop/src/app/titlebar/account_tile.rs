//! What an account's sidebar tile shows where its numbers go, and when it shows the reset arrow.
//!
//! CDXC:AgentProviders 2026-12-27 DECISION:
//! User, of the tiles' yellow dots and reset arrows: "They make them look very busy" and "It's not an issue if I'm not signed on all of the accounts"; then look A, "Same tiles, tidied" (Q2389), and the arrow "Only when it's useful" (Q2390). A tile wears no dot. An account signed out on some computers looks like any other, with the numbers of a computer that is signed in; one signed out everywhere says "Sign in" where its numbers go. A number at its limit looks like every other number: "if an account ran out no need to show the text for it in red, it's enough to just show 100%" (supersedes its red of 2026-12-23). The arrow shows only while a saved reset helps with a limit that ran out (gx-protocol `limit_resets.rs`, 2026-12-31). An account without numbers says why: two grey bars while it is first read, "Offline" or "No usage". Supersedes the dot of 2026-11-21 on the tiles, and the arrow for every saved reset of 2026-12-12 (Q21).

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

/// Whether `account`'s saved resets are worth a mark on its tile now: one of them helps with what
/// ran out in `reading`, the usage the tile shows.
pub(super) fn reset_worth_showing(
    account: &Value,
    reading: &Value,
    fill: &TileFill,
    now: i64,
) -> bool {
    let expired = |at: &str| {
        chrono::DateTime::parse_from_rfc3339(at).is_ok_and(|at| at.timestamp_millis() <= now)
    };
    matches!(fill, TileFill::Numbers { .. })
        && ghostex_gx_protocol::limit_resets::has_helpful_reset(account, reading, expired)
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
    fn the_arrow_waits_for_a_reset_that_helps_with_what_ran_out() {
        let account = |clears: serde_json::Value| {
            json!({
                "provider": "claude", "resetCredits": 1,
                "resetCreditDetails": [{"id": "a", "expiresAt": null, "clears": clears}],
            })
        };
        let reading = |week: f64, fable: f64| {
            json!({"provider": "claude", "usage": [
                {"id": "sevenDay", "usedPercent": week},
                {"id": "Fable", "model": "Fable", "usedPercent": fable},
            ]})
        };
        let fable = account(json!(["seven_day_overage_included"]));
        let all = account(json!(["five_hour", "seven_day"]));
        let shown = numbers(&[0.0, 100.0]);
        assert!(!reset_worth_showing(
            &fable,
            &reading(100.0, 0.0),
            &shown,
            0
        ));
        assert!(reset_worth_showing(
            &fable,
            &reading(60.0, 100.0),
            &shown,
            0
        ));
        assert!(reset_worth_showing(&all, &reading(100.0, 0.0), &shown, 0));
        assert!(!reset_worth_showing(&all, &reading(60.0, 0.0), &shown, 0));
        assert!(!reset_worth_showing(
            &all,
            &reading(100.0, 0.0),
            &TileFill::Word(TileWord::SignIn),
            0
        ));
    }
}
