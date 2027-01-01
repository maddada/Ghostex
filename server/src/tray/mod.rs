//! The Ghostex tray icon: gxserver starts the `ghostex-tray` helper (apps/tray-helper) and answers
//! its `/api/trayStatus` reads and its `/api/trayShowSession` requests.

mod broadcast;
mod computers;
pub(crate) mod show;
pub(crate) mod status;
pub(crate) mod supervisor;

pub(crate) use broadcast::register_known_values;
pub(crate) use show::{tray_show_session, TRAY_SHOW_SESSION_ENDPOINT};
pub(crate) use status::{tray_status, TRAY_STATUS_ENDPOINT};
pub(crate) use supervisor::start_supervisor;
