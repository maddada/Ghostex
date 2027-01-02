//! The app's side of the sign-in that is kept ready for the next terminal on another computer
//! (`ghostex_paths::spare_sign_in`, which has the user's decision and every limit on it).

#[cfg(any(target_os = "macos", target_os = "linux"))]
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
#[cfg(any(target_os = "macos", target_os = "linux"))]
use std::time::Duration;
use std::time::SystemTime;

use ghostex_paths::spare_sign_in::{self, HandOver, Login, SpareSignIn};
#[cfg(any(target_os = "macos", target_os = "linux"))]
use ghostex_paths::spare_sign_in::{Computer, Master, Refused};

use crate::app::helpers::remote::cloud_box_attach::*;
#[cfg(any(target_os = "macos", target_os = "linux"))]
use crate::app::helpers::remote::config::*;
#[cfg(any(target_os = "macos", target_os = "linux"))]
use crate::app::helpers::remote::connect::*;
#[cfg(target_os = "linux")]
use crate::app::helpers::remote::linux_credentials::*;
#[cfg(any(target_os = "macos", target_os = "linux"))]
use crate::app::helpers::remote::machine_urls::*;
use crate::app::helpers::remote::ssh_connection_share::*;
use crate::app::helpers::remote::ssh_exec::*;
use crate::app::helpers::remote::ssh_process::*;
use crate::app::helpers::remote::types::*;
#[cfg(any(target_os = "macos", target_os = "linux"))]
use crate::shared_settings;

/// How long a computer may take to answer before a spare is made for it.
#[cfg(any(target_os = "macos", target_os = "linux"))]
const LINK_ANSWERS_WITHIN: Duration = Duration::from_secs(3);

static PASSWORDS_CHANGED: AtomicU64 = AtomicU64::new(0);

/// A saved password was changed or removed. The settings don't always say so.
pub(crate) fn gpui_note_remote_password_changed() {
    PASSWORDS_CHANGED.fetch_add(1, Ordering::SeqCst);
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
struct RemoteComputer {
    machine_id: String,
    execution_target: GpuiRemoteExecutionTarget,
}

/// How the app signs in to a computer, or `None` where it never does that itself.
fn login(config: &GpuiRemoteMachineConfig) -> Option<Login> {
    if config.reuse_ssh_connection || config.disabled {
        return None;
    }
    Some(Login {
        ssh: gpui_remote_ssh_executable(),
        options: gpui_remote_ssh_client_options(config.has_saved_password),
        target: gpui_remote_ssh_target_arguments(config).ok()?,
        passwords: PASSWORDS_CHANGED.load(Ordering::SeqCst),
    })
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
impl RemoteComputer {
    fn config(&self) -> Option<GpuiRemoteMachineConfig> {
        let settings = shared_settings::shared_sidebar_settings_snapshot();
        gpui_remote_machine_config_from_settings(settings.object(), &self.machine_id)
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
impl Computer for RemoteComputer {
    fn login(&self) -> Option<Login> {
        login(&self.config()?)
    }

    fn new_socket(&self) -> Option<PathBuf> {
        let (folder, private) = gpui_remote_ssh_control_folder();
        private.then(|| gpui_remote_ssh_new_control_path(&folder, &self.config()?))?
    }

    fn may_ask(&self, login: &Login) -> bool {
        #[cfg(target_os = "linux")]
        if login.options.iter().any(|option| option == "BatchMode=no") {
            return gpui_remote_ssh_password_is_locked_away();
        }
        // The keychain of a Mac is open while its user is signed in, and the connect a moment ago
        // read the same password from it.
        let _ = login;
        false
    }

    fn sign_in(&self, wanted: &Login, socket: &Path) -> Result<Master, Refused> {
        let config = self
            .config()
            .filter(|config| login(config).as_ref() == Some(wanted))
            .ok_or(Refused::ThisTime)?;
        match GpuiRemoteSshConnectionShare::open_at(&config, socket.to_path_buf()) {
            Ok(share) => share.into_private_master().ok_or(Refused::ThisTime),
            Err(refused) if gpui_remote_process_failure_is_authentication(&refused) => {
                Err(Refused::ForGood)
            }
            Err(_) => Err(Refused::ThisTime),
        }
    }

    fn answers(&self, link: u16) -> bool {
        ghostex_paths::port_conflict::open_health(link, LINK_ANSWERS_WITHIN).is_some()
    }

    fn gxserver_port(&self) -> u16 {
        gpui_remote_gxserver_port(&self.machine_id, &self.execution_target)
    }
}

/// What a connection holds, so that its computer has a spare as long as it is connected.
#[cfg(any(target_os = "macos", target_os = "linux"))]
pub(crate) fn gpui_remote_spare_sign_in(
    machine_id: &str,
    local_port: u16,
    execution_target: &GpuiRemoteExecutionTarget,
) -> Option<SpareSignIn> {
    Some(SpareSignIn::beside(machine_id, local_port, || {
        Box::new(RemoteComputer {
            machine_id: machine_id.to_string(),
            execution_target: execution_target.clone(),
        })
    }))
}

/// The ssh of Windows can't hand a sign-in over, so a terminal's own signs in there, as always.
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub(crate) fn gpui_remote_spare_sign_in(
    _machine_id: &str,
    _local_port: u16,
    _execution_target: &GpuiRemoteExecutionTarget,
) -> Option<SpareSignIn> {
    None
}

/// What a connect signs in with, from right before it does.
pub(crate) struct GpuiRemoteConnectSignIn {
    machine_id: String,
    login: Option<Login>,
    since: SystemTime,
}

impl GpuiRemoteConnectSignIn {
    pub(crate) fn begins(config: &GpuiRemoteMachineConfig) -> Self {
        Self {
            machine_id: config.remote_machine_id.clone(),
            login: login(config),
            since: SystemTime::now(),
        }
    }

    /// The sign-in the connect did its work with becomes the spare, so a connect costs no more of
    /// them than it did.
    pub(crate) fn becomes_the_spare(self, share: GpuiRemoteSshConnectionShare) {
        if let Some(keeper) = spare_sign_in::of(&self.machine_id)
            && let Some(login) = self.login
            && let Some(master) = share.into_private_master()
        {
            keeper.offer(login, self.since, master);
        }
    }
}

/// Where the ssh of a terminal on another computer gets its sign-in from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GpuiRemoteTerminalSignIn {
    /// The one that is kept ready, or one that starts right now.
    Ready,
    /// Its own, once its pane is there: nobody waits for the terminal behind a chat, which would
    /// only take the ready one away from the next that is looked at.
    Own,
}

/// The sign-in for the terminal that is being opened on `config`'s computer.
pub(crate) fn gpui_remote_terminal_sign_in(config: &GpuiRemoteMachineConfig) -> Option<HandOver> {
    if gpui_is_cloud_box_machine(&config.remote_machine_id) {
        return None;
    }
    HandOver::start(
        spare_sign_in::of(&config.remote_machine_id)?,
        login(config)?,
    )
}

/// The user turned to that computer.
pub(crate) fn gpui_want_remote_terminal_sign_in(machine_id: &str) {
    if let Some(keeper) = spare_sign_in::of(machine_id) {
        keeper.want();
    }
}
