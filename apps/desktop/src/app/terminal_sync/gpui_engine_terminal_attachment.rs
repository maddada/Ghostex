// C1 wave-4 re-cluster: further split out of app/terminal_sync.rs (~5,603
// lines, itself moved verbatim out of main.rs) into descriptively named
// modules; pure move, no logic changes. Cluster: GPUI-engine terminal file attachment targets/paths, manage-files bridge side effects, stashed-prompt/path insertion, and first-prompt/search-total sync.

use std::collections::HashMap;
use std::collections::HashSet;
use std::path::PathBuf;

use anyhow::Result;
use gpui::ClipboardItem;

use crate::app::core::*;
use crate::app::helpers::agents_hub::open_targets::*;
use crate::app::helpers::board_gxserver::project_board_images::*;
use crate::app::helpers::manage_docs::files_bridge::*;
use crate::app::helpers::manage_docs::terminal_host_shims::*;
use crate::app::helpers::os_cli::notifications::*;
use crate::app::helpers::os_cli::open_target::*;
use crate::app::helpers::project::colors::*;
use crate::app::helpers::project::terminal_state_types::*;
use crate::app::helpers::remote::config::*;
use crate::app::helpers::remote::ssh_exec::*;
use crate::app::helpers::remote::windows::*;
use crate::app::model::agents_terminal_startup::runtime_sessions::*;
use crate::app::model::focus_and_keyboard::*;
use crate::app::model::runtime_state::*;
use crate::app::model::terminal_clipboard::*;
use crate::app::model::terminal_session_state::*;
use crate::shared_settings;
use crate::terminal_gpui_engine;

/// How long a terminal attached for words it could not take yet stays attached out of sight.
const KEPT_FOR_NEXT_PRESS: std::time::Duration = std::time::Duration::from_secs(60);

#[derive(Clone, Debug, PartialEq, gpui::Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct PickTerminalAttachmentKind {
    pub(crate) target: GpuiTerminalAttachmentTarget,
    pub(crate) runtime_session_id: AgentsTerminalRuntimeSessionId,
    pub(crate) directories_only: bool,
}

impl GhostexGpuiApp {
    pub(crate) fn gpui_terminal_attachment_target_for_engine_target(
        &self,
        target: GpuiEngineTerminalEventTarget,
    ) -> Option<GpuiTerminalAttachmentTarget> {
        Some(GpuiTerminalAttachmentTarget::Terminal(target))
    }

    pub(crate) fn request_gpui_engine_terminal_attachment_paths(
        &mut self,
        target: GpuiTerminalAttachmentTarget,
        runtime_session_id: AgentsTerminalRuntimeSessionId,
        cx: &mut gpui::Context<Self>,
    ) {
        if cfg!(target_os = "linux") {
            cx.spawn(async move |this, cx| {
                let _ = this.update_in(cx, |_, window, cx| {
                    crate::app::context_menu::GpuiContextMenu::new()
                        .menu(
                            "Images or files…",
                            Box::new(PickTerminalAttachmentKind {
                                target: target.clone(),
                                runtime_session_id,
                                directories_only: false,
                            }),
                        )
                        .menu(
                            "Folders…",
                            Box::new(PickTerminalAttachmentKind {
                                target,
                                runtime_session_id,
                                directories_only: true,
                            }),
                        )
                        .show_for_app(cx.entity(), window.mouse_position(), window, cx);
                });
            })
            .detach();
            return;
        }
        self.request_gpui_engine_terminal_attachment_paths_for_kind(
            target,
            runtime_session_id,
            None,
            cx,
        );
    }

