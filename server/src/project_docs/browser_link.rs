//! A browser link for a file a session's chat links to (`browserLink`): the address the desktop's
//! Embedded and External Browser rows, a click on an HTML, SVG or PDF link, Ghostex web and the
//! phone's hold menu open, from the computer that has the file.
//!
//! CDXC:SessionChat 2026-12-05 DECISION:
//! User picked on the HTML links page (Q465 to Q470): a click on an .html link in chat opens it in the browser right away, and HTML gets its own row in Settings > File opening set to Browser; the browser is where web links open (Settings > Browser > Open links in); the link's menu gets Open in Embedded Browser and Open in External Browser on top, as a web link's menu has; HTML, SVG and PDF follow the click rule, and "other formats also that make sense to open there my friend should get open in browser and open in embeded browser"; the 2 MB notice becomes "File too big for Files" with an Open in VS Code button; the phone's hold menu gets Open in Browser, shown in its Web preview. One link serves every client, from this computer or from another one through its connection, so a page's scripts, styles, pictures and fonts beside it load the same everywhere (a plain `file://` address only works on the same computer and blocks module scripts).
//! SEE-ALSO: packages/gx-chat-core/src/composer/reference_pills.rs (`opens_in_browser`, the same kinds), server/src/file_links/ (what the link serves), apps/desktop/src/app/session_chat/file_open.rs, apps/gpui-web/src/app/chat_host.rs, apps/mobile/app/src/docs/openComputerFile.ts.
//!
//! CDXC:SessionChat 2026-12-05 WHY:
//! A browser link opens with no gxserver token and can be copied, so only the user's own apps make one (an agent's session token is refused), and it reaches as little as it can. A file inside the project gets the project's folder link, as Files' Open in Browser does. A file outside it opens for a phone only when the session's chat names it (the rule `chat_file.rs` keeps for Files: a phone's device token never counts as this computer's, and the phone app and its SSH bridge both mark their calls `chatOnly`, since a phone set up over SSH alone calls with this computer's own token), and for an agent's `ghostex` in a Ghostex terminal the same way; the desktop and web apps on this computer's token (here, or a connected computer's desktop) open any file they are asked to, since the person chose it (`ghostex open`, a terminal link, a chat link) and that token already reaches every file here. An outside page that loads files beside it (HTML, SVG, Markdown) gets a link to its own folder and below, the folder rule Files' HTML viewer has (CDXC:Docs 2026-11-14 in html-viewer.tsx), only when that folder is a folder of its own: never a hidden file or a folder with a hidden part (`~/.config/…`, `~/.local/share/…`), the home folder or one right under it (`~/Downloads`, `~/Desktop`, `~/Documents`), anything in `~/Library` or `~/AppData`, a temp folder itself (`/tmp`, `/var/tmp`, the system's temp folder) or a folder right under the top of the disk. Every other file gets a link to that one file (Neon review of PR #1197: a folder link for `~/Downloads` or `~/.config` read everything in it).
//!
//! CDXC:Docs 2026-12-30 DECISION:
//! User (Q3770), asked whether Download may also fetch documents and ZIPs from folders outside a chat's project: "yes", with the page's limits: the phone only files the chat itself links, checked here; the user's other computers any file of these kinds; keys, sign-ins, Ghostex's own data, private lock links and network addresses stay closed. So `download` widens only the kinds ([`downloads_only`]); who may ask, the chat rule, a link's real target and the closed places are the browser link's own.

use std::path::{Path, PathBuf};

use ghostex_paths::chat_link::{find_elided_absolute_path, find_relative_chat_link, FoundChatLink};

use serde_json::{json, Map, Value};

use super::*;

/// The action that asks for a browser link.
pub const BROWSER_LINK_ACTION: &str = "browserLink";

/// The kinds a browser shows well: pages, PDFs, pictures, plain text and data, video and audio.
/// Code, archives and other app files stay out (a browser shows code as one long text or
/// downloads the file).
const BROWSER_EXTENSIONS: &[&str] = &[
    "html", "htm", "svg", "pdf", "md", "markdown", "mdx", "txt", "log", "csv", "json", "xml",
    "png", "jpg", "jpeg", "gif", "webp", "avif", "bmp", "ico", "mp4", "m4v", "webm", "ogv", "mp3",
    "m4a", "wav", "ogg", "oga", "opus", "flac", "aac",
];

/// Why an outside file the chat does not name gets no link.
pub const BROWSER_LINK_NOT_NAMED: &str =
    "Ghostex opens a file outside the project only when this session's chat links to it.";

