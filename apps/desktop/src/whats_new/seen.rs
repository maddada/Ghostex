//! Whether the What's New button is still there: from an update until it is clicked once.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use super::version;
use crate::go_back::THIS_VERSION;

const STATE_FILE: &str = "whats-new.json";

/// What `whats-new.json` remembers between launches.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
struct Seen {
    /// The version this is about.
    version: String,
    /// The version this computer had before it.
    from: Option<String>,
    clicked: bool,
}

fn path() -> PathBuf {
    crate::shared_settings::ghostex_storage_paths()
        .state_dir
        .join(STATE_FILE)
}

fn read(path: &Path) -> Option<Seen> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

fn write(path: &Path, seen: &Seen) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(bytes) = serde_json::to_vec_pretty(seen) {
        let _ = ghostex_paths::durable_file::write_durably(path, &bytes);
    }
}

fn older(a: &str, b: &str) -> bool {
    matches!((version(a), version(b)), (Some(a), Some(b)) if a < b)
}

/// What to remember when `this` version starts. `before` is what was remembered, `last` the version
/// that ran here before as go_back's notes have it, for the first version with this button. Going
/// back to an older version and a first install show no button.
fn on_launch(before: Option<Seen>, this: &str, last: Option<String>) -> Seen {
    let last = match before {
        Some(seen) if seen.version == this => return seen,
        Some(seen) => Some(seen.version),
        None => last,
    };
    let from = last.filter(|last| older(last, this));
    Seen {
        version: this.to_string(),
        clicked: from.is_none(),
        from,
    }
}

/// This launch's record, made on the first call.
fn this_launch() -> &'static Seen {
    static SEEN: OnceLock<Seen> = OnceLock::new();
    SEEN.get_or_init(|| {
        let path = path();
        let before = read(&path);
        let notes = crate::go_back::read_state();
        // Before or after `go_back::note_launch` wrote this launch down.
        let last = match notes.version {
            Some(noted) if noted == THIS_VERSION => notes.previous_version,
            noted => noted,
        };
        let seen = on_launch(before.clone(), THIS_VERSION, last);
        if before.as_ref() != Some(&seen) {
            write(&path, &seen);
        }
        CLICKED.store(seen.clicked, Ordering::Relaxed);
        seen
    })
}

/// It was clicked, in this run or an earlier one.
static CLICKED: AtomicBool = AtomicBool::new(false);

pub(crate) fn button_due() -> bool {
    this_launch();
    !CLICKED.load(Ordering::Relaxed)
}

/// The version this computer had before this one, if it was updated.
pub(crate) fn updated_from() -> Option<String> {
    this_launch().from.clone()
}

/// What's New was opened: the button stays away until the next update.
pub(crate) fn note_clicked() {
    if button_due() {
        CLICKED.store(true, Ordering::Relaxed);
        let seen = Seen {
            clicked: true,
            ..this_launch().clone()
        };
        write(&path(), &seen);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(version: &str, from: Option<&str>, clicked: bool) -> Seen {
        Seen {
            version: version.to_string(),
            from: from.map(str::to_string),
            clicked,
        }
    }

    #[test]
    fn the_button_comes_after_an_update_and_stays_until_it_is_clicked() {
        // The first version with it, updated and freshly installed.
        let updated = on_launch(None, "15.1.0", Some("15.0.2".to_string()));
        assert_eq!(updated, seen("15.1.0", Some("15.0.2"), false));
        assert!(on_launch(None, "15.1.0", None).clicked);
        // The next launch changes nothing, clicked or not.
        assert_eq!(on_launch(Some(updated.clone()), "15.1.0", None), updated);
        // An update that skipped the click still names the version they really had.
        let next = on_launch(Some(updated), "15.2.0", None);
        assert_eq!(next, seen("15.2.0", Some("15.1.0"), false));
        // Going back shows none.
        assert!(on_launch(Some(next), "15.1.0", None).clicked);
    }
}
