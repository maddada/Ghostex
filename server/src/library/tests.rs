//! What must never go wrong here: a file of the user lost or replaced, a key copied, and a rename
//! or a delete that reaches something else than the file the list shows.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use ghostex_paths::agents_folder::AgentsFolderKind;

use super::copying::{self, Opened, Trouble};
use super::index::{Index, Place};
use super::keep::{Chat, Found, Keeper, Shown};
use super::{actions, chats, folders, listing, place};
use crate::paths::GxserverPaths;

struct Rig {
    _temp: tempfile::TempDir,
    paths: GxserverPaths,
    index: Index,
    root: PathBuf,
    project: PathBuf,
    projects: Vec<PathBuf>,
}

impl Rig {
    fn new() -> Self {
        // Non-dot prefix: `tempfile::tempdir()` uses `.tmpXXXXXX`, which trips hidden-folder checks.
        let temp = tempfile::Builder::new()
            .prefix("ghostex-library-")
            .tempdir()
            .unwrap();
        // macOS' temporary folder is behind a link.
        let home = fs::canonicalize(temp.path()).unwrap().join("home");
        let project = home.join("work").join("shop");
        fs::create_dir_all(&project).unwrap();
        fs::create_dir_all(home.join("made")).unwrap();
        let paths = crate::paths::get_gxserver_paths(Some(home));
        let root = place::root(&paths);
        Self {
            _temp: temp,
            index: Index::in_memory(),
            root,
            projects: vec![project.clone()],
            project,
            paths,
        }
    }

    fn keeper(&self) -> Keeper<'_> {
        Keeper {
            paths: &self.paths,
            index: &self.index,
            root: &self.root,
            projects: &self.projects,
            old: false,
        }
    }

    fn chat(&self) -> Chat {
        Chat {
            project_id: "p1".into(),
            session_id: "s1".into(),
            title: "A chat".into(),
            project: Some("Shop".into()),
            cwd: Some(self.project.clone()),
            folders: vec![self.project.clone()],
            has_outsiders: false,
            created: SystemTime::now() - Duration::from_secs(60),
        }
    }

    /// Writes a file outside every project.
    fn made(&self, name: &str, text: &str) -> PathBuf {
        let path = self.paths.home_dir.join("made").join(name);
        fs::write(&path, text).unwrap();
        path
    }

    fn show(&self, chat: &Chat, path: &Path, shown: Shown) -> Option<i64> {
        self.keeper().keep(
            chat,
            &Found {
                path: path.to_path_buf(),
                shown,
                at_ms: Some(1),
                message_id: None,
            },
        )
    }

    fn file_of(&self, id: i64) -> PathBuf {
        self.index.item(id).unwrap().path
    }
}

fn text(path: &Path) -> String {
    fs::read_to_string(path).unwrap()
}

#[test]
fn a_shown_file_is_copied_and_the_original_stays() {
    let rig = Rig::new();
    let report = rig.made("report.pdf", "one");
    let id = rig.show(&rig.chat(), &report, Shown::Answer).unwrap();
    let copy = rig.file_of(id);
    assert_eq!(copy, rig.root.join("Shop/Documents/report.pdf"));
    assert_eq!((text(&copy), text(&report)), ("one".into(), "one".into()));

    // Written over by its agent, the copy keeps what the user has, and the new one gets a number.
    fs::write(&report, "two, longer").unwrap();
    assert_eq!(text(&copy), "one");
    let second = rig.show(&rig.chat(), &report, Shown::Answer).unwrap();
    assert_ne!(second, id);
    assert_eq!(
        rig.file_of(second),
        rig.root.join("Shop/Documents/report (1).pdf")
    );
    assert_eq!(text(&copy), "one");
    // Shown once more, unchanged, it doesn't come in again.
    assert_eq!(rig.show(&rig.chat(), &report, Shown::Answer), Some(second));
}

#[test]
fn a_file_the_user_has_there_is_never_replaced() {
    let rig = Rig::new();
    let folder = rig.root.join("Shop/Documents");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("report.pdf"), "the user's").unwrap();
    let id = rig
        .show(
            &rig.chat(),
            &rig.made("report.pdf", "agent's"),
            Shown::Answer,
        )
        .unwrap();
    assert_eq!(text(&folder.join("report.pdf")), "the user's");
    assert_eq!(text(&rig.file_of(id)), "agent's");
}

