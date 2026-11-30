//! The secret vault: AES-256-GCM sealing with a master key in the macOS Keychain (a 0600 key file
//! elsewhere, and on a test server), ported from Open Dot's `vault.ts`. Connectors seal their
//! sign-ins with it (the Composio tokens of each workspace), and Ghostex's own Copilot, Cursor,
//! Linear and Jira tokens get a sealed copy beside their plain files (crate::sealed_copy).
//! Plaintext only leaves this module to call a provider. Nothing here logs, and no error message
//! carries a secret.
//!
//! CDXC:Connectors 2026-10-15 WHY:
//! A Composio sign-in reaches the user's mail, chat and files, so it is sealed with a Keychain key instead of sitting in a plain 0600 file.

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::Aes256Gcm;
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use rand::Rng;

use crate::paths::GxserverPaths;

/// The Keychain item that holds the master key (service, account `master`).
const KEYCHAIN_SERVICE: &str = "ghostex-vault";
const KEYCHAIN_ACCOUNT: &str = "master";
const SECURITY_TOOL: &str = "/usr/bin/security";
/// `security` exits with errSecItemNotFound's code when the item does not exist yet.
const SECURITY_ITEM_NOT_FOUND_EXIT: i32 = 44;
/// How long one `security` call may take before the vault gives up on the Keychain for now.
const SECURITY_TIMEOUT: Duration = Duration::from_secs(10);
/// How long a failed key load is remembered, so a locked Keychain costs one `security` call, not
/// one per secret.
const FAILURE_REMEMBERED_FOR: Duration = Duration::from_secs(60);

#[derive(Clone, Copy)]
struct MasterKey {
    bytes: [u8; 32],
    backend: &'static str,
}

/// The master key per gxserver root, read once per process.
fn key_cache() -> &'static Mutex<HashMap<PathBuf, MasterKey>> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, MasterKey>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The last failed key load per gxserver root, and when it happened.
fn failure_cache() -> &'static Mutex<HashMap<PathBuf, (Instant, String)>> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, (Instant, String)>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Whether this gxserver keeps its vault key in a file even on macOS: a test server
/// (`GHOSTEX_OWNER_KEYS_STORE=file` with its own absolute `GHOSTEX_HOME`).
///
/// CDXC:Security 2026-11-29 WHY:
/// Test servers never touch the login Keychain (the owner-key store's rule, packages/owner-keys/src/store.rs), and the vault's one Keychain item ("ghostex-vault", "master") is shared by every gxserver of the user, so a test server would read and use the real server's master key. With the variable each test server makes its own 0600 `vault.key` in its own auth folder. A real install's gxserver has no GHOSTEX_HOME, so the variable alone never moves it off the Keychain.
fn uses_key_file_only() -> bool {
    cfg!(test) || ghostex_owner_keys::opted_in_to_file_store()
}

fn key_file(paths: &GxserverPaths) -> PathBuf {
    paths.auth_dir.join("vault.key")
}

/// Where the master key lives, for Settings: `"keychain"` or `"file"`.
pub(crate) fn vault_backend(paths: &GxserverPaths) -> &'static str {
    if let Some(key) = key_cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&paths.root_dir)
    {
        return key.backend;
    }
    // Not loaded yet: report where `master_key` will look first, without creating anything
    // (Settings polls this, and it must not spawn `security` every few seconds).
    if key_file(paths).is_file() || !cfg!(target_os = "macos") || uses_key_file_only() {
        "file"
    } else {
        "keychain"
    }
}

