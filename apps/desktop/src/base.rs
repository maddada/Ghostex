//! The part of the desktop app that needs nothing from the rest of it, compiled as a crate of its own (apps/desktop/base/Cargo.toml).
//! CDXC:Build 2026-12-26 DECISION: the user chose to split the app into crates so that a small change recompiles less (Q3003, "all and split"). The files stay where they are and both crate roots name them, so no open branch meets a moved file.
//! A file listed here is not a `mod` of the app: the app imports it (`use ghostex_desktop_base::…`), and `crate::` inside it means this crate. A file that starts to need the app (`GhostexGpuiApp`, a build.rs value, a cargo feature) moves back by naming it with `mod` in its parent again.
//! SEE-ALSO: apps/desktop/local-start/ (its dev build settings), main.rs.
#![recursion_limit = "256"]

/// What main.rs brings into scope for every file through `use crate::*`.
#[allow(unused_imports)]
mod prelude {
    pub(crate) use crate::app::element::*;
    pub(crate) use crate::app::helpers::*;
    pub(crate) use crate::app::window::*;
    pub(crate) use anyhow::Result;
    pub(crate) use futures::StreamExt as _;
    pub(crate) use futures::channel::mpsc;
    pub(crate) use gpui::Action;
    pub(crate) use gpui::AnyElement;
    pub(crate) use gpui::App;
    pub(crate) use gpui::AppContext as _;
    pub(crate) use gpui::Bounds;
    pub(crate) use gpui::ClipboardEntry;
    pub(crate) use gpui::ClipboardItem;
    pub(crate) use gpui::ContentMask;
    pub(crate) use gpui::DismissEvent;
    pub(crate) use gpui::Element;
    pub(crate) use gpui::ElementId;
    pub(crate) use gpui::Entity;
    pub(crate) use gpui::FocusHandle;
    pub(crate) use gpui::Focusable as _;
    pub(crate) use gpui::FontWeight;
    pub(crate) use gpui::GlobalElementId;
    pub(crate) use gpui::Hitbox;
    pub(crate) use gpui::Hsla;
    pub(crate) use gpui::Image;
    pub(crate) use gpui::InteractiveElement as _;
    pub(crate) use gpui::IntoElement;
    pub(crate) use gpui::KeyBinding;
    pub(crate) use gpui::KeyDownEvent;
    pub(crate) use gpui::Keystroke;
    pub(crate) use gpui::LayoutId;
    pub(crate) use gpui::MouseButton;
    pub(crate) use gpui::MouseDownEvent;
    pub(crate) use gpui::MouseUpEvent;
    pub(crate) use gpui::ParentElement as _;
    pub(crate) use gpui::Pixels;
    pub(crate) use gpui::Point;
    pub(crate) use gpui::Render;
    pub(crate) use gpui::ScrollDelta;
    pub(crate) use gpui::ScrollHandle;
    pub(crate) use gpui::Size;
    pub(crate) use gpui::StatefulInteractiveElement as _;
    pub(crate) use gpui::Style;
    pub(crate) use gpui::Styled as _;
    pub(crate) use gpui::Window;
    pub(crate) use gpui::WindowBounds;
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    pub(crate) use gpui::WindowControlArea;
    pub(crate) use gpui::WindowOptions;
    pub(crate) use gpui::canvas;
    pub(crate) use gpui::div;
    pub(crate) use gpui::point;
    pub(crate) use gpui::prelude::FluentBuilder as _;
    pub(crate) use gpui::px;
    pub(crate) use gpui::relative;
    pub(crate) use gpui::rgb;
    pub(crate) use gpui::rgba;
    pub(crate) use gpui::size;
    pub(crate) use gpui::svg;
    pub(crate) use gpui_component::Root;
    pub(crate) use gpui_component::h_flex;
    pub(crate) use gpui_component::menu::PopupMenu;
    pub(crate) use gpui_component::scroll::Scrollbar;
    pub(crate) use gpui_component::v_flex;
    pub(crate) use raw_window_handle::HasWindowHandle as _;
    pub(crate) use raw_window_handle::RawWindowHandle;
    pub(crate) use std::cell::RefCell;
    pub(crate) use std::collections::HashMap;
    pub(crate) use std::collections::HashSet;
    pub(crate) use std::env;
    pub(crate) use std::fs;
    pub(crate) use std::ops::Range;
    pub(crate) use std::path::Path;
    pub(crate) use std::path::PathBuf;
    pub(crate) use std::process::Child;
    pub(crate) use std::process::Command;
    pub(crate) use std::process::Stdio;
    pub(crate) use std::rc::Rc;
    pub(crate) use std::sync::Arc;
    pub(crate) use std::sync::atomic::AtomicBool;
    pub(crate) use std::sync::atomic::AtomicU64;
    pub(crate) use std::sync::atomic::Ordering;
    pub(crate) use std::thread;
    pub(crate) use std::time::Duration;
    pub(crate) use std::time::Instant;
    pub(crate) use std::time::SystemTime;
    #[cfg(target_os = "windows")]
    pub(crate) use windows_sys::Win32::Security::Cryptography::BCRYPT_USE_SYSTEM_PREFERRED_RNG;
    #[cfg(target_os = "windows")]
    pub(crate) use windows_sys::Win32::Security::Cryptography::BCryptGenRandom;
}
#[allow(unused_imports)]
pub(crate) use prelude::*;

