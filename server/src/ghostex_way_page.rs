//! The short "How Ghostex works" Live page the desktop opens once onboarding closes
//! (`/api/openGhostexWayPage`, app/onboarding_wrap_up.rs): sessions and chat, coordinators and
//! threads, the Inbox, Live pages, in a few plain lines each.
//!
//! CDXC:Onboarding 2026-12-09 DECISION:
//! User (onboarding v2 brief): "After onboarding closes, open a short Live page that explains the Ghostex way of working: sessions and chat, coordinators and threads, the Inbox, Live pages." Stored once per page revision like the Coordinators v2 numbers page (coordinators/v2_numbers_page.rs), with no session (so no Inbox lists it) and no `awaitsSeen` (so no Mark as read).
//!
//! CDXC:Onboarding 2026-12-09 WHY: not marked `openedFromFile` like the numbers page: that mark makes gxserver pin "Read-only: no agent sent this page" on it (visual_pages/serve.rs), which a new user would read as something broken.

use std::path::Path;
use std::sync::Arc;

use serde_json::{json, Value};

use crate::domain::DomainStateError;
use crate::server::AppState;

pub const GHOSTEX_WAY_PAGE_TITLE: &str = "How Ghostex works";
const GHOSTEX_WAY_PAGE_METADATA_KEY: &str = "ghostexWayPage";
/// Bump whenever the page's text changes so the stored copy is replaced.
const GHOSTEX_WAY_PAGE_REVISION: &str = "2026-12-09-v2";

pub fn ghostex_way_page_html() -> &'static str {
    r##"<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <meta name="ghostex-page" content="v2">
  <title>How Ghostex works</title>
  <style>
    .way-step {
      display: flex;
      flex-direction: column;
      gap: 6px;
      min-width: 0;
    }
    .way-step h3 {
      margin: 0;
    }
    .way-step p {
      margin: 0;
      line-height: 1.55;
    }
    .way-tip {
      margin: 4px 0 0 0;
      font-size: 13px;
      color: var(--gx-muted);
      line-height: 1.5;
    }
  </style>
</head>
<body>
  <gx-page>
    <header>
      <span class="gx-eyebrow">Welcome</span>
      <h1>How Ghostex works</h1>
      <p class="gx-lede">Four ideas you will use every day. Each takes a minute.</p>
    </header>

    <div class="gx-grid" style="--gx-grid-min:280px">
      <div class="gx-card way-step">
        <h3>Sessions and chat</h3>
        <p>Every agent you start is a session in the sidebar. It keeps running in its own terminal, even when you close the window.</p>
        <p>You talk to it in the chat. Switch to the terminal view any time to see exactly what it is doing.</p>
        <p class="way-tip">The New session button starts one.</p>
      </div>
      <div class="gx-card way-step">
        <h3>Coordinators and threads</h3>
        <p>A coordinator is one agent you talk to about a stream of work. It hands each real task to a thread, an ordinary session it starts and briefs.</p>
        <p>The threads work in parallel while the coordinator stays free to talk to you.</p>
        <p class="way-tip">Turn on Coordinator in a new session's setup bar.</p>
      </div>
      <div class="gx-card way-step">
        <h3>The Inbox</h3>
        <p>Anything that needs you lands in the Inbox: a question, an approval, a finished task to look over.</p>
        <p>Answer from there and the agent carries on. You never have to check each session.</p>
        <p class="way-tip">It sits right above the chat box.</p>
      </div>
      <div class="gx-card way-step">
        <h3>Live pages</h3>
        <p>When words are not enough, an agent shows you a Live page like this one: a report, a mockup, or a few options to pick from.</p>
        <p>Pages open in a floating window, and your picks go straight back to the agent.</p>
        <p class="way-tip">Ask any agent for "a Live page" to get one.</p>
      </div>
    </div>

    <div class="gx-callout" style="margin-top:20px">
      Stuck? Ask Ghostex AI from the sidebar's menu. It knows every setting and can change them for you.
    </div>
  </gx-page>
</body>
</html>
"##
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
    let prepared = crate::visual_pages::prepare_page(ghostex_way_page_html(), Path::new("."))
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
