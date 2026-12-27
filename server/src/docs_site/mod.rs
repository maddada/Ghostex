//! The Ghostex docs (ghostex.dev/docs) for the Docs window, its search box and `ghostex docs`.
//!
//! gxserver downloads the site's two files for agents (`llms.txt`, the page list in the site's
//! order; `llms-full.txt`, every page's text), keeps them in `<cache>/docs/`, and answers
//! `/api/docs` from them: the section list the window draws, the search results it shows under
//! its box, and a page's text for `ghostex docs read`. A cached copy is used at once and refreshed
//! in the background when it is over an hour old, so the window opens offline with the last docs
//! seen.
//!
//! CDXC:GhostexDocs 2026-12-18 DECISION:
//! User: "we need to add ghostex docs as one of the default sidebar rail icons ... i want to show
//! this as a popup just like settings basiscally and i want to have a way to ask an agent inside
//! this pop up to answer me or take me to a specific piece of info". Picks on "Docs in the sidebar
//! rail": layout A (like Settings: section icons, a page list, the page), ask A (one box on top
//! that searches and asks), icon A (its place on the rail since: CDXC:Sidebar 2026-12-27 in gx-core sidebar_rail.rs), source "Live website" (the window
//! shows ghostex.dev/docs itself), agent "Ghostex AI" ("we show it popped out in this case (when u
//! ask question to docs)"). The search reads the live site's own files so it always matches the
//! pages the window shows.
//! CDXC:GhostexDocs 2026-12-21 DECISION: Native Markdown replaces the live
//! browser. The website still publishes the articles. Agents grep the same
//! content in <config>/docs/guide.md and can request a full export.
//! SEE-ALSO: server/src/ghostex_cli/docs.rs (`ghostex docs`),
//! apps/desktop/src/app/window/docs_window/ (the window),
//! packages/gx-core/src/sidebar_rail.rs (the rail item).

mod blocks;
mod guide;
mod parse;
mod search;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use serde_json::{json, Map, Value};

use crate::paths::GxserverPaths;
use parse::{route_of, url_for, DocsSite, SITE};
use search::{snippet, SearchIndex};

pub(crate) const DOCS_ENDPOINT: &str = "/api/docs";

const INDEX_FILE: &str = "llms.txt";
const FULL_FILE: &str = "llms-full.txt";
const STALE_AFTER: Duration = Duration::from_secs(60 * 60);
const MAX_BYTES: u64 = 16 * 1024 * 1024;

struct Loaded {
    site: DocsSite,
    index: SearchIndex,
    fetched_at: SystemTime,
}

static LOADED: Mutex<Option<Arc<Loaded>>> = Mutex::new(None);
static REFRESHING: AtomicBool = AtomicBool::new(false);

fn cache_dir(paths: &GxserverPaths) -> PathBuf {
    paths.app_cache_dir.join("docs")
}

fn loaded() -> Option<Arc<Loaded>> {
    LOADED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

fn store(loaded: Loaded) -> Arc<Loaded> {
    let loaded = Arc::new(loaded);
    *LOADED.lock().unwrap_or_else(PoisonError::into_inner) = Some(loaded.clone());
    loaded
}

fn build(index: &str, full: &str, fetched_at: SystemTime) -> Option<Loaded> {
    let site = parse::parse(index, full)?;
    let search = SearchIndex::new(&site);
    Some(Loaded {
        site,
        index: search,
        fetched_at,
    })
}

fn download(name: &str) -> Result<String, String> {
    String::from_utf8(download_bytes(name)?).map_err(|e| e.to_string())
}
fn download_bytes(name: &str) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let response = crate::http_agent::agent()
        .get(&format!("{SITE}/{name}"))
        .header("User-Agent", "Ghostex")
        .config()
        .timeout_global(Some(Duration::from_secs(20)))
        .build()
        .call()
        .map_err(|error| error.to_string())?;
    let mut text = Vec::new();
    response
        .into_body()
        .into_reader()
        .take(MAX_BYTES + 1)
        .read_to_end(&mut text)
        .map_err(|error| error.to_string())?;
    if text.len() as u64 > MAX_BYTES {
        return Err("Docs download too large".into());
    }
    Ok(text)
}

fn write_atomic(path: &Path, text: &[u8]) -> std::io::Result<()> {
    let temporary = path.with_extension("part");
    std::fs::write(&temporary, text)?;
    std::fs::rename(&temporary, path)
}

