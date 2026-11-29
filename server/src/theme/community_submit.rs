//! `communitySubmit`: a saved theme (or the look on screen) as a filled-in "Community theme" issue
//! for the Ghostex extensions repository, for Settings > Themes' "Submit to Community themes…"
//! and `ghostex theme submit`.
//!
//! CDXC:Theming 2026-11-29 DECISION:
//! User: "when they submit a theme from the app no need for it to be a PR it can be just an issue posted against ghostex-extensions with the values and preferably a screenshot (their screenshot won't be used just as a preview for me to see before i accept it)". Ghostex opens nothing on its own and posts nothing: it answers a link to the repository's issue form with the theme's name, author line, description, mode and values filled in, which the person opens signed in to GitHub and presses Create on. The values are one `key=value` per line, only what a community theme may carry (community_rules.rs) and only the theme's own appearance, so they always fit in a link and the issue reads like `ghostex theme set`. A link can't carry a picture, so the screenshot is kept as a file here and the app puts it on the clipboard for the person to paste into the form; it is a preview for the reviewer, never the theme's picture. Turning an accepted issue into a catalog entry is the maintainers' job (Ghostex-extensions `tooling/theme-from-issue.mjs`). Supersedes the pull request the community themes page first described.
//! SEE-ALSO: Ghostex-extensions `.github/ISSUE_TEMPLATE/community-theme.yml` (the form and its field ids), community_rules.rs.

use std::path::{Path, PathBuf};

use ghostex_settings_catalog::YOUR_IMAGE_ART_ID;
use serde_json::{json, Map, Value};

use super::community_rules::{self, appearance, art_key};
use super::endpoint::{error, read_settings, text};
use super::look;
use crate::domain::DomainStateError;
use crate::ghostex_cli::settings as catalog;
use crate::server::AppState;

/// The issue form submissions open (its field ids are the link's parameter names).
const ISSUE_FORM_URL: &str = "https://github.com/maddada/Ghostex-extensions/issues/new";
const ISSUE_TEMPLATE: &str = "community-theme.yml";
/// GitHub answers a longer address with an error page.
const MAX_LINK_CHARS: usize = 7_500;
const MAX_SCREENSHOT_BYTES: usize = 8 * 1024 * 1024;
/// How many submission screenshots are kept; older ones are removed.
const KEPT_SCREENSHOTS: usize = 10;

/// One line of the form: `what` names it ("the theme's name"), `missing` is what to say when it
/// is required and empty.
fn one_line(
    params: &Map<String, Value>,
    key: &str,
    what: &str,
    max_chars: usize,
    missing: Option<&str>,
) -> Result<String, DomainStateError> {
    let value = text(params, key);
    if let (true, Some(missing)) = (value.is_empty(), missing) {
        return Err(error("badRequest", missing));
    }
    if value.chars().count() > max_chars {
        return Err(error(
            "badRequest",
            format!("Keep {what} to {max_chars} characters or fewer."),
        ));
    }
    if value.chars().any(char::is_control) {
        return Err(error("badRequest", format!("Keep {what} to one line.")));
    }
    Ok(value.to_string())
}

/// The settings to submit: saved theme `wanted` (its id or name), or the look on screen.
fn source_settings(
    settings: &Map<String, Value>,
    wanted: &str,
) -> Result<Map<String, Value>, DomainStateError> {
    if wanted.is_empty() {
        return Ok(settings.clone());
    }
    let saved = look::current(settings, "savedThemes");
    let field = |entry: &Value, key: &str| {
        entry
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    saved
        .as_array()
        .into_iter()
        .flatten()
        .find(|entry| {
            field(entry, "id") == wanted || field(entry, "name").eq_ignore_ascii_case(wanted)
        })
        .and_then(|entry| entry.get("settings")?.as_object().cloned())
        .ok_or_else(|| {
            error(
                "notFound",
                format!("There is no saved theme \"{wanted}\" under Your themes."),
            )
        })
}

/// A setting's value as a theme writes it.
fn written(value: &Value) -> Option<String> {
    match value {
        Value::Null => None,
        Value::String(text) => Some(text.trim().to_string()),
        Value::Bool(flag) => Some(flag.to_string()),
        other => Some(catalog::format_value(other)),
    }
}

/// The `key=value` lines a theme of this mode carries from `source`: each setting a community
/// theme may set that has a value it may take, then every theme colour of its appearance
/// (`default` where the look sets none).
fn value_lines(source: &Map<String, Value>, dark: bool) -> Vec<(String, String)> {
    let mut lines = Vec::new();
    for (key, _) in community_rules::own_settings(dark) {
        let Some(value) = written(&look::current(source, key)).filter(|value| !value.is_empty())
        else {
            continue;
        };
        if community_rules::allows(key, &value, dark) {
            lines.push(((*key).to_string(), value));
        }
    }
    for (key, role) in community_rules::colour_keys(dark) {
        let saved = look::current(source, &format!("themeRoles.{}.{role}", appearance(dark)));
        let value = saved.as_str().unwrap_or("default").to_string();
        if community_rules::allows(&key, &value, dark) {
            lines.push((key, value));
        }
    }
    lines
}

fn slug(name: &str) -> String {
    let mut slug = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            slug.push(c.to_ascii_lowercase());
        } else if !slug.ends_with('-') && !slug.is_empty() {
            slug.push('-');
        }
    }
    let slug = slug.trim_matches('-').to_string();
    if slug.is_empty() {
        "theme".to_string()
    } else {
        slug.chars().take(40).collect()
    }
}

