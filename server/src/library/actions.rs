//! Rename, delete and take out of the list. Only the user does these, one by one or a few they
//! chose; Ghostex itself never takes a file away.

use std::path::{Path, PathBuf};

use ghostex_paths::agents_folder::{safe_name, split_ending};

use super::index::{Index, Item, Place};
use super::keep::{millis, Keeper};
use super::place;
use crate::paths::GxserverPaths;

type Done<T> = Result<T, String>;

/// The row's file, once more: it lies in the agents' folder now and in no project there
/// (`projects`, real folders), it is a plain file and no link, and it is the one the list shows.
fn own_file(paths: &GxserverPaths, index: &Index, projects: &[PathBuf], id: i64) -> Done<Item> {
    let item = index
        .item(id)
        .ok_or("This file isn't in the Library any more.")?;
    if item.place != Place::Folder {
        return Err(
            "This file isn't in your Agents folder, so the Library leaves it alone.".into(),
        );
    }
    let gone = "This file isn't there any more.";
    let metadata = std::fs::symlink_metadata(&item.path).map_err(|_| gone)?;
    let root = place::real_place(&place::root(paths));
    let real = std::fs::canonicalize(&item.path).map_err(|_| gone)?;
    let real = place::real_place(&real);
    if !metadata.is_file() || !real.starts_with(&root) {
        return Err("This file isn't in the Agents folder Settings names now, so the Library leaves it alone.".into());
    }
    if !place::is_the_librarys(&real, &root, projects) {
        return Err("This file belongs to a project, so the Library leaves it alone.".into());
    }
    let modified_ms = metadata.modified().map(millis).unwrap_or_default();
    // Some disks keep a date to two seconds only.
    if item.bytes != metadata.len() || (item.modified_ms - modified_ms).abs() > 2_000 {
        let _ = index.db.execute(
            "UPDATE items SET bytes = ?2, modifiedMs = ?3 WHERE id = ?1",
            rusqlite::params![id, metadata.len() as i64, modified_ms],
        );
        return Err("This file changed since the list was read. Look at it once more.".into());
    }
    Ok(item)
}

/// The real place of the very file the Library lists at `path`, a full path. A link that took its
/// place leads somewhere else and is not listed. BLOCKING.
pub(crate) fn listed_file(paths: &GxserverPaths, path: &Path) -> Option<PathBuf> {
    let item = Index::open(paths, false).and_then(|index| index.item_at(path))?;
    let real = std::fs::canonicalize(path).ok()?;
    let real = place::real_place(&real);
    let root = place::root(paths);
    let in_folder = real
        .strip_prefix(place::real_place(&root))
        .ok()
        .zip(path.strip_prefix(&root).ok())
        .is_some_and(|(real, listed)| real == listed);
    (real.is_file() && (real == item.path || in_folder)).then_some(real)
}

/// Gives file `id` the name `wanted`, with the ending it has. Never replaces another file.
pub(super) fn rename(
    paths: &GxserverPaths,
    index: &Index,
    projects: &[PathBuf],
    id: i64,
    wanted: &str,
) -> Done<Item> {
    let item = own_file(paths, index, projects, id)?;
    let wanted = wanted.trim();
    let (_, ending) = split_ending(&item.name);
    let stem = match wanted.len().checked_sub(ending.len()) {
        Some(at) if wanted.is_char_boundary(at) && wanted[at..].eq_ignore_ascii_case(ending) => {
            &wanted[..at]
        }
        _ => wanted,
    };
    let name = format!("{stem}{ending}");
    if stem.trim().is_empty() || safe_name(&name, "") != name {
        return Err("Choose a name without special characters and without a dot in front.".into());
    }
    if name == item.name {
        return Ok(item);
    }
    let path = item.path.with_file_name(&name);
    give(&item.path, &path)?;
    index
        .moved(id, &path, Place::Folder, &item.kind)
        .map_err(|error| error.to_string())?;
    index
        .item(id)
        .ok_or_else(|| "This file isn't in the Library any more.".to_string())
}

