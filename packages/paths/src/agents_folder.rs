//! The folder where agents' work goes: `~/Agents`, or the one the user names in Settings
//! (`agentsFolder`), with a folder per project and one per kind of file in it.
//!
//! CDXC:AgentsFolder 2026-12-30 DECISION:
//! User (Q3779 to Q3783), after "i don't know where the hell things are going now": one folder,
//! sorted "by project, then kind", with "everything agents do in ghostex here as much as possible
//! to avoid losing files". "Home -> Agents", not Ghostex's own folders, because "that one is more
//! technical while this one is more for stuff user cares about", and so that "other agent tools can
//! use" it; "let user change this too". Nothing in it is overwritten: a taken name gets a number.

use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};

pub const AGENTS_FOLDER_SETTING: &str = "agentsFolder";
pub const AGENTS_FOLDER_NAME: &str = "Agents";
/// The folder of chats without a project.
pub const NO_PROJECT_FOLDER_NAME: &str = "No project";

/// Longest name of a file or folder made here, in bytes: what every file system takes, with room
/// for a number.
const NAME_MAX_BYTES: usize = 200;

/// The folder inside a project's folder a file goes to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AgentsFolderKind {
    Pictures,
    Films,
    Sounds,
    Documents,
    LivePages,
    OtherFiles,
    /// What agents made for their own work and never showed: test pictures above all.
    WorkingFiles,
}

impl AgentsFolderKind {
    pub const ALL: [Self; 7] = [
        Self::Pictures,
        Self::Films,
        Self::Sounds,
        Self::Documents,
        Self::LivePages,
        Self::OtherFiles,
        Self::WorkingFiles,
    ];

    /// The folder's name, the same in every language, so agents and other tools find it.
    pub fn folder_name(self) -> &'static str {
        match self {
            Self::Pictures => "Pictures",
            Self::Films => "Films",
            Self::Sounds => "Sounds",
            Self::Documents => "Documents",
            Self::LivePages => "Live pages",
            Self::OtherFiles => "Other files",
            Self::WorkingFiles => "Working files",
        }
    }

    /// The kind of a file a chat showed, by its name.
    pub fn of_file(name: &str) -> Self {
        let extension = Path::new(name)
            .extension()
            .and_then(|extension| extension.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        match extension.as_str() {
            "png" | "jpg" | "jpeg" | "gif" | "webp" | "avif" | "bmp" | "svg" | "ico" | "tif"
            | "tiff" | "heic" | "heif" | "excalidraw" => Self::Pictures,
            "mp4" | "m4v" | "webm" | "mov" | "ogv" | "avi" | "mkv" => Self::Films,
            "mp3" | "m4a" | "wav" | "ogg" | "oga" | "opus" | "flac" | "aac" => Self::Sounds,
            "pdf" | "doc" | "docx" | "odt" | "rtf" | "pages" | "xls" | "xlsx" | "ods"
            | "numbers" | "ppt" | "pptx" | "odp" | "epub" | "csv" | "tsv" | "md" | "markdown"
            | "txt" | "html" | "htm" => Self::Documents,
            _ => Self::OtherFiles,
        }
    }
}

/// The agents' folder: `setting` when the user named one (`~` is the home folder), else
/// `~/Agents`. A setting that is no full path is left aside.
pub fn agents_folder(home_dir: &Path, setting: Option<&str>) -> PathBuf {
    let named = setting.map(str::trim).filter(|folder| !folder.is_empty());
    named
        .and_then(|folder| {
            let folder = match folder.strip_prefix('~') {
                Some(rest) if rest.is_empty() || rest.starts_with(['/', '\\']) => {
                    home_dir.join(rest.trim_start_matches(['/', '\\']))
                }
                _ => PathBuf::from(folder),
            };
            folder.is_absolute().then_some(folder)
        })
        .unwrap_or_else(|| home_dir.join(AGENTS_FOLDER_NAME))
}