#[test]
fn a_copy_stopped_halfway_leaves_only_the_original() {
    let rig = Rig::new();
    let film = rig.made("film.webm", "film");
    let folder = rig.root.join("Shop/Films");
    let mut opened = Opened::of(&film).unwrap();
    let placed = copying::place(&mut opened, &folder, "film.webm", |_| false);
    match placed {
        Err(Trouble::NoRoom { bytes }) => assert_eq!(bytes, 4),
        // Its copy shares the original's space on this disk, so it needs no room.
        Ok(path) => assert_eq!(text(&path), "film"),
        Err(other) => panic!("{other:?}"),
    }
    assert_eq!(text(&film), "film");
    let parts = fs::read_dir(&folder)
        .unwrap()
        .flatten()
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .ends_with(copying::PART_ENDING)
        })
        .count();
    assert_eq!(parts, 0);
}

#[test]
fn keys_code_and_the_users_older_files_stay_out() {
    let rig = Rig::new();
    let chat = rig.chat();
    for name in [
        "server.pem",
        "id_rsa",
        "passwords.csv",
        ".env.production",
        "main.rs",
        "settings.json",
    ] {
        assert_eq!(
            rig.show(&chat, &rig.made(name, "x"), Shown::Answer),
            None,
            "{name}"
        );
    }
    let hidden_key = rig.made("notes.txt", "-----BEGIN OPENSSH PRIVATE KEY-----\n");
    assert_eq!(rig.show(&chat, &hidden_key, Shown::Answer), None);

    let hidden = rig.paths.home_dir.join(".config");
    fs::create_dir_all(&hidden).unwrap();
    fs::write(hidden.join("plan.pdf"), "x").unwrap();
    assert_eq!(
        rig.show(&chat, &hidden.join("plan.pdf"), Shown::Answer),
        None
    );

    let mut later = rig.chat();
    later.created = SystemTime::now() + Duration::from_secs(3 * 24 * 60 * 60);
    let older = rig.made("tax return.pdf", "x");
    assert_eq!(rig.show(&later, &older, Shown::Answer), None);
}

#[cfg(unix)]
#[test]
fn a_link_brings_in_nothing_its_target_may_not() {
    let rig = Rig::new();
    let key = rig.made("server.pem", "key");
    let link = rig.paths.home_dir.join("made").join("chart.png");
    std::os::unix::fs::symlink(&key, &link).unwrap();
    assert_eq!(rig.show(&rig.chat(), &link, Shown::Answer), None);
}

#[cfg(unix)]
#[test]
fn a_shortcut_brings_in_only_files_of_the_chats_own_folders() {
    let rig = Rig::new();
    let link = |name: &str, target: &Path| {
        let link = rig.project.join(name);
        std::os::unix::fs::symlink(target, &link).unwrap();
        link
    };
    let outside = rig.made("outside.pdf", "outside");
    let to_outside = link("latest.pdf", &outside);
    assert_eq!(rig.show(&rig.chat(), &to_outside, Shown::Answer), None);
    // Named by its own path it comes in, also through a linked folder.
    let folder = link("made", outside.parent().unwrap());
    let through = folder.join("outside.pdf");
    assert!(rig.show(&rig.chat(), &through, Shown::Answer).is_some());
    let inside = rig.project.join("report.pdf");
    fs::write(&inside, "inside").unwrap();
    let to_inside = link("newest.pdf", &inside);
    assert!(rig.show(&rig.chat(), &to_inside, Shown::Answer).is_some());
}

#[test]
fn a_chat_with_outsiders_brings_in_only_its_own_projects_files() {
    let rig = Rig::new();
    let mut chat = rig.chat();
    chat.has_outsiders = true;
    let outside = rig.made("report.pdf", "x");
    assert_eq!(rig.show(&chat, &outside, Shown::Answer), None);
    let inside = rig.project.join("report.pdf");
    fs::write(&inside, "x").unwrap();
    assert!(rig.show(&chat, &inside, Shown::Answer).is_some());
}