    /// CDXC:PlatformSupport 2026-09-23 WHY:
    /// XDG file chooser portals have mutually exclusive file and directory modes. Linux attachment menus choose the mode before opening the portal; passing both flags hides every file in KDE's folder chooser.
    pub(crate) fn attachment_path_prompt_options(
        multiple: bool,
        directories_only: Option<bool>,
    ) -> gpui::PathPromptOptions {
        let directories_only =
            directories_only.or_else(|| cfg!(target_os = "linux").then_some(false));
        gpui::PathPromptOptions {
            files: directories_only != Some(true),
            directories: directories_only != Some(false),
            multiple,
            prompt: Some(
                match directories_only {
                    Some(true) => "Attach Folders",
                    Some(false) => "Attach Images or Files",
                    None => "Attach an Image, File, or Folder",
                }
                .into(),
            ),
        }
    }

    pub(crate) fn request_gpui_engine_terminal_attachment_paths_for_kind(
        &mut self,
        target: GpuiTerminalAttachmentTarget,
        runtime_session_id: AgentsTerminalRuntimeSessionId,
        directories_only: Option<bool>,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some((origin_view_id, lease)) = (match target.engine_target() {
            GpuiEngineTerminalEventTarget::Agents(id) => self.agents_terminal_record(id),
            GpuiEngineTerminalEventTarget::Command(id) => {
                self.command_gpui_engine_terminals.get(&id)
            }
        })
        .filter(|record| record.runtime_session_id == runtime_session_id)
        .map(|record| (record.view.entity_id(), record.pin_viewer())) else {
            return;
        };
        let receiver = cx.prompt_for_paths(Self::attachment_path_prompt_options(
            false,
            directories_only,
        ));
        cx.spawn(async move |this, cx| {
            let _lease = lease;
            let Ok(Ok(Some(paths))) = receiver.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let Ok(Some(path)) = this.update(cx, |this, cx| {
                if !this.gpui_terminal_viewer_matches_entity(target.engine_target(), origin_view_id)
                    || !this.gpui_terminal_attachment_target_matches_runtime(
                        &target,
                        runtime_session_id,
                    )
                {
                    return None;
                }
                if let Some(machine) = this.gpui_terminal_attachment_remote_machine_id(&target) {
                    this.upload_paths_to_remote_gpui_engine_terminal(
                        target.clone(),
                        runtime_session_id,
                        machine,
                        vec![path],
                        cx,
                    );
                    return None;
                }
                Some(path)
            }) else {
                return;
            };
            // Keep the original viewer pinned while WSL wakes up. Never paste a late
            // path into a replacement viewer or a different running session.
            #[cfg(target_os = "windows")]
            let reference = cx
                .background_executor()
                .spawn(async move { gpui_local_terminal_attachment_reference(&path) })
                .await;
            #[cfg(not(target_os = "windows"))]
            let reference = gpui_local_terminal_attachment_reference(&path);
            let _ = this.update(cx, |this, cx| {
                if !this.gpui_terminal_viewer_matches_entity(target.engine_target(), origin_view_id)
                    || !this.gpui_terminal_attachment_target_matches_runtime(
                        &target,
                        runtime_session_id,
                    )
                    || this
                        .gpui_terminal_attachment_remote_machine_id(&target)
                        .is_some()
                {
                    return;
                }
                match reference {
                    Ok(reference) => {
                        let text = gpui_terminal_attachment_markdown_text(&[reference]);
                        let _ = this.paste_text_into_gpui_engine_terminal_target(
                            target.engine_target(),
                            runtime_session_id,
                            text.as_str(),
                            cx,
                        );
                    }
                    Err(message) => this.dispatch_gpui_workspace_action_toast(
                        "warning",
                        "Attachment unavailable",
                        message.as_str(),
                        cx,
                    ),
                }
            });
        })
        .detach();
    }

    /// The remote machine whose terminal the target shows, or `None` when the
    /// terminal runs on this computer.
    pub(crate) fn gpui_terminal_attachment_remote_machine_id(
        &self,
        target: &GpuiTerminalAttachmentTarget,
    ) -> Option<String> {
        match target {
            GpuiTerminalAttachmentTarget::Terminal(GpuiEngineTerminalEventTarget::Agents(
                session_id,
            )) => self
                .agents_chat_remote_key_for_session(*session_id)
                .map(|key| key.remote_machine_id),
            GpuiTerminalAttachmentTarget::Terminal(GpuiEngineTerminalEventTarget::Command(
                session_id,
            )) => self
                .command_remote_action_session_for_command_tab(*session_id)
                .map(|reference| reference.remote_machine_id.clone()),
        }
    }

