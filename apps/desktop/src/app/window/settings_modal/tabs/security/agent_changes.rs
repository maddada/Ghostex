//! The first rows of "What agents did": what agents changed in Ghostex, newest first, each with
//! Undo (`/api/agentControls` `changes` and `undo`, server/src/agent_controls/). The phone shows the
//! same list in its Permissions page and `ghostex changes` prints it.

use super::super::super::fields::{
    ButtonVariant, FoldFrame, FoldRow, Wait, keep_answer, last_answer, settings_button,
    settings_fold_row, settings_list_item, settings_note_row,
};
use super::super::super::palette::SettingsPalette;
use super::super::super::store::store_gxserver_rpc;
use super::super::permissions::PAGE;
use super::{CALL_TIMEOUT, SecurityTab, when};
use gpui::{AnyElement, Context, IntoElement, ParentElement as _, div};
use serde_json::{Value, json};
use std::time::Duration;

const ENDPOINT: &str = "/api/agentControls";
/// Undoing can write settings or files, which takes longer than reading the list.
const UNDO_TIMEOUT: Duration = Duration::from_secs(30);
const FIRST_SHOWN: usize = 3;
const READ: usize = 100;
/// Every change the server keeps, read once the user asks for the rest.
const READ_ALL: usize = 500;

#[derive(Default)]
pub(super) struct AgentChanges {
    /// `None` until read, and on a gxserver that keeps no list.
    rows: Option<Vec<Value>>,
    /// Whether a read of this visit worked, once one ended. Until one did, `rows` are the last
    /// visit's, and Undo waits.
    read: Option<bool>,
    wait: Wait,
    all_shown: bool,
    /// The change an Undo is running for.
    undoing: Option<i64>,
    error: Option<String>,
    /// Why the list could not be read just now.
    unread: Option<String>,
    /// Goes up when an Undo lands, so a read that started before it is dropped.
    undone: u64,
}

/// What this page draws of a change, without the values it changed.
fn change_to_keep(change: &Value) -> Value {
    const DRAWN: [&str; 8] = [
        "id",
        "title",
        "detail",
        "who",
        "atMs",
        "undoneAtMs",
        "undoneBy",
        "canUndo",
    ];
    let drawn = |key: &str| Some((key.to_string(), change.get(key)?.clone()));
    Value::Object(DRAWN.into_iter().filter_map(drawn).collect())
}

impl AgentChanges {
    pub(super) fn of_the_last_visit(cx: &Context<SecurityTab>) -> Self {
        Self {
            wait: Wait::begin(cx),
            rows: last_answer(PAGE, None, "changes"),
            ..Self::default()
        }
    }

    /// Shows `change` as it is now, ahead of the list being read again.
    fn replace(&mut self, change: &Value) {
        let row = self
            .rows
            .iter_mut()
            .flatten()
            .find(|row| row["id"].is_i64() && row["id"] == change["id"]);
        if let Some(row) = row {
            *row = change.clone();
        }
    }
}

impl SecurityTab {
    /// How high the list is, is known, or it couldn't be read.
    pub(in super::super) fn knows_the_changes(&self) -> bool {
        self.changes.read.is_some() || self.changes.rows.is_some()
    }

