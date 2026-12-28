//! The "How Ghostex works" Live page the desktop opens once onboarding closes
//! (`/api/openGhostexWayPage`, app/onboarding_wrap_up.rs): six real ways to use Ghostex, each a
//! line the user says and the README picture of what comes back. The page is
//! server/assets/ghostex-way/page.html; its `{{img:<name>}}` marks become the pictures beside it.
//! Since 2026-12-12 the desktop draws How Ghostex works itself (apps/desktop/src/app/window/
//! ghostex_way_modal/); this page stays for apps from before that.
//!
//! CDXC:Onboarding 2026-12-09 DECISION:
//! User, on the first version (four plain text cards): "this is ugly as cancer. please look at the github page and use the images there to explain ghostex. Explain how i use it by saying live page to get a report about everything. stuff like that please. make the page more interesting please!!" So the page shows the README's own screenshots (media/readme/gx-readme-*.png, cropped to the window and kept small as webp) under what the user would type ("live page: where is everything?", "show me options"), with a typing chat box and steps that slide in, in the page kit's neutral theme. Supersedes the 2026-12-09 four-card page. Stored once per page revision like the Coordinators v2 numbers page (coordinators/v2_numbers_page.rs), with no session (so no Inbox lists it) and no `awaitsSeen` (so no Mark as read).
//!
//! CDXC:Onboarding 2026-12-09 WHY: not marked `openedFromFile` like the numbers page: that mark makes gxserver pin "Read-only: no agent sent this page" on it (visual_pages/serve.rs), which a new user would read as something broken.

use std::path::Path;
use std::sync::Arc;

use base64::{engine::general_purpose::STANDARD as BASE64_STANDARD, Engine as _};
use serde_json::{json, Value};

use crate::domain::DomainStateError;
use crate::server::AppState;

pub const GHOSTEX_WAY_PAGE_TITLE: &str = "How Ghostex works";
const GHOSTEX_WAY_PAGE_METADATA_KEY: &str = "ghostexWayPage";
/// Bump whenever the page or its pictures change so the stored copy is replaced.
const GHOSTEX_WAY_PAGE_REVISION: &str = "2026-12-09-v3";

const PAGE_TEMPLATE: &str = include_str!("../assets/ghostex-way/page.html");

/// The pictures the page's `{{img:<name>}}` marks stand for.
const PICTURES: [(&str, &[u8]); 6] = [
    (
        "delegate",
        include_bytes!("../assets/ghostex-way/delegate.webp"),
    ),
    (
        "coordinator",
        include_bytes!("../assets/ghostex-way/coordinator.webp"),
    ),
    (
        "page-bank",
        include_bytes!("../assets/ghostex-way/page-bank.webp"),
    ),
    (
        "page-offline",
        include_bytes!("../assets/ghostex-way/page-offline.webp"),
    ),
    ("inbox", include_bytes!("../assets/ghostex-way/inbox.webp")),
    (
        "phones",
        include_bytes!("../assets/ghostex-way/phones.webp"),
    ),
];

/// Returns one onboarding illustration from `PICTURES` as base64 WebP so the desktop modal
/// (`apps/desktop/src/app/window/ghostex_way_modal/`) does not embed a second copy of the same
/// WebP files that gxserver already carries for `/api/openGhostexWayPage`.
pub(crate) fn ghostex_way_asset(name: &str) -> Result<Value, DomainStateError> {
    let Some((_, bytes)) = PICTURES.iter().find(|(key, _)| *key == name) else {
        return Err(DomainStateError {
            code: "invalidRequest",
            message: format!("Unknown Ghostex Way asset: {name}"),
        });
    };
    Ok(json!({
        "name": name,
        "mimeType": "image/webp",
        "bytesBase64": BASE64_STANDARD.encode(bytes),
    }))
}

/// The page with its pictures inlined, so it needs no network and no files beside it.
pub fn ghostex_way_page_html() -> String {
    PICTURES
        .iter()
        .fold(PAGE_TEMPLATE.to_string(), |html, (name, bytes)| {
            html.replace(
                &format!("{{{{img:{name}}}}}"),
                &format!("data:image/webp;base64,{}", BASE64_STANDARD.encode(bytes)),
            )
        })
}

/// Stores the page once per revision and answers where it is, as the numbers page does.
pub(crate) fn open_ghostex_way_page(
    state: &Arc<AppState>,
    db: &rusqlite::Connection,
) -> Result<Value, DomainStateError> {
    let port = state.config.listeners.local.port;
    let answer = |id: &str| {
        json!({
            "id": id,
            "path": format!("/visual/{id}"),
            "url": format!("http://127.0.0.1:{port}/visual/{id}"),
            "title": GHOSTEX_WAY_PAGE_TITLE,
        })
    };
    if let Some(cached) = read_cached_id(db) {
        if crate::visual_pages::page_is_stored(&state.paths.root_dir, &cached) {
            return Ok(answer(&cached));
        }
    }
    let internal = |message: String| DomainStateError {
        code: "internalError",
        message,
    };
    let prepared = crate::visual_pages::prepare_page(&ghostex_way_page_html(), Path::new("."))
        .map_err(|error| internal(format!("Could not prepare the page: {error}")))?;
    let id = crate::visual_pages::publish_system_page(
        state,
        GHOSTEX_WAY_PAGE_TITLE,
        &prepared.html,
        None,
        &[("ghostexWay", json!(true))],
    )
    .map_err(|error| internal(format!("Could not store the page: {error}")))?;
    write_cached_id(db, &id);
    Ok(answer(&id))
}

fn read_cached_id(db: &rusqlite::Connection) -> Option<String> {
    let raw: String = db
        .query_row(
            "SELECT value FROM metadata WHERE key = ?1",
            [GHOSTEX_WAY_PAGE_METADATA_KEY],
            |row| row.get(0),
        )
        .ok()?;
    let value: Value = serde_json::from_str(&raw).ok()?;
    if value.get("revision").and_then(Value::as_str) != Some(GHOSTEX_WAY_PAGE_REVISION) {
        return None;
    }
    value
        .get("id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_string)
}

/// Best effort: without it the page is stored again next time.
fn write_cached_id(db: &rusqlite::Connection, id: &str) {
    let payload = json!({ "revision": GHOSTEX_WAY_PAGE_REVISION, "id": id }).to_string();
    let _ = db.execute(
        r#"
        INSERT INTO metadata (key, value, updatedAt)
        VALUES (?1, ?2, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
        ON CONFLICT(key) DO UPDATE SET value = excluded.value, updatedAt = excluded.updatedAt
        "#,
        rusqlite::params![GHOSTEX_WAY_PAGE_METADATA_KEY, payload],
    );
}
