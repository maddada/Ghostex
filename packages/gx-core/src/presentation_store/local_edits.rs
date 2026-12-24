//! Local-first edits: hides and optimistic patches. None of them touches the revision.

use crate::row_work::RowWork;
use std::borrow::Cow;

use ghostex_gx_protocol::{LifecycleState, PresentationSession};

use super::store::{MachinePresentation, PresentationStore};
use crate::change::{ChangeSummary, IgnoredReason};
use crate::keys::{ProjectKey, SessionKey};
use crate::overlay::{
    is_pending_session_id, PatchVerdict, PendingSession, ProjectRename, SessionPatch, StoredPatch,
};

impl PresentationStore {
    /// Hides a session locally (a local-first close). Returns whether it was visible before.
    pub fn hide_session(&mut self, key: &SessionKey) -> ChangeSummary {
        let Some(entry) = self.machines.get_mut(&key.machine) else {
            return ChangeSummary::ignored(IgnoredReason::UnknownTarget);
        };
        let was_visible = entry
            .effective_session(&key.project_id, &key.session_id)
            .is_some();
        entry
            .overlays
            .pending_sessions
            .remove(&key.project_id, &key.session_id);
        if !is_pending_session_id(&key.session_id) {
            entry
                .overlays
                .hidden_sessions
                .insert(&key.project_id, &key.session_id, ());
        }
        let mut summary = ChangeSummary::default();
        if was_visible {
            summary.note_session_removed(key.clone());
            summary.note_session_order_changed(key.project_key());
        }
        summary
    }

    /// Stages an optimistic sidebar row before gxserver confirms session creation.
    pub fn stage_pending_session(
        &mut self,
        key: &SessionKey,
        session: PresentationSession,
        expires_at_ms: u64,
    ) -> ChangeSummary {
        let Some(entry) = self.machines.get_mut(&key.machine) else {
            return ChangeSummary::ignored(IgnoredReason::UnknownTarget);
        };
        let Some(loaded) = entry.loaded() else {
            return ChangeSummary::ignored(IgnoredReason::UnknownTarget);
        };
        if loaded.project(&key.project_id).is_none() {
            return ChangeSummary::ignored(IgnoredReason::UnknownTarget);
        }
        if loaded
            .server_session(&key.project_id, &key.session_id)
            .is_some()
        {
            return ChangeSummary::default();
        }
        entry
            .overlays
            .hidden_sessions
            .remove(&key.project_id, &key.session_id);
        entry.overlays.pending_sessions.insert(
            &key.project_id,
            &key.session_id,
            PendingSession {
                session,
                expires_at_ms,
            },
        );
        let mut summary = ChangeSummary::default();
        summary.note_session_changed(key.clone());
        summary.note_session_order_changed(key.project_key());
        summary
    }

    /// Moves a staged pending row from its temporary key to the real session key returned by
    /// gxserver, avoiding any flicker before the server's presentation delta arrives.
    pub fn promote_pending_session(&mut self, from: &SessionKey, to: &SessionKey) -> ChangeSummary {
        let mut summary = ChangeSummary::default();
        let removed = self.machines.get_mut(&from.machine).and_then(|entry| {
            entry
                .overlays
                .pending_sessions
                .remove(&from.project_id, &from.session_id)
        });
        let Some(mut pending) = removed else {
            return summary;
        };
        summary.note_session_removed(from.clone());
        summary.note_session_order_changed(from.project_key());
        let Some(target) = self.machines.get_mut(&to.machine) else {
            return summary;
        };
        if target
            .overlays
            .is_session_hidden(&to.project_id, &to.session_id)
        {
            return summary;
        }
        let already_arrived = target.loaded().is_some_and(|loaded| {
            loaded
                .server_session(&to.project_id, &to.session_id)
                .is_some()
        });
        if already_arrived {
            return summary;
        }
        let old_suffix = format!(":{}", pending.session.session_id);
        if let Some(prefix) = pending.session.sort_key.strip_suffix(&old_suffix) {
            pending.session.sort_key = format!("{prefix}:{}", to.session_id);
        }
        pending.session.project_id = to.project_id.clone();
        pending.session.session_id = to.session_id.clone();
        pending.session.group_id = format!("{}:active", to.project_id);
        target
            .overlays
            .pending_sessions
            .insert(&to.project_id, &to.session_id, pending);
        summary.note_session_changed(to.clone());
        summary.note_session_order_changed(to.project_key());
        summary
    }

