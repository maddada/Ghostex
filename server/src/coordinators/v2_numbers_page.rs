//! The shipped plain-language "Look at the numbers" Live page for Coordinators v2.
//!
//! Opened from the "Meet Coordinators v2" modal a v1 coordinator's chip opens
//! (`/api/openCoordinatorsV2NumbersPage`). Uses pure monochrome neutral tokens, zero em dashes,
//! zero theme-name mentions, plain everyday words, and real measured before-and-after
//! trial numbers (with dollar costs explicitly marked as estimates).

use std::path::Path;
use std::sync::Arc;

use serde_json::{json, Value};

use crate::domain::DomainStateError;
use crate::server::AppState;

pub const NUMBERS_PAGE_TITLE: &str = "Coordinators v2: look at the numbers";
const NUMBERS_PAGE_METADATA_KEY: &str = "coordinatorV2NumbersPage";
/// Bump whenever the shipped numbers HTML text changes so cached pages refresh cleanly.
const NUMBERS_PAGE_REVISION: &str = "2026-12-07-v1";

pub fn numbers_page_html() -> &'static str {
    r##"<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <meta name="ghostex-page" content="v2">
  <title>Coordinators v2: look at the numbers</title>
  <style>
    .cv2-section {
      margin-top: 32px;
    }
    .cv2-section > h2 {
      margin-bottom: 6px;
    }
    .cv2-lead {
      color: var(--gx-muted);
      margin-top: 0;
      margin-bottom: 14px;
      line-height: 1.55;
      font-size: 14px;
    }
    .cv2-pick {
      display: inline-block;
      font-size: 12px;
      font-weight: 500;
      color: var(--gx-muted);
      border: 1px solid var(--gx-line-strong, var(--gx-line));
      border-radius: 999px;
      padding: 2px 10px;
      margin-bottom: 10px;
      white-space: nowrap;
      flex: none;
    }
    .cv2-stats {
      display: grid;
      grid-template-columns: repeat(auto-fit, minmax(min(100%, 155px), 1fr));
      gap: 10px;
      margin-top: 14px;
    }
    .cv2-stat {
      min-width: 0;
      padding: 14px;
      border-radius: 12px;
      border: 1px solid var(--gx-line);
      background: var(--gx-surface);
      display: flex;
      flex-direction: column;
      gap: 3px;
    }
    .cv2-stat-num {
      font-size: 24px;
      line-height: 1.15;
      font-weight: 600;
      color: var(--gx-fg);
    }
    .cv2-stat-label {
      font-size: 12.5px;
      font-weight: 600;
      color: var(--gx-fg);
      line-height: 1.35;
    }
    .cv2-stat-sub {
      font-size: 12px;
      color: var(--gx-muted);
      line-height: 1.35;
    }
    .cv2-ba {
      display: grid;
      grid-template-columns: repeat(auto-fit, minmax(min(100%, 260px), 1fr));
      gap: 12px;
      margin-top: 10px;
    }
    .cv2-ba-box {
      min-width: 0;
      padding: 14px 16px;
      border-radius: 12px;
      border: 1px solid var(--gx-line);
      background: var(--gx-surface);
    }
    .cv2-ba-box.after {
      border-color: var(--gx-line-strong, var(--gx-line));
    }
    .cv2-ba-label {
      font-size: 11px;
      font-weight: 600;
      letter-spacing: 0.06em;
      text-transform: uppercase;
      color: var(--gx-muted);
      margin: 0 0 6px 0;
    }
    .cv2-ba-box p {
      margin: 0;
      font-size: 13.5px;
      line-height: 1.5;
      color: var(--gx-fg);
    }
    .cv2-chart {
      display: flex;
      flex-direction: column;
      gap: 16px;
      margin-top: 12px;
    }
    .cv2-chart-row {
      display: flex;
      flex-direction: column;
      gap: 6px;
      min-width: 0;
    }
    .cv2-chart-top {
      display: flex;
      flex-wrap: wrap;
      justify-content: space-between;
      align-items: baseline;
      gap: 4px 12px;
      font-size: 13.5px;
    }
    .cv2-chart-name {
      font-weight: 600;
      color: var(--gx-fg);
      min-width: 0;
    }
    .cv2-chart-delta {
      font-size: 12px;
      color: var(--gx-muted);
      white-space: nowrap;
      flex: none;
    }
    .cv2-bar-line {
      display: grid;
      grid-template-columns: 4.2em minmax(0, 1fr) minmax(6.2em, auto);
      align-items: center;
      gap: 10px;
      font-size: 12.5px;
    }
    .cv2-bar-tag {
      color: var(--gx-muted);
      white-space: nowrap;
    }
    .cv2-bar-track {
      min-width: 0;
      height: 10px;
      border-radius: 999px;
      background: var(--gx-bg);
      border: 1px solid var(--gx-line);
      overflow: hidden;
    }
    .cv2-bar-fill {
      height: 100%;
      border-radius: 999px;
      background: var(--gx-muted);
      opacity: 0.45;
    }
    .cv2-bar-fill.v2 {
      background: var(--gx-fg);
      opacity: 0.84;
    }
    .cv2-bar-val {
      text-align: right;
      color: var(--gx-muted);
      white-space: nowrap;
    }
    .cv2-kv-list {
      display: flex;
      flex-direction: column;
      gap: 8px;
      margin-top: 10px;
    }
    .cv2-kv-row {
      display: flex;
      flex-wrap: wrap;
      align-items: baseline;
      justify-content: space-between;
      gap: 4px 12px;
      padding: 10px 12px;
      border-radius: 10px;
      border: 1px solid var(--gx-line);
      background: var(--gx-bg);
      font-size: 13px;
    }
    .cv2-kv-row strong {
      color: var(--gx-fg);
      font-weight: 600;
    }
    .cv2-kv-row span {
      color: var(--gx-muted);
    }
    .cv2-note {
      margin-top: 12px;
      font-size: 12.5px;
      line-height: 1.5;
      color: var(--gx-muted);
    }
  </style>
