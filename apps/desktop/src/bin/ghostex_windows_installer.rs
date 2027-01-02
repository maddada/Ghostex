#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

#[path = "../windows_installer_payload.rs"]
mod windows_installer_payload;
#[path = "../windows_installer_processes.rs"]
mod windows_installer_processes;

use std::{
    env,
    ffi::{OsStr, OsString},
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    process::{Command, ExitCode},
    time::Duration,
};

use windows_installer_payload::{
    LENGTH_LEN as BUNDLED_SETUP_LENGTH_LEN, MAGIC as BUNDLED_SETUP_MAGIC, VELOPACK_BUNDLE_SIGNATURE,
};
const BUNDLED_SETUP_SEARCH_LEN: u64 = 1024 * 1024;
/// Velopack's bundle header sits in Setup.exe's data section, a few MB in (about 2.3 MB in 12.10.1).
const VELOPACK_HEADER_SEARCH_LEN: u64 = 64 * 1024 * 1024;
const INSTALL_ROOT_NAME: &str = "Ghostex";
const INSTALLED_LAUNCHER_NAME: &str = "Ghostex.exe";
const INSTALLER_VERSION: &str = env!("GHOSTEX_BUILD_MARKETING_VERSION");
const SETUP_PARENT_DIR_NAME: &str = "Setup";
const SETUP_FILE_STEM: &str = "Ghostex-Setup";
const MAX_SETUP_FILE_ATTEMPTS: usize = 16;
/// What Velopack itself puts in the install folder; everything else there is the user's (Data, State, Logs, Cache, Runtime).
const VELOPACK_OWNED_ENTRIES: [&str; 4] = ["current", "packages", "Update.exe", "Ghostex.exe"];
const INSTALL_FAILED_TITLE: &str = "Ghostex was not installed";
const UPDATE_FAILED_TITLE: &str = "Ghostex was not updated";

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(failure) => {
            show_error(&failure.message());
            // After the window closes, so Ghostex isn't back in the folder while the person closes what holds it.
            if let Some(mut ghostex) = failure.reopen {
                let _ = ghostex.spawn();
            }
            ExitCode::FAILURE
        }
    }
}

/// A failure shown as a card: a short title, then what happened and what to do.
struct SetupFailure {
    title: &'static str,
    body: String,
    /// The earlier Ghostex, to open again once the card is closed.
    reopen: Option<Command>,
}

impl SetupFailure {
    fn install(body: impl Into<String>) -> Self {
        Self {
            title: INSTALL_FAILED_TITLE,
            body: body.into(),
            reopen: None,
        }
    }

    fn message(&self) -> String {
        format!("{}\n\n{}", self.title, self.body)
    }
}

impl From<String> for SetupFailure {
    fn from(body: String) -> Self {
        Self::install(body)
    }
}

