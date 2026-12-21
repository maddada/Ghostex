//! Offline migration. Run without arguments for the inventory. Quit Ghostex,
//! its helpers and QA scripts, back up the listed files, then pass
//! --offline-backed-up and the approved groups, e.g. widths stars drawings.
//! Never run during application startup. Existing targets and cross-device
//! renames fail closed. Each complete rename is its own restart checkpoint.
use ghostex_paths::{durable_file::write_durably, GhostexPaths};
use serde_json::Value;
use std::{collections::BTreeSet, env, fs, io, path::Path};

struct Plan {
    apply: bool,
    groups: Vec<String>,
}

impl Plan {
    fn selected(&self, group: &str) -> bool {
        self.groups.is_empty() || self.groups.iter().any(|g| g == group)
    }

    fn relocate(&self, group: &str, from: &Path, to: &Path, alias: bool) -> io::Result<()> {
        if !self.selected(group) {
            return Ok(());
        }
        if alias && fs::read_link(from).ok().as_deref() == Some(to) && to.is_dir() {
            return Ok(());
        }
        if !from.try_exists()? && !from.is_symlink() {
            // The previous run may have stopped after rename and before symlink.
            #[cfg(unix)]
            if alias && to.is_dir() {
                check(from)?;
                check(to)?;
                println!("Restore compatibility path {}", from.display());
                if self.apply {
                    private_parent(from)?;
                    std::os::unix::fs::symlink(to, from)?;
                }
            }
            return Ok(());
        }
        check(from)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if fs::symlink_metadata(from)?.uid() != unsafe { libc::geteuid() } {
                return Err(io::Error::other(format!(
                    "Review ownership of {}",
                    from.display()
                )));
            }
        }
        if group != "widths" && group != "stars" && !from.is_dir() {
            return Err(io::Error::other("Expected a directory"));
        }
        check(to)?;
        println!("{group}: {} -> {}", from.display(), to.display());
        if to.try_exists()? {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                to.display().to_string(),
            ));
        }
        if !self.apply {
            return Ok(());
        }
        private_parent(to)?;
        // Same-volume rename preserves the directory and SQLite sidecars together.
        // Never degrade to recursive copy/delete if the filesystem refuses it.
        fs::rename(from, to)?;
        #[cfg(unix)]
        if alias {
            if let Err(e) = std::os::unix::fs::symlink(to, from) {
                if !from.try_exists()? && !from.is_symlink() {
                    fs::rename(to, from)?;
                }
                return Err(e);
            }
        }
        Ok(())
    }

    fn widths(&self, p: &GhostexPaths) -> io::Result<()> {
        let files = p.width_files();
        let target = &files[0];
        for old in &files[1..] {
            if !old.try_exists()? {
                continue;
            }
            check(old)?;
            check(target)?;
            let source: Value = serde_json::from_slice(&fs::read(old)?)?;
            let mut current: Value = if target.try_exists()? {
                serde_json::from_slice(&fs::read(target)?)?
            } else {
                serde_json::json!({})
            };
            let object = current
                .as_object_mut()
                .ok_or_else(|| io::Error::other("Invalid width settings"))?;
            let mut count = 0;
            for name in ["sidebarWidth", "beadsDetailsWidth"] {
                let usable = |v: &Value| {
                    v.as_f64()
                        .map(|n| n as f32)
                        .or_else(|| v.as_str()?.trim().parse::<f32>().ok())
                        .is_some_and(|n| n.is_finite() && (name != "beadsDetailsWidth" || n > 0.0))
                };
                if usable(&source[name]) {
                    if !object.get(name).is_some_and(usable) {
                        object.insert(name.into(), source[name].clone());
                    }
                    count += 1;
                }
            }
            if count == 0 {
                continue;
            }
            println!("widths: {} -> {}", old.display(), target.display());
            if self.apply {
                private_parent(target)?;
                write_durably(target, &serde_json::to_vec_pretty(&current)?)?;
            }
            if source.as_object().unwrap().len() == count {
                let id = old
                    .strip_prefix(p.home_dir.join("Library/Application Support"))
                    .unwrap();
                self.relocate(
                    "widths",
                    old,
                    &p.data_dir.join("Legacy/Widths").join(id),
                    false,
                )?;
                if self.apply {
                    for dir in old.ancestors().skip(1).take_while(|d| *d != p.home_dir) {
                        if fs::remove_dir(dir).is_err() {
                            break;
                        }
                    }
                }
            }
        }
        Ok(())
    }

    fn stars(&self, p: &GhostexPaths) -> io::Result<()> {
        let old = p.old_stars();
        if !old.try_exists()? {
            return Ok(());
        }
        let target = p.config_dir.join("Find/favorites");
        check(&old)?;
        check(&target)?;
        let mut stars = BTreeSet::new();
        for file in [&target, &old] {
            if file.try_exists()? {
                for line in fs::read_to_string(file)?
                    .lines()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    stars.insert(u64::from_str_radix(line, 16).map_err(io::Error::other)?);
                }
            }
        }
        println!("stars: {} -> {}", old.display(), target.display());
        if self.apply {
            private_parent(&target)?;
            let text: String = stars.iter().map(|k| format!("{k:016x}\n")).collect();
            write_durably(&target, text.as_bytes())?;
        }
        self.relocate(
            "stars",
            &old,
            &p.data_dir.join("Legacy/Find/favorites"),
            false,
        )?;
        if self.apply {
            let _ = fs::remove_dir(old.parent().unwrap());
        }
        Ok(())
    }
}

