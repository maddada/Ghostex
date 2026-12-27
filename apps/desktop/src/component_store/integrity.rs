//! On-disk integrity records and durable writes for unpacked components.
//!
//! CDXC:Components 2026-12-27 WHY:
//! A power cut or interrupted write can leave an unpacked component file (such as
//! `libghostex_code_grammars.so` or `libcef.so`) empty or half-written while
//! `.ghostex-component.json` still records the archive's download checksum. On Linux, `dlopen` on a
//! half-written shared library terminates the whole app with `SIGBUS` (exit 135), which Rust cannot
//! catch, so trying to load the library is not a safe check. Every install now flushes unpacked
//! files to disk and records each regular file's size and SHA-256 in
//! `.ghostex-component-files.json` before the atomic rename into place. Lookups compare sizes
//! (and SHA-256 for libraries loaded into the app) before anything opens them; a damaged download
//! is removed from Ghostex's component store and fetched again.
//!
//! Existing installs created before this record existed have no `.ghostex-component-files.json`:
//! callers choose `require_record = true` for `code-grammars` (small, and a broken 14.3.0 copy
//! would still crash) and `require_record = false` for `cef` and `code-server` so updating Ghostex
//! does not force users to re-download hundreds of megabytes.

use std::{
    collections::HashMap,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Component, Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use super::manifest::valid_sha256;

/// Per-file sizes and SHA-256 checksums for an installed component, written beside
/// `.ghostex-component.json` before the staging folder is renamed into place.
pub(crate) const INSTALLED_FILES_RECORD_NAME: &str = ".ghostex-component-files.json";

/// Components with at most this many regular files flush every file individually before rename
/// (`code-grammars` has 3 files, `cef` ~100). Larger trees (`code-server`, ~5,500 files) hash
/// every file and flush executables, native libraries, archives and manifests plus the records.
const FULL_SYNC_FILE_LIMIT: usize = 500;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) struct InstalledFileRecord {
    /// Relative path below the component's `<platform>` folder, using `/` on every platform.
    pub(crate) path: String,
    pub(crate) size: u64,
    pub(crate) sha256: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum IntegrityOutcome {
    /// The record exists and every checked file matched it.
    Intact,
    /// No `.ghostex-component-files.json` exists yet (an install from before this record).
    MissingRecord,
    /// A file is missing, is not a regular file, has a wrong size or checksum, or the record is
    /// missing/unreadable when required.
    Damaged(String),
}

/// Computes `(size, lowercase hex SHA-256)` for `file`.
pub(crate) fn digest_file(file: &mut File) -> io::Result<(u64, String)> {
    let mut hasher = Sha256::new();
    let mut size = 0_u64;
    let mut buffer = [0_u8; 256 * 1024];
    loop {
        match file.read(&mut buffer)? {
            0 => return Ok((size, hex::encode(hasher.finalize()))),
            read => {
                size = size.saturating_add(read as u64);
                hasher.update(&buffer[..read]);
            }
        }
    }
}

/// Best-effort fsync of a single file. On Windows `FlushFileBuffers` requires write access, so a
/// read-only file is opened read-only and skipped for sync instead of failing.
pub(crate) fn flush_file_best_effort(path: &Path) {
    let opened = if cfg!(windows) {
        OpenOptions::new().read(true).write(true).open(path)
    } else {
        File::open(path)
    };
    if let Ok(file) = opened {
        let _ = file.sync_all();
    }
}

/// Best-effort fsync of a directory entry update (rename / create). Some filesystems refuse to
/// sync directory descriptors.
#[cfg(unix)]
pub(crate) fn flush_folder(folder: &Path) {
    if let Ok(opened) = File::open(folder) {
        let _ = opened.sync_all();
    }
}

#[cfg(not(unix))]
pub(crate) fn flush_folder(_folder: &Path) {}

/// Writes `bytes` to `path` and flushes it to disk before returning.
pub(crate) fn write_and_sync(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = File::create(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

fn should_sync_in_large_tree(relative: &str) -> bool {
    let name = relative.rsplit('/').next().unwrap_or(relative);
    matches!(
        name,
        "node" | "node.exe" | "entry.js" | "server-main.js" | "package.json"
    ) || [
        ".so", ".dylib", ".dll", ".exe", ".node", ".gz", ".xz", ".sha256", ".json",
    ]
    .iter()
    .any(|ext| name.ends_with(ext))
}

fn safe_relative_path(path: &str) -> bool {
    if path.is_empty() || path.starts_with('/') || path.contains('\\') {
        return false;
    }
    let mut count = 0usize;
    for component in Path::new(path).components() {
        match component {
            Component::Normal(_) => count += 1,
            _ => return false,
        }
    }
    count > 0
}

/// Walks `staging` without following symlinks, hashes every regular file, flushes files to disk,
/// writes `.ghostex-component-files.json` (flushed), and flushes visited folders.
pub(crate) fn record_and_flush_staging(staging: &Path) -> Result<(), String> {
    let mut folders = vec![staging.to_path_buf()];
    let mut regular_files: Vec<(PathBuf, String)> = Vec::new();
    let mut index = 0;
    while let Some(folder) = folders.get(index).cloned() {
        index += 1;
        let entries = fs::read_dir(&folder).map_err(|error| {
            format!(
                "Could not inspect unpacked component directory {}: {error}",
                folder.display()
            )
        })?;
        for entry in entries {
            let entry = entry.map_err(|error| {
                format!(
                    "Could not read unpacked component entry in {}: {error}",
                    folder.display()
                )
            })?;
            let kind = entry.file_type().map_err(|error| {
                format!(
                    "Could not inspect unpacked component entry {}: {error}",
                    entry.path().display()
                )
            })?;
            let path = entry.path();
            if kind.is_symlink() {
                continue;
            }
            if kind.is_dir() {
                folders.push(path);
                continue;
            }
            if !kind.is_file() {
                continue;
            }
            let relative = path
                .strip_prefix(staging)
                .unwrap_or(&path)
                .iter()
                .map(|part| part.to_str())
                .collect::<Option<Vec<_>>>()
                .ok_or_else(|| {
                    format!(
                        "Unpacked component path is not valid UTF-8: {}",
                        path.display()
                    )
                })?
                .join("/");
            if relative == ".ghostex-component.json" || relative == INSTALLED_FILES_RECORD_NAME {
                continue;
            }
            regular_files.push((path, relative));
        }
    }

    let sync_every_file = regular_files.len() <= FULL_SYNC_FILE_LIMIT;
    let mut records = Vec::with_capacity(regular_files.len());
    for (file_path, relative) in regular_files {
        let should_sync = sync_every_file || should_sync_in_large_tree(&relative);
        let (mut opened, can_sync) = if should_sync && cfg!(windows) {
            match OpenOptions::new().read(true).write(true).open(&file_path) {
                Ok(file) => (file, true),
                Err(error) if error.kind() == io::ErrorKind::PermissionDenied => (
                    File::open(&file_path).map_err(|open_err| {
                        format!(
                            "Could not open unpacked component file {}: {open_err}",
                            file_path.display()
                        )
                    })?,
                    false,
                ),
                Err(error) => {
                    return Err(format!(
                        "Could not open unpacked component file {}: {error}",
                        file_path.display()
                    ));
                }
            }
        } else {
            let file = File::open(&file_path).map_err(|error| {
                format!(
                    "Could not open unpacked component file {}: {error}",
                    file_path.display()
                )
            })?;
            (file, should_sync)
        };
        let (size, sha256) = digest_file(&mut opened).map_err(|error| {
            format!(
                "Could not hash unpacked component file {}: {error}",
                file_path.display()
            )
        })?;
        if can_sync {
            opened.sync_all().map_err(|error| {
                format!(
                    "Could not flush unpacked component file {}: {error}",
                    file_path.display()
                )
            })?;
        }
        records.push(InstalledFileRecord {
            path: relative,
            size,
            sha256,
        });
    }
    records.sort_by(|left, right| left.path.cmp(&right.path));

    let encoded = serde_json::to_vec(&records)
        .map_err(|error| format!("Could not encode component file record: {error}"))?;
    write_and_sync(&staging.join(INSTALLED_FILES_RECORD_NAME), &encoded)
        .map_err(|error| format!("Could not write component file record: {error}"))?;
    for folder in &folders {
        flush_folder(folder);
    }
    Ok(())
}

fn read_records(dir: &Path) -> Result<Option<Vec<InstalledFileRecord>>, String> {
    let record_path = dir.join(INSTALLED_FILES_RECORD_NAME);
    let data = match fs::read(&record_path) {
        Ok(data) => data,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("could not read file record: {error}")),
    };
    let records: Vec<InstalledFileRecord> = serde_json::from_slice(&data)
        .map_err(|error| format!("file record is malformed: {error}"))?;
    if records.is_empty() {
        return Err("file record lists no files".to_string());
    }
    for record in &records {
        if !safe_relative_path(&record.path) || !valid_sha256(&record.sha256) {
            return Err("file record contains an invalid entry".to_string());
        }
    }
    Ok(Some(records))
}

/// Verifies an installed component folder against `.ghostex-component-files.json`.
///
/// - When `require_record` is `true` (`code-grammars`), a missing record counts as `Damaged`.
/// - When `verify_hashes` is `true`, every recorded file's SHA-256 is verified; otherwise only
///   file existence, regular-file type (no symlinks), and exact byte size are verified.
pub(crate) fn verify_recorded_files(
    dir: &Path,
    require_record: bool,
    verify_hashes: bool,
) -> IntegrityOutcome {
    let records = match read_records(dir) {
        Ok(Some(records)) => records,
        Ok(None) => {
            return if require_record {
                IntegrityOutcome::Damaged("installed file record is missing".to_string())
            } else {
                IntegrityOutcome::MissingRecord
            };
        }
        Err(reason) => return IntegrityOutcome::Damaged(reason),
    };
    for record in &records {
        let target = dir.join(&record.path);
        let meta = match fs::symlink_metadata(&target) {
            Ok(meta) => meta,
            Err(error) => {
                return IntegrityOutcome::Damaged(format!("{} is missing ({error})", record.path));
            }
        };
        if !meta.is_file() {
            return IntegrityOutcome::Damaged(format!("{} is not a regular file", record.path));
        }
        if meta.len() != record.size {
            return IntegrityOutcome::Damaged(format!(
                "{} has {} bytes, expected {}",
                record.path,
                meta.len(),
                record.size
            ));
        }
        if verify_hashes {
            let mut opened = match File::open(&target) {
                Ok(opened) => opened,
                Err(error) => {
                    return IntegrityOutcome::Damaged(format!(
                        "{} could not be opened ({error})",
                        record.path
                    ));
                }
            };
            match digest_file(&mut opened) {
                Ok((size, sha256)) if size == record.size && sha256 == record.sha256 => {}
                Ok((size, _)) if size != record.size => {
                    return IntegrityOutcome::Damaged(format!(
                        "{} size changed while checking ({size} != {})",
                        record.path, record.size
                    ));
                }
                Ok(_) => {
                    return IntegrityOutcome::Damaged(format!(
                        "{} checksum does not match what was installed",
                        record.path
                    ));
                }
                Err(error) => {
                    return IntegrityOutcome::Damaged(format!(
                        "{} could not be read ({error})",
                        record.path
                    ));
                }
            }
        }
    }
    IntegrityOutcome::Intact
}

/// Checks every recorded file's size and verifies the SHA-256 of the named relative paths (used for
/// `cef`, where hashing `libcef.so` / `libcef.dll` before `dlopen` / `LoadLibrary` catches
/// same-size corruption without hashing every `.pak`/locale file).
pub(crate) fn verify_recorded_sizes_and_hashes(
    dir: &Path,
    hashed_paths: &[&str],
) -> IntegrityOutcome {
    let records = match read_records(dir) {
        Ok(Some(records)) => records,
        Ok(None) => return IntegrityOutcome::MissingRecord,
        Err(reason) => return IntegrityOutcome::Damaged(reason),
    };
    let by_path: HashMap<&str, &InstalledFileRecord> = records
        .iter()
        .map(|record| (record.path.as_str(), record))
        .collect();
    for record in &records {
        let target = dir.join(&record.path);
        let meta = match fs::symlink_metadata(&target) {
            Ok(meta) => meta,
            Err(error) => {
                return IntegrityOutcome::Damaged(format!("{} is missing ({error})", record.path));
            }
        };
        if !meta.is_file() || meta.len() != record.size {
            return IntegrityOutcome::Damaged(format!(
                "{} is missing or truncated ({} != {})",
                record.path,
                meta.len(),
                record.size
            ));
        }
    }
    for rel in hashed_paths {
        let Some(record) = by_path.get(rel) else {
            continue;
        };
        let target = dir.join(&record.path);
        let mut opened = match File::open(&target) {
            Ok(opened) => opened,
            Err(error) => {
                return IntegrityOutcome::Damaged(format!(
                    "{} could not be opened ({error})",
                    record.path
                ));
            }
        };
        match digest_file(&mut opened) {
            Ok((size, sha256)) if size == record.size && sha256 == record.sha256 => {}
            Ok(_) => {
                return IntegrityOutcome::Damaged(format!(
                    "{} checksum does not match what was installed",
                    record.path
                ));
            }
            Err(error) => {
                return IntegrityOutcome::Damaged(format!(
                    "{} could not be read ({error})",
                    record.path
                ));
            }
        }
    }
    IntegrityOutcome::Intact
}

/// Removes ONLY a Ghostex-owned downloaded component install at
/// `<root>/<component>/<version_dir>/<platform>`, refusing symlinks at any parent segment so
/// nothing outside Ghostex's component store can ever be deleted.
pub(crate) fn remove_owned_component_install(
    root: &Path,
    component_name: &str,
    version_dir: &str,
    platform: &str,
) -> io::Result<()> {
    let plain = |segment: &str| {
        !segment.is_empty() && segment != "." && segment != ".." && !segment.contains(['/', '\\'])
    };
    if !plain(component_name) || !plain(version_dir) || !plain(platform) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "component path segment is not a plain identifier",
        ));
    }
    let component_root = root.join(component_name);
    if !component_root
        .symlink_metadata()
        .is_ok_and(|meta| meta.is_dir())
    {
        return Ok(());
    }
    let version_root = component_root.join(version_dir);
    if !version_root
        .symlink_metadata()
        .is_ok_and(|meta| meta.is_dir())
    {
        return Ok(());
    }
    let target = version_root.join(platform);
    match target.symlink_metadata() {
        Ok(meta) if meta.is_dir() => fs::remove_dir_all(&target),
        Ok(_) => fs::remove_file(&target),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::component_store::{
        ComponentDefinition, ComponentPlatformAsset, ComponentStore, OnDemandManifest,
    };
    use flate2::{Compression, write::GzEncoder};
    use std::net::TcpListener;
    use std::sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    };
    use std::thread;

    static ENV_LOCK: Mutex<()> = Mutex::new(());

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(label: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "ghostex-component-integrity-{}-{label}-{}",
                std::process::id(),
                crate::component_store::unique_suffix()
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).expect("create temp test dir");
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn build_tar_gz(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut tar_bytes = Vec::new();
        {
            let mut builder = tar::Builder::new(&mut tar_bytes);
            for (name, body) in entries {
                let mut header = tar::Header::new_gnu();
                header.set_size(body.len() as u64);
                header.set_mode(0o644);
                header.set_cksum();
                builder
                    .append_data(&mut header, *name, *body)
                    .expect("append tar entry");
            }
            builder.finish().expect("finish tar");
        }
        let mut gz = GzEncoder::new(Vec::new(), Compression::default());
        gz.write_all(&tar_bytes).expect("compress tar");
        gz.finish().expect("finish gzip")
    }

    fn sha256_hex(bytes: &[u8]) -> String {
        hex::encode(Sha256::digest(bytes))
    }

    fn test_manifest(
        component: &str,
        version: &str,
        platform: &str,
        asset_name: &str,
        archive_bytes: &[u8],
    ) -> OnDemandManifest {
        let mut platforms = HashMap::new();
        platforms.insert(
            platform.to_string(),
            ComponentPlatformAsset {
                asset_name: asset_name.to_string(),
                sha256_sidecar_name: None,
                sha256: sha256_hex(archive_bytes),
                size_bytes: archive_bytes.len() as u64,
                signature: None,
            },
        );
        let mut components = HashMap::new();
        components.insert(
            component.to_string(),
            ComponentDefinition {
                name: component.to_string(),
                component_version: version.to_string(),
                download_tag: format!("{component}-{version}"),
                github_repo: Some("maddada/ghostex-components".to_string()),
                platforms,
            },
        );
        OnDemandManifest {
            version: "14.3.0".to_string(),
            github_repo: "maddada/Ghostex".to_string(),
            assets: HashMap::new(),
            components,
        }
    }

    #[cfg(debug_assertions)]
    struct MockServer {
        url: String,
        hits: Arc<AtomicUsize>,
        stop: Arc<AtomicBool>,
        handle: Option<thread::JoinHandle<()>>,
    }

    #[cfg(debug_assertions)]
    impl MockServer {
        fn start(body: Vec<u8>, cut_half: bool) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock server");
            let addr = listener.local_addr().expect("local addr");
            listener
                .set_nonblocking(true)
                .expect("nonblocking listener");
            let hits = Arc::new(AtomicUsize::new(0));
            let stop = Arc::new(AtomicBool::new(false));
            let hits_bg = Arc::clone(&hits);
            let stop_bg = Arc::clone(&stop);
            let handle = thread::spawn(move || {
                while !stop_bg.load(Ordering::Acquire) {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            let _ = stream.set_nonblocking(false);
                            hits_bg.fetch_add(1, Ordering::AcqRel);
                            let mut req = [0u8; 1024];
                            let _ = stream.read(&mut req);
                            let header = format!(
                                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                body.len()
                            );
                            let _ = stream.write_all(header.as_bytes());
                            if cut_half {
                                let _ = stream.write_all(&body[..body.len() / 2]);
                            } else {
                                let _ = stream.write_all(&body);
                            }
                            let _ = stream.flush();
                        }
                        Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                            thread::sleep(std::time::Duration::from_millis(10));
                        }
                        Err(_) => break,
                    }
                }
            });
            Self {
                url: format!("http://{addr}"),
                hits,
                stop,
                handle: Some(handle),
            }
        }
    }

    #[cfg(debug_assertions)]
    impl Drop for MockServer {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Release);
            if let Some(handle) = self.handle.take() {
                let _ = handle.join();
            }
        }
    }

    #[cfg(debug_assertions)]
    #[test]
    fn code_grammars_detects_every_damage_kind_and_repairs_itself() {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let root = TempDir::new("grammars-repair");
        let lib_bytes = vec![0x7f, b'E', b'L', b'F']
            .into_iter()
            .chain((0..65_536u32).map(|i| (i % 251) as u8))
            .collect::<Vec<u8>>();
        let json_bytes =
            br#"{"componentVersion":"1.0.0-test","platform":"linux-x64","library":"libghostex_code_grammars.so","packAbi":1}"#;
        let archive = build_tar_gz(&[
            ("code-grammars.json", json_bytes),
            ("libghostex_code_grammars.so", &lib_bytes),
        ]);
        let manifest = test_manifest(
            "code-grammars",
            "1.0.0-test",
            "linux-x64",
            "code-grammars-1.0.0-test-linux-x64.tar.gz",
            &archive,
        );
        let store = ComponentStore::with_root(manifest, root.0.clone());
        let server = MockServer::start(archive, false);

        let previous_base = std::env::var_os("GHOSTEX_ON_DEMAND_BASE_URL");
        unsafe { std::env::set_var("GHOSTEX_ON_DEMAND_BASE_URL", &server.url) };

        let installed = store
            .install_for_platform("code-grammars", "linux-x64", &mut |_| {})
            .expect("initial install");
        assert!(installed.installed);
        assert!(installed.path.join(INSTALLED_FILES_RECORD_NAME).is_file());
        let lib_path = installed.path.join("libghostex_code_grammars.so");
        let record_path = installed.path.join(INSTALLED_FILES_RECORD_NAME);
        let marker_path = installed.path.join(".ghostex-component.json");
        assert_eq!(fs::read(&lib_path).unwrap(), lib_bytes);

        let hits_before = server.hits.load(Ordering::Acquire);
        assert!(
            store
                .query_for_platform("code-grammars", "1.0.0-test", "linux-x64")
                .unwrap()
                .installed
        );
        assert_eq!(server.hits.load(Ordering::Acquire), hits_before);

        // Every damage case must be noticed BEFORE loading (`installed == false`) and repaired by
        // re-downloading when `install_for_platform` runs.
        for case in [
            "half",
            "empty",
            "missing",
            "same-size-corrupt",
            "record-missing",
            "record-half",
            "marker-half",
        ] {
            match case {
                "half" => {
                    let f = OpenOptions::new().write(true).open(&lib_path).unwrap();
                    f.set_len((lib_bytes.len() / 2) as u64).unwrap();
                }
                "empty" => {
                    fs::write(&lib_path, b"").unwrap();
                }
                "missing" => {
                    fs::remove_file(&lib_path).unwrap();
                }
                "same-size-corrupt" => {
                    let mut mutated = lib_bytes.clone();
                    let mid = mutated.len() / 2;
                    mutated[mid] ^= 0xff;
                    fs::write(&lib_path, &mutated).unwrap();
                }
                "record-missing" => {
                    fs::remove_file(&record_path).unwrap();
                }
                "record-half" => {
                    let data = fs::read(&record_path).unwrap();
                    fs::write(&record_path, &data[..data.len() / 2]).unwrap();
                }
                "marker-half" => {
                    fs::write(&marker_path, b"{\"name\":\"code-grammars").unwrap();
                }
                _ => unreachable!(),
            }

            let queried = store
                .query_for_platform("code-grammars", "1.0.0-test", "linux-x64")
                .expect("query must not fail on damaged install");
            assert!(
                !queried.installed,
                "case {case}: damaged component must not report installed"
            );

            let repaired = store
                .install_for_platform("code-grammars", "linux-x64", &mut |_| {})
                .unwrap_or_else(|error| panic!("case {case}: repair install failed: {error}"));
            assert!(
                repaired.installed,
                "case {case}: repaired must be installed"
            );
            assert_eq!(
                fs::read(&lib_path).unwrap(),
                lib_bytes,
                "case {case}: repaired library bytes must match"
            );
        }

        match previous_base {
            Some(value) => unsafe { std::env::set_var("GHOSTEX_ON_DEMAND_BASE_URL", value) },
            None => unsafe { std::env::remove_var("GHOSTEX_ON_DEMAND_BASE_URL") },
        }
    }

    #[cfg(debug_assertions)]
    #[test]
    fn cut_off_download_and_offline_damaged_file_leave_no_broken_file_behind() {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let root = TempDir::new("grammars-cutoff-offline");
        let lib_bytes = vec![0x42u8; 64 * 1024];
        let json_bytes =
            br#"{"componentVersion":"1.0.0-test","platform":"linux-x64","library":"libghostex_code_grammars.so","packAbi":1}"#;
        let archive = build_tar_gz(&[
            ("code-grammars.json", json_bytes),
            ("libghostex_code_grammars.so", &lib_bytes),
        ]);
        let manifest = test_manifest(
            "code-grammars",
            "1.0.0-test",
            "linux-x64",
            "code-grammars-1.0.0-test-linux-x64.tar.gz",
            &archive,
        );
        let store = ComponentStore::with_root(manifest, root.0.clone());

        let previous_base = std::env::var_os("GHOSTEX_ON_DEMAND_BASE_URL");

        // 1. Cut-off download leaves nothing at destination and no leftover temp files.
        let cut_server = MockServer::start(archive.clone(), true);
        unsafe { std::env::set_var("GHOSTEX_ON_DEMAND_BASE_URL", &cut_server.url) };
        let err = store
            .install_for_platform("code-grammars", "linux-x64", &mut |_| {})
            .expect_err("cut-off download must fail");
        assert!(!err.is_empty());
        let version_root = root.0.join("code-grammars").join("1.0.0-test");
        assert!(
            !version_root.join("linux-x64").exists(),
            "cut-off download must not populate destination"
        );
        let leftovers: Vec<_> = fs::read_dir(&version_root)
            .into_iter()
            .flatten()
            .flatten()
            .collect();
        assert!(
            leftovers.is_empty(),
            "cut-off download must clean up temp files, found: {leftovers:?}"
        );
        drop(cut_server);

        // 2. A broken file on disk with no internet is noticed and thrown away before failing.
        let good_server = MockServer::start(archive, false);
        unsafe { std::env::set_var("GHOSTEX_ON_DEMAND_BASE_URL", &good_server.url) };
        let installed = store
            .install_for_platform("code-grammars", "linux-x64", &mut |_| {})
            .expect("good install");
        drop(good_server);

        let lib_path = installed.path.join("libghostex_code_grammars.so");
        let f = OpenOptions::new().write(true).open(&lib_path).unwrap();
        f.set_len((lib_bytes.len() / 2) as u64).unwrap();

        // Point to an unreachable loopback port (bound then immediately dropped).
        let closed_port = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        unsafe {
            std::env::set_var(
                "GHOSTEX_ON_DEMAND_BASE_URL",
                format!("http://127.0.0.1:{closed_port}"),
            )
        };

        assert!(
            !store
                .query_for_platform("code-grammars", "1.0.0-test", "linux-x64")
                .unwrap()
                .installed
        );
        assert!(
            store
                .install_for_platform("code-grammars", "linux-x64", &mut |_| {})
                .is_err()
        );
        assert!(
            !installed.path.exists(),
            "broken downloaded component must be deleted even when offline"
        );

        match previous_base {
            Some(value) => unsafe { std::env::set_var("GHOSTEX_ON_DEMAND_BASE_URL", value) },
            None => unsafe { std::env::remove_var("GHOSTEX_ON_DEMAND_BASE_URL") },
        }
    }

    #[test]
    fn existing_cef_without_record_stays_usable_while_recorded_damage_is_caught() {
        let root = TempDir::new("cef-compat");
        let archive = b"dummy-cef-archive";
        let manifest = test_manifest(
            "cef",
            "158.0.6-test",
            "linux-x64",
            "cef-158.0.6-test-linux-x64.tar.gz",
            archive,
        );
        let store = ComponentStore::with_root(manifest, root.0.clone());
        let dir = root.0.join("cef").join("158.0.6-test").join("linux-x64");
        fs::create_dir_all(&dir).unwrap();
        let lib_bytes = vec![0x99u8; 4096];
        fs::write(dir.join("libcef.so"), &lib_bytes).unwrap();
        fs::write(dir.join("icudtl.dat"), b"icu-data").unwrap();
        crate::component_store::write_install_marker(
            &dir,
            "cef",
            "158.0.6-test",
            "linux-x64",
            &sha256_hex(archive),
        )
        .unwrap();

        // Pre-14.4 install without .ghostex-component-files.json stays installed (no forced 150 MB
        // re-download on update).
        assert!(
            store
                .installed_current_for_platform("cef", "linux-x64")
                .unwrap()
        );
        assert!(
            store
                .query_for_platform("cef", "158.0.6-test", "linux-x64")
                .unwrap()
                .installed
        );

        // Once the file record is written, both size truncation and same-size corruption of
        // libcef.so are caught.
        record_and_flush_staging(&dir).unwrap();
        assert!(
            store
                .installed_current_for_platform("cef", "linux-x64")
                .unwrap()
        );

        let mut corrupted = lib_bytes.clone();
        corrupted[100] ^= 0xff;
        fs::write(dir.join("libcef.so"), &corrupted).unwrap();
        assert!(
            !store
                .query_for_platform("cef", "158.0.6-test", "linux-x64")
                .unwrap()
                .installed,
            "same-size corruption of libcef.so must be caught"
        );

        fs::write(dir.join("libcef.so"), &lib_bytes[..100]).unwrap();
        assert!(
            !store
                .installed_current_for_platform("cef", "linux-x64")
                .unwrap(),
            "truncated libcef.so must be caught by status checks too"
        );
    }

    #[test]
    fn remove_owned_component_install_never_deletes_outside_store() {
        let root = TempDir::new("owned-only");
        let outside = TempDir::new("outside-user-files");
        let user_cpp = outside.0.join("important.cpp");
        fs::write(&user_cpp, b"int main() { return 0; }\n").unwrap();

        // Path traversal must be refused.
        assert!(remove_owned_component_install(&root.0, "..", "1.0.0", "linux-x64").is_err());
        assert!(
            remove_owned_component_install(&root.0, "code-grammars", "../outside", "linux-x64")
                .is_err()
        );

        #[cfg(unix)]
        {
            let version_root = root.0.join("code-grammars").join("1.0.0");
            fs::create_dir_all(&version_root).unwrap();
            std::os::unix::fs::symlink(&outside.0, version_root.join("linux-x64")).unwrap();
            remove_owned_component_install(&root.0, "code-grammars", "1.0.0", "linux-x64")
                .expect("removing symlink leaf succeeds without following it");
            assert!(
                user_cpp.is_file(),
                "user file outside component store must NEVER be deleted"
            );
            assert!(!version_root.join("linux-x64").exists());
        }
    }
}
