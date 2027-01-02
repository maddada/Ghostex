//! Says on a row what is being done to its chat, and shows a copy's or a reopened chat's row while
//! gxserver makes it (CDXC:SessionStatus 2026-12-24 in packages/gx-core/src/row_work.rs).

use ghostex_gx_core::protocol::SessionKind;
use ghostex_gx_core::{Event, Intent, LifecycleAnswer, RowWork, SessionKey};
use serde_json::Value;

use super::host::now_ms;
use crate::GhostexGpuiApp;

/// The row of a `setSessionSleeping` message and what is being done to it.
fn said_of(message: &Value) -> Option<(SessionKey, RowWork)> {
    let work = match message["sleeping"].as_bool()? {
        true => RowWork::GoingToSleep,
        false => RowWork::WakingUp,
    };
    let session = SessionKey::parse_sidebar_session_id(message["sessionId"].as_str()?)?;
    Some((session, work))
}

impl GhostexGpuiApp {
    /// `None` when it is done or failed.
    pub(crate) fn gx_store_say_row_work(
        &mut self,
        session: &SessionKey,
        work: Option<RowWork>,
        cx: &mut gpui::Context<Self>,
    ) {
        let intent = Intent::ShowRowWork {
            session: session.clone(),
            work,
        };
        let output = self.gx_store.core.handle(Event::Intent(intent), now_ms());
        if !output.changes.is_empty() {
            self.gx_store.sidebar_list.note_changes(&output.changes);
            self.gx_store_update_sidebar_list(cx);
        }
    }

    /// Says a sleep or wake `message` on its row until `task` answers, and hands the answer on.
    pub(super) fn gx_store_say_sleep_or_wake(
        &mut self,
        message: &Value,
        task: gpui::Task<LifecycleAnswer>,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::Task<LifecycleAnswer> {
        let Some((session, work)) = said_of(message) else {
            return task;
        };
        self.gx_store_say_row_work(&session, Some(work), cx);
        cx.spawn(async move |this, cx| {
            let answer = task.await;
            let _ = this.update(cx, |this, cx| {
                this.gx_store_say_row_work(&session, None, cx);
            });
            answer
        })
    }

    /// Says every sleep of a paced set on its row at once: they go one at a time, so the last of
    /// ten would say nothing for a long time. Each row's own call takes its words away.
    pub(super) fn gx_store_say_set_going_to_sleep(
        &mut self,
        messages: &[Value],
        cx: &mut gpui::Context<Self>,
    ) {
        for (session, work) in messages.iter().filter_map(said_of) {
            if work == RowWork::GoingToSleep {
                self.gx_store_say_row_work(&session, Some(work), cx);
            }
        }
    }

    /// The row of a sleep or wake `message` says nothing any more.
    pub(super) fn gx_store_said_sleep_or_wake(
        &mut self,
        message: &Value,
        cx: &mut gpui::Context<Self>,
    ) {
        if let Some((session, _)) = said_of(message) {
            self.gx_store_say_row_work(&session, None, cx);
        }
    }

    /// The row of a copy of `source`, named as gxserver will name it, until it is made.
    pub(crate) fn gx_store_show_copy_being_made(
        &mut self,
        source: &SessionKey,
        cx: &mut gpui::Context<Self>,
    ) -> Option<SessionKey> {
        let row = self.gx_store.core.presentation().session(source)?;
        let row = row.into_owned();
        let pending = self.gx_store_stage_pending_session(
            &source.project_key(),
            row.kind,
            &format!("Fork: {}", row.title.trim()),
            false,
            row.agent_id.as_deref(),
            row.agent_icon.as_deref(),
            row.agent_name.as_deref(),
            false,
            cx,
        )?;
        self.gx_store_say_row_work(&pending, Some(RowWork::BeingMade), cx);
        Some(pending)
    }

    /// The row of a closed chat on its way back. `named` is its title and agent icon where the
    /// caller's list has them; otherwise the row this computer closed says them.
    pub(crate) fn gx_store_show_chat_reopening(
        &mut self,
        closed: &SessionKey,
        named: Option<(String, Option<String>)>,
        cx: &mut gpui::Context<Self>,
    ) -> Option<SessionKey> {
        let store = self.gx_store.core.presentation();
        let row = store
            .loaded(&closed.machine)?
            .server_session(&closed.project_id, &closed.session_id)
            .cloned();
        let (title, icon) = named.or_else(|| {
            let row = row.as_ref()?;
            let title = row.display_title.as_ref().unwrap_or(&row.title);
            Some((title.clone(), row.agent_icon.clone()))
        })?;
        let row = row.as_ref();
        let kind = match (row, &icon) {
            (Some(row), _) => row.kind.clone(),
            (None, Some(_)) => SessionKind::Agent,
            (None, None) => SessionKind::Terminal,
        };
        let pending = self.gx_store_stage_pending_session(
            &closed.project_key(),
            kind,
            title.trim(),
            false,
            row.and_then(|row| row.agent_id.as_deref()),
            icon.as_deref(),
            row.and_then(|row| row.agent_name.as_deref()),
            false,
            cx,
        )?;
        self.gx_store_say_row_work(&pending, Some(RowWork::Reopening), cx);
        Some(pending)
    }

    /// The chat `pending` stood for is there as `made`, or could not be made. True when its row was closed meanwhile,
    /// so nothing opens.
    pub(crate) fn gx_store_chat_was_made(
        &mut self,
        pending: Option<SessionKey>,
        made: Option<&SessionKey>,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let Some(pending) = pending else {
            return false;
        };
        self.gx_store_say_row_work(&pending, None, cx);
        match made {
            Some(made) => {
                let landed = self.gx_store_finish_pending_create(Some(&pending), made, cx);
                landed == super::create::Landed::Closed
            }
            None => {
                self.gx_store_cancel_pending_session(Some(&pending), cx);
                false
            }
        }
    }
}
