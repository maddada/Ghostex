//! The Two-Mode Customize Coordinator modal opened from Settings > Coordinators (Q1108-Q1111).
mod actions;
mod guards;
mod model;
mod render;

pub(crate) use actions::{
    ensure_summary_loaded, open_customize_sheet, preview_arm_switch, preview_opens_customize,
};
pub(crate) use model::{CoordinatorModeKind, CustomizeCoordinatorState, HasCustomizeCoordinator};
pub(crate) use render::{customize_coordinator_control, render_customize_sheet};