</head>
<body>
  <gx-page>
    <header style="margin-bottom:20px;">
      <h1 style="margin:0 0 6px 0;">Coordinators v2: look at the numbers</h1>
      <p class="cv2-lead" style="margin:0;">Real before-and-after measurements from side-by-side trials comparing v1 and v2 coordinators on the same projects and models.</p>
    </header>
    <div class="cv2-stats">
      <div class="cv2-stat">
        <span class="cv2-stat-num">68%</span>
        <span class="cv2-stat-label">Fewer coordinator tokens</span>
        <span class="cv2-stat-sub">1.48M vs 4.64M in 11-task trial</span>
      </div>
      <div class="cv2-stat">
        <span class="cv2-stat-num">100%</span>
        <span class="cv2-stat-label">Active tasks tracked</span>
        <span class="cv2-stat-sub">Up from 15% (3/8) in v1</span>
      </div>
      <div class="cv2-stat">
        <span class="cv2-stat-num">0</span>
        <span class="cv2-stat-label">Broken pages slipped through</span>
        <span class="cv2-stat-sub">5 rough helper drafts caught</span>
      </div>
      <div class="cv2-stat">
        <span class="cv2-stat-num">76%</span>
        <span class="cv2-stat-label">Shorter rulebook</span>
        <span class="cv2-stat-sub">1,989 vs 8,205 words</span>
      </div>
    </div>

    <section class="cv2-section">
      <h2>11-task side-by-side trial</h2>
      <p class="cv2-lead">
        Both runs used the same model and finished all 11 of 11 deliverables with a passing build. Routine tracking, page forwarding, and quiet finishes moved from the coordinator's chat into Ghostex itself.
      </p>
      <div class="gx-card">
        <div class="cv2-chart">
          <div class="cv2-chart-row">
            <div class="cv2-chart-top">
              <span class="cv2-chart-name">Total coordinator tokens</span>
              <span class="cv2-chart-delta">68% fewer</span>
            </div>
            <div class="cv2-bar-line">
              <span class="cv2-bar-tag">v1</span>
              <div class="cv2-bar-track"><div class="cv2-bar-fill" style="width:100%"></div></div>
              <span class="cv2-bar-val">4.64M</span>
            </div>
            <div class="cv2-bar-line">
              <span class="cv2-bar-tag">v2</span>
              <div class="cv2-bar-track"><div class="cv2-bar-fill v2" style="width:31.9%"></div></div>
              <span class="cv2-bar-val">1.48M</span>
            </div>
          </div>

          <div class="cv2-chart-row">
            <div class="cv2-chart-top">
              <span class="cv2-chart-name">Peak coordinator memory</span>
              <span class="cv2-chart-delta">41% lighter (~50k saved)</span>
            </div>
            <div class="cv2-bar-line">
              <span class="cv2-bar-tag">v1</span>
              <div class="cv2-bar-track"><div class="cv2-bar-fill" style="width:100%"></div></div>
              <span class="cv2-bar-val">121k tokens</span>
            </div>
            <div class="cv2-bar-line">
              <span class="cv2-bar-tag">v2</span>
              <div class="cv2-bar-track"><div class="cv2-bar-fill v2" style="width:58.7%"></div></div>
              <span class="cv2-bar-val">71k tokens</span>
            </div>
          </div>

          <div class="cv2-chart-row">
            <div class="cv2-chart-top">
              <span class="cv2-chart-name">Coordinator wake-ups</span>
              <span class="cv2-chart-delta">57% fewer</span>
            </div>
            <div class="cv2-bar-line">
              <span class="cv2-bar-tag">v1</span>
              <div class="cv2-bar-track"><div class="cv2-bar-fill" style="width:100%"></div></div>
              <span class="cv2-bar-val">14 wake-ups</span>
            </div>
            <div class="cv2-bar-line">
              <span class="cv2-bar-tag">v2</span>
              <div class="cv2-bar-track"><div class="cv2-bar-fill v2" style="width:42.9%"></div></div>
              <span class="cv2-bar-val">6 wake-ups</span>
            </div>
          </div>

          <div class="cv2-chart-row">
            <div class="cv2-chart-top">
              <span class="cv2-chart-name">Bookkeeping actions by coordinator</span>
              <span class="cv2-chart-delta">69% less upkeep</span>
            </div>
            <div class="cv2-bar-line">
              <span class="cv2-bar-tag">v1</span>
              <div class="cv2-bar-track"><div class="cv2-bar-fill" style="width:100%"></div></div>
              <span class="cv2-bar-val">59 actions</span>
            </div>
            <div class="cv2-bar-line">
              <span class="cv2-bar-tag">v2</span>
              <div class="cv2-bar-track"><div class="cv2-bar-fill v2" style="width:30.5%"></div></div>
              <span class="cv2-bar-val">18 actions</span>
            </div>
          </div>

          <div class="cv2-chart-row">
            <div class="cv2-chart-top">
              <span class="cv2-chart-name">Active tasks visible in In progress</span>
              <span class="cv2-chart-delta">zero missed active tasks</span>
            </div>
            <div class="cv2-bar-line">
              <span class="cv2-bar-tag">v1</span>
              <div class="cv2-bar-track"><div class="cv2-bar-fill" style="width:14.6%"></div></div>
              <span class="cv2-bar-val">15% (max 3/8)</span>
            </div>
            <div class="cv2-bar-line">
              <span class="cv2-bar-tag">v2</span>
              <div class="cv2-bar-track"><div class="cv2-bar-fill v2" style="width:100%"></div></div>
              <span class="cv2-bar-val">100% (8/8)</span>
            </div>
          </div>

          <div class="cv2-chart-row">
            <div class="cv2-chart-top">
              <span class="cv2-chart-name">Total wall time</span>
              <span class="cv2-chart-delta">2.6x faster (62% less time)</span>
            </div>
            <div class="cv2-bar-line">
              <span class="cv2-bar-tag">v1</span>
              <div class="cv2-bar-track"><div class="cv2-bar-fill" style="width:100%"></div></div>
              <span class="cv2-bar-val">18 min</span>
            </div>
            <div class="cv2-bar-line">
              <span class="cv2-bar-tag">v2</span>
              <div class="cv2-bar-track"><div class="cv2-bar-fill v2" style="width:38.4%"></div></div>
              <span class="cv2-bar-val">7 min</span>
            </div>
          </div>
        </div>
        <div class="cv2-kv-list" style="margin-top:16px;">
          <div class="cv2-kv-row">
            <strong>Page-forwarding steps</strong>
            <span>11 &rarr; 1 (91% fewer)</span>
          </div>
          <div class="cv2-kv-row">
            <strong>Estimated coordinator cost (estimate)</strong>
            <span>$10.32 &rarr; $3.87 (63% lower)</span>
          </div>
          <div class="cv2-kv-row">
            <strong>Estimated full-run cost with helpers (estimate)</strong>
            <span>$43.22 &rarr; $26.13 (40% lower)</span>
          </div>
        </div>
        <p class="cv2-note">
          Dollar figures are estimates calculated from published list token rates multiplied by measured trial token counts.
        </p>
      </div>
    </section>

    <section class="cv2-section">
      <h2>Heavy 14-helper stress trial</h2>
      <p class="cv2-lead">
        A second trial pushed 14 helpers at once to check how v2 holds up under heavier parallel load.
      </p>
      <div class="gx-card">
        <div class="cv2-kv-list" style="margin-top:0;">
          <div class="cv2-kv-row">
            <strong>Total coordinator tokens</strong>
            <span>3.50M &rarr; 1.28M (64% fewer)</span>
          </div>
          <div class="cv2-kv-row">
            <strong>Peak coordinator memory</strong>
            <span>120k &rarr; 70k tokens (42% lighter)</span>
          </div>
          <div class="cv2-kv-row">
            <strong>Coordinator wake-ups</strong>
            <span>8 &rarr; 6 (25% fewer)</span>
          </div>
          <div class="cv2-kv-row">
            <strong>Bookkeeping actions</strong>
            <span>75 &rarr; 20 (73% less)</span>
          </div>
          <div class="cv2-kv-row">
            <strong>Active tasks visible in In progress</strong>
            <span>67% (max 5/10) &rarr; 100% (10/10)</span>
          </div>
          <div class="cv2-kv-row">
            <strong>Estimated coordinator cost (estimate)</strong>
            <span>$8.64 &rarr; $3.38 (61% lower)</span>
          </div>
          <div class="cv2-kv-row">
            <strong>Estimated full-run cost with helpers (estimate)</strong>
            <span>$24.85 &rarr; $23.78 (4% lower)</span>
          </div>
        </div>
        <p class="cv2-note">
          In the heavy run, v2 delivered 12 of 13 files in 10 min versus 6 min for v1 because one helper paused waiting on a choice page sent straight to the user.
        </p>
      </div>
    </section>

    <section class="cv2-section">
      <h2>What changed in day-to-day use</h2>
      <div class="cv2-ba">
        <div class="cv2-ba-box">
          <div class="cv2-ba-label">Before (v1)</div>
          <p>The coordinator manually created cards for every helper, woke up on every finished task, and forwarded every helper Live page (waiting 2 seconds to 5 minutes).</p>
        </div>
        <div class="cv2-ba-box after">
          <div class="cv2-ba-label">After (v2)</div>
          <p>Tasks attach to In progress automatically, clean finishes land quietly in Statuses with 0 coordinator wake-ups, and checked helper Live pages appear in your Inbox immediately (0 sec).</p>
        </div>
        <div class="cv2-ba-box">
          <div class="cv2-ba-label">Rulebook before (v1)</div>
          <p>8,205 words total loaded before work starts. Tweaking instructions meant appending overrides on top of conflicting default rules.</p>
        </div>
        <div class="cv2-ba-box after">
          <div class="cv2-ba-label">Rulebook after (v2)</div>
          <p>1,989 words total (76% shorter). Replace one named section at a time globally or per project while every untouched section keeps getting updates.</p>
        </div>
      </div>
    </section>

    <section class="cv2-section">
      <h2>Automated checks and page quality</h2>
      <div class="gx-card">
        <div class="cv2-kv-list" style="margin-top:0;">
          <div class="cv2-kv-row">
            <strong>Rough helper drafts caught in trial</strong>
            <span>5 caught and fixed before delivery, 0 broken pages sent</span>
          </div>
          <div class="cv2-kv-row">
            <strong>Broken test pages blocked by gate</strong>
            <span>7 of 7 rejected automatically</span>
          </div>
          <div class="cv2-kv-row">
            <strong>Clean finished helper wake-ups</strong>
            <span>1 each &rarr; 0</span>
          </div>
          <div class="cv2-kv-row">
            <strong>Helper Live page wait time</strong>
            <span>2 sec to 5 min &rarr; 0 sec (instant)</span>
          </div>
          <div class="cv2-kv-row">
            <strong>Server checks on final v2 code</strong>
            <span>17 of 17 passed</span>
          </div>
        </div>
      </div>
    </section>

    <section class="cv2-section">
      <h2>Moving an existing coordinator to v2</h2>
      <p class="cv2-lead">
        Existing coordinators stay on v1 until you decide to upgrade them. Click "Coordinator v2 is out!" above any v1 coordinator's chat box, then "Migrate to Coordinator v2" (or run <code>ghostex coordinator upgrade &lt;ref&gt; [--now]</code>) whenever you are ready. If it or any active helper is busy, the upgrade queues automatically and runs the moment they go idle. Ghostex starts a fresh v2 coordinator, moves v1's open work over without copying v1 standing instructions, memory rules, or playbook overrides, keeps your old v1 open as a silenced backup, and tells v1 to stop taking new work and forward anything new to v2.
      </p>
    </section>
  </gx-page>
