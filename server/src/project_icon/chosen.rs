//! The icon a user gives a project, as the `identityIcon` gxserver stores.
//! SEE-ALSO: packages/gx-protocol/src/project_icon.rs (the format, and why a picture of every choice is stored).

use crate::domain::{DomainRepository, DomainStateError};
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use ghostex_gx_protocol::{project_icon_color, project_icon_id, project_letter, ProjectIconTile};
use serde_json::{json, Map, Value};
use std::sync::OnceLock;

/// The largest picture taken to be shrunk to an icon, in characters of its data URL (8 MB of file).
const MAX_PICTURE_CHARS: usize = 11 * 1024 * 1024;
/// A square PNG this small is stored as it came; a larger one is shrunk.
const SMALL_PICTURE_CHARS: usize = 32 * 1024;
/// The side the stored picture of a letter or an icon is drawn at.
const TILE_SIDE: u32 = 64;
/// A letter or an icon without a colour of its own, readable on a light and on a dark row.
const PLAIN_COLOR: &str = "#808080";

/// `current` with the icon `request` asks for: `{kind: "automatic"}`, `{kind: "letter", color?}`,
/// `{kind: "tabler", icon, color?}`, `{kind: "image", dataUrl}` or `{kind: "keep"}` (the icon it has).
/// Each may also carry `ghostColor`, the project's colour in Gx Air. What else is kept there (an old
/// theme) stays. Empty when nothing is left, which removes the field.
pub(crate) fn identity_icon_with(
    current: Option<&Value>,
    request: &Value,
    name: &str,
) -> Result<Value, DomainStateError> {
    let mut next = kept(current);
    if let Some(color) = request.get("ghostColor").and_then(Value::as_str) {
        next.insert("ghostColor".to_string(), json!(hex_color(color)?));
    }
    let color = match request.get("color").and_then(Value::as_str) {
        Some(color) => Some(hex_color(color)?),
        None => None,
    };
    let icon = match request.get("kind").and_then(Value::as_str) {
        Some("automatic") => return Ok(Value::Object(next)),
        Some("keep") => {
            for key in ["icon", "iconDataUrl"] {
                if let Some(value) = current.and_then(|current| current.get(key)) {
                    next.insert(key.to_string(), value.clone());
                }
            }
            return Ok(Value::Object(next));
        }
        Some("letter") => json!({ "kind": "letter" }),
        Some("tabler") => {
            let id = request
                .get("icon")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let id = project_icon_id(id).ok_or_else(|| {
                DomainStateError::bad_request(format!(
                    "There is no icon \"{id}\". The icons are: {}.",
                    ghostex_gx_protocol::PROJECT_ICON_IDS.join(", ")
                ))
            })?;
            json!({ "kind": "tabler", "icon": id })
        }
        Some("image") => {
            let url = request
                .get("dataUrl")
                .and_then(Value::as_str)
                .unwrap_or_default();
            next.insert("iconDataUrl".to_string(), json!(picture(url)?));
            next.insert("icon".to_string(), json!({ "kind": "image" }));
            return Ok(Value::Object(next));
        }
        _ => {
            return Err(DomainStateError::bad_request(
                "Say which icon: automatic, letter, tabler or image.",
            ))
        }
    };
    let mut icon = icon;
    if let Some(color) = color {
        icon["color"] = json!(color);
    }
    draw_into(&mut next, icon, name);
    Ok(Value::Object(next))
}

fn hex_color(color: &str) -> Result<String, DomainStateError> {
    project_icon_color(color).ok_or_else(|| {
        DomainStateError::bad_request("Give the icon's color as #rrggbb, for example #3f8fc7.")
    })
}

/// The project whose icon `project` shows because it is that project's worktree
/// (gx-core sidebar_view/projects.rs `for_worktree_of`).
pub(crate) fn worktree_project(
    repository: &DomainRepository<'_>,
    project: &Value,
) -> Result<Option<Value>, DomainStateError> {
    match project["worktree"]["parentProjectId"].as_str() {
        Some(parent) if !parent.trim().is_empty() => repository.get_project(parent.trim()),
        _ => Ok(None),
    }
}

/// The `identityIcon` to store with a project's new name: a chosen letter follows it. `None` when
/// the icon stays as it is.
pub(crate) fn identity_icon_renamed(current: Option<&Value>, name: &str) -> Option<Value> {
    let tile = ProjectIconTile::read(current?)?;
    if tile.icon.is_some() {
        return None;
    }
    let mut next = kept(current);
    draw_into(&mut next, current?.get("icon")?.clone(), name);
    Some(Value::Object(next))
}