#[test]
fn a_projects_document_is_listed_where_it_is_and_left_alone() {
    let rig = Rig::new();
    let plan = rig.project.join("plan.md");
    fs::write(&plan, "x").unwrap();
    let id = rig.show(&rig.chat(), &plan, Shown::Written).unwrap();
    let item = rig.index.item(id).unwrap();
    assert_eq!((item.place, item.path.as_path()), (Place::Project, &*plan));
    assert!(actions::rename(&rig.paths, &rig.index, &rig.projects, id, "other.md").is_err());
    assert!(actions::delete(&rig.paths, &rig.index, &rig.projects, id).is_err());
    let listed = |kind: &str| {
        let asked = listing::Asked::from(&serde_json::json!({ "kind": kind }));
        let list = listing::read(&rig.index, &asked).unwrap();
        (
            list["items"].as_array().unwrap().len(),
            list["kinds"]["removed"].clone(),
        )
    };
    assert_eq!(
        (listed(""), listed("removed")),
        ((1, 0.into()), (0, 0.into()))
    );
    actions::take_out(&rig.index, id).unwrap();
    assert!(plan.is_file());
    assert_eq!(
        (listed(""), listed("removed")),
        ((0, 1.into()), (1, 1.into()))
    );
    // Shown again by its chat, it stays out until the user puts it back.
    rig.show(&rig.chat(), &plan, Shown::Written);
    assert_eq!(listed("").0, 0);
    actions::put_back(&rig.index, id).unwrap();
    assert_eq!(
        (listed(""), listed("removed")),
        ((1, 0.into()), (0, 0.into()))
    );
}

#[test]
fn a_rename_keeps_the_ending_and_replaces_nothing() {
    let rig = Rig::new();
    let chat = rig.chat();
    let id = rig
        .show(&chat, &rig.made("a.pdf", "a"), Shown::Answer)
        .unwrap();
    let other = rig
        .show(&chat, &rig.made("b.pdf", "b"), Shown::Answer)
        .unwrap();
    let rename = |name: &str| actions::rename(&rig.paths, &rig.index, &rig.projects, id, name);
    for name in ["b", "b.pdf", "../up", "x/y", "", ".hidden", "CON"] {
        assert!(rename(name).is_err(), "{name}");
    }
    assert_eq!(text(&rig.file_of(other)), "b");
    let renamed = rename("Offer.exe").unwrap();
    assert_eq!(renamed.name, "Offer.exe.pdf");
    assert_eq!(text(&renamed.path), "a");
}

#[cfg(unix)]
#[test]
fn a_delete_reaches_only_the_file_the_list_shows() {
    let rig = Rig::new();
    let id = rig
        .show(&rig.chat(), &rig.made("a.pdf", "a"), Shown::Answer)
        .unwrap();
    let path = rig.file_of(id);

    // Another file took its place.
    fs::write(&path, "written by someone else").unwrap();
    assert!(actions::delete(&rig.paths, &rig.index, &rig.projects, id).is_err());
    assert!(path.is_file());

    // A link to a file elsewhere took its place.
    let precious = rig.made("precious.pdf", "a");
    fs::remove_file(&path).unwrap();
    std::os::unix::fs::symlink(&precious, &path).unwrap();
    assert!(actions::delete(&rig.paths, &rig.index, &rig.projects, id).is_err());
    assert!(precious.is_file());
}

#[test]
fn what_the_user_moved_in_the_folder_keeps_its_row() {
    let rig = Rig::new();
    let id = rig
        .show(&rig.chat(), &rig.made("a.pdf", "a"), Shown::Answer)
        .unwrap();
    let from = rig.file_of(id);
    folders::look(rig.keeper());
    let to = from.with_file_name("Offer.pdf");
    fs::rename(&from, &to).unwrap();
    folders::look(rig.keeper());
    let item = rig.index.item(id).unwrap();
    assert_eq!((item.path, item.name.as_str()), (to, "Offer.pdf"));
    assert_eq!(item.session_id.as_deref(), Some("s1"));
}

