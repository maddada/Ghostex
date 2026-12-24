//! Agent CLIs the Linux distribution's package manager installed (pacman, apt, dnf): Update asks
//! for the system password and the package manager installs the newer package.
mod apt;
mod dnf;
mod origin;
mod owner;
mod pacman;
mod plan;
mod programs;
mod root;
mod sudo;

pub(crate) use origin::{request_grant, PromptGrant};
pub(crate) use plan::{
    plan_again, plan_for, remove_argv, sudo_argv, sudo_validate_argv, system_owner, Manager, Plan,
};
pub(crate) use root::{failure, pacman_busy, run_root, RootOutcome};
pub(crate) use sudo::{check_password, run_with_sudo, sudo_check, SudoCheck, SudoOutcome};
