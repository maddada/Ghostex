//! A saved approval may vary only the PNG basename. The CLI creates every part relative
//! to a handle for that same directory, even if a link changes while the page renders.

use std::{fs, io, path::Path};

#[cfg(unix)]
fn identity(metadata: &fs::Metadata) -> String {
    use std::os::unix::fs::MetadataExt;
    format!("{}:{}", metadata.dev(), metadata.ino())
}

#[cfg(unix)]
pub(super) fn scope(project: &Path, out: &str) -> Option<(String, String)> {
    use std::path::Component;
    if !project.is_absolute() || out.chars().any(char::is_control) || !out.ends_with(".png") {
        return None;
    }
    let path = project.join(out);
    let parent = path.parent()?;
    let relative = parent.strip_prefix(project).ok()?;
    if !relative
        .components()
        .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
        || path.extension()? != "png"
    {
        return None;
    }
    // Walk from the project handle without following links, including intermediate ones.
    use rustix::fs::{openat, Mode, OFlags};
    let mut directory = fs::File::open(project).ok()?;
    for component in relative {
        directory = openat(
            &directory,
            component,
            OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .ok()?
        .into();
    }
    if rustix::fs::statat(
        &directory,
        path.file_name()?,
        rustix::fs::AtFlags::SYMLINK_NOFOLLOW,
    )
    .err()?
        != rustix::io::Errno::NOENT
    {
        return None;
    }
    let folder = project.canonicalize().ok()?.join(relative);
    if folder.to_str()?.chars().any(char::is_control) {
        return None;
    }
    let metadata = directory.metadata().ok()?;
    metadata
        .is_dir()
        .then(|| (folder.display().to_string(), identity(&metadata)))
}

pub(crate) fn write(path: &Path, png: &[u8], approved: Option<&str>) -> io::Result<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let Some(approved) = approved else {
        fs::create_dir_all(parent)?;
        return fs::write(path, png);
    };
    #[cfg(unix)]
    {
        use rustix::fs::{openat, Mode, OFlags};
        use std::io::Write;
        let directory = openat(
            rustix::fs::CWD,
            parent,
            OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        )?;
        let directory = fs::File::from(directory);
        if identity(&directory.metadata()?) == approved
            && path.extension().is_some_and(|e| e == "png")
        {
            let name = path.file_name().ok_or(io::ErrorKind::InvalidInput)?;
            let file = openat(
                &directory,
                name,
                OFlags::CREATE | OFlags::EXCL | OFlags::WRONLY | OFlags::CLOEXEC,
                Mode::RUSR | Mode::WUSR,
            )?;
            return fs::File::from(file).write_all(png);
        }
    }
    Err(io::Error::new(
        io::ErrorKind::PermissionDenied,
        format!("Screenshot folder changed (expected {approved})."),
    ))
}

#[cfg(all(unix, test))]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn only_new_png_files_in_the_approved_directory() {
        let project = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let root = project.path();
        let folder = root.join("shots");
        fs::create_dir(&folder).unwrap();
        let (_, id) = scope(root, "shots/page.png").unwrap();
        let save = |name: &str| write(&folder.join(name), b"new", Some(&id));
        save("page.png").unwrap();
        assert!(scope(root, "shots/page.png").is_none());
        assert!(scope(root, "shots/../elsewhere.png").is_none());
        assert!(scope(root, "shots/page.html").is_none());
        assert!(scope(root, outside.path().join("other.png").to_str().unwrap()).is_none());
        assert!(save("page.png").is_err());
        let victim = outside.path().join("keep");
        fs::write(&victim, "original").unwrap();
        symlink(&victim, folder.join("page-part2.png")).unwrap();
        assert!(save("page-part2.png").is_err());
        assert_eq!(fs::read(&victim).unwrap(), b"original");
        fs::rename(&folder, root.join("old")).unwrap();
        symlink(outside.path(), &folder).unwrap();
        assert!(scope(root, "shots/next.png").is_none());
        assert!(save("next.png").is_err());
        assert!(!outside.path().join("next.png").exists());
    }
}
