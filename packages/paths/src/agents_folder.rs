//! The folder where agents' work goes: `~/Agents`, or the one the user names in Settings
//! (`agentsFolder`), with a folder per project and one per kind of file in it.
//!
//! CDXC:Library 2026-12-30 DECISION:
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
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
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

    /// What clients and the index call it.
    pub fn id(self) -> &'static str {
        match self {
            Self::Pictures => "pictures",
            Self::Films => "films",
            Self::Sounds => "sounds",
            Self::Documents => "documents",
            Self::LivePages => "livePages",
            Self::OtherFiles => "otherFiles",
            Self::WorkingFiles => "workingFiles",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.id() == id)
    }

    pub fn from_folder_name(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|kind| kind.folder_name().eq_ignore_ascii_case(name))
    }

    /// The kind of a file a chat showed, by its name.
    pub fn of_file(name: &str) -> Self {
        match extension_of(name).as_str() {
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

fn extension_of(name: &str) -> String {
    Path::new(name)
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
}

/// Files that are a result of their own although they are no picture, film, sound or document:
/// packed files, installers, fonts, designs, 3D models, calendars and subtitles. Everything else
/// (code, settings, logs, data an app keeps) is never copied into the folder.
const OTHER_RESULTS: &[&str] = &[
    "zip", "7z", "rar", "tar", "gz", "tgz", "xz", "zst", "bz2", "dmg", "pkg", "exe", "msi",
    "appimage", "deb", "rpm", "apk", "aab", "ipa", "ttf", "otf", "woff", "woff2", "psd", "ai",
    "sketch", "fig", "xd", "blend", "stl", "obj", "glb", "gltf", "3mf", "step", "ics", "srt",
    "vtt",
];

/// Documents an agent keeps with a project's code as often as it hands them over.
const TEXT_DOCUMENTS: &[&str] = &["md", "markdown", "txt", "html", "htm", "csv", "tsv"];

/// How a file a chat names may come into the folder, by its name alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentsFolderWorth {
    /// A picture, film, sound or office document: from anywhere, and from a project when git
    /// doesn't keep it.
    Result,
    /// Text and packed files: only from outside a project.
    OutsideProjects,
    /// Code, settings, keys and what else is nobody's result.
    Never,
}

pub fn worth_of(name: &str) -> AgentsFolderWorth {
    let extension = extension_of(name);
    if name.starts_with('.') || looks_like_a_key(name) {
        return AgentsFolderWorth::Never;
    }
    match AgentsFolderKind::of_file(name) {
        AgentsFolderKind::OtherFiles if !OTHER_RESULTS.contains(&extension.as_str()) => {
            AgentsFolderWorth::Never
        }
        AgentsFolderKind::OtherFiles => AgentsFolderWorth::OutsideProjects,
        AgentsFolderKind::Documents if TEXT_DOCUMENTS.contains(&extension.as_str()) => {
            AgentsFolderWorth::OutsideProjects
        }
        _ => AgentsFolderWorth::Result,
    }
}

/// Whether a file's name says it holds a key, a password or a sign-in. A picture or film named so
/// (`token-page.png`) is only about one.
fn looks_like_a_key(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let extension = extension_of(name);
    if [
        "pem",
        "key",
        "p12",
        "pfx",
        "kdbx",
        "kdb",
        "jks",
        "keystore",
        "ppk",
        "ovpn",
        "asc",
        "gpg",
        "p8",
        "mobileprovision",
    ]
    .contains(&extension.as_str())
        || ["id_rsa", "id_dsa", "id_ecdsa", "id_ed25519"]
            .iter()
            .any(|key| lower.starts_with(key))
        || lower.contains(".env")
    {
        return true;
    }
    if matches!(
        AgentsFolderKind::of_file(name),
        AgentsFolderKind::Pictures | AgentsFolderKind::Films | AgentsFolderKind::Sounds
    ) {
        return false;
    }
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    words.iter().any(|word| {
        matches!(
            *word,
            "password"
                | "passwords"
                | "passwd"
                | "credential"
                | "credentials"
                | "secret"
                | "secrets"
                | "token"
                | "tokens"
                | "apikey"
                | "apikeys"
                | "cookies"
        )
    }) || words.windows(2).any(|pair| {
        matches!(
            pair,
            ["api", "key" | "keys"]
                | ["private", "key" | "keys"]
                | ["recovery" | "backup", "code" | "codes"]
                | ["seed", "phrase"]
        )
    })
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

/// Whether the user may name `folder` (a full path) as the agents' folder, by its place alone: not
/// a network path, the home folder or one above it, a hidden folder, or a system's own.
pub fn may_be_agents_folder(home_dir: &Path, folder: &Path) -> bool {
    let text = folder.to_string_lossy();
    if !folder.is_absolute()
        || text.starts_with(r"\\")
        || text.starts_with("//")
        || folder.parent().is_none()
        || home_dir.starts_with(folder)
    {
        return false;
    }
    let names: Vec<String> = folder
        .components()
        .filter_map(|component| match component {
            std::path::Component::Normal(name) => Some(name.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect();
    if folder
        .components()
        .any(|component| matches!(component, std::path::Component::ParentDir))
        || names.iter().any(|name| name.starts_with('.'))
    {
        return false;
    }
    let private_home = folder.strip_prefix(home_dir).is_ok_and(|below| {
        below.components().next().is_some_and(|first| {
            ["library", "appdata"].contains(
                &first
                    .as_os_str()
                    .to_string_lossy()
                    .to_ascii_lowercase()
                    .as_str(),
            )
        })
    });
    let system = names.first().is_some_and(|first| {
        [
            "bin",
            "boot",
            "dev",
            "etc",
            "lib",
            "lib64",
            "proc",
            "run",
            "sbin",
            "sys",
            "usr",
            "system",
            "library",
            "applications",
            "windows",
            "program files",
            "program files (x86)",
            "programdata",
            "tmp",
        ]
        .contains(&first.to_ascii_lowercase().as_str())
    });
    // One folder below the disk's top holds other people's things (`/home`, `/data`, `C:\Users`).
    !private_home && !system && (names.len() > 1 || cfg!(windows))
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
    let stem = if ending.is_empty() {
        stem[..end].trim_end_matches(|c: char| c == '.' || c.is_whitespace())
    } else {
        stem[..end].trim_end()
    };
    if stem.is_empty() && ending.is_empty() {
        return fallback.to_string();
    }
    format!("{stem}{ending}")
}

/// `report.pdf` as `report` and `.pdf`. An ending longer than 16 bytes is part of the name.
pub fn split_ending(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(at) if at > 0 && name.len() - at <= 16 => name.split_at(at),
        _ => (name, ""),
    }
}

/// `name`, then `name (1).ext` and on: what a file is called when the names before are taken.
pub fn numbered_name(name: &str, number: u32) -> String {
    let (stem, ending) = split_ending(name);
    match number {
        0 => name.to_string(),
        number => format!("{stem} ({number}){ending}"),
    }
}

/// Makes an empty file called `name` in `folder`, or `name (1).ext` and on when that is taken, so
/// two writers never get the same one.
pub fn take_free_name(folder: &Path, name: &str) -> io::Result<PathBuf> {
    let mut number = 0u32;
    loop {
        let path = folder.join(numbered_name(name, number));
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
    fn only_results_come_in_and_never_a_key() {
        use AgentsFolderWorth as Worth;
        for (name, worth) in [
            ("shot.png", Worth::Result),
            ("token-page.png", Worth::Result),
            ("Offer.pdf", Worth::Result),
            ("notes.md", Worth::OutsideProjects),
            ("pack.zip", Worth::OutsideProjects),
            ("main.rs", Worth::Never),
            ("settings.json", Worth::Never),
            ("server.pem", Worth::Never),
            ("Slides.key", Worth::Never),
            ("id_ed25519", Worth::Never),
            (".env", Worth::Never),
            ("prod.env.txt", Worth::Never),
            ("api-key.txt", Worth::Never),
            ("Recovery codes.pdf", Worth::Never),
            ("tokenizer.txt", Worth::OutsideProjects),
        ] {
            assert_eq!(worth_of(name), worth, "{name}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn the_user_may_not_name_a_folder_that_holds_other_things() {
        let home = Path::new("/home/me");
        for (folder, may) in [
            ("/home/me/Agents", true),
            ("/home/me/Work/Agents", true),
            ("/data/agents", true),
            ("/Volumes/Disk/Agents", true),
            ("/home/me", false),
            ("/home", false),
            ("/", false),
            ("/data", false),
            ("/home/me/.config/agents", false),
            ("/home/me/Library/Agents", false),
            ("/home/me/../you/Agents", false),
            ("/etc/agents", false),
            ("//server/share/Agents", false),
            (r"\\server\share\Agents", false),
        ] {
            assert_eq!(
                may_be_agents_folder(home, Path::new(folder)),
                may,
                "{folder}"
            );
        }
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
