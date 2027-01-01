//! The Live pages whose reader just sent their answers or asked for a change: their rows leave the
//! Inbox, and its counts, on the press. gxserver may still be out of reach then, and lists the page as waiting
//! until it has the request (CDXC:LivePages 2026-12-24 in server/src/visual_pages/change_send.rs).

use ghostex_gx_core::MachineId;
use serde_json::Value;

use super::InboxHost;
use crate::GhostexGpuiApp;

pub(super) struct AskedPage {
    page_id: String,
    /// The number of the newest call when gxserver took the request. A list read after it is right
    /// by itself; until each computer's has come, the row stays away.
    taken: Option<u64>,
}

impl AskedPage {
    #[cfg(not(ghostex_web))]
    pub(super) fn page_id_eq_ignore_ascii_case(&self, page_id: &str) -> bool {
        self.page_id.eq_ignore_ascii_case(page_id)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PageAsk {
    /// Sent from Catch up here, and it can still be taken back.
    #[cfg_attr(ghostex_web, allow(dead_code))]
    Waits,
    OnItsWay,
    /// gxserver has the answers or the request.
    Taken,
    /// It failed or was let go of: the page waits on the reader again.
    NotSent,
}

impl InboxHost {
    fn older_than(&self, machine: &MachineId, call: u64) -> bool {
        self.applied.get(machine).copied().unwrap_or_default() <= call
    }

    pub(super) fn is_asked(&self, machine: &MachineId, row: &Value) -> bool {
        // By the page alone: a page's id is its own on every computer, and a chat of one computer
        // can list a page that another serves.
        row["page"]["pageId"].as_str().is_some_and(|id| {
            self.asked.iter().any(|page| {
                page.page_id == id && page.taken.is_none_or(|call| self.older_than(machine, call))
            })
        })
    }

    /// Lets go of the pages every computer has answered for.
    pub(super) fn settle_asked(&mut self) {
        let asked = std::mem::take(&mut self.asked);
        self.asked = asked
            .into_iter()
            .filter(|page| {
                page.taken.is_none_or(|call| {
                    self.machines
                        .iter()
                        .any(|(machine, _)| self.older_than(machine, call))
                })
            })
            .collect();
    }
}

impl GhostexGpuiApp {
    pub(crate) fn gx_store_inbox_page_asked(
        &mut self,
        page_id: &str,
        ask: PageAsk,
        cx: &mut gpui::Context<Self>,
    ) {
        let inbox = &mut self.gx_store.inbox;
        inbox.asked.retain(|page| page.page_id != page_id);
        if ask != PageAsk::NotSent {
            inbox.asked.push(AskedPage {
                page_id: page_id.to_string(),
                taken: (ask == PageAsk::Taken).then_some(inbox.calls),
            });
        }
        self.inbox_run_page_asked(page_id, ask);
        self.gx_store_join_inbox(cx);
        if ask == PageAsk::NotSent {
            self.inbox_run_undo_landed();
        }
        if !matches!(ask, PageAsk::OnItsWay | PageAsk::Waits) {
            let online: Vec<MachineId> = self
                .gx_store
                .inbox
                .machines
                .iter()
                .filter(|(_, online)| *online)
                .map(|(machine, _)| machine.clone())
                .collect();
            for machine in online {
                self.gx_store_read_inbox(machine, super::RETRY_FIRST, true, cx);
            }
        }
    }
}