/// Encrypts any secret with the vault key: `<iv b64>.<tag b64>.<data b64>` (Open Dot's format).
pub(crate) fn seal(paths: &GxserverPaths, plain: &str) -> Result<String, String> {
    let key = master_key(paths)?;
    let cipher = Aes256Gcm::new_from_slice(&key.bytes)
        .map_err(|_| "The vault key is not valid.".to_string())?;
    let mut iv = [0u8; 12];
    rand::rng().fill_bytes(&mut iv);
    let nonce = aes_gcm::aead::Nonce::<Aes256Gcm>::try_from(&iv[..])
        .map_err(|_| "Couldn't seal the secret.".to_string())?;
    let mut sealed = cipher
        .encrypt(&nonce, plain.as_bytes())
        .map_err(|_| "Couldn't seal the secret.".to_string())?;
    // aes-gcm appends the 16-byte tag; Open Dot's format stores it as its own part.
    let tag = sealed.split_off(sealed.len() - 16);
    Ok(format!(
        "{}.{}.{}",
        BASE64.encode(iv),
        BASE64.encode(tag),
        BASE64.encode(sealed)
    ))
}

/// Why a sealed secret didn't open.
pub(crate) enum UnsealError {
    /// It never opens with this computer's vault key: it is damaged, or the vault key changed since
    /// it was sealed. Saving it again is the only fix; callers word that for their own secret.
    Unreadable,
    /// The vault key itself couldn't be loaded (a locked Keychain, for example), so the secret
    /// may still open later; the text says what to do.
    Vault(String),
}

pub(crate) fn unseal(paths: &GxserverPaths, sealed: &str) -> Result<String, UnsealError> {
    let mut parts = sealed.trim().split('.');
    let (Some(iv), Some(tag), Some(data), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(UnsealError::Unreadable);
    };
    let unreadable = |_| UnsealError::Unreadable;
    let iv = BASE64.decode(iv).map_err(unreadable)?;
    let tag = BASE64.decode(tag).map_err(unreadable)?;
    let mut data = BASE64.decode(data).map_err(unreadable)?;
    if iv.len() != 12 || tag.len() != 16 {
        return Err(UnsealError::Unreadable);
    }
    let key = master_key(paths).map_err(UnsealError::Vault)?;
    let cipher = Aes256Gcm::new_from_slice(&key.bytes).map_err(|_| UnsealError::Unreadable)?;
    let nonce = aes_gcm::aead::Nonce::<Aes256Gcm>::try_from(&iv[..])
        .map_err(|_| UnsealError::Unreadable)?;
    data.extend_from_slice(&tag);
    let plain = cipher
        .decrypt(&nonce, data.as_slice())
        .map_err(|_| UnsealError::Unreadable)?;
    String::from_utf8(plain).map_err(|_| UnsealError::Unreadable)
}

/// The cached master key, loading (and on first use creating) it.
///
/// CDXC:Connectors 2026-10-15 WHY:
/// An existing key file wins over the Keychain, and the Keychain key is only created when `security` reports the item missing (exit 44), never after another failure such as a locked keychain. Open Dot created a fresh key whenever the lookup failed, which silently orphans every secret sealed with the old key; mixing a file key and a Keychain key would do the same.
fn master_key(paths: &GxserverPaths) -> Result<MasterKey, String> {
    let mut cache = key_cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(key) = cache.get(&paths.root_dir) {
        return Ok(*key);
    }
    if let Some(message) = remembered_failure(paths) {
        return Err(message);
    }
    let file = key_file(paths);
    sweep_stale_key_temps_once(&file);
    let loaded = if file.is_file() {
        read_key_file(&file).map(|bytes| MasterKey {
            bytes,
            backend: "file",
        })
    } else if cfg!(target_os = "macos") && !uses_key_file_only() {
        keychain_master_key().and_then(|found| match found {
            Some(bytes) => Ok(MasterKey {
                bytes,
                backend: "keychain",
            }),
            None => create_key_file(&file).map(|bytes| MasterKey {
                bytes,
                backend: "file",
            }),
        })
    } else {
        create_key_file(&file).map(|bytes| MasterKey {
            bytes,
            backend: "file",
        })
    };
    match loaded {
        Ok(key) => {
            cache.insert(paths.root_dir.clone(), key);
            Ok(key)
        }
        Err(message) => {
            failure_cache()
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .insert(paths.root_dir.clone(), (Instant::now(), message.clone()));
            Err(message)
        }
    }
}