fn kept(current: Option<&Value>) -> Map<String, Value> {
    let mut kept = current
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    kept.remove("icon");
    kept.remove("iconDataUrl");
    kept
}

/// Stores `icon` with the picture of it. Without a picture (no font to draw a letter with) the
/// clients that only read pictures show what they find in the project's folder.
fn draw_into(next: &mut Map<String, Value>, icon: Value, name: &str) {
    if let Some(url) = ProjectIconTile::from_icon(&icon).and_then(|tile| tile_picture(&tile, name))
    {
        next.insert("iconDataUrl".to_string(), json!(url));
    }
    next.insert("icon".to_string(), icon);
}

/// A user's picture as the small PNG that is stored.
fn picture(url: &str) -> Result<String, DomainStateError> {
    let unusable = || {
        DomainStateError::bad_request(
            "That is not a picture Ghostex can use. Use a PNG, JPEG, WebP or GIF file under 8 MB.",
        )
    };
    if url.len() > MAX_PICTURE_CHARS || !url.starts_with("data:image/") {
        return Err(unusable());
    }
    let bytes = url
        .split_once(";base64,")
        .and_then(|(_, payload)| BASE64.decode(payload).ok())
        .ok_or_else(unusable)?;
    let square = super::pictures::is_whole_square(&bytes);
    if square && url.len() <= SMALL_PICTURE_CHARS && ghostex_gx_protocol::is_space_logo(url) {
        return Ok(url.to_string());
    }
    super::pictures::small_chosen_png(&bytes)
        .map(|png| png_url(&png))
        .filter(|url| url.len() as u64 <= super::MAX_PROJECT_ICON_BYTES * 3 / 2)
        .ok_or_else(unusable)
}

fn png_url(png: &[u8]) -> String {
    format!("data:image/png;base64,{}", BASE64.encode(png))
}

/// The tile as a PNG that reads on a light and on a dark row alike.
fn tile_picture(tile: &ProjectIconTile, name: &str) -> Option<String> {
    let color = tile.color.as_deref().unwrap_or(PLAIN_COLOR);
    let (inside, letter) = match &tile.icon {
        Some(id) => {
            let (_, svg) = GLYPHS.iter().find(|(known, _)| known == id)?;
            let at = svg.find("<svg")? + "<svg".len();
            // Its own size gives way to the place it takes in the tile.
            let body = svg[at..]
                .replacen("width=\"24\" height=\"24\"", "", 1)
                .replace("currentColor", color);
            (
                format!("<svg x=\"6\" y=\"6\" width=\"20\" height=\"20\"{body}"),
                false,
            )
        }
        None => (
            format!(
                "<text x=\"16\" y=\"23\" text-anchor=\"middle\" font-family=\"sans-serif\" font-weight=\"600\" font-size=\"20\" fill=\"{color}\">{}</text>",
                escaped(&project_letter(name))
            ),
            true,
        ),
    };
    let svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 32 32\" width=\"32\" height=\"32\"><rect x=\"1\" y=\"1\" width=\"30\" height=\"30\" rx=\"8\" fill=\"#8c8c96\" fill-opacity=\"0.18\" stroke=\"#8c8c96\" stroke-opacity=\"0.4\"/>{inside}</svg>"
    );
    let options = resvg::usvg::Options {
        fontdb: match letter {
            true => fonts(),
            false => Default::default(),
        },
        ..Default::default()
    };
    if letter && options.fontdb.is_empty() {
        return None;
    }
    let tree = resvg::usvg::Tree::from_str(&svg, &options).ok()?;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(TILE_SIDE, TILE_SIDE)?;
    let scale = TILE_SIDE as f32 / 32.0;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    Some(png_url(&pixmap.encode_png().ok()?))
}

