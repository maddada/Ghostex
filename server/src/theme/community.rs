//! Community themes for Settings > Themes' Community tab and `ghostex theme community`: the
//! catalog's themes as cards (`communityList`), applying one (`communityApply`), which one is on
//! (`applied`), and one picture or artwork (`communityPreview`, `communityArt`, and
//! `communityThumbnail`, the artwork small).
//!
//! CDXC:Theming 2026-11-29 DECISION:
//! User, on the community themes page: "i want the ui for themes to be like the library ... in the same themes page and include the built in themes and community themes as 2 tabs", each card with its picture, name, "by <author>" and Apply or Applied, and "the applied theme shows as Applied on its card in its tab", with the existing Undo line kept. Applying is one `set`, like a built-in theme, so it lands in the theme history and Undo puts back what it replaced. A community theme is applied when its colours are the ones saved now, the way a built-in theme is, and only one theme of the two tabs is applied at a time. Its artwork, checked against the catalog, is kept as the computer's Your image picture (`windowArt: yourImage`), so the window paints it with the code that paints any picture and no artwork has to be built into the app; like any Your image picture it stays on this computer.
//! SEE-ALSO: community_fetch.rs (the catalog and its files), community_rules.rs (what a theme may set), gallery.rs (the built-in themes and `applied`), apps/desktop/src/app/window/settings_modal/tabs/theme/ (the page).

use ghostex_settings_catalog::theme_roles::THEME_ROLES;
use ghostex_settings_catalog::{art_background_defaults, clean_theme_fill, YOUR_IMAGE_ART_ID};
use serde_json::{json, Map, Value};

use super::community_fetch::{self, Catalog, CommunityTheme, FetchError, FileKind};
use super::community_rules::{appearance, art_key};
use super::endpoint::{error, read_settings, set, text};
use super::{gallery, look};
use crate::domain::DomainStateError;
use crate::security::Principal;
use crate::server::AppState;

fn fetch_error(failure: FetchError) -> DomainStateError {
    match failure {
        FetchError::Offline(message) | FetchError::Unavailable(message) => {
            error("dependencyUnavailable", message)
        }
        FetchError::Refused(message) => error("badRequest", message),
    }
}

fn flag(params: &Map<String, Value>, key: &str) -> bool {
    params.get(key).and_then(Value::as_bool) == Some(true)
}

/// What applying `theme` changes, apart from its artwork: its own settings, the clean fill (or
/// `default`) for every theme colour of its appearance it does not set, so a colour an earlier
/// theme set never lingers, and Light for a light theme.
fn own_changes(theme: &CommunityTheme) -> Map<String, Value> {
    let mut changes = Map::new();
    for (key, value) in &theme.settings {
        changes.insert(key.clone(), json!(value));
    }
    let mode = appearance(theme.dark);
    for role in THEME_ROLES {
        let key = format!("{mode}.{}", role.id);
        if !changes.contains_key(&key) {
            changes.insert(key, json!(clean_theme_fill(mode, role.id)));
        }
    }
    if !theme.dark {
        changes.insert("sidebarTheme".into(), json!("plain-light"));
    }
    changes
}

/// `theme` in the shape `gallery::match_score` reads a built-in theme in.
fn as_look(theme: &CommunityTheme) -> Value {
    json!({
        "id": theme.id,
        "name": theme.name,
        "author": theme.author,
        "mode": appearance(theme.dark),
        "changes": own_changes(theme),
    })
}

/// The community themes Ghostex has on hand (no network), as looks `gallery::applied` compares.
pub(crate) fn looks_on_hand(state: &AppState) -> Vec<Value> {
    community_fetch::catalog_on_hand(&state.paths.extensions_dir)
        .map(|catalog| catalog.themes.iter().map(as_look).collect())
        .unwrap_or_default()
}

/// `read`'s `communityApplied`: the community theme the settings show now, or `null`.
pub(crate) fn applied_on_hand(community: &[Value], settings: &Map<String, Value>) -> Value {
    match gallery::applied(settings, community) {
        Some(gallery::Applied::Community(id)) => community
            .iter()
            .find(|look| look["id"] == json!(id))
            .map(|look| json!({ "id": look["id"], "name": look["name"], "author": look["author"] }))
            .unwrap_or(Value::Null),
        _ => Value::Null,
    }
}

