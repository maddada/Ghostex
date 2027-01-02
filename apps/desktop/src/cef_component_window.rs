use crate::app::helpers::source_server::*;
use crate::component_store;
use crate::prelude::*;

const CEF_COMPONENT: &str = "cef";
pub(crate) const CEF_RUNTIME_DIR_ENV: &str = "GHOSTEX_CEF_DIR";
#[cfg(target_os = "macos")]
const CEF_FRAMEWORK_EXECUTABLE_ENV: &str = "GHOSTEX_CEF_FRAMEWORK_EXECUTABLE";
#[cfg(target_os = "macos")]
const CEF_FRAMEWORK_EXECUTABLE_RELATIVE_PATH: &str =
    "Chromium Embedded Framework.framework/Chromium Embedded Framework";

/// Why a runtime on disk cannot be started: what kind of problem it is (which picks the plain
/// sentence the web views show, app/helpers/web_runtime.rs) and the exact reason, shown only
/// behind Details.
#[derive(Debug)]
pub(crate) struct CefRuntimeProblem {
    pub(crate) kind: CefRuntimeProblemKind,
    pub(crate) detail: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CefRuntimeProblemKind {
    /// A file the runtime needs is gone, or the files failed their signature check: a clean
    /// download fixes it.
    FilesUnusable,
    /// Anything else.
    Other,
}

impl CefRuntimeProblem {
    fn files_unusable(detail: String) -> Self {
        Self {
            kind: CefRuntimeProblemKind::FilesUnusable,
            detail,
        }
    }
}

impl From<String> for CefRuntimeProblem {
    fn from(detail: String) -> Self {
        Self {
            kind: CefRuntimeProblemKind::Other,
            detail,
        }
    }
}

impl From<CefRuntimeProblem> for String {
    fn from(problem: CefRuntimeProblem) -> Self {
        problem.detail
    }
}

pub(crate) enum CefRuntimeReadiness {
    Ready,
    InstallRequired {
        #[allow(dead_code)] // only the runtime-choice tests read it
        version: String,
    },
}

/// Points this process at the CEF runtime to use (the one next to the app, `GHOSTEX_CEF_DIR`, or
/// the component store's current version) and reports whether one was found. A cheap path check:
/// the full verification runs in `verified_cef_runtime_readiness` when CEF starts. On Linux a
/// folder outside the component store also has to hold this build's CEF.
pub(crate) fn configure_cef_framework_path_for_process() -> bool {
    #[cfg(target_os = "linux")]
    let runtime_dir = match linux_cef_runtime_source_for_process().0 {
        LinuxCefRuntimeSource::Folder(runtime_dir) => Some(runtime_dir),
        LinuxCefRuntimeSource::Component => installed_cef_component_dir(),
    };
    #[cfg(not(target_os = "linux"))]
    let runtime_dir = bundled_cef_runtime_dir()
        .or_else(|| {
            let configured = configured_cef_runtime_dir()?;
            verify_cef_runtime_dir(&configured).ok()?;
            Some(configured)
        })
        .or_else(installed_cef_component_dir);
    let found = runtime_dir.is_some();
    #[cfg(target_os = "linux")]
    {
        *LINUX_CEF_RUNTIME_DIR
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = runtime_dir;
    }
    #[cfg(not(target_os = "linux"))]
    unsafe {
        if let Some(runtime_dir) = runtime_dir {
            env::set_var(CEF_RUNTIME_DIR_ENV, &runtime_dir);
            #[cfg(target_os = "macos")]
            env::set_var(
                CEF_FRAMEWORK_EXECUTABLE_ENV,
                runtime_dir.join(CEF_FRAMEWORK_EXECUTABLE_RELATIVE_PATH),
            );
        } else {
            env::remove_var(CEF_RUNTIME_DIR_ENV);
            #[cfg(target_os = "macos")]
            env::remove_var(CEF_FRAMEWORK_EXECUTABLE_ENV);
        }
    }
    found
}

/// The runtime folder a Linux process chose (`configure_cef_framework_path_for_process`).
///
/// CDXC:CefRuntime 2026-12-03 WHY:
/// Linux installs the runtime while Ghostex runs and then chooses it again, long after other threads started, and changing the process environment then is not thread safe. So the folder lives here, and CEF's helper processes get it as their `--ghostex-cef-dir` switch (cef/shell/lifecycle.rs, `on_before_child_process_launch`) instead of through `GHOSTEX_CEF_DIR`.
#[cfg(target_os = "linux")]
static LINUX_CEF_RUNTIME_DIR: std::sync::Mutex<Option<PathBuf>> = std::sync::Mutex::new(None);

/// The CEF runtime folder this process is pointed at.
pub(crate) fn cef_runtime_dir() -> Option<PathBuf> {
    #[cfg(target_os = "linux")]
    return LINUX_CEF_RUNTIME_DIR
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    #[cfg(not(target_os = "linux"))]
    env::var_os(CEF_RUNTIME_DIR_ENV).map(PathBuf::from)
}

/// Whether this Linux build seals a CEF component (every release package): then only the
/// component store's verified copy is used, never a folder beside the app or `GHOSTEX_CEF_DIR`.
/// A sealed manifest that cannot be read counts as sealed.
#[cfg(target_os = "linux")]
fn linux_cef_component_sealed() -> bool {
    static SEALED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *SEALED.get_or_init(|| match on_demand_component_store() {
        Ok(store) => store.is_some_and(|store| store.component(CEF_COMPONENT).is_some()),
        Err(_) => true,
    })
}

/// The folder `GHOSTEX_CEF_DIR` names, unless it is another Ghostex version's runtime.
///
/// CDXC:CefRuntime 2026-11-30 WHY:
/// GitHub #889: Ghostex writes the runtime folder it chose into `GHOSTEX_CEF_DIR` for its helper processes, and on Windows the updater it starts, and the Ghostex that updater starts, inherit it. After an update that sealed a new CEF, the new app found the previous version's folder there, loaded its libcef.dll and showed "does not support CEF <new>" on the web views; Retry and Reinstall started the same folder again, so the card came back until Ghostex was quit and opened by hand. A folder the component store installed says what it holds in its marker, so one that is not this build's CEF is skipped and reported, and the store's current version decides (which also lets the launch-time update of an older runtime run, app/cef_deferred_startup.rs). A folder without a marker (one a developer points the variable at) is used as before. SEE-ALSO: `clear_cef_runtime_folder_for_next_launch` below, which stops handing the folder on.
#[cfg(not(target_os = "linux"))]
fn configured_cef_runtime_dir() -> Option<PathBuf> {
    let configured = env::var_os(CEF_RUNTIME_DIR_ENV)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)?;
    let Some(marker) = component_store::read_install_marker(&configured) else {
        return Some(configured);
    };
    let expected = expected_cef_component_version();
    if marker.name == CEF_COMPONENT && marker.version == expected {
        return Some(configured);
    }
    static REPORTED: std::sync::Once = std::sync::Once::new();
    REPORTED.call_once(|| {
        crate::support_logs::append_always(
            crate::support_logs::GpuiSupportLog::HostLifecycle,
            "gpui.cefRuntime.inheritedFolderSkipped",
            serde_json::json!({
                "folder": cef_runtime_folder_log_name(&configured),
                "holds": format!("{} {}", marker.name, marker.version),
                "needs": expected,
            }),
        );
    });
    None
}