/// The message of a key load that failed less than [`FAILURE_REMEMBERED_FOR`] ago.
fn remembered_failure(paths: &GxserverPaths) -> Option<String> {
    let mut failures = failure_cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    match failures.get(&paths.root_dir) {
        Some((at, message)) if at.elapsed() < FAILURE_REMEMBERED_FOR => Some(message.clone()),
        Some(_) => {
            failures.remove(&paths.root_dir);
            None
        }
        None => None,
    }
}

/// The Keychain key: read it, or create it when it does not exist. `Ok(None)` means the Keychain
/// cannot store it here, so the caller uses a key file instead.
fn keychain_master_key() -> Result<Option<[u8; 32]>, String> {
    match keychain_find()? {
        KeychainLookup::Found(hex) => {
            return parse_hex_key(&hex)
                .map(Some)
                .ok_or_else(|| "The vault key in the Keychain is damaged.".to_string());
        }
        KeychainLookup::Missing => {}
    }
    let mut bytes = [0u8; 32];
    rand::rng().fill_bytes(&mut bytes);
    if !keychain_add(&hex_encode(&bytes)) {
        return Ok(None);
    }
    // Read it back so the key in use is the one the Keychain really holds.
    match keychain_find()? {
        KeychainLookup::Found(hex) => Ok(parse_hex_key(&hex)),
        KeychainLookup::Missing => Ok(None),
    }
}

enum KeychainLookup {
    Found(String),
    Missing,
}

fn keychain_find() -> Result<KeychainLookup, String> {
    let output = run_security(
        &[
            "find-generic-password",
            "-s",
            KEYCHAIN_SERVICE,
            "-a",
            KEYCHAIN_ACCOUNT,
            "-w",
        ],
        None,
    )?;
    if output.status.success() {
        return Ok(KeychainLookup::Found(
            String::from_utf8_lossy(&output.stdout).trim().to_string(),
        ));
    }
    if output.status.code() == Some(SECURITY_ITEM_NOT_FOUND_EXIT) {
        return Ok(KeychainLookup::Missing);
    }
    Err(format!(
        "Couldn't read the Ghostex vault key from the Keychain ({}). Unlock the Keychain and try again.",
        security_failure_detail(&output.status, &output.stderr)
    ))
}

/// Runs `security` with `stdin` (or none), ended after [`SECURITY_TIMEOUT`].
///
/// CDXC:Security 2026-11-29 WHY:
/// gxserver's start seals tokens, and a `security` that never answers (a Keychain waiting on a dialog nobody sees, a session that ended) would hold the vault's lock and every secret behind it forever. The call is ended after ten seconds and the failure remembered for a minute (`master_key`), so a locked Keychain costs one wait, not one per secret.
fn run_security(args: &[&str], stdin: Option<&str>) -> Result<std::process::Output, String> {
    use std::io::Read as _;
    let mut child = std::process::Command::new(SECURITY_TOOL)
        .args(args)
        .stdin(if stdin.is_some() {
            std::process::Stdio::piped()
        } else {
            std::process::Stdio::null()
        })
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|error| format!("Couldn't reach the Keychain: {error}"))?;
    if let Some(text) = stdin {
        let wrote = child
            .stdin
            .take()
            .map(|mut pipe| pipe.write_all(text.as_bytes()).is_ok())
            .unwrap_or(false);
        if !wrote {
            let _ = child.kill();
            let _ = child.wait();
            return Err("Couldn't reach the Keychain.".to_string());
        }
    }
    let deadline = Instant::now() + SECURITY_TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(20));
            }
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!(
                    "The Keychain didn't answer within {} seconds. Unlock the Keychain and try again.",
                    SECURITY_TIMEOUT.as_secs()
                ));
            }
            Err(error) => return Err(format!("Couldn't reach the Keychain: {error}")),
        }
    };
    // `security` prints a key or a line of error, far below a pipe's buffer, so reading after it
    // ended never blocks.
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    if let Some(mut pipe) = child.stdout.take() {
        let _ = pipe.read_to_end(&mut stdout);
    }
    if let Some(mut pipe) = child.stderr.take() {
        let _ = pipe.read_to_end(&mut stderr);
    }
    Ok(std::process::Output {
        status,
        stdout,
        stderr,
    })
}

