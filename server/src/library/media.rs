//! What Media Gen made, in the Library. The copy goes to the folder of the computer that keeps the
//! gallery (Settings > Media Gen), so one picture is not kept on two computers.

use std::path::Path;

use ghostex_paths::agents_folder::{safe_name, split_ending, AgentsFolderKind};

use super::copying::Opened;
use super::index::{Item, Place};
use super::keep::Keeper;
use super::worker::{self, Job};
use crate::domain::DomainRepository;
use crate::media::store;

/// The longest part of what was asked for that names the file.
const NAME_CHARS: usize = 60;

/// Media Gen finished `id`.
pub(crate) fn note_media(id: &str) {
    worker::send(Job::Media(id.to_string()));
}

/// The user deleted `id` in Media Gen, so its copy goes to the Trash.
pub(crate) fn note_media_deleted(id: &str) {
    worker::send(Job::MediaDeleted(id.to_string()));
}

pub(super) fn key(id: &str) -> String {
    format!("media:{id}")
}

pub(super) fn keep(keeper: Keeper<'_>, repository: &DomainRepository<'_>, id: &str) -> Option<i64> {
    let key = key(id);
    if let Some(row) = keeper.index.taken(&key) {
        // Listed already, and its copy still to come.
        let item = keeper.index.item(row?)?;
        if item.place == Place::Elsewhere {
            keeper.try_again(&item);
        }
        return row;
    }
    let (mut file, item) = made_as(keeper, repository, id)?;
    keeper.copy_in(&mut file, item, &key)
}

/// Lists everything Media Gen made, where it lies: the Library is what shows its gallery, also on
/// the first day, while the copies come in one by one.
pub(super) fn list_all(keeper: Keeper<'_>, repository: &DomainRepository<'_>) {
    for id in store::completed_ids(keeper.paths).unwrap_or_default() {
        let key = key(&id);
        if keeper.index.taken(&key).is_some() {
            continue;
        }
        let Some((_, mut item)) = made_as(keeper, repository, &id) else {
            continue;
        };
        item.origin = Some(item.path.to_string_lossy().into_owned());
        if let Ok(row) = keeper.index.add(&item) {
            let _ = keeper.index.take(&key, Some(row));
        }
    }
}

/// The file of result `id`, and its row before there is a copy.
fn made_as(
    keeper: Keeper<'_>,
    repository: &DomainRepository<'_>,
    id: &str,
) -> Option<(Opened, Item)> {
    let made = store::get_generation(keeper.paths, id).ok().flatten()?;
    if made.status != "completed" {
        return None;
    }
    // Ghostex wrote this file itself, so none of the checks for files a chat names apply.
    let file = Opened::of(Path::new(made.file_path.as_deref()?))?;
    let chat = made
        .project_id
        .as_deref()
        .zip(made.session_id.as_deref())
        .and_then(|(project_id, session_id)| {
            repository
                .get_session(project_id, session_id)
                .ok()
                .flatten()
        })
        .and_then(|session| super::chats::chat_of(keeper.paths, repository, &session));
    let file_name = file.path.file_name()?.to_string_lossy().into_owned();
    let (_, ending) = split_ending(&file_name);
    let created_ms = made.created_at_ms as i64;
    let item = Item {
        id: 0,
        path: file.path.clone(),
        place: Place::Elsewhere,
        kind: AgentsFolderKind::of_file(&file_name).id().to_string(),
        name: format!("{}{ending}", name_of(&made.prompt)),
        project: super::place::project_folder_name(
            chat.as_ref().and_then(|chat| chat.project.as_deref()),
        ),
        project_id: chat.as_ref().map(|chat| chat.project_id.clone()),
        bytes: file.bytes,
        created_ms,
        modified_ms: super::keep::millis(file.modified),
        source: "media".to_string(),
        origin: None,
        session_id: chat.as_ref().map(|chat| chat.session_id.clone()),
        message_id: None,
        chat_title: chat
            .map(|chat| chat.title)
            .filter(|title| !title.is_empty()),
        page_id: None,
        media_id: Some(id.to_string()),
        prompt: Some(made.prompt.clone()).filter(|prompt| !prompt.is_empty()),
        width: made.width,
        height: made.height,
        gone: false,
        removed: false,
    };
    Some((file, item))
}

/// A name of the first words of what was asked for.
fn name_of(prompt: &str) -> String {
    let mut name = String::new();
    for word in prompt.split_whitespace() {
        if !name.is_empty() && name.chars().count() + word.chars().count() >= NAME_CHARS {
            break;
        }
        if !name.is_empty() {
            name.push(' ');
        }
        name.extend(word.chars().take(NAME_CHARS));
    }
    let name = name
        .trim_end_matches([',', '.', ':', ';'])
        .replace('.', " ");
    safe_name(&name, "Media Gen")
}

/// The finished results without a copy, newest first.
pub(super) fn not_copied(keeper: Keeper<'_>) -> Vec<String> {
    let copied = |id: &String| match keeper.index.taken(&key(id)) {
        None => false,
        // The user took it away, or it has its copy.
        Some(row) => row
            .and_then(|row| keeper.index.item(row))
            .is_none_or(|item| item.place != Place::Elsewhere),
    };
    let mut ids = store::completed_ids(keeper.paths).unwrap_or_default();
    ids.retain(|id| !copied(id));
    ids
}