/// `name` as one file or folder name every system takes: no separators or control characters, no
/// dot in front or at the end, no Windows device name, and not too long; an ending is kept.
/// `fallback` when nothing is left.
pub fn safe_name(name: &str, fallback: &str) -> String {
    let hidden = |c: char| {
        c.is_control()
            || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}')
    };
    let cleaned: String = name
        .chars()
        .filter(|c| !hidden(*c))
        .map(|c| if "/\\:*?\"<>|".contains(c) { '-' } else { c })
        .collect();
    let cleaned = cleaned.trim_matches(|c: char| c == '.' || c.is_whitespace());
    if cleaned.is_empty() {
        return fallback.to_string();
    }
    let (stem, ending) = split_ending(cleaned);
    let device = stem.split('.').next().unwrap_or(stem).trim_end();
    let upper = device.to_ascii_uppercase();
    let is_device = matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (upper.len() == 4
            && (upper.starts_with("COM") || upper.starts_with("LPT"))
            && upper.ends_with(|c: char| c.is_ascii_digit()));
    let stem = if is_device {
        format!("{stem}-")
    } else {
        stem.to_string()
    };
    let room = NAME_MAX_BYTES.saturating_sub(ending.len());
    let mut end = stem.len().min(room);
    while !stem.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{ending}", stem[..end].trim_end())
}

/// `report.pdf` as `report` and `.pdf`. An ending longer than 16 bytes is part of the name.
fn split_ending(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(at) if at > 0 && name.len() - at <= 16 => name.split_at(at),
        _ => (name, ""),
    }
}

/// Makes an empty file called `name` in `folder`, or `name (1).ext` and on when that is taken, so
/// two writers never get the same one.
pub fn take_free_name(folder: &Path, name: &str) -> io::Result<PathBuf> {
    let (stem, ending) = split_ending(name);
    let mut number = 0u32;
    loop {
        let path = folder.join(match number {
            0 => name.to_string(),
            number => format!("{stem} ({number}){ending}"),
        });
        match File::create_new(&path) {
            Ok(_) => return Ok(path),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => number += 1,
            Err(error) => return Err(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_folder_is_agents_in_home_until_the_user_names_one() {
        let home = std::env::temp_dir().join("home");
        let own = std::env::temp_dir().join("work").join("Agents");
        assert_eq!(agents_folder(&home, None), home.join("Agents"));
        assert_eq!(agents_folder(&home, Some("  ")), home.join("Agents"));
        assert_eq!(agents_folder(&home, Some("relative")), home.join("Agents"));
        assert_eq!(agents_folder(&home, Some("~/Work")), home.join("Work"));
        assert_eq!(agents_folder(&home, own.to_str()), own);
    }

    #[test]
    fn a_name_stays_one_name_on_every_system() {
        for (name, safe) in [
            ("Shop front.png", "Shop front.png"),
            ("../../etc/passwd", "-..-etc-passwd"),
            (r"a\b:c?.pdf", "a-b-c-.pdf"),
            (".env", "env"),
            ("con.txt", "con-.txt"),
            ("COM1", "COM1-"),
            ("Console", "Console"),
            ("gnp\u{202e}.exe", "gnp.exe"),
            ("Läden 店.md", "Läden 店.md"),
            (" . ", "file"),
        ] {
            assert_eq!(safe_name(name, "file"), safe, "{name:?}");
        }
        let long = safe_name(&format!("{}.png", "店".repeat(300)), "file");
        assert!(
            long.len() <= NAME_MAX_BYTES && long.ends_with("店.png"),
            "{long}"
        );
    }

    #[test]
    fn a_taken_name_gets_a_number_and_nothing_is_overwritten() {
        let folder = std::env::temp_dir().join(format!("agents-folder-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("plan.pdf"), "first").unwrap();
        for wanted in ["plan (1).pdf", "plan (2).pdf"] {
            assert_eq!(
                take_free_name(&folder, "plan.pdf").unwrap(),
                folder.join(wanted)
            );
        }
        assert_eq!(
            std::fs::read_to_string(folder.join("plan.pdf")).unwrap(),
            "first"
        );
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn files_are_sorted_by_kind() {
        use AgentsFolderKind as Kind;
        for (name, kind) in [
            ("a.PNG", Kind::Pictures),
            ("a.webm", Kind::Films),
            ("a.wav", Kind::Sounds),
            ("Price list.xlsx", Kind::Documents),
            ("pack.zip", Kind::OtherFiles),
            ("Makefile", Kind::OtherFiles),
        ] {
            assert_eq!(Kind::of_file(name), kind, "{name}");
        }
    }
}