/// CDXC:PlatformSupport 2026-12-05 WHY:
/// Velopack's Setup.exe never updates a folder that already has files in it: it stops every program running from `%LOCALAPPDATA%\Ghostex`, renames the whole folder, installs fresh and then deletes the renamed folder. Ghostex keeps its Data, State and Logs in that folder, so a website download run over an existing install deleted them, and any other program with a file or folder open inside it (a shell, an Explorer window, an antivirus scan) made the rename fail with "exited with code 1" (5 Dec, 12.10.1). So Setup only ever runs into an empty folder: an existing release install updates in place through its own Update.exe (the in-app update's path, which replaces only `current`), and anything else there (a developer build, files left behind) moves aside for the install and its user folders move back. Setup and Update.exe log into one file whose path the error names.
/// SEE-ALSO: tooling/release-gpui/windows.ps1 (bundling), src/windows_updater.rs (in-app updates), packages/paths/src/lib.rs (the per-user Data/State/Logs folders).
fn run() -> Result<(), SetupFailure> {
    let original_args: Vec<OsString> = env::args_os().skip(1).collect();
    let install_root = requested_install_root(&original_args)?;
    let explicitly_silent = original_args
        .iter()
        .any(|argument| argument == OsStr::new("--silent") || argument == OsStr::new("-s"));
    let log = SetupLog::new(&original_args);

    let extracted_setup = extract_bundled_setup()?;
    if !directory_has_entries(&install_root) {
        log.line(&format!(
            "Installing {INSTALLER_VERSION} into {}",
            install_root.display()
        ));
        return run_setup(&extracted_setup, &original_args, false, &log)
            .map_err(|error| error.into_failure(INSTALL_FAILED_TITLE, &install_root, &log));
    }
    if is_velopack_install(&install_root) {
        log.line(&format!(
            "Updating the install in {} to {INSTALLER_VERSION}",
            install_root.display()
        ));
        return update_existing_install(
            &extracted_setup,
            &install_root,
            &original_args,
            explicitly_silent,
            &log,
        );
    }
    let _tray_paused = pause_tray_helper(&install_root, &log);
    log.line(&format!(
        "{} has files but no release install; installing {INSTALLER_VERSION} beside them",
        install_root.display()
    ));
    install_over_other_files(
        &extracted_setup,
        &install_root,
        &original_args,
        explicitly_silent,
        &log,
    )
}

/// Stops the tray helper running from the install's app folder and holds gxserver off starting it
/// again until Setup is done: a program running from the folder is what makes Update.exe and Setup
/// fail (CDXC:Tray 2026-12-06 in packages/paths/src/windows_tray_pause.rs).
fn pause_tray_helper(
    install_root: &Path,
    log: &SetupLog,
) -> ghostex_paths::windows_tray_pause::PauseGuard {
    let (guard, paused, stopped) = ghostex_paths::windows_tray_pause::PauseGuard::pause_and_stop(
        &install_root.join("current"),
    );
    if let Err(error) = paused {
        log.line(&format!("Pausing the tray icon failed: {error}"));
    }
    for pid in stopped {
        log.line(&format!("Stopped the tray icon ({pid})"));
    }
    guard
}

/// A release install: Velopack's Update.exe beside the app folder and the app's manifest inside it.
fn is_velopack_install(install_root: &Path) -> bool {
    install_root.join("Update.exe").is_file() && install_root.join("current/sq.version").is_file()
}

/// Runs Velopack's Setup.exe into an empty install folder, logging into the setup log.
fn run_setup(
    setup: &TemporarySetup,
    original_args: &[OsString],
    force_silent: bool,
    log: &SetupLog,
) -> Result<(), ChildFailure> {
    let mut setup_args = original_args.to_vec();
    let already_silent = original_args
        .iter()
        .any(|argument| argument == OsStr::new("--silent") || argument == OsStr::new("-s"));
    if force_silent && !already_silent {
        setup_args.insert(0, OsString::from("--silent"));
    }
    if !log.requested_by_user {
        setup_args.insert(0, log.path.clone().into_os_string());
        setup_args.insert(0, OsString::from("--log"));
    }
    run_child(
        "setup",
        Command::new(setup.path()).args(&setup_args),
        log,
        None,
    )
}