/// Takes this version's runtime folder out of what the next Ghostex inherits: `GHOSTEX_CEF_DIR`,
/// and the folder's entry on `PATH` (cef/windows.rs puts it there). `command` is the program that
/// starts it; `None` changes this process's own environment, for a starter Ghostex cannot hand a
/// command to (the Windows updater), and returns what to put back with
/// `restore_cef_runtime_folder` when that start fails.
///
/// CDXC:CefRuntime 2026-11-30 WHY:
/// GitHub #889: the Ghostex an update or Go back starts next can be a build that still trusts an inherited folder (12.6.0 and earlier), and it needs its own CEF, not this one's. The Linux relaunch already drops it (linux_updater.rs `prepare_relaunch_environment`).
#[cfg(target_os = "windows")]
pub(crate) fn clear_cef_runtime_folder_for_next_launch(
    command: Option<&mut std::process::Command>,
) -> Option<(std::ffi::OsString, Option<std::ffi::OsString>)> {
    let runtime_dir = env::var_os(CEF_RUNTIME_DIR_ENV)?;
    let path = env::var_os("PATH");
    let kept_path = path.as_ref().and_then(|path| {
        env::join_paths(env::split_paths(path).filter(|entry| entry.as_os_str() != runtime_dir))
            .ok()
    });
    match command {
        Some(command) => {
            command.env_remove(CEF_RUNTIME_DIR_ENV);
            if let Some(kept_path) = kept_path {
                command.env("PATH", kept_path);
            }
        }
        // SAFETY: called on the main thread right before Ghostex quits for the update; Windows
        // serialises environment reads and writes itself.
        None => unsafe {
            env::remove_var(CEF_RUNTIME_DIR_ENV);
            if let Some(kept_path) = kept_path {
                env::set_var("PATH", kept_path);
            }
        },
    }
    Some((runtime_dir, path))
}

/// Puts back what `clear_cef_runtime_folder_for_next_launch(None)` took out, when Ghostex keeps
/// running after all.
#[cfg(target_os = "windows")]
pub(crate) fn restore_cef_runtime_folder(
    previous: Option<(std::ffi::OsString, Option<std::ffi::OsString>)>,
) {
    let Some((runtime_dir, path)) = previous else {
        return;
    };
    // SAFETY: as in `clear_cef_runtime_folder_for_next_launch`.
    unsafe {
        env::set_var(CEF_RUNTIME_DIR_ENV, runtime_dir);
        if let Some(path) = path {
            env::set_var("PATH", path);
        }
    }
}

/// A runtime folder's name for the log, which drops every value that looks like a path: the
/// version folder and platform of a component the store installed ("158.0.6-… windows-x64"),
/// otherwise the folder's own name. Never the user's folders above it.
pub(crate) fn cef_runtime_folder_log_name(runtime_dir: &Path) -> String {
    let name = |path: &Path| {
        path.file_name()
            .map(|name| name.to_string_lossy().into_owned())
    };
    let own = name(runtime_dir).unwrap_or_else(|| "unknown".to_string());
    match runtime_dir.parent().and_then(name) {
        Some(version) if component_store::read_install_marker(runtime_dir).is_some() => {
            format!("{version} {own}")
        }
        _ => own,
    }
}

/// Whether `path` is inside the runtime folder this process is pointed at. The loader reports a
/// path its own way (letter case, a `\\?\` prefix), so both are compared as the file system has
/// them.
pub(crate) fn path_is_in_cef_runtime_folder(path: &Path) -> bool {
    let real = |path: &Path| path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    cef_runtime_dir().is_some_and(|folder| real(path).starts_with(real(&folder)))
}

