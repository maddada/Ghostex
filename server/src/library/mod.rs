//! The Library: everything agents make, in one folder the user can open (`~/Agents`, or the one
//! named in Settings; packages/paths/src/agents_folder.rs) and on one page of the app.
//!
//! - `keep.rs` puts a copy of a file into the folder; `copying.rs` makes and checks the copy.
//! - `chats.rs` finds the files a chat's answers show and the pictures its agent looked at;
//!   `pages.rs` adds Live pages and `media.rs` what Media Gen made; Capture hands its files in
//!   (`http.rs`), and `old_files.rs` brings in what was made before the folder. One thread
//!   (`worker.rs`) does all of it, one file at a time.
//! - `index.rs` knows each file: its chat, project, kind and time. `folders.rs` takes in what the
//!   user or another tool put there, moved or took away.
//! - `listing.rs`, `small_pictures.rs`, `actions.rs` and `http.rs` answer the apps.
//!
//! CDXC:Library 2026-12-30 DECISION:
//! User (Q3779 to Q3783): "i really want everything agents do in ghostex here as much as possible to avoid losing files", with test pictures and pasted pictures too "in a folder of their own"; "bring in what agents showed" from before, "old links keep working"; a Library in the app, which Media Gen becomes part of. Promised with it: code and documents of a project stay in the project, nothing is overwritten, Ghostex never deletes from the folder by itself, lock links and sign-ins never go there, each computer has its own folder.
//!
//! CDXC:Library 2026-12-30 WHY:
//! Nothing is moved and no old path changes: the folder gets a copy, so chats, Live pages, shares and the picture preview read what they always read, and a stop at any moment leaves the originals whole. Where the file system can (Btrfs, XFS, APFS) the copy shares its space with the original, so it costs nothing until one of them changes. A second name for the same file (a hard link) would cost nothing on every system, but then an agent that writes over `report.pdf`, or the user editing the picture in the folder, would change both; so elsewhere it is a real copy, read back and compared, and only while the disk keeps room (`keep.rs`).

mod actions;
mod chats;
mod copying;
mod folders;
mod http;
mod index;
mod keep;
mod listing;
mod media;
mod old_files;
mod pages;
mod place;
mod small_pictures;
#[cfg(test)]
mod tests;
mod worker;

pub(crate) use actions::is_listed;
pub(crate) use chats::{note_new_rows, NewRows};
pub(crate) use copying::copy_as;
pub(crate) use http::{handle_library_http, is_library_endpoint, LIBRARY_ENDPOINTS};
pub(crate) use media::{note_media, note_media_deleted};
pub(crate) use pages::note_published;
pub(crate) use place::is_in_agents_folder;
pub(crate) use worker::start;
