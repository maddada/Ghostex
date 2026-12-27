//! Which computers the Inbox reads and how it reaches them: the bell's own list and routes on the
//! desktop, and the page's one computer in the GPUI web build.

use ghostex_gx_core::MachineId;

use crate::GhostexGpuiApp;
use crate::app::model::GpuiRemoteGxserverRequestTarget;

// Measuring only (W1273), never committed: a made-up Inbox of several computers.
thread_local! {
    static FAKE: std::cell::RefCell<Option<serde_json::Value>> = const { std::cell::RefCell::new(None) };
}

fn fake_machine(machine: &serde_json::Value) -> MachineId {
    match machine["id"].as_str() {
        None | Some("local") => MachineId::Local,
        Some(id) => MachineId::Remote(id.to_string()),
    }
}

fn fake_machines(fake: &serde_json::Value) -> Vec<(MachineId, String, bool)> {
    (fake["machines"].as_array().into_iter().flatten())
        .map(|machine| {
            let name = machine["name"].as_str().unwrap_or_default().to_string();
            (fake_machine(machine), name, machine["online"] != false)
        })
        .collect()
}

pub(super) fn fake_on() -> bool {
    FAKE.with_borrow(Option::is_some)
}

impl GhostexGpuiApp {
    pub(crate) fn gx_store_fake_inbox(
        &mut self,
        lists: Option<serde_json::Value>,
        cx: &mut gpui::Context<Self>,
    ) {
        let machines = lists.clone();
        FAKE.set(lists);
        for machine in (machines.iter()).flat_map(|fake| fake["machines"].as_array().into_iter().flatten()) {
            let id = fake_machine(machine);
            let call = self.gx_store.inbox.next_call(&id);
            self.gx_store.inbox.hold(&id, call, Some(machine["list"].clone()));
        }
        self.gx_store_join_inbox(cx);
    }

    /// One row of one computer has other words, as when an agent there writes.
    pub(crate) fn gx_store_churn_fake_inbox(&mut self, turn: u32, cx: &mut gpui::Context<Self>) {
        let Some((id, list)) = FAKE.with_borrow_mut(|fake| {
            let machines = fake.as_mut()?["machines"].as_array_mut()?;
            let count = machines.len();
            let machine = &mut machines[turn as usize % count];
            let id = fake_machine(machine);
            let projects = machine["list"]["projects"].as_array_mut()?;
            let at = turn as usize % projects.len().max(1);
            let row = projects.get_mut(at)?["pings"].get_mut(0)?;
            row["title"] = serde_json::json!(format!("Changed for the {turn}th time: which one should it be?"));
            Some((id, machine["list"].clone()))
        }) else {
            return;
        };
        let call = self.gx_store.inbox.next_call(&id);
        self.gx_store.inbox.hold(&id, call, Some(list));
        self.gx_store_join_inbox(cx);
    }
}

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
        if let Some(machines) = FAKE.with_borrow(|fake| fake.as_ref().map(fake_machines)) {
            return machines;
        }
        self.gx_store_notification_machine_list()
    }

    #[cfg(ghostex_web)]
    pub(in crate::app::gx_store) fn gx_store_inbox_machines(
        &self,
    ) -> Vec<(MachineId, String, bool)> {
        vec![(MachineId::Local, String::new(), true)]
    }
}