/// An install or start error as the log can keep it (`support_logs::append_always_with_error`,
/// which turns every remaining word holding a path into `[path]`): the runtime folder and the
/// component store are cut down to their names, the macOS framework's own path inside the folder
/// to its name, and a download address to its file name, so the file an error names stays
/// readable.
///
/// CDXC:CefRuntime 2026-11-30 WHY:
/// GitHub #889: the first Windows run of the new log lines printed "[redacted]" for the error and both folders, which left nothing to diagnose from.
pub(crate) fn cef_runtime_log_text(text: &str) -> String {
    let mut text = text.to_string();
    let folders = [
        cef_runtime_dir(),
        component_store::component_store_root().ok(),
    ];
    for folder in folders.into_iter().flatten() {
        let shown = folder.display().to_string();
        if shown.is_empty() {
            continue;
        }
        text = text
            .replace(&format!("{shown}{}", std::path::MAIN_SEPARATOR), "")
            .replace(&shown, &cef_runtime_folder_log_name(&folder));
    }
    #[cfg(target_os = "macos")]
    {
        text = text.replace(
            CEF_FRAMEWORK_EXECUTABLE_RELATIVE_PATH,
            "Chromium Embedded Framework",
        );
    }
    text.split(' ')
        .map(|word| match word.strip_prefix("https://") {
            Some(address) => address.rsplit('/').next().unwrap_or(address),
            None => word,
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// What the system said when it refused to load the runtime's library, for the causes a person
/// can act on. Read from the loader's own words (the macOS reason comes from `dlerror`,
/// cef/macos.rs), so it is `None` for anything else.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CefLoadRefusal {
    /// macOS refused the framework's code signature (errno 85): the app was changed after it was
    /// signed, or was signed in a way this Mac does not accept, such as with 16 KB code-signing
    /// pages on an Intel Mac.
    CodeSignatureInvalid,
}

impl CefLoadRefusal {
    /// The word the log keeps as `cause`.
    pub(crate) fn log_name(self) -> &'static str {
        match self {
            Self::CodeSignatureInvalid => "codeSignatureInvalid",
        }
    }
}

pub(crate) fn cef_load_refusal(error: &str) -> Option<CefLoadRefusal> {
    error
        .contains("code signature invalid")
        .then_some(CefLoadRefusal::CodeSignatureInvalid)
}

/// Whether the runtime this process is pointed at is the component Ghostex downloaded, which it
/// can download again: not one carried beside the app, and not a folder a developer named.
pub(crate) fn cef_runtime_is_downloaded_component() -> bool {
    cef_runtime_dir()
        .is_some_and(|runtime_dir| component_store::read_install_marker(&runtime_dir).is_some())
}

/// The component store's current CEF, when it is installed and is the version this build needs.
fn installed_cef_component_dir() -> Option<PathBuf> {
    let store = on_demand_component_store().ok().flatten()?;
    let component = store.component(CEF_COMPONENT)?;
    if component.component_version != expected_cef_component_version() {
        return None;
    }
    let (installed, path, _) = store.installed_current_path(CEF_COMPONENT).ok()?;
    installed.then_some(path)
}

pub(crate) fn verified_cef_runtime_readiness() -> Result<CefRuntimeReadiness, CefRuntimeProblem> {
    #[cfg(target_os = "linux")]
    {
        let (source, skipped) = linux_cef_runtime_source_for_process();
        // The skipped folders are added to the reason as text; its kind is the component's.
        let mut kind = CefRuntimeProblemKind::Other;
        let readiness = linux_cef_runtime_readiness(source, &skipped, || {
            component_cef_runtime_readiness().map_err(|problem| {
                kind = problem.kind;
                problem.detail
            })
        });
        return readiness.map_err(|detail| CefRuntimeProblem { kind, detail });
    }
    #[cfg(not(target_os = "linux"))]
    {
        if let Some(runtime_dir) = bundled_cef_runtime_dir() {
            verify_cef_runtime_dir(&runtime_dir)?;
            return Ok(CefRuntimeReadiness::Ready);
        }
        if let Some(runtime_dir) = configured_cef_runtime_dir() {
            verify_cef_runtime_dir(&runtime_dir)?;
            return Ok(CefRuntimeReadiness::Ready);
        }
        component_cef_runtime_readiness()
    }
}

/// Whether the sealed CEF component is installed and verified, or still has to be downloaded.
fn component_cef_runtime_readiness() -> Result<CefRuntimeReadiness, CefRuntimeProblem> {
    let store = on_demand_component_store()?
        .ok_or_else(|| "The sealed CEF component manifest is unavailable.".to_string())?;
    let component = store.component(CEF_COMPONENT).ok_or_else(|| {
        "The sealed manifest does not define the required CEF component.".to_string()
    })?;
    let expected_version = expected_cef_component_version();
    if component.component_version != expected_version {
        return Err(format!(
            "The sealed CEF component version {} does not match this app's required version {expected_version}.",
            component.component_version
        )
        .into());
    }
    let (installed, path, _) = store.installed_current_path(CEF_COMPONENT)?;
    if !installed {
        return Ok(CefRuntimeReadiness::InstallRequired {
            version: component.component_version.clone(),
        });
    }
    verify_cef_runtime_dir(&path)?;
    Ok(CefRuntimeReadiness::Ready)
}

/// Installs the CEF component for the app's Install / Reinstall (web views and Plugins). A plain
/// install keeps a current copy that still verifies and replaces a broken one; `reinstall` always
/// downloads a fresh copy.
pub(crate) fn install_and_verify_cef_component_phases(
    reinstall: bool,
    progress_tx: mpsc::UnboundedSender<component_store::ComponentStoreProgress>,
) -> Result<(), String> {
    let store = on_demand_component_store()?.ok_or_else(|| {
        "This build has no sealed component manifest, so the web runtime cannot be downloaded."
            .to_string()
    })?;
    let component = store
        .component(CEF_COMPONENT)
        .ok_or_else(|| "The sealed manifest does not define the CEF component.".to_string())?;
    let expected_version = expected_cef_component_version();
    if component.component_version != expected_version {
        return Err(format!(
            "The sealed CEF component version {} does not match this app's required version {expected_version}.",
            component.component_version
        ));
    }
    let (installed, current_path, _) = store.installed_current_path(CEF_COMPONENT)?;
    let needs_replace = if !installed {
        false
    } else if reinstall {
        true
    } else {
        match verify_cef_runtime_dir(&current_path) {
            Ok(()) => false,
            Err(problem) if problem.kind == CefRuntimeProblemKind::FilesUnusable => true,
            Err(problem) => return Err(problem.detail),
        }
    };
    let mut report_progress = |progress: component_store::ComponentStoreProgress| {
        let _ = progress_tx.unbounded_send(progress);
    };
    let installed = if needs_replace {
        store.reinstall(CEF_COMPONENT, &mut report_progress)?
    } else {
        store.install(CEF_COMPONENT, &mut report_progress)?
    };
    verify_cef_runtime_dir(&installed.path).map_err(String::from)
}

/// Removes the component store's copy of the CEF component. A runtime bundled next to the app
/// (development builds, Linux packages) is not a component and stays.
pub(crate) fn uninstall_cef_component() -> Result<bool, String> {
    let store = on_demand_component_store()?.ok_or_else(|| {
        "This build has no sealed component manifest, so the web runtime is not a removable component."
            .to_string()
    })?;
    let (installed, _, version) = store.installed_current_path(CEF_COMPONENT)?;
    if !installed {
        return Ok(false);
    }
    store.uninstall(CEF_COMPONENT, &version)
}

/// Settings > Browser's Uninstall: removes every version of the CEF component the store holds (an
/// older one an app update left behind too), the whole folder a person would delete by hand
/// (GitHub #1387, CDXC:CefRuntime 2026-12-08 in app/helpers/web_runtime_removed.rs).
pub(crate) fn remove_cef_component_fully() -> Result<bool, String> {
    let removed = uninstall_cef_component()?;
    let folder = crate::component_store::component_store_root()?.join(CEF_COMPONENT);
    match std::fs::remove_dir_all(&folder) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(removed),
        Err(error) => Err(format!("The web runtime could not be removed: {error}")),
    }
}

/// Whether this app carries its own CEF runtime next to the executable (development builds and
/// bundles made without on-demand components), which Uninstall cannot remove.
pub(crate) fn cef_runtime_is_bundled() -> bool {
    #[cfg(target_os = "linux")]
    return !linux_cef_component_sealed()
        && bundled_cef_runtime_dir().is_some_and(|dir| {
            cef_runtime_folder_matches_build(&dir, expected_cef_version()).is_ok()
        });
    #[cfg(not(target_os = "linux"))]
    bundled_cef_runtime_dir().is_some()
}

/// Where a Linux process takes its CEF runtime from.
#[cfg(any(target_os = "linux", test))]
#[derive(Debug, PartialEq)]
enum LinuxCefRuntimeSource {
    /// A runtime folder beside the app or named by `GHOSTEX_CEF_DIR` that holds this build's CEF.
    Folder(PathBuf),
    /// No such folder: the sealed component is used, or downloaded first.
    Component,
}

/// The first of `candidates` that is a complete runtime folder of the CEF this build was compiled
/// against, and why each folder before it was skipped.
///
/// CDXC:CefRuntime 2026-10-27 WHY:
/// Linux loads libcef.so from the folder that wins here (cef/linux_libcef_loader.rs, by full path through `GHOSTEX_CEF_DIR`), so that is the libcef the runtime runs. Any libcef.so beside the executable used to win with no version check, ahead of the component store; a CEF 154 payload left in /opt/ghostex by an older flat install then aborted every launch of 10.36.0 (CEF 156) with SIGTRAP (GitHub #339). A folder outside the component store is now used only when its libcef.so is this build's exact CEF (read without loading it, `cef_library_version.rs`); any other is skipped, so release builds fall through to the sealed component, and a build without one reports the mismatch. Component folders are named by their version and checked by digest, so they are not read again.
#[cfg(any(target_os = "linux", test))]
fn linux_cef_runtime_source(
    candidates: impl IntoIterator<Item = PathBuf>,
    expected_version: &str,
) -> (LinuxCefRuntimeSource, Vec<String>) {
    let mut skipped = Vec::new();
    for runtime_dir in candidates {
        if skipped.iter().any(|(dir, _)| dir == &runtime_dir) {
            continue;
        }
        match verify_cef_runtime_files(&runtime_dir)
            .and_then(|()| cef_runtime_folder_matches_build(&runtime_dir, expected_version))
        {
            Ok(()) => {
                return (
                    LinuxCefRuntimeSource::Folder(runtime_dir),
                    skipped.into_iter().map(|(_, reason)| reason).collect(),
                );
            }
            Err(reason) => skipped.push((runtime_dir, reason)),
        }
    }
    (
        LinuxCefRuntimeSource::Component,
        skipped.into_iter().map(|(_, reason)| reason).collect(),
    )
}

