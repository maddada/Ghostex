//! Epoch-fenced approval command parsing and matching for Remote screen (`W748 P5`).
//!
//! CDXC:RemoteScreen 2026-12-21 WHY (W748 P5):
//! Fencing `/api/remoteScreenApprove` answers by the host's monotonic `sharingEpoch`
//! (`switch_offs` generation) rejects stale off/on answers before mutating approved devices,
//! while still accepting omitted `sharingEpoch` from older clients (including 11.2.1+ phones and
//! older desktops). Present malformed values are rejected as 400 `badRequest` rather than
//! silently downgraded to legacy omission.

use serde_json::Value;

/// Parses the optional `sharingEpoch` parameter on `/api/remoteScreenApprove`.
/// - Absent (`None`) -> `Ok(None)` (legacy client omission).
/// - Present valid non-negative integer -> `Ok(Some(epoch))`.
/// - Present malformed value (string, negative, float, bool, null, object, array) -> `Err(...)`.
pub(crate) fn parse_expected_epoch(raw: Option<&Value>) -> Result<Option<u64>, &'static str> {
    match raw {
        None => Ok(None),
        Some(value) => value
            .as_u64()
            .map(Some)
            .ok_or("sharingEpoch must be a non-negative integer."),
    }
}

/// Whether `expected_epoch` allows resolving an approval at `current_epoch`.
/// `None` (legacy omission) is always accepted; `Some(expected)` must match `current_epoch`.
pub(crate) fn epoch_matches(current_epoch: u64, expected_epoch: Option<u64>) -> bool {
    expected_epoch.is_none_or(|expected| expected == current_epoch)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn parse_expected_epoch_distinguishes_omission_valid_and_malformed() {
        assert_eq!(parse_expected_epoch(None), Ok(None));
        assert_eq!(parse_expected_epoch(Some(&json!(0))), Ok(Some(0)));
        assert_eq!(parse_expected_epoch(Some(&json!(42))), Ok(Some(42)));
        assert!(parse_expected_epoch(Some(&json!("42"))).is_err());
        assert!(parse_expected_epoch(Some(&json!(-1))).is_err());
        assert!(parse_expected_epoch(Some(&json!(1.5))).is_err());
        assert!(parse_expected_epoch(Some(&json!(true))).is_err());
        assert!(parse_expected_epoch(Some(&Value::Null)).is_err());
    }

    #[test]
    fn epoch_matches_fences_stale_epoch_while_preserving_legacy_omission() {
        assert!(!epoch_matches(5, Some(4)));
        assert!(epoch_matches(5, Some(5)));
        assert!(epoch_matches(5, None));
    }
}
