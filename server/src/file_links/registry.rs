use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex, OnceLock,
    },
};

use serde::{Deserialize, Serialize};

use ghostex_paths::chat_link::plain_windows_path;

use super::serve::FILE_LINK_ROUTE_PREFIX;

/// What a path segment must escape; everything else stays readable in the address bar.
const PATH_SEGMENT: &percent_encoding::AsciiSet = &percent_encoding::CONTROLS
    .add(b' ')
    .add(b'"')
    .add(b'#')
    .add(b'%')
    .add(b'/')
    .add(b'<')
    .add(b'>')
    .add(b'?')
    .add(b'\\')
    .add(b'^')
    .add(b'`')
    .add(b'{')
    .add(b'|')
    .add(b'}');

/// What one link's token may read.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Grant {
    /// Every file under a folder (`link_path`).
    Folder(PathBuf),
    /// Exactly one file (`file_link_path`).
    File(PathBuf),
}

/// What links may read, by token.
///
/// CDXC:Docs 2027-01-01 WHY:
/// Kept in gxserver's state folder, so a page left open in the Browser works again after a restart. Nothing is checked while loading: a disk that is not mounted yet would lose its links for good, and every request is checked anyway (serve.rs `resolve_grant`). A new kind of grant needs a new file name: an unknown kind fails the whole parse and the next new link overwrites the store.
type Grants = HashMap<String, Grant>;

/// The kinds a one-file link serves: what the phone plays or shows itself (pictures, video, audio,
/// PDFs) and Excalidraw drawings, whose page loads and saves only the drawing. HTML and Markdown
/// pages load their sibling files, so they keep to folder links; SVG is left out because, opened
/// as a page, it runs script on gxserver's own origin.
const ONE_FILE_EXTENSIONS: &[&str] = &[
    "png",
    "jpg",
    "jpeg",
    "gif",
    "webp",
    "avif",
    "bmp",
    "ico",
    "mp4",
    "m4v",
    "webm",
    "mov",
    "ogv",
    "mp3",
    "m4a",
    "wav",
    "ogg",
    "oga",
    "opus",
    "flac",
    "aac",
    "pdf",
    "excalidraw",
];

fn store_path() -> PathBuf {
    crate::paths::get_gxserver_paths(None)
        .root_dir
        .join("file-links.json")
}

fn load(store: &Path) -> Grants {
    fs::read(store)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn grants() -> &'static Mutex<Grants> {
    static GRANTS: OnceLock<Mutex<Grants>> = OnceLock::new();
    GRANTS.get_or_init(|| Mutex::new(load(&store_path())))
}

/// Whether the grants in memory have a change that a failed write did not save.
static UNSAVED: AtomicBool = AtomicBool::new(false);

fn save_grants(grants: &Grants, store: &Path, unsaved: &AtomicBool) {
    let saved = serde_json::to_vec(grants)
        .map_err(std::io::Error::other)
        .and_then(|bytes| crate::security::persist::write_file_private(store, &bytes));
    match saved {
        Ok(()) => unsaved.store(false, Ordering::Relaxed),
        Err(error) => {
            unsaved.store(true, Ordering::Relaxed);
            eprintln!("[file links] not saved, they end with this gxserver: {error}");
        }
    }
}

/// The token of `grant`: the one it has, or a new one, kept in `store`.
fn token_for(grants: &mut Grants, store: &Path, grant: Grant) -> String {
    token_for_with_unsaved(grants, store, grant, &UNSAVED)
}

fn token_for_with_unsaved(
    grants: &mut Grants,
    store: &Path,
    grant: Grant,
    unsaved: &AtomicBool,
) -> String {
    if let Some((token, _)) = grants.iter().find(|(_, kept)| **kept == grant) {
        let token = token.clone();
        if unsaved.load(Ordering::Relaxed) {
            save_grants(grants, store, unsaved);
        }
        return token;
    }
    let token = uuid::Uuid::new_v4().simple().to_string();
    grants.insert(token.clone(), grant);
    save_grants(grants, store, unsaved);
    token
}

fn token_of(grant: Grant) -> String {
    let mut grants = grants().lock().unwrap_or_else(|error| error.into_inner());
    token_for(&mut grants, &store_path(), grant)
}