</body>
</html>
"##
}

/// Returns the cached (or freshly published) plain-language "Look at the numbers" Live page.
///
/// Marked `openedFromFile: true` so it never shows as an unanswered chat question in any Inbox.
pub(crate) fn open_numbers_page(
    state: &Arc<AppState>,
    db: &rusqlite::Connection,
) -> Result<Value, DomainStateError> {
    let port = state.config.listeners.local.port;
    if let Some(cached) = read_cached_id(db) {
        if crate::visual_pages::page_is_stored(&state.paths.root_dir, &cached) {
            return Ok(json!({
                "id": cached,
                "path": format!("/visual/{cached}"),
                "url": format!("http://127.0.0.1:{port}/visual/{cached}"),
                "title": NUMBERS_PAGE_TITLE,
            }));
        }
    }
    let prepared = crate::visual_pages::prepare_page(numbers_page_html(), Path::new(".")).map_err(
        |error| DomainStateError {
            code: "internalError",
            message: format!("Could not prepare numbers page: {error}"),
        },
    )?;
    let id = crate::visual_pages::publish_system_page(
        state,
        NUMBERS_PAGE_TITLE,
        &prepared.html,
        None,
        &[
            ("openedFromFile", json!(true)),
            ("coordinatorV2Numbers", json!(true)),
        ],
    )
    .map_err(|error| DomainStateError {
        code: "internalError",
        message: format!("Could not store numbers page: {error}"),
    })?;
    let _ = write_cached_id(db, &id);
    Ok(json!({
        "id": id,
        "path": format!("/visual/{id}"),
        "url": format!("http://127.0.0.1:{port}/visual/{id}"),
        "title": NUMBERS_PAGE_TITLE,
    }))
}

fn read_cached_id(db: &rusqlite::Connection) -> Option<String> {
    let raw: String = db
        .query_row(
            "SELECT value FROM metadata WHERE key = ?1",
            [NUMBERS_PAGE_METADATA_KEY],
            |row| row.get(0),
        )
        .ok()?;
    let value: Value = serde_json::from_str(&raw).ok()?;
    if value.get("revision").and_then(Value::as_str) != Some(NUMBERS_PAGE_REVISION) {
        return None;
    }
    value
        .get("id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_string)
}

fn write_cached_id(db: &rusqlite::Connection, id: &str) -> Result<(), DomainStateError> {
    let payload = json!({
        "revision": NUMBERS_PAGE_REVISION,
        "id": id,
    })
    .to_string();
    db.execute(
        r#"
        INSERT INTO metadata (key, value, updatedAt)
        VALUES (?1, ?2, ?3)
        ON CONFLICT(key) DO UPDATE SET value = excluded.value, updatedAt = excluded.updatedAt
        "#,
        rusqlite::params![
            NUMBERS_PAGE_METADATA_KEY,
            payload,
            super::records::now_iso()
        ],
    )
    .map_err(super::records::sql_error)?;
    Ok(())
}
