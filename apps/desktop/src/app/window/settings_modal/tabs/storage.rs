//! Settings > Storage (id `storage`), under Extensions: Install and Uninstall of the Storage disk
//! scanner (the `storage` extension component, through `/api/extensionComponents` as Collab's
//! is), the cleanups gxserver runs by itself, the low-space notice and Clean up now (a dry run
//! listed first, then run for real). The rows are packages/settings-catalog/src/pages/storage.rs,
//! where the CDXC:Storage 2026-12-16 decision lives; the rail's Storage page is
//! apps/desktop/src/app/native_storage/.
use super::super::super::native_modal_kit::*;
use super::super::catalog::{module, settings_catalog};
use super::super::fields::{
    ButtonVariant, FieldStates, RowSpec, SettingsDialogSpec, SettingsPage, card_inset,
    dialog_footer, reset_key, select_field, setting_row, settings_button, settings_dialog,
    settings_section, toggle_field,
};
use super::super::model::SettingsTabId;
use super::super::page::{PageBlock, settings_page};
use super::super::palette::SettingsPalette;
use super::super::rail::{rail_pages, render_no_matches};
use super::super::store::{SettingsStore, refresh_collab_component, store_gxserver_rpc};
use super::extensions::place::{extension_place, open_place};
use crate::app::native_storage::format;
use ghostex_gx_protocol::storage_component::{
    CleanUpReply, CleanUpRequest, STORAGE_CLEAN_UP_ENDPOINT, STORAGE_COMPONENT,
    STORAGE_STATE_ENDPOINT, SpaceKind, StorageState,
};
use gpui::{
    AnyElement, AnyView, App, AppContext as _, Context, Entity, FocusHandle,
    InteractiveElement as _, IntoElement, ParentElement as _, Render,
    StatefulInteractiveElement as _, Styled as _, Task, Window, div, px,
};
use gpui_component::{h_flex, v_flex};
use serde_json::{Value, json};
use std::time::Duration;
use web_time::Instant;

const CALL_TIMEOUT: Duration = Duration::from_secs(10);
const CLEAN_UP_TIMEOUT: Duration = Duration::from_secs(600);
/// How often the page reads the scanner's state while an install or uninstall is under way.
const WORKING_EVERY: Duration = Duration::from_secs(2);

pub(crate) fn storage_tab_view(store: &Entity<SettingsStore>, cx: &mut App) -> AnyView {
    cx.new(|cx| StorageTab::new(store.clone(), cx)).into()
}

/// Clean up now's preview and its run.
struct CleanUp {
    /// The dry run's answer; `None` while it is read.
    preview: Option<CleanUpReply>,
    running: bool,
    error: Option<String>,
}

pub(crate) struct StorageTab {
    store: Entity<SettingsStore>,
    fields: FieldStates,
    state: Option<StorageState>,
    /// The last read failed (an older gxserver without Storage answers nothing).
    error: Option<String>,
    /// Install or Uninstall was pressed and gxserver hasn't answered yet.
    busy: bool,
    /// Install waits for the owner's approval: since when.
    waiting_since: Option<Instant>,
    clean_up: Option<CleanUp>,
    /// What Clean up now gave back, shown under its row.
    freed: Option<String>,
    confirm_focus: FocusHandle,
    was_active: bool,
    _refresh: Option<Task<()>>,
}

impl SettingsPage for StorageTab {
    fn settings_store(&self) -> &Entity<SettingsStore> {
        &self.store
    }

    fn field_states(&mut self) -> &mut FieldStates {
        &mut self.fields
    }
}