/// Applies the package inside Setup.exe with the installed Update.exe, which replaces only `current` and keeps the user's folders.
fn update_existing_install(
    setup: &TemporarySetup,
    install_root: &Path,
    original_args: &[OsString],
    explicitly_silent: bool,
    log: &SetupLog,
) -> Result<(), SetupFailure> {
    let fail = |body: String| SetupFailure {
        title: UPDATE_FAILED_TITLE,
        body,
        reopen: None,
    };
    // Update.exe stops what runs from the install folder, but not an ssh tunnel that works in `current`.
    let app_folder = install_root.join("current");
    let paused = || {
        fail("Setup couldn’t verify that your terminals and agents would stay open. Try Setup again later.".to_string())
    };
    let session_guard = ghostex_paths::windows_running_programs::prepare_update(&app_folder)
        .map_err(|error| {
            log.line(&format!("Update paused: {error}"));
            paused()
        })?;
    let packages = install_root.join("packages");
    fs::create_dir_all(&packages).map_err(|error| {
        fail(format!(
            "The update could not be saved in {}: {error}. Check that the drive is writable, then run Setup again.",
            packages.display()
        ))
    })?;
    let package_name = format!("{INSTALL_ROOT_NAME}-{INSTALLER_VERSION}-full.nupkg");
    let package = packages.join(&package_name);
    copy_velopack_package(setup.path(), &package).map_err(|error| {
        fail(format!(
            "The update could not be saved in {}: {error}. Free up some disk space, then run Setup again.",
            packages.display()
        ))
    })?;

    let _tray_paused = pause_tray_helper(install_root, log);
    if !stop_programs_using(install_root, &app_folder, log, session_guard.is_some()) {
        log.line("Update paused: a session started during Setup");
        let mut failure = paused();
        failure.reopen = (!explicitly_silent).then(|| ghostex_command(install_root, original_args));
        return Err(failure);
    }

    // CDXC:PlatformSupport 2027-01-01 WHY:
    // Update.exe opens the earlier Ghostex again when it fails, before Setup has looked for what holds the folder, so the error named ghostex-gpui-runtime.exe as holding it although nothing of Ghostex ran before the update (#3518). Setup passes `--norestart` and opens Ghostex itself: at once after an update, and after a failure only once the card naming the programs is closed.
    let update_args: Vec<OsString> = vec![
        "apply".into(),
        "--silent".into(),
        "--norestart".into(),
        "--log".into(),
        log.path.clone().into_os_string(),
        "--package".into(),
        package.clone().into_os_string(),
    ];
    if let Err(error) = run_child(
        "update",
        Command::new(install_root.join("Update.exe")).args(&update_args),
        log,
        session_guard,
    ) {
        let mut failure = error.into_failure(UPDATE_FAILED_TITLE, &app_folder, log);
        failure.reopen = (!explicitly_silent).then(|| ghostex_command(install_root, original_args));
        return Err(failure);
    }

    // Velopack's own install keeps one full package, the one `current` came from; older ones only take space.
    if let Ok(entries) = fs::read_dir(&packages) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.ends_with(".nupkg") && !name.eq_ignore_ascii_case(&package_name) {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
    if !explicitly_silent {
        ghostex_command(install_root, original_args)
            .spawn()
            .map_err(|error| SetupFailure {
                title: "Ghostex did not start",
                body: format!(
                    "Ghostex was updated but did not start: {error}. Open it from the Start menu."
                ),
                reopen: None,
            })?;
    }
    Ok(())
}

/// The installed launcher, with what Setup was asked to pass on to Ghostex.
fn ghostex_command(install_root: &Path, original_args: &[OsString]) -> Command {
    let mut ghostex = Command::new(install_root.join(INSTALLED_LAUNCHER_NAME));
    ghostex
        .args(executable_args(original_args))
        .current_dir(install_root);
    ghostex
}

/// Installs into a folder that holds a developer build or leftover files: moves it aside, installs into the empty folder, then moves the user's folders back.
fn install_over_other_files(
    setup: &TemporarySetup,
    install_root: &Path,
    original_args: &[OsString],
    explicitly_silent: bool,
    log: &SetupLog,
) -> Result<(), SetupFailure> {
    stop_programs_using(install_root, install_root, log, false);
    let aside = aside_path(install_root);
    rename_with_retries(install_root, &aside).map_err(|error| {
        log.line(&format!(
            "Moving {} aside failed: {error}",
            install_root.display()
        ));
        files_in_use_failure(INSTALL_FAILED_TITLE, install_root, log)
    })?;
    log.line(&format!("Moved the earlier files to {}", aside.display()));

    // Silent so Setup does not start Ghostex before the user's folders are back.
    if let Err(error) = run_setup(setup, original_args, true, log) {
        let _ = remove_dir_all_with_retries(install_root);
        if rename_with_retries(&aside, install_root).is_err() {
            log.line(&format!(
                "Putting the earlier files back failed; they are in {}",
                aside.display()
            ));
            return Err(SetupFailure::install(format!(
                "Setup stopped before it finished, and your earlier Ghostex files are in {}. Move that folder back to {} or run Setup again; the details are in {}.",
                aside.display(),
                install_root.display(),
                log.path.display()
            )));
        }
        return Err(error.into_failure(INSTALL_FAILED_TITLE, install_root, log));
    }

    let mut kept_aside = Vec::new();
    if let Ok(entries) = fs::read_dir(&aside) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let owned_by_velopack = VELOPACK_OWNED_ENTRIES
                .iter()
                .any(|owned| name.to_string_lossy().eq_ignore_ascii_case(owned));
            if owned_by_velopack {
                continue;
            }
            let destination = install_root.join(&name);
            if destination.exists() || rename_with_retries(&entry.path(), &destination).is_err() {
                kept_aside.push(name);
            }
        }
    }
    if kept_aside.is_empty() {
        if let Err(error) = remove_dir_all_with_retries(&aside) {
            log.line(&format!(
                "The earlier app files in {} could not be deleted: {error}",
                aside.display()
            ));
        }
    } else {
        log.line(&format!(
            "Kept {:?} in {} because the new install already has them",
            kept_aside,
            aside.display()
        ));
    }

    if !explicitly_silent {
        ghostex_command(install_root, original_args)
            .spawn()
            .map_err(|error| {
                SetupFailure::install(format!(
                    "Ghostex was installed but did not start: {error}. Open it from the Start menu."
                ))
            })?;
    }
    Ok(())
}

