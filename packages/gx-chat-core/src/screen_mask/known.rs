//! The private values Ghostex itself holds (account emails and names, hosts, user names, IPs,
//! pairing codes, share passcodes, the home folder), registered by the host so every surface masks
//! them wherever they show, even where they do not look like a key or an email.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::RwLock;

/// How a known value is matched and drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KnownKind {
    /// Matched as a whole word, case-insensitively, and drawn as `••••••••`.
    Value,
    /// This computer's home folder, matched at the start of a path and drawn as `~`.
    HomeFolder,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KnownValue {
    pub text: String,
    pub kind: KnownKind,
}

impl KnownValue {
    pub fn value(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            kind: KnownKind::Value,
        }
    }

    pub fn home_folder(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            kind: KnownKind::HomeFolder,
        }
    }
}

/// Shorter values are left out: a three-letter user name matched alone would mask ordinary words.
const MIN_KNOWN_CHARS: usize = 3;

static REGISTRY: RwLock<Vec<KnownValue>> = RwLock::new(Vec::new());
static GENERATION: AtomicU64 = AtomicU64::new(0);

/// Replaces the registered values. Caches of masked text compare [`known_values_generation`].
pub fn set_known_values(values: impl IntoIterator<Item = KnownValue>) {
    let mut list: Vec<KnownValue> = values
        .into_iter()
        .map(|value| KnownValue {
            text: value.text.trim().to_string(),
            kind: value.kind,
        })
        .filter(|value| value.text.chars().count() >= MIN_KNOWN_CHARS)
        .collect();
    // Longest first, so `alice@example.com` masks whole before `alice` would match inside it.
    list.sort_by(|a, b| b.text.len().cmp(&a.text.len()).then(a.text.cmp(&b.text)));
    list.dedup_by(|a, b| a.text.eq_ignore_ascii_case(&b.text) && a.kind == b.kind);
    let mut registry = REGISTRY
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if *registry == list {
        return;
    }
    *registry = list;
    GENERATION.fetch_add(1, Ordering::Relaxed);
}

/// Changes every time the registered values change.
pub fn known_values_generation() -> u64 {
    GENERATION.load(Ordering::Relaxed)
}

/// The registered values, for a mask that runs outside Rust (a Browser page's script).
pub fn known_values() -> Vec<KnownValue> {
    with_known_values(<[KnownValue]>::to_vec)
}

pub(crate) fn with_known_values<R>(read: impl FnOnce(&[KnownValue]) -> R) -> R {
    let registry = REGISTRY
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    read(&registry)
}