/// `linux_cef_runtime_source` for this process: in a build that seals a CEF component, always the
/// component; otherwise (development builds) the folder beside the executable, then an absolute
/// `GHOSTEX_CEF_DIR`. Each skipped folder is reported on stderr once per process.
///
/// CDXC:CefRuntime 2026-12-03 WHY:
/// Release packages download a signed, digest-checked CEF into the component store. A libcef.so left beside the app or named by an inherited `GHOSTEX_CEF_DIR` carries no such check, so a package with a sealed CEF never loads one; folders are only for development builds, which have no component.
#[cfg(target_os = "linux")]
fn linux_cef_runtime_source_for_process() -> (LinuxCefRuntimeSource, Vec<String>) {
    static REPORTED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
    if linux_cef_component_sealed() {
        return (LinuxCefRuntimeSource::Component, Vec::new());
    }
    let candidates = bundled_cef_runtime_dir().into_iter().chain(
        env::var_os(CEF_RUNTIME_DIR_ENV)
            .map(PathBuf::from)
            .filter(|dir| dir.is_absolute()),
    );
    let (source, skipped) = linux_cef_runtime_source(candidates, expected_cef_version());
    if let Ok(mut reported) = REPORTED.lock() {
        for reason in &skipped {
            if !reported.contains(reason) {
                eprintln!("Ghostex: skipping a Chromium runtime: {reason}");
                reported.push(reason.clone());
            }
        }
    }
    (source, skipped)
}

/// Readiness once the source is known: a matching folder is ready; otherwise the component decides,
/// and when it cannot, the error also names every folder that was skipped.
#[cfg(any(target_os = "linux", test))]
fn linux_cef_runtime_readiness(
    source: LinuxCefRuntimeSource,
    skipped: &[String],
    component_readiness: impl FnOnce() -> Result<CefRuntimeReadiness, String>,
) -> Result<CefRuntimeReadiness, String> {
    match source {
        LinuxCefRuntimeSource::Folder(_) => Ok(CefRuntimeReadiness::Ready),
        LinuxCefRuntimeSource::Component => component_readiness().map_err(|reason| {
            skipped
                .iter()
                .map(String::as_str)
                .chain(std::iter::once(reason.as_str()))
                .collect::<Vec<_>>()
                .join(" ")
        }),
    }
}

/// Whether the libcef.so in `runtime_dir` is the CEF build this app was compiled against.
#[cfg(any(target_os = "linux", test))]
fn cef_runtime_folder_matches_build(
    runtime_dir: &Path,
    expected_version: &str,
) -> Result<(), String> {
    let library = runtime_dir.join("libcef.so");
    match crate::cef_library_version::libcef_build_version(&library)? {
        Some(found) if found == expected_version => Ok(()),
        Some(found) => Err(format!(
            "{} is CEF {found}, but this build of Ghostex needs CEF {expected_version}.",
            library.display()
        )),
        None => Err(format!(
            "{} does not name its CEF version, so it cannot be checked against CEF {expected_version}.",
            library.display()
        )),
    }
}

/// The CEF build this app was compiled against, as `cef_version_full()` reports it.
#[cfg(any(target_os = "linux", test))]
fn expected_cef_version() -> &'static str {
    env!("GHOSTEX_CEF_VERSION")
}

fn bundled_cef_runtime_dir() -> Option<PathBuf> {
    let executable = env::current_exe().ok()?;
    let executable_dir = executable.parent()?;
    #[cfg(target_os = "macos")]
    let path = executable_dir
        .join("../Frameworks")
        .join(CEF_FRAMEWORK_EXECUTABLE_RELATIVE_PATH);
    #[cfg(target_os = "macos")]
    return path.is_file().then(|| {
        let runtime_dir = path
            .ancestors()
            .nth(2)
            .expect("CEF framework executable must have a component root");
        runtime_dir
            .canonicalize()
            .unwrap_or_else(|_| runtime_dir.to_path_buf())
    });
    #[cfg(target_os = "windows")]
    return executable_dir
        .join("libcef.dll")
        .is_file()
        .then(|| executable_dir.to_path_buf());
    #[cfg(target_os = "linux")]
    return executable_dir
        .join("libcef.so")
        .is_file()
        .then(|| executable_dir.to_path_buf());
}

/// The files a Linux CEF runtime folder needs: non-empty `libcef.so`, required resources, and
/// recorded sizes + 320 KiB sampled digest (never reading the full 285 MB library at launch).
/// Transient open/read errors return `CefRuntimeProblemKind::Other`, not `FilesUnusable`.
#[cfg(any(target_os = "linux", test))]
fn verify_cef_runtime_files_problem(runtime_dir: &Path) -> Result<(), CefRuntimeProblem> {
    let library_path = runtime_dir.join("libcef.so");
    match component_store::retry_transient_io(|| library_path.metadata()) {
        Ok(meta) if meta.is_file() && meta.len() > 0 => {}
        Ok(_) => {
            return Err(CefRuntimeProblem::files_unusable(format!(
                "The verified CEF component is missing or empty at {}.",
                library_path.display()
            )));
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(CefRuntimeProblem::files_unusable(format!(
                "The verified CEF component is missing or empty at {}.",
                library_path.display()
            )));
        }
        Err(error) => {
            return Err(CefRuntimeProblem::from(format!(
                "The verified CEF component could not be inspected at {}: {error}",
                library_path.display()
            )));
        }
    }
    for required in [runtime_dir.join("icudtl.dat"), runtime_dir.join("locales")] {
        match component_store::retry_transient_io(|| required.metadata()) {
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(CefRuntimeProblem::files_unusable(format!(
                    "The verified CEF component is missing a required runtime resource at {}.",
                    required.display()
                )));
            }
            Err(error) => {
                return Err(CefRuntimeProblem::from(format!(
                    "The verified CEF component resource could not be inspected at {}: {error}",
                    required.display()
                )));
            }
        }
    }
    match component_store::verify_recorded_sizes_and_sample(runtime_dir, &["libcef.so"]) {
        component_store::IntegrityOutcome::Intact
        | component_store::IntegrityOutcome::MissingRecord => Ok(()),
        component_store::IntegrityOutcome::Damaged(reason) => {
            Err(CefRuntimeProblem::files_unusable(format!(
                "The verified CEF component is damaged on disk: {reason}."
            )))
        }
        component_store::IntegrityOutcome::Unreadable(reason) => Err(CefRuntimeProblem::from(
            format!("The verified CEF component could not be read right now: {reason}."),
        )),
    }
}

#[cfg(any(target_os = "linux", test))]
fn verify_cef_runtime_files(runtime_dir: &Path) -> Result<(), String> {
    verify_cef_runtime_files_problem(runtime_dir).map_err(|problem| problem.detail)
}

