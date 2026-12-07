//! Settings > Sidebar (`page.rs`), its preview of the sidebar (`preview.rs`) and how the preview
//! moves when a setting changes (`motion.rs`).
mod motion;
mod page;
mod preview;

pub(crate) use motion::SidebarLookMotion;
pub(super) use page::sections;