/// CDXC:ServerDaemon 2026-10-25 WHY:
/// A gxserver started from an SSH login runs outside the user's GUI security session, where `security` fails without writing anything; the error read "Keychain ()" and said nothing about why. The exit status (or the signal that ended the tool) always goes in.
fn security_failure_detail(status: &std::process::ExitStatus, stderr: &[u8]) -> String {
    let ended = match status.code() {
        Some(code) => format!("security exited with status {code}"),
        None => {
            #[cfg(unix)]
            {
                use std::os::unix::process::ExitStatusExt as _;
                match status.signal() {
                    Some(signal) => format!("security was ended by signal {signal}"),
                    None => "security ended without an exit status".to_string(),
                }
            }
            #[cfg(not(unix))]
            {
                "security ended without an exit status".to_string()
            }
        }
    };
    let stderr = String::from_utf8_lossy(stderr);
    match stderr.trim() {
        "" => format!("{ended} and printed nothing"),
        message => format!("{ended}: {message}"),
    }
}

/// Adds the key through `security -i` so the hex key goes over stdin instead of the command line,
/// where any process listing could read it.
fn keychain_add(hex: &str) -> bool {
    let command =
        format!("add-generic-password -U -s {KEYCHAIN_SERVICE} -a {KEYCHAIN_ACCOUNT} -w {hex}\n");
    run_security(&["-i"], Some(&command)).is_ok_and(|output| output.status.success())
}

fn read_key_file(file: &Path) -> Result<[u8; 32], String> {
    let text = std::fs::read_to_string(file)
        .map_err(|error| format!("Couldn't read the vault key file: {error}"))?;
    parse_hex_key(text.trim()).ok_or_else(|| "The vault key file is damaged.".to_string())
}

/// Creates the key file whole: the key is written and synced to a temporary file first, then
/// linked into place, which fails when the file is already there (another thread or process made
/// it first), so nobody ever reads a half-written key and an existing key is never replaced. A
/// drive without hard links (FAT32 or exFAT, some VM shared folders) gets the key written straight
/// into a new file instead, which still never replaces one; that happens only when the temporary
/// file was written and the link itself failed, so a full disk is reported, not retried there.
fn create_key_file(file: &Path) -> Result<[u8; 32], String> {
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("Couldn't create the vault folder: {error}"))?;
    }
    let mut bytes = [0u8; 32];
    rand::rng().fill_bytes(&mut bytes);
    let hex = hex_encode(&bytes);
    let temp = file.with_extension(format!(
        "key.{}.{:016x}.tmp",
        std::process::id(),
        rand::random::<u64>()
    ));
    let created = match write_new_key_file(&temp, &hex) {
        Ok(()) => {
            let linked = std::fs::hard_link(&temp, file);
            let _ = std::fs::remove_file(&temp);
            match linked {
                Err(error) if error.kind() != std::io::ErrorKind::AlreadyExists => {
                    write_new_key_file(file, &hex)
                }
                result => result,
            }
        }
        Err(error) => {
            let _ = std::fs::remove_file(&temp);
            Err(error)
        }
    };
    match created {
        Ok(()) => Ok(bytes),
        // Another thread or process created it first: use theirs.
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => read_key_file(file),
        Err(error) => Err(format!("Couldn't create the vault key file: {error}")),
    }
}