fn verify_cef_runtime_dir(runtime_dir: &Path) -> Result<(), CefRuntimeProblem> {
    #[cfg(target_os = "linux")]
    verify_cef_runtime_files_problem(runtime_dir)?;
    #[cfg(target_os = "macos")]
    let library_path = runtime_dir.join(CEF_FRAMEWORK_EXECUTABLE_RELATIVE_PATH);
    #[cfg(target_os = "windows")]
    let library_path = runtime_dir.join("libcef.dll");
    #[cfg(not(target_os = "linux"))]
    match component_store::retry_transient_io(|| library_path.metadata()) {
        Ok(meta) if meta.is_file() && meta.len() > 0 => {}
        Ok(_) => {
            return Err(CefRuntimeProblem::files_unusable(format!(
                "The verified CEF component is missing or empty at {}.",
                library_path.display()
            )));
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(CefRuntimeProblem::files_unusable(format!(
                "The verified CEF component is missing or empty at {}.",
                library_path.display()
            )));
        }
        Err(error) => {
            return Err(CefRuntimeProblem::from(format!(
                "The verified CEF component could not be inspected at {}: {error}",
                library_path.display()
            )));
        }
    }
    #[cfg(target_os = "windows")]
    for required in [runtime_dir.join("icudtl.dat"), runtime_dir.join("locales")] {
        match component_store::retry_transient_io(|| required.metadata()) {
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(CefRuntimeProblem::files_unusable(format!(
                    "The verified CEF component is missing a required runtime resource at {}.",
                    required.display()
                )));
            }
            Err(error) => {
                return Err(CefRuntimeProblem::from(format!(
                    "The verified CEF component resource could not be inspected at {}: {error}",
                    required.display()
                )));
            }
        }
    }
    #[cfg(target_os = "windows")]
    match component_store::verify_recorded_sizes_and_sample(runtime_dir, &["libcef.dll"]) {
        component_store::IntegrityOutcome::Intact
        | component_store::IntegrityOutcome::MissingRecord => {}
        component_store::IntegrityOutcome::Damaged(reason) => {
            return Err(CefRuntimeProblem::files_unusable(format!(
                "The verified CEF component is damaged on disk: {reason}."
            )));
        }
        component_store::IntegrityOutcome::Unreadable(reason) => {
            return Err(CefRuntimeProblem::from(format!(
                "The verified CEF component could not be read right now: {reason}."
            )));
        }
    }
    #[cfg(target_os = "macos")]
    {
        let framework = library_path
            .parent()
            .ok_or_else(|| "The CEF framework executable has no parent directory.".to_string())?;
        // Run signature verification and signature inspection in parallel so the two `-d` spawns
        // do not serialize behind `--verify --deep --strict`, while caching the running app's own
        // signature details once per process. The verification waits for those: they decide which
        // certificate it asks for.
        let (verify_result, app_signature_result, cef_signature_result) =
            std::thread::scope(|scope| {
                let verify = scope.spawn(|| {
                    let requirement = macos_cef_requirement(&current_app_code_signature_info()?)?;
                    Command::new("/usr/bin/codesign")
                        .args(["--verify", "--deep", "--strict"])
                        .args(requirement.map(|requirement| format!("-R={requirement}")))
                        .arg(framework)
                        .output()
                        .map_err(|error| {
                            format!("Could not verify the downloaded CEF signature: {error}")
                        })
                });
                let app_signature = scope.spawn(current_app_code_signature_info);
                let cef_signature = scope.spawn(|| code_signature_info(framework));
                (
                    verify.join().unwrap_or_else(|_| {
                        Err("Could not verify the downloaded CEF signature.".to_string())
                    }),
                    app_signature.join().unwrap_or_else(|_| {
                        Err("Could not inspect code signature for Ghostex.".to_string())
                    }),
                    cef_signature.join().unwrap_or_else(|_| {
                        Err(format!(
                            "Could not inspect code signature for {}.",
                            framework.display()
                        ))
                    }),
                )
            });
        let verification = verify_result?;
        if !verification.status.success() {
            // Another team's component is what this app would download again, so say that instead
            // of offering a clean copy.
            if let (Ok(app), Ok(cef)) = (&app_signature_result, &cef_signature_result)
                && names_another_team(app, cef)
            {
                validate_macos_cef_signature(app, cef)?;
            }
            return Err(CefRuntimeProblem::files_unusable("The downloaded CEF component failed macOS code-signature verification. Retry to download a clean copy.".to_string()));
        }
        let app_signature = app_signature_result?;
        let cef_signature = cef_signature_result?;
        validate_macos_cef_signature(&app_signature, &cef_signature)?;
    }
    Ok(())
}

#[cfg(any(target_os = "macos", test))]
#[derive(Clone, Debug, PartialEq, Eq)]
struct MacosCodeSignatureInfo {
    team_identifier: Option<String>,
    is_adhoc: bool,
    /// True when the executable's CodeDirectory sets `CS_RUNTIME` (`0x10000`) or
    /// `CS_REQUIRE_LV` (`0x2000`), or when `CodeDirectory ... flags=` cannot be parsed
    /// (fail closed).
    enforces_library_validation: bool,
}

/// Reads what `codesign -d --verbose=4` printed. It prints exactly one `TeamIdentifier=` line
/// ("not set" without a team); none means the output cannot be read, and more than one means a
/// line break in a file name or identifier added a line, so both are refused.
#[cfg(any(target_os = "macos", test))]
fn parse_macos_code_signature_info(diagnostics: &str) -> Result<MacosCodeSignatureInfo, String> {
    const CS_ADHOC: u32 = 0x0000_0002;
    const CS_REQUIRE_LV: u32 = 0x0000_2000;
    const CS_RUNTIME: u32 = 0x0001_0000;

    let mut team_lines = diagnostics
        .lines()
        .filter_map(|line| line.strip_prefix("TeamIdentifier="));
    let team_identifier = match (team_lines.next(), team_lines.next()) {
        (Some("not set"), None) => None,
        (Some(team), None) if !team.trim().is_empty() => Some(team.to_string()),
        _ => return Err("codesign did not report one clear signing team.".to_string()),
    };

    let has_adhoc_signature = diagnostics.lines().any(|line| line == "Signature=adhoc");

    let mut saw_code_directory = false;
    let mut all_adhoc_flag = true;
    let mut enforces_library_validation = false;

    for line in diagnostics.lines() {
        if !line.starts_with("CodeDirectory ") {
            continue;
        }
        saw_code_directory = true;
        let parsed_flags = line.split_whitespace().find_map(|token| {
            let value = token.strip_prefix("flags=")?;
            let hex = value
                .strip_prefix("0x")
                .or_else(|| value.strip_prefix("0X"))?;
            let hex_digits = hex.split('(').next()?;
            u32::from_str_radix(hex_digits, 16).ok()
        });
        match parsed_flags {
            Some(flags) => {
                if (flags & CS_ADHOC) == 0 {
                    all_adhoc_flag = false;
                }
                if (flags & (CS_REQUIRE_LV | CS_RUNTIME)) != 0 {
                    enforces_library_validation = true;
                }
            }
            None => {
                // Fail closed if `codesign` output changes or lacks parseable flags.
                all_adhoc_flag = false;
                enforces_library_validation = true;
            }
        }
    }

    if !saw_code_directory {
        all_adhoc_flag = false;
        enforces_library_validation = true;
    }

    Ok(MacosCodeSignatureInfo {
        team_identifier,
        is_adhoc: has_adhoc_signature && all_adhoc_flag,
        enforces_library_validation,
    })
}

