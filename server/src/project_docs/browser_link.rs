//! A browser link for a file a session's chat links to (`browserLink`): the address the desktop's
//! Embedded and External Browser rows, a click on an HTML, SVG or PDF link, Ghostex web and the
//! phone's hold menu open, from the computer that has the file.
//!
//! CDXC:SessionChat 2026-12-05 DECISION:
//! User picked on the HTML links page (Q465 to Q470): a click on an .html link in chat opens it in the browser right away, and HTML gets its own row in Settings > File opening set to Browser; the browser is where web links open (Settings > Browser > Open links in); the link's menu gets Open in Embedded Browser and Open in External Browser on top, as a web link's menu has; HTML, SVG and PDF follow the click rule, and "other formats also that make sense to open there my friend should get open in browser and open in embeded browser"; the 2 MB notice becomes "File too big for Files" with an Open in VS Code button; the phone's hold menu gets Open in Browser, shown in its Web preview. One link serves every client, from this computer or from another one through its connection, so a page's scripts, styles, pictures and fonts beside it load the same everywhere (a plain `file://` address only works on the same computer and blocks module scripts).
//! SEE-ALSO: packages/gx-chat-core/src/composer/reference_pills.rs (`opens_in_browser`, the same kinds), server/src/file_links/ (what the link serves), apps/desktop/src/app/session_chat/file_open.rs, apps/gpui-web/src/app/chat_host.rs, apps/mobile/app/src/docs/openComputerFile.ts.
//!
//! CDXC:SessionChat 2026-12-05 WHY:
//! A file inside the project gets the project's folder link, as Files' Open in Browser does. A file outside it opens only when the session's chat names it (the rule `chat_file.rs` keeps for Files), and a page that loads files beside it (HTML, SVG, Markdown) gets a link to its own folder and below, the folder rule Files' HTML viewer has (CDXC:Docs 2026-11-14 in html-viewer.tsx); every other kind, and a page sitting right in the home folder or a top-level folder, gets a link to that one file.

use std::path::{Path, PathBuf};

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
    "m4a", "wav", "ogg", "oga", "opus", "flac",
];

/// Why an outside file the chat does not name gets no link.
pub const BROWSER_LINK_NOT_NAMED: &str =
    "Ghostex opens a file outside the project only when this session's chat links to it.";

/// Pages that load files beside them, so their link covers their folder.
const PAGE_EXTENSIONS: &[&str] = &["html", "htm", "svg", "md", "markdown", "mdx"];

/// A `browserLink` request: the path as the client names it (absolute, from the home folder, or
/// relative to the project), and the session whose chat names it.
pub struct BrowserLinkRequest {
    pub request_id: String,
    pub project_id: String,
    pub session_id: String,
    pub path: String,
}

/// What a `browserLink` path is, once resolved against the project.
pub enum BrowserLinkTarget {
    /// A file under the project's folder: its folder link.
    Inside { root: PathBuf, relative: String },
    /// A file outside it, served only when the chat names `named` (the path as asked) and, when
    /// `asked` (the same path, absolute) is itself a link, the file it points at too.
    Outside {
        file: PathBuf,
        named: String,
        asked: String,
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
    })
}

/// Whether a browser shows a file of this name well.
pub fn opens_in_browser(path: &Path) -> bool {
    BROWSER_EXTENSIONS.contains(&lowercase_extension(path).as_str())
}

fn lowercase_extension(path: &Path) -> String {
    path.extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
}

/// Resolves `path` against the project folder `project_path`.
pub fn browser_link_target(project_path: &str, path: &str) -> Result<BrowserLinkTarget, String> {
    if path.is_empty() || path.contains('\0') {
        return Err("Select a file to open.".to_string());
    }
    if is_network_or_device_path(path) {
        return Err(CHAT_FILE_NETWORK_PATH.to_string());
    }
    let root = std::fs::canonicalize(project_path)
        .map_err(|_| "The active project root is unavailable.".to_string())?;
    let asked = expanded_chat_file_path(path);
    let asked = if asked.is_absolute() {
        asked
    } else {
        root.join(asked)
    };
    let file = std::fs::canonicalize(&asked)
        .map_err(|_| "That file is not on the session computer any more.".to_string())?;
    if !file.is_file() {
        return Err("That path is not a file.".to_string());
    }
    if !opens_in_browser(&file) {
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
            asked: asked.to_string_lossy().into_owned(),
        }),
    }
}

/// The answer to a `browserLink` request: `{linkPath}` or `{error}`. `named` says whether the
/// chat names an outside file (ignored for a file inside the project).
pub fn browser_link_answer(
    request: &BrowserLinkRequest,
    target: Result<BrowserLinkTarget, String>,
    named: bool,
) -> Value {
    let mut answer = json!({
        "action": BROWSER_LINK_ACTION,
        "requestId": request.request_id,
    });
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
    match link {
        Ok(link) => answer["linkPath"] = json!(link),
        Err(error) => answer["error"] = json!(error),
    }
    answer
}

/// A page gets its own folder unless that folder is the home folder, holds it, or sits right
/// under the top of the disk; everything else gets the one file.
fn outside_link(file: &Path) -> Result<String, String> {
    let page = PAGE_EXTENSIONS.contains(&lowercase_extension(file).as_str());
    if let (true, Some(folder), Some(name)) = (page, file.parent(), file.file_name()) {
        let home = crate::paths::get_gxserver_paths(None).home_dir;
        let home = std::fs::canonicalize(&home).unwrap_or(home);
        let deep_enough = folder
            .components()
            .filter(|component| matches!(component, std::path::Component::Normal(_)))
            .count()
            >= 2;
        if deep_enough && !home.starts_with(folder) {
            return crate::file_links::folder_link_path(folder, &name.to_string_lossy());
        }
    }
    crate::file_links::browser_file_link_path(file)
}
