//! Files and folders only this account may open, on Windows as well as on macOS and Linux.
//!
//! CDXC:Security 2026-11-29 WHY:
//! gxserver's private files (its auth token, the Linear keys and usage sign-ins, their sealed copies, `vault.key`, secret request files and the like) are written with mode 0600 on macOS and Linux, which means nothing on Windows: there they took the folder's inherited ACL, and a user's own `%LOCALAPPDATA%` can grant `BUILTIN\Users` full control and `Authenticated Users` modify, so every local account could read and change them. These helpers give a file or folder a protected DACL (inheritance off) that grants only the current user and SYSTEM, through the Win32 security API rather than icacls. A private folder's two entries are inheritable, so a file made inside it (the temporary file a save renames into place) is owner-only from the moment it exists; writers also restrict each file they create before any secret is written to it, and a rename on the same volume keeps that DACL. gxserver applies them once at start to the private files and folders that already exist (`restrict_existing_private_files`). A failure is logged and never fails the save or the start. On macOS and Linux they do nothing: 0600 and 0700 already do the job.

use std::path::Path;

use crate::paths::GxserverPaths;

/// Makes the file at `path` readable and writable only by this account and SYSTEM, on Windows.
/// Call it right after creating the file and before writing any secret to it.
pub(crate) fn restrict_file(path: &Path) {
    #[cfg(windows)]
    if let Err(error) = protect(path, false) {
        eprintln!(
            "gxserver: warning: couldn't make {} private to this account: {error}",
            path.display()
        );
    }
    #[cfg(not(windows))]
    let _ = path;
}

/// Makes the folder at `path` private to this account and SYSTEM, on Windows, so files made in it
/// start out private; files already in it that inherit their access from it become private too.
pub(crate) fn restrict_dir(path: &Path) {
    #[cfg(windows)]
    if let Err(error) = protect(path, true) {
        eprintln!(
            "gxserver: warning: couldn't make the folder {} private to this account: {error}",
            path.display()
        );
    }
    #[cfg(not(windows))]
    let _ = path;
}

/// On gxserver's start: makes the private files and folders that already exist owner-only, so
/// the ones an older gxserver wrote with the folder's inherited access are covered too.
pub(crate) fn restrict_existing_private_files(paths: &GxserverPaths) {
    #[cfg(windows)]
    {
        for dir in private_dirs(paths) {
            if dir.is_dir() {
                restrict_dir(&dir);
            }
        }
        for file in private_files(paths) {
            if file.is_file() {
                restrict_file(&file);
            }
        }
    }
    #[cfg(not(windows))]
    let _ = paths;
}

/// Folders whose every file is private; restricting one covers what is inside it. Two more are
/// restricted where gxserver prepares them at start: the auth folder (the token, the Work Mode
/// credentials and usage accounts with their sealed copies, `vault.key`, security.json,
/// connectors, the voice agent's keys, push tokens and the other files gxserver keeps beside its
/// token) by `ensure_gxserver_auth_token`, so the token it makes on a first start is private from
/// the moment it exists, and the secret request folder by `secret_requests::sweep_saved_files`.
#[cfg(windows)]
fn private_dirs(paths: &GxserverPaths) -> Vec<std::path::PathBuf> {
    vec![
        // The pairing device key and this computer's SSH key (remote_access/computer_pairing.rs,
        // computer_ssh_key.rs).
        paths.root_dir.join("pairing"),
        // The Easy Connect server key (tailcat/keys.rs).
        paths.tailcat_dir.clone(),
        // The security log and the server links (audit/chain.rs, remote_access/server_links.rs).
        paths.root_dir.join("security"),
        // The Grok Bot webhook key and its queue (grokbot/store.rs `DIR`).
        paths.app_state_dir.join("grokbot"),
    ]
}

/// Private files outside the private folders, and the most sensitive files inside them (each gets
/// its own protected DACL, so it stays private even if its folder's access changes).
#[cfg(windows)]
fn private_files(paths: &GxserverPaths) -> Vec<std::path::PathBuf> {
    let auth = &paths.auth_dir;
    vec![
        paths.auth_token_file.clone(),
        auth.join("vault.key"),
        auth.join("work-mode-credentials.json"),
        auth.join("work-mode-credentials.vault.json"),
        auth.join("usage-accounts.json"),
        auth.join("usage-accounts.vault.json"),
        paths.config_file.clone(),
        paths.identity_file.clone(),
        paths.runtime_metadata_file.clone(),
        paths.root_dir.join("sharing").join("config.json"),
        paths
            .root_dir
            .join("voice-agent")
            .join("last-conversation.json"),
    ]
}

/// Sets a protected DACL on `path` granting full control to the current user and SYSTEM only;
/// for a folder the two entries are inherited by everything made in it.
#[cfg(windows)]
fn protect(path: &Path, folder: bool) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt as _;
    use std::{io, mem, ptr};
    use windows_sys::Win32::Security::Authorization::{SetNamedSecurityInfoW, SE_FILE_OBJECT};
    use windows_sys::Win32::Security::{
        AddAccessAllowedAceEx, GetLengthSid, InitializeAcl, TokenUser, WinLocalSystemSid,
        ACCESS_ALLOWED_ACE, ACL, ACL_REVISION, CONTAINER_INHERIT_ACE, DACL_SECURITY_INFORMATION,
        OBJECT_INHERIT_ACE, PROTECTED_DACL_SECURITY_INFORMATION, PSID, TOKEN_USER,
    };
    use windows_sys::Win32::Storage::FileSystem::FILE_ALL_ACCESS;

    let token = super::standard_user::current_process_token()?;
    let user = super::standard_user::token_information(&token, TokenUser)?;
    let user_sid = unsafe { (*user.as_ptr().cast::<TOKEN_USER>()).User.Sid };
    let system = super::standard_user::well_known_sid(WinLocalSystemSid)?;
    let grantees: [PSID; 2] = [user_sid, system.as_ptr().cast_mut().cast()];

    let ace_header = mem::size_of::<ACCESS_ALLOWED_ACE>() - mem::size_of::<u32>();
    let length = mem::size_of::<ACL>()
        + grantees
            .iter()
            .map(|sid| ace_header + unsafe { GetLengthSid(*sid) } as usize)
            .sum::<usize>();
    let mut acl = vec![0_u32; length.div_ceil(mem::size_of::<u32>())];
    let acl_ptr = acl.as_mut_ptr().cast::<ACL>();
    let acl_length = (acl.len() * mem::size_of::<u32>()) as u32;
    if unsafe { InitializeAcl(acl_ptr, acl_length, ACL_REVISION) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let inheritance = if folder {
        OBJECT_INHERIT_ACE | CONTAINER_INHERIT_ACE
    } else {
        0
    };
    for sid in grantees {
        if unsafe {
            AddAccessAllowedAceEx(acl_ptr, ACL_REVISION, inheritance, FILE_ALL_ACCESS, sid)
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
    }

    let wide = path
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect::<Vec<u16>>();
    let status = unsafe {
        SetNamedSecurityInfoW(
            wide.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            ptr::null_mut(),
            ptr::null_mut(),
            acl_ptr,
            ptr::null(),
        )
    };
    if status != 0 {
        return Err(io::Error::from_raw_os_error(status as i32));
    }
    Ok(())
}
