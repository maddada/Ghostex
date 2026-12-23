//! Names for files another computer sends here (the remote screen's shared files, Files' Download).

use std::path::{Path, PathBuf};

/// The other computer names the file, so nothing in the name may lead out of the folder.
pub(crate) fn safe_file_name(name: &str) -> String {
    let name: String = name
        .chars()
        .map(|c| {
            if c.is_control() || "/\\:*?\"<>|".contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    let name = name.trim().trim_matches('.').to_string();
    if name.is_empty() {
        "download".to_string()
    } else {
        name
    }
}

/// Makes an empty file called `name` in `folder`, or `name (1).ext` and on when that is taken.
pub(crate) fn take_free_name(folder: &Path, name: String) -> std::io::Result<PathBuf> {
    let (stem, extension) = match name.rfind('.') {
        Some(at) if at > 0 => (&name[..at], &name[at..]),
        _ => (name.as_str(), ""),
    };
    let mut number = 0;
    loop {
        let path = folder.join(match number {
            0 => name.clone(),
            number => format!("{stem} ({number}){extension}"),
        });
        match std::fs::File::create_new(&path) {
            Ok(_) => return Ok(path),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => number += 1,
            Err(error) => return Err(error),
        }
    }
}