/// What the CEF framework's certificate has to be, in macOS's requirement language: for an app
/// signed by a team, one Apple issued to the same team. A build without a team asks for nothing
/// here (`validate_macos_cef_signature` has its rules).
#[cfg(any(target_os = "macos", test))]
fn macos_cef_requirement(app: &MacosCodeSignatureInfo) -> Result<Option<String>, String> {
    let Some(team) = &app.team_identifier else {
        return Ok(None);
    };
    if team.len() != 10 || !team.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
        return Err("Could not read the team Ghostex is signed by.".to_string());
    }
    Ok(Some(format!(
        "anchor apple generic and certificate leaf[subject.OU] = \"{team}\""
    )))
}

/// Whether both are signed by a team and the teams differ.
#[cfg(any(target_os = "macos", test))]
fn names_another_team(app: &MacosCodeSignatureInfo, cef: &MacosCodeSignatureInfo) -> bool {
    matches!(
        (&app.team_identifier, &cef.team_identifier),
        (Some(app), Some(cef)) if app != cef
    )
}

/// Checks that the running app can load a CEF framework that already passed
/// `codesign --verify --deep --strict` with `macos_cef_requirement`. It compares only what the two
/// signatures say about themselves; whose certificate it is, that requirement has settled.
///
/// CDXC:CefRuntime 2026-12-28 WHY:
/// Certificate-signed builds run with Hardened Runtime library validation and must load only a
/// CEF framework signed by the same Developer ID team (never ad hoc, never another team). Plain
/// ad-hoc builds (no team ID and neither `CS_RUNTIME` nor `CS_REQUIRE_LV`, such as test-laptop
/// previews signed with `GHOSTEX_GPUI_SIGN_IDENTITY=-`) already accept an ad-hoc framework and
/// are allowed by macOS `dyld` to load a validly signed framework; requiring `app_team == cef_team`
/// there rejected the official signed on-demand CEF component (`app: ad hoc, CEF: KTKP595G3B`).
/// Ad-hoc builds with Hardened Runtime or Library Validation still reject mismatched teams because
/// macOS `dyld` refuses to load them.
#[cfg(any(target_os = "macos", test))]
fn validate_macos_cef_signature(
    app: &MacosCodeSignatureInfo,
    cef: &MacosCodeSignatureInfo,
) -> Result<(), String> {
    if app.team_identifier == cef.team_identifier {
        return Ok(());
    }
    if app.team_identifier.is_none()
        && app.is_adhoc
        && !app.enforces_library_validation
        && cef.team_identifier.is_some()
    {
        return Ok(());
    }
    let app_label = match &app.team_identifier {
        Some(team) => team.as_str(),
        None if app.is_adhoc && app.enforces_library_validation => "ad hoc (library validation)",
        None => "ad hoc",
    };
    Err(format!(
        "The downloaded CEF component is signed by a different Developer ID team (app: {}, CEF: {}).",
        app_label,
        cef.team_identifier.as_deref().unwrap_or("ad hoc")
    ))
}

#[cfg(target_os = "macos")]
fn current_app_code_signature_info() -> Result<MacosCodeSignatureInfo, String> {
    static APP_SIGNATURE: std::sync::OnceLock<Result<MacosCodeSignatureInfo, String>> =
        std::sync::OnceLock::new();
    APP_SIGNATURE
        .get_or_init(|| {
            let exe = env::current_exe().map_err(|error| {
                format!(
                    "Could not resolve the Ghostex executable for signature verification: {error}"
                )
            })?;
            code_signature_info(&exe)
        })
        .clone()
}

#[cfg(target_os = "macos")]
fn code_signature_info(path: &Path) -> Result<MacosCodeSignatureInfo, String> {
    let output = Command::new("/usr/bin/codesign")
        .args(["-d", "--verbose=4"])
        .arg(path)
        .output()
        .map_err(|error| {
            format!(
                "Could not inspect code signature for {}: {error}",
                path.display()
            )
        })?;
    if !output.status.success() {
        return Err(format!(
            "Could not inspect code signature for {}.",
            path.display()
        ));
    }
    let diagnostics = String::from_utf8_lossy(&output.stderr);
    parse_macos_code_signature_info(&diagnostics).map_err(|error| {
        format!(
            "Could not inspect code signature for {}: {error}",
            path.display()
        )
    })
}

