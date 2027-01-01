//! The shared look and controls of the native GPUI app modals: the
//! `.gx-app-modal` design language from packages/core-ui/styles/modals.css (deleted 2026-11-06)
//! (window surface, section panels, raised controls, hairlines, 10px sections,
//! 6px controls from the UI scale in `scale.rs`, one 32px control height, full-width paired
//! footer buttons)
//! plus the shadcn switch, select and input skins the React modals use.
//!
//! CDXC:AppModal 2026-09-15 DECISION:
//! User: the React app modals are being rebuilt in native GPUI one at a time, each one matching its React twin 1 to 1 in both appearances. Every native modal draws its chrome and controls from this one module, the same rule the React shell enforces through `AppModalShell`, so restyling the design language stays a single edit.
//! SEE-ALSO: packages/core-ui/app-modal-shell.tsx (deleted 2026-10-01) and the `.gx-app-modal` rules in packages/core-ui/styles/modals.css (deleted 2026-11-06) and modals-light.css (deleted 2026-11-06) (the tokens mirrored here), apps/desktop/src/app/native_app_modal_lifecycle.rs (window open, fit, close).
//!
//! This module depends only on gpui and gpui-component so the preview binaries can include it with `#[path]`.

pub(crate) mod app_scrollbar;
pub(crate) mod button_tooltip;
pub(crate) mod controls;
pub(crate) mod effort_slider;
pub(crate) mod icons_and_keys;
pub(crate) mod legacy;
pub(crate) mod lettered_mark;
pub(crate) mod markdown_box;
pub(crate) mod nested_wheel;
pub(crate) mod notice_card;
pub(crate) mod pairing_code;
pub(crate) mod palette;
pub(crate) mod part_mark;
pub(crate) mod path_link;
pub(crate) mod popover_host;
pub(crate) mod project_picker;
pub(crate) mod scale;
pub(crate) mod segmented_and_rail;
pub(crate) mod select;
pub(crate) mod shell;
pub(crate) mod side_list;
pub(crate) mod side_list_choice;
pub(crate) mod skinned;
pub(crate) mod strip_wheel;
pub(crate) mod words;

pub(crate) use app_scrollbar::*;
pub(crate) use button_tooltip::*;
pub(crate) use controls::*;
pub(crate) use effort_slider::*;
pub(crate) use icons_and_keys::*;
pub(crate) use legacy::*;
pub(crate) use lettered_mark::*;
pub(crate) use markdown_box::*;
pub(crate) use nested_wheel::*;
pub(crate) use notice_card::*;
pub(crate) use pairing_code::*;
pub(crate) use palette::*;
pub(crate) use part_mark::*;
pub(crate) use path_link::*;
pub(crate) use popover_host::*;
pub(crate) use project_picker::*;
pub(crate) use scale::*;
pub(crate) use segmented_and_rail::*;
pub(crate) use select::*;
pub(crate) use shell::*;
pub(crate) use side_list::*;
pub(crate) use side_list_choice::*;
pub(crate) use skinned::*;
pub(crate) use strip_wheel::*;
pub(crate) use words::*;
