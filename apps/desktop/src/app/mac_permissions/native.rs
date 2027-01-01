//! The macOS calls behind the permissions page (native/macos/GpuiMacPermissions.m and the drag-in
//! card of GpuiPermissionGuide.m), and what stands in for them on other systems, so the rest of
//! this folder is checked by every build.

use std::path::Path;

use crate::app::helpers::GpuiMacOSNotificationAuthorizationStatus as NotificationGrant;

/// What was pressed on the card beside System Settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CardAnswer {
    Waiting,
    Skip,
    Back,
    /// System Settings was quit, and the card went with it.
    Gone,
}

/// What macOS says about the microphone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MicrophoneGrant {
    Allowed,
    Refused,
    NeverAsked,
}

/// One step on the card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Card<'a> {
    pub(super) bundle: &'a Path,
    pub(super) title: &'a str,
    pub(super) body: &'a str,
    /// The icon can be dragged into the list.
    pub(super) drag: bool,
    /// It worked: a green tick in place of the icon.
    pub(super) done: bool,
    /// Which step of how many Allow all walks through, from 1.
    pub(super) step: (usize, usize),
}

#[cfg(target_os = "macos")]
mod imp {
    use super::*;
    use std::ffi::{CString, c_char};
    use std::os::unix::ffi::OsStrExt as _;

    #[link(name = "ApplicationServices", kind = "framework")]
    unsafe extern "C" {
        fn AXIsProcessTrusted() -> u8;
    }

    unsafe extern "C" {
        fn GhostexGpuiCaptureScreenAccess(request: bool) -> bool;
        fn GhostexVoiceMicrophoneStatus() -> i32;
        fn GhostexGpuiGetNotificationAuthorizationStatus() -> i32;
        fn GhostexMacPermissionsAskMicrophone();
        fn GhostexMacPermissionsLoginItemState(plist: *const c_char) -> i32;
        fn GhostexAllowCardShow(
            bundle: *const c_char,
            title: *const c_char,
            body: *const c_char,
            drag: bool,
            ready: bool,
            step: i32,
            steps: i32,
        );
        fn GhostexAllowCardAnswer() -> i32;
        fn GhostexAllowCardSettingsAsks() -> bool;
        fn GhostexAllowCardSettingsRuns() -> bool;
        fn GhostexScreenGuideClose();
    }

    pub(in crate::app::mac_permissions) fn may_record_screen() -> bool {
        // SAFETY: a plain call; `false` never shows a prompt.
        unsafe { GhostexGpuiCaptureScreenAccess(false) }
    }

    pub(in crate::app::mac_permissions) fn may_control_apps() -> bool {
        // SAFETY: a plain call that never shows a prompt.
        unsafe { AXIsProcessTrusted() != 0 }
    }

    pub(in crate::app::mac_permissions) fn microphone() -> MicrophoneGrant {
        // SAFETY: a plain call.
        match unsafe { GhostexVoiceMicrophoneStatus() } {
            0 => MicrophoneGrant::Allowed,
            2 => MicrophoneGrant::NeverAsked,
            _ => MicrophoneGrant::Refused,
        }
    }

    pub(in crate::app::mac_permissions) fn notifications() -> NotificationGrant {
        // SAFETY: a plain call, made off the main thread.
        NotificationGrant::from_native_code(unsafe {
            GhostexGpuiGetNotificationAuthorizationStatus()
        })
    }

    pub(in crate::app::mac_permissions) fn ask_microphone() {
        // SAFETY: a plain call, made off the main thread.
        unsafe { GhostexMacPermissionsAskMicrophone() }
    }

    pub(in crate::app::mac_permissions) fn login_item_runs(plist: &Path) -> Option<bool> {
        let plist = CString::new(plist.as_os_str().as_bytes()).ok()?;
        // SAFETY: the path outlives the call.
        match unsafe { GhostexMacPermissionsLoginItemState(plist.as_ptr()) } {
            0 => Some(true),
            1 => Some(false),
            _ => None,
        }
    }

    pub(in crate::app::mac_permissions) fn show_card(card: &Card<'_>) {
        let (Ok(bundle), Ok(title), Ok(body)) = (
            CString::new(card.bundle.as_os_str().as_bytes()),
            CString::new(card.title),
            CString::new(card.body),
        ) else {
            return;
        };
        // SAFETY: called on the main thread; AppKit copies the strings before it returns.
        unsafe {
            GhostexAllowCardShow(
                bundle.as_ptr(),
                title.as_ptr(),
                body.as_ptr(),
                card.drag,
                card.done,
                card.step.0 as i32,
                card.step.1 as i32,
            )
        }
    }

    pub(in crate::app::mac_permissions) fn card_answer() -> CardAnswer {
        // SAFETY: called on the main thread.
        match unsafe { GhostexAllowCardAnswer() } {
            0 => CardAnswer::Waiting,
            1 => CardAnswer::Skip,
            2 => CardAnswer::Back,
            _ => CardAnswer::Gone,
        }
    }

    pub(in crate::app::mac_permissions) fn system_settings_asks() -> bool {
        // SAFETY: called on the main thread.
        unsafe { GhostexAllowCardSettingsAsks() }
    }

    pub(in crate::app::mac_permissions) fn system_settings_runs() -> bool {
        // SAFETY: called on the main thread.
        unsafe { GhostexAllowCardSettingsRuns() }
    }

    pub(in crate::app::mac_permissions) fn close_card() {
        // SAFETY: called on the main thread; closing a card that is not up does nothing.
        unsafe { GhostexScreenGuideClose() }
    }
}

#[cfg(not(target_os = "macos"))]
mod imp {
    use super::*;

    pub(in crate::app::mac_permissions) fn may_record_screen() -> bool {
        false
    }

    pub(in crate::app::mac_permissions) fn may_control_apps() -> bool {
        false
    }

    pub(in crate::app::mac_permissions) fn microphone() -> MicrophoneGrant {
        MicrophoneGrant::NeverAsked
    }

    pub(in crate::app::mac_permissions) fn notifications() -> NotificationGrant {
        NotificationGrant::Unknown
    }

    pub(in crate::app::mac_permissions) fn ask_microphone() {}

    pub(in crate::app::mac_permissions) fn login_item_runs(_plist: &Path) -> Option<bool> {
        None
    }

    pub(in crate::app::mac_permissions) fn show_card(_card: &Card<'_>) {}

    pub(in crate::app::mac_permissions) fn card_answer() -> CardAnswer {
        CardAnswer::Gone
    }

    pub(in crate::app::mac_permissions) fn system_settings_asks() -> bool {
        false
    }

    pub(in crate::app::mac_permissions) fn system_settings_runs() -> bool {
        false
    }

    pub(in crate::app::mac_permissions) fn close_card() {}
}

pub(super) use imp::*;