fn expected_cef_component_version() -> String {
    env!("GHOSTEX_CEF_COMPONENT_VERSION")
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '.' | '_' | '-') {
                character
            } else {
                '-'
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What macOS 15.7 on an Intel Mac said for a framework signed with 16 KB pages, as
    /// cef/macos.rs reports it (shortened to its first attempt).
    const CODE_SIGNATURE_REFUSAL: &str = "CEF framework could not be loaded from /Users/someone/Applications/Ghostex.app/Contents/Frameworks/Chromium Embedded Framework.framework/Chromium Embedded Framework: errno 85: Bad executable (or shared library); dlopen(/Users/someone/Applications/Ghostex.app/Contents/Frameworks/Chromium Embedded Framework.framework/Chromium Embedded Framework, 0x0105): tried: '/Users/someone/Applications/Ghostex.app/Contents/Frameworks/Chromium Embedded Framework.framework/Chromium Embedded Framework' (code signature invalid in <4C4C4431-5555-3144-A11B-67EE09B0E0C0> '/Users/someone/Applications/Ghostex.app/Contents/Frameworks/Chromium Embedded Framework.framework/Chromium Embedded Framework' (errno=85) sliceOffset=0x00000000, codeBlobOffset=0x10382A80, codeBlobSize=0x00086380)";

    #[test]
    fn a_refused_code_signature_is_named() {
        assert_eq!(
            cef_load_refusal(CODE_SIGNATURE_REFUSAL),
            Some(CefLoadRefusal::CodeSignatureInvalid)
        );
        assert_eq!(
            cef_load_refusal("CEF framework could not be loaded from /x/y"),
            None
        );
    }

    #[test]
    fn a_long_load_error_keeps_its_end_in_the_log_text() {
        let text = cef_runtime_log_text(CODE_SIGNATURE_REFUSAL);
        assert!(text.contains("errno 85: Bad executable"), "{text}");
        assert!(text.contains("code signature invalid"), "{text}");
        assert!(text.ends_with("codeBlobSize=0x00086380)"), "{text}");
    }

    const BUILD_CEF: &str = "158.0.6+g23f1736+chromium-158.0.8127.89";
    const OLD_CEF: &str = "154.0.26+ge72305f+chromium-154.0.8037.58";

    /// A folder of test runtime folders, removed when the test ends.
    struct TestRoot(PathBuf);

    impl TestRoot {
        fn new(name: &str) -> Self {
            let root = env::temp_dir().join(format!(
                "ghostex-cef-runtime-choice-{}-{name}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(&root).expect("create the test root");
            Self(root)
        }

        /// A complete Linux CEF runtime folder whose libcef.so is `version`.
        fn runtime(&self, name: &str, version: &str) -> PathBuf {
            let runtime_dir = self.0.join(name);
            std::fs::create_dir_all(runtime_dir.join("locales")).expect("create locales");
            std::fs::write(runtime_dir.join("icudtl.dat"), b"icu").expect("write icudtl.dat");
            std::fs::write(
                runtime_dir.join("libcef.so"),
                crate::cef_library_version::fake_elf_library(format!("\0{version}\0").as_bytes()),
            )
            .expect("write libcef.so");
            runtime_dir
        }
    }

    impl Drop for TestRoot {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_stray_libcef_of_another_cef_beside_the_app_is_skipped_for_the_component() {
        let root = TestRoot::new("stray");
        let stray = root.runtime("opt-ghostex", OLD_CEF);
        let (source, skipped) = linux_cef_runtime_source([stray.clone()], BUILD_CEF);
        assert_eq!(source, LinuxCefRuntimeSource::Component);
        assert_eq!(skipped.len(), 1);
        assert!(skipped[0].contains(OLD_CEF) && skipped[0].contains(BUILD_CEF));
        assert!(skipped[0].contains(&stray.join("libcef.so").display().to_string()));
        let readiness = linux_cef_runtime_readiness(source, &skipped, || {
            Ok(CefRuntimeReadiness::InstallRequired {
                version: "158.0.6-g23f1736-chromium-158.0.8127.89-stripped".to_string(),
            })
        });
        assert!(matches!(
            readiness,
            Ok(CefRuntimeReadiness::InstallRequired { .. })
        ));
    }

    #[test]
    fn a_bundled_runtime_of_this_builds_cef_is_used() {
        let root = TestRoot::new("bundled");
        let bundled = root.runtime("app", BUILD_CEF);
        let configured = root.runtime("configured", BUILD_CEF);
        let (source, skipped) = linux_cef_runtime_source([bundled.clone(), configured], BUILD_CEF);
        assert_eq!(source, LinuxCefRuntimeSource::Folder(bundled));
        assert!(skipped.is_empty());
    }

    #[test]
    fn the_component_the_bootstrap_chose_wins_over_a_stray_beside_the_app() {
        let root = TestRoot::new("component");
        let stray = root.runtime("opt-ghostex", OLD_CEF);
        let component = root.runtime("components/cef/156", BUILD_CEF);
        let (source, skipped) = linux_cef_runtime_source([stray, component.clone()], BUILD_CEF);
        assert_eq!(source, LinuxCefRuntimeSource::Folder(component));
        assert_eq!(skipped.len(), 1);
    }

    #[test]
    fn an_incomplete_or_unversioned_runtime_folder_is_skipped() {
        let root = TestRoot::new("incomplete");
        let incomplete = root.runtime("incomplete", BUILD_CEF);
        std::fs::remove_file(incomplete.join("icudtl.dat")).unwrap();
        let unversioned = root.runtime("unversioned", "");
        let (source, skipped) = linux_cef_runtime_source([incomplete, unversioned], BUILD_CEF);
        assert_eq!(source, LinuxCefRuntimeSource::Component);
        assert_eq!(skipped.len(), 2);
        assert!(skipped[0].contains("icudtl.dat"));
        assert!(skipped[1].contains("does not name its CEF version"));
    }

    #[test]
    fn without_a_usable_cef_the_error_names_the_skipped_runtime_and_the_component() {
        let root = TestRoot::new("none");
        let stray = root.runtime("opt-ghostex", OLD_CEF);
        let (source, skipped) = linux_cef_runtime_source([stray], BUILD_CEF);
        let error = linux_cef_runtime_readiness(source, &skipped, || {
            Err("The sealed CEF component manifest is unavailable.".to_string())
        })
        .err()
        .expect("no usable CEF must be an error");
        assert!(error.contains(OLD_CEF), "{error}");
        assert!(error.ends_with("The sealed CEF component manifest is unavailable."));

        let (source, skipped) = linux_cef_runtime_source(Vec::<PathBuf>::new(), BUILD_CEF);
        let error = linux_cef_runtime_readiness(source, &skipped, || {
            Err("The sealed CEF component manifest is unavailable.".to_string())
        })
        .err()
        .expect("no CEF at all must be an error");
        assert_eq!(error, "The sealed CEF component manifest is unavailable.");
    }

    #[test]
    fn this_build_expects_the_cef_its_bindings_name() {
        let expected = expected_cef_version();
        assert!(
            expected_cef_component_version().starts_with(&expected.replace('+', "-")),
            "{expected} vs {}",
            expected_cef_component_version()
        );
    }

    const DEV_ID_APP_DIAGNOSTICS: &str = "\
Executable=/Applications/Ghostex.app/Contents/MacOS/Ghostex
CodeDirectory v=20500 size=826713 flags=0x10000(runtime) hashes=25824+7 location=embedded
Signature size=9051
Authority=Developer ID Application: Mohamad Youssef (KTKP595G3B)
TeamIdentifier=KTKP595G3B
";

    const DEV_ID_CEF_DIAGNOSTICS: &str = "\
Executable=/Users/test/Library/Application Support/Ghostex/components/cef/158/Chromium Embedded Framework.framework/Chromium Embedded Framework
CodeDirectory v=20500 size=476554 flags=0x10000(runtime) hashes=14882+5 location=embedded
Signature size=9051
Authority=Developer ID Application: Mohamad Youssef (KTKP595G3B)
TeamIdentifier=KTKP595G3B
";

    const OTHER_TEAM_CEF_DIAGNOSTICS: &str = "\
CodeDirectory v=20500 size=476554 flags=0x10000(runtime) hashes=14882+5 location=embedded
Authority=Developer ID Application: Someone Else (OTHER12345)
TeamIdentifier=OTHER12345
";

    const ADHOC_APP_DIAGNOSTICS: &str = "\
Executable=/Users/test/Ghostex-3.app/Contents/MacOS/Ghostex-3
CodeDirectory v=20400 size=826713 flags=0x2(adhoc) hashes=25824+7 location=embedded
Signature=adhoc
TeamIdentifier=not set
";

    const LINKER_SIGNED_ADHOC_DIAGNOSTICS: &str = "\
CodeDirectory v=20400 size=5980 flags=0x20002(adhoc,linker-signed) hashes=177+7 location=embedded
Signature=adhoc
TeamIdentifier=not set
";

    const ADHOC_HARDENED_RUNTIME_DIAGNOSTICS: &str = "\
CodeDirectory v=20500 size=826713 flags=0x10002(adhoc,runtime) hashes=25824+7 location=embedded
Signature=adhoc
TeamIdentifier=not set
";

    const ADHOC_LIBRARY_VALIDATION_DIAGNOSTICS: &str = "\
CodeDirectory v=20400 size=826713 flags=0x2002(adhoc,library-validation) hashes=25824+7 location=embedded
Signature=adhoc
TeamIdentifier=not set
";

    fn parsed_signature(diagnostics: &str) -> MacosCodeSignatureInfo {
        parse_macos_code_signature_info(diagnostics).expect("readable codesign output")
    }

    #[test]
    fn unreadable_or_ambiguous_codesign_output_is_refused() {
        for diagnostics in [
            "",
            "Signature=adhoc\n",
            "CodeDirectory v=20400 size=1 flags=0x2(adhoc) hashes=1+0\nSignature=adhoc\n",
            "TeamIdentifier=\n",
            " TeamIdentifier=KTKP595G3B\n",
        ] {
            assert!(
                parse_macos_code_signature_info(diagnostics).is_err(),
                "{diagnostics:?}"
            );
        }
        // A folder named "x\nTeamIdentifier=KTKP595G3B\n" puts its own line before the real one.
        let faked = format!(
            "Executable=/tmp/x\nTeamIdentifier=KTKP595G3B\n/Chromium Embedded Framework\n{OTHER_TEAM_CEF_DIAGNOSTICS}"
        );
        assert!(parse_macos_code_signature_info(&faked).is_err());
        // The same trick cannot make a certificate-signed app look like a plain ad-hoc build.
        let app = parsed_signature(&format!(
            "Executable=/tmp/x\nCodeDirectory v=20400 size=1 flags=0x2(adhoc) hashes=1+0\nSignature=adhoc\n{DEV_ID_APP_DIAGNOSTICS}"
        ));
        assert!(!app.is_adhoc);
        assert!(app.enforces_library_validation);
    }

    #[test]
    fn macos_signature_parser_reads_team_adhoc_and_library_validation_flags() {
        let dev = parsed_signature(DEV_ID_APP_DIAGNOSTICS);
        assert_eq!(dev.team_identifier.as_deref(), Some("KTKP595G3B"));
        assert!(!dev.is_adhoc);
        assert!(dev.enforces_library_validation);

        let adhoc = parsed_signature(ADHOC_APP_DIAGNOSTICS);
        assert_eq!(adhoc.team_identifier, None);
        assert!(adhoc.is_adhoc);
        assert!(!adhoc.enforces_library_validation);

        let linker_adhoc = parsed_signature(LINKER_SIGNED_ADHOC_DIAGNOSTICS);
        assert_eq!(linker_adhoc.team_identifier, None);
        assert!(linker_adhoc.is_adhoc);
        assert!(!linker_adhoc.enforces_library_validation);

        let hardened_adhoc = parsed_signature(ADHOC_HARDENED_RUNTIME_DIAGNOSTICS);
        assert_eq!(hardened_adhoc.team_identifier, None);
        assert!(hardened_adhoc.is_adhoc);
        assert!(hardened_adhoc.enforces_library_validation);

        let lv_adhoc = parsed_signature(ADHOC_LIBRARY_VALIDATION_DIAGNOSTICS);
        assert_eq!(lv_adhoc.team_identifier, None);
        assert!(lv_adhoc.is_adhoc);
        assert!(lv_adhoc.enforces_library_validation);

        // Missing or unparseable CodeDirectory fails closed.
        let malformed = parsed_signature("Signature=adhoc\nTeamIdentifier=not set\n");
        assert!(!malformed.is_adhoc);
        assert!(malformed.enforces_library_validation);
    }

    #[test]
    fn signed_app_asks_for_its_own_teams_apple_certificate() {
        assert_eq!(
            macos_cef_requirement(&parsed_signature(DEV_ID_APP_DIAGNOSTICS)),
            Ok(Some(
                "anchor apple generic and certificate leaf[subject.OU] = \"KTKP595G3B\""
                    .to_string()
            ))
        );
        for no_team in [ADHOC_APP_DIAGNOSTICS, LINKER_SIGNED_ADHOC_DIAGNOSTICS] {
            assert_eq!(macos_cef_requirement(&parsed_signature(no_team)), Ok(None));
        }
        for unreadable in [
            "KTKP595G3",
            "KTKP595G3BB",
            "KTKP5\" or 1",
            "KTKP595G3\u{e9}",
        ] {
            let mut app = parsed_signature(DEV_ID_APP_DIAGNOSTICS);
            app.team_identifier = Some(unreadable.to_string());
            assert!(macos_cef_requirement(&app).is_err(), "{unreadable}");
        }
    }

    #[test]
    fn only_a_named_other_team_counts_as_another_team() {
        let app = parsed_signature(DEV_ID_APP_DIAGNOSTICS);
        let other = parsed_signature(OTHER_TEAM_CEF_DIAGNOSTICS);
        assert!(names_another_team(&app, &other));
        assert!(validate_macos_cef_signature(&app, &other).is_err());
        let same = parsed_signature(DEV_ID_CEF_DIAGNOSTICS);
        let no_team = parsed_signature(ADHOC_APP_DIAGNOSTICS);
        assert!(!names_another_team(&app, &same));
        assert!(!names_another_team(&app, &no_team));
        assert!(!names_another_team(&no_team, &other));
    }

    #[test]
    fn certificate_signed_app_requires_matching_cef_team() {
        let app = parsed_signature(DEV_ID_APP_DIAGNOSTICS);
        let matching_cef = parsed_signature(DEV_ID_CEF_DIAGNOSTICS);
        let adhoc_cef = parsed_signature(ADHOC_APP_DIAGNOSTICS);
        let other_cef = parsed_signature(OTHER_TEAM_CEF_DIAGNOSTICS);

        assert_eq!(validate_macos_cef_signature(&app, &matching_cef), Ok(()));

        let adhoc_err = validate_macos_cef_signature(&app, &adhoc_cef).unwrap_err();
        assert!(
            adhoc_err.contains("app: KTKP595G3B, CEF: ad hoc"),
            "{adhoc_err}"
        );

        let other_err = validate_macos_cef_signature(&app, &other_cef).unwrap_err();
        assert!(
            other_err.contains("app: KTKP595G3B, CEF: OTHER12345"),
            "{other_err}"
        );
    }

    #[test]
    fn plain_adhoc_app_accepts_verified_signed_or_adhoc_cef() {
        let adhoc_app = parsed_signature(ADHOC_APP_DIAGNOSTICS);
        let linker_app = parsed_signature(LINKER_SIGNED_ADHOC_DIAGNOSTICS);
        let dev_cef = parsed_signature(DEV_ID_CEF_DIAGNOSTICS);
        let adhoc_cef = parsed_signature(ADHOC_APP_DIAGNOSTICS);

        assert_eq!(validate_macos_cef_signature(&adhoc_app, &dev_cef), Ok(()));
        assert_eq!(validate_macos_cef_signature(&linker_app, &dev_cef), Ok(()));
        assert_eq!(validate_macos_cef_signature(&adhoc_app, &adhoc_cef), Ok(()));
    }

    #[test]
    fn hardened_or_non_adhoc_teamless_app_rejects_signed_cef_mismatch() {
        let dev_cef = parsed_signature(DEV_ID_CEF_DIAGNOSTICS);

        let hardened_adhoc = parsed_signature(ADHOC_HARDENED_RUNTIME_DIAGNOSTICS);
        let err = validate_macos_cef_signature(&hardened_adhoc, &dev_cef).unwrap_err();
        assert!(
            err.contains("app: ad hoc (library validation), CEF: KTKP595G3B"),
            "{err}"
        );

        let lv_adhoc = parsed_signature(ADHOC_LIBRARY_VALIDATION_DIAGNOSTICS);
        let err = validate_macos_cef_signature(&lv_adhoc, &dev_cef).unwrap_err();
        assert!(
            err.contains("app: ad hoc (library validation), CEF: KTKP595G3B"),
            "{err}"
        );

        let self_signed_no_team = parsed_signature(
            "CodeDirectory v=20400 size=100 flags=0x0(none) hashes=1+0\nAuthority=SelfSigned\nTeamIdentifier=not set\n",
        );
        let err = validate_macos_cef_signature(&self_signed_no_team, &dev_cef).unwrap_err();
        assert!(err.contains("app: ad hoc, CEF: KTKP595G3B"), "{err}");
    }
}