/// How Setup.exe or Update.exe failed, read back from their log lines.
enum ChildFailure {
    NotStarted(io::Error),
    Exited { error_line: Option<String> },
}

impl ChildFailure {
    /// `replaced` is the folder the child was replacing.
    fn into_failure(self, title: &'static str, replaced: &Path, log: &SetupLog) -> SetupFailure {
        let error_line = match self {
            Self::NotStarted(error) => {
                return SetupFailure {
                    title,
                    body: format!(
                        "Windows did not start the installer: {error}. Run Setup again, or restart Windows first."
                    ),
                    reopen: None,
                };
            }
            Self::Exited { error_line } => error_line.unwrap_or_default(),
        };
        if is_files_in_use_error(&error_line) {
            return files_in_use_failure(title, replaced, log);
        }
        if error_line.contains("disk space") {
            return SetupFailure {
                title,
                body: format!(
                    "There is not enough free disk space. Free up some space, then run Setup again (details in {}).",
                    log.path.display()
                ),
                reopen: None,
            };
        }
        SetupFailure {
            title,
            body: format!(
                "Setup stopped before it finished. Run it again; the details are in {}.",
                log.path.display()
            ),
            reopen: None,
        }
    }
}

/// Velopack's messages when a running program keeps it from moving or replacing the app's files.
fn is_files_in_use_error(error_line: &str) -> bool {
    [
        "Failed to remove existing application directory",
        "Failed to stop application",
        "one or more running processes prevented it",
    ]
    .iter()
    .any(|message| error_line.contains(message))
}

fn files_in_use_failure(title: &'static str, folder: &Path, log: &SetupLog) -> SetupFailure {
    #[cfg_attr(not(target_os = "windows"), allow(unused_mut))]
    let mut names = Vec::new();
    #[cfg(target_os = "windows")]
    for program in windows_installer_processes::programs_holding(folder) {
        log.line(&format!(
            "{} ({}) is using files in {}",
            program.executable.as_deref().unwrap_or(&program.name),
            program.pid,
            folder.display()
        ));
        if !names.contains(&program.name) {
            names.push(program.name);
        }
    }
    SetupFailure {
        title,
        body: format!(
            "{} (details in {}).",
            windows_installer_processes::in_use_text(&names, folder),
            log.path.display()
        ),
        reopen: None,
    }
}

