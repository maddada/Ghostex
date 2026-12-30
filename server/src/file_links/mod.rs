//! Private browser links to a project's files: the Files view's Open Externally hands one to the
//! default browser, and the phone plays and shows a session's files through one. HTML is served as
//! it is, Markdown as a rendered page, Excalidraw drawings as an editor page that saves back.

mod pages;
mod protected;
mod registry;
mod serve;

pub(crate) use registry::{browser_file_link_path, file_link_path, folder_link_path, link_path};
pub(crate) use serve::{serve, FILE_LINK_ROUTE_PREFIX};

/// Whether `file` (a real, absolute path) is a place no link reads and nothing is copied from.
/// Windows spells a real path in two ways, and both are asked for.
pub(crate) fn is_protected_place(file: &std::path::Path) -> bool {
    protected::is_protected(file)
        || cfg!(windows)
            && std::fs::canonicalize(file).is_ok_and(|real| protected::is_protected(&real))
}
