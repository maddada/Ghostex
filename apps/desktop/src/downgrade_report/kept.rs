//! Reports that could not be sent, each a file of its own beside Ghostex's state, readable only by
//! this user, until one of the next starts gets it through. A version from before 15.1 leaves them
//! where they are, so they go out once a newer one is back.

use serde_json::Value;
use std::path::{Path, PathBuf};

use super::{Filed, NotSent, send};

const FOLDER: &str = "kept-reports";
/// More than this many mean that no report ever gets through; the oldest go.
const MOST: usize = 10;

fn folder() -> PathBuf {
    crate::shared_settings::ghostex_storage_paths()
        .state_dir
        .join(FOLDER)
}

/// Keeps a report for later. Blocking.
pub(crate) fn keep(payload: &Value) -> std::io::Result<()> {
    let folder = folder();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    let name = format!("{:013}.json", now.map_or(0, |now| now.as_millis()));
    write_private(&folder, &name, payload.to_string().as_bytes())?;
    let mut waiting = waiting(&folder);
    while waiting.len() > MOST {
        let _ = std::fs::remove_file(waiting.remove(0));
    }
    Ok(())
}

fn write_private(folder: &Path, name: &str, bytes: &[u8]) -> std::io::Result<()> {
    std::fs::create_dir_all(folder)?;
    let partial = folder.join(format!("{name}.part"));
    let mut options = std::fs::OpenOptions::new();
    options.create(true).truncate(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let mut file = options.open(&partial)?;
    std::io::Write::write_all(&mut file, bytes)?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(&partial, folder.join(name))
}

/// The oldest first.
fn waiting(folder: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|kind| kind == "json"))
        .collect();
    files.sort();
    files
}

/// Sends what is kept, and says which issues it became. Blocking.
pub(crate) fn send_waiting() -> Vec<Filed> {
    send_from(&folder(), send)
}

fn send_from(folder: &Path, send: impl Fn(&Value) -> Result<Filed, NotSent>) -> Vec<Filed> {
    let mut filed = Vec::new();
    for path in waiting(folder) {
        let report = std::fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
        let Some(report) = report else {
            continue;
        };
        match send(&report) {
            Ok(issue) => {
                let _ = std::fs::remove_file(&path);
                filed.push(issue);
            }
            // Not asked again, but still there to read.
            Err(NotSent::Refused(_)) => {
                let _ = std::fs::rename(&path, path.with_extension("refused"));
            }
            Err(_) => break,
        }
    }
    filed
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_kept_report_goes_out_once_and_waits_while_there_is_no_connection() {
        let folder = std::env::temp_dir().join(format!("ghostex-kept-{}", std::process::id()));
        let folder = folder.as_path();
        for (name, title) in [("1.json", "first"), ("2.json", "second"), ("3.json", "bad")] {
            write_private(
                folder,
                name,
                json!({ "title": title }).to_string().as_bytes(),
            )
            .unwrap();
        }
        let offline = |_: &Value| Err(NotSent::NoConnection(String::new()));
        assert!(send_from(folder, offline).is_empty());
        assert_eq!(waiting(folder).len(), 3);

        let online = |report: &Value| match report["title"].as_str() {
            Some("bad") => Err(NotSent::Refused(String::new())),
            _ => Ok(Filed {
                number: 1,
                url: String::new(),
                follow_up_token: None,
            }),
        };
        assert_eq!(send_from(folder, online).len(), 2);
        assert!(waiting(folder).is_empty());
        assert!(folder.join("3.refused").exists());
        std::fs::remove_dir_all(folder).unwrap();
    }
}
