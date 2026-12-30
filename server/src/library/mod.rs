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

pub(crate) use actions::listed_file;
pub(crate) use chats::{note_new_rows, NewRows};
pub(crate) use copying::copy_as;
pub(crate) use http::{handle_library_http, is_library_endpoint, LIBRARY_ENDPOINTS};
pub(crate) use media::{note_media, note_media_deleted};
pub(crate) use pages::note_published;
pub(crate) use place::is_in_agents_folder;
pub(crate) use worker::start;
