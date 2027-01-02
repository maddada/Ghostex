//! Pages the user starred.

use super::*;

/// Where the pages the user starred in this session's chat are kept (page ids). The chat lists
/// them under Resources' Starred filter and marks their cards; the star of a page follows a newer
/// `ghostex show` of the same file (gx-chat-core questions/later.rs `starred_page_ids`).
pub(super) const STARRED_KEY: &str = "sessionChatPagesStarred";
/// How many starred pages a session keeps at most; the oldest stars are dropped first.
const STARRED_LIMIT: usize = 500;

/// The pages starred in this session's chat (`STARRED_KEY`), for the chat's frames
/// (`starredPageIds`).
pub(crate) fn read_starred_page_ids(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
) -> Vec<String> {
    read_id_list(db, project_id, session_id, STARRED_KEY)
}

/// Every chat's starred pages, and every chat's pages (and forms) removed without an answer, in
/// lower case.
pub(crate) fn starred_and_removed_pages(
    db: &rusqlite::Connection,
) -> rusqlite::Result<(HashSet<String>, HashSet<String>)> {
    let mut statement = db.prepare(&format!(
        "SELECT json_extract(runtimeSettingsJson, '$.{STARRED_KEY}'), json_extract(runtimeSettingsJson, '$.{REMOVED_KEY}') FROM sessions"
    ))?;
    let mut rows = statement.query([])?;
    let (mut starred, mut removed) = (HashSet::new(), HashSet::new());
    while let Some(row) = rows.next()? {
        for (column, ids) in [&mut starred, &mut removed].into_iter().enumerate() {
            let list: Vec<String> = row
                .get::<_, Option<String>>(column)?
                .and_then(|text| serde_json::from_str(&text).ok())
                .unwrap_or_default();
            ids.extend(list.into_iter().map(|id| id.to_ascii_lowercase()));
        }
    }
    Ok((starred, removed))
}

/// Every page that is starred in some chat, in lower case, for the Live page search. Read from every
/// session's row (some 20 ms with 2,500 of them), so it is kept until a star changes; one that
/// arrives another way (a chat moved here with its stars) shows after [`ALL_STARRED_KEPT_FOR`].
pub(crate) fn starred_pages_of_all_chats(
    db: &rusqlite::Connection,
) -> std::sync::Arc<HashSet<String>> {
    let mut kept = all_starred()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some((at, ids)) = kept.as_ref() {
        if at.elapsed() < ALL_STARRED_KEPT_FOR {
            return ids.clone();
        }
    }
    let ids = std::sync::Arc::new(
        starred_and_removed_pages(db).map_or_else(|_| HashSet::new(), |(starred, _)| starred),
    );
    *kept = Some((std::time::Instant::now(), ids.clone()));
    ids
}

const ALL_STARRED_KEPT_FOR: std::time::Duration = std::time::Duration::from_secs(60);

type AllStarred = Option<(std::time::Instant, std::sync::Arc<HashSet<String>>)>;

fn all_starred() -> &'static Mutex<AllStarred> {
    static ALL: Mutex<AllStarred> = Mutex::new(None);
    &ALL
}

const STARRED_CACHE_LIMIT: usize = 512;

fn starred_cache() -> &'static Mutex<HashMap<(std::path::PathBuf, String, String), Vec<String>>> {
    static CACHE: OnceLock<Mutex<HashMap<(std::path::PathBuf, String, String), Vec<String>>>> =
        OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn cached_starred_page_ids(
    state: &AppState,
    project_id: &str,
    session_id: &str,
) -> Option<Vec<String>> {
    let key = (
        state.paths.state_db_file.clone(),
        project_id.to_string(),
        session_id.to_string(),
    );
    if let Ok(cache) = starred_cache().lock() {
        if let Some(ids) = cache.get(&key) {
            return Some(ids.clone());
        }
    }
    let db = open_gxserver_database(&state.paths).ok()?;
    let ids = read_starred_page_ids(&db, project_id, session_id);
    if let Ok(mut cache) = starred_cache().lock() {
        if cache.len() >= STARRED_CACHE_LIMIT && !cache.contains_key(&key) {
            cache.clear();
        }
        cache.insert(key, ids.clone());
    }
    Some(ids)
}

/// Whether `page_id` is a starred page or a version of a starred page's file (`sourcePath` on the
/// page records), for the page window's ⋯ menu (`readVisualPageSource`'s `starred`). Uses the
/// cached starred list and the caller's already-read `known_source_path` so 2-second Live page
/// source polls avoid touching SQLite or re-reading the page's JSON record.
pub(crate) fn page_starred_for_source(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    page_id: &str,
    known_source_path: Option<&str>,
) -> Option<bool> {
    let starred = cached_starred_page_ids(state, project_id, session_id)?;
    if starred.is_empty() {
        return Some(false);
    }
    if starred.iter().any(|known| known == page_id) {
        return Some(true);
    }
    let root = &state.paths.root_dir;
    let file = match known_source_path.filter(|path| !path.is_empty()) {
        Some(path) => path.to_string(),
        None => crate::visual_pages::page_source_path(root, page_id)?,
    };
    Some(
        starred.iter().any(|known| {
            crate::visual_pages::page_source_path(root, known).as_deref() == Some(&file)
        }),
    )
}

/// `answerSessionChatPrompt` with `kind: "pageStar"`: stars a page in this session's chat, or
/// takes its star off. Taking it off also takes off the star of every other version of the same
/// file (the same `sourcePath`), since the chat shows that star on the newest version. Nothing
/// reaches the agent. Blocking.
///
/// CDXC:SessionChat 2026-11-16 DECISION:
/// BANOZZ asked on Discord ("star resources", 2026-11-13) to star pages in a chat and find them in
/// Resources; the user promised it and picked on the star-resources page: pages only (Q3540), a
/// Starred entry in the Resources filter and no group of its own, starred rows staying in their
/// groups (Q3541, Q3542), newest first (Q3543), stars per session (Q3548) that agents cannot read
/// (Q3549), and a star that follows a newer version of the same file (Q3547).
pub(crate) fn set_starred(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    page_id: &str,
    starred: bool,
) -> anyhow::Result<()> {
    let db = open_gxserver_database(&state.paths)?;
    let mut ids = read_starred_page_ids(&db, project_id, session_id);
    let before = ids.len();
    if starred {
        if ids.iter().any(|known| known == page_id) {
            return Ok(());
        }
        ids.push(page_id.to_string());
        if ids.len() > STARRED_LIMIT {
            ids.drain(..ids.len() - STARRED_LIMIT);
        }
    } else {
        let root = &state.paths.root_dir;
        let file = crate::visual_pages::page_source_path(root, page_id);
        ids.retain(|known| {
            known != page_id
                && (file.is_none() || crate::visual_pages::page_source_path(root, known) != file)
        });
        if ids.len() == before {
            return Ok(());
        }
    }
    write_id_list(state, &db, project_id, session_id, STARRED_KEY, &ids)?;
    if let Ok(mut kept) = all_starred().lock() {
        *kept = None;
    }
    if let Ok(mut cache) = starred_cache().lock() {
        let key = (
            state.paths.state_db_file.clone(),
            project_id.to_string(),
            session_id.to_string(),
        );
        if cache.len() >= STARRED_CACHE_LIMIT && !cache.contains_key(&key) {
            cache.clear();
        }
        cache.insert(key, ids);
    }
    Ok(())
}
