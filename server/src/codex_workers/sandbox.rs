//! Codex's Windows sandbox in a worker's home: the normal Codex folder's own, once that is set up.
//!
//! CDXC:Coordinators 2027-01-01 WHY:
//! GitHub #3609: Codex's sandbox on Windows runs commands as two Windows users that belong to the whole computer, but keeps their passwords in each `CODEX_HOME`, and setting one folder up gives both users new passwords (openai/codex#40627). So a worker's home with a sandbox of its own broke the normal folder's, and Codex there asked for administrator approval again and again.
//! Only a folder whose rights Codex has finished setting is shared: it does that last, so its files alone don't tell, and setting up through a link puts the rights on the link (tried with 0.179.0 on Windows 11). The service that Codex's desktop app installs refuses a link altogether (codex-rs/windows-sandbox-rs `open_directory_no_reparse`). Until then the worker sets up its own. Two Codex accounts' folders still take the sandbox from each other; only Codex can change that.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use super::home::{is_link, link, remove_link, Kind};

/// The sandbox users' passwords, and that they are set up. The passwords first: with only them
/// shared, the sandbox still works.
const SECRETS: &str = ".sandbox-secrets";
const FOLDERS: [&str; 2] = [SECRETS, ".sandbox"];
/// What they hold once a Codex folder's sandbox is set up.
const FILES: [&str; 2] = [
    ".sandbox-secrets/sandbox_users.json",
    ".sandbox/setup_marker.json",
];

/// Lets the worker use the sandbox the normal folder has set up, instead of setting up its own.
pub(super) fn share(base: &Path, home: &Path) {
    share_if(base, home, rights_are_set);
}

fn share_if(base: &Path, home: &Path, rights_are_set: impl Fn(&Path) -> bool) {
    let finished = rights_are_set(&base.join(SECRETS));
    let set_up = FILES.iter().all(|file| base.join(file).is_file());
    for folder in FOLDERS {
        let (theirs, ours) = (base.join(folder), home.join(folder));
        // Codex deletes the passwords when they no longer fit and then asks. A worker that starts
        // just then keeps its link: with a sandbox of its own it would break the next ones too.
        let shared = if finished && (set_up || is_link(&ours)) && theirs.is_dir() {
            link_in_place_of(&theirs, &ours)
        } else if is_link(&ours) {
            remove_link(&ours)
        } else {
            Ok(())
        };
        if let Err(error) = shared {
            // The worker's Codex then goes on with what its home has.
            eprintln!(
                "ghostex: the Codex sandbox of {} is not shared: {error}",
                base.display()
            );
            return;
        }
    }
}

/// `link`, but a folder that is in use or can't be linked stays whole.
fn link_in_place_of(target: &Path, at: &Path) -> io::Result<()> {
    if is_link(at) || fs::symlink_metadata(at).is_err() {
        return link(target, at, Kind::Folder);
    }
    let mut aside = at.as_os_str().to_owned();
    aside.push(".before");
    let aside = PathBuf::from(aside);
    let _ = fs::remove_dir_all(&aside);
    fs::rename(at, &aside)?;
    if let Err(error) = link(target, at, Kind::Folder) {
        // A link that failed halfway leaves an empty folder.
        let _ = fs::remove_dir(at);
        let _ = fs::rename(&aside, at);
        return Err(error);
    }
    let _ = fs::remove_dir_all(&aside);
    Ok(())
}

#[cfg(not(windows))]
fn rights_are_set(_secrets: &Path) -> bool {
    false
}

/// Whether the folder itself, not a link to it, has Codex's rule for the sandbox users of now.
#[cfg(windows)]
fn rights_are_set(secrets: &Path) -> bool {
    // The folder first: Windows may ask a company's domain for a group it doesn't have.
    secrets.is_dir()
        && windows::group_sid("CodexSandboxUsers")
            .is_some_and(|group| windows::keeps_out(secrets, &group))
}

#[cfg(windows)]
mod windows {
    use std::os::windows::fs::OpenOptionsExt as _;
    use std::os::windows::io::AsRawHandle as _;
    use std::path::Path;
    use std::ptr::{null, null_mut};

    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Authorization::{GetSecurityInfo, SE_FILE_OBJECT};
    use windows_sys::Win32::Security::{
        EqualSid, GetAce, LookupAccountNameW, SidTypeAlias, ACCESS_DENIED_ACE, ACL,
        DACL_SECURITY_INFORMATION, OBJECT_INHERIT_ACE,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_GENERIC_READ, READ_CONTROL,
    };

    /// `ACCESS_DENIED_ACE_TYPE`, which windows-sys keeps in a module of its own.
    const ACCESS_DENIED: u8 = 1;

    /// The id of a group of this computer, as the bytes of its SID.
    pub(super) fn group_sid(name: &str) -> Option<Vec<u8>> {
        let name: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
        // Larger than any SID (68 bytes) and any domain name (255 characters).
        let (mut sid, mut domain) = (vec![0_u8; 256], vec![0_u16; 256]);
        let (mut sid_size, mut domain_size) = (sid.len() as u32, domain.len() as u32);
        let mut kind = 0;
        let found = unsafe {
            LookupAccountNameW(
                null(),
                name.as_ptr(),
                sid.as_mut_ptr().cast(),
                &mut sid_size,
                domain.as_mut_ptr(),
                &mut domain_size,
                &mut kind,
            )
        };
        (found != 0 && kind == SidTypeAlias).then_some(sid)
    }

