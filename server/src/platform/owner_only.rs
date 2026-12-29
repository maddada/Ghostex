//! Files and folders only this account may open, on Windows as well as on macOS and Linux.
//!
//! CDXC:Security 2026-11-29 WHY:
//! gxserver's private files (its auth token, the Linear keys and usage sign-ins, their sealed copies, `vault.key`, secret request files, the gh/gws sign-in folders and the like) are written with mode 0600 on macOS and Linux, which means nothing on Windows: there they took the folder's inherited ACL, and a user's own `%LOCALAPPDATA%` can grant `BUILTIN\Users` full control and `Authenticated Users` modify, so every local account could read and change them. These helpers give a file or folder a protected DACL (inheritance off) that grants only the current user and SYSTEM, through the Win32 security API rather than icacls, and then make the current user its owner, because a file another account planted keeps that account as owner and an owner can always rewrite the DACL (the new DACL grants WRITE_OWNER, and a user may always take ownership for their own SID). A private folder's two entries are inheritable, so a file made inside it (the temporary file a save renames into place) is owner-only from the moment it exists; writers also restrict each file they create before any secret is written to it, and a rename on the same volume keeps that DACL. gxserver applies them once at start to the private files and folders that already exist (`restrict_existing_private_files`). A failure (of the DACL, the owner, or both) leaves one warning on stderr and one in gxserver.jsonl and never fails the save or the start; the DACL is still set when only the owner fails, and is set again once the owner step works when it was refused first (an owner may always change the DACL). The process token is opened for `TOKEN_QUERY` only, which a sandboxed process may be granted when wider access is refused. On macOS and Linux they do nothing: 0600 and 0700 already do the job.

use std::path::Path;

use crate::paths::GxserverPaths;

/// Makes the file at `path` readable and writable only by this account and SYSTEM, on Windows.
/// Call it right after creating the file and before writing any secret to it.
pub(crate) fn restrict_file(path: &Path) {
    #[cfg(windows)]
    if let Some(failure) = protect(path, false) {
        report_failure(path, false, &failure);
    }
    #[cfg(not(windows))]
    let _ = path;
}

/// Makes the folder at `path` private to this account and SYSTEM, on Windows, so files made in it
/// start out private; files already in it that inherit their access from it become private too.
pub(crate) fn restrict_dir(path: &Path) {
    #[cfg(windows)]
    if let Some(failure) = protect(path, true) {
        report_failure(path, true, &failure);
    }
    #[cfg(not(windows))]
    let _ = path;
}

/// `restrict_dir` for a caller that goes on only once the folder is private: the failure, which
/// is also reported, or `Ok`.
pub(crate) fn restrict_dir_or_fail(path: &Path) -> Result<(), String> {
    #[cfg(windows)]
    if let Some(failure) = protect(path, true) {
        report_failure(path, true, &failure);
        return Err(failure);
    }
    #[cfg(not(windows))]
    let _ = path;
    Ok(())
}

/// On gxserver's start, before anything is restricted: failures are logged to this server's
/// gxserver.jsonl (its home may be one given on the command line rather than the default).
pub(crate) fn log_failures_under(paths: &GxserverPaths) {
    #[cfg(windows)]
    let _ = failure_log(Some(paths));
    #[cfg(not(windows))]
    let _ = paths;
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
        // Each workspace's gh and gws sign-ins (connectors/cli/tools.rs `config_dir`).
        paths.root_dir.join("connectors").join("cli"),
        // Per-chat saved long connector answers (connectors/agent/long_answer.rs).
        paths
            .app_data_dir
            .join(crate::connectors::CONNECTOR_ANSWERS_DIR),
        // The Antigravity usage read's own home and status (accounts/usage_only/antigravity.rs
        // `FOLDER`).
        paths.app_cache_dir.join("antigravity-usage"),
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

/// Where failures are logged: the paths gxserver's start gave (`log_failures_under`), or the
/// default ones for a process that never set them (a CLI verb).
#[cfg(windows)]
fn failure_log(
    paths: Option<&GxserverPaths>,
) -> &'static (GxserverPaths, crate::logging::GxserverLogger) {
    static LOG: std::sync::OnceLock<(GxserverPaths, crate::logging::GxserverLogger)> =
        std::sync::OnceLock::new();
    LOG.get_or_init(|| {
        let paths = paths
            .cloned()
            .unwrap_or_else(|| crate::paths::get_gxserver_paths(None));
        (paths.clone(), crate::logging::GxserverLogger::new(paths))
    })
}

/// One warning per path that couldn't be made private: on stderr, and in gxserver.jsonl with
/// the OS error and where the path is (never what is in it).
#[cfg(windows)]
fn report_failure(path: &Path, folder: bool, failure: &str) {
    use crate::logging::{GxserverLogInput, LogLevel};

    let what = if folder { "the folder " } else { "" };
    eprintln!(
        "gxserver: warning: couldn't make {what}{} private to this account: {failure}",
        path.display()
    );
    let (paths, logger) = failure_log(None);
    let _ = logger.log(GxserverLogInput {
        level: LogLevel::Warn,
        event: "privateFileNotRestricted".to_string(),
        server_id: None,
        request_id: None,
        client: None,
        duration_ms: None,
        error: Some(failure.to_string()),
        details: Some(serde_json::json!({
            "kind": if folder { "folder" } else { "file" },
            "locationRef": location_ref(paths, path),
        })),
    });
}

