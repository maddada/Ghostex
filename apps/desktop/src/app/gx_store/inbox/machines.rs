//! Which computers the Inbox reads and how it reaches them: the bell's own list and routes on the
//! desktop, and the page's one computer in the GPUI web build.

use ghostex_gx_core::MachineId;

use crate::GhostexGpuiApp;
use crate::app::model::GpuiRemoteGxserverRequestTarget;

impl GhostexGpuiApp {
    /// `Some(None)` is this computer, `Some(Some(_))` a remote one through its tunnel, `None` a
    /// computer that cannot be reached now.
    #[cfg(not(ghostex_web))]
    pub(crate) fn gx_store_inbox_route(
        &self,
        machine: &MachineId,
    ) -> Option<Option<GpuiRemoteGxserverRequestTarget>> {
        self.gx_store_notification_feed_route(machine)
    }

    #[cfg(ghostex_web)]
    pub(crate) fn gx_store_inbox_route(
        &self,
        machine: &MachineId,
    ) -> Option<Option<GpuiRemoteGxserverRequestTarget>> {
        machine.is_local().then_some(None)
    }

    /// This computer, then every other one in the sidebar, with its name and whether it is online.
    #[cfg(not(ghostex_web))]
    pub(in crate::app::gx_store) fn gx_store_inbox_machines(
        &self,
    ) -> Vec<(MachineId, String, bool)> {
        self.gx_store_notification_machine_list()
    }

    #[cfg(ghostex_web)]
    pub(in crate::app::gx_store) fn gx_store_inbox_machines(
        &self,
    ) -> Vec<(MachineId, String, bool)> {
        vec![(MachineId::Local, String::new(), true)]
    }
}
