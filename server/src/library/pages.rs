//! Live pages in the Library: each one as the HTML file its Export button gives, which opens in
//! any browser and stays after Ghostex cleaned the page up.

use ghostex_paths::agents_folder::{safe_name, AgentsFolderKind};
use serde_json::Value;

use super::index::{Item, Place};
use super::keep::Keeper;
use super::worker::{self, Job};
use crate::domain::DomainRepository;

/// Films a page's file holds, as in an export by hand.
const FILM_BYTES: u64 = 24 * 1024 * 1024;

/// A page was published. Its file is made once it had time to settle ([`worker::PAGE_SETTLES`]),
/// so the drafts an agent replaces right away don't pile up in the folder.
pub(crate) fn note_published(id: &str) {
    worker::send(Job::Page(id.to_string()));
}

pub(super) fn key(id: &str) -> String {
    format!("page:{id}")
}

/// Takes page `id` in, unless it was replaced or is there already.
pub(super) fn keep(keeper: Keeper<'_>, repository: &DomainRepository<'_>, id: &str) -> Option<i64> {
    let key = key(id);
    if let Some(row) = keeper.index.taken(&key) {
        return row;
    }
    let state_dir = &keeper.paths.root_dir;
    if crate::visual_pages::is_page_retired(state_dir, id) {
        return None;
    }
    let record = crate::visual_pages::read_import_page_record(state_dir, id)?;
    // A page made of a link in another page comes with that one.
    if record.linked_from.is_some() {
        return None;
    }
    // A page that finds no room is made again later, so not for nothing.
    if !keeper.has_room(FILM_BYTES) {
        super::old_files::note_missed();
        return None;
    }
    let page = crate::visual_pages::exported_page(state_dir, id, FILM_BYTES)?;
    let chat = match crate::agent_hooks::probing::parse_global_session_ref(&record.session_ref) {
        (Some(project_id), Some(session_id)) => repository
            .get_session(&project_id, &session_id)
            .ok()
            .flatten()
            .and_then(|session| super::chats::chat_of(keeper.paths, repository, &session)),
        _ => None,
    };
    let created_ms = crate::session_status::parse_iso_ms(&record.created_at)
        .unwrap_or_else(|| chrono::Utc::now().timestamp_millis());
    let item = Item {
        id: 0,
        path: Default::default(),
        place: Place::Folder,
        kind: AgentsFolderKind::LivePages.id().to_string(),
        name: format!(
            "{}.html",
            safe_name(&page.title.replace('.', " "), "Live page")
        ),
        project: super::place::project_folder_name(
            chat.as_ref().and_then(|chat| chat.project.as_deref()),
        ),
        project_id: chat.as_ref().map(|chat| chat.project_id.clone()),
        bytes: page.html.len() as u64,
        created_ms,
        modified_ms: created_ms,
        source: "page".to_string(),
        origin: record.source_path,
        session_id: chat.as_ref().map(|chat| chat.session_id.clone()),
        message_id: None,
        chat_title: chat
            .map(|chat| chat.title)
            .filter(|title| !title.is_empty()),
        page_id: Some(id.to_string()),
        media_id: None,
        prompt: None,
        width: None,
        height: None,
        gone: false,
        removed: false,
    };
    let kept = keeper.write_in(page.html.as_bytes(), item, &key);
    if kept.is_none() {
        super::old_files::note_missed();
    }
    kept
}

/// The pages stored now that never came in, newest first.
pub(super) fn not_taken(keeper: Keeper<'_>) -> Vec<String> {
    let mut pages: Vec<(String, String)> = Vec::new();
    crate::visual_pages::each_page_record(&keeper.paths.root_dir, |id, record| {
        let text = |key: &str| record.get(key).and_then(Value::as_str).unwrap_or_default();
        if text("retiredAt").is_empty()
            && text("linkedFrom").is_empty()
            && keeper.index.taken(&key(id)).is_none()
        {
            pages.push((text("createdAt").to_string(), id.to_string()));
        }
    });
    pages.sort_unstable_by(|a, b| b.cmp(a));
    pages.into_iter().map(|(_, id)| id).collect()
}