/// Where `path` is, as `state:gxserver:auth:token`: the Ghostex folder it is under, then its
/// parts below that.
///
/// CDXC:Security 2026-11-29 WHY:
/// The log writer (logging/redaction.rs) hides any word holding "token", "secret" or "credential" and must not get a full path, which names the Windows account; the parts below the Ghostex folder are Ghostex's own names, and an id-shaped value under a `…Ref` key is the form the writer keeps as written.
#[cfg(windows)]
fn location_ref(paths: &GxserverPaths, path: &Path) -> String {
    let roots = [
        ("state", &paths.app_state_dir),
        ("config", &paths.app_config_dir),
        ("data", &paths.app_data_dir),
    ];
    let (root, below) = roots
        .iter()
        .find_map(|(name, root)| Some((*name, path.strip_prefix(root).ok()?)))
        .unwrap_or_else(|| ("other", path.file_name().map(Path::new).unwrap_or(path)));
    std::iter::once(root.to_string())
        .chain(
            below
                .components()
                .map(|part| part.as_os_str().to_string_lossy().into_owned()),
        )
        .collect::<Vec<_>>()
        .join(":")
}

/// Sets a protected DACL on `path` granting full control to the current user and SYSTEM only
/// (for a folder the two entries are inherited by everything made in it), then makes the current
/// user its owner, setting the DACL again if the first try failed and the owner step worked.
/// Answers what failed, if anything; the owner is tried even when the DACL fails.
#[cfg(windows)]
fn protect(path: &Path, folder: bool) -> Option<String> {
    use std::os::windows::ffi::OsStrExt as _;
    use windows_sys::Win32::Security::{TokenUser, TOKEN_USER};

    let token = match super::standard_user::current_process_query_token() {
        Ok(token) => token,
        Err(error) => return Some(format!("couldn't read this account: {error}")),
    };
    let user = match super::standard_user::token_information(&token, TokenUser) {
        Ok(user) => user,
        Err(error) => return Some(format!("couldn't read this account: {error}")),
    };
    let user_sid = unsafe { (*user.as_ptr().cast::<TOKEN_USER>()).User.Sid };
    let wide = path
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect::<Vec<u16>>();

    let mut dacl = set_private_dacl(&wide, user_sid, folder);
    let owner = set_owner(&wide, user_sid);
    if dacl.is_err() && owner.is_ok() {
        // The owner may always change the DACL, so a DACL that refused this account WRITE_DAC
        // can be replaced once it owns the file.
        dacl = set_private_dacl(&wide, user_sid, folder);
    }
    let failures = [
        dacl.err()
            .map(|error| format!("couldn't set who may open it: {error}")),
        owner
            .err()
            .map(|error| format!("couldn't make this account its owner: {error}")),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>();
    (!failures.is_empty()).then(|| failures.join("; "))
}

#[cfg(windows)]
fn set_private_dacl(
    wide_path: &[u16],
    user_sid: windows_sys::Win32::Security::PSID,
    folder: bool,
) -> std::io::Result<()> {
    use std::{io, mem, ptr};
    use windows_sys::Win32::Security::Authorization::{SetNamedSecurityInfoW, SE_FILE_OBJECT};
    use windows_sys::Win32::Security::{
        AddAccessAllowedAceEx, GetLengthSid, InitializeAcl, WinLocalSystemSid, ACCESS_ALLOWED_ACE,
        ACL, ACL_REVISION, CONTAINER_INHERIT_ACE, DACL_SECURITY_INFORMATION, OBJECT_INHERIT_ACE,
        PROTECTED_DACL_SECURITY_INFORMATION, PSID,
    };
    use windows_sys::Win32::Storage::FileSystem::FILE_ALL_ACCESS;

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

    let status = unsafe {
        SetNamedSecurityInfoW(
            wide_path.as_ptr(),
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

#[cfg(windows)]
fn set_owner(
    wide_path: &[u16],
    user_sid: windows_sys::Win32::Security::PSID,
) -> std::io::Result<()> {
    use std::{io, ptr};
    use windows_sys::Win32::Security::Authorization::{SetNamedSecurityInfoW, SE_FILE_OBJECT};
    use windows_sys::Win32::Security::OWNER_SECURITY_INFORMATION;

    let status = unsafe {
        SetNamedSecurityInfoW(
            wide_path.as_ptr(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION,
            user_sid,
            ptr::null_mut(),
            ptr::null(),
            ptr::null(),
        )
    };
    if status != 0 {
        return Err(io::Error::from_raw_os_error(status as i32));
    }
    Ok(())
}