    /// Whether `folder` denies `group` reading the files in it.
    pub(super) fn keeps_out(folder: &Path, group: &[u8]) -> bool {
        // Opened through a link, so these are the rights of the folder behind it.
        let Ok(folder) = std::fs::OpenOptions::new()
            .access_mode(READ_CONTROL)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(folder)
        else {
            return false;
        };
        let mut acl: *mut ACL = null_mut();
        let mut descriptor = null_mut();
        let failed = unsafe {
            GetSecurityInfo(
                folder.as_raw_handle().cast(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                null_mut(),
                null_mut(),
                &mut acl,
                null_mut(),
                &mut descriptor,
            )
        };
        if failed != 0 {
            return false;
        }
        // A folder without a list of rights is open to everybody.
        let count = if acl.is_null() {
            0
        } else {
            u32::from(unsafe { (*acl).AceCount })
        };
        let denies = (0..count).any(|at| unsafe {
            let mut entry = null_mut();
            if GetAce(acl, at, &mut entry) == 0 {
                return false;
            }
            // Every kind of entry starts with the same header; only this one is read further.
            let entry = entry.cast::<ACCESS_DENIED_ACE>();
            let header = (*entry).Header;
            header.AceType == ACCESS_DENIED
                && u32::from(header.AceFlags) & OBJECT_INHERIT_ACE != 0
                && (*entry).Mask & FILE_GENERIC_READ == FILE_GENERIC_READ
                && EqualSid(
                    (&raw mut (*entry).SidStart).cast(),
                    group.as_ptr().cast_mut().cast(),
                ) != 0
        });
        unsafe { LocalFree(descriptor.cast()) };
        denies
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set_up(home: &Path, password: &str) {
        for (file, text) in FILES.iter().zip([password, "{}"]) {
            fs::create_dir_all(home.join(file).parent().unwrap()).unwrap();
            fs::write(home.join(file), text).unwrap();
        }
    }

    fn password(home: &Path) -> String {
        fs::read_to_string(home.join(FILES[0])).unwrap_or_default()
    }

    fn folders() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let root = tempfile::tempdir().unwrap();
        let (base, home) = (root.path().join("base"), root.path().join("home"));
        fs::create_dir_all(&base).unwrap();
        fs::create_dir_all(&home).unwrap();
        (root, base, home)
    }

    #[test]
    fn a_worker_uses_the_normal_folders_sandbox_once_that_one_is_set_up() {
        let (_root, base, home) = folders();
        set_up(&home, "the worker's own");

        share_if(&base, &home, |_| true);
        assert_eq!(password(&home), "the worker's own");

        set_up(&base, "the normal folder's");
        share_if(&base, &home, |_| true);
        share_if(&base, &home, |_| true);
        assert_eq!(password(&home), "the normal folder's");
        assert!(!home.join(".sandbox-secrets.before").exists());

        // What the worker's Codex saves there reaches the normal folder.
        fs::write(home.join(FILES[0]), "new").unwrap();
        assert_eq!(password(&base), "new");
    }

    #[test]
    fn a_folder_whose_rights_are_not_finished_is_never_shared() {
        let (_root, base, home) = folders();
        set_up(&base, "the normal folder's");
        share_if(&base, &home, |_| false);
        assert!(!home.join(SECRETS).exists());

        // Neither is one that was shared before.
        share_if(&base, &home, |_| true);
        assert!(is_link(&home.join(SECRETS)));
        share_if(&base, &home, |_| false);
        assert!(FOLDERS.iter().all(|folder| !home.join(folder).exists()));
        assert_eq!(password(&base), "the normal folder's");
    }

    #[test]
    fn a_worker_keeps_the_link_while_codex_asks_for_new_passwords() {
        let (_root, base, home) = folders();
        set_up(&base, "old");
        share_if(&base, &home, |_| true);
        fs::remove_file(base.join(FILES[0])).unwrap();

        share_if(&base, &home, |_| true);
        assert!(FOLDERS.iter().all(|folder| is_link(&home.join(folder))));
    }

    #[test]
    fn a_folder_that_cannot_be_linked_stays_whole() {
        let root = tempfile::tempdir().unwrap();
        let at = root.path().join("own");
        fs::create_dir_all(at.join("in")).unwrap();

        // No system takes this name.
        assert!(link_in_place_of(&root.path().join("no\0name"), &at).is_err());
        assert!(at.join("in").is_dir());
    }

    #[cfg(windows)]
    #[test]
    fn only_a_rule_for_this_group_on_the_folder_itself_counts() {
        // Two groups every Windows has, by their ids: Guests and Backup Operators.
        let sid = |last: [u8; 2]| vec![1, 2, 0, 0, 0, 0, 0, 5, 32, 0, 0, 0, last[0], last[1], 0, 0];
        let (guests, others) = (sid([34, 2]), sid([39, 2]));
        let (_root, base, home) = folders();
        let deny = |rights: &str| {
            let done = std::process::Command::new("icacls")
                .arg(&base)
                .args(["/deny", &format!("*S-1-5-32-546:{rights}")])
                .output()
                .unwrap();
            assert!(done.status.success());
        };

        assert!(!windows::keeps_out(&base, &guests));
        // Not for the files in it, then only against writing.
        deny("(R)");
        deny("(OI)(CI)(W)");
        assert!(!windows::keeps_out(&base, &guests));
        deny("(OI)(CI)(M)");
        assert!(windows::keeps_out(&base, &guests));
        assert!(!windows::keeps_out(&base, &others));
        // Through a link it is the folder's rule that is read.
        let at = home.join("link");
        link(&base, &at, Kind::Folder).unwrap();
        assert!(windows::keeps_out(&at, &guests));
        assert!(windows::group_sid("No such group 1714").is_none());
    }
}