    /// Drops an optimistically staged pending row (create failed, cancelled, or superseded).
    pub fn remove_pending_session(&mut self, key: &SessionKey) -> ChangeSummary {
        let Some(entry) = self.machines.get_mut(&key.machine) else {
            return ChangeSummary::default();
        };
        let removed = entry
            .overlays
            .pending_sessions
            .remove(&key.project_id, &key.session_id)
            .is_some();
        let mut summary = ChangeSummary::default();
        if removed
            && entry.loaded().is_none_or(|loaded| {
                loaded
                    .server_session(&key.project_id, &key.session_id)
                    .is_none()
            })
        {
            summary.note_session_removed(key.clone());
            summary.note_session_order_changed(key.project_key());
        }
        summary
    }

    /// Takes a local hide back (the close request failed).
    pub fn unhide_session(&mut self, key: &SessionKey) -> ChangeSummary {
        let Some(entry) = self.machines.get_mut(&key.machine) else {
            return ChangeSummary::ignored(IgnoredReason::UnknownTarget);
        };
        let mut summary = ChangeSummary::default();
        if entry
            .overlays
            .hidden_sessions
            .remove(&key.project_id, &key.session_id)
            .is_some()
            && entry
                .effective_session(&key.project_id, &key.session_id)
                .is_some()
        {
            summary.note_session_changed(key.clone());
            summary.note_session_order_changed(key.project_key());
        }
        summary
    }

    /// Hides a project locally (close to recent) until the daemon's removal arrives.
    pub fn hide_project(&mut self, key: &ProjectKey) -> ChangeSummary {
        let Some(entry) = self.machines.get_mut(&key.machine) else {
            return ChangeSummary::ignored(IgnoredReason::UnknownTarget);
        };
        let mut summary = ChangeSummary::default();
        let exists = entry
            .loaded()
            .is_some_and(|loaded| loaded.project(&key.project_id).is_some());
        if entry
            .overlays
            .hidden_projects
            .insert(key.project_id.clone())
            && exists
        {
            summary.note_project_removed(key.clone());
            summary.note_project_order_changed(key.machine.clone());
        }
        summary
    }

    pub fn unhide_project(&mut self, key: &ProjectKey) -> ChangeSummary {
        let Some(entry) = self.machines.get_mut(&key.machine) else {
            return ChangeSummary::ignored(IgnoredReason::UnknownTarget);
        };
        let mut summary = ChangeSummary::default();
        let exists = entry
            .loaded()
            .is_some_and(|loaded| loaded.project(&key.project_id).is_some());
        if entry.overlays.hidden_projects.remove(&key.project_id) && exists {
            summary.note_project_changed(key.clone());
            summary.note_project_order_changed(key.machine.clone());
        }
        summary
    }

    /// Shows a project's new name before its computer has answered. `Overlays::project_renames` keeps
    /// it on the rows that still arrive with the old one.
    pub fn rename_project(&mut self, key: &ProjectKey, title: &str) -> ChangeSummary {
        let Some(entry) = self.machines.get_mut(&key.machine) else {
            return ChangeSummary::ignored(IgnoredReason::UnknownTarget);
        };
        let Some(project) = entry.loaded_project_mut(&key.project_id) else {
            return ChangeSummary::ignored(IgnoredReason::UnknownTarget);
        };
        let shown = std::mem::replace(&mut project.title, title.to_string());
        let mut summary = ChangeSummary::default();
        if shown != title {
            // Renamed again before the first answer: the computer still sends the first name.
            let earlier = entry.overlays.project_renames.remove(&key.project_id);
            let base_title = earlier.map_or(shown, |rename| rename.base_title);
            entry.overlays.project_renames.insert(
                key.project_id.clone(),
                ProjectRename {
                    title: title.to_string(),
                    base_title,
                },
            );
            summary.note_project_changed(key.clone());
        }
        summary
    }

