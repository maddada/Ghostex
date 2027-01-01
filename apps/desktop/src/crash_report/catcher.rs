//! The Mac app's crash catcher: Sentry's native library with Breakpad, built from the packages in
//! the vendored Ghostty tree (apps/desktop/scripts/build-crash-catcher.sh). It sees a bad memory
//! access or an abort in native code, keeps it on disk, and at the next start hands it over here as
//! a file native.rs reads. Nothing is sent.
//!
//! CDXC:CrashReports 2026-12-26 WHY: the whole Ghostty terminal used to be linked in and ran it at
//! its own start-up. That library is gone, so the app starts the same catcher itself, with the
//! folders and the file format of Ghostty's `src/crash/sentry.zig`: a crash of the version before
//! an update is still waiting in them, and native.rs reads one format.

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

unsafe extern "C" {
    fn sentry_options_new() -> *mut c_void;
    fn sentry_options_set_release(options: *mut c_void, release: *const c_char);
    fn sentry_options_set_database_path(options: *mut c_void, path: *const c_char);
    fn sentry_options_set_transport(options: *mut c_void, transport: *mut c_void);
    fn sentry_transport_new(
        send: unsafe extern "C" fn(envelope: *mut c_void, state: *mut c_void),
    ) -> *mut c_void;
    fn sentry_init(options: *mut c_void) -> c_int;
    fn sentry_envelope_serialize(envelope: *const c_void, size: *mut usize) -> *mut c_char;
    fn sentry_envelope_free(envelope: *mut c_void);
    fn sentry_free(memory: *mut c_void);
}

/// Where the crash files go.
static CRASHES: OnceLock<PathBuf> = OnceLock::new();

/// The release name a crash file carries.
const RELEASE: &CStr = match CStr::from_bytes_with_nul(
    concat!("ghostex@", env!("GHOSTEX_BUILD_MARKETING_VERSION"), "\0").as_bytes(),
) {
    Ok(release) => release,
    Err(_) => c"ghostex",
};

/// Starts catching. `database` is what the catcher keeps while the app runs, `crashes` the folder
/// it hands the crash files over in. Called once, on the main thread before the app starts any
/// other: the options read the environment.
pub(super) fn start(database: &Path, crashes: PathBuf) {
    use std::os::unix::ffi::OsStrExt as _;
    let Ok(database) = CString::new(database.as_os_str().as_bytes()) else {
        return;
    };
    if CRASHES.set(crashes).is_err() {
        return;
    }
    // SAFETY: the library copies the strings it is given, and takes the transport over.
    let options = unsafe {
        let options = sentry_options_new();
        if options.is_null() {
            return;
        }
        sentry_options_set_release(options, RELEASE.as_ptr());
        sentry_options_set_database_path(options, database.as_ptr());
        sentry_options_set_transport(options, sentry_transport_new(keep));
        options as usize
    };
    // Off the main thread: it reads and writes files, and hands over the crashes of earlier runs.
    let _ = std::thread::Builder::new()
        .name("sentry-init".into())
        .spawn(move || {
            // SAFETY: the options are this thread's now, and the library takes them over.
            if unsafe { sentry_init(options as *mut c_void) } != 0 {
                eprintln!("The crash catcher did not start");
            }
        });
}

/// What the library "sends": every envelope, crashes and the start of a run alike.
unsafe extern "C" fn keep(envelope: *mut c_void, _state: *mut c_void) {
    let mut size = 0;
    // SAFETY: the envelope is ours to read and free, and so is the text made of it.
    unsafe {
        let text = sentry_envelope_serialize(envelope, &mut size);
        if !text.is_null() {
            let bytes = std::slice::from_raw_parts(text.cast::<u8>(), size);
            if super::native::holds_event(bytes) {
                write(bytes);
            }
            sentry_free(text.cast());
        }
        sentry_envelope_free(envelope);
    }
}

fn write(bytes: &[u8]) {
    let Some(folder) = CRASHES.get() else {
        return;
    };
    let name = format!("{}.ghosttycrash", uuid::Uuid::new_v4());
    let written = std::fs::create_dir_all(folder)
        .and_then(|()| std::fs::File::create_new(folder.join(name)))
        .and_then(|mut file| file.write_all(bytes));
    if let Err(error) = written {
        eprintln!("A crash file could not be written: {error}");
    }
}
