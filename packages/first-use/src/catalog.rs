//! The list of parts (`parts.json`), which tooling/first-use-parts reads too.

use std::collections::HashMap;
use std::sync::OnceLock;

use serde::Deserialize;

#[derive(Debug, Deserialize)]
pub struct Part {
    /// The component's name: its folder in the store and its key in the sealed manifest.
    pub name: String,
    /// What a sentence calls it ("Downloading the screen helper").
    pub title: String,
    /// What this build and the part must agree on. An installed part with another contract is
    /// never used, so raise it only when the two stop understanding each other.
    pub contract: String,
    /// Per operating system (`darwin`, `linux`, `windows`), the file that must be in the part.
    /// A part is offered only where it has one; `any` stands for all of them.
    holds: HashMap<String, String>,
}

impl Part {
    /// The file that proves the part is whole on this computer, or `None` where there is no such
    /// part.
    pub fn holds(&self) -> Option<&str> {
        let os = match std::env::consts::OS {
            "macos" => "darwin",
            other => other,
        };
        self.holds
            .get(os)
            .or_else(|| self.holds.get("any"))
            .map(String::as_str)
    }

    /// The platform its archive is published for: one of its own, or `any` for files that are the
    /// same everywhere.
    pub fn platform(&self) -> String {
        if self.holds.contains_key("any") {
            "any".to_string()
        } else {
            crate::platform()
        }
    }
}

#[derive(Deserialize)]
struct Catalog {
    parts: Vec<Part>,
}

fn catalog() -> &'static [Part] {
    static CATALOG: OnceLock<Vec<Part>> = OnceLock::new();
    CATALOG.get_or_init(|| {
        serde_json::from_str::<Catalog>(include_str!("../parts.json"))
            .expect("parts.json is checked in and read by this crate's tests")
            .parts
    })
}

/// The part called `name`. Callers name one that is in `parts.json`.
pub fn find(name: &str) -> &'static Part {
    catalog()
        .iter()
        .find(|part| part.name == name)
        .unwrap_or_else(|| panic!("{name} is not in packages/first-use/parts.json"))
}