#[test]
fn looked_at_pictures_are_working_files_until_they_are_shown() {
    let rig = Rig::new();
    let chat = rig.chat();
    let shot = rig.made("shot.png", "x");
    let id = rig.show(&chat, &shot, Shown::LookedAt).unwrap();
    let kind = |id| rig.index.item(id).unwrap().kind;
    assert_eq!(kind(id), AgentsFolderKind::WorkingFiles.id());
    assert_eq!(rig.show(&chat, &shot, Shown::Answer), Some(id));
    assert_eq!(kind(id), AgentsFolderKind::Pictures.id());
    assert_eq!(rig.file_of(id), rig.root.join("Shop/Pictures/shot.png"));
}

#[test]
fn only_a_folder_of_its_own_may_be_the_agents_folder() {
    let rig = Rig::new();
    // Use a non-`/tmp` home so `may_be_agents_folder`'s `/tmp` refusal doesn't shadow valid paths.
    let placed_home = if cfg!(windows) {
        PathBuf::from(r"C:\Users\ghostex-test")
    } else {
        PathBuf::from("/Users/ghostex-test")
    };
    let placed = crate::paths::get_gxserver_paths(Some(placed_home.clone()));
    for folder in [
        placed_home.clone(),
        placed_home.join(".ssh"),
        placed_home.join("Library"),
        PathBuf::from("/"),
        PathBuf::from("/etc/agents"),
        PathBuf::from("/tmp/agents"),
    ] {
        assert!(place::refusal(&placed, &folder).is_some(), "{folder:?}");
    }
    assert_eq!(place::refusal(&placed, &placed_home.join("Agents")), None);
    assert_eq!(
        place::refusal(&placed, &placed_home.join("Documents/From agents")),
        None
    );
    let home = &rig.paths.home_dir;
    assert_eq!(place::refusal(&rig.paths, &home.join("Agents")), None);
    let project = [serde_json::json!({ "path": rig.project })];
    for folder in [rig.project.join("files"), home.join("work")] {
        assert!(place::project_refusal(&folder, home, &project).is_some());
    }
    assert_eq!(
        place::project_refusal(&home.join("Agents"), home, &project),
        None
    );
}

/// The user made a project in the agents' folder: its files are the project's, whatever its name.
#[test]
fn a_project_in_the_folder_keeps_its_files() {
    let mut rig = Rig::new();
    let chat = rig.chat();
    let before = rig
        .show(&chat, &rig.made("a.pdf", "a"), Shown::Answer)
        .unwrap();
    let shop = rig.root.join("Shop");
    rig.projects.push(shop.clone());
    folders::look(rig.keeper());
    assert_eq!(rig.index.item(before).unwrap().place, Place::Project);
    assert!(actions::rename(&rig.paths, &rig.index, &rig.projects, before, "b.pdf").is_err());
    assert!(actions::delete(&rig.paths, &rig.index, &rig.projects, before).is_err());

    // Its new files are not listed as the folder's, and nothing more is put into it.
    fs::create_dir_all(shop.join("Pictures")).unwrap();
    fs::write(shop.join("Pictures/logo.png"), "x").unwrap();
    folders::look(rig.keeper());
    assert!(rig.index.item_at(&shop.join("Pictures/logo.png")).is_none());
    let id = rig
        .show(&chat, &rig.made("c.pdf", "c"), Shown::Answer)
        .unwrap();
    assert_eq!(rig.file_of(id), rig.root.join("Shop (1)/Documents/c.pdf"));

    // It is no project any more.
    rig.projects.pop();
    folders::look(rig.keeper());
    assert_eq!(rig.index.item(before).unwrap().place, Place::Folder);
}