    /// Uploads local items over the remote machine's SSH connection and pastes
    /// the returned remote references into the terminal. Items upload in order
    /// and the first failure cancels the paste, so the agent never receives a
    /// partial list.
    pub(crate) fn upload_paths_to_remote_gpui_engine_terminal(
        &mut self,
        target: GpuiTerminalAttachmentTarget,
        runtime_session_id: AgentsTerminalRuntimeSessionId,
        remote_machine_id: String,
        paths: Vec<PathBuf>,
        cx: &mut gpui::Context<Self>,
    ) {
        if paths.is_empty() {
            return;
        }
        let settings = shared_settings::shared_sidebar_settings_snapshot();
        let Some(config) =
            gpui_remote_machine_config_from_settings(settings.object(), remote_machine_id.as_str())
        else {
            self.dispatch_gpui_workspace_action_toast(
                "warning",
                "Attachment unavailable",
                "This computer's connection details are missing. Add them in Settings > Devices, then try again.",
                cx,
            );
            return;
        };
        let Some(remote_target) = self.gpui_remote_gxserver_request_target(&remote_machine_id)
        else {
            self.dispatch_gpui_workspace_action_toast(
                "warning",
                "Attachment unavailable",
                "Reconnect the remote machine before attaching a file or folder.",
                cx,
            );
            return;
        };
        let Some((origin_view_id, lease)) = (match target.engine_target() {
            GpuiEngineTerminalEventTarget::Agents(id) => self.agents_terminal_record(id),
            GpuiEngineTerminalEventTarget::Command(id) => {
                self.command_gpui_engine_terminals.get(&id)
            }
        })
        .map(|record| (record.view.entity_id(), record.pin_viewer())) else {
            return;
        };

        let uploading_message = if paths.len() == 1 {
            "Uploading the selected item to the remote machine.".to_string()
        } else {
            format!("Uploading {} items to the remote machine.", paths.len())
        };
        self.dispatch_gpui_workspace_action_toast(
            "info",
            "Uploading attachment",
            uploading_message.as_str(),
            cx,
        );
        let background = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let _lease = lease;
            let result = background
                .spawn(async move {
                    paths
                        .iter()
                        .map(|path| {
                            gpui_upload_terminal_attachment_to_remote(
                                &config,
                                &remote_target.execution_target,
                                path.as_path(),
                            )
                        })
                        .collect::<Result<Vec<_>, _>>()
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if !this.gpui_terminal_viewer_matches_entity(target.engine_target(), origin_view_id)
                    || !this.gpui_terminal_attachment_target_matches_runtime(
                        &target,
                        runtime_session_id,
                    )
                {
                    return;
                }
                match result {
                    Ok(references) => {
                        let text = gpui_terminal_attachment_markdown_text(&references);
                        if this.paste_text_into_gpui_engine_terminal_target(
                            target.engine_target(),
                            runtime_session_id,
                            text.as_str(),
                            cx,
                        ) {
                            this.dispatch_gpui_workspace_action_toast(
                                "success",
                                "Attachment uploaded",
                                if references.len() == 1 {
                                    "The remote attachment reference was pasted into the terminal."
                                } else {
                                    "The remote attachment references were pasted into the terminal."
                                },
                                cx,
                            );
                        }
                    }
                    Err(message) => this.dispatch_gpui_workspace_action_toast(
                        "warning",
                        "Attachment upload failed",
                        message.as_str(),
                        cx,
                    ),
                }
            });
        })
        .detach();
    }

    pub(crate) fn gpui_terminal_attachment_target_matches_runtime(
        &self,
        target: &GpuiTerminalAttachmentTarget,
        runtime_session_id: AgentsTerminalRuntimeSessionId,
    ) -> bool {
        if !self
            .gpui_engine_terminal_target_matches_runtime(target.engine_target(), runtime_session_id)
        {
            return false;
        }
        match target {
            GpuiTerminalAttachmentTarget::Terminal(_) => true,
        }
    }

    pub(crate) fn gpui_engine_terminal_target_matches_runtime(
        &self,
        target: GpuiEngineTerminalEventTarget,
        runtime_session_id: AgentsTerminalRuntimeSessionId,
    ) -> bool {
        match target {
            GpuiEngineTerminalEventTarget::Agents(session_id) => self
                .agents_terminal_record(session_id)
                .is_some_and(|record| record.runtime_session_id == runtime_session_id),
            GpuiEngineTerminalEventTarget::Command(session_id) => self
                .command_gpui_engine_terminals
                .get(&session_id)
                .is_some_and(|record| record.runtime_session_id == runtime_session_id),
        }
    }

    pub(crate) fn paste_text_into_gpui_engine_terminal_target(
        &mut self,
        target: GpuiEngineTerminalEventTarget,
        runtime_session_id: AgentsTerminalRuntimeSessionId,
        text: &str,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        if text.is_empty() {
            return false;
        }
        let record = match target {
            GpuiEngineTerminalEventTarget::Agents(session_id) => {
                self.agents_terminal_record(session_id)
            }
            GpuiEngineTerminalEventTarget::Command(session_id) => {
                self.command_gpui_engine_terminals.get(&session_id)
            }
        };
        let Some(view) = record
            .filter(|record| record.runtime_session_id == runtime_session_id)
            .map(|record| record.view.clone())
        else {
            return false;
        };
        // False when the terminal refused the bytes (its connection ended), not only when the
        // view is gone, so a caller never reports a paste that did not land.
        view.update(cx, |view, cx| view.paste_text(text, cx))
    }

    pub(crate) fn perform_manage_files_bridge_side_effect(
        &mut self,
        side_effect: ManageFilesBridgeSideEffect,
        cx: &mut gpui::Context<Self>,
    ) -> Result<(), String> {
        match side_effect {
            ManageFilesBridgeSideEffect::CopyFullPath(path) => {
                gpui_copy_to_clipboard(ClipboardItem::new_string(path), cx);
                Ok(())
            }
            ManageFilesBridgeSideEffect::RevealInFinder(path) => gpui_reveal_path_in_finder(&path),
            ManageFilesBridgeSideEffect::OpenWithSystemApp(path) => gpui_open_path(&path),
            ManageFilesBridgeSideEffect::OpenInCodeView(path) => {
                self.open_docs_file_in_code_view(path, cx)
            }
            ManageFilesBridgeSideEffect::AddToSessionContext(prompt) => {
                use crate::app::docs_annotation_feedback::{NO_CHAT_IN_FRONT, TERMINAL_NOT_READY};
                let none = match self.islands_on() {
                    true => NO_CHAT_IN_FRONT,
                    false => "No active agent session is available.",
                };
                let session_id = self
                    .manage_session_context_target_session_id()
                    .ok_or_else(|| none.to_string())?;
                if self
                    .insert_manage_file_context_into_agents_session(session_id, &prompt, true, cx)
                {
                    Ok(())
                } else {
                    Err(TERMINAL_NOT_READY.to_string())
                }
            }
        }
    }

    pub(crate) fn manage_session_context_target_session_id(&self) -> Option<TerminalSessionId> {
        if self.islands_on() {
            return self.islands_chat_in_front();
        }
        let mut candidates = Vec::new();
        if let Some(session_id) = self.focused_agents_or_companion_shell_session_id() {
            candidates.push(session_id);
        }
        if let (Some(active_project_id), Some(latest_key)) = (
            self.latest_sidebar_project_snapshot
                .as_ref()
                .and_then(|snapshot| snapshot.active_project_id.as_ref())
                .map(|project_id| project_id.0.as_str()),
            self.local_workspace_latest_focus_key.as_ref(),
        ) && latest_key.project_id == active_project_id
            && let Some(session_id) = self.local_workspace_session_mappings.get(latest_key)
        {
            candidates.push(*session_id);
        }
        let mut seen = HashSet::new();
        candidates.into_iter().find(|session_id| {
            seen.insert(*session_id)
                && self
                    .agents_workspace
                    .session(*session_id)
                    .is_some_and(|session| {
                        session.presentation_state == TerminalSessionPresentationState::Running
                            && session.agent_icon.is_some()
                    })
        })
    }

    /// Adds `prompt` to the session's input: after the chat box's draft when the session is shown
    /// as a chat, else pasted into its terminal. With `reveal` the app switches to the Agents view
    /// and focuses the pane first (Reference in Session); without it the text lands while the
    /// current view stays put.
    ///
    /// CDXC:Docs 2026-10-25 DECISION:
    /// User (Q574): Files' Reference in Session adds its text to the chat box when the target session is shown as a chat, through the same append path as review comments (after the draft, never replacing it); a session in terminal view keeps getting it pasted into the terminal. Before this the text went into the hidden terminal behind the chat.
    pub(crate) fn insert_manage_file_context_into_agents_session(
        &mut self,
        shell_session_id: TerminalSessionId,
        prompt: &str,
        reveal: bool,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        if self.is_island_shell_session(shell_session_id) {
            return !prompt.is_empty()
                && self.add_words_to_island(shell_session_id, prompt, reveal, cx);
        }
        if prompt.is_empty()
            || !self
                .agents_workspace
                .session(shell_session_id)
                .is_some_and(|session| {
                    session.presentation_state == TerminalSessionPresentationState::Running
                        && session.agent_icon.is_some()
                })
        {
            return false;
        }
        let pane_id = self.agents_workspace.pane_id_for_session(shell_session_id);
        {
            let Some(pane_id) = pane_id else {
                return false;
            };
            self.agents_workspace.select_tab(pane_id, shell_session_id);
            if reveal {
                self.focus_shell_target(ShellFocusTarget::AgentsPane(pane_id), cx);
            }
            self.scroll_workspace_pane_active_tab(pane_id);
        }
        match session_context_destination(
            self.agents_chat_mode_sessions.contains(&shell_session_id),
        ) {
            SessionContextDestination::ChatComposer => {
                self.append_to_session_chat_composer(shell_session_id, prompt, cx);
                cx.notify();
                true
            }
            SessionContextDestination::Terminal => {
                let Some(view) = self
                    .agents_gpui_engine_terminals
                    .get(&shell_session_id)
                    .map(|record| record.view.clone())
                else {
                    // Attached again, but its agent has not drawn yet.
                    self.ensure_agents_gpui_engine_terminal_view(shell_session_id, cx);
                    self.keep_attached_for_next_press(shell_session_id, cx);
                    return false;
                };
                cx.notify();
                view.update(cx, |view, cx| view.paste_as_a_whole(prompt, cx))
            }
        }
    }

    /// CDXC:Docs 2026-12-25 WHY:
    /// The user is told to try again in a moment. A terminal behind a view that fills the window is out of sight, so it would be let go again right away, and every later press would find nothing attached.
    fn keep_attached_for_next_press(
        &mut self,
        session_id: TerminalSessionId,
        cx: &mut gpui::Context<Self>,
    ) {
        let record = self.agents_gpui_engine_terminals.get(&session_id);
        let Some(lease) = record.map(|record| record.pin_viewer()) else {
            return;
        };
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(KEPT_FOR_NEXT_PRESS).await;
            drop(lease);
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    /// Inserts a stashed prompt back into the mapped Agents input surface for a
    /// combined presentation session id ("P…:G…"). Chat sessions receive the
    /// prompt through their bounded composer callback; terminal sessions use
    /// their native paste semantics so multiline prompts do not submit. False when nothing took it,
    /// also while a terminal attached only just now would submit each line; the caller copies it then.
    pub(crate) fn insert_stashed_prompt_into_agents_session(
        &mut self,
        combined_session_id: &str,
        content: &str,
        preserve_existing: bool,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        if content.is_empty() {
            return false;
        }
        // In Ghostex Flow the chat or terminal is in its strip, whatever tab Classic has of it.
        let session = ghostex_gx_core::SessionKey::parse_sidebar_session_id(combined_session_id);
        if let Some(island) = session.and_then(|session| self.island_shell_session(&session)) {
            if self.island_chat_view_for_shell_session(island).is_some() {
                return match preserve_existing {
                    true => self.append_recovered_prompt_into_session_chat(island, content, cx),
                    false => self.insert_prompt_into_session_chat(island, content, cx),
                };
            }
            let Some(terminal) = self.agents_terminal_record(island) else {
                return false;
            };
            let view = terminal.view.clone();
            return view.update(cx, |view, cx| view.paste_as_a_whole(content, cx));
        }
        let Some(shell_session_id) =
            self.local_workspace_session_mappings
                .iter()
                .find_map(|(key, mapped)| {
                    (gpui_combined_presentation_session_id(&key.project_id, &key.session_id)
                        == combined_session_id)
                        .then_some(*mapped)
                })
        else {
            return false;
        };
        if self.agents_chat_mode_sessions.contains(&shell_session_id) {
            if preserve_existing {
                return self.append_recovered_prompt_into_session_chat(
                    shell_session_id,
                    content,
                    cx,
                );
            }
            return self.insert_prompt_into_session_chat(shell_session_id, content, cx);
        }
        // CDXC:Workarea 2026-09-20 WHY:
        // The paste reveals the session in the Agents column, which is on screen beside whatever the
        // view panel shows, so it no longer has to leave the user's view to do it.
        let pane_id = self.agents_workspace.pane_id_for_session(shell_session_id);
        {
            let Some(pane_id) = pane_id else {
                return false;
            };
            self.agents_workspace.select_tab(pane_id, shell_session_id);
            self.focus_shell_target(ShellFocusTarget::AgentsPane(pane_id), cx);
            self.scroll_workspace_pane_active_tab(pane_id);
        }
        self.ensure_agents_gpui_engine_terminal_view(shell_session_id, cx);
        if let Some(view) = self
            .agents_gpui_engine_terminals
            .get(&shell_session_id)
            .map(|record| record.view.clone())
        {
            cx.notify();
            return view.update(cx, |view, cx| view.paste_as_a_whole(content, cx));
        }
        false
    }

    /// CDXC:Clipboard 2026-09-25 WHY:
    /// A remote terminal runs on the remote machine, so a dropped item's local path names nothing the agent there can open. Drops on a remote Agents or command terminal therefore upload like the terminal's Attach File or Folder button and paste the remote references; local terminals get the local paths, escaped and pasted (see `dropped_path_terminal_word`).
    pub(crate) fn insert_paths_into_gpui_engine_terminal(
        &mut self,
        target: GpuiEngineTerminalEventTarget,
        runtime_session_id: AgentsTerminalRuntimeSessionId,
        paths: &[PathBuf],
        cx: &mut gpui::Context<Self>,
    ) {
        let attachment_target = GpuiTerminalAttachmentTarget::Terminal(target);
        if let Some(remote_machine_id) =
            self.gpui_terminal_attachment_remote_machine_id(&attachment_target)
        {
            if self.gpui_terminal_attachment_target_matches_runtime(
                &attachment_target,
                runtime_session_id,
            ) {
                self.upload_paths_to_remote_gpui_engine_terminal(
                    attachment_target,
                    runtime_session_id,
                    remote_machine_id,
                    paths.to_vec(),
                    cx,
                );
            }
            return;
        }
        let mut next_image_number = 1usize;
        let mut skipped = 0usize;
        let mut parts = Vec::with_capacity(paths.len());
        for path in paths {
            let Some(word) = dropped_path_terminal_word(path) else {
                skipped += 1;
                continue;
            };
            let raw = path.to_string_lossy();
            if is_project_board_image_file_path(path)
                && !raw.contains(DROPPED_IMAGE_REFERENCE_UNSAFE_CHARACTERS)
            {
                parts.push(terminal_clipboard_markdown_image_reference(
                    path,
                    next_image_number,
                ));
                next_image_number += 1;
            } else {
                parts.push(word);
            }
        }
        if skipped > 0 {
            self.dispatch_gpui_workspace_action_toast(
                "warning",
                "Some dropped items were not inserted",
                "Names with line breaks or other control characters could run commands in the terminal, so they were skipped.",
                cx,
            );
        }
        let text = parts.join(" ");
        if text.is_empty() {
            return;
        }
        let view = match target {
            GpuiEngineTerminalEventTarget::Agents(session_id) => self
                .agents_terminal_record(session_id)
                .map(|record| record.view.clone()),
            GpuiEngineTerminalEventTarget::Command(session_id) => self
                .command_gpui_engine_terminals
                .get(&session_id)
                .map(|record| record.view.clone()),
        };
        if let Some(view) = view {
            // Paste semantics, like Cmd+V and the Attach button: bracketed paste when the program
            // asked for it, unsafe bytes stripped.
            view.update(cx, |view, cx| {
                view.paste_text(&text, cx);
            });
        }
    }

    /// True while gxserver reports a first-prompt title job in flight for the
    /// mapped workspace session. Drives both terminal input suppression and
    /// the blocking "Generating title" pane overlay so they can never disagree.
    pub(crate) fn agents_session_is_generating_first_prompt_title(
        &self,
        shell_session_id: TerminalSessionId,
    ) -> bool {
        self.agents_workspace
            .session(shell_session_id)
            .is_some_and(|session| session.is_generating_first_prompt_title)
    }

    pub(crate) fn sync_gpui_engine_first_prompt_input_suppression(
        &mut self,
        cx: &mut gpui::Context<Self>,
    ) {
        let suppression_by_session = self
            .agents_gpui_engine_terminals
            .keys()
            .copied()
            .map(|shell_session_id| {
                let suppress =
                    self.agents_session_is_generating_first_prompt_title(shell_session_id);
                (shell_session_id, suppress)
            })
            .collect::<Vec<_>>();

        for (shell_session_id, suppress) in suppression_by_session {
            if let Some(record) = self.agents_gpui_engine_terminals.get(&shell_session_id) {
                record.view.update(cx, |view, cx| {
                    view.set_input_suppressed(suppress, cx);
                });
            }
        }
    }

    /// Mirror each open GPUI-engine find's totals into the shared search
    /// state so the search bar count label matches the native path.
    pub(crate) fn sync_gpui_engine_search_totals(&mut self, cx: &mut gpui::Context<Self>) {
        fn mirror_totals<'a>(
            records: impl Iterator<Item = &'a terminal_gpui_engine::GpuiEngineTerminalRecord>,
            osc_states: &mut HashMap<AgentsTerminalRuntimeSessionId, GpuiTerminalRuntimeOscState>,
            cx: &gpui::App,
        ) -> bool {
            let mut changed = false;
            for record in records {
                let Some((total, selected)) = record.view.read(cx).search_totals() else {
                    continue;
                };
                let Some(search) = osc_states
                    .get_mut(&record.runtime_session_id)
                    .and_then(|state| state.search.as_mut())
                else {
                    continue;
                };
                let total = Some(total as u64);
                let selected = Some(selected as u64);
                if search.total != total || search.selected != selected {
                    search.total = total;
                    search.selected = selected;
                    changed = true;
                }
            }
            changed
        }
        let mut changed = mirror_totals(
            self.agents_gpui_engine_terminals.values(),
            &mut self.agents_terminal_runtime_osc_states,
            cx,
        );
        changed |= mirror_totals(
            self.command_gpui_engine_terminals.values(),
            &mut self.command_terminal_runtime_osc_states,
            cx,
        );
        let (records, osc_states) = self.islands.terminals_and_osc_states();
        changed |= mirror_totals(records, osc_states, cx);
        if changed {
            cx.notify();
        }
    }

    /// The GPUI-engine record backing a runtime session id, if any
    /// (Agents, island and command maps share the runtime-id namespace).
    pub(crate) fn gpui_engine_record_for_runtime_session_id(
        &self,
        runtime_session_id: AgentsTerminalRuntimeSessionId,
    ) -> Option<&terminal_gpui_engine::GpuiEngineTerminalRecord> {
        self.agents_gpui_engine_terminals
            .values()
            .chain(self.command_gpui_engine_terminals.values())
            .chain(self.island_terminal_records())
            .find(|record| record.runtime_session_id == runtime_session_id)
    }
}