    /// The rename to `title` failed: the project has its computer's name again, unless it was
    /// renamed once more since.
    pub fn take_back_project_rename(&mut self, key: &ProjectKey, title: &str) -> ChangeSummary {
        let mut summary = ChangeSummary::default();
        let Some(entry) = self.machines.get_mut(&key.machine) else {
            return summary;
        };
        let Some(rename) = entry
            .overlays
            .project_renames
            .get(&key.project_id)
            .filter(|rename| rename.title == title)
            .cloned()
        else {
            return summary;
        };
        entry.overlays.project_renames.remove(&key.project_id);
        if let Some(project) = entry.loaded_project_mut(&key.project_id) {
            project.title = rename.base_title;
            summary.note_project_changed(key.clone());
        }
        summary
    }

    /// Says on a session's row what is being done to it; `None` when it is done or failed.
    pub fn set_row_work(&mut self, key: &SessionKey, work: Option<RowWork>) -> ChangeSummary {
        let Some(entry) = self.machines.get_mut(&key.machine) else {
            return ChangeSummary::ignored(IgnoredReason::UnknownTarget);
        };
        let said = &mut entry.overlays.row_work;
        let before = match work {
            Some(work) => said.insert(&key.project_id, &key.session_id, work),
            None => said.remove(&key.project_id, &key.session_id),
        };
        let mut summary = ChangeSummary::default();
        if before != work {
            summary.note_session_changed(key.clone());
        }
        summary
    }

    /// `reorderPresentationProjectSessions`: the local-first half of a manual session reorder.
    ///
    /// CDXC:Sessions 2026-09-21 WHY:
    /// gxserver owns the durable `sidebarOrder`, but `/api/updateSessionOrder` is awaited and the
    /// row has to move under the user's finger, so the client writes the same value into its own
    /// copy first. It is a direct edit of the daemon rows and NOT a [`SessionPatch`] overlay, for
    /// the reason the TypeScript writes it the same way: an overlay would expire (60 s, declared
    /// difference 24) and the order would silently snap back to the daemon's old one if the row
    /// were never re-sent, which is the oscillation this whole family exists to prevent. A row the
    /// daemon does send again replaces it whole, overlays included, which is the correction.
    ///
    /// The saved rows start at 1000 so a session created later, with sidebar order 0, leads the
    /// manual list (`CDXC:Sessions 2026-06-05-12:30`).
    pub fn reorder_project_sessions(
        &mut self,
        project: &ProjectKey,
        ordered_session_ids: &[String],
    ) -> ChangeSummary {
        let Some(entry) = self.machines.get_mut(&project.machine) else {
            return ChangeSummary::ignored(IgnoredReason::UnknownTarget);
        };
        let Some(loaded) = entry.loaded_mut() else {
            return ChangeSummary::ignored(IgnoredReason::UnknownTarget);
        };
        let mut touched_groups: Vec<String> = Vec::new();
        let mut changed = false;
        for (index, session_id) in ordered_session_ids.iter().enumerate() {
            let sidebar_order = ((index + 1) * 1_000) as f64;
            let Some(session) = loaded.session_mut(&project.project_id, session_id) else {
                continue;
            };
            if session.sidebar_order == Some(sidebar_order) {
                continue;
            }
            session.sidebar_order = Some(sidebar_order);
            session.sort_key = sort_key_with_sidebar_order(session, sidebar_order);
            changed = true;
            if !touched_groups.contains(&session.group_id) {
                touched_groups.push(session.group_id.clone());
            }
        }
        if !changed {
            return ChangeSummary::default();
        }
        for group_id in touched_groups {
            loaded.rebuild_group_session_ids(&project.project_id, &group_id);
        }
        let mut summary = ChangeSummary::default();
        summary.note_session_order_changed(project.clone());
        summary
    }

