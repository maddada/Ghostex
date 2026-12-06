//! The Ghostex tray icon: gxserver starts the `ghostex-tray` helper (apps/tray-helper) and answers
//! its `/api/trayStatus` reads.

pub(crate) mod status;
pub(crate) mod supervisor;

pub(crate) use status::{tray_status, TRAY_STATUS_ENDPOINT};
pub(crate) use supervisor::start_supervisor;