impl StorageTab {
    fn new(store: Entity<SettingsStore>, cx: &mut Context<Self>) -> Self {
        cx.observe(&store, |page: &mut Self, store, cx| {
            let active = store.read(cx).active_tab() == SettingsTabId::Storage;
            if active && !page.was_active {
                page.reload(cx);
            }
            page.was_active = active;
            cx.notify();
        })
        .detach();
        let refresh = cx.spawn(async move |page, cx| {
            loop {
                let _ = page.update(cx, |page, cx| {
                    if page.store.read(cx).active_tab() == SettingsTabId::Storage
                        && page.under_way()
                    {
                        page.reload(cx);
                    }
                });
                cx.background_executor().timer(WORKING_EVERY).await;
            }
        });
        let mut page = Self {
            store,
            fields: FieldStates::default(),
            state: None,
            error: None,
            busy: false,
            waiting_since: None,
            clean_up: None,
            freed: None,
            confirm_focus: cx.focus_handle(),
            was_active: true,
            _refresh: Some(refresh),
        };
        page.reload(cx);
        page
    }

    fn under_way(&self) -> bool {
        // An approval nobody gives stops being followed after ten minutes.
        self.waiting_since
            .is_some_and(|since| since.elapsed() < Duration::from_secs(600))
            || self.state.as_ref().is_some_and(|state| {
                matches!(
                    state.phase.as_str(),
                    "downloading" | "installing" | "removing"
                )
            })
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        if !self.store.read(cx).request().gxserver_rpc_available {
            self.error = Some("Ghostex's background service is not reachable.".to_string());
            cx.notify();
            return;
        }
        let this = cx.weak_entity();
        store_gxserver_rpc(
            &self.store.clone(),
            STORAGE_STATE_ENDPOINT,
            json!({}),
            CALL_TIMEOUT,
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    match result.and_then(|answer| {
                        serde_json::from_value::<StorageState>(answer)
                            .map_err(|_| "This Ghostex can't read Storage's state.".to_string())
                    }) {
                        Ok(state) => {
                            if state.installed {
                                page.waiting_since = None;
                            }
                            crate::app::native_storage::note_storage_installed(state.installed, cx);
                            page.state = Some(state);
                            page.error = None;
                        }
                        Err(error) => page.error = Some(error),
                    }
                    cx.notify();
                });
            },
            cx,
        );
    }

    /// Install or Uninstall. Install answers with the owner's approval request; gxserver installs
    /// the scanner itself once they approve, and the page follows it by reading again.
    fn component_op(&mut self, op: &'static str, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.error = None;
        let this = cx.weak_entity();
        store_gxserver_rpc(
            &self.store.clone(),
            "/api/extensionComponents",
            json!({ "op": op, "name": STORAGE_COMPONENT }),
            Duration::from_secs(60),
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    page.busy = false;
                    match result {
                        Ok(_) => {}
                        Err(error)
                            if op == "install" && error.to_lowercase().contains("approv") =>
                        {
                            page.waiting_since = Some(Instant::now());
                        }
                        Err(error) => page.error = Some(error),
                    }
                    // The Extensions page's list carries Storage beside Collab.
                    refresh_collab_component(&page.store, cx);
                    page.reload(cx);
                    cx.notify();
                });
            },
            cx,
        );
    }

    /// Clean up now: asks what the switched-on cleanups would remove, and shows it to confirm.
    fn preview_clean_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.freed = None;
        self.clean_up = Some(CleanUp {
            preview: None,
            running: false,
            error: None,
        });
        self.confirm_focus.focus(window, cx);
        self.call_clean_up(true, cx);
    }

    fn call_clean_up(&mut self, dry_run: bool, cx: &mut Context<Self>) {
        if !dry_run && let Some(clean_up) = self.clean_up.as_mut() {
            clean_up.running = true;
            clean_up.error = None;
        }
        cx.notify();
        let request = CleanUpRequest {
            groups: Vec::new(),
            dry_run,
        };
        let this = cx.weak_entity();
        store_gxserver_rpc(
            &self.store.clone(),
            STORAGE_CLEAN_UP_ENDPOINT,
            serde_json::to_value(&request).unwrap_or(Value::Null),
            if dry_run {
                CALL_TIMEOUT * 6
            } else {
                CLEAN_UP_TIMEOUT
            },
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    let reply = result.and_then(|answer| {
                        serde_json::from_value::<CleanUpReply>(answer)
                            .map_err(|_| "This Ghostex can't run Clean up now.".to_string())
                    });
                    match (dry_run, reply) {
                        (true, Ok(reply)) => {
                            if let Some(clean_up) = page.clean_up.as_mut() {
                                clean_up.preview = Some(reply);
                            }
                        }
                        (false, Ok(reply)) => {
                            page.clean_up = None;
                            page.freed = Some(match (reply.freed_bytes, reply.refused.len()) {
                                (bytes, 0) => ghostex_i18n::tr_args(
                                    "Freed {size}.",
                                    &[("size", &format::freed(bytes))],
                                ),
                                (bytes, kept) => ghostex_i18n::tr_args(
                                    "Freed {size}. {count} kept: they still hold work.",
                                    &[
                                        ("size", &format::freed(bytes)),
                                        ("count", &kept.to_string()),
                                    ],
                                ),
                            });
                        }
                        (_, Err(error)) => {
                            if let Some(clean_up) = page.clean_up.as_mut() {
                                clean_up.running = false;
                                clean_up.error = Some(error);
                            }
                        }
                    }
                    cx.notify();
                });
            },
            cx,
        );
    }

    fn close_clean_up(&mut self, cx: &mut Context<Self>) {
        if self
            .clean_up
            .as_ref()
            .is_some_and(|clean_up| clean_up.running)
        {
            return;
        }
        self.clean_up = None;
        cx.notify();
    }

    fn install_rows(&mut self, p: &SettingsPalette, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let state = self.state.clone().unwrap_or_default();
        let working = matches!(
            state.phase.as_str(),
            "downloading" | "installing" | "removing"
        );
        let waiting = self.waiting_since.is_some() && !state.installed;
        let place = extension_place(self, STORAGE_COMPONENT, cx);
        let description = if let Some(error) = &self.error {
            error.clone()
        } else if self.state.is_none() {
            "Reading\u{2026}".to_string()
        } else if waiting {
            "Approve on this computer or your phone to install Storage.".to_string()
        } else {
            match state.phase.as_str() {
                "downloading" => "Downloading Storage\u{2026}".to_string(),
                "installing" => "Installing Storage\u{2026}".to_string(),
                "removing" => "Uninstalling Storage\u{2026}".to_string(),
                "failed" => ghostex_i18n::tr_args("Couldn't install Storage. {reason}", &[("reason", &state.phase_detail.clone().unwrap_or_default())]),
                _ if state.installed => format!("{} {}", match state.version.as_deref() { Some(version) => ghostex_i18n::tr_args("Installed ({version}).", &[("version", version)]), None => ghostex_i18n::tr("Installed.").to_string() }, ghostex_i18n::tr("Open shows what fills each of your computers' disks. Uninstall removes the scanner and its cache; the switches below keep working.")),
                _ if !state.installable => {
                    "This build of Ghostex has no Storage scanner to install.".to_string()
                }
                _ => "Not installed. Install downloads Storage's disk scanner for this computer (a few MB) and adds the Storage button to the left rail: a map of what fills each of your computers' disks.".to_string(),
            }
        };
        let place_line = place
            .as_ref()
            .filter(|_| state.installed)
            .map(|(_, line)| *line);
        let control = if state.installed {
            let uninstall = settings_button(
                p,
                "storage-uninstall",
                "Uninstall",
                None,
                ButtonVariant::Outline,
                self.busy || working,
                None,
                |page: &mut Self, _window, cx| page.component_op("uninstall", cx),
                cx,
            );
            let open = place.map(|(message, _)| {
                settings_button(
                    p,
                    "storage-open",
                    "Open",
                    None,
                    ButtonVariant::Primary,
                    false,
                    None,
                    move |page: &mut Self, window, cx| {
                        open_place(page, message.clone(), window, cx)
                    },
                    cx,
                )
            });
            h_flex()
                .items_center()
                .gap(px(8.0))
                .children(open)
                .child(uninstall)
                .into_any_element()
        } else {
            settings_button(
                p,
                "storage-install",
                if working || self.busy {
                    "Installing\u{2026}"
                } else {
                    "Install"
                },
                None,
                ButtonVariant::Primary,
                self.busy || working || waiting || !state.installable,
                None,
                |page: &mut Self, _window, cx| page.component_op("install", cx),
                cx,
            )
        };
        let mut spec = RowSpec::new("Storage").description(description);
        if let Some(line) = place_line {
            spec = spec.hint(line);
        }
        let mut rows = vec![setting_row(p, "storageInstall", spec, None, control, cx)];
        let clean_up_now = settings_button(
            p,
            "storage-clean-up-now",
            "Clean up now\u{2026}",
            None,
            ButtonVariant::Outline,
            self.clean_up.is_some(),
            None,
            |page: &mut Self, window, cx| page.preview_clean_up(window, cx),
            cx,
        );
        rows.push(setting_row(
            p,
            "storageCleanUpNow",
            RowSpec::new("Clean up now").description(
                "Runs the cleanups switched on below right away. It lists what would go first, and removes nothing until you confirm.",
            ),
            None,
            clean_up_now,
            cx,
        ));
        if let Some(freed) = self.freed.clone() {
            rows.push(card_inset(
                div()
                    .text_size(px(13.0))
                    .text_color(hsla(p.foreground))
                    .child(freed),
            ));
        }
        // CDXC:Storage 2026-12-18 DECISION: no credits line on the Storage page; the user: "remove this part, instead move these to the read me please ... also no need to mention infiniary". The disktree credit lives in README.md; its MIT notice still ships in the component archive.
        rows
    }

    fn render_clean_up_dialog(
        &self,
        p: &SettingsPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let clean_up = self.clean_up.as_ref()?;
        let (title, description, body, can_run) = match &clean_up.preview {
            None => (
                "Clean up now".to_string(),
                "Looking for what the cleanups switched on would remove\u{2026}".to_string(),
                Vec::new(),
                false,
            ),
            Some(preview) if preview.items.is_empty() => (
                "Nothing to clean up".to_string(),
                "The cleanups switched on find nothing to remove right now. Switch more on below to clean up more.".to_string(),
                Vec::new(),
                false,
            ),
            Some(preview) => {
                let bytes: u64 = preview.items.iter().map(|item| item.bytes).sum();
                let count = preview.items.len();
                let rows = preview
                    .items
                    .iter()
                    .map(|item| {
                        v_flex()
                            .py(px(6.0))
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .text_color(hsla(p.foreground))
                                    .child(format!(
                                        "{} \u{b7} {}",
                                        item.title,
                                        format::bytes(item.bytes)
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(hsla(p.muted))
                                    .child(item.detail.clone()),
                            )
                            .into_any_element()
                    })
                    .collect::<Vec<_>>();
                let list = v_flex()
                    .id("storage-clean-up-list")
                    .max_h(px(300.0))
                    .overflow_y_scroll()
                    .children(rows)
                    .into_any_element();
                (
                    match count {
                        1 => "Remove 1 item?".to_string(),
                        n => ghostex_i18n::tr_args("Remove {count} items?", &[("count", &n.to_string())]),
                    },
                    format!("{} {}{}", ghostex_i18n::tr_args("Gives {size} back.", &[("size", &format::bytes(bytes))]), ghostex_i18n::tr("These delete permanently; they come back from git or the next build."), if preview.items.iter().any(|item| { matches!(item.kind, SpaceKind::MergedWorktree | SpaceKind::IdleWorktree) }) { format!(" {}", ghostex_i18n::tr("The chats stay, asleep.")) } else { String::new() }),
                    vec![list],
                    true,
                )
            }
        };
        let mut body = body;
        if let Some(error) = &clean_up.error {
            body.push(
                div()
                    .text_size(px(12.0))
                    .text_color(hsla(p.destructive))
                    .child(crate::app::screenshot_mode::masked_string(error.clone()))
                    .into_any_element(),
            );
        }
        let cancel = settings_button(
            p,
            "storage-clean-up-cancel",
            "Cancel",
            None,
            ButtonVariant::Outline,
            clean_up.running,
            None,
            |page: &mut Self, _window, cx| page.close_clean_up(cx),
            cx,
        );
        let mut footer = vec![cancel];
        if can_run {
            footer.push(settings_button(
                p,
                "storage-clean-up-run",
                if clean_up.running {
                    "Deleting\u{2026}"
                } else {
                    "Delete permanently"
                },
                None,
                ButtonVariant::Primary,
                clean_up.running,
                None,
                |page: &mut Self, _window, cx| page.call_clean_up(false, cx),
                cx,
            ));
        }
        let focus = self.confirm_focus.clone();
        Some(settings_dialog(
            p,
            SettingsDialogSpec::new("storage-clean-up-dialog", title)
                .width(480.0)
                .spacing(20.0, 16.0)
                .description(description.into_any_element()),
            body,
            Some(dialog_footer(footer)),
            Some(&focus),
            |page: &mut Self, _window, cx| page.close_clean_up(cx),
            window,
            cx,
        ))
    }
}