    pub(super) fn reload_agent_changes(&mut self, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        let undone = self.changes.undone;
        let limit = if self.changes.all_shown {
            READ_ALL
        } else {
            READ
        };
        store_gxserver_rpc(
            &self.store.clone(),
            ENDPOINT,
            json!({ "op": "changes", "limit": limit }),
            CALL_TIMEOUT,
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    if page.changes.undone != undone {
                        return;
                    }
                    page.changes.read = Some(result.is_ok() || page.changes.read == Some(true));
                    match result {
                        Ok(answer) => {
                            page.changes.rows = answer["changes"].as_array().cloned();
                            if let Some(rows) = &page.changes.rows {
                                let kept: Vec<Value> =
                                    rows.iter().take(READ).map(change_to_keep).collect();
                                keep_answer(PAGE, None, "changes", kept);
                            }
                            page.changes.unread = None;
                        }
                        // An older gxserver keeps no list.
                        Err(error) if error.contains("No gxserver endpoint") => {
                            page.changes.unread = None;
                        }
                        Err(error) => page.changes.unread = Some(error),
                    }
                    cx.notify();
                });
            },
            cx,
        );
    }

    fn undo_agent_change(&mut self, id: i64, cx: &mut Context<Self>) {
        self.changes.undoing = Some(id);
        self.changes.error = None;
        let this = cx.weak_entity();
        store_gxserver_rpc(
            &self.store.clone(),
            ENDPOINT,
            json!({ "op": "undo", "id": id }),
            UNDO_TIMEOUT,
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    page.changes.undoing = None;
                    page.changes.error = match result {
                        Ok(answer) => {
                            page.changes.replace(&answer["undone"]);
                            page.changes.undone += 1;
                            None
                        }
                        Err(error) => Some(error),
                    };
                    page.reload_agent_changes(cx);
                    cx.notify();
                });
            },
            cx,
        );
        cx.notify();
    }

    /// The newest changes, then the row that shows the rest under it; nothing on a gxserver that
    /// keeps no list.
    pub(super) fn agent_change_rows(
        &mut self,
        p: &SettingsPalette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut rows: Vec<AnyElement> = Vec::new();
        let unread = self.changes.unread.clone();
        if self.changes.rows.is_none() && unread.is_none() {
            return rows;
        }
        let list = self.changes.rows.clone().unwrap_or_default();
        if let Some(error) = &self.changes.error {
            rows.push(settings_note_row(p, error.clone()));
        }
        if let Some(error) = &unread {
            rows.push(settings_note_row(
                p,
                ghostex_i18n::tr_args(
                    "The list could not be read just now: {error}",
                    &[("error", error)],
                ),
            ));
        }
        if list.is_empty() && unread.is_none() {
            rows.push(settings_note_row(
                p,
                "Nothing yet. When an agent changes a setting, a feature, a model or a project, it shows here.",
            ));
        }
        for change in list.iter().take(FIRST_SHOWN) {
            rows.push(self.agent_change_row(change, p, cx));
        }
        if list.len() <= FIRST_SHOWN {
            return rows;
        }
        let all = self.changes.all_shown;
        let label = if all {
            ghostex_i18n::tr("Show fewer").to_string()
        } else if list.len() == READ {
            ghostex_i18n::tr("Show all").to_string()
        } else {
            ghostex_i18n::tr_args(
                "Show {count} more",
                &[("count", &(list.len() - FIRST_SHOWN).to_string())],
            )
        };
        rows.push(settings_fold_row(
            p,
            FoldRow {
                id: "agent-changes-more".into(),
                label: label.into(),
                open: all,
                frame: FoldFrame::SectionRow,
                trailing: None,
                held_open: None,
            },
            |page: &mut Self, _window, cx| {
                page.changes.all_shown = !page.changes.all_shown;
                page.reload_agent_changes(cx);
                cx.notify();
            },
            cx,
        ));
        if all {
            for change in &list[FIRST_SHOWN..] {
                rows.push(self.agent_change_row(change, p, cx));
            }
        }
        rows
    }

    fn agent_change_row(
        &self,
        change: &Value,
        p: &SettingsPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let text = |key: &str| change[key].as_str().unwrap_or_default().to_string();
        let mut parts = vec![
            text("detail"),
            ghostex_i18n::tr_args("By {who}", &[("who", &text("who"))]),
        ];
        parts.push(when(change["atMs"].as_i64().unwrap_or_default()));
        if !change["undoneAtMs"].is_null() {
            parts.push(ghostex_i18n::tr_args(
                "Undone by {who}",
                &[("who", &text("undoneBy"))],
            ));
        }
        parts.retain(|part| !part.is_empty());
        let id = change["id"].as_i64().unwrap_or_default();
        let undo = (change["canUndo"] == true).then(|| {
            let running = self.changes.undoing == Some(id);
            settings_button(
                p,
                format!("agent-change-undo-{id}"),
                if running { "Undoing\u{2026}" } else { "Undo" },
                None,
                ButtonVariant::Outline,
                (self.changes.wait)
                    .off(
                        self.changes.read == Some(true),
                        self.changes.read.is_some(),
                        cx,
                    )
                    .or(self.changes.undoing.is_some()),
                None,
                move |page: &mut Self, _window, cx| page.undo_agent_change(id, cx),
                cx,
            )
        });
        settings_list_item(
            p,
            None,
            None,
            crate::app::screenshot_mode::masked_string(text("title")),
            Some(
                div()
                    .child(crate::app::screenshot_mode::masked_string(
                        parts.join(" \u{b7} "),
                    ))
                    .into_any_element(),
            ),
            undo,
        )
    }
}