#[test]
fn a_chat_a_guest_once_wrote_in_stays_one() {
    let rig = Rig::new();
    let transcript = |name: &str, texts: &[&str]| {
        let path = rig.paths.home_dir.join(name);
        let rows: Vec<String> = texts
            .iter()
            .enumerate()
            .map(|(at, text)| {
                serde_json::json!({
                    "type": "user", "uuid": format!("u{at}"), "sessionId": "x",
                    "timestamp": "2026-12-30T10:00:00.000Z",
                    "message": { "role": "user", "content": text },
                })
                .to_string()
            })
            .collect();
        fs::write(&path, rows.join("\n") + "\n").unwrap();
        chats::Transcript {
            agent: crate::session_chat::resolve_session_chat_transcript_agent(Some("claude"))
                .unwrap(),
            path,
        }
    };
    let guest = transcript(
        "guest.jsonl",
        &["Ana (a guest in Ghostex Collab) says: hi", "ok"],
    );
    let own = transcript("own.jsonl", &["What does a guest in Ghostex Collab see?"]);
    let start = chats::began(&own.path).unwrap();
    assert_eq!(super::keep::millis(start), 1_798_624_800_000);
    let mut other = rig.chat();
    other.session_id = "s2".into();
    assert!(chats::had_outsiders(rig.keeper(), &rig.chat(), &guest));
    assert!(!chats::had_outsiders(rig.keeper(), &other, &own));
    // The file goes on, and a guest writes in rows no pass read.
    let whole = |texts: &[&str]| fs::read(transcript("next.jsonl", texts).path).unwrap();
    let first = "What does a guest in Ghostex Collab see?";
    fs::write(&own.path, whole(&[first, "ok"])).unwrap();
    assert!(!chats::had_outsiders(rig.keeper(), &other, &own));
    let guests = "Ana (a guest in Ghostex Collab) says: hi";
    fs::write(&own.path, whole(&[first, "ok", guests, "ok"])).unwrap();
    assert!(chats::had_outsiders(rig.keeper(), &other, &own));
    // Or a guest's row was still being written at the last look.
    let mut fourth = rig.chat();
    fourth.session_id = "s4".into();
    let half = transcript("half.jsonl", &["ok"]);
    let all = whole(&["ok", guests]);
    fs::write(&half.path, &all[..all.len() - 20]).unwrap();
    assert!(!chats::had_outsiders(rig.keeper(), &fourth, &half));
    fs::write(&half.path, &all).unwrap();
    assert!(chats::had_outsiders(rig.keeper(), &fourth, &half));
    // Or the file is another one now.
    let mut third = rig.chat();
    third.session_id = "s3".into();
    let anew = transcript("anew.jsonl", &["ok"]);
    assert!(!chats::had_outsiders(rig.keeper(), &third, &anew));
    fs::write(&anew.path, whole(&[guests, "ok", "ok"])).unwrap();
    assert!(chats::had_outsiders(rig.keeper(), &third, &anew));
    // Also in the file the chat goes on in.
    assert!(chats::had_outsiders(rig.keeper(), &rig.chat(), &own));
}

/// An index from an earlier build gets the columns it doesn't have, and keeps its rows.
#[test]
fn an_older_index_is_brought_up_to_date() {
    let index = Index::in_memory();
    index
        .db
        .execute_batch(
            "ALTER TABLE items DROP COLUMN removed;
             ALTER TABLE outsiders DROP COLUMN lookedTo;
             ALTER TABLE outsiders DROP COLUMN seam;
             INSERT INTO outsiders (chat, found) VALUES ('chat:p1/s1', 1);
             INSERT INTO items (path, place, kind, name, project, bytes, createdMs, modifiedMs, source)
                VALUES ('/a.pdf', 'project', 'documents', 'a.pdf', 'Shop', 1, 1, 1, 'chat');
             PRAGMA user_version = 0;",
        )
        .unwrap();
    index.prepare().unwrap();
    assert!(index.had_outsiders("chat:p1/s1"));
    let id = index.item_at(Path::new("/a.pdf")).unwrap().id;
    actions::take_out(&index, id).unwrap();
    assert!(index.item(id).unwrap().removed);
}

/// The one-file link for a listed file hands out that file and nothing a link leads to.
#[cfg(unix)]
#[test]
fn a_listed_file_is_only_the_file_itself() {
    let rig = Rig::new();
    let index = Index::open(&rig.paths, true).unwrap();
    let keeper = Keeper {
        index: &index,
        ..rig.keeper()
    };
    let found = Found {
        path: rig.made("a.pdf", "a"),
        shown: Shown::Answer,
        at_ms: None,
        message_id: None,
    };
    let id = keeper.keep(&rig.chat(), &found).unwrap();
    let path = index.item(id).unwrap().path;
    assert!(super::listed_file(&rig.paths, &path).is_some());
    let secret = rig.made("secret.pdf", "s");
    assert!(super::listed_file(&rig.paths, &secret).is_none());
    fs::remove_file(&path).unwrap();
    std::os::unix::fs::symlink(&secret, &path).unwrap();
    assert!(super::listed_file(&rig.paths, &path).is_none());
}