/// CDXC:Docs 2026-10-01 WHY:
/// The link's folder is the whole root the file was opened from (the project or the mounted Docs directory), not the file's own folder, so an HTML page's `../shared.css` and a Markdown file's `../images/x.png` still load. The unguessable token in the path is the only grant: the browser has no gxserver auth token, and one token per root keeps the table from growing with every click.
pub(crate) fn link_path(root: &Path, relative: &str) -> String {
    let token = token_of(Grant::Folder(plain_windows_path(root.to_path_buf())));
    format!(
        "{FILE_LINK_ROUTE_PREFIX}{token}/{}",
        encode_relative(relative)
    )
}

/// A link that reads exactly `file` (an absolute path on this machine), for a file a session
/// showed outside its project and Docs folders: `/open-file/<token>/<file name>`.
///
/// CDXC:Docs 2026-10-16 DECISION:
/// User picked letting the computer serve video, audio, pictures and PDFs to the phone "from any folder the session can read, not just the project and Docs roots", "keeping it safe ... never an open file server". The grant is the gxserver auth the phone already holds: only an authenticated `runProjectDocsAction` (`openSessionFileLink`) mints one, and that caller can already read any picture by path (`readSessionChatImage`) and run commands in the session's terminal, so a link adds nothing it could not reach. What is new is the link itself, which needs no token to open; it reads one file, never its folder, only of the kinds above, from a 128-bit token kept in memory until gxserver restarts. (Since 2027-01-01 it is kept across restarts: CDXC:Docs at `Grants`.)
/// CDXC:Docs 2026-10-16 WHY:
/// Tying the grant to paths a session's transcript names was not done: it means reading a whole transcript on every open, misses files a page or a terminal named, and still grants nothing the authenticated caller cannot already read.
pub(crate) fn file_link_path(file: &Path) -> Result<String, String> {
    let file = std::fs::canonicalize(file)
        .ok()
        .filter(|file| file.is_file())
        .ok_or_else(|| "The file does not exist on this computer.".to_string())?;
    let extension = file
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if !ONE_FILE_EXTENSIONS.contains(&extension.as_str()) {
        return Err("This kind of file can't be opened from here.".to_string());
    }
    if super::protected::is_protected(&file) {
        return Err("Files in this folder can't be opened from here.".to_string());
    }
    Ok(one_file_link(file))
}

/// [`link_path`] for a browser link (`project_docs/browser_link.rs`): refused for a folder no
/// link may read.
pub(crate) fn folder_link_path(root: &Path, relative: &str) -> Result<String, String> {
    if super::protected::is_protected(root) {
        return Err("Files in this folder can't be opened from here.".to_string());
    }
    Ok(link_path(root, relative))
}

/// A one-file link for a browser link (`project_docs/browser_link.rs`), which checks the kind
/// itself and passes the file's real path; [`file_link_path`] keeps its own list for the phone's media and PDFs.
pub(crate) fn browser_file_link_path(file: &Path) -> Result<String, String> {
    let checked = file;
    let file = std::fs::canonicalize(checked)
        .ok()
        .filter(|file| file.is_file())
        // The real file the caller checked, not another one that is there by now.
        .filter(|file| ghostex_paths::chat_link::plain_windows_path(file.clone()) == checked)
        .ok_or_else(|| "The file does not exist on this computer.".to_string())?;
    if super::protected::is_protected(&file) {
        return Err("Files in this folder can't be opened from here.".to_string());
    }
    Ok(one_file_link(file))
}

fn one_file_link(file: PathBuf) -> String {
    let name = file
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let token = token_of(Grant::File(plain_windows_path(file)));
    format!("{FILE_LINK_ROUTE_PREFIX}{token}/{}", encode_relative(&name))
}

fn encode_relative(relative: &str) -> String {
    relative
        .split('/')
        .filter(|segment| !segment.is_empty())
        .map(|segment| percent_encoding::utf8_percent_encode(segment, PATH_SEGMENT).to_string())
        .collect::<Vec<_>>()
        .join("/")
}

