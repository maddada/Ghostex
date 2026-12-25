//! What a box sends back, unpacked. A program in a box can change every part of it, so nothing in it
//! is believed: only files that were asked for are taken, under plain names, up to a size.

use std::cell::Cell;
use std::io::Read;
use std::path::{Component, Path};
use std::rc::Rc;

use super::store::Answer;

/// The most the packed files may be.
pub(super) const MAX_PACKED: usize = 8 << 30;
/// And unpacked.
const MAX_BYTES: u64 = 32 << 30;
const MAX_FILES: usize = 1_000_000;
/// What stands before one file: its name, which may be a long one.
const MAX_HEADER: u64 = 1 << 20;

/// Ends reading at an allowance that the loop below sets anew for each part. The tar reader keeps a
/// file's name in memory whatever length the archive says it has.
struct Allowed<R> {
    from: R,
    left: Rc<Cell<u64>>,
}

impl<R: Read> Read for Allowed<R> {
    fn read(&mut self, into: &mut [u8]) -> std::io::Result<usize> {
        let most = usize::try_from(self.left.get())
            .unwrap_or(usize::MAX)
            .min(into.len());
        if most == 0 && !into.is_empty() {
            return Err(std::io::Error::other("it is larger than it may be"));
        }
        let read = self.from.read(&mut into[..most])?;
        self.left.set(self.left.get() - read as u64);
        Ok(read)
    }
}

/// `path` as `a/b/c`; `None` when it isn't a plain path below a folder, or is one of git's own.
pub(super) fn plain(path: &Path) -> Option<String> {
    let mut parts = Vec::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::Normal(part) => {
                let part = part.to_str()?;
                if part.eq_ignore_ascii_case(".git") || part.contains(['\\', ':']) && cfg!(windows)
                {
                    return None;
                }
                parts.push(part);
            }
            _ => return None,
        }
    }
    Some(parts.join("/"))
}

/// Unpacks `packed` into `into`: what is one of `wanted` or below one. The files' names, and how many
/// the box sent beside them.
pub(super) fn unpack(
    packed: &Path,
    into: &Path,
    wanted: &[String],
) -> Answer<(Vec<String>, usize)> {
    let wanted: Vec<String> = wanted
        .iter()
        .filter_map(|path| plain(Path::new(path)))
        .collect();
    let asked = |name: &str| {
        wanted.iter().any(|wanted| {
            wanted.is_empty()
                || name
                    .strip_prefix(wanted.as_str())
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        })
    };
    let broken = |error: std::io::Error| format!("The files from the box can't be read: {error}.");
    let left = Rc::new(Cell::new(0));
    let file = std::fs::File::open(packed).map_err(broken)?;
    let mut archive = tar::Archive::new(Allowed {
        from: flate2::read::GzDecoder::new(std::io::BufReader::new(file)),
        left: left.clone(),
    });
    let mut entries = archive.entries().map_err(broken)?;
    let (mut files, mut others, mut room) = (Vec::new(), 0, MAX_BYTES);
    loop {
        left.set(MAX_HEADER);
        let Some(entry) = entries.next() else {
            break;
        };
        let mut entry = entry.map_err(broken)?;
        left.set(room);
        let kind = entry.header().entry_type();
        let name = entry.path().ok().and_then(|path| plain(&path));
        match name.filter(|name| asked(name)) {
            // Links could point anywhere on this computer.
            Some(name) if kind.is_file() || kind.is_dir() => {
                if entry.unpack_in(into).map_err(broken)? && kind.is_file() {
                    files.push(name);
                }
            }
            Some(_) => {}
            None => others += 1,
        }
        std::io::copy(&mut entry, &mut std::io::sink()).map_err(broken)?;
        room = left.get();
        if files.len() + others > MAX_FILES {
            return Err("The box sent more than a million files. Ask for fewer, or pack them into one there.".to_string());
        }
    }
    files.sort();
    files.dedup();
    Ok((files, others))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A header with a name `tar` itself would refuse to write.
    fn entry(tar: &mut tar::Builder<impl std::io::Write>, name: &str, kind: tar::EntryType) {
        let mut header = tar::Header::new_gnu();
        header.as_old_mut().name[..name.len()].copy_from_slice(name.as_bytes());
        header.set_entry_type(kind);
        header.set_mode(0o755);
        header.set_size(if kind.is_file() { 4 } else { 0 });
        header.set_cksum();
        let body: &[u8] = if kind.is_file() { b"evil" } else { b"" };
        tar.append(&header, body).unwrap();
    }

    fn packed(
        dir: &Path,
        fill: impl FnOnce(&mut tar::Builder<&mut Vec<u8>>),
    ) -> std::path::PathBuf {
        let mut bytes = Vec::new();
        let mut tar = tar::Builder::new(&mut bytes);
        fill(&mut tar);
        tar.finish().unwrap();
        drop(tar);
        let path = dir.join("files.tgz");
        let mut gzip = flate2::write::GzEncoder::new(
            std::fs::File::create(&path).unwrap(),
            flate2::Compression::fast(),
        );
        std::io::Write::write_all(&mut gzip, &bytes).unwrap();
        gzip.finish().unwrap();
        path
    }

    #[test]
    fn only_what_was_asked_for_comes_back() {
        let dir = tempfile::tempdir().unwrap();
        let file = tar::EntryType::Regular;
        let path = packed(dir.path(), |tar| {
            for name in [
                "dist/ok.js",
                "dist//home/u/.bashrc",
                "dist/../../up",
                "/etc/absolute",
                "dist/.git/hooks/pre-commit",
                ".git/config",
                "distant.js",
                "package.json",
            ] {
                entry(tar, name, file);
            }
            entry(tar, "dist/link", tar::EntryType::Symlink);
        });
        let into = dir.path().join("files");
        std::fs::create_dir(&into).unwrap();
        let (files, others) = unpack(&path, &into, &["dist".to_string()]).unwrap();
        // The doubled slash is a plain name below dist here, and is told as one.
        assert_eq!(files, ["dist/home/u/.bashrc", "dist/ok.js"]);
        assert_eq!(others, 6);
        assert!(into.join("dist/home/u/.bashrc").is_file());
        assert!(!into.join("dist/link").exists() && !into.join("package.json").exists());
    }

    #[test]
    fn a_name_without_end_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = packed(dir.path(), |tar| {
            let mut header = tar::Header::new_gnu();
            header.set_entry_type(tar::EntryType::GNULongName);
            header.set_size(8 << 20);
            header.set_cksum();
            tar.append(&header, std::io::repeat(b'a').take(8 << 20))
                .unwrap();
            entry(tar, "dist/ok.js", tar::EntryType::Regular);
        });
        assert!(unpack(&path, dir.path(), &["dist".to_string()]).is_err());
    }
}