fn run_child(
    log_name: &str,
    command: &mut Command,
    log: &SetupLog,
    session_guard: Option<File>,
) -> Result<(), ChildFailure> {
    // Once Update.exe exists, new sessions see it under their shared lock. Release our handle
    // before waiting: the file lives in current, the folder Update.exe needs to rename.
    let started = command.spawn();
    drop(session_guard);
    let mut child = started.map_err(ChildFailure::NotStarted)?;
    let pid = child.id();
    let status = child.wait().map_err(ChildFailure::NotStarted)?;
    if status.success() {
        log.line(&format!("{log_name} ({pid}) finished"));
        return Ok(());
    }
    log.line(&format!("{log_name} ({pid}) exited with {status}"));
    Err(ChildFailure::Exited {
        error_line: log.last_error_line(log_name, pid),
    })
}

/// The log Setup.exe and Update.exe append to (`--log`), plus a few lines of this launcher's own.
struct SetupLog {
    path: PathBuf,
    requested_by_user: bool,
}

impl SetupLog {
    fn new(arguments: &[OsString]) -> Self {
        if let Some(path) = requested_log_path(arguments) {
            return Self {
                path,
                requested_by_user: true,
            };
        }
        // Beside the component store in `GhostexData`, which no install or update replaces.
        let directory = env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(env::temp_dir)
            .join("GhostexData")
            .join("Logs");
        let _ = fs::create_dir_all(&directory);
        Self {
            path: directory.join("setup.log"),
            requested_by_user: false,
        }
    }

    fn line(&self, message: &str) {
        if let Ok(mut file) = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
        {
            let _ = writeln!(
                file,
                "[ghostex-setup:{}] [INFO] {message}",
                std::process::id()
            );
        }
    }

    /// The last `[ERROR]` line the child with this pid wrote (Velopack prefixes every line with `[setup:<pid>]` or `[update:<pid>]`).
    fn last_error_line(&self, log_name: &str, pid: u32) -> Option<String> {
        let contents = fs::read(&self.path).ok()?;
        let contents = String::from_utf8_lossy(&contents);
        let prefix = format!("[{log_name}:{pid}]");
        let mut last = None;
        let mut in_error = false;
        for line in contents.lines() {
            if line.starts_with('[') {
                in_error = line.starts_with(&prefix) && line.contains("[ERROR]");
                if in_error {
                    last = Some(line.to_string());
                }
            } else if in_error && let Some(error) = last.as_mut() {
                // Velopack's messages can span lines.
                error.push(' ');
                error.push_str(line.trim());
            }
        }
        last
    }
}

fn requested_log_path(arguments: &[OsString]) -> Option<PathBuf> {
    let mut index = 0;
    while index < arguments.len() {
        let argument = &arguments[index];
        if argument == OsStr::new("--") {
            break;
        }
        if argument == OsStr::new("--log") || argument == OsStr::new("-l") {
            return arguments
                .get(index + 1)
                .filter(|value| !value.is_empty())
                .map(PathBuf::from);
        }
        if let Some(path) = argument
            .to_str()
            .and_then(|argument| argument.strip_prefix("--log="))
            .filter(|path| !path.is_empty())
        {
            return Some(PathBuf::from(path));
        }
        index += 1;
    }
    None
}