pub mod app {
    pub mod element {
        pub mod clip_above;
        pub mod page_cover;
        pub use clip_above::*;
        pub use page_cover::page_cover;
    }
    pub mod ghostex_capture {
        pub mod editor {
            pub mod model;
            pub use model::EditSource;
        }
        pub mod platform;
        pub mod project_list;
        pub mod save;
    }
    pub mod gx_store {
        pub mod computer_presence;
        pub mod renderer_commands {
            pub mod project_path;
        }
        pub mod rpc_types;
        pub mod sidebar_scratch_compare;
        #[allow(unused_imports)]
        pub use rpc_types::GxRpcError;
    }
    pub mod helpers {
        pub mod agents_hub {
            pub mod sync;
            pub use sync::*;
        }
        pub mod board_gxserver {
            #[cfg(any(target_os = "windows", target_os = "linux"))]
            pub mod gxserver_exit;
            #[cfg(any(target_os = "windows", target_os = "linux"))]
            pub use gxserver_exit::*;
        }
        pub mod download_names;
        pub mod markdown_table_csv;
        pub mod menu_letters;
        pub mod os_cli {
            pub mod command_exec;
            pub mod disclaimed_spawn;
            pub mod spawn_reaped;
            pub mod tool_updates;
            #[cfg(target_os = "windows")]
            pub mod windows_open_with;
            pub use command_exec::*;
            pub use disclaimed_spawn::*;
            pub use spawn_reaped::*;
            pub use tool_updates::*;
            #[cfg(target_os = "windows")]
            pub use windows_open_with::*;
        }
        pub mod project {
            pub mod project_beads;
            pub use project_beads::*;
        }
        pub mod remote {
            pub mod token_keychain_save;
        }
        pub mod web_bridge_types;
        pub mod window_art_style;
        pub mod window_glass_video;
        pub use agents_hub::*;
        pub use board_gxserver::*;
        pub use os_cli::*;
        pub use project::*;
        pub use remote::*;
    }
    pub mod native_bot_feed {
        pub mod model;
    }
    pub mod native_docs {
        pub mod annotations {
            pub mod anchoring;
            pub mod feedback;
            pub mod model;
            pub mod sidecar;
            pub use anchoring::{
                DocsAnnotationRange, annotation_range_at, capture_selection_quote,
                collect_annotation_ranges,
            };
            pub use feedback::{
                DocsFeedbackDocument, DocsFeedbackDocumentNames, DocsFeedbackScope,
                format_annotation_feedback,
            };
            pub use model::{
                DocsAnnotation, DocsAnnotationImage, DocsAnnotationType, DocsNewAnnotation,
                DocsQuickLabelId, annotation_id, annotation_review_counts, now_ms,
                random_hex_suffix,
            };
            pub use sidecar::{
                DOCS_ANNOTATIONS_SAVE_DELAY_MS, DOCS_ANNOTATIONS_SIDECAR_PATH,
                DocsAnnotationsByPath, parse_docs_annotations_sidecar,
                serialize_docs_annotations_sidecar_at,
            };
        }
        pub mod composer_placement;
        pub mod download_transfer;
        pub mod grammars;
        pub mod move_lines;
    }
    pub mod native_kanban {
        pub mod blockers;
        pub mod derived;
        pub mod model;
        pub mod text;
    }
    pub mod os_integration {
        pub mod gxserver_bootstrap {
            #[cfg(target_os = "windows")]
            pub mod message;
        }
    }
    pub mod panel_motion {
        pub mod tween;
        pub use tween::*;
    }
    pub mod remote_conn {
        pub mod reconnect_schedule;
    }
    pub mod render {
        pub mod terminal_content_layout;
    }
    pub mod text_replacements;
    pub mod titlebar {
        pub mod account_readings;
        pub mod account_tile;
    }
    pub mod voice_agent {
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        pub mod aec;
        pub mod audio_backend;
        pub mod endpoint;
        pub mod level_meter;
        pub mod rows;
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        pub mod stretch;
        pub mod test_mic;
        pub mod typing;
        pub use endpoint::set_local_voice_endpoint;
    }
    pub mod window {
        pub mod account_usage {
            pub mod text;
        }
        pub mod add_project_modal {
            pub mod copy;
            pub mod input;
            pub mod model;
            pub mod paths;
            #[allow(unused_imports)]
            pub use model::{
                AddProjectCloneJob, AddProjectCloneJobState, describe_add_project_error,
                read_add_project_clone_handle, read_add_project_clone_job,
            };
            #[allow(unused_imports)]
            pub use model::{AddProjectMachineOption, parse_add_project_machine_options};
        }
        pub mod agents_hub {
            pub mod model;
            pub mod sync_model;
            pub use model::AgentsHubTab;
            #[allow(unused_imports)]
            pub use model::{HubFileTarget, HubView};
            pub use sync_model::{SyncApplyResult, SyncPlan, SyncReport};
        }
        pub mod docs_window {
            pub mod model;
        }
        pub mod onboarding {
            pub mod intro_web_view;
        }
        pub mod page_band_geometry;
        pub mod remote_screen {
            #[cfg(target_os = "linux")]
            pub mod decoder;
            #[cfg(target_os = "linux")]
            pub mod picture;
            pub mod screen_keys;
            pub mod screen_link;
            #[cfg(not(target_os = "linux"))]
            pub mod web_view;
        }
        pub mod round_close_button;
        pub mod usage_window {
            pub mod data;
        }
        pub mod visual_page_modal {
            pub mod busy_screen;
            pub mod live_backdrop;
        }
        pub use add_project_modal::*;
        pub use agents_hub::*;
        pub use visual_page_modal::*;
    }
}
#[cfg(target_os = "macos")]
pub mod cli_argument_forward;
pub mod component_store {
    pub mod asset_download;
    pub mod code_server_archive;
    pub mod code_server_tar;
    pub mod install_files;
    pub mod manifest;
    pub mod signature;
    pub mod store;
    pub use asset_download::*;
    pub use code_server_archive::*;
    pub use code_server_tar::*;
    pub use install_files::*;
    pub use manifest::*;
    pub use store::*;
}
pub mod data_url_image;
pub mod fold_motion;
pub mod heap_counter;
pub mod host_name;
pub mod hotkey_label;
#[cfg(target_os = "linux")]
pub mod linux_x11_round_window;
pub mod shared_settings {
    pub mod appearance;
    pub mod terminal_layout;
    pub use appearance::effective_content_color_scheme;
    pub use terminal_layout::*;
}
pub mod spawn_without_fork;
pub mod terminal_environment;
pub mod terminal_model {
    pub mod viewer_detach;
    pub mod working_directory;
    pub use viewer_detach::ViewerDetachPreparation;
    pub use working_directory::{
        file_url_local_path, file_url_percent_decode, terminal_local_hostname,
        terminal_working_directory_from_osc7,
    };
}
pub mod terminal_scrollbar_reveal;
pub mod terminal_wheel;
#[cfg(target_os = "windows")]
pub mod windows_cli_link;
