//! The folder a command runs in, as far as the `cd`s before it say (reader.rs tracks it).

/// How many folders a command may be running in before the reader stops telling them apart.
const MAX_PLACES: usize = 8;

/// The folder a command runs in: one of a few the text names, since a `cd` may not run
/// (`false && cd x`) or may fail, and the commands after it then run where the ones before
/// did. Each is as written from the folder the command line started in (empty for that folder
/// itself) or absolute.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::server) struct Cwd {
    places: Vec<String>,
    /// It may also be a folder the text does not name.
    unknown: bool,
}

impl Default for Cwd {
    fn default() -> Self {
        Self {
            places: vec![String::new()],
            unknown: false,
        }
    }
}

impl Cwd {
    /// A folder the text does not name.
    pub(in crate::server) fn unknown() -> Cwd {
        Cwd {
            places: Vec::new(),
            unknown: true,
        }
    }

    /// Where a `cd folder` that worked leads from here.
    pub(in crate::server) fn enter(&self, folder: &str) -> Cwd {
        // A folder that names its own start is that folder, wherever it is entered from.
        if !is_relative(folder) {
            return Cwd {
                places: vec![folder.to_string()],
                unknown: false,
            };
        }
        let mut places: Vec<String> = Vec::new();
        for from in &self.places {
            let place = match (is_relative(folder), from.is_empty()) {
                (false, _) | (true, true) => folder.to_string(),
                (true, false) => format!("{from}/{folder}"),
            };
            if !places.contains(&place) {
                places.push(place);
            }
        }
        Cwd {
            places,
            // From a folder that is not known, only a path that names its own start is.
            unknown: self.unknown && is_relative(folder),
        }
    }

    /// This folder or that one: a `cd` that may not have run, or may have failed.
    pub(super) fn or(&self, other: &Cwd) -> Cwd {
        let mut places = self.places.clone();
        for place in &other.places {
            if !places.contains(place) {
                places.push(place.clone());
            }
        }
        if places.len() > MAX_PLACES {
            return Cwd::unknown();
        }
        Cwd {
            places,
            unknown: self.unknown || other.unknown,
        }
    }

    /// `path` as written from the start folder, once for each folder this may be: itself when
    /// it is absolute, joined to the folder when it is relative; `None` when a relative path
    /// may lie in a folder the text does not name.
    pub(in crate::server) fn place(&self, path: &str) -> Option<Vec<String>> {
        if !is_relative(path) {
            return Some(vec![path.to_string()]);
        }
        if self.unknown {
            return None;
        }
        Some(
            self.places
                .iter()
                .map(|from| {
                    if from.is_empty() {
                        path.to_string()
                    } else {
                        format!("{from}/{path}")
                    }
                })
                .collect(),
        )
    }
}

/// Whether an absolute path, or one in the home folder, names a folder that is there now.
pub(super) fn is_folder(path: &str) -> bool {
    let home = || {
        std::env::var("HOME")
            .ok()
            .filter(|home| home.starts_with('/'))
    };
    let path = match path
        .strip_prefix('~')
        .or_else(|| path.strip_prefix("$HOME"))
    {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => match home() {
            Some(home) => format!("{home}{rest}"),
            None => return false,
        },
        _ => path.to_string(),
    };
    path.starts_with('/') && std::path::Path::new(&path).is_dir()
}

/// A path the folder it is used in decides: not absolute, not the home folder, not a variable's.
fn is_relative(path: &str) -> bool {
    !(path.starts_with(['/', '\\', '~', '$', '%']) || path.as_bytes().get(1) == Some(&b':'))
}
