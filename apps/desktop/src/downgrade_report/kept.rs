//! Reports that could not be sent, each a file of its own beside Ghostex's state, readable only by
//! this user, until one of the next starts gets it through. A version from before 15.1 leaves them
//! where they are, so they go out once a newer one is back.
//!
//! A report is kept the moment it couldn't be sent, not once somebody goes on without it: the window
//! says that it is kept, and it can be closed there.

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use super::{Filed, NotSent, send};

const FOLDER: &str = "kept-reports";
/// More than this many mean that no report ever gets through; the oldest go.
const MOST: usize = 10;

/// Held while a kept report is sent, so that the start's round and a second try from the window
/// never send the same one side by side. A new report waits for neither.
static SENDING_KEPT: Mutex<()> = Mutex::new(());

fn folder() -> PathBuf {
    crate::shared_settings::ghostex_storage_paths()
        .state_dir
        .join(FOLDER)
}

/// Sends a report, and keeps one that can still get through later: the error says where. `before` is
/// where the try before kept the same report; `Ok(None)` when it went out from there meanwhile.
/// Blocking.
pub(crate) fn send_or_keep(
    report: &Value,
    before: Option<&Path>,
) -> Result<Option<Filed>, (NotSent, Option<PathBuf>)> {
    send_or_keep_in(&folder(), report, before, send)
}

fn send_or_keep_in(
    folder: &Path,
    report: &Value,
    before: Option<&Path>,
    send: impl Fn(&Value) -> Result<Filed, NotSent>,
) -> Result<Option<Filed>, (NotSent, Option<PathBuf>)> {
    if let Some(path) = before {
        let _alone = SENDING_KEPT.lock().unwrap_or_else(|held| held.into_inner());
        return match path.exists() {
            true => send_file(path, report, send).map(Some).map_err(|why| {
                let still_there = path.exists().then(|| path.to_path_buf());
                (why, still_there)
            }),
            false => Ok(None),
        };
    }
    send(report).map(Some).map_err(|why| {
        let kept = why.goes_later().then(|| keep(folder, report).ok());
        (why, kept.flatten())
    })
}

/// Keeps a report for later.
fn keep(folder: &Path, report: &Value) -> std::io::Result<PathBuf> {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    let name = format!("{:013}.json", now.map_or(0, |now| now.as_millis()));
    write_private(folder, &name, report.to_string().as_bytes())?;
    let mut waiting = waiting(folder);
    while waiting.len() > MOST {
        let _ = std::fs::remove_file(waiting.remove(0));
    }
    Ok(folder.join(name))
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
        let _alone = SENDING_KEPT.lock().unwrap_or_else(|held| held.into_inner());
        let report = std::fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
        let Some(report) = report else {
            continue;
        };
        match send_file(&path, &report, &send) {
            Ok(issue) => filed.push(issue),
            Err(NotSent::Refused(_)) => {}
            Err(_) => break,
        }
    }
    filed
}

/// Sends the report a file holds. The file stays only while the report can still get through; one
/// that was turned down, or may have arrived, isn't sent again but is still there to read.
fn send_file(
    path: &Path,
    report: &Value,
    send: impl Fn(&Value) -> Result<Filed, NotSent>,
) -> Result<Filed, NotSent> {
    let sent = send(report);
    let _ = match &sent {
        Ok(_) => std::fs::remove_file(path),
        Err(NotSent::Refused(_)) => std::fs::rename(path, path.with_extension("refused")),
        Err(NotSent::Unsure(_)) => std::fs::rename(path, path.with_extension("unsure")),
        Err(_) => Ok(()),
    };
    sent
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn issue() -> Filed {
        Filed {
            number: 1,
            url: String::new(),
            follow_up_token: None,
        }
    }

    #[test]
    fn a_report_that_may_have_arrived_is_never_sent_twice_by_itself() {
        let folder = std::env::temp_dir().join(format!("ghostex-unsure-{}", std::process::id()));
        let folder = folder.as_path();
        let report = json!({ "title": "first" });
        let offline = |_: &Value| Err(NotSent::NoConnection(String::new()));
        let no_answer = |_: &Value| Err(NotSent::Unsure(String::new()));

        // No answer on the first try: nothing is kept that a later start would send.
        let (_, kept) = send_or_keep_in(folder, &report, None, no_answer).unwrap_err();
        assert!(kept.is_none() && waiting(folder).is_empty());

        // Kept at once, and the second try sends that same one.
        let (_, kept) = send_or_keep_in(folder, &report, None, offline).unwrap_err();
        let kept = kept.expect("kept");
        let (_, still) = send_or_keep_in(folder, &report, Some(&kept), offline).unwrap_err();
        assert_eq!(still.as_ref(), Some(&kept));
        assert_eq!(waiting(folder).len(), 1);
        let sent = send_or_keep_in(folder, &report, Some(&kept), |_| Ok(issue()));
        assert_eq!(sent.unwrap(), Some(issue()));
        assert!(waiting(folder).is_empty());
        // It is gone, so there is nothing to send once more.
        let again = send_or_keep_in(folder, &report, Some(&kept), |_| panic!("sent twice"));
        assert_eq!(again.unwrap(), None);

        // A kept one whose answer gets lost isn't sent at the next start either.
        let (_, kept) = send_or_keep_in(folder, &report, None, offline).unwrap_err();
        assert!(kept.is_some() && send_from(folder, no_answer).is_empty());
        assert!(waiting(folder).is_empty());
        std::fs::remove_dir_all(folder).unwrap();
    }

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
            _ => Ok(issue()),
        };
        assert_eq!(send_from(folder, online).len(), 2);
        assert!(waiting(folder).is_empty());
        assert!(folder.join("3.refused").exists());
        std::fs::remove_dir_all(folder).unwrap();
    }
}