/// Writes `hex` into a new 0600 file at `path` and syncs it; fails when `path` exists. A file whose
/// key couldn't be written (a full disk) is deleted again, so no empty or partial key is left to
/// read as damaged; one whose key was written but not synced is kept, since it holds the whole key.
fn write_new_key_file(path: &Path, hex: &str) -> std::io::Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut handle = options.open(path)?;
    crate::platform::owner_only::restrict_file(path);
    if let Err(error) = handle.write_all(hex.as_bytes()) {
        drop(handle);
        let _ = std::fs::remove_file(path);
        return Err(error);
    }
    handle.sync_all()
}

/// Runs [`sweep_stale_key_temps`] once per key file and process, on the first load of the key.
fn sweep_stale_key_temps_once(file: &Path) {
    static SWEPT: Mutex<std::collections::BTreeSet<PathBuf>> =
        Mutex::new(std::collections::BTreeSet::new());
    let first = SWEPT
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(file.to_path_buf());
    if first {
        sweep_stale_key_temps(file);
    }
}

/// Deletes `vault.key.<pid>.<16 hex digits>.tmp` files older than ten minutes: a crash between
/// writing and linking leaves one (possibly a second link to the live key), and a younger one may
/// be another process's key in the making. Other names (`vault.key.tmp` among them) are left
/// alone.
fn sweep_stale_key_temps(file: &Path) {
    const STALE: Duration = Duration::from_secs(600);
    let (Some(parent), Some(name)) = (file.parent(), file.file_name().and_then(|n| n.to_str()))
    else {
        return;
    };
    let is_key_temp = |entry_name: &str| {
        let Some(middle) = entry_name
            .strip_prefix(name)
            .and_then(|rest| rest.strip_prefix('.'))
            .and_then(|rest| rest.strip_suffix(".tmp"))
        else {
            return false;
        };
        let Some((pid, random)) = middle.split_once('.') else {
            return false;
        };
        !pid.is_empty()
            && pid.bytes().all(|byte| byte.is_ascii_digit())
            && random.len() == 16
            && random.bytes().all(|byte| byte.is_ascii_hexdigit())
    };
    let Ok(entries) = std::fs::read_dir(parent) else {
        return;
    };
    for entry in entries.flatten() {
        let entry_name = entry.file_name();
        let Some(entry_name) = entry_name.to_str() else {
            continue;
        };
        if !is_key_temp(entry_name) {
            continue;
        }
        let stale = entry
            .metadata()
            .and_then(|metadata| metadata.modified())
            .ok()
            .and_then(|modified| modified.elapsed().ok())
            .is_some_and(|age| age >= STALE);
        if stale {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

fn hex_encode(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn parse_hex_key(hex: &str) -> Option<[u8; 32]> {
    if hex.len() != 64 || !hex.is_ascii() {
        return None;
    }
    let mut bytes = [0u8; 32];
    for (index, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&hex[index * 2..index * 2 + 2], 16).ok()?;
    }
    Some(bytes)
}

#[cfg(all(test, unix))]
mod security_failure_detail_tests {
    use super::security_failure_detail;
    use std::os::unix::process::ExitStatusExt as _;
    use std::process::ExitStatus;

    #[test]
    fn a_silent_failure_still_names_its_exit_status() {
        assert_eq!(
            security_failure_detail(&ExitStatus::from_raw(51 << 8), b""),
            "security exited with status 51 and printed nothing"
        );
    }

    #[test]
    fn the_tool_output_follows_the_status() {
        assert_eq!(
            security_failure_detail(
                &ExitStatus::from_raw(36 << 8),
                b"security: SecKeychainSearchCopyNext: User interaction is not allowed.\n"
            ),
            "security exited with status 36: security: SecKeychainSearchCopyNext: User interaction is not allowed."
        );
    }

    #[test]
    fn a_signal_is_named() {
        assert_eq!(
            security_failure_detail(&ExitStatus::from_raw(9), b""),
            "security was ended by signal 9 and printed nothing"
        );
    }
}