/// Copies the update package Velopack embeds in its Setup.exe (the bytes its bundle header points at) to `destination`.
fn copy_velopack_package(setup: &Path, destination: &Path) -> io::Result<()> {
    let mut source = File::open(setup)?;
    let total_len = source.metadata()?.len();
    let search_len = total_len.min(VELOPACK_HEADER_SEARCH_LEN) as usize;
    let mut head = vec![0_u8; search_len];
    source.read_exact(&mut head)?;
    let signature = head
        .windows(VELOPACK_BUNDLE_SIGNATURE.len())
        .position(|window| window == VELOPACK_BUNDLE_SIGNATURE)
        .filter(|position| *position >= 16)
        .ok_or_else(|| io::Error::other("the installer has no update package"))?;
    let header = signature - 16;
    let offset = u64::from_le_bytes(head[header..header + 8].try_into().unwrap());
    let length = u64::from_le_bytes(head[header + 8..header + 16].try_into().unwrap());
    drop(head);
    if length == 0 || offset.checked_add(length).is_none_or(|end| end > total_len) {
        return Err(io::Error::other(
            "the installer's update package is damaged",
        ));
    }
    source.seek(SeekFrom::Start(offset))?;
    let partial = destination.with_extension("nupkg.partial");
    let result = (|| {
        let mut output = File::create(&partial)?;
        let copied = io::copy(&mut (&mut source).take(length), &mut output)?;
        if copied != length {
            return Err(io::Error::other(
                "the installer's update package is incomplete",
            ));
        }
        output.flush()?;
        drop(output);
        fs::rename(&partial, destination)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&partial);
    }
    result
}

fn aside_path(install_root: &Path) -> PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or_default();
    let mut name = install_root
        .file_name()
        .map(OsString::from)
        .unwrap_or_else(|| OsString::from(INSTALL_ROOT_NAME));
    name.push(format!(".before-setup-{stamp}"));
    install_root.with_file_name(name)
}

/// Retries for about five seconds: a program that was just stopped releases its files a moment later.
fn rename_with_retries(from: &Path, to: &Path) -> io::Result<()> {
    let mut attempt = 0;
    loop {
        match fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(error) if attempt >= 20 => return Err(error),
            Err(_) => {
                attempt += 1;
                std::thread::sleep(Duration::from_millis(250));
            }
        }
    }
}

fn remove_dir_all_with_retries(directory: &Path) -> io::Result<()> {
    let mut attempt = 0;
    loop {
        match fs::remove_dir_all(directory) {
            Ok(()) => return Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) if attempt >= 8 => return Err(error),
            Err(_) => {
                attempt += 1;
                std::thread::sleep(Duration::from_millis(250));
            }
        }
    }
}

/// Ends the programs that keep Setup from replacing `replaced` (windows_installer_processes.rs).
fn stop_programs_using(
    install_root: &Path,
    replaced: &Path,
    log: &SetupLog,
    preserve: bool,
) -> bool {
    #[cfg(target_os = "windows")]
    {
        windows_installer_processes::stop_programs_using(
            install_root,
            replaced,
            &|line| {
                log.line(line);
            },
            preserve,
        )
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (install_root, replaced, log, preserve);
        true
    }
}

fn requested_install_root(arguments: &[OsString]) -> Result<PathBuf, String> {
    let mut index = 0;
    while index < arguments.len() {
        let argument = &arguments[index];
        if argument == OsStr::new("--") {
            break;
        }
        if argument == OsStr::new("--installto") || argument == OsStr::new("-t") {
            let destination = arguments
                .get(index + 1)
                .filter(|value| !value.is_empty())
                .ok_or_else(|| "--installto requires an installation directory.".to_string())?;
            return Ok(PathBuf::from(destination));
        }
        if let Some(argument) = argument.to_str()
            && let Some(destination) = argument.strip_prefix("--installto=")
        {
            if destination.is_empty() {
                return Err("--installto requires an installation directory.".to_string());
            }
            return Ok(PathBuf::from(destination));
        }
        index += 1;
    }

    env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .map(|directory| directory.join(INSTALL_ROOT_NAME))
        .ok_or_else(|| "Windows did not provide a Local AppData directory.".to_string())
}

fn directory_has_entries(directory: &Path) -> bool {
    fs::read_dir(directory)
        .ok()
        .and_then(|mut entries| entries.next())
        .is_some()
}