impl Render for StorageTab {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (p, values, search, matching) = {
            let store = self.store.read(cx);
            let matching: Vec<SettingsTabId> = if store.is_searching() {
                rail_pages(store).into_iter().map(|page| page.tab).collect()
            } else {
                Vec::new()
            };
            (
                store.palette(),
                store.values(),
                store.tab_search(SettingsTabId::Storage),
                matching,
            )
        };
        let catalog = settings_catalog();
        let mut blocks: Vec<PageBlock> = Vec::new();
        if search.tab.is_searching && !search.has_matches() {
            let store = self.store.clone();
            blocks.push(PageBlock::plain(render_no_matches(
                &p,
                SettingsTabId::Storage,
                &matching,
                move |tab, _window, cx| store.update(cx, |store, cx| store.set_active_tab(tab, cx)),
            )));
        }

        if search.section("install").has_visible() {
            let rows = self.install_rows(&p, cx);
            blocks.extend(
                settings_section(&p, "", None, None, rows)
                    .map(|section| PageBlock::section("install", section)),
            );
        }

        if search.section("cleanUp").has_visible() {
            let mut rows: Vec<AnyElement> = Vec::new();
            let worktrees = values.bool("cleanUpMergedThreads");
            if search.row_visible("cleanUp", "cleanUpMergedThreads") {
                // CDXC:Storage 2026-12-16: moved here from General › Sidebar's "Clean up merged
                // threads by themselves" (Q4 "One setting, moved to Storage"); same key and default.
                rows.push(toggle_field(
                    self,
                    &p,
                    "cleanUpMergedThreads",
                    RowSpec::new("Auto clean worktrees")
                        .description("Removes a worktree Ghostex made once its branch is merged and it has nothing uncommitted or unpushed, or once no one has used it for the days below, after saving its unsaved work to a hidden git commit. Never one whose chat is running or waiting on you; the chat stays, asleep.")
                        .keyed(&values, "cleanUpMergedThreads"),
                    worktrees,
                    cx,
                ));
            }
            if worktrees && search.row_visible("cleanUp", "storageWorktreeIdleDays") {
                rows.push(self.days_row(
                    &p,
                    &values,
                    &catalog,
                    "storageWorktreeIdleDays",
                    "STORAGE_WORKTREE_IDLE_DAYS_OPTIONS",
                    "Unmerged worktrees go after",
                    "How long a worktree Ghostex made that isn't merged stays unused before it is removed, its unsaved work saved first.",
                    window,
                    cx,
                ));
            }
            let build_output = values.bool("storageClearBuildOutput");
            if search.row_visible("cleanUp", "storageClearBuildOutput") {
                rows.push(toggle_field(
                    self,
                    &p,
                    "storageClearBuildOutput",
                    RowSpec::new("Clear build output in idle worktrees")
                        .description("Deletes target, node_modules, dist, .next and build inside worktrees no one has opened for the days below. Your code and git history stay; the next build makes them again.")
                        .keyed(&values, "storageClearBuildOutput"),
                    build_output,
                    cx,
                ));
            }
            if build_output && search.row_visible("cleanUp", "storageBuildOutputIdleDays") {
                rows.push(self.days_row(
                    &p,
                    &values,
                    &catalog,
                    "storageBuildOutputIdleDays",
                    "STORAGE_BUILD_OUTPUT_IDLE_DAYS_OPTIONS",
                    "Build output goes after",
                    "How long a worktree stays unopened before its build output is cleared.",
                    window,
                    cx,
                ));
            }
            for (key, label, description) in [
                (
                    "storageRemoveTestCopies",
                    "Remove leftover test copies",
                    "Test servers agents left behind, 7 days after their last use, and older versions of what Ghostex downloads for Collab, Easy Connect and Storage once the newer one is installed.",
                ),
                (
                    "storageClearAgentTemp",
                    "Clear agent temp folders",
                    "Temp folders of chats that ended more than 7 days ago. Never a folder of a chat that is still open.",
                ),
            ] {
                if search.row_visible("cleanUp", key) {
                    rows.push(toggle_field(
                        self,
                        &p,
                        key,
                        RowSpec::new(label)
                            .description(description)
                            .keyed(&values, key),
                        values.bool(key),
                        cx,
                    ));
                }
            }
            blocks.extend(
                settings_section(
                    &p,
                    "Clean up by itself",
                    Some("Every switch that deletes something is off until you turn it on.".into()),
                    None,
                    rows,
                )
                .map(|section| PageBlock::section("cleanUp", section)),
            );
        }