/// Characters that keep a dropped image as a plain quoted path instead of an `[Image #N](path)`
/// reference: inside the reference the path stays raw (agents and the chat parse that shape), so
/// a name with one of these could still start a command if the line reached a shell.
const DROPPED_IMAGE_REFERENCE_UNSAFE_CHARACTERS: &[char] = &['$', '`', ';', '|', '&', '<', '>'];

/// One inert shell word for a dropped local path, or `None` when the name is not UTF-8 or holds a
/// control character (line feed, carriage return, escape, tab) that no quoting stops a line editor
/// from acting on.
///
/// CDXC:Clipboard 2026-10-25 WHY:
/// Drops used to type each path raw (`send_text_input`), so a file named with a line break ran a command the moment it was dropped at a shell prompt, and one with `$(...)` ran it on Enter (security audit 2026-10-25). Paths are now escaped the way upstream Ghostty's `Shell.escape` does (single-quoted for PowerShell on Windows) and pasted with bracketed paste, as Cmd+V is.
fn dropped_path_terminal_word(path: &std::path::Path) -> Option<String> {
    let raw = path.to_str()?;
    if raw.chars().any(char::is_control) {
        return None;
    }
    if cfg!(windows) {
        return Some(gpui_powershell_quote(raw));
    }
    let mut out = String::with_capacity(raw.len() + 8);
    for ch in raw.chars() {
        if matches!(
            ch,
            '\\' | ' '
                | '('
                | ')'
                | '['
                | ']'
                | '{'
                | '}'
                | '<'
                | '>'
                | '"'
                | '\''
                | '`'
                | '!'
                | '#'
                | '$'
                | '&'
                | ';'
                | '|'
                | '*'
                | '?'
                | '~'
        ) {
            out.push('\\');
        }
        out.push(ch);
    }
    Some(out)
}

/// Where text added to a session (Reference in Session) goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SessionContextDestination {
    /// After the chat box's draft (`append_to_session_chat_composer`).
    ChatComposer,
    /// Pasted into the agent's terminal input.
    Terminal,
}

/// A session shown as a chat gets the text in its chat box, never in the terminal behind it.
fn session_context_destination(shown_as_chat: bool) -> SessionContextDestination {
    if shown_as_chat {
        SessionContextDestination::ChatComposer
    } else {
        SessionContextDestination::Terminal
    }
}

#[cfg(test)]
mod session_context_destination_tests {
    use super::{SessionContextDestination, session_context_destination};

    #[test]
    fn a_chat_session_gets_the_text_in_its_chat_box() {
        assert_eq!(
            session_context_destination(true),
            SessionContextDestination::ChatComposer
        );
    }

    #[test]
    fn a_terminal_session_keeps_the_terminal_paste() {
        assert_eq!(
            session_context_destination(false),
            SessionContextDestination::Terminal
        );
    }
}
