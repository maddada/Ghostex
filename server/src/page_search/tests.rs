use std::path::Path;

use rusqlite::Connection;
use serde_json::{json, Value};

use super::{indexer, query, store};

fn write_page(root: &Path, number: u32, record: Value, html: Option<&str>) {
    let dir = root.join("visual-pages");
    std::fs::create_dir_all(&dir).unwrap();
    let id = format!("{number:032x}");
    let mut page = json!({ "id": id, "createdAt": "2026-12-28T10:00:00Z", "sessionRef": "" });
    (page.as_object_mut().unwrap()).extend(record.as_object().unwrap().clone());
    std::fs::write(dir.join(format!("{id}.json")), page.to_string()).unwrap();
    if let Some(html) = html {
        std::fs::write(dir.join(format!("{id}.html")), html).unwrap();
    }
}

fn found(index: &Connection, words: &str) -> Vec<String> {
    let domain = Connection::open_in_memory().unwrap();
    let params = json!({ "query": words });
    let asked = query::Query::from_params(params.as_object().unwrap());
    let answer = query::search(index, &domain, &Default::default(), &asked).unwrap();
    (answer["pages"].as_array().unwrap().iter())
        .map(|page| page["title"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn pages_are_found_by_every_part_of_their_title_and_by_sent_cards() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("page-search.sqlite3");
    let page = Some("<p>これは設計図です。2026年12月に使用GitLab登录</p>");
    write_page(root.path(), 1, json!({ "title": "GitHub login" }), page);
    let sent = json!({ "title": "Colours", "sentCards": { "a": { "answers": { "a (note)": "make it teal" } } } });
    write_page(root.path(), 2, sent, Some("<p>Pick one</p>"));
    let apart = Some("<p>120 users</p><p>月曜</p>");
    write_page(root.path(), 3, json!({ "title": "Numbers" }), apart);
    let mut db = None;
    indexer::look(&mut db, &file, root.path()).unwrap();
    let db = db.unwrap();
    assert_eq!(found(&db, "hub"), ["GitHub login"]);
    assert_eq!(found(&db, "hub log"), ["GitHub login"]);
    assert_eq!(found(&db, "設計"), ["GitHub login"]);
    assert_eq!(found(&db, "設計図"), ["GitHub login"]);
    assert!(found(&db, "設図計").is_empty());
    assert_eq!(found(&db, "12月"), ["GitHub login"]);
    assert_eq!(found(&db, "gitlab登录"), ["GitHub login"]);
    assert_eq!(found(&db, "teal"), ["Colours"]);
    assert_eq!(found(&db, "\"make it teal\""), ["Colours"]);
    assert!(found(&db, "\"teal make\"").is_empty());
    assert!(found(&db, "hub teal").is_empty());
}

#[test]
fn a_broken_index_is_made_again() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("page-search.sqlite3");
    write_page(
        root.path(),
        1,
        json!({ "title": "Login" }),
        Some("<p>Hi</p>"),
    );
    std::fs::write(&file, vec![7u8; 8192]).unwrap();
    assert!(store::open(&file).is_err_and(|error| store::is_damaged(&error)));
    let mut db = None;
    indexer::look(&mut db, &file, root.path()).unwrap();
    assert_eq!(found(&db.unwrap(), "login"), ["Login"]);
}

#[test]
fn a_page_that_could_not_be_read_is_read_later() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("page-search.sqlite3");
    write_page(root.path(), 1, json!({ "title": "Login" }), None);
    // A folder in the page's place cannot be read as a page.
    let html = root.path().join(format!("visual-pages/{:032x}.html", 1));
    std::fs::create_dir(&html).unwrap();
    let mut db = None;
    indexer::look(&mut db, &file, root.path()).unwrap();
    assert_eq!(found(db.as_ref().unwrap(), "login"), ["Login"]);
    // The folder that holds all pages is gone for a moment, as a file in its place.
    let (dir, away) = (root.path().join("visual-pages"), root.path().join("away"));
    std::fs::rename(&dir, &away).unwrap();
    std::fs::write(&dir, "").unwrap();
    assert!(indexer::look(&mut db, &file, root.path()).is_err());
    std::fs::remove_file(&dir).unwrap();
    std::fs::rename(&away, &dir).unwrap();
    std::fs::remove_dir(&html).unwrap();
    std::fs::write(&html, "<p>teal</p>").unwrap();
    indexer::look(&mut db, &file, root.path()).unwrap();
    assert_eq!(found(&db.unwrap(), "teal"), ["Login"]);
}
