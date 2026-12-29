//! Runs one shell command as root on macOS after the standard administrator password dialog,
//! asked for by gxserver itself so the dialog names Ghostex.
//!
//! CDXC:HelperNames 2026-11-21 WHY: the administrator dialog names the process that asks. Turning
//! on Remote Login ran `/usr/bin/osascript -e 'do shell script … with administrator privileges'`,
//! so the dialog read "osascript wants to make changes" and people could not tell the request came
//! from Ghostex. gxserver now asks Authorization Services itself: the dialog names gxserver's
//! bundle, "Ghostex Server", and shows Ghostex's own sentence. The command then runs as root
//! through `AuthorizationExecuteWithPrivileges`, deprecated but still exported (macOS 27). It is
//! looked up at run time, and a macOS without it gets `DetailedRun::Unavailable` so the
//! caller can fall back to osascript with the same sentence as its prompt. The command's shell
//! prints its own pid first (the tool runs in the pid of gxserver's child, so it is reaped by that
//! pid, never with a wait that could take another child) and a per-call random marker after the
//! command exits; the marker decides success while bounded stdout/stderr is captured for server
//! logs on failure. The same approach is in the desktop's Keep Awake installer
//! (apps/desktop/native/macos/GpuiLidSleepHelperClient.m).

use std::ffi::{c_char, c_void, CString};
use std::fs::File;
use std::io::Read;
use std::os::fd::FromRawFd;

/// How an administrator run ended.
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AdministratorRun {
    /// The command ran as root and exited 0.
    Succeeded,
    /// The person closed the dialog.
    Cancelled,
    /// Authorization was refused, or the command ran and failed.
    Failed,
    /// This macOS can't run it this way; the caller falls back to osascript.
    Unavailable,
}

/// Outcome of running a shell command as administrator on macOS, using Authorization Services
/// first and falling back to `/usr/bin/osascript` only when Authorization Services is unavailable.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum AdministratorFallbackOutcome {
    Succeeded,
    Cancelled,
    /// Authorization Services was available but refused or the command failed; carries any
    /// captured failure detail (exit status / failing step / stderr) for logging.
    FailedDirect(Option<String>),
    LaunchFailed(String),
    FallbackFailed(String),
}

/// Runs `command` as administrator on macOS via Authorization Services, falling back to
/// `/usr/bin/osascript` only when Authorization Services is unavailable.
///
/// Commands MUST exit cleanly without leaving background children holding stdout or stderr open,
/// because the administrator pipe is read to EOF before returning.
pub(crate) fn run_as_administrator_or_osascript(
    command: &str,
    prompt: &str,
) -> AdministratorFallbackOutcome {
    if crate::config::is_test_server() {
        return AdministratorFallbackOutcome::FailedDirect(Some(
            "A test server never asks for a password.".to_string(),
        ));
    }
    match run_as_administrator_detailed(command, prompt, true) {
        DetailedRun::Succeeded => return AdministratorFallbackOutcome::Succeeded,
        DetailedRun::Cancelled => return AdministratorFallbackOutcome::Cancelled,
        DetailedRun::Failed(detail) => {
            if let Some(ref text) = detail {
                eprintln!("[gxserver] macOS administrator step failed: {text}");
            } else {
                eprintln!("[gxserver] macOS administrator step failed (no command output)");
            }
            return AdministratorFallbackOutcome::FailedDirect(detail);
        }
        DetailedRun::Unavailable => {}
    }
    let escaped_command = command.replace('\\', "\\\\").replace('"', "\\\"");
    let escaped_prompt = prompt.replace('\\', "\\\\").replace('"', "\\\"");
    let output = std::process::Command::new("/usr/bin/osascript")
        .arg("-e")
        .arg(format!(
            "do shell script \"{escaped_command}\" with prompt \"{escaped_prompt}\" with administrator privileges"
        ))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .output();
    let output = match output {
        Ok(output) => output,
        Err(error) => {
            eprintln!("[gxserver] osascript administrator fallback failed to start: {error}");
            return AdministratorFallbackOutcome::LaunchFailed(error.to_string());
        }
    };
    if output.status.success() {
        return AdministratorFallbackOutcome::Succeeded;
    }
    let combined: String = String::from_utf8_lossy(&output.stdout)
        .chars()
        .chain(String::from_utf8_lossy(&output.stderr).chars())
        .take(4096)
        .collect();
    let normalized = combined.to_ascii_lowercase();
    // osascript reports a dismissed prompt as AppleScript error -128 ("User canceled.").
    if normalized.contains("user canceled")
        || normalized.contains("user cancelled")
        || normalized.contains("(-128)")
    {
        return AdministratorFallbackOutcome::Cancelled;
    }
    let trimmed = combined.trim().trim_end_matches('.');
    let detail = if trimmed.is_empty() {
        format!("exit code {}", output.status.code().unwrap_or(-1))
    } else {
        trimmed.to_string()
    };
    eprintln!("[gxserver] osascript administrator step failed: {detail}");
    AdministratorFallbackOutcome::FallbackFailed(detail)
}