    /// The local-first half of a Unified sidebar pinned reorder: each session takes the
    /// `sidebarOrder` the drop gave it (the pin call carries the same value to its machine's
    /// gxserver), on whichever machine it is. A direct edit of the daemon rows, like
    /// [`Self::reorder_project_sessions`], so it is corrected by the next row the daemon sends.
    pub fn set_session_sidebar_orders(&mut self, orders: &[(SessionKey, i64)]) -> ChangeSummary {
        let mut summary = ChangeSummary::default();
        let mut touched: Vec<(ProjectKey, String)> = Vec::new();
        for (key, order) in orders {
            let Some(loaded) = self
                .machines
                .get_mut(&key.machine)
                .and_then(MachinePresentation::loaded_mut)
            else {
                continue;
            };
            let Some(session) = loaded.session_mut(&key.project_id, &key.session_id) else {
                continue;
            };
            let sidebar_order = *order as f64;
            if session.sidebar_order == Some(sidebar_order) {
                continue;
            }
            session.sidebar_order = Some(sidebar_order);
            session.sort_key = sort_key_with_sidebar_order(session, sidebar_order);
            // The row carries the order (`SessionRow::sidebar_order`), so it is built again.
            summary.note_session_changed(key.clone());
            let group = (key.project_key(), session.group_id.clone());
            if !touched.contains(&group) {
                touched.push(group);
            }
        }
        for (project, group_id) in touched {
            if let Some(loaded) = self
                .machines
                .get_mut(&project.machine)
                .and_then(MachinePresentation::loaded_mut)
            {
                loaded.rebuild_group_session_ids(&project.project_id, &group_id);
            }
            summary.note_session_order_changed(project);
        }
        summary
    }

    /// Overlays an optimistic patch on a session. The revision is untouched.
    ///
    /// Refused when the store does not hold the session (there is nothing to overlay). A patch the
    /// daemon row already agrees with is not stored: it would have nothing to do, and would later
    /// look like a pending overlay to a newer daemon value.
    pub fn patch_session(&mut self, key: &SessionKey, patch: SessionPatch) -> ChangeSummary {
        let Some(entry) = self.machines.get_mut(&key.machine) else {
            return ChangeSummary::ignored(IgnoredReason::UnknownTarget);
        };
        let Some(server) = entry
            .loaded()
            .and_then(|loaded| loaded.server_session(&key.project_id, &key.session_id))
        else {
            return ChangeSummary::ignored(IgnoredReason::UnknownTarget);
        };
        let before = entry
            .effective_session(&key.project_id, &key.session_id)
            .map(Cow::into_owned);
        let earlier = entry
            .overlays
            .session_patches
            .get(&key.project_id, &key.session_id);
        let patch = match earlier {
            Some(earlier) => patch.over(&earlier.patch),
            None => patch,
        };
        let stored = StoredPatch::new(patch, server);
        if stored.verdict(server) == PatchVerdict::Pending {
            entry
                .overlays
                .session_patches
                .insert(&key.project_id, &key.session_id, stored);
        } else {
            entry
                .overlays
                .session_patches
                .remove(&key.project_id, &key.session_id);
        }
        Self::session_change_since(entry, key, before)
    }

    /// Drops a session's optimistic patch (the request it anticipated failed).
    pub fn clear_session_patch(&mut self, key: &SessionKey) -> ChangeSummary {
        let Some(entry) = self.machines.get_mut(&key.machine) else {
            return ChangeSummary::ignored(IgnoredReason::UnknownTarget);
        };
        let before = entry
            .effective_session(&key.project_id, &key.session_id)
            .map(Cow::into_owned);
        entry
            .overlays
            .session_patches
            .remove(&key.project_id, &key.session_id);
        Self::session_change_since(entry, key, before)
    }

