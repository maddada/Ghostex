//! The icon of the app a project builds, for a project with no favicon or logo file.
//!
//! CDXC:Icons 2026-12-25 DECISION:
//! User ("lanes should by default try to get a logo and apply it", then Q152 A): a project whose only logo is its app's icon (openusage, deskflow, Lidless) shows that icon. The project's own favicon or logo file still comes first, so this runs last.
//! It looks inside one git repository only, as the search for nested favicons does (Q78, nested.rs).

use super::{
    load_project_icon_candidate,
    nested::{has_own_git, is_generated_folder},
    pictures, ProjectIcon,
};
use std::{collections::VecDeque, path::Path};

/// Where the common app builders keep the app's icon, from the project's folder.
const FIXED: &[&str] = &[
    "src-tauri/icons/128x128@2x.png",
    "src-tauri/icons/128x128.png",
    "src-tauri/icons/icon.png",
    "src-tauri/icons/icon.icns",
    "build/icon.png",
    "build/icon.icns",
    "resources/icon.png",
    "resources/icon.icns",
    "assets/images/icon.png",
    "assets/icon.icns",
    "icon.png",
    "icon.icns",
];
/// In a `src-tauri` folder further down.
const TAURI: &[&str] = &[
    "icons/128x128@2x.png",
    "icons/128x128.png",
    "icons/icon.png",
    "icons/icon.icns",
];
/// `ios/App/App/Assets.xcassets/AppIcon.appiconset` is this deep.
const DEEPEST: usize = 5;
const MOST_ENTRIES: usize = 6000;
/// An icon set holds one picture per size.
const MOST_SIZES: usize = 40;
const LARGEST_SIZE_BYTES: u64 = 4 * 1024 * 1024;

pub(super) fn discover_app_icon(root: &Path) -> Option<ProjectIcon> {
    let found = FIXED
        .iter()
        .find_map(|path| load_project_icon_candidate(root, path));
    if found.is_some() || !root.ancestors().any(has_own_git) {
        return found;
    }
    let project = root.file_name()?.to_str()?.to_ascii_lowercase();
    let mut folders = VecDeque::from([(String::new(), 0usize)]);
    let mut entries_left = MOST_ENTRIES;
    while let Some((folder, depth)) = folders.pop_front() {
        let Ok(entries) = std::fs::read_dir(root.join(&folder)) else {
            continue;
        };
        let (mut icons, mut deeper) = (Vec::new(), Vec::new());
        for entry in entries.take(entries_left) {
            entries_left -= 1;
            let Ok(entry) = entry else { continue };
            let (Ok(name), Ok(kind)) = (entry.file_name().into_string(), entry.file_type()) else {
                continue;
            };
            let path = match folder.is_empty() {
                true => name.clone(),
                false => format!("{folder}/{name}"),
            };
            if kind.is_dir() {
                if has_own_git(&entry.path()) {
                    continue;
                }
                if name.ends_with(".appiconset") {
                    icons.push((name != "AppIcon.appiconset", path));
                } else if name == "src-tauri" {
                    icons.push((false, path));
                } else if depth < DEEPEST && !passed_over(&name) {
                    deeper.push(path);
                }
            } else if kind.is_file() && is_app_icns(&name, &project) {
                icons.push((false, path));
            }
        }
        icons.sort();
        if let Some(icon) = icons.iter().find_map(|(_, path)| app_icon_at(root, path)) {
            return Some(icon);
        }
        deeper.sort();
        folders.extend(deeper.into_iter().map(|path| (path, depth + 1)));
    }
    None
}

/// Folders that hold no icon of this project's own app: what a build or a package manager put
/// there, and apps that are only examples or test data.
fn passed_over(name: &str) -> bool {
    name.starts_with('.')
        || is_generated_folder(name)
        || matches!(
            name.to_ascii_lowercase().as_str(),
            "pods"
                | "carthage"
                | "third_party"
                | "thirdparty"
                | "example"
                | "examples"
                | "test"
                | "tests"
                | "fixtures"
                | "docs"
        )
}

/// Whether an `.icns` file is the app's own icon and not, say, a document's: it is named for what it
/// is, or like the project.
fn is_app_icns(name: &str, project: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name.strip_suffix(".icns")
        .is_some_and(|stem| matches!(stem, "appicon" | "icon" | "app" | "logo") || stem == project)
}

fn app_icon_at(root: &Path, path: &str) -> Option<ProjectIcon> {
    if path.ends_with(".appiconset") {
        return appiconset_icon(root, path);
    }
    if path.to_ascii_lowercase().ends_with(".icns") {
        return load_project_icon_candidate(root, path);
    }
    TAURI
        .iter()
        .find_map(|file| load_project_icon_candidate(root, &format!("{path}/{file}")))
}

/// The best size in an Xcode icon set. Nothing for one that was never filled in.
fn appiconset_icon(root: &Path, folder: &str) -> Option<ProjectIcon> {
    let mut sizes = Vec::new();
    for entry in std::fs::read_dir(root.join(folder)).ok()?.take(MOST_SIZES) {
        let Ok(entry) = entry else { continue };
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        // `file_type` does not follow links, so a link out of the project is never read here.
        let is_size = name.to_ascii_lowercase().ends_with(".png")
            && entry.file_type().is_ok_and(|kind| kind.is_file())
            && entry
                .metadata()
                .is_ok_and(|file| file.len() <= LARGEST_SIZE_BYTES);
        if !is_size {
            continue;
        }
        if let Some(width) = std::fs::read(entry.path())
            .ok()
            .and_then(|bytes| pictures::width(&bytes))
        {
            sizes.push((width, name));
        }
    }
    // Equal sizes in name order, so the same one is found every time.
    sizes.sort_by(|a, b| a.1.cmp(&b.1));
    let name = pictures::best_size(sizes)?;
    load_project_icon_candidate(root, &format!("{folder}/{name}"))
}
