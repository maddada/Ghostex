//! The Themes pop-up: a small draggable window over the app (Q4386: Floating), so a look is changed
//! with the real Ghostex behind it.
//!
//! Opened from the top of Settings > Themes (closing Settings) or from the rail. It is a frame: a
//! header to drag it by with Undo and Close, a footer with All theme settings and the way back to
//! the theme's own values, and between them the Themes view itself, narrow and scrolling
//! (tabs/theme/pop_up.rs, with the decisions about what it shows).
//!
//! CDXC:Theming 2026-11-26 DECISION:
//! User: "in this thing i can't set transparency for the colors like i can in settings > themes pls fix", then picked the mockup with the opacity slider inside the Pick Color dialog (not a slider under each row). Each colour role's (and the custom accent's) Pick Color dialog shows Settings > Themes' own role opacity slider and % readout above Done (roles.rs `role_opacity_slider`), saving the same value Settings does (`#e6707a99`, `8%`); Your messages reads See-through as in Settings.

use super::super::native_modal_kit::*;
use super::fields::{settings_icon, tooltip_text};
use super::model::SettingsModalHost;
use super::palette::{SETTINGS_FONT, SettingsPalette};
use super::restore::OpenFormMemory;
use super::shell::SettingsModalConfig;
use super::store::{SettingsStore, new_settings_store};
use super::tabs::theme::{ThemeTab, theme_pop_up_view};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, ClickEvent, Context, Entity, FocusHandle, Focusable, InteractiveElement as _,
    IntoElement, KeyDownEvent, MouseButton, ParentElement as _, Pixels, Point, Render,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window,
    WindowControlArea, div, px,
};
use gpui_component::{h_flex, v_flex};
use serde_json::Value;

mod frame;
mod sizes;
mod state;

pub(crate) use sizes::*;
pub(crate) use state::*;
