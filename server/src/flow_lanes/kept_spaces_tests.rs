use std::fs;

use ghostex_gx_core::flow_lanes::{
    flow_chat_ref, flow_project_key, project_lane_id, FlowBrowser, FlowDocument,
    FlowProjectIdentity,
};
use serde_json::{json, Map, Value};

use super::*;
use crate::flow_lanes::write_flow_document;
use crate::paths::get_gxserver_paths;

fn object(value: Value) -> Map<String, Value> {
    value.as_object().cloned().expect("an object")
}

struct Computer {
    db: crate::storage::GxserverDatabase,
    paths: GxserverPaths,
    server_id: String,
    _home: tempfile::TempDir,
}

impl Computer {
    fn new() -> Self {
        let home = tempfile::tempdir().expect("a folder");
        let paths = get_gxserver_paths(Some(home.path().to_path_buf()));
        fs::create_dir_all(&paths.app_config_dir).expect("the settings' folder");
        fs::write(
            crate::shared_settings_file::shared_settings_path(&paths),
            json!({ "islandsEnabled": true, "sidebarSpacesEnabled": true }).to_string(),
        )
        .expect("the settings");
        crate::storage::initialize_gxserver_storage(&paths).expect("the tables");
        let identity = crate::identity::ensure_gxserver_identity(&paths).expect("an identity");
        Self {
            db: crate::storage::open_gxserver_database(&paths).expect("a database"),
            server_id: identity.server_id,
            paths,
            _home: home,
        }
    }

    fn repository(&self) -> DomainRepository<'_> {
        DomainRepository::new(&self.db, &self.server_id)
    }

    fn project(&self, name: &str) -> String {
        let path = self.paths.home_dir.join(name);
        fs::create_dir_all(&path).expect("a project's folder");
        let project = json!({ "name": name, "path": path });
        let project = self.repository().create_project(&object(project));
        project.expect("a project")["projectId"]
            .as_str()
            .expect("its id")
            .to_string()
    }

    fn chat(&self, project: &str) -> String {
        let chat = json!({ "projectId": project, "title": "A chat", "kind": "agent" });
        let chat = self.repository().create_session(&object(chat), false);
        chat.expect("a chat")["sessionId"]
            .as_str()
            .expect("its id")
            .to_string()
    }

    /// Puts each project in a Space.
    fn spaces(&self, members: [(&str, &[&str]); 3]) {
        let spaces = members.iter().map(|(space, projects)| {
            let of = json!({ "name": space, "memberProjectIds": projects });
            (space.to_string(), of)
        });
        let state = json!({
            "order": members.map(|(space, _)| space),
            "spaces": spaces.collect::<Map<_, _>>(),
        });
        let state = object(json!({ "state": state }));
        crate::sidebar_spaces::update_sidebar_spaces(&self.db, &state).expect("the Spaces");
    }

    /// What a project's lane is named after.
    fn key_of(&self, project: &str, name: &str) -> String {
        let identity = FlowProjectIdentity {
            server_id: self.server_id.clone(),
            project_id: project.to_string(),
            path: self.paths.home_dir.join(name).display().to_string(),
            title: name.to_string(),
            ..FlowProjectIdentity::default()
        };
        flow_project_key(&identity, &Default::default())
    }

    /// The lane of `project` was moved to `space`, which has an account and sign-ins of its own.
    fn lane_in(&self, project: &str, name: &str, space: &str) {
        let lane = project_lane_id(&self.key_of(project, name));
        let document = FlowDocument::from_wire(&json!({ "version": 1, "values": {
            format!("space/{lane}"): { "id": space, "name": space },
            format!("accounts/{space}"): { "space": space, "held": [{ "id": "login", "name": "Me" }] },
            format!("browser/{space}"): { "space": space, "own": true },
        }}));
        write_flow_document(&self.db, &document).expect("the lanes");
    }

    /// The Space `chat` is in and how many accounts that holds for it.
    fn now(&self, project: &str, chat: &str) -> Option<(String, usize)> {
        let here = Here::read(&self.db, &self.paths, FlowDocument::for_strips)?;
        let session = self.repository().get_session(project, chat);
        let session = session.expect("the database").expect("the chat");
        let space = here.space_of(&self.db, &session, None)?;
        Some((space.space.id, space.holds.accounts.len()))
    }

    fn pages(&self, project: &str) -> FlowBrowser {
        let here = Here::read(&self.db, &self.paths, FlowDocument::for_strips);
        let space = here.and_then(|here| here.space_of_project(project));
        space.map(|space| space.holds.browser).unwrap_or_default()
    }

    fn keep(&self) -> (usize, usize) {
        keep_spaces(&self.db, &self.paths, &self.server_id).expect("the pass")
    }
}