fn escaped(letter: &str) -> String {
    letter
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// The computer's fonts, read when the first letter is drawn.
pub(crate) fn fonts() -> std::sync::Arc<resvg::usvg::fontdb::Database> {
    static FONTS: OnceLock<std::sync::Arc<resvg::usvg::fontdb::Database>> = OnceLock::new();
    FONTS
        .get_or_init(|| {
            let mut fonts = resvg::usvg::fontdb::Database::new();
            fonts.load_system_fonts();
            // `sans-serif` is Arial unless told otherwise, which a Linux server rarely has.
            let has_arial = fonts
                .faces()
                .any(|face| face.families.iter().any(|(name, _)| name == "Arial"));
            let other = fonts
                .faces()
                .find(|face| {
                    face.style == resvg::usvg::fontdb::Style::Normal
                        && face
                            .families
                            .iter()
                            .any(|(name, _)| name.contains("Sans") && !name.contains("Mono"))
                })
                .and_then(|face| Some(face.families.first()?.0.clone()));
            if let (false, Some(other)) = (has_arial, other) {
                fonts.set_sans_serif_family(other);
            }
            std::sync::Arc::new(fonts)
        })
        .clone()
}

macro_rules! glyph {
    ($file:literal) => {
        include_str!(concat!(
            "../../../apps/desktop/assets/modals/space-editor/",
            $file,
            ".svg"
        ))
    };
}

/// The drawings of `PROJECT_ICON_IDS`, the ones the desktop's `SPACE_EDITOR_ICONS` names.
const GLYPHS: &[(&str, &str)] = &[
    ("playerPlay", glyph!("player-play-filled")),
    ("api", glyph!("api")),
    ("archive", glyph!("archive-filled")),
    ("bell", glyph!("bell-filled")),
    ("bolt", glyph!("bolt-filled")),
    ("book", glyph!("book-filled")),
    ("brain", glyph!("brain")),
    ("braces", glyph!("braces")),
    ("brandDocker", glyph!("brand-docker")),
    ("brandGithub", glyph!("brand-github-filled")),
    ("brandPython", glyph!("brand-python")),
    ("brandReact", glyph!("brand-react")),
    ("brandVscode", glyph!("brand-vscode")),
    ("bug", glyph!("bug-filled")),
    ("chartBar", glyph!("chart-bar")),
    ("cloud", glyph!("cloud-filled")),
    ("checklist", glyph!("checklist")),
    ("clock", glyph!("clock-filled")),
    ("code", glyph!("code")),
    ("command", glyph!("command")),
    ("cpu", glyph!("cpu")),
    ("database", glyph!("database-filled")),
    ("deviceDesktop", glyph!("device-desktop-filled")),
    ("deviceLaptop", glyph!("device-laptop")),
    ("download", glyph!("download-filled")),
    ("fileCode", glyph!("file-code-filled")),
    ("fileDiff", glyph!("file-diff-filled")),
    ("fileSearch", glyph!("file-search")),
    ("fileText", glyph!("file-text-filled")),
    ("flask", glyph!("flask-filled")),
    ("folder", glyph!("folder-filled")),
    ("folderOpen", glyph!("folder-open-filled")),
    ("gitBranch", glyph!("git-branch")),
    ("gitCommit", glyph!("git-commit")),
    ("gitMerge", glyph!("git-merge")),
    ("gitPullRequest", glyph!("git-pull-request")),
    ("key", glyph!("key-filled")),
    ("layoutDashboard", glyph!("layout-dashboard-filled")),
    ("link", glyph!("link")),
    ("lock", glyph!("lock-filled")),
    ("messageCircle", glyph!("message-circle-filled")),
    ("package", glyph!("package")),
    ("pencilCode", glyph!("pencil-code")),
    ("refresh", glyph!("refresh")),
    ("robot", glyph!("robot")),
    ("route", glyph!("route")),
    ("rocket", glyph!("rocket")),
    ("search", glyph!("search-filled")),
    ("server", glyph!("server")),
    ("settings", glyph!("settings-filled")),
    ("shieldSearch", glyph!("shield-search")),
    ("sparkles", glyph!("sparkles-filled")),
    ("stack", glyph!("stack-filled")),
    ("terminal", glyph!("terminal-2")),
    ("testPipe", glyph!("test-pipe")),
    ("tool", glyph!("tool")),
    ("upload", glyph!("upload")),
    ("wand", glyph!("wand")),
    ("world", glyph!("world")),
    ("buildingStore", glyph!("building-store")),
    ("leaf", glyph!("leaf")),
    ("map", glyph!("map-2")),
    ("receipt", glyph!("receipt")),
    ("camera", glyph!("camera")),
    ("shoppingCart", glyph!("shopping-cart")),
    ("music", glyph!("music")),
    ("home", glyph!("home")),
    ("star", glyph!("star")),
];
