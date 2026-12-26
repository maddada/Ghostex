//! Compact draggable floating Theme Editor window (Q4386: Floating).
//!
//! Opened from the top of Settings > Themes (closing Settings so the user sees the main Ghostex
//! window live behind it) or after onboarding's "Make it yours" step. Single scrollable column
//! (~320px wide) aligned with Settings > Themes: Appearance, Theme tiles, the single Artwork strip
//! (None, all artworks, Your image, Animated at the end) with its controls directly below, Dark /
//! Light colour squares + uncapped Custom colour, Colourfulness & separate sidebar/work-area
//! contrast, Accent & Fine-tune colour roles, the slim Window transparency section (paused while an
//! artwork is active, with Fully transparent / Wallpaper tiles), Chat & Terminal appearance, Undo,
//! Reset, and "All theme settings" back to Settings.
//!
//! CDXC:Theming 2026-11-26 DECISION:
//! User: "in this thing i can't set transparency for the colors like i can in settings > themes pls fix", then picked the mockup with the opacity slider inside the Pick Color dialog (not a slider under each row). Each colour role's (and the custom accent's) Pick Color dialog shows Settings > Themes' own role opacity slider and % readout above Done (roles.rs `role_opacity_slider`), saving the same value Settings does (`#e6707a99`, `8%`); Your messages reads See-through as in Settings.

use super::super::native_modal_kit::*;
use super::catalog::{module, settings_catalog};
use super::fields::{
    ColorSaver, FieldStates, SettingsPage, SliderBinding, SliderSaver,
    centered_tint_picker_overlay, open_tint_picker, set_color_saver, settings_icon, step_slider,
    tooltip_text,
};
use super::model::SettingsModalHost;
use super::palette::{SETTINGS_FONT, SettingsPalette};
use super::restore::OpenFormMemory;
use super::shell::SettingsModalConfig;
use super::store::{
    SettingsStore, SettingsValues, new_settings_store, post_store_message, store_gxserver_rpc,
};
use super::tabs::theme::art::source_art;
use super::tabs::theme::artwork::{
    Backdrop, art_key, backdrop, file_preview, live_shows, painted_name, your_image_path,
};
use super::tabs::theme::colours::{
    COLOURFULNESS_LAST_POSITION, STRENGTH_MAX, STRENGTH_MIN, STRENGTH_STEP,
    area_colourfulness_patch, colourfulness_display_step, colourfulness_name, colourfulness_patch,
    colourfulness_points, colourfulness_step_index, preset_label, preset_options,
    preview_scheme_dark, strength_from_settings, strength_gaps, strength_patch, swatch_paint,
};
use super::tabs::theme::gallery::poster as live_poster;
use super::tabs::theme::mini_window::{gallery_theme_values, theme_preview};
use super::tabs::theme::prompt_gallery::{
    GalleryTheme, applied_theme, artwork_thumbnail_bytes, gallery_themes,
};
use super::tabs::theme::role_defaults::role_default;
use super::tabs::theme::roles::{
    SliderReads, alpha_of, hex_of, role_opacity_slider, save_role_opacity, saved_role, with_role,
};
use super::tabs::theme::swatches::swatch_colour;
use super::tabs::theme::transparency::{
    SHOW_BEHIND, same_for_light_and_dark, setup_transparency_choices,
};
use ghostex_settings_catalog::theme_roles::{
    RoleValue, THEME_ROLES_SETTING, format_role_value, parse_role_value,
};
use ghostex_settings_catalog::{ARTWORKS, YOUR_IMAGE_ART_ID, artwork_by_id};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, ClickEvent, Context, Entity, FocusHandle, Focusable, Image, ImageFormat,
    InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, ObjectFit, ParentElement as _,
    Pixels, Point, Render, RenderImage, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, StyledImage as _, Subscription, Window,
    WindowAppearance, WindowControlArea, canvas, div, img, point, px,
};
use gpui_component::{h_flex, v_flex};
use serde_json::{Map, Value, json};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

mod artwork_strip;
mod changes;
mod colour_rows;
mod controls;
mod frame;
mod sizes;
mod state;
mod theme_tiles;
mod transparency_rows;

pub(crate) use sizes::*;
pub(crate) use state::*;
