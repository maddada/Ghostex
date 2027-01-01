use std::{
    collections::{HashMap, HashSet},
    fs, io,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
};

use super::*;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct VerifiedComponentCacheKey {
    path: PathBuf,
    name: String,
    version: String,
    platform: String,
    sha256: Option<String>,
}

fn verified_component_cache() -> &'static Mutex<HashSet<VerifiedComponentCacheKey>> {
    static CACHE: OnceLock<Mutex<HashSet<VerifiedComponentCacheKey>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashSet::new()))
}

fn invalidate_verified_component_cache(name: &str, version: &str, platform: Option<&str>) {
    if let Ok(mut cache) = verified_component_cache().lock() {
        cache.retain(|entry| {
            !(entry.name == name
                && entry.version == version
                && platform.is_none_or(|p| entry.platform == p))
        });
    }
}

/// Has the next start check `name`'s files again: one that failed may have lost some since.
pub(crate) fn forget_verified_component(name: &str) {
    if let Ok(mut cache) = verified_component_cache().lock() {
        cache.retain(|entry| entry.name != name);
    }
}

pub(crate) const CODE_GRAMMARS_COMPONENT_NAME: &str = "code-grammars";
pub(crate) const CEF_COMPONENT_NAME: &str = "cef";

fn cef_main_library_relpath(platform: &str) -> Option<&'static str> {
    if platform.starts_with("linux-") {
        Some("libcef.so")
    } else if platform.starts_with("windows-") {
        Some("libcef.dll")
    } else if platform.starts_with("darwin-") {
        Some("Chromium Embedded Framework.framework/Chromium Embedded Framework")
    } else {
        None
    }
}

fn report_damaged_component(name: &str, version: &str, reason: &str) {
    log::warn!("component {name} {version} is damaged on the disk: {reason}");
    crate::support_logs::append_always(
        crate::support_logs::GpuiSupportLog::HostLifecycle,
        "componentStore.damagedOnDisk",
        serde_json::json!({
            "component": name,
            "version": version,
            "reason": reason,
        }),
    );
}

pub struct ComponentStore {
    manifest: OnDemandManifest,
    root: PathBuf,
}

struct ScopedPathCleanup {
    paths: Vec<PathBuf>,
}

impl ScopedPathCleanup {
    fn new(paths: impl IntoIterator<Item = PathBuf>) -> Self {
        Self {
            paths: paths.into_iter().collect(),
        }
    }
}

impl Drop for ScopedPathCleanup {
    fn drop(&mut self) {
        for path in &self.paths {
            let _ = remove_component_store_path(path);
        }
    }
}

struct AtomicPathReplacement {
    backup: PathBuf,
    destination: PathBuf,
    previous_moved: bool,
    replacement_installed: bool,
    committed: bool,
}

impl AtomicPathReplacement {
    fn prepare(destination: &Path, backup: &Path) -> Result<Self, String> {
        let mut replacement = Self {
            backup: backup.to_path_buf(),
            destination: destination.to_path_buf(),
            previous_moved: false,
            replacement_installed: false,
            committed: false,
        };
        match destination.symlink_metadata() {
            Ok(_) => {
                integrity::retry_transient_rename(|| fs::rename(destination, backup)).map_err(
                    |error| {
                        format!(
                            "Could not preserve existing component store path {}: {error}",
                            destination.display()
                        )
                    },
                )?;
                replacement.previous_moved = true;
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(format!(
                    "Could not inspect existing component store path {}: {error}",
                    destination.display()
                ));
            }
        }
        Ok(replacement)
    }

    fn install(&mut self, staged: &Path) -> Result<(), String> {
        integrity::retry_transient_rename(|| fs::rename(staged, &self.destination)).map_err(
            |error| {
                format!(
                    "Could not atomically install component store path {}: {error}",
                    self.destination.display()
                )
            },
        )?;
        self.replacement_installed = true;
        Ok(())
    }

    fn commit(mut self) {
        self.committed = true;
        if self.previous_moved {
            if let Err(error) = remove_component_store_path(&self.backup) {
                log::warn!(
                    "Could not remove replaced component store path {} (a later start will clear it): {error}",
                    self.backup.display()
                );
            }
            self.previous_moved = false;
        }
    }
}

impl Drop for AtomicPathReplacement {
    fn drop(&mut self) {
        if self.committed {
            return;
        }
        if self.replacement_installed {
            let _ = remove_component_store_path(&self.destination);
        }
        if self.previous_moved {
            let _ =
                integrity::retry_transient_rename(|| fs::rename(&self.backup, &self.destination));
        }
    }
}

