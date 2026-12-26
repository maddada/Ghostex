use std::{collections::HashMap, sync::atomic::Ordering};

#[cfg(target_os = "macos")]
use crate::app::consts::*;
#[cfg(target_os = "macos")]
use crate::app::core::*;
#[cfg(target_os = "macos")]
use crate::app::ffi::*;
#[cfg(target_os = "macos")]
use crate::app::helpers::manage_docs::terminal_host_shims::*;
#[cfg(target_os = "macos")]
use crate::app::helpers::project::terminal_state_types::*;
#[cfg(target_os = "macos")]
use crate::app::hotkeys::*;
#[cfg(target_os = "macos")]
use crate::app::model::app_modal_kind::*;
#[cfg(target_os = "macos")]
use crate::app::model::focus_and_keyboard::*;
#[cfg(target_os = "macos")]
use crate::app::model::hotkeys_and_palette::*;
#[cfg(target_os = "macos")]
use crate::app::model::runtime_state::*;
#[cfg(target_os = "macos")]
use crate::ghostty_vt;
#[cfg(target_os = "macos")]
use crate::support_logs;

#[cfg(target_os = "macos")]
pub(crate) fn register_gpui_keyboard_router_target(
    gpui_root_view: *mut std::ffi::c_void,
    app: gpui::WeakEntity<GhostexGpuiApp>,
    async_app: gpui::AsyncApp,
) {
    GPUI_KEYBOARD_ROUTER_TARGETS.with(|targets| {
        targets.borrow_mut().insert(
            gpui_root_view as usize,
            GpuiKeyboardRouterCallbackTarget {
                app,
                async_app,
                owner: GpuiKeyboardOwner::FirstResponder(FirstResponderTarget::None),
                terminal_model_picker_session: None,
                owner_generation: 0,
                window_keyboard_id: GPUI_KEYBOARD_ROUTER_NEXT_WINDOW_ID
                    .fetch_add(1, Ordering::Relaxed),
                pressed_keys: HashMap::new(),
            },
        );
    });
}

#[cfg(target_os = "macos")]
pub(crate) fn unregister_gpui_keyboard_router_target(gpui_root_view: *mut std::ffi::c_void) {
    let root_key = gpui_root_view as usize;
    GPUI_KEYBOARD_ROUTER_TARGETS.with(|targets| {
        targets.borrow_mut().remove(&root_key);
    });
    GPUI_KEYBOARD_PRESSED_WINDOW_OWNERS.with(|owners| {
        owners
            .borrow_mut()
            .retain(|_, owner_root_key| *owner_root_key != root_key);
    });
    GPUI_FIRST_RESPONDER_PROGRAMMATIC_DEPTHS.with(|depths| {
        depths.borrow_mut().remove(&root_key);
    });
}

#[cfg(target_os = "macos")]
pub(crate) fn update_gpui_keyboard_router_first_responder(
    gpui_root_view: *mut std::ffi::c_void,
    first_responder: FirstResponderTarget,
) {
    GPUI_KEYBOARD_ROUTER_TARGETS.with(|targets| {
        let mut targets = targets.borrow_mut();
        let Some(target) = targets.get_mut(&(gpui_root_view as usize)) else {
            return;
        };
        let next_owner = match first_responder {
            FirstResponderTarget::GpuiWindow
                if matches!(target.owner, GpuiKeyboardOwner::CompositedTerminal(_)) =>
            {
                return;
            }
            _ => GpuiKeyboardOwner::FirstResponder(first_responder),
        };
        if target.owner != next_owner {
            let previous_owner = target.owner;
            target.owner = next_owner;
            target.owner_generation = target.owner_generation.wrapping_add(1);
            log_gpui_keyboard_owner_change(target, previous_owner, "firstResponderChanged");
        }
    });
}

#[cfg(target_os = "macos")]
pub(crate) fn update_gpui_keyboard_router_composited_terminal_focus(
    gpui_root_view: *mut std::ffi::c_void,
    terminal: GpuiEngineTerminalEventTarget,
    focused: bool,
    first_responder: FirstResponderTarget,
) {
    GPUI_KEYBOARD_ROUTER_TARGETS.with(|targets| {
        let mut targets = targets.borrow_mut();
        let Some(target) = targets.get_mut(&(gpui_root_view as usize)) else {
            return;
        };
        if focused {
            let next_owner = GpuiKeyboardOwner::CompositedTerminal(terminal);
            if target.owner != next_owner {
                let previous_owner = target.owner;
                target.owner = next_owner;
                target.owner_generation = target.owner_generation.wrapping_add(1);
                log_gpui_keyboard_owner_change(target, previous_owner, "compositedTerminalFocused");
            }
            return;
        }
        if target.owner != GpuiKeyboardOwner::CompositedTerminal(terminal) {
            return;
        }
        let previous_owner = target.owner;
        target.owner = GpuiKeyboardOwner::FirstResponder(first_responder);
        target.owner_generation = target.owner_generation.wrapping_add(1);
        log_gpui_keyboard_owner_change(target, previous_owner, "compositedTerminalBlurred");
    });
}