/// Cap on captured stdout+stderr from the administrator pipe (excess is drained so the child
/// never hits SIGPIPE).
const MAX_PIPE_CAPTURE_BYTES: usize = 16 * 1024;
const MAX_LOG_DETAIL_CHARS: usize = 2048;

enum DetailedRun {
    Succeeded,
    Cancelled,
    Failed(Option<String>),
    Unavailable,
}

type OsStatus = i32;
type AuthorizationRef = *mut c_void;
type AuthorizationFlags = u32;

const ERR_AUTHORIZATION_SUCCESS: OsStatus = 0;
const ERR_AUTHORIZATION_CANCELED: OsStatus = -60006;
const FLAG_DEFAULTS: AuthorizationFlags = 0;
const FLAG_INTERACTION_ALLOWED: AuthorizationFlags = 1 << 0;
const FLAG_EXTEND_RIGHTS: AuthorizationFlags = 1 << 1;
const FLAG_DESTROY_RIGHTS: AuthorizationFlags = 1 << 3;
const FLAG_PRE_AUTHORIZE: AuthorizationFlags = 1 << 4;
const RIGHT_EXECUTE: &[u8] = b"system.privilege.admin\0";
const ENVIRONMENT_PROMPT: &[u8] = b"prompt\0";

#[repr(C)]
struct AuthorizationItem {
    name: *const c_char,
    value_length: usize,
    value: *mut c_void,
    flags: u32,
}

#[repr(C)]
struct AuthorizationItemSet {
    count: u32,
    items: *mut AuthorizationItem,
}

#[link(name = "Security", kind = "framework")]
unsafe extern "C" {
    fn AuthorizationCreate(
        rights: *const AuthorizationItemSet,
        environment: *const AuthorizationItemSet,
        flags: AuthorizationFlags,
        authorization: *mut AuthorizationRef,
    ) -> OsStatus;
    fn AuthorizationCopyRights(
        authorization: AuthorizationRef,
        rights: *const AuthorizationItemSet,
        environment: *const AuthorizationItemSet,
        flags: AuthorizationFlags,
        authorized_rights: *mut *mut AuthorizationItemSet,
    ) -> OsStatus;
    fn AuthorizationFree(authorization: AuthorizationRef, flags: AuthorizationFlags) -> OsStatus;
}

type AuthorizationExecuteWithPrivileges = unsafe extern "C" fn(
    AuthorizationRef,
    *const c_char,
    AuthorizationFlags,
    *const *mut c_char,
    *mut *mut libc::FILE,
) -> OsStatus;