        if search.section("warn").has_visible() {
            let mut rows: Vec<AnyElement> = Vec::new();
            if search.row_visible("warn", "storageLowSpaceWarning") {
                rows.push(toggle_field(
                    self,
                    &p,
                    "storageLowSpaceWarning",
                    RowSpec::new("Warn when a computer is low on space")
                        .description(
                            "Under 20 GB free, a notice names the computer; clicking it starts an agent that frees up space.",
                        )
                        .keyed(&values, "storageLowSpaceWarning"),
                    values.bool("storageLowSpaceWarning"),
                    cx,
                ));
            }
            blocks.extend(
                settings_section(&p, "Warn", None, None, rows)
                    .map(|section| PageBlock::section("warn", section)),
            );
        }

        let dialog = self.render_clean_up_dialog(&p, window, cx);
        div()
            .size_full()
            .child(settings_page(
                &self.store,
                SettingsTabId::Storage,
                &p,
                blocks,
                cx,
            ))
            .children(dialog)
    }
}

impl StorageTab {
    /// A dependent day-count select (stored as the option's string, "30").
    #[allow(clippy::too_many_arguments)]
    fn days_row(
        &mut self,
        p: &SettingsPalette,
        values: &super::super::store::SettingsValues,
        catalog: &super::super::catalog::SettingsCatalog,
        key: &'static str,
        options_name: &'static str,
        label: &'static str,
        description: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let options = catalog.options(module::SETTINGS, options_name);
        let allowed: Vec<String> = options.iter().map(|opt| opt.value.clone()).collect();
        let value = values.choice(key, &allowed);
        select_field(
            self,
            p,
            key,
            RowSpec::new(label)
                .description(description)
                .dependent()
                .keyed(values, key),
            Some(reset_key::<Self>(key)),
            &options,
            &value,
            None,
            move |page: &mut Self, next, _window, cx| {
                let store = page.store.clone();
                store.update(cx, |store, cx| {
                    if store.value(key) != json!(next) {
                        store.update_setting(key, json!(next), cx);
                    }
                });
            },
            window,
            cx,
        )
    }
}