#[test]
fn a_chat_keeps_what_its_lanes_space_gave_it() {
    let here = Computer::new();
    let (shop, blog) = (here.project("shop"), here.project("blog"));
    let (old, other) = (here.chat(&shop), here.chat(&blog));
    here.spaces([("work", &[&shop, &blog]), ("play", &[]), ("third", &[])]);
    here.lane_in(&shop, "shop", "play");
    let in_space = |space: &str, accounts| Some((space.to_string(), accounts));

    let lanes = Here::read_lanes(&here.db, &here.paths).expect("the lanes");
    let session = here.repository().get_session(&shop, &old).unwrap().unwrap();
    let had = lanes.space_of(&here.db, &session, None).expect("a Space");
    assert_eq!(
        (had.space.id.as_str(), had.holds.accounts.len()),
        ("play", 1)
    );
    assert_eq!(
        here.now(&shop, &old),
        in_space("work", 0),
        "without the pass"
    );

    assert_eq!(here.keep(), (1, 1));
    assert_eq!(here.now(&shop, &old), in_space("play", 1));
    assert_eq!(here.pages(&shop), FlowBrowser::Own("play".into()));
    assert_eq!(here.now(&blog, &other), in_space("work", 0));
    assert_eq!(here.pages(&blog), FlowBrowser::Shared);

    // A chat made from now on follows its project, also after the next start.
    let new = here.chat(&shop);
    assert_eq!(here.keep(), (0, 0));
    assert_eq!(here.now(&shop, &new), in_space("work", 0));
    assert_eq!(here.now(&shop, &old), in_space("play", 1));

    // The user takes the project to another Space: all of it goes along.
    here.spaces([("work", &[&blog]), ("play", &[]), ("third", &[&shop])]);
    assert_eq!(here.now(&shop, &old), in_space("third", 0));
    assert_eq!(here.pages(&shop), FlowBrowser::Shared);
}

#[test]
fn nothing_is_noted_while_no_space_has_a_choice() {
    let here = Computer::new();
    let shop = here.project("shop");
    here.chat(&shop);
    here.spaces([("work", &[&shop]), ("play", &[]), ("third", &[])]);
    assert_eq!(here.keep(), (0, 0));
    // The accounts someone gives that Space later are no reason to go back to it.
    here.lane_in(&shop, "shop", "play");
    assert_eq!(here.keep(), (0, 0));
    assert_eq!(here.pages(&shop), FlowBrowser::Shared);
}

/// A GBot's Space says where the sidebar lists it (the 2026-12-30 decision in gx-core
/// sidebar_view/gbots.rs). Its chats and pages take no account and no sign-ins from it.
#[test]
fn a_bot_in_a_space_with_accounts_uses_none_of_them() {
    let here = Computer::new();
    let (shop, ada) = (here.project("shop"), here.project("ada"));
    let marked = here.db.execute(
        "UPDATE projects SET launchSettingsJson = ?2 WHERE projectId = ?1",
        [
            &ada,
            &json!({ "isBot": true, "gbotsBotId": "b_ada" }).to_string(),
        ],
    );
    assert_eq!(marked.expect("the bot's mark"), 1);
    let (own, bots) = (here.chat(&shop), here.chat(&ada));
    here.spaces([("work", &[&shop, &ada]), ("play", &[]), ("third", &[])]);
    // What the first sync with another computer leaves here.
    let key = "spaces/repo/place/gbot:b_ada";
    let entry = json!({ "key": key, "value": { "space": "work" }, "hlc": "1", "origin": "S1h" });
    let synced = here.db.execute(
        "INSERT INTO metadata (key, value, updatedAt) VALUES ('settingsSync', ?1, '')",
        [json!({ "entries": { key: entry } }).to_string()],
    );
    assert_eq!(synced.expect("the entry"), 1);
    let known = crate::settings_sync::synced_project_spaces(&here.db);
    assert_eq!(known, [("gbot:b_ada".to_string(), "work".to_string())]);
    let chat = flow_chat_ref(&here.server_id, &ada, &bots);
    // Where the chat can be saved: nowhere, its bot's strip, a project's strip in that Space, and a
    // strip of its own that was taken there.
    let shops = format!("p:{}", here.key_of(&shop, "shop"));
    let places = [
        json!({}),
        json!({ format!("chat/{chat}"): "p:gbot:b_ada" }),
        json!({ format!("chat/{chat}"): shops }),
        json!({
            format!("chat/{chat}"): "l:adas-own",
            "made/l:adas-own": true,
            "own/l:adas-own": chat,
            "space/l:adas-own": { "id": "work", "name": "work" },
        }),
    ];
    for place in places {
        let mut values = object(place.clone());
        values.extend(object(json!({
            "accounts/work": { "space": "work", "held": [{ "id": "login", "name": "Me" }] },
            "browser/work": { "space": "work", "own": true },
        })));
        let document = FlowDocument::from_wire(&json!({ "version": 1, "values": values }));
        write_flow_document(&here.db, &document).expect("the lanes");

        assert_eq!(here.now(&shop, &own), Some(("work".to_string(), 1)));
        assert_eq!(here.now(&ada, &bots), None, "{place}");
        assert_eq!(here.pages(&ada), FlowBrowser::Shared);
    }
}