#[cfg(target_os = "macos")]
pub(crate) fn log_gpui_keyboard_owner_change(
    target: &GpuiKeyboardRouterCallbackTarget,
    previous_owner: GpuiKeyboardOwner,
    reason: &'static str,
) {
    support_logs::append(
        support_logs::GpuiSupportLog::TerminalFocus,
        "gpui.keyboardRouter.ownerChanged",
        serde_json::json!({
            "generation": target.owner_generation,
            "owner": format!("{:?}", target.owner),
            "previousOwner": format!("{previous_owner:?}"),
            "reason": reason,
            "windowKeyboardId": target.window_keyboard_id,
        }),
    );
}

#[cfg(target_os = "macos")]
pub(crate) fn log_gpui_keyboard_native_route(
    target: &GpuiKeyboardRouterCallbackTarget,
    native_action: &'static str,
    keycode: u32,
    route: &'static str,
    handled: bool,
    action_id: Option<&str>,
    owner: GpuiKeyboardOwner,
) {
    support_logs::append(
        support_logs::GpuiSupportLog::TerminalFocus,
        "gpui.keyboardRouter.nativeEventDecision",
        serde_json::json!({
            "actionId": action_id,
            "generation": target.owner_generation,
            "handled": handled,
            "keycode": keycode,
            "nativeAction": native_action,
            "owner": format!("{owner:?}"),
            "route": route,
            "windowKeyboardId": target.window_keyboard_id,
        }),
    );
}