/// Renames `from` to `to` when `to` is free.
fn give(from: &Path, to: &Path) -> Done<()> {
    let taken = "There is a file with this name already.";
    match std::fs::hard_link(from, to) {
        Ok(()) => std::fs::remove_file(from).map_err(|error| {
            let _ = std::fs::remove_file(to);
            error.to_string()
        }),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            // `Plan.pdf` for `plan.pdf`, where the disk takes both for one.
            let same = std::fs::canonicalize(to).ok() == std::fs::canonicalize(from).ok();
            if same {
                std::fs::rename(from, to).map_err(|error| error.to_string())
            } else {
                Err(taken.into())
            }
        }
        // No second names on this disk: take the name with an empty file first.
        Err(_) => {
            std::fs::File::create_new(to).map_err(|error| match error.kind() {
                std::io::ErrorKind::AlreadyExists => taken.to_string(),
                _ => error.to_string(),
            })?;
            std::fs::rename(from, to).map_err(|error| {
                let _ = std::fs::remove_file(to);
                error.to_string()
            })
        }
    }
}

/// Moves file `id` to the system's Trash. What Media Gen made leaves its gallery too, or it would
/// stay there where nobody sees it any more.
pub(super) fn delete(
    paths: &GxserverPaths,
    index: &Index,
    projects: &[PathBuf],
    id: i64,
) -> Done<()> {
    let listed = index
        .item(id)
        .filter(|item| item.place == Place::Elsewhere && item.media_id.is_some());
    let item = match listed {
        // No copy yet: the gallery's own file is the only one, and it is Media Gen's to give away.
        Some(item) => {
            let media_id = item.media_id.as_deref().unwrap_or_default();
            let made = crate::media::store::get_generation(paths, media_id)?;
            let file = made.and_then(|made| made.file_path);
            if file.as_deref().map(Path::new) != Some(item.path.as_path()) {
                return Err("This file isn't there any more.".into());
            }
            item
        }
        None => own_file(paths, index, projects, id)?,
    };
    crate::gbots::trash::move_to_trash(&paths.home_dir, &item.path, &item.name)?;
    super::small_pictures::forget(paths, id);
    index.forget(id).map_err(|error| error.to_string())?;
    if let Some(media_id) = item.media_id {
        // The file is in the Trash by now, so what fails here is no reason to say it isn't.
        let _ = crate::media::store::delete_generation(paths, &media_id);
    }
    Ok(())
}

/// Takes a file that lies elsewhere (a project's own) out of the list. The file stays, and
/// `put_back` lists it again.
pub(super) fn take_out(index: &Index, id: i64) -> Done<()> {
    let item = index
        .item(id)
        .ok_or("This file isn't in the Library any more.")?;
    if item.place == Place::Folder {
        return Err(
            "A file of the Agents folder stays in the Library as long as it is there.".into(),
        );
    }
    if item.media_id.is_some() {
        return Err("What Media Gen made stays in the Library as long as it is there.".into());
    }
    index
        .set_removed(id, true)
        .map_err(|error| error.to_string())
}

pub(super) fn put_back(index: &Index, id: i64) -> Done<()> {
    index
        .item(id)
        .ok_or("This file isn't in the Library any more.")?;
    index
        .set_removed(id, false)
        .map_err(|error| error.to_string())
}

/// The user deleted `media_id` in Media Gen itself: its copy goes to the Trash as well.
pub(super) fn media_deleted(keeper: Keeper<'_>, media_id: &str) {
    let Some(item) = keeper.index.item_of_media(media_id) else {
        return;
    };
    match own_file(keeper.paths, keeper.index, keeper.projects, item.id) {
        Ok(item) => {
            let trashed =
                crate::gbots::trash::move_to_trash(&keeper.paths.home_dir, &item.path, &item.name);
            if trashed.is_ok() {
                super::small_pictures::forget(keeper.paths, item.id);
                let _ = keeper.index.forget(item.id);
            }
        }
        // It never got a copy, and the original is gone now.
        Err(_) if item.place == Place::Elsewhere => {
            super::small_pictures::forget(keeper.paths, item.id);
            let _ = keeper.index.forget(item.id);
        }
        Err(_) => {}
    }
}