async fn load_catalog(state: &AppState, refresh: bool) -> Result<Catalog, DomainStateError> {
    let folder = state.paths.extensions_dir.clone();
    tokio::task::spawn_blocking(move || community_fetch::catalog(&folder, refresh))
        .await
        .map_err(|join| error("internalError", join.to_string()))?
        .map_err(fetch_error)
}

/// The theme with id `wanted`. Only the id names a theme here: a title is whatever its author
/// wrote, so one theme could carry another's id as its title and be applied in its place
/// (security review of PR 878). `ghostex theme community apply <name>` looks the id up itself.
fn find<'a>(catalog: &'a Catalog, wanted: &str) -> Result<&'a CommunityTheme, DomainStateError> {
    let wanted = wanted.trim();
    catalog
        .themes
        .iter()
        .find(|theme| theme.id == wanted)
        .ok_or_else(|| {
            error(
                "notFound",
                format!(
                    "There is no community theme with the id \"{wanted}\". `ghostex theme community` lists them."
                ),
            )
        })
}

fn base64(bytes: &[u8]) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// `communityList`: every community theme as a card (`refresh` fetches the catalog now; `inline`
/// adds each picture's bytes, for a client that can't read this computer's files; `pictures:
/// false` leaves the pictures out and downloads none).
pub(crate) async fn list(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let inline = flag(params, "inline");
    let catalog = load_catalog(state, flag(params, "refresh")).await?;
    let settings = read_settings(state)?;
    // `pictures: false`: the cards without their pictures (`previewPath: null`), for a caller that
    // only wants the names and ids, such as `ghostex theme community apply <name>`.
    let wants_pictures = params.get("pictures").and_then(Value::as_bool) != Some(false);
    let (catalog, pictures) = tokio::task::spawn_blocking(move || {
        let pictures = if wants_pictures {
            community_fetch::ensure_previews(&catalog, inline)
        } else {
            catalog.themes.iter().map(|_| None).collect()
        };
        (catalog, pictures)
    })
    .await
    .map_err(|join| error("internalError", join.to_string()))?;
    let looks: Vec<Value> = catalog.themes.iter().map(as_look).collect();
    let applied = match gallery::applied(&settings, &looks) {
        Some(gallery::Applied::Community(id)) => Some(id),
        _ => None,
    };
    let in_setup = |light: bool| match gallery::applied_in_setup(&settings, &looks, light) {
        Some(gallery::Applied::Community(id)) => Some(id),
        _ => None,
    };
    let (applied_dark, applied_light) = (in_setup(false), in_setup(true));
    let themes: Vec<Value> = catalog
        .themes
        .iter()
        .zip(&looks)
        .zip(pictures)
        .map(|((theme, look), picture)| {
            let file_json = |kind: FileKind| {
                theme.file(kind).map(|file| {
                    let mut value = json!({
                        "url": community_fetch::file_url(&catalog.url, file).ok(),
                        "sha256": file.sha256,
                        "sizeBytes": file.size_bytes,
                    });
                    if kind == FileKind::Artwork {
                        value["downloaded"] = json!(community_fetch::is_kept(theme, kind));
                    }
                    value
                })
            };
            let mut card = json!({
                "id": theme.id,
                "name": theme.name,
                "author": theme.author,
                "description": theme.description,
                "credits": theme.credits,
                "mode": appearance(theme.dark),
                "version": theme.version,
                "sourceUrl": theme.source_url,
                "applied": applied.as_deref() == Some(theme.id.as_str()),
                // Applied in the setup it was made for (the Dark or Light setup's own Applied).
                "appliedInSetup": if theme.dark { &applied_dark } else { &applied_light }
                    .as_deref()
                    == Some(theme.id.as_str()),
                "changes": look["changes"],
                "preview": file_json(FileKind::Preview),
                "previewPath": picture.as_ref().map(|picture| picture.path.to_string_lossy()),
                "artwork": file_json(FileKind::Artwork),
            });
            if inline {
                card["previewBase64"] = json!(picture
                    .as_ref()
                    .and_then(|picture| picture.bytes.as_deref())
                    .map(base64));
            }
            card
        })
        .collect();
    Ok(json!({
        "themes": themes,
        "source": if catalog.from_cache { "cache" } else { "remote" },
        "publishedAt": catalog.published_at,
    }))
}