/// Why a caller that is not one of the user's own apps gets no link.
pub const BROWSER_LINK_NOT_YOURS: &str = "Only your own Ghostex apps can open files in a browser.";

/// Pages that load files beside them, so their link covers their folder.
const PAGE_EXTENSIONS: &[&str] = &["html", "htm", "svg", "md", "markdown", "mdx"];

/// A `browserLink` request: the path as the client names it (absolute, from the home folder, or
/// relative to the project), and the session whose chat names it.
pub struct BrowserLinkRequest {
    pub request_id: String,
    pub project_id: String,
    pub session_id: String,
    pub path: String,
    /// Set by the phone app and its SSH bridge: the chat rule applies whoever's token carried it.
    pub chat_only: bool,
    /// Set by a Download: documents, archives and installers get a link too.
    pub download: bool,
}

/// The parameter the phone app and its SSH bridge set on their browser link calls.
pub const BROWSER_LINK_CHAT_ONLY: &str = "chatOnly";

/// The parameter a Download sets on its browser link calls. A Ghostex from before it answers as if
/// it wasn't there: these kinds are refused.
pub const BROWSER_LINK_DOWNLOAD: &str = "download";

/// What a `browserLink` path is, once resolved against the project.
pub enum BrowserLinkTarget {
    /// A file under the project's folder: its folder link.
    Inside { root: PathBuf, relative: String },
    /// A file outside it, served only when the chat names `named` (the path as asked) and
    /// `target` (its real path, when that is another one). One check for every way a chat writes a
    /// path. Links among the folders above (macOS's `/tmp` is `/private/tmp`) are left alone.
    Outside {
        file: PathBuf,
        named: String,
        target: Option<String>,
    },
}

/// `Some` when `params` asks for a browser link.
pub fn browser_link_request(params: &Map<String, Value>) -> Option<BrowserLinkRequest> {
    if string_param(params, "action").as_deref() != Some(BROWSER_LINK_ACTION) {
        return None;
    }
    let text = |key: &str| {
        string_param(params, key)
            .unwrap_or_default()
            .trim()
            .to_string()
    };
    Some(BrowserLinkRequest {
        request_id: text("requestId"),
        project_id: text("projectId"),
        session_id: text("sessionId"),
        path: text("path"),
        chat_only: params
            .get(BROWSER_LINK_CHAT_ONLY)
            .and_then(Value::as_bool)
            .unwrap_or(false),
        download: params
            .get(BROWSER_LINK_DOWNLOAD)
            .and_then(Value::as_bool)
            .unwrap_or(false),
    })
}

/// Whether a browser shows a file of this name well.
pub fn opens_in_browser(path: &Path) -> bool {
    BROWSER_EXTENSIONS.contains(&lowercase_extension(path).as_str())
}

/// Whether a file of this name is a document, an archive or an installer, which only a Download
/// asks for.
fn downloads_only(path: &Path) -> bool {
    use ghostex_gx_chat_core::transcript::media_files::document_or_archive_noun;
    document_or_archive_noun(&path.to_string_lossy()).is_some()
}

fn lowercase_extension(path: &Path) -> String {
    path.extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
}

/// Resolves `path` against the project folder `project_path`, and a relative path that is not
/// there against the session's `working_directory` too, or as a shortened `.../x` path
/// (CDXC:SessionChat 2026-12-11 in packages/paths/src/chat_link.rs, GitHub #1562).
pub fn browser_link_target(
    project_path: &str,
    working_directory: Option<&str>,
    path: &str,
    download: bool,
) -> Result<BrowserLinkTarget, String> {
    if path.is_empty() || path.contains('\0') {
        return Err("Select a file to open.".to_string());
    }
    if is_network_or_device_path(path) {
        return Err(CHAT_FILE_NETWORK_PATH.to_string());
    }
    let root = ghostex_paths::chat_link::real_path(Path::new(project_path))
        .ok_or_else(|| "The active project root is unavailable.".to_string())?;
    let asked = expanded_chat_file_path(path);
    let found = if asked.is_absolute() {
        let shortened = asked.to_string_lossy().into_owned();
        FoundChatLink::at(asked).or_else(|| find_elided_absolute_path(&shortened))
    } else {
        let mut bases = vec![root.clone()];
        bases.extend(
            working_directory
                .map(PathBuf::from)
                .filter(|folder| folder.is_absolute() && folder != &root),
        );
        find_relative_chat_link(path, &bases)
    };
    let found =
        found.ok_or_else(|| "That file is not on the session computer any more.".to_string())?;
    let target = found
        .leads_elsewhere()
        .then(|| found.real.to_string_lossy().into_owned());
    let file = found.real;
    if !file.is_file() {
        return Err("That path is not a file.".to_string());
    }
    // Asked of the real file, so a link's own name can't pass one kind off as another.
    if !opens_in_browser(&file) && !(download && downloads_only(&file)) {
        return Err("A browser can't show this kind of file.".to_string());
    }
    match file.strip_prefix(&root) {
        Ok(relative) => Ok(BrowserLinkTarget::Inside {
            relative: relative.to_string_lossy().replace('\\', "/"),
            root,
        }),
        // A relative path that climbs out of the project counts as the chat's own path too.
        Err(_) => Ok(BrowserLinkTarget::Outside {
            file,
            named: path.to_string(),
            target,
        }),
    }
}

