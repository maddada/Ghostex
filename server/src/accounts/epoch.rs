//! Monotonic per-account login epochs (`AccountEpochFence`).
//!
//! CDXC:AgentProviders 2026-12-21 WHY (W748 P3):
//! Async usage refreshes, sign-in completions, account disables, and removals in
//! `accounts/usage_only` and transcript refusal/login-expired recovery in `accounts/disabled.rs`
//! and `accounts/login_expired.rs` can race against reconnects or removals. Centralizing
//! per-account monotonic epochs here lets callers capture an account's epoch atomically with its
//! snapshot under `store::lock()` or `mutation_gate()`, advance the epoch under the same lock on
//! mutations, and reject stale credential writes, stale readings, concurrent cross-window
//! sign-ins/reconnects, and stale refusal/login-expired marks.
//! (Claude and Codex quota writers are separate and untouched.)

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

fn table() -> &'static Mutex<HashMap<String, u64>> {
    static TABLE: OnceLock<Mutex<HashMap<String, u64>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Current monotonic login epoch for `account_id` (starts at `0`).
pub(crate) fn current(account_id: &str) -> u64 {
    let guard = table().lock().unwrap_or_else(|e| e.into_inner());
    guard.get(account_id).copied().unwrap_or(0)
}

/// Advances the monotonic login epoch for `account_id`, invalidating every in-flight probe,
/// sign-in, reconnect, or transcript refusal/login-expired scan captured at an earlier epoch.
pub(crate) fn bump(account_id: &str) -> u64 {
    let mut guard = table().lock().unwrap_or_else(|e| e.into_inner());
    let entry = guard.entry(account_id.to_string()).or_insert(0);
    *entry = entry.wrapping_add(1);
    *entry
}

/// Whether `started` is still the current login epoch for `account_id`.
pub(crate) fn is_current(account_id: &str, started: u64) -> bool {
    current(account_id) == started
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bumping_advances_only_the_target_account_epoch() {
        let a = "test-epoch-account-a";
        let b = "test-epoch-account-b";
        let epoch_a = current(a);
        let epoch_b = current(b);
        assert!(is_current(a, epoch_a));
        assert!(is_current(b, epoch_b));

        let next_a = bump(a);
        assert_eq!(next_a, epoch_a + 1);
        assert!(!is_current(a, epoch_a));
        assert!(is_current(a, next_a));
        assert!(is_current(b, epoch_b));
    }
}
