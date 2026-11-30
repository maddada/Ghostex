//! The folder a command runs in, as far as the `cd`s before it say (reader.rs tracks it).

/// The folder a command runs in, as far as the `cd`s before it say.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(in crate::server) enum Cwd {
    /// Where the command line started: the session's folder.
    #[default]
    Start,
    /// A folder named after it: relative to the start, or absolute.
    At(String),
    /// A `cd` to somewhere the text does not say.
    Unknown,
}

impl Cwd {
    pub(super) fn enter(&self, folder: &str) -> Cwd {
        if !is_relative(folder) {
            return Cwd::At(folder.to_string());
        }
        match self {
            Cwd::Start => Cwd::At(folder.to_string()),
            Cwd::At(from) => Cwd::At(format!("{from}/{folder}")),
            Cwd::Unknown => Cwd::Unknown,
        }
    }

    /// `path` as written from the start folder: itself when it is absolute, joined to this
    /// folder when it is relative, `None` when this folder is not known.
    pub(in crate::server) fn place(&self, path: &str) -> Option<String> {
        if !is_relative(path) {
            return Some(path.to_string());
        }
        match self {
            Cwd::Start => Some(path.to_string()),
            Cwd::At(from) => Some(format!("{from}/{path}")),
            Cwd::Unknown => None,
        }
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
pub(super) fn is_relative(path: &str) -> bool {
    !(path.starts_with(['/', '\\', '~', '$', '%']) || path.as_bytes().get(1) == Some(&b':'))
}