/// Downloads both files, and keeps them when they read as docs.
fn refresh(paths: &GxserverPaths, force: bool) -> Result<Arc<Loaded>, String> {
    static LOCK: Mutex<()> = Mutex::new(());
    let _guard = LOCK.lock().unwrap_or_else(PoisonError::into_inner);

    if !force {
        if let Some(existing) = loaded()
            .filter(|d| !is_stale(d) && paths.app_config_dir.join("docs/guide.md").is_file())
        {
            return Ok(existing);
        }
    }
    let index = download(INDEX_FILE)?;
    let full = download(FULL_FILE)?;
    if !full
        .lines()
        .any(|line| line.starts_with("Source: https://ghostex.dev/docs"))
    {
        return Err("The guide download was incomplete.".into());
    }
    let loaded = build(&index, &full, SystemTime::now())
        .ok_or_else(|| "The docs site answered with something that is not the docs.".to_string())?;
    let config = paths.app_config_dir.join("docs");
    std::fs::create_dir_all(&config).map_err(|e| e.to_string())?;
    guide::save_images(&loaded.site, &config);
    write_atomic(
        &config.join("guide.md"),
        guide::markdown(&loaded).as_bytes(),
    )
    .map_err(|e| e.to_string())?;
    let dir = cache_dir(paths);
    if std::fs::create_dir_all(&dir).is_ok() {
        let _ = write_atomic(&dir.join(INDEX_FILE), index.as_bytes());
        let _ = write_atomic(&dir.join(FULL_FILE), full.as_bytes());
    }
    Ok(store(loaded))
}

fn refresh_in_background(paths: &GxserverPaths) {
    if REFRESHING.swap(true, Ordering::SeqCst) {
        return;
    }
    let paths = paths.clone();
    let started = std::thread::Builder::new()
        .name("docs-refresh".to_string())
        .spawn(move || {
            // A failed refresh keeps the cached docs; the next read tries again.
            let _ = refresh(&paths, false);
            REFRESHING.store(false, Ordering::SeqCst);
        });
    if started.is_err() {
        REFRESHING.store(false, Ordering::SeqCst);
    }
}

fn from_cache(paths: &GxserverPaths) -> Option<Loaded> {
    let dir = cache_dir(paths);
    let index = std::fs::read_to_string(dir.join(INDEX_FILE)).ok()?;
    let full = std::fs::read_to_string(dir.join(FULL_FILE)).ok()?;
    let fetched_at = std::fs::metadata(dir.join(FULL_FILE))
        .and_then(|meta| meta.modified())
        .unwrap_or(SystemTime::UNIX_EPOCH);
    build(&index, &full, fetched_at)
}

fn is_stale(loaded: &Loaded) -> bool {
    loaded
        .fetched_at
        .elapsed()
        .map_or(true, |age| age > STALE_AFTER)
}

/// The docs to answer from: memory, else the cached files, else a download now.
fn current(paths: &GxserverPaths, fresh: bool) -> Result<Arc<Loaded>, String> {
    if fresh {
        return refresh(paths, true).or_else(|error| loaded().ok_or(error));
    }
    let loaded = match loaded() {
        Some(loaded) => loaded,
        None => match from_cache(paths) {
            Some(cached) => store(cached),
            None => {
                return refresh(paths,false).map_err(|_| {
                    "Ghostex couldn't reach ghostex.dev to load the docs. Check your internet connection and try again.".to_string()
                })
            }
        },
    };
    if is_stale(&loaded) || !paths.app_config_dir.join("docs/guide.md").is_file() {
        refresh_in_background(paths);
    }
    Ok(loaded)
}

/// `/api/docs`. `op`: `index` (the default: `{site, fetchedAt, groups: [{id, title, pages:
/// [{route, title, description, url, sections: [{id, heading, level}]}]}]}`; `fresh: true`
/// downloads first), `reader` (the same, each section with its `text` and the `blocks` the Docs
/// window draws: `markdown`, `steps` and `callout`), `search` (`query`, `limit` up to 30: `{results: [{route, section,
/// pageTitle, heading, group, url, snippet}]}`) and `read` (`page`: a route, a docs address or a
/// title, with an optional `#section` or `section`: the page's sections with their text).
pub(crate) fn handle(paths: &GxserverPaths, params: &Map<String, Value>) -> Result<Value, String> {
    let text = |key: &str| params.get(key).and_then(Value::as_str).unwrap_or("").trim();
    let fresh = params.get("fresh").and_then(Value::as_bool) == Some(true);
    if text("op") == "prepare" {
        if loaded()
            .or_else(|| from_cache(paths).map(store))
            .is_none_or(|docs| is_stale(&docs))
            || !paths.app_config_dir.join("docs/guide.md").is_file()
        {
            refresh_in_background(paths);
        }
        return Ok(json!({"versionNotice":guide::notice()}));
    }
    let docs = current(paths, fresh)?;
    let mut reply = match text("op") {
        "export" => Ok(json!({"markdown":guide::markdown(&docs)})),
        "reader" => Ok(index_json(&docs, true)),
        "" | "index" => Ok(index_json(&docs, false)),
        "search" => {
            let limit = params
                .get("limit")
                .and_then(Value::as_u64)
                .unwrap_or(8)
                .clamp(1, 30) as usize;
            Ok(search_json(&docs, text("query"), limit))
        }
        "read" => read_json(&docs, text("page"), text("section")),
        other => Err(format!("Unknown op {other}.")),
    }?;
    reply["versionNotice"] = json!(guide::notice());
    Ok(reply)
}

fn unix_ms(time: SystemTime) -> u64 {
    time.duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as u64)
}