fn check(path: &Path) -> io::Result<()> {
    if !path.is_absolute()
        || path
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return Err(io::Error::other("Expected absolute path"));
    }
    for part in path.ancestors() {
        match fs::symlink_metadata(part) {
            Ok(m) if m.is_symlink() => {
                return Err(io::Error::other(format!("Review link {}", part.display())));
            }
            Ok(_) => (),
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

fn private_parent(path: &Path) -> io::Result<()> {
    let mut b = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        b.mode(0o700);
    }
    b.recursive(true).create(path.parent().unwrap())
}

fn main() -> io::Result<()> {
    let mut groups: Vec<_> = env::args().skip(1).collect();
    let apply = groups.first().is_some_and(|s| s == "--offline-backed-up");
    if apply {
        groups.remove(0);
    }
    if (apply && groups.is_empty())
        || groups.iter().any(|s| {
            !matches!(
                s.as_str(),
                "widths" | "preview" | "rollback" | "drawings" | "profiles" | "mac" | "stars"
            )
        })
    {
        return Err(io::Error::other(
            "Choose widths preview rollback drawings profiles mac stars. Apply only after stopping writers and backing up.",
        ));
    }
    if apply {
        // Catch destination conflicts, unsafe links and malformed inputs before
        // starting any of the selected moves.
        run(&Plan {
            apply: false,
            groups: groups.clone(),
        })?;
    }
    run(&Plan { apply, groups })
}

fn run(plan: &Plan) -> io::Result<()> {
    let apply = plan.apply;
    if ghostex_paths::uses_separate_profile() {
        return Err(io::Error::other("Separate profiles are excluded"));
    }
    let p = GhostexPaths::resolve();
    let h = &p.home_dir;
    if !h.is_absolute() || h.parent().is_none() {
        return Err(io::Error::other("Invalid home"));
    }
    if !apply {
        println!(
            "Preview only. Back up first and stop all writers. Review QA launchers, project ownership and old hooks before selecting groups."
        )
    }
    if plan.selected("widths") {
        plan.widths(&p)?
    }
    if plan.selected("stars") {
        plan.stars(&p)?
    }
    let dot = h.join(".ghostex");
    if dot.join("gxserver").is_symlink() {
        println!(
            "Review gxserver link separately: {}",
            fs::read_link(dot.join("gxserver"))?.display()
        );
    }
    if plan.selected("drawings") && dot.join("drawings").exists() && h.join(".git").exists() {
        return Err(io::Error::other(
            "Home is a Git project. Leave its drawings with the project.",
        ));
    }
    plan.relocate(
        "drawings",
        &dot.join("drawings"),
        &p.data_dir.join("Drawings"),
        false,
    )?;
    for name in [".ghostex-dev", ".ghostex-gpui", ".ghostexterm"] {
        plan.relocate(
            "profiles",
            &h.join(name),
            &p.data_dir.join("Legacy/Profiles").join(name),
            false,
        )?;
    }
    // Only the previous YYYYMMDD-HHMMSS backup convention is in scope.
    // Do not glob arbitrary .ghostex* names into a migration.
    if plan.selected("profiles") {
        for entry in fs::read_dir(h)? {
            let entry = entry?;
            let name = entry.file_name();
            let Some(stamp) = name
                .to_str()
                .and_then(|s| s.strip_prefix(".ghostex.backup-"))
            else {
                continue;
            };
            if stamp.len() == 15
                && stamp.bytes().enumerate().all(|(i, b)| {
                    if i == 8 {
                        b == b'-'
                    } else {
                        b.is_ascii_digit()
                    }
                })
            {
                plan.relocate(
                    "profiles",
                    &entry.path(),
                    &p.data_dir.join("Legacy/Profiles").join(&name),
                    false,
                )?;
            }
        }
    }
    #[cfg(windows)]
    plan.relocate(
        "stars",
        &h.join(".cache/ghostex/zehn"),
        &p.cache_dir.join("zehn"),
        false,
    )?;
    #[cfg(target_os = "macos")]
    {
        let support = h.join("Library/Application Support/Ghostex");
        if plan.selected("preview") {
            let launcher = h.join("GhostexTest/Open Ghostex Preview.command");
            if launcher.try_exists()? {
                check(&launcher)?;
                if fs::read_to_string(&launcher)?.contains("GhostexTest") {
                    return Err(io::Error::other("Update the preview launcher to resolve builds relative to its own folder first"));
                }
            }
        }
        plan.relocate(
            "preview",
            &h.join("GhostexTest"),
            &support.join("QA/Preview"),
            false,
        )?;
        plan.relocate(
            "rollback",
            &h.join("GhostexRollback"),
            &support.join("QA/Rollback"),
            false,
        )?;
        for (key, old, new) in ghostex_paths::home_layout::mac_roots(h) {
            if env::var_os(key).is_some_and(|v| Path::new(&v).is_absolute()) {
                continue;
            }
            plan.relocate("mac", &old, &new, true)?;
        }
        let state = GhostexPaths::resolve().state_dir;
        if !env::var_os("XDG_STATE_HOME").is_some_and(|v| Path::new(&v).is_absolute()) {
            plan.relocate(
                "mac",
                &state.join("logs"),
                &h.join("Library/Logs/Ghostex"),
                true,
            )?;
        }
    }
    Ok(())
}
