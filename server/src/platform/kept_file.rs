//! Reading a file that is about to be changed and written back whole. Every such read must tell a
//! file that isn't there (start empty) from one that is there but could not be read (stop), or the
//! write that follows replaces what the user saved with nothing.

use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use serde::de::DeserializeOwned;

/// The text of `path`, or `None` when there is no such file.
pub(crate) fn read_text_if_there(path: &Path) -> std::io::Result<Option<String>> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// What the JSON file at `path` holds, for a change that writes it back. A missing file is empty.
/// One that can't be read stops the change. One that isn't valid is moved to `<name>.damaged`
/// first, so the change starts empty without erasing it.
pub(crate) fn read_json_to_change<T: DeserializeOwned + Default>(path: &Path) -> Result<T, String> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(T::default()),
        Err(error) => return Err(format!("Could not read {}: {error}", path.display())),
    };
    match serde_json::from_slice(&bytes) {
        Ok(value) => Ok(value),
        Err(error) => {
            let mut kept = path.as_os_str().to_os_string();
            kept.push(".damaged");
            fs::rename(path, &kept)
                .map_err(|moved| format!("{} is damaged: {error} ({moved})", path.display()))?;
            eprintln!(
                "{} is damaged ({error}); kept it as {}.",
                path.display(),
                Path::new(&kept).display()
            );
            Ok(T::default())
        }
    }
}