/// Keeps screenshot `encoded` (base64 of a PNG, JPEG or WebP) as a file under the state folder's
/// `theme-submissions/` and returns it, removing all but the newest few.
fn keep_screenshot(folder: &Path, name: &str, encoded: &str) -> Result<PathBuf, String> {
    use base64::Engine as _;
    let encoded = encoded
        .split_once("base64,")
        .map_or(encoded, |(_, data)| data)
        .trim();
    if encoded.len() > MAX_SCREENSHOT_BYTES / 3 * 4 + 16 {
        return Err("The screenshot is larger than 8 MB.".to_string());
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .map_err(|_| "The screenshot could not be read.".to_string())?;
    if bytes.len() > MAX_SCREENSHOT_BYTES {
        return Err("The screenshot is larger than 8 MB.".to_string());
    }
    let extension = match image::guess_format(&bytes) {
        Ok(image::ImageFormat::Png) => "png",
        Ok(image::ImageFormat::Jpeg) => "jpg",
        Ok(image::ImageFormat::WebP) => "webp",
        _ => return Err("The screenshot is not a PNG, JPEG or WebP picture.".to_string()),
    };
    std::fs::create_dir_all(folder)
        .map_err(|failure| format!("Could not make {}: {failure}", folder.display()))?;
    let path = folder.join(format!(
        "{}-{}.{extension}",
        slug(name),
        chrono::Local::now().format("%Y%m%d-%H%M%S")
    ));
    // The folder and the picture are the person's own: nobody else on the computer reads them,
    // whatever the folder above allows.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let _ = std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o700));
    }
    let written = (|| {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(0o600);
        }
        use std::io::Write as _;
        options.open(&path)?.write_all(&bytes)
    })();
    written
        .map_err(|failure: std::io::Error| format!("Could not keep the screenshot: {failure}"))?;
    let mut kept: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| Some((entry.metadata().ok()?.modified().ok()?, entry.path())))
        .collect();
    kept.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, old) in kept.into_iter().skip(KEPT_SCREENSHOTS) {
        let _ = std::fs::remove_file(old);
    }
    Ok(path)
}

/// `communitySubmit`: the link that opens the filled-in issue form for saved theme `savedTheme`
/// (the look on screen without it), with `name`, `author` and `about`; `mode` (`dark` or `light`)
/// says which appearance to submit when the look follows the system; `screenshotBase64` is kept
/// as a file to paste or drag into the form.
pub(crate) async fn submit(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let name = one_line(
        params,
        "name",
        "the theme's name",
        60,
        Some("Give the theme a name."),
    )?;
    let author = one_line(
        params,
        "author",
        "your name",
        60,
        Some("Give your name, as the theme's card should show it."),
    )?;
    let about = one_line(params, "about", "the description", 200, None)?;
    let settings = read_settings(state)?;
    let source = source_settings(&settings, text(params, "savedTheme"))?;
    let dark = match text(params, "mode") {
        "dark" => true,
        "light" => false,
        "" => look::current(&source, "sidebarTheme").as_str() != Some("plain-light"),
        other => {
            return Err(error(
                "badRequest",
                format!("\"{other}\" is not a mode: give dark or light."),
            ))
        }
    };
    let lines = value_lines(&source, dark);
    let values_text = lines
        .iter()
        .map(|(key, value)| format!("{key}={value}"))
        .collect::<Vec<_>>()
        .join("\n");
    let title = format!("Community theme: {name}");
    let link = url::Url::parse_with_params(
        ISSUE_FORM_URL,
        [
            ("template", ISSUE_TEMPLATE),
            ("title", title.as_str()),
            ("theme-name", name.as_str()),
            ("theme-author", author.as_str()),
            ("theme-about", about.as_str()),
            ("theme-mode", appearance(dark)),
            ("theme-values", values_text.as_str()),
        ],
    )
    .map_err(|failure| error("internalError", failure.to_string()))?;
    if link.as_str().len() > MAX_LINK_CHARS {
        return Err(error(
            "badRequest",
            "This theme's values are too long to fit in a link to GitHub.",
        ));
    }
    // The person's own picture can't ride in the link either: its file, to drag into the form.
    let artwork_path = (look::current(&source, art_key(dark)).as_str() == Some(YOUR_IMAGE_ART_ID))
        .then(|| {
            let saved = look::current(&source, ghostex_settings_catalog::your_image_key(!dark));
            super::art::kept_your_image(saved.as_str().unwrap_or_default()).ok()
        })
        .flatten();
    let screenshot = text(params, "screenshotBase64").to_string();
    let screenshot_path = if screenshot.is_empty() {
        None
    } else {
        let folder = state.paths.app_state_dir.join("theme-submissions");
        let name = name.clone();
        Some(
            tokio::task::spawn_blocking(move || keep_screenshot(&folder, &name, &screenshot))
                .await
                .map_err(|join| error("internalError", join.to_string()))?
                .map_err(|message| error("badRequest", message))?,
        )
    };
    Ok(json!({
        "issueUrl": link.as_str(),
        "title": title,
        "mode": appearance(dark),
        "valuesText": values_text,
        "screenshotPath": screenshot_path.map(|path| path.to_string_lossy().into_owned()),
        "artworkPath": artwork_path.map(|path| path.to_string_lossy().into_owned()),
    }))
}