fn remove_component_store_path(path: &Path) -> io::Result<()> {
    match path.symlink_metadata() {
        Ok(metadata) if metadata.file_type().is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

impl ComponentStore {
    pub fn from_manifest(manifest: OnDemandManifest) -> Result<Self, String> {
        let root = component_store_root()?;
        prune_other_versions(&legacy_asset_cache_root()?, &manifest.version);
        Ok(Self { manifest, root })
    }

    #[allow(dead_code)] // component-store query builder API kept complete
    pub fn with_root(manifest: OnDemandManifest, root: PathBuf) -> Self {
        Self { manifest, root }
    }

    pub fn component(&self, name: &str) -> Option<&ComponentDefinition> {
        self.manifest.components.get(name)
    }

    /// The folder names of `name`'s installs other than the version this release seals: what an app
    /// update left behind until the component installs again (Settings > Updates,
    /// app/updates/items.rs). On Windows code-server's folders are hashes, not versions.
    pub fn other_installed_versions(&self, name: &str) -> Vec<String> {
        let Some(component) = self.manifest.components.get(name) else {
            return Vec::new();
        };
        let current = component_version_dir_name(&component.name, &component.component_version);
        let Ok(entries) = fs::read_dir(self.root.join(&component.name)) else {
            return Vec::new();
        };
        let mut versions: Vec<String> = entries
            .flatten()
            .filter(|entry| entry.path().is_dir())
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter(|folder| !folder.starts_with('.') && *folder != current)
            .collect();
        versions.sort();
        versions
    }

    /// An install of `name` for `platform` from a version other than the one this release seals:
    /// what the user installed before an app update brought a new version. One whose archive is
    /// the sealed one (same SHA-256) comes first, else the most recently installed.
    pub fn previous_install_for_platform(
        &self,
        name: &str,
        platform: &str,
    ) -> Option<PreviousInstall> {
        let component = self.manifest.components.get(name)?;
        let current = component_version_dir_name(&component.name, &component.component_version);
        let sealed_sha256 = component
            .platforms
            .get(platform)
            .map(|asset| asset.sha256.as_str());
        let mut found: Vec<(bool, std::time::SystemTime, PreviousInstall)> =
            fs::read_dir(self.root.join(&component.name))
                .ok()?
                .flatten()
                .filter(|entry| {
                    entry.path().is_dir()
                        && entry
                            .file_name()
                            .to_str()
                            .is_some_and(|folder| !folder.starts_with('.') && folder != current)
                })
                .filter_map(|entry| {
                    let path = entry.path().join(platform);
                    let marker = read_install_marker(&path)?;
                    (marker.name == component.name
                        && marker.platform == platform
                        && marker.version != component.component_version
                        && require_identifier(&marker.version, "component version").is_ok())
                    .then_some(())?;
                    let installed_at = path
                        .join(".ghostex-component.json")
                        .metadata()
                        .and_then(|metadata| metadata.modified())
                        .unwrap_or(std::time::UNIX_EPOCH);
                    Some((
                        sealed_sha256 == Some(marker.sha256.as_str()),
                        installed_at,
                        PreviousInstall {
                            version: marker.version,
                            sha256: marker.sha256,
                            path,
                        },
                    ))
                })
                .collect();
        found.sort_by_key(|(same_archive, installed_at, _)| (*same_archive, *installed_at));
        found.pop().map(|(_, _, previous)| previous)
    }

    /// CDXC:Release 2026-11-10 WHY:
    /// A component's version re-keys whenever any of its platforms' inputs change, so an app update can seal a new version whose archive for this platform is byte for byte the one already installed (GitHub #530: 11.0.0 re-keyed code-server for a Windows-only script change and every Linux archive stayed identical). The installed folder is moved under the new version instead of downloading the same bytes again. Returns `None` when there is nothing to adopt or the move failed; the caller then downloads as usual.
    fn adopt_previous_install(
        &self,
        component: &ComponentDefinition,
        platform: &str,
        asset: &ComponentPlatformAsset,
        version_root: &Path,
    ) -> Option<InstalledComponent> {
        let previous = self
            .previous_install_for_platform(&component.name, platform)
            .filter(|previous| previous.sha256 == asset.sha256)?;
        if !matches!(
            self.verify_component_integrity(
                &component.name,
                &previous.version,
                platform,
                &previous.path,
                false,
            ),
            Ok(true)
        ) {
            return None;
        }
        fs::create_dir_all(version_root).ok()?;
        let unique = unique_suffix();
        let staged = version_root.join(format!(".install-{}-{unique}", std::process::id()));
        let backup = version_root.join(format!(".previous-{}-{unique}", std::process::id()));
        let _cleanup = ScopedPathCleanup::new([staged.clone(), backup.clone()]);
        fs::rename(&previous.path, &staged).ok()?;
        if component.name == CODE_SERVER_COMPONENT_NAME && platform.starts_with("windows-") {
            verify_installed_windows_code_server(&staged, &component.component_version, platform)
                .ok()?;
        }
        write_install_marker(
            &staged,
            &component.name,
            &component.component_version,
            platform,
            &asset.sha256,
        )
        .ok()?;
        let mut replacement =
            AtomicPathReplacement::prepare(&version_root.join(platform), &backup).ok()?;
        replacement.install(&staged).ok()?;
        flush_folder(version_root);
        let installed = self
            .verify_after_swap(
                &component.name,
                &component.component_version,
                platform,
                &version_root.join(platform),
                &asset.sha256,
            )
            .ok()?;
        replacement.commit();
        Some(installed)
    }

    #[allow(dead_code)] // component-store query builder API kept complete
    pub fn query(&self, name: &str, version: &str) -> Result<InstalledComponent, String> {
        let platform = current_platform()?;
        self.query_for_platform(name, version, &platform)
    }

    pub fn query_for_platform(
        &self,
        name: &str,
        version: &str,
        platform: &str,
    ) -> Result<InstalledComponent, String> {
        let (installed, path) = self.installed_at(name, version, platform)?;
        // No caller reads `size_bytes`; walking unpacked trees (thousands of files in code-server
        // or the CEF framework) on every availability check and spawn added avoidable cold-launch I/O.
        Ok(InstalledComponent {
            installed,
            name: name.to_string(),
            version: version.to_string(),
            platform: platform.to_string(),
            path,
            size_bytes: 0,
        })
    }

    pub fn query_current(&self, name: &str) -> Result<InstalledComponent, String> {
        let platform = current_platform()?;
        self.query_current_for_platform(name, &platform)
    }

    pub fn query_current_for_platform(
        &self,
        name: &str,
        platform: &str,
    ) -> Result<InstalledComponent, String> {
        let component = self.current_component(name, platform)?;
        self.query_for_platform(&component.name, &component.component_version, platform)
    }

    /// Like `query_current`, but caches a successful deep integrity check in-process for the
    /// lifetime of this run (invalidated on install/reinstall/uninstall). Avoids re-walking
    /// thousands of `code-server` files back-to-back on availability check, spawn, and file-open.
    pub fn query_current_verified_once(&self, name: &str) -> Result<InstalledComponent, String> {
        let platform = current_platform()?;
        self.query_current_verified_once_for_platform(name, &platform)
    }

    pub fn query_current_verified_once_for_platform(
        &self,
        name: &str,
        platform: &str,
    ) -> Result<InstalledComponent, String> {
        let component = self.current_component(name, platform)?;
        let version = component.component_version.as_str();
        let (marked, path) = self.marked_at(&component.name, version, platform)?;
        if !marked {
            return Ok(InstalledComponent {
                installed: false,
                name: component.name.clone(),
                version: version.to_string(),
                platform: platform.to_string(),
                path,
                size_bytes: 0,
            });
        }
        let expected_sha256 = component
            .platforms
            .get(platform)
            .map(|asset| asset.sha256.clone());
        let cache_key = VerifiedComponentCacheKey {
            path: path.clone(),
            name: component.name.clone(),
            version: version.to_string(),
            platform: platform.to_string(),
            sha256: expected_sha256,
        };
        if verified_component_cache()
            .lock()
            .is_ok_and(|cache| cache.contains(&cache_key))
        {
            return Ok(InstalledComponent {
                installed: true,
                name: component.name.clone(),
                version: version.to_string(),
                platform: platform.to_string(),
                path,
                size_bytes: 0,
            });
        }
        let result = self.query_for_platform(&component.name, version, platform)?;
        if result.installed
            && let Ok(mut cache) = verified_component_cache().lock()
        {
            cache.insert(cache_key);
        }
        Ok(result)
    }

    /// Whether the current version is installed and its folder path, without measuring its folder
    /// size (unlike `query_current`, which recursively walks the entire unpacked tree).
    pub fn installed_current_path(&self, name: &str) -> Result<(bool, PathBuf, String), String> {
        self.installed_current_path_for_platform(name, &current_platform()?)
    }

    pub fn installed_current_path_for_platform(
        &self,
        name: &str,
        platform: &str,
    ) -> Result<(bool, PathBuf, String), String> {
        let component = self.current_component(name, platform)?;
        let (installed, path) =
            self.present_at(&component.name, &component.component_version, platform)?;
        Ok((installed, path, component.component_version.clone()))
    }

    /// Whether the current version is installed, for status rows and the Updates list. Unlike
    /// `query_current` it never reads a Windows code-server archive's contents (`present_at`).
    pub fn installed_current(&self, name: &str) -> Result<bool, String> {
        self.installed_current_for_platform(name, &current_platform()?)
    }

    /// `installed_current` for `platform`.
    pub fn installed_current_for_platform(
        &self,
        name: &str,
        platform: &str,
    ) -> Result<bool, String> {
        let component = self.current_component(name, platform)?;
        self.present_at(&component.name, &component.component_version, platform)
            .map(|(installed, _)| installed)
    }

    fn current_component(
        &self,
        name: &str,
        platform: &str,
    ) -> Result<&ComponentDefinition, String> {
        require_identifier(platform, "component platform")?;
        let component = self
            .manifest
            .components
            .get(name)
            .ok_or_else(|| format!("Sealed manifest does not define component {name}"))?;
        if !component.platforms.contains_key(platform) {
            return Err(format!(
                "Sealed manifest does not define {} {} for {platform}",
                component.name, component.component_version
            ));
        }
        Ok(component)
    }

    /// Checks unpacked files against `.ghostex-component-files.json`.
    ///
    /// - `code-grammars`: requires the record and checks every file's SHA-256 (or sizes on cheap
    ///   status checks), so a half-written or corrupted library is never passed to `dlopen`.
    /// - `cef`: keeps existing pre-record installs working without a forced re-download; when the
    ///   record is present, checks all file sizes and (outside `sizes_only`) checks `libcef`'s
    ///   320 KiB sampled digest (`sample_sha256`), catching both truncation and right-size
    ///   power-cut zeroed extents in ~1 ms without reading 285 MB at each run.
    /// - `code-server` and others: keeps pre-record installs working; when the record is present
    ///   and not a cheap status read, checks recorded file sizes.
    /// - Transient open/read errors return `Err(...)` (never `Ok(false)`) so a momentarily locked
    ///   file is never treated as damaged or deleted.
    fn verify_component_integrity_outcome(
        &self,
        name: &str,
        platform: &str,
        path: &Path,
        sizes_only: bool,
    ) -> IntegrityOutcome {
        if name == CODE_GRAMMARS_COMPONENT_NAME {
            verify_recorded_files(path, true, !sizes_only)
        } else if name == CEF_COMPONENT_NAME {
            if sizes_only {
                verify_recorded_files(path, false, false)
            } else if let Some(main_lib) = cef_main_library_relpath(platform) {
                verify_recorded_sizes_and_sample(path, &[main_lib])
            } else {
                verify_recorded_files(path, false, false)
            }
        } else if sizes_only {
            // Avoid walking thousands of code-server files on periodic UI status checks
            // (CDXC:Updates 2026-12-19).
            IntegrityOutcome::Intact
        } else {
            verify_recorded_files(path, false, false)
        }
    }

    fn verify_component_integrity(
        &self,
        name: &str,
        version: &str,
        platform: &str,
        path: &Path,
        sizes_only: bool,
    ) -> Result<bool, String> {
        match self.verify_component_integrity_outcome(name, platform, path, sizes_only) {
            IntegrityOutcome::Intact | IntegrityOutcome::MissingRecord => Ok(true),
            IntegrityOutcome::Damaged(reason) => {
                report_damaged_component(name, version, &reason);
                Ok(false)
            }
            IntegrityOutcome::Unreadable(reason) => Err(format!(
                "Could not verify installed component {name} {version}: {reason}"
            )),
        }
    }

    /// Checks a newly swapped component install. Every file was hashed right before the swap, so
    /// only a wrong marker or confirmed damage (`Damaged`) fails and rolls back the swap; a
    /// transient read lock (`Unreadable`, e.g., virus scanner holding a newly unpacked DLL) counts
    /// as installed with a warning log instead of discarding the verified download.
    fn verify_after_swap(
        &self,
        name: &str,
        version: &str,
        platform: &str,
        destination: &Path,
        expected_sha256: &str,
    ) -> Result<InstalledComponent, String> {
        match installed_marker_matches(destination, name, version, platform, Some(expected_sha256))
        {
            Ok(true) => {}
            Ok(false) => {
                return Err(format!(
                    "Installed component {name} {version} failed post-install marker verification"
                ));
            }
            Err(reason) => {
                log::warn!(
                    "Post-install marker check for {name} {version} could not read the marker right now (keeping newly hashed install): {reason}"
                );
                return Ok(InstalledComponent {
                    installed: true,
                    name: name.to_string(),
                    version: version.to_string(),
                    platform: platform.to_string(),
                    path: destination.to_path_buf(),
                    size_bytes: 0,
                });
            }
        }
        match self.verify_component_integrity_outcome(name, platform, destination, false) {
            IntegrityOutcome::Intact | IntegrityOutcome::MissingRecord => {}
            IntegrityOutcome::Damaged(reason) => {
                report_damaged_component(name, version, &reason);
                return Err(format!(
                    "Installed component {name} {version} failed post-install verification: {reason}"
                ));
            }
            IntegrityOutcome::Unreadable(reason) => {
                log::warn!(
                    "Post-install check for {name} {version} could not read a file right now (keeping newly hashed install): {reason}"
                );
            }
        }
        if name == CODE_SERVER_COMPONENT_NAME && platform.starts_with("windows-") {
            check_installed_windows_code_server_files(destination, version, platform)?;
        }
        Ok(InstalledComponent {
            installed: true,
            name: name.to_string(),
            version: version.to_string(),
            platform: platform.to_string(),
            path: destination.to_path_buf(),
            size_bytes: 0,
        })
    }

    pub(crate) fn swap_and_commit_staged_install(
        &self,
        name: &str,
        version: &str,
        platform: &str,
        expected_sha256: &str,
        install_path: &Path,
        destination: &Path,
        previous_path: &Path,
        after_swap: impl FnOnce(&Path, &Path),
    ) -> Result<InstalledComponent, String> {
        let mut replacement = AtomicPathReplacement::prepare(destination, previous_path)?;
        replacement.install(install_path)?;
        if let Some(version_root) = destination.parent() {
            flush_folder(version_root);
            if let Some(component_root) = version_root.parent() {
                flush_folder(component_root);
            }
        }
        after_swap(destination, previous_path);
        let installed =
            self.verify_after_swap(name, version, platform, destination, expected_sha256)?;
        invalidate_verified_component_cache(name, version, Some(platform));
        replacement.commit();
        Ok(installed)
    }

    /// Whether `version` is installed on `platform` (its marker matches, unpacked files pass
    /// integrity checks, and a Windows code-server's payload checks out), and its folder. This
    /// reads the whole WSL editor archive, which takes seconds: a status read uses `present_at`.
    fn installed_at(
        &self,
        name: &str,
        version: &str,
        platform: &str,
    ) -> Result<(bool, PathBuf), String> {
        let (mut installed, path) = self.marked_at(name, version, platform)?;
        if installed && !self.verify_component_integrity(name, version, platform, &path, false)? {
            installed = false;
        }
        if installed && name == CODE_SERVER_COMPONENT_NAME && platform.starts_with("windows-") {
            verify_installed_windows_code_server(&path, version, platform)?;
        }
        Ok((installed, path))
    }

    /// `installed_at` for status reads: a Windows code-server's files only have to be there.
    ///
    /// CDXC:Updates 2026-12-19 WHY: GitHub #1885. The Updates list is built on the UI thread after every check (every 5 minutes) and when Settings > Updates opens, and this read verified the WSL editor's archive each time (a SHA-256 and two gunzip passes over about 240MB, twice per check), which froze the window for 9 to 28 seconds. The archive is verified when it is installed, when the VS Code view starts and before it is unpacked; a status row never does it.
    fn present_at(
        &self,
        name: &str,
        version: &str,
        platform: &str,
    ) -> Result<(bool, PathBuf), String> {
        let (mut installed, path) = self.marked_at(name, version, platform)?;
        if installed && !self.verify_component_integrity(name, version, platform, &path, true)? {
            installed = false;
        }
        if installed && name == CODE_SERVER_COMPONENT_NAME && platform.starts_with("windows-") {
            check_installed_windows_code_server_files(&path, version, platform)?;
        }
        Ok((installed, path))
    }

    /// Whether the install marker of `version` on `platform` matches, and its folder.
    fn marked_at(
        &self,
        name: &str,
        version: &str,
        platform: &str,
    ) -> Result<(bool, PathBuf), String> {
        require_identifier(name, "component name")?;
        require_identifier(version, "component version")?;
        require_identifier(platform, "component platform")?;
        let path = self
            .root
            .join(name)
            .join(component_version_dir_name(name, version))
            .join(platform);
        let expected_sha256 = self
            .manifest
            .components
            .get(name)
            .filter(|component| component.component_version == version)
            .and_then(|component| component.platforms.get(platform))
            .map(|asset| asset.sha256.as_str());
        let installed = installed_marker_matches(&path, name, version, platform, expected_sha256)?;
        Ok((installed, path))
    }

    /// The current version's folder on this platform when its install marker matches, without
    /// verifying the payload again: for a caller that verifies the files before it unpacks them.
    pub fn current_marked_install(&self, name: &str) -> Result<Option<(String, PathBuf)>, String> {
        let platform = current_platform()?;
        let component = self
            .manifest
            .components
            .get(name)
            .ok_or_else(|| format!("Sealed manifest does not define component {name}"))?;
        let asset = component.platforms.get(&platform).ok_or_else(|| {
            format!(
                "Sealed manifest does not define {} {} for {platform}",
                component.name, component.component_version
            )
        })?;
        require_identifier(&component.name, "component name")?;
        require_identifier(&component.component_version, "component version")?;
        require_identifier(&platform, "component platform")?;
        let path = self
            .root
            .join(&component.name)
            .join(component_version_dir_name(
                &component.name,
                &component.component_version,
            ))
            .join(&platform);
        let installed = installed_marker_matches(
            &path,
            &component.name,
            &component.component_version,
            &platform,
            Some(asset.sha256.as_str()),
        )?;
        Ok(installed.then(|| (component.component_version.clone(), path)))
    }

    pub fn install(
        &self,
        name: &str,
        progress: &mut dyn FnMut(ComponentStoreProgress),
    ) -> Result<InstalledComponent, String> {
        let platform = current_platform()?;
        self.install_for_platform(name, &platform, progress)
    }

    /// Downloads a fresh copy of `name` and swaps it over any existing copy only AFTER the new
    /// download has been verified, unpacked, and flushed. If the download fails (e.g., offline),
    /// the existing copy stays intact on disk.
    pub fn reinstall(
        &self,
        name: &str,
        progress: &mut dyn FnMut(ComponentStoreProgress),
    ) -> Result<InstalledComponent, String> {
        let platform = current_platform()?;
        self.reinstall_for_platform(name, &platform, progress)
    }

    pub fn install_for_platform(
        &self,
        name: &str,
        platform: &str,
        progress: &mut dyn FnMut(ComponentStoreProgress),
    ) -> Result<InstalledComponent, String> {
        self.install_for_platform_inner(name, platform, progress, false)
    }

    pub fn reinstall_for_platform(
        &self,
        name: &str,
        platform: &str,
        progress: &mut dyn FnMut(ComponentStoreProgress),
    ) -> Result<InstalledComponent, String> {
        self.install_for_platform_inner(name, platform, progress, true)
    }

    fn install_for_platform_inner(
        &self,
        name: &str,
        platform: &str,
        progress: &mut dyn FnMut(ComponentStoreProgress),
        replace_existing: bool,
    ) -> Result<InstalledComponent, String> {
        require_identifier(platform, "component platform")?;
        let component = self
            .manifest
            .components
            .get(name)
            .ok_or_else(|| format!("Sealed manifest does not define component {name}"))?;
        let asset = component.platforms.get(platform).ok_or_else(|| {
            format!(
                "Sealed manifest does not define {} {} for {platform}",
                component.name, component.component_version
            )
        })?;
        let component_root = self.root.join(&component.name);
        let version_dir_name =
            component_version_dir_name(&component.name, &component.component_version);
        let version_root = component_root.join(&version_dir_name);
        emit(
            progress,
            component,
            platform,
            asset.size_bytes,
            ComponentStoreProgressPhase::Checking,
        );
        if !replace_existing {
            let current =
                self.query_for_platform(&component.name, &component.component_version, platform)?;
            if current.installed {
                prune_temporary_install_artifacts(&version_root);
                prune_other_versions(&component_root, &version_dir_name);
                emit(
                    progress,
                    component,
                    platform,
                    asset.size_bytes,
                    ComponentStoreProgressPhase::Ready,
                );
                return Ok(current);
            }
            if let Some(adopted) =
                self.adopt_previous_install(component, platform, asset, &version_root)
            {
                prune_temporary_install_artifacts(&version_root);
                prune_other_versions(&component_root, &version_dir_name);
                emit(
                    progress,
                    component,
                    platform,
                    asset.size_bytes,
                    ComponentStoreProgressPhase::Ready,
                );
                return Ok(adopted);
            }
        }

        fs::create_dir_all(&version_root).map_err(|error| {
            format!(
                "Could not create component store directory {}: {error}",
                version_root.display()
            )
        })?;
        prune_temporary_install_artifacts(&version_root);
        let unique = unique_suffix();
        let archive_path = version_root.join(format!(".download-{}-{unique}", std::process::id()));
        let sidecar_path =
            version_root.join(format!(".download-{}-{unique}.sha256", std::process::id()));
        let install_path = version_root.join(format!(".install-{}-{unique}", std::process::id()));
        let destination = version_root.join(platform);
        // Throw away a confirmed-damaged Ghostex-owned code-grammars download before fetching so a
        // broken language file never lingers on disk even offline. Never delete other components
        // (such as the 285 MB browser) or any copy that was merely unreadable before a new,
        // checked download is ready: AtomicPathReplacement swaps them safely once checked.
        if component.name == CODE_GRAMMARS_COMPONENT_NAME
            && destination.symlink_metadata().is_ok()
            && (matches!(
                verify_recorded_files(&destination, true, true),
                IntegrityOutcome::Damaged(_)
            ) || marker_is_malformed(&destination))
        {
            if let Err(error) = remove_owned_component_install(
                &self.root,
                &component.name,
                &version_dir_name,
                platform,
            ) {
                log::warn!(
                    "Could not remove damaged component {} before reinstall: {error}",
                    destination.display()
                );
            }
        }
        let previous_path = version_root.join(format!(".previous-{}-{unique}", std::process::id()));
        let _cleanup = ScopedPathCleanup::new([
            archive_path.clone(),
            sidecar_path.clone(),
            install_path.clone(),
            previous_path.clone(),
        ]);
        let url = download_url(
            component.download_repo(&self.manifest.github_repo),
            &component.download_tag,
            &asset.asset_name,
        );

        emit(
            progress,
            component,
            platform,
            asset.size_bytes,
            ComponentStoreProgressPhase::Downloading,
        );
        download(
            &url,
            &archive_path,
            asset.size_bytes,
            &mut |downloaded_bytes| {
                emit_download_progress(
                    progress,
                    component,
                    platform,
                    asset.size_bytes,
                    downloaded_bytes,
                );
            },
        )?;
        emit(
            progress,
            component,
            platform,
            asset.size_bytes,
            ComponentStoreProgressPhase::Verifying,
        );
        verify_file(&archive_path, &asset.sha256, asset.size_bytes)?;
        if let Some(sidecar_name) = &asset.sha256_sidecar_name {
            let sidecar_url = download_url(
                component.download_repo(&self.manifest.github_repo),
                &component.download_tag,
                sidecar_name,
            );
            download(&sidecar_url, &sidecar_path, 0, &mut |_| {})?;
            let sidecar = fs::read_to_string(&sidecar_path).map_err(|error| {
                format!(
                    "Could not read downloaded component checksum sidecar {}: {error}",
                    sidecar_path.display()
                )
            })?;
            let sidecar_sha256 = parse_code_server_checksum_sidecar(&sidecar, &asset.asset_name)?;
            if sidecar_sha256 != asset.sha256 {
                return Err(format!(
                    "Component checksum sidecar digest mismatch for {}",
                    asset.asset_name
                ));
            }
        }
        // Ghostex's signature, before the quarantine flag goes and before anything is unpacked.
        super::signature::verify_component_signature(component, platform, asset)?;
        remove_macos_quarantine(&archive_path)?;

        emit(
            progress,
            component,
            platform,
            asset.size_bytes,
            ComponentStoreProgressPhase::Installing,
        );
        fs::create_dir_all(&install_path)
            .map_err(|error| format!("Could not prepare atomic component install: {error}"))?;
        unpack_component(&archive_path, &install_path)?;
        remove_macos_quarantine(&install_path)?;
        if component.name == CODE_SERVER_COMPONENT_NAME && platform.starts_with("windows-") {
            verify_installed_windows_code_server(
                &install_path,
                &component.component_version,
                platform,
            )?;
        }
        record_and_flush_staging(&install_path)?;
        write_install_marker(
            &install_path,
            &component.name,
            &component.component_version,
            platform,
            &asset.sha256,
        )?;
        let installed = self.swap_and_commit_staged_install(
            &component.name,
            &component.component_version,
            platform,
            &asset.sha256,
            &install_path,
            &destination,
            &previous_path,
            |_, _| {},
        )?;

        /*
        CDXC:Extensions 2026-08-09:
        A process terminated after downloading or unpacking cannot run its
        normal error cleanup. Once this version has been installed atomically,
        every remaining .download-* or .install-* sibling is obsolete; remove
        those artifacts so a killed first launch does not permanently retain a
        full component archive.
        */
        prune_temporary_install_artifacts(&version_root);

        emit(
            progress,
            component,
            platform,
            asset.size_bytes,
            ComponentStoreProgressPhase::Pruning,
        );
        prune_other_versions(&component_root, &version_dir_name);
        emit(
            progress,
            component,
            platform,
            asset.size_bytes,
            ComponentStoreProgressPhase::Ready,
        );
        Ok(installed)
    }

    pub fn uninstall(&self, name: &str, version: &str) -> Result<bool, String> {
        require_identifier(name, "component name")?;
        require_identifier(version, "component version")?;
        let version_path = self
            .root
            .join(name)
            .join(component_version_dir_name(name, version));
        if !version_path.exists() {
            return Ok(false);
        }
        // First: a removal that stops halfway must not leave a folder that counts as checked.
        invalidate_verified_component_cache(name, version, None);
        fs::remove_dir_all(&version_path)
            .map_err(|error| format!("Could not uninstall component {name} {version}: {error}"))?;
        Ok(true)
    }

    pub fn download_release_asset(
        &self,
        asset_key: &str,
        progress: &mut dyn FnMut(ComponentStoreProgress),
    ) -> Result<PathBuf, String> {
        let asset =
            self.manifest.assets.get(asset_key).ok_or_else(|| {
                format!("Sealed manifest does not define release asset {asset_key}")
            })?;
        let cache_dir = legacy_asset_cache_root()?.join(&self.manifest.version);
        fs::create_dir_all(&cache_dir).map_err(|error| {
            format!(
                "Could not create release asset cache {}: {error}",
                cache_dir.display()
            )
        })?;
        prune_temporary_install_artifacts(&cache_dir);
        let destination = cache_dir.join(&asset.name);
        let compatibility_component = ComponentDefinition {
            name: asset_key.to_string(),
            component_version: self.manifest.version.clone(),
            download_tag: format!("v{}", self.manifest.version),
            github_repo: None,
            platforms: HashMap::new(),
        };
        let platform = current_platform()?;
        emit(
            progress,
            &compatibility_component,
            &platform,
            asset.bytes,
            ComponentStoreProgressPhase::Checking,
        );
        if destination.is_file() && verify_file(&destination, &asset.sha256, asset.bytes).is_ok() {
            emit(
                progress,
                &compatibility_component,
                &platform,
                asset.bytes,
                ComponentStoreProgressPhase::Ready,
            );
            return Ok(destination);
        }
        let temporary = cache_dir.join(format!(
            ".download-{}-{}",
            std::process::id(),
            unique_suffix()
        ));
        let previous = cache_dir.join(format!(
            ".previous-{}-{}",
            std::process::id(),
            unique_suffix()
        ));
        let _cleanup = ScopedPathCleanup::new([temporary.clone(), previous.clone()]);
        emit(
            progress,
            &compatibility_component,
            &platform,
            asset.bytes,
            ComponentStoreProgressPhase::Downloading,
        );
        let url = download_url(
            &self.manifest.github_repo,
            &compatibility_component.download_tag,
            &asset.name,
        );
        download(&url, &temporary, asset.bytes, &mut |downloaded_bytes| {
            emit_download_progress(
                progress,
                &compatibility_component,
                &platform,
                asset.bytes,
                downloaded_bytes,
            );
        })?;
        emit(
            progress,
            &compatibility_component,
            &platform,
            asset.bytes,
            ComponentStoreProgressPhase::Verifying,
        );
        verify_file(&temporary, &asset.sha256, asset.bytes)?;
        remove_macos_quarantine(&temporary)?;
        flush_file_best_effort(&temporary);
        let mut replacement = AtomicPathReplacement::prepare(&destination, &previous)?;
        replacement.install(&temporary)?;
        replacement.commit();
        flush_folder(&cache_dir);
        emit(
            progress,
            &compatibility_component,
            &platform,
            asset.bytes,
            ComponentStoreProgressPhase::Ready,
        );
        Ok(destination)
    }
}