    /// Takes back what `refused` showed: its request failed. What other presses showed on the same
    /// session stays.
    pub fn take_back_session_patch(
        &mut self,
        key: &SessionKey,
        refused: &SessionPatch,
    ) -> ChangeSummary {
        let shown = self.machines.get(&key.machine).and_then(|entry| {
            let patches = &entry.overlays.session_patches;
            patches.get(&key.project_id, &key.session_id)
        });
        let Some(shown) = shown else {
            return ChangeSummary::default();
        };
        let left = shown.patch.clone().without(refused);
        let mut summary = self.clear_session_patch(key);
        if !left.is_empty() {
            summary.merge(self.patch_session(key, left));
        }
        summary
    }

    fn session_change_since(
        entry: &MachinePresentation,
        key: &SessionKey,
        before: Option<PresentationSession>,
    ) -> ChangeSummary {
        let after = entry.effective_session(&key.project_id, &key.session_id);
        let mut summary = ChangeSummary::default();
        if before.as_ref() != after.as_deref() {
            summary.note_session_changed(key.clone());
        }
        summary
    }

    /// Drops every patch and staged pending session whose expiry has passed.
    pub fn expire_patches(&mut self, now_ms: u64) -> ChangeSummary {
        let mut summary = ChangeSummary::default();
        for (machine, entry) in &mut self.machines {
            let expired: Vec<(String, String)> = entry
                .overlays
                .session_patches
                .iter()
                .filter(|(_, _, stored)| stored.patch.expires_at_ms <= now_ms)
                .map(|(project_id, session_id, _)| (project_id.to_string(), session_id.to_string()))
                .collect();
            for (project_id, session_id) in expired {
                entry
                    .overlays
                    .session_patches
                    .remove(&project_id, &session_id);
                summary.note_session_changed(SessionKey {
                    machine: machine.clone(),
                    project_id,
                    session_id,
                });
            }
            let expired_pending: Vec<(String, String)> = entry
                .overlays
                .pending_sessions
                .iter()
                .filter(|(_, _, pending)| pending.expires_at_ms <= now_ms)
                .map(|(project_id, session_id, _)| (project_id.to_string(), session_id.to_string()))
                .collect();
            for (project_id, session_id) in expired_pending {
                entry
                    .overlays
                    .pending_sessions
                    .remove(&project_id, &session_id);
                let server_has_it = entry.loaded().is_some_and(|loaded| {
                    loaded.server_session(&project_id, &session_id).is_some()
                });
                if !server_has_it {
                    summary.note_session_removed(SessionKey {
                        machine: machine.clone(),
                        project_id: project_id.clone(),
                        session_id,
                    });
                    summary.note_session_order_changed(ProjectKey {
                        machine: machine.clone(),
                        project_id,
                    });
                }
            }
        }
        summary
    }
}

/// `createPresentationSessionSortKeyWithSidebarOrder`. The manual order comes FIRST, before the
/// active and pin ranks, which is what lets a saved Manual Sorting order be exact; the ranks after
/// it are the same ones the daemon's own key carries, so a row the daemon re-sends lands in the
/// same place.
fn sort_key_with_sidebar_order(session: &PresentationSession, sidebar_order: f64) -> String {
    let active_rank = match session.lifecycle_state {
        LifecycleState::Running | LifecycleState::Sleeping => '0',
        _ => '1',
    };
    let pin_rank = if session.is_pinned {
        '0'
    } else if session.is_parked {
        '3'
    } else if session.session_tag.as_deref() == Some("favorite") || session.is_favorite {
        '1'
    } else {
        '2'
    };
    let timestamp = session
        .last_active_at
        .as_deref()
        .unwrap_or(session.updated_at.as_str());
    // `String(sidebarOrder).padStart(12, '0')`: JavaScript prints an integral Number without a
    // decimal point, and every value written here is `(index + 1) * 1000`, so the text is the
    // integer's.
    format!(
        "{:0>12}:{active_rank}:{pin_rank}:{timestamp}:{}",
        sidebar_order as i64, session.session_id
    )
}
