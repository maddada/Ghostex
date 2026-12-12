//! Private browser links to a project's files: the Files view's Open Externally hands one to the
//! default browser, and the phone plays and shows a session's files through one. HTML is served as
//! it is, Markdown as a rendered page, Excalidraw drawings as an editor page that saves back.

mod pages;
mod protected;
mod registry;
mod serve;

pub(crate) use registry::{browser_file_link_path, file_link_path, folder_link_path, link_path};
pub(crate) use serve::{read as read_file_answer, serve, FILE_LINK_ROUTE_PREFIX};