fn execute_with_privileges() -> Option<AuthorizationExecuteWithPrivileges> {
    let name = b"AuthorizationExecuteWithPrivileges\0";
    // SAFETY: dlsym with RTLD_DEFAULT and a NUL-terminated name; a non-null result is that
    // function, whose signature is declared in Security/Authorization.h.
    let symbol = unsafe { libc::dlsym(libc::RTLD_DEFAULT, name.as_ptr().cast()) };
    (!symbol.is_null()).then(|| {
        // SAFETY: see above.
        unsafe { std::mem::transmute::<*mut c_void, AuthorizationExecuteWithPrivileges>(symbol) }
    })
}

/// Frees an authorization and destroys the rights it holds.
struct Authorization(AuthorizationRef);

impl Drop for Authorization {
    fn drop(&mut self) {
        // SAFETY: the reference came from AuthorizationCreate and is freed once.
        unsafe { AuthorizationFree(self.0, FLAG_DESTROY_RIGHTS) };
    }
}

/// Asks for an administrator's password with `prompt` (`interactive`), then runs `command` with
/// `/bin/sh -c` as root. Without `interactive` it only checks whether the right is already held,
/// which never shows a dialog (the tests use that). Commands must not leave background children
/// holding stdout or stderr open because the pipe is read to EOF.
#[cfg_attr(not(test), allow(dead_code))]
#[cfg(test)]
pub(crate) fn run_as_administrator(
    command: &str,
    prompt: &str,
    interactive: bool,
) -> AdministratorRun {
    match run_as_administrator_detailed(command, prompt, interactive) {
        DetailedRun::Succeeded => AdministratorRun::Succeeded,
        DetailedRun::Cancelled => AdministratorRun::Cancelled,
        DetailedRun::Failed(_) => AdministratorRun::Failed,
        DetailedRun::Unavailable => AdministratorRun::Unavailable,
    }
}