/// The answer for a caller that may not make browser links.
pub fn browser_link_refused(request: &BrowserLinkRequest) -> Value {
    json!({
        "action": BROWSER_LINK_ACTION,
        "requestId": request.request_id,
        "error": BROWSER_LINK_NOT_YOURS,
    })
}

/// The answer to a `browserLink` request: `{linkPath}` or `{error}`. `named` says whether the
/// chat names an outside file (ignored for a file inside the project).
pub fn browser_link_answer(
    request: &BrowserLinkRequest,
    target: Result<BrowserLinkTarget, String>,
    named: bool,
) -> Value {
    let link = target.and_then(|target| match target {
        // A file in a hidden folder of the project (`.github/x.html`), which folder links never
        // serve, gets a link to that one file.
        BrowserLinkTarget::Inside { root, relative }
            if relative.split('/').any(|part| part.starts_with('.')) =>
        {
            crate::file_links::browser_file_link_path(&root.join(&relative))
        }
        BrowserLinkTarget::Inside { root, relative } => {
            crate::file_links::folder_link_path(&root, &relative)
        }
        BrowserLinkTarget::Outside { .. } if !named => Err(BROWSER_LINK_NOT_NAMED.to_string()),
        BrowserLinkTarget::Outside { file, .. } => outside_link(&file),
    });
    one_file_link_answer(request, link)
}

/// The answer that hands out `link`, or says why there is none.
pub(crate) fn one_file_link_answer(
    request: &BrowserLinkRequest,
    link: Result<String, String>,
) -> Value {
    let mut answer = json!({
        "action": BROWSER_LINK_ACTION,
        "requestId": request.request_id,
    });
    match link {
        Ok(link) => answer["linkPath"] = json!(link),
        Err(error) => answer["error"] = json!(error),
    }
    answer
}

/// A page gets its own folder when [`own_folder`] says it is one; everything else gets the one
/// file, a page in the agents' folder too: other chats' files lie beside it.
fn outside_link(file: &Path) -> Result<String, String> {
    let page = PAGE_EXTENSIONS.contains(&lowercase_extension(file).as_str());
    if let (true, Some(folder), Some(name)) = (page, file.parent(), file.file_name()) {
        let name = name.to_string_lossy();
        let shared =
            || crate::library::is_in_agents_folder(&crate::paths::get_gxserver_paths(None), folder);
        if !name.starts_with('.') && own_folder(folder) && !shared() {
            return crate::file_links::folder_link_path(folder, &name);
        }
    }
    crate::file_links::browser_file_link_path(file)
}

/// Whether `folder` (a real path) is a folder of its own that a page's link may cover, not a
/// hidden, shared or broad one.
fn own_folder(folder: &Path) -> bool {
    let real = |path: PathBuf| std::fs::canonicalize(&path).unwrap_or(path);
    let normal_parts = |path: &Path| {
        path.components()
            .filter_map(|component| match component {
                std::path::Component::Normal(part) => Some(part.to_string_lossy().into_owned()),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let parts = normal_parts(folder);
    if parts.len() < 2 || parts.iter().any(|part| part.starts_with('.')) {
        return false;
    }
    let home = real(crate::paths::get_gxserver_paths(None).home_dir);
    if home.starts_with(folder) {
        return false;
    }
    if let Ok(below_home) = folder.strip_prefix(&home) {
        let below_home = normal_parts(below_home);
        let shared = below_home.first().is_some_and(|first| {
            first.eq_ignore_ascii_case("Library") || first.eq_ignore_ascii_case("AppData")
        });
        if below_home.len() < 2 || shared {
            return false;
        }
    }
    let temp_folders = [
        PathBuf::from("/tmp"),
        PathBuf::from("/private/tmp"),
        PathBuf::from("/var/tmp"),
        PathBuf::from("/private/var/tmp"),
        std::env::temp_dir(),
    ];
    !temp_folders
        .into_iter()
        .any(|temp| folder == temp || folder == real(temp))
}