#[cfg(target_os = "macos")]
pub(crate) fn route_gpui_native_keyboard_event(
    gpui_root_view: *mut std::ffi::c_void,
    action: std::ffi::c_int,
    keycode: u32,
    modifiers: u64,
    shortcut_characters: &str,
    characters: &str,
) -> bool {
    const NATIVE_KEY_PRESS: std::ffi::c_int = 1;
    const NATIVE_KEY_REPEAT: std::ffi::c_int = 2;
    const NATIVE_KEY_RELEASE: std::ffi::c_int = 3;
    const SHIFT: u64 = 1 << 17;
    const CONTROL: u64 = 1 << 18;
    const OPTION: u64 = 1 << 19;
    const COMMAND: u64 = 1 << 20;
    const FUNCTION: u64 = 1 << 23;
    const TAB_KEYCODE: u32 = 48;

    let supplied_root_key = gpui_root_view as usize;
    let root_key = if action == NATIVE_KEY_PRESS {
        supplied_root_key
    } else {
        GPUI_KEYBOARD_PRESSED_WINDOW_OWNERS.with(|owners| {
            owners
                .borrow()
                .get(&keycode)
                .copied()
                .unwrap_or(supplied_root_key)
        })
    };
    if action == NATIVE_KEY_RELEASE {
        GPUI_KEYBOARD_PRESSED_WINDOW_OWNERS.with(|owners| {
            owners.borrow_mut().remove(&keycode);
        });
    }
    let routed = GPUI_KEYBOARD_ROUTER_TARGETS.with(|targets| {
        let mut targets = targets.borrow_mut();
        let target = targets.get_mut(&root_key)?;

        if action == NATIVE_KEY_RELEASE {
            return match target.pressed_keys.remove(&keycode) {
                Some(GpuiCapturedKeyRoute::CompositedTerminalTab { owner, shift }) => {
                    log_gpui_keyboard_native_route(
                        target,
                        "release",
                        keycode,
                        "compositedTerminalTab",
                        true,
                        None,
                        GpuiKeyboardOwner::CompositedTerminal(owner),
                    );
                    Some((
                        target.app.clone(),
                        target.async_app.clone(),
                        Some(GpuiNativeKeyboardDispatch::CompositedTerminalTab {
                            owner,
                            action: ghostty_vt::VtKeyAction::Release,
                            shift,
                        }),
                    ))
                }
                Some(GpuiCapturedKeyRoute::CompositedTerminalBulkText { owner }) => {
                    log_gpui_keyboard_native_route(
                        target,
                        "release",
                        keycode,
                        "compositedTerminalBulkText",
                        true,
                        None,
                        GpuiKeyboardOwner::CompositedTerminal(owner),
                    );
                    Some((target.app.clone(), target.async_app.clone(), None))
                }
                Some(GpuiCapturedKeyRoute::ApplicationCommand { command, owner }) => {
                    log_gpui_keyboard_native_route(
                        target,
                        "release",
                        keycode,
                        "applicationCommand",
                        true,
                        Some(command.log_id()),
                        owner,
                    );
                    Some((target.app.clone(), target.async_app.clone(), None))
                }
                Some(GpuiCapturedKeyRoute::GhostexHotkey { action_id, owner }) => {
                    log_gpui_keyboard_native_route(
                        target,
                        "release",
                        keycode,
                        "ghostexHotkey",
                        true,
                        Some(&action_id),
                        owner,
                    );
                    Some((target.app.clone(), target.async_app.clone(), None))
                }
                None => {
                    if keycode == TAB_KEYCODE {
                        log_gpui_keyboard_native_route(
                            target,
                            "release",
                            keycode,
                            "nativeResponderPassthrough",
                            false,
                            None,
                            target.owner,
                        );
                    }
                    None
                }
            };
        }

        if action == NATIVE_KEY_REPEAT {
            return match target.pressed_keys.get(&keycode).cloned() {
                Some(GpuiCapturedKeyRoute::CompositedTerminalTab { owner, shift }) => {
                    log_gpui_keyboard_native_route(
                        target,
                        "repeat",
                        keycode,
                        "compositedTerminalTab",
                        true,
                        None,
                        GpuiKeyboardOwner::CompositedTerminal(owner),
                    );
                    Some((
                        target.app.clone(),
                        target.async_app.clone(),
                        Some(GpuiNativeKeyboardDispatch::CompositedTerminalTab {
                            owner,
                            action: ghostty_vt::VtKeyAction::Repeat,
                            shift,
                        }),
                    ))
                }
                Some(GpuiCapturedKeyRoute::CompositedTerminalBulkText { owner }) => {
                    log_gpui_keyboard_native_route(
                        target,
                        "repeat",
                        keycode,
                        "compositedTerminalBulkText",
                        true,
                        None,
                        GpuiKeyboardOwner::CompositedTerminal(owner),
                    );
                    Some((target.app.clone(), target.async_app.clone(), None))
                }
                Some(GpuiCapturedKeyRoute::ApplicationCommand { command, owner }) => {
                    log_gpui_keyboard_native_route(
                        target,
                        "repeat",
                        keycode,
                        "applicationCommand",
                        true,
                        Some(command.log_id()),
                        owner,
                    );
                    Some((target.app.clone(), target.async_app.clone(), None))
                }
                Some(GpuiCapturedKeyRoute::GhostexHotkey { action_id, owner }) => {
                    log_gpui_keyboard_native_route(
                        target,
                        "repeat",
                        keycode,
                        "ghostexHotkey",
                        true,
                        Some(&action_id),
                        owner,
                    );
                    /*
                    CDXC:Hotkeys 2026-09-19 DECISION:
                    User: holding the "next tab" hotkey must fly through tabs.
                    A repeat of a captured hotkey is claimed here and used to be dropped for every action, so a held Previous/Next Tab in Pane or Previous/Next Session moved one step and stopped whenever the router owned the key (a terminal or a CEF page has the keyboard, the usual case). Those four actions now repeat, marked as held so the app treats every repeat as part of one burst (gx_store/burst.rs). Every other hotkey still fires once per press: repeating "new session" or "close tab" would be destructive.
                    */
                    let repeats = gpui_command_palette_tab_cycle_hotkey_action(&action_id)
                        .is_some()
                        || gpui_sidebar_session_walk_hotkey_reverse(&action_id).is_some();
                    let dispatch = repeats.then_some(GpuiNativeKeyboardDispatch::GhostexHotkey {
                        action_id,
                        owner,
                        held: true,
                    });
                    Some((target.app.clone(), target.async_app.clone(), dispatch))
                }
                None => {
                    if keycode == TAB_KEYCODE {
                        log_gpui_keyboard_native_route(
                            target,
                            "repeat",
                            keycode,
                            "nativeResponderPassthrough",
                            false,
                            None,
                            target.owner,
                        );
                    }
                    None
                }
            };
        }

        if action != NATIVE_KEY_PRESS {
            return None;
        }

        let owner = target.owner;
        let native_hotkey_text = gpui_native_hotkey_text(keycode, modifiers, shortcut_characters);
        // CDXC:Sessions 2026-09-08 SEE-ALSO:
        // previous-sessions-modal.tsx (deleted 2026-10-01) owns Option+C scope cycling; reserve the native chord before configured app shortcuts can consume it.
        let sessions_scope_shortcut = native_hotkey_text.as_deref() == Some("alt+c")
            && matches!(
                owner,
                GpuiKeyboardOwner::FirstResponder(FirstResponderTarget::CefSurface(
                    FirstResponderCefSurface::AppModal
                ))
            )
            && target
                .app
                .read_with(&target.async_app, |app, cx| {
                    app.app_modal_window
                        .as_ref()
                        .and_then(|handle| handle.read(cx).ok())
                        .is_some_and(|modal| {
                            modal.current_modal == GpuiAppModalKind::PreviousSessions
                        })
                })
                .unwrap_or(false);
        if sessions_scope_shortcut {
            return None;
        }
        let renderer_passthrough_route = if gpui_keyboard_owner_uses_docs_editor_hotkeys(owner)
            && matches!(
                native_hotkey_text.as_deref(),
                Some("cmd+f" | "cmd+alt+f" | "cmd+y")
            ) {
            Some("docsEditorRendererPassthrough")
        } else {
            None
        };
        if let Some(route) = renderer_passthrough_route {
            log_gpui_keyboard_native_route(target, "press", keycode, route, false, None, owner);
            return None;
        }
        if let Some(command) = native_hotkey_text
            .as_deref()
            .and_then(gpui_application_keyboard_command_for_native_text)
        {
            target.pressed_keys.insert(
                keycode,
                GpuiCapturedKeyRoute::ApplicationCommand { command, owner },
            );
            GPUI_KEYBOARD_PRESSED_WINDOW_OWNERS.with(|owners| {
                owners.borrow_mut().insert(keycode, root_key);
            });
            log_gpui_keyboard_native_route(
                target,
                "press",
                keycode,
                "applicationCommand",
                true,
                Some(command.log_id()),
                owner,
            );
            return Some((
                target.app.clone(),
                target.async_app.clone(),
                Some(GpuiNativeKeyboardDispatch::ApplicationCommand(command)),
            ));
        }
        let configured_action_id = native_hotkey_text.as_deref().and_then(|text| {
            if matches!(
                owner,
                GpuiKeyboardOwner::FirstResponder(FirstResponderTarget::CefSurface(
                    FirstResponderCefSurface::ProjectWorkarea(
                        ProjectWorkareaCefSurfaceSlotKey::Manage
                    )
                ))
            ) && let Some(action_id) =
                gpui_files_navigation_hotkey_action_id_for_native_text(text)
            {
                return Some(action_id);
            }
            gpui_configured_hotkey_action_id_for_native_text(
                text,
                matches!(owner, GpuiKeyboardOwner::CompositedTerminal(_)),
            )
        });
        if let Some(action_id) = configured_action_id {
            if !gpui_keyboard_owner_allows_hotkey(
                owner,
                &action_id,
                native_hotkey_text.as_deref().unwrap_or_default(),
                target.terminal_model_picker_session,
            ) {
                log_gpui_keyboard_native_route(
                    target,
                    "press",
                    keycode,
                    "ownerPolicyPassthrough",
                    false,
                    Some(&action_id),
                    owner,
                );
                return None;
            }
            target.pressed_keys.insert(
                keycode,
                GpuiCapturedKeyRoute::GhostexHotkey {
                    action_id: action_id.clone(),
                    owner,
                },
            );
            GPUI_KEYBOARD_PRESSED_WINDOW_OWNERS.with(|owners| {
                owners.borrow_mut().insert(keycode, root_key);
            });
            log_gpui_keyboard_native_route(
                target,
                "press",
                keycode,
                "ghostexHotkey",
                true,
                Some(&action_id),
                owner,
            );
            return Some((
                target.app.clone(),
                target.async_app.clone(),
                Some(GpuiNativeKeyboardDispatch::GhostexHotkey {
                    action_id,
                    owner,
                    held: false,
                }),
            ));
        }

        let only_shift = modifiers & (CONTROL | OPTION | COMMAND | FUNCTION) == 0;
        let GpuiKeyboardOwner::CompositedTerminal(owner) = owner else {
            if keycode == TAB_KEYCODE {
                log_gpui_keyboard_native_route(
                    target,
                    "press",
                    keycode,
                    "nativeResponderPassthrough",
                    false,
                    None,
                    owner,
                );
            }
            return None;
        };
        /*
        CDXC:Terminal 2026-07-27:
        Dictation and automation tools can post one CGEvent whose Unicode
        payload contains the whole committed string. GPUI derives Keystroke
        text from that event's physical keycode, reducing a keycode-zero bulk
        event to the layout's "a", while AppKit's NSTextInputClient path would
        receive the full event.characters string. Claim only multi-scalar,
        otherwise-unmodified text for the exact focused composited-terminal
        owner and deliver it as committed text before GPUI parses the keycode.
        Hardware keys and ordinary one-scalar terminal key events remain on
        the existing GPUI/libghostty key path.

        CDXC:Terminal 2026-11-06 WHY:
        A dead key followed by a key it does not compose with (U.S. International ' then t) arrives as one event whose characters are both ("'t"). While the terminal shows the dead key as marked text that event belongs to the input method: claiming it here typed "'t" but left the dead key pending in AppKit, so the next key (Space) typed another apostrophe.
        */
        if only_shift
            && characters.chars().count() > 1
            && !target
                .app
                .read_with(&target.async_app, |app, cx| {
                    app.gpui_engine_terminal_view_for_target(owner)
                        .is_some_and(|view| view.read(cx).marked_text.is_some())
                })
                .unwrap_or(false)
        {
            target.pressed_keys.insert(
                keycode,
                GpuiCapturedKeyRoute::CompositedTerminalBulkText { owner },
            );
            GPUI_KEYBOARD_PRESSED_WINDOW_OWNERS.with(|owners| {
                owners.borrow_mut().insert(keycode, root_key);
            });
            log_gpui_keyboard_native_route(
                target,
                "press",
                keycode,
                "compositedTerminalBulkText",
                true,
                None,
                GpuiKeyboardOwner::CompositedTerminal(owner),
            );
            return Some((
                target.app.clone(),
                target.async_app.clone(),
                Some(GpuiNativeKeyboardDispatch::CompositedTerminalBulkText {
                    owner,
                    text: characters.to_string(),
                }),
            ));
        }
        if keycode != TAB_KEYCODE || !only_shift {
            if keycode == TAB_KEYCODE {
                log_gpui_keyboard_native_route(
                    target,
                    "press",
                    keycode,
                    "nativeResponderPassthrough",
                    false,
                    None,
                    GpuiKeyboardOwner::CompositedTerminal(owner),
                );
            }
            return None;
        }
        let shift = modifiers & SHIFT != 0;
        target.pressed_keys.insert(
            keycode,
            GpuiCapturedKeyRoute::CompositedTerminalTab { owner, shift },
        );
        GPUI_KEYBOARD_PRESSED_WINDOW_OWNERS.with(|owners| {
            owners.borrow_mut().insert(keycode, root_key);
        });
        log_gpui_keyboard_native_route(
            target,
            "press",
            keycode,
            "compositedTerminalTab",
            true,
            None,
            GpuiKeyboardOwner::CompositedTerminal(owner),
        );
        Some((
            target.app.clone(),
            target.async_app.clone(),
            Some(GpuiNativeKeyboardDispatch::CompositedTerminalTab {
                owner,
                action: ghostty_vt::VtKeyAction::Press,
                shift,
            }),
        ))
    });
    let Some((app, mut async_app, dispatch)) = routed else {
        return false;
    };
    let Some(dispatch) = dispatch else {
        return true;
    };
    let foreground = async_app.foreground_executor().clone();
    foreground
        .spawn(async move {
            let _ = app.update_in(&mut async_app, |this, window, cx| match dispatch {
                GpuiNativeKeyboardDispatch::CompositedTerminalTab {
                    owner,
                    action,
                    shift,
                } => {
                    let _ = this.send_tab_key_to_gpui_engine_terminal(owner, action, shift, cx);
                }
                GpuiNativeKeyboardDispatch::CompositedTerminalBulkText { owner, text } => {
                    if let Some(view) = this.gpui_engine_terminal_view_for_target(owner) {
                        view.update(cx, |view, cx| view.send_text_input(&text, cx));
                    }
                }
                GpuiNativeKeyboardDispatch::ApplicationCommand(command) => {
                    this.dispatch_window_scoped_application_keyboard_command(command, window, cx);
                }
                GpuiNativeKeyboardDispatch::GhostexHotkey {
                    action_id,
                    owner,
                    held,
                } => {
                    this.gx_store_set_key_held(held);
                    this.dispatch_window_scoped_ghostex_hotkey(&action_id, owner, window, cx);
                    this.gx_store_set_key_held(false);
                }
            });
        })
        .detach();
    true
}