fn index_json(docs: &Loaded, reader: bool) -> Value {
    let site = &docs.site;
    let groups: Vec<Value> = site
        .groups
        .iter()
        .map(|group| {
            let pages: Vec<Value> = group
                .pages
                .iter()
                .map(|&page| {
                    let entry = &site.pages[page];
                    let sections: Vec<Value> = entry
                        .sections
                        .iter()
                        .map(|&index| &site.sections[index])
                        .filter(|section| reader || !section.id.is_empty())
                        .map(|section| {
                            let mut result=json!({"id": section.id, "heading": section.heading, "level": section.level});
                            if reader {
                                result["text"] = json!(section.text);
                                result["blocks"] =
                                    section.blocks.iter().map(blocks::Block::to_json).collect();
                            }
                            result
                        })
                        .collect();
                    json!({
                        "route": entry.route,
                        "title": entry.title,
                        "description": entry.description,
                        "url": site.page_url(page),
                        "sections": sections,
                    })
                })
                .collect();
            json!({"id": group.id, "title": group.title, "pages": pages})
        })
        .collect();
    json!({"site": SITE, "fetchedAt": unix_ms(docs.fetched_at), "groups": groups})
}

fn search_json(docs: &Loaded, query: &str, limit: usize) -> Value {
    let site = &docs.site;
    let mut per_page: std::collections::HashMap<usize, usize> = Default::default();
    let mut results = Vec::new();
    for (index, _) in docs.index.rank(query) {
        let section = &site.sections[index];
        let shown = per_page.entry(section.page).or_default();
        if *shown >= 2 {
            continue;
        }
        *shown += 1;
        let page = &site.pages[section.page];
        let text = if section.text.is_empty() {
            &page.description
        } else {
            &section.text
        };
        results.push(json!({
            "route": page.route,
            "section": section.id,
            "pageTitle": page.title,
            "heading": section.heading,
            "group": site.groups[page.group].title,
            "url": url_for(&page.route, &section.id),
            "snippet": snippet(text, query, 160),
        }));
        if results.len() == limit {
            break;
        }
    }
    json!({"results": results})
}

fn find_page(site: &DocsSite, wanted: &str) -> Option<usize> {
    let route = route_of(wanted);
    site.pages
        .iter()
        .position(|page| page.route == route)
        .or_else(|| {
            site.pages
                .iter()
                .position(|page| page.title.eq_ignore_ascii_case(wanted.trim()))
        })
        .or_else(|| {
            // A bare page name: `sessions` for `basics/sessions`.
            let tail: Vec<usize> = site
                .pages
                .iter()
                .enumerate()
                .filter(|(_, page)| page.route.rsplit('/').next() == Some(route.as_str()))
                .map(|(index, _)| index)
                .collect();
            (tail.len() == 1).then(|| tail[0])
        })
}

fn read_json(docs: &Loaded, page: &str, section: &str) -> Result<Value, String> {
    let site = &docs.site;
    let section = if section.is_empty() {
        page.split_once('#').map_or("", |(_, anchor)| anchor)
    } else {
        section
    }
    .trim_start_matches('#');
    let index = find_page(site, page).ok_or_else(|| {
        format!("No docs page {page:?}. Run `ghostex docs` for the list, or `ghostex docs search <words>`.")
    })?;
    let entry = &site.pages[index];
    let all: Vec<&parse::Section> = entry
        .sections
        .iter()
        .map(|&index| &site.sections[index])
        .collect();
    let chosen: Vec<&parse::Section> = if section.is_empty() {
        all
    } else {
        let start = all
            .iter()
            .position(|candidate| candidate.id == section)
            .ok_or_else(|| format!("The page {:?} has no section #{section}.", entry.title))?;
        let level = all[start].level;
        let end = all[start + 1..]
            .iter()
            .position(|next| next.level <= level)
            .map_or(all.len(), |offset| start + 1 + offset);
        all[start..end].to_vec()
    };
    let sections: Vec<Value> = chosen
        .iter()
        .map(|section| {
            json!({
                "id": section.id,
                "heading": section.heading,
                "level": section.level,
                "url": url_for(&entry.route, &section.id),
                "text": section.text,
            })
        })
        .collect();
    Ok(json!({
        "route": entry.route,
        "title": entry.title,
        "description": entry.description,
        "group": site.groups[entry.group].title,
        "url": url_for(&entry.route, section),
        "sections": sections,
    }))
}

pub(crate) async fn handle_http(
    paths: &GxserverPaths,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> crate::server::RoutedResponse {
    use axum::http::StatusCode;
    let params = crate::domain::read_domain_rpc_params(body).unwrap_or_default();
    let paths = paths.clone();
    let answer = tokio::task::spawn_blocking(move || handle(&paths, &params))
        .await
        .unwrap_or_else(|_| Err("Reading the docs stopped.".to_string()));
    match answer {
        Ok(result) => crate::server::routed_json(
            Some(endpoint_path),
            StatusCode::OK,
            crate::protocol::rpc_success(request_id, result),
        ),
        Err(message) => crate::server::routed_json(
            Some(endpoint_path),
            StatusCode::BAD_REQUEST,
            crate::protocol::rpc_error("badRequest", message, Some(request_id)),
        ),
    }
}
