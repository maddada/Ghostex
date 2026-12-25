//! One at a time for a worktree's boxes and its collected files: a run that starts, or a clean-up that
//! ends one. It is held only until the run is in the store, where every clean-up looks for it.

use std::collections::HashSet;
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use super::store::Answer;

/// Longer than a service takes to delete a box.
const PATIENCE: Duration = Duration::from_secs(90);

pub(super) struct Hold(String);

fn held() -> MutexGuard<'static, HashSet<String>> {
    static HELD: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    HELD.get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl Hold {
    /// `None` while someone else has it.
    pub(super) fn try_on(worktree: &str) -> Option<Self> {
        held()
            .insert(worktree.to_string())
            .then(|| Self(worktree.to_string()))
    }

    pub(super) fn on(worktree: &str) -> Answer<Self> {
        let began = Instant::now();
        loop {
            if let Some(hold) = Self::try_on(worktree) {
                return Ok(hold);
            }
            if began.elapsed() > PATIENCE {
                return Err(
                    "Ghostex is still ending this folder's last box. Try again in a minute."
                        .to_string(),
                );
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        held().remove(&self.0);
    }
}