fn run_as_administrator_detailed(command: &str, prompt: &str, interactive: bool) -> DetailedRun {
    let Some(execute) = execute_with_privileges() else {
        return DetailedRun::Unavailable;
    };
    let nonce = uuid::Uuid::new_v4().simple().to_string();
    let done_marker = format!("ghostex-admin-done-{nonce}");
    let fail_prefix = format!("ghostex-admin-exit-{nonce}=");
    let (Ok(prompt), Ok(wrapped)) = (
        CString::new(prompt),
        CString::new(wrapped_command(command, &done_marker, &fail_prefix)),
    ) else {
        return DetailedRun::Failed(Some(
            "administrator command or prompt contained a NUL byte".to_string(),
        ));
    };
    let mut reference: AuthorizationRef = std::ptr::null_mut();
    // SAFETY: null rights and environment are allowed; `reference` receives the new authorization.
    let status = unsafe {
        AuthorizationCreate(
            std::ptr::null(),
            std::ptr::null(),
            FLAG_DEFAULTS,
            &mut reference,
        )
    };
    if status != ERR_AUTHORIZATION_SUCCESS || reference.is_null() {
        return DetailedRun::Unavailable;
    }
    let authorization = Authorization(reference);

    let mut right = AuthorizationItem {
        name: RIGHT_EXECUTE.as_ptr().cast(),
        value_length: 0,
        value: std::ptr::null_mut(),
        flags: 0,
    };
    let rights = AuthorizationItemSet {
        count: 1,
        items: &mut right,
    };
    let mut prompt_item = AuthorizationItem {
        name: ENVIRONMENT_PROMPT.as_ptr().cast(),
        value_length: prompt.as_bytes().len(),
        value: prompt.as_ptr() as *mut c_void,
        flags: 0,
    };
    let environment = AuthorizationItemSet {
        count: 1,
        items: &mut prompt_item,
    };
    let flags = FLAG_EXTEND_RIGHTS
        | FLAG_PRE_AUTHORIZE
        | if interactive {
            FLAG_INTERACTION_ALLOWED
        } else {
            0
        };
    // SAFETY: every pointer refers to a value that outlives the call.
    let status = unsafe {
        AuthorizationCopyRights(
            authorization.0,
            &rights,
            &environment,
            flags,
            std::ptr::null_mut(),
        )
    };
    match status {
        ERR_AUTHORIZATION_SUCCESS => {}
        ERR_AUTHORIZATION_CANCELED => return DetailedRun::Cancelled,
        other => {
            return DetailedRun::Failed(Some(format!("AuthorizationCopyRights returned {other}")));
        }
    }

    let tool = c"/bin/sh";
    let dash_c = c"-c";
    let arguments: [*mut c_char; 3] = [
        dash_c.as_ptr() as *mut c_char,
        wrapped.as_ptr() as *mut c_char,
        std::ptr::null_mut(),
    ];
    let mut pipe: *mut libc::FILE = std::ptr::null_mut();
    // SAFETY: the tool path and arguments are NUL-terminated and the argument list ends in null.
    let status = unsafe {
        execute(
            authorization.0,
            tool.as_ptr(),
            FLAG_DEFAULTS,
            arguments.as_ptr(),
            &mut pipe,
        )
    };
    drop(authorization);
    if status != ERR_AUTHORIZATION_SUCCESS || pipe.is_null() {
        if !pipe.is_null() {
            // SAFETY: a FILE the call returned, closed once.
            unsafe { libc::fclose(pipe) };
        }
        return DetailedRun::Failed(Some(format!(
            "AuthorizationExecuteWithPrivileges returned {status}"
        )));
    }
    // SAFETY: `pipe` is a valid FILE; its descriptor is duplicated before the FILE is closed, and
    // the File owns the duplicate. Read bounded output while draining any remainder so the child
    // never blocks on a full pipe.
    let mut bytes = Vec::new();
    unsafe {
        let duplicate = libc::dup(libc::fileno(pipe));
        libc::fclose(pipe);
        if duplicate >= 0 {
            let mut file = File::from_raw_fd(duplicate);
            bytes = read_bounded_draining(&mut file, MAX_PIPE_CAPTURE_BYTES);
        }
    }
    let output = String::from_utf8_lossy(&bytes);
    let parsed = read_output(&output, &done_marker, &fail_prefix);
    if let Some(pid) = parsed.pid {
        let mut wait_status = 0;
        // SAFETY: waits for this process's own child, the pid its shell printed.
        while unsafe { libc::waitpid(pid, &mut wait_status, 0) } == -1
            && std::io::Error::last_os_error().raw_os_error() == Some(libc::EINTR)
        {}
    }
    if parsed.done {
        DetailedRun::Succeeded
    } else {
        DetailedRun::Failed(parsed.format_failure())
    }
}