/// `communityPreview` and `communityArt`: one theme's picture or artwork, downloaded and checked
/// first: its file here, and its bytes with `inline`.
pub(crate) async fn file(
    state: &AppState,
    params: &Map<String, Value>,
    kind: FileKind,
) -> Result<Value, DomainStateError> {
    let catalog = load_catalog(state, false).await?;
    let theme = find(&catalog, text(params, "theme"))?.clone();
    let url = catalog.url.clone();
    let (path, bytes) =
        tokio::task::spawn_blocking(move || community_fetch::ensure_file(&url, &theme, kind, None))
            .await
            .map_err(|join| error("internalError", join.to_string()))?
            .map_err(fetch_error)?;
    let mut answer = json!({ "path": path.to_string_lossy() });
    if flag(params, "inline") {
        answer["bytesBase64"] = json!(base64(&bytes));
    }
    Ok(answer)
}

/// `communityThumbnail`: a small JPEG of one theme's artwork, for the card that draws the theme as a
/// little Ghostex window over it. A client asks for the cards on screen only, because the artwork
/// itself is downloaded for it the first time.
pub(crate) async fn thumbnail(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let catalog = load_catalog(state, false).await?;
    let theme = find(&catalog, text(params, "theme"))?.clone();
    let url = catalog.url.clone();
    let bytes =
        tokio::task::spawn_blocking(move || community_fetch::artwork_thumbnail(&url, &theme))
            .await
            .map_err(|join| error("internalError", join.to_string()))?
            .map_err(fetch_error)?;
    Ok(json!({ "bytesBase64": base64(&bytes) }))
}

/// `communityApply`: community theme `theme` (its id) as one `set`. Its artwork is
/// downloaded and checked first; when that fails nothing is applied.
pub(crate) async fn apply(
    state: &AppState,
    caller: &Principal,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let catalog = load_catalog(state, false).await?;
    let theme = find(&catalog, text(params, "theme"))?.clone();
    let settings = read_settings(state)?;
    let mut changes = own_changes(&theme);
    if theme.artwork.is_some() {
        let url = catalog.url.clone();
        let wanted = theme.clone();
        let (path, _) = tokio::task::spawn_blocking(move || {
            community_fetch::ensure_file(&url, &wanted, FileKind::Artwork, None)
        })
        .await
        .map_err(|join| error("internalError", join.to_string()))?
        .map_err(fetch_error)?;
        for (key, value) in art_background_defaults(theme.dark) {
            if !changes.contains_key(key) {
                changes.insert(key.into(), json!(value));
            }
        }
        changes.insert(art_key(theme.dark).into(), json!(YOUR_IMAGE_ART_ID));
        // `set` copies the picture into Your image's folder and saves that copy's path.
        changes.insert(
            ghostex_settings_catalog::your_image_key(!theme.dark).into(),
            json!(path.to_string_lossy()),
        );
    }
    if theme.dark
        && !changes.contains_key("sidebarTheme")
        && look::current(&settings, "sidebarTheme").as_str() == Some("plain-light")
    {
        changes.insert("sidebarTheme".into(), json!("dark-2"));
    }
    // A light theme fills the Light setup (CDXC:Theming 2026-12-03 in the settings catalog's
    // setups.rs).
    let mut changes =
        ghostex_settings_catalog::setups::setup_changes(&changes, !theme.dark, &settings);
    // A setting this computer's Settings does not show (a platform's own row) is left as it is.
    changes.retain(|key, _| key.contains('.') || look::look_entry(key, &settings).is_ok());
    let mut params = params.clone();
    params.insert("changes".into(), Value::Object(changes));
    let mut answer = set(state, caller, &params).await?;
    answer["theme"] = json!(theme.name);
    answer["author"] = json!(theme.author);
    Ok(answer)
}