fn executable_args(arguments: &[OsString]) -> &[OsString] {
    arguments
        .iter()
        .position(|argument| argument == OsStr::new("--"))
        .map_or(&[], |separator| &arguments[separator + 1..])
}

fn extract_bundled_setup() -> Result<TemporarySetup, String> {
    let executable = env::current_exe()
        .map_err(|error| format!("The downloaded installer path is unavailable: {error}"))?;
    let mut source = File::open(&executable)
        .map_err(|error| format!("The downloaded installer could not be opened: {error}"))?;
    let total_len = source
        .metadata()
        .map_err(|error| format!("The downloaded installer could not be inspected: {error}"))?
        .len();
    let minimum_bundle_len = (BUNDLED_SETUP_MAGIC.len() + BUNDLED_SETUP_LENGTH_LEN) as u64;
    if total_len < minimum_bundle_len {
        return Err(
            "The downloaded installer does not contain its signed setup payload.".to_string(),
        );
    }

    /*
    Authenticode signing appends a certificate table after the executable's
    ordinary overlay. Find Ghostex's long trailer marker near the end instead
    of assuming the marker remains the final bytes after SignTool runs.
    */
    let search_start = total_len.saturating_sub(BUNDLED_SETUP_SEARCH_LEN);
    source
        .seek(SeekFrom::Start(search_start))
        .map_err(|error| format!("The setup payload could not be located: {error}"))?;
    let mut trailer_search = vec![0_u8; (total_len - search_start) as usize];
    source
        .read_exact(&mut trailer_search)
        .map_err(|error| format!("The setup payload header could not be read: {error}"))?;
    let marker_index = trailer_search
        .windows(BUNDLED_SETUP_MAGIC.len())
        .rposition(|candidate| candidate == BUNDLED_SETUP_MAGIC)
        .ok_or_else(|| {
            "The downloaded installer does not contain a valid setup payload.".to_string()
        })?;
    let length_start = marker_index + BUNDLED_SETUP_MAGIC.len();
    let length_end = length_start + BUNDLED_SETUP_LENGTH_LEN;
    let mut length_bytes = [0_u8; BUNDLED_SETUP_LENGTH_LEN];
    length_bytes.copy_from_slice(
        trailer_search
            .get(length_start..length_end)
            .ok_or_else(|| "The setup payload length is incomplete.".to_string())?,
    );
    let payload_len = u64::from_le_bytes(length_bytes);
    let payload_end = search_start + marker_index as u64;
    let payload_start = payload_end.checked_sub(payload_len).ok_or_else(|| {
        "The downloaded installer contains an invalid setup payload length.".to_string()
    })?;
    if payload_len == 0 {
        return Err("The downloaded installer contains an empty setup payload.".to_string());
    }

    let (temporary, destination) = create_temporary_setup()?;
    // The Setup.exe is either a GXBCJ2 multi-stream XZ payload (x64) or a single-stream XZ
    // payload (ARM64): CDXC:Release 2026-10-23 / 2026-12-26 in src/windows_installer_payload.rs.
    #[cfg(target_os = "windows")]
    {
        drop(source);
        let mut buffered = io::BufWriter::with_capacity(256 * 1024, destination);
        windows_installer_payload::decode_payload_from_file(
            &executable,
            payload_start,
            payload_len,
            &mut buffered,
        )
        .map_err(|error| format!("The setup payload could not be extracted: {error}"))?;
        buffered
            .flush()
            .map_err(|error| format!("The setup payload could not be saved: {error}"))?;
    }
    #[cfg(not(target_os = "windows"))]
    {
        let mut destination = destination;
        source
            .seek(SeekFrom::Start(payload_start))
            .map_err(|error| format!("The setup payload could not be opened: {error}"))?;
        let mut payload = source.take(payload_len);
        io::copy(&mut payload, &mut destination)
            .map_err(|error| format!("The setup payload could not be extracted: {error}"))?;
        destination
            .flush()
            .map_err(|error| format!("The setup payload could not be saved: {error}"))?;
        drop(destination);
    }
    Ok(temporary)
}