pub(super) fn grant_for_token(token: &str) -> Option<Grant> {
    grants()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .get(token)
        .cloned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::file_links::serve::resolve_grant;

    fn serves(grants: &Grants, token: &str, name: &str) -> bool {
        let grant = grants.get(token).cloned();
        grant.is_some_and(|grant| resolve_grant(grant, Path::new(name)).is_some())
    }

    #[test]
    fn links_survive_a_restart_even_while_their_disk_is_away() {
        let temp = tempfile::tempdir().unwrap();
        let root = plain_windows_path(fs::canonicalize(temp.path()).unwrap());
        let (disk, away, store) = (
            root.join("disk"),
            root.join("away"),
            root.join("links.json"),
        );
        fs::create_dir(&disk).unwrap();
        fs::write(disk.join("page.html"), "page").unwrap();
        let mut before = Grants::new();
        let folder = token_for(&mut before, &store, Grant::Folder(disk.clone()));
        let file = token_for(&mut before, &store, Grant::File(disk.join("page.html")));

        fs::rename(&disk, &away).unwrap();
        let mut restarted = load(&store);
        assert!(!serves(&restarted, &folder, "page.html"));
        token_for(&mut restarted, &store, Grant::Folder(root.clone()));
        fs::rename(&away, &disk).unwrap();
        for grants in [restarted, load(&store)] {
            assert!(serves(&grants, &folder, "page.html"));
            assert!(serves(&grants, &file, "page.html"));
        }
    }

    #[test]
    fn a_kept_link_never_reads_a_protected_place() {
        let temp = tempfile::tempdir().unwrap();
        let root = plain_windows_path(fs::canonicalize(temp.path()).unwrap());
        let (keys, store) = (root.join(".ssh"), root.join("links.json"));
        fs::create_dir(&keys).unwrap();
        fs::write(keys.join("id_rsa"), "key").unwrap();
        fs::write(root.join(".env"), "SECRET=1").unwrap();
        let mut grants = Grants::new();
        let page = token_for(&mut grants, &store, Grant::File(root.join("id_rsa")));
        let folder = token_for(&mut grants, &store, Grant::Folder(root.clone()));
        let inside = token_for(&mut grants, &store, Grant::Folder(keys.clone()));
        let key = token_for(&mut grants, &store, Grant::File(keys.join("id_rsa")));
        #[cfg(unix)]
        std::os::unix::fs::symlink(keys.join("id_rsa"), root.join("id_rsa")).unwrap();
        let grants = load(&store);
        assert!(!serves(&grants, &page, "id_rsa"));
        assert!(!serves(&grants, &folder, ".env"));
        assert!(!serves(&grants, &folder, ".ssh/id_rsa"));
        assert!(!serves(&grants, &inside, "id_rsa"));
        assert!(!serves(&grants, &key, "id_rsa"));
    }

    #[test]
    fn a_store_on_disk_is_loaded_on_the_first_link() {
        if std::env::var_os("G44_LINK_LOAD_CHILD").is_some() {
            let temp = tempfile::tempdir().unwrap();
            let folder = plain_windows_path(fs::canonicalize(temp.path()).unwrap());
            let store = store_path();
            fs::create_dir_all(store.parent().unwrap()).unwrap();
            let token = "b".repeat(32);
            let grants = Grants::from([(token.clone(), Grant::Folder(folder.clone()))]);
            fs::write(&store, serde_json::to_vec(&grants).unwrap()).unwrap();
            assert!(matches!(
                grant_for_token(&token),
                Some(Grant::Folder(path)) if path == folder
            ));
            let _ = fs::remove_file(&store);
            return;
        }
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "file_links::registry::tests::a_store_on_disk_is_loaded_on_the_first_link",
            ])
            .env("G44_LINK_LOAD_CHILD", "1")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_one_file_link_refuses_a_symlink_to_another_file() {
        let temp = tempfile::tempdir().unwrap();
        let root = plain_windows_path(fs::canonicalize(temp.path()).unwrap());
        let (page, other, store) = (
            root.join("page.html"),
            root.join("other.pdf"),
            root.join("links.json"),
        );
        fs::write(&page, "page").unwrap();
        fs::write(&other, "pdf").unwrap();
        let mut grants = Grants::new();
        let token = token_for(&mut grants, &store, Grant::File(page.clone()));
        fs::remove_file(&page).unwrap();
        std::os::unix::fs::symlink(&other, &page).unwrap();
        let grants = load(&store);
        assert!(!serves(&grants, &token, "page.html"));
    }

    #[test]
    fn a_failed_save_is_retried_when_the_grant_is_used_again() {
        let temp = tempfile::tempdir().unwrap();
        let root = plain_windows_path(fs::canonicalize(temp.path()).unwrap());
        let store = root.join("links.json");
        fs::create_dir(&store).unwrap();
        let grant = Grant::Folder(root.join("folder"));
        let mut grants = Grants::new();
        let unsaved = AtomicBool::new(false);
        let first = token_for_with_unsaved(&mut grants, &store, grant.clone(), &unsaved);
        assert!(store.is_dir());
        fs::remove_dir(&store).unwrap();
        let second = token_for_with_unsaved(&mut grants, &store, grant, &unsaved);
        assert_eq!(first, second);
        assert!(store.is_file());
    }
}
