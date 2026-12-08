// C1 wave-1: stateless helper fns moved verbatim out of main.rs, grouped by
// rough topic. Each submodule is glob-re-exported here so every existing
// unqualified call site in main.rs (and in the helpers themselves, via
// `use crate::app::helpers::*;`) keeps resolving without per-call-site
// qualification. If two submodules ever define the same name, drop the glob
// for one of them here and qualify its call sites instead.
pub(crate) mod agents_hub;
pub(crate) mod board_gxserver;
pub(crate) mod browser;
pub(crate) mod browser_favicon_cache;
pub(crate) mod chrome_palette;
pub(crate) mod clipboard_image;
pub(crate) mod clipboard_read;
pub(crate) mod copy_picture;
pub(crate) mod dev_servers;
pub(crate) mod drag_ghost;
pub(crate) mod floating_glass;
pub(crate) mod indicator_animation;
pub(crate) mod manage_docs;
pub(crate) mod manage_docs_chat_files;
pub(crate) mod manage_docs_listing;
pub(crate) mod manage_docs_resources;
pub(crate) mod manage_embed_page_rules;
pub(crate) mod markdown_table_csv;
pub(crate) mod os_cli;
pub(crate) mod project;
pub(crate) mod remote;
pub(crate) mod sidebar;
pub(crate) mod source_server;
pub(crate) mod space_tint;
pub(crate) mod telemetry;
pub(crate) mod terminal_glass;
pub(crate) mod terminal_links;
pub(crate) mod theme_role_defaults;
pub(crate) mod theme_roles;
pub(crate) mod titlebar;
pub(crate) mod titlebar_split_button;
pub(crate) mod web_bridge_types;
pub(crate) mod web_runtime;
pub(crate) mod web_runtime_pending;
pub(crate) mod web_runtime_removed;
pub(crate) mod window_art;
pub(crate) mod window_art_style;
pub(crate) mod window_glass;
pub(crate) mod window_glass_live;
pub(crate) mod window_glass_video;
pub(crate) mod work_area_frame;

pub(crate) use agents_hub::*;
pub(crate) use board_gxserver::*;
pub(crate) use browser::*;
pub(crate) use browser_favicon_cache::*;
pub(crate) use chrome_palette::*;
pub(crate) use clipboard_read::*;
pub(crate) use copy_picture::*;
pub(crate) use dev_servers::*;
pub(crate) use drag_ghost::*;
pub(crate) use floating_glass::*;
pub(crate) use indicator_animation::*;
pub(crate) use manage_docs::*;
pub(crate) use manage_docs_chat_files::*;
pub(crate) use manage_docs_listing::*;
pub(crate) use os_cli::*;
pub(crate) use project::*;
pub(crate) use remote::*;
pub(crate) use sidebar::*;
pub(crate) use source_server::*;
pub(crate) use space_tint::*;
pub(crate) use telemetry::*;
pub(crate) use terminal_glass::*;
pub(crate) use terminal_links::*;
pub(crate) use theme_roles::*;
pub(crate) use titlebar::*;
pub(crate) use titlebar_split_button::*;
pub(crate) use window_art::*;
pub(crate) use window_glass::*;
pub(crate) use work_area_frame::*;