fn setup_version_dir_name(version: &str) -> String {
    let sanitized: String = version
        .trim()
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '.' | '_' | '-') {
                character
            } else {
                '-'
            }
        })
        .collect();
    if sanitized.is_empty() || sanitized.chars().all(|character| character == '.') {
        "current".to_string()
    } else {
        sanitized
    }
}

fn open_setup_file(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::fs::OpenOptionsExt as _;
        // Deny concurrent access while writing so a second run falls back to a
        // numbered sibling instead of overwriting an active setup executable.
        options.share_mode(0);
    }
    options.open(path)
}

fn is_locked_setup_file_error(error: &io::Error) -> bool {
    if matches!(
        error.kind(),
        io::ErrorKind::AlreadyExists | io::ErrorKind::PermissionDenied
    ) {
        return true;
    }
    #[cfg(target_os = "windows")]
    {
        // ERROR_ACCESS_DENIED (5), ERROR_SHARING_VIOLATION (32), ERROR_LOCK_VIOLATION (33)
        if matches!(error.raw_os_error(), Some(5 | 32 | 33)) {
            return true;
        }
    }
    false
}

fn create_temporary_setup() -> Result<(TemporarySetup, File), String> {
    let version_dir = env::temp_dir()
        .join(INSTALL_ROOT_NAME)
        .join(SETUP_PARENT_DIR_NAME)
        .join(setup_version_dir_name(INSTALLER_VERSION));
    fs::create_dir_all(&version_dir).map_err(|error| {
        format!(
            "The temporary setup folder could not be created at {}: {error}",
            version_dir.display()
        )
    })?;

    let mut last_error = None;
    for attempt in 0..MAX_SETUP_FILE_ATTEMPTS {
        let file_name = if attempt == 0 {
            format!("{SETUP_FILE_STEM}.exe")
        } else {
            format!("{SETUP_FILE_STEM}-{}.exe", attempt + 1)
        };
        let path = version_dir.join(file_name);
        match open_setup_file(&path) {
            Ok(file) => {
                return Ok((TemporarySetup { path, version_dir }, file));
            }
            Err(error) if is_locked_setup_file_error(&error) => {
                last_error = Some(error);
                continue;
            }
            Err(error) => {
                return Err(format!(
                    "A temporary setup file could not be created at {}: {error}",
                    path.display()
                ));
            }
        }
    }

    match last_error {
        Some(error) => Err(format!(
            "A temporary setup file could not be created in {}: {error}",
            version_dir.display()
        )),
        None => Err(format!(
            "A temporary setup file could not be created in {}.",
            version_dir.display()
        )),
    }
}

struct TemporarySetup {
    path: PathBuf,
    version_dir: PathBuf,
}

impl TemporarySetup {
    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TemporarySetup {
    fn drop(&mut self) {
        for attempt in 0..4 {
            match fs::remove_file(&self.path) {
                Ok(()) => break,
                Err(error) if error.kind() == io::ErrorKind::NotFound => break,
                Err(_) if attempt < 3 => std::thread::sleep(Duration::from_millis(50)),
                Err(_) => break,
            }
        }
        let _ = fs::remove_dir(&self.version_dir);
        if let Some(setup_dir) = self.version_dir.parent() {
            let _ = fs::remove_dir(setup_dir);
            if let Some(ghostex_dir) = setup_dir.parent() {
                let _ = fs::remove_dir(ghostex_dir);
            }
        }
    }
}

#[cfg(target_os = "windows")]
fn show_error(message: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};

    let title: Vec<u16> = "Ghostex Setup\0".encode_utf16().collect();
    let body: Vec<u16> = message.encode_utf16().chain(Some(0)).collect();
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            body.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
}

#[cfg(not(target_os = "windows"))]
fn show_error(message: &str) {
    eprintln!("{message}");
}