fn read_bounded_draining(reader: &mut impl Read, cap: usize) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut chunk = [0u8; 2048];
    loop {
        match reader.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                if bytes.len() < cap {
                    let take = (cap - bytes.len()).min(n);
                    bytes.extend_from_slice(&chunk[..take]);
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
    bytes
}

/// The command as the root shell runs it: its pid first, then the command with combined stdout and
/// stderr preserved on the pipe for failure logs, then a blank line and a per-call random
/// completion or exit marker (so output without a trailing newline cannot merge into the marker).
/// Callers must not leave background children holding stdout/stderr open.
fn wrapped_command(command: &str, done_marker: &str, fail_prefix: &str) -> String {
    format!(
        "echo $$; ( {command} ) </dev/null 2>&1; __gx_rc=$?; \
         echo; if [ \"$__gx_rc\" -eq 0 ]; then echo {done_marker}; else echo {fail_prefix}$__gx_rc; fi"
    )
}

#[derive(Debug, PartialEq, Eq)]
struct ParsedOutput {
    pid: Option<libc::pid_t>,
    done: bool,
    exit_code: Option<i32>,
    detail: Option<String>,
}

impl ParsedOutput {
    fn format_failure(&self) -> Option<String> {
        match (self.exit_code, self.detail.as_deref()) {
            (Some(code), Some(detail)) => Some(format!("exit {code}: {detail}")),
            (Some(code), None) => Some(format!("exit {code}")),
            (None, Some(detail)) => Some(detail.to_string()),
            (None, None) => None,
        }
    }
}

/// Parses the pid, completion/failure marker, and any diagnostic lines printed by the root shell.
fn read_output(output: &str, done_marker: &str, fail_prefix: &str) -> ParsedOutput {
    let lines: Vec<&str> = output.lines().collect();
    let pid = lines
        .first()
        .and_then(|line| line.trim().parse::<libc::pid_t>().ok())
        .filter(|pid| *pid > 0);
    let body_start = usize::from(pid.is_some());
    let mut last_idx = lines.len();
    while last_idx > body_start && lines[last_idx - 1].trim().is_empty() {
        last_idx -= 1;
    }
    let mut done = false;
    let mut exit_code = None;
    let mut body_end = last_idx;
    if last_idx > body_start {
        let trailer = lines[last_idx - 1].trim();
        if trailer == done_marker {
            done = true;
            body_end = last_idx - 1;
        } else if let Some(code_str) = trailer.strip_prefix(fail_prefix) {
            exit_code = code_str.trim().parse::<i32>().ok();
            body_end = last_idx - 1;
        }
    }
    let detail_raw = lines[body_start..body_end]
        .iter()
        .map(|line| line.trim_end())
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" | ");
    let detail = if detail_raw.is_empty() {
        None
    } else {
        Some(detail_raw.chars().take(MAX_LOG_DETAIL_CHARS).collect())
    };
    ParsedOutput {
        pid,
        done,
        exit_code,
        detail,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    #[test]
    fn the_wrapped_command_prints_its_pid_captures_failure_detail_and_marks_only_success() {
        let done_marker = "ghostex-admin-done-testtoken";
        let fail_prefix = "ghostex-admin-exit-testtoken=";

        let ok_child = Command::new("/bin/sh")
            .args(["-c", &wrapped_command("true", done_marker, fail_prefix)])
            .output()
            .expect("sh runs");
        let ok_parsed = read_output(
            &String::from_utf8_lossy(&ok_child.stdout),
            done_marker,
            fail_prefix,
        );
        assert!(ok_parsed.pid.is_some(), "{ok_parsed:?}");
        assert!(ok_parsed.done, "{ok_parsed:?}");

        let fail_child = Command::new("/bin/sh")
            .args([
                "-c",
                &wrapped_command(
                    "echo 'ghostex-mic-step-failed: reload-coreaudio (exit 1)' >&2; exit 3",
                    done_marker,
                    fail_prefix,
                ),
            ])
            .output()
            .expect("sh runs");
        let fail_parsed = read_output(
            &String::from_utf8_lossy(&fail_child.stdout),
            done_marker,
            fail_prefix,
        );
        assert!(fail_parsed.pid.is_some(), "{fail_parsed:?}");
        assert!(!fail_parsed.done, "{fail_parsed:?}");
        assert_eq!(fail_parsed.exit_code, Some(3));
        assert!(
            fail_parsed
                .detail
                .as_deref()
                .is_some_and(|d| d.contains("reload-coreaudio")),
            "{fail_parsed:?}"
        );

        // Printing a fake marker on stdout before failing cannot spoof success.
        let spoof_child = Command::new("/bin/sh")
            .args([
                "-c",
                &wrapped_command(
                    &format!("echo {done_marker}; exit 1"),
                    done_marker,
                    fail_prefix,
                ),
            ])
            .output()
            .expect("sh runs");
        let spoof_parsed = read_output(
            &String::from_utf8_lossy(&spoof_child.stdout),
            done_marker,
            fail_prefix,
        );
        assert!(!spoof_parsed.done, "{spoof_parsed:?}");
        assert_eq!(spoof_parsed.exit_code, Some(1));
    }

    #[test]
    fn output_without_a_pid_or_marker_is_a_failure() {
        let done_marker = "ghostex-admin-done-abc";
        let fail_prefix = "ghostex-admin-exit-abc=";
        assert_eq!(
            read_output("", done_marker, fail_prefix),
            ParsedOutput {
                pid: None,
                done: false,
                exit_code: None,
                detail: None,
            }
        );
        assert_eq!(read_output("abc\n", done_marker, fail_prefix).pid, None);
        assert!(!read_output("42\n", done_marker, fail_prefix).done);
        let ok = read_output(&format!("42\n{done_marker}\n"), done_marker, fail_prefix);
        assert_eq!(ok.pid, Some(42));
        assert!(ok.done);
    }

    #[test]
    fn wrapped_command_handles_output_without_trailing_newline() {
        let done_marker = "ghostex-admin-done-partial";
        let fail_prefix = "ghostex-admin-exit-partial=";

        let ok_child = Command::new("/bin/sh")
            .args([
                "-c",
                &wrapped_command("printf partial", done_marker, fail_prefix),
            ])
            .output()
            .expect("sh runs");
        let ok_parsed = read_output(
            &String::from_utf8_lossy(&ok_child.stdout),
            done_marker,
            fail_prefix,
        );
        assert!(ok_parsed.done, "{ok_parsed:?}");

        let fail_child = Command::new("/bin/sh")
            .args([
                "-c",
                &wrapped_command("printf partial; exit 3", done_marker, fail_prefix),
            ])
            .output()
            .expect("sh runs");
        let fail_parsed = read_output(
            &String::from_utf8_lossy(&fail_child.stdout),
            done_marker,
            fail_prefix,
        );
        assert!(!fail_parsed.done, "{fail_parsed:?}");
        assert_eq!(fail_parsed.exit_code, Some(3), "{fail_parsed:?}");
        assert_eq!(fail_parsed.detail.as_deref(), Some("partial"));
    }

    #[test]
    fn read_bounded_draining_retries_after_eintr() {
        struct InterruptedReader<'a> {
            chunks: &'a [std::io::Result<&'a [u8]>],
            idx: usize,
        }
        impl Read for InterruptedReader<'_> {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                if self.idx >= self.chunks.len() {
                    return Ok(0);
                }
                let item = &self.chunks[self.idx];
                self.idx += 1;
                match item {
                    Ok(slice) => {
                        let n = slice.len().min(buf.len());
                        buf[..n].copy_from_slice(&slice[..n]);
                        Ok(n)
                    }
                    Err(e) => Err(std::io::Error::new(e.kind(), "interrupted")),
                }
            }
        }
        let chunks = [
            Ok(b"42\n".as_slice()),
            Err(std::io::Error::from(std::io::ErrorKind::Interrupted)),
            Ok(b"ghostex-admin-done-tok\n".as_slice()),
        ];
        let mut reader = InterruptedReader {
            chunks: &chunks,
            idx: 0,
        };
        let bytes = read_bounded_draining(&mut reader, 1024);
        let parsed = read_output(
            &String::from_utf8_lossy(&bytes),
            "ghostex-admin-done-tok",
            "ghostex-admin-exit-tok=",
        );
        assert_eq!(parsed.pid, Some(42));
        assert!(
            parsed.done,
            "EINTR must be retried instead of truncating pipe"
        );
    }

    #[test]
    fn this_macos_still_exports_the_administrator_run() {
        assert!(execute_with_privileges().is_some());
    }

    /// Without interaction the right is only checked, so no dialog opens: a test process holds no
    /// administrator right, which is refused (or a CI runner already holding it runs `true`).
    #[test]
    fn a_check_without_interaction_never_opens_the_dialog() {
        let run = run_as_administrator("true", "Ghostex test", false);
        assert!(
            matches!(run, AdministratorRun::Failed | AdministratorRun::Succeeded),
            "{run:?}"
        );
    }
}
