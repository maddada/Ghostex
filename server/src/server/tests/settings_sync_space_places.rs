//! Where settings sync files a project when another computer says it is in no Space: an old `null`
//! this computer had been ignoring, a removal made now, a place nobody synced, and copies of one
//! repository. Everything goes through the real routes (`settingsSyncExchange`, the Spaces and
//! project ones), and an update is played by putting the stored row back as an older version left it.

use super::*;
use crate::project_git_remote::{
    forget_cached_project_git_remote_for_test, set_cached_project_git_remote_for_test,
    ProjectGitRemote,
};

const SPACE: &str = "space-2-films";
const PLACE: &str = "spaces/repo/place/github.com/acme/films";
/// 2026-11-28, before any computer took a `null` place as a removal.
const OLD_NULL_HLC: &str = "1795903745398-000000-S8b";

struct Computer {
    state: Arc<AppState>,
    folder: tempfile::TempDir,
}

impl Computer {
    fn new(server_id: &str) -> Self {
        let folder = tempfile::tempdir().expect("tempdir");
        let state = test_app_state_for(
            get_gxserver_paths(Some(folder.path().join("home"))),
            server_id,
        );
        Self { state, folder }
    }

    fn id(&self) -> &str {
        &self.state.metadata.server_id
    }

    async fn call(&self, route: &str, params: Value) -> Value {
        let routed = route_http(
            self.state.clone(),
            rpc_request(route, &self.state.auth_token, json!({ "params": params })),
            "space-places".to_string(),
        )
        .await;
        assert_eq!(routed.response.status(), StatusCode::OK, "{route}");
        response_json(routed.response).await["result"].clone()
    }

    /// Adds a checkout of `github.com/acme/films` in `name`, its origin already probed.
    async fn add_checkout(&self, name: &str) -> String {
        let folder = self.folder.path().join(name);
        std::fs::create_dir_all(&folder).expect("checkout");
        let project = add_project_path_for_server_test(
            self.state.clone(),
            &self.state.auth_token,
            &folder,
            None,
        )
        .await;
        probed(project["path"].as_str().expect("path"));
        project["projectId"].as_str().expect("id").to_string()
    }

    /// Saves the one Space with these projects, as the sidebar does.
    async fn file(&self, projects: &[&str]) {
        self.file_in(&[(SPACE, "Films", projects)]).await;
    }

    async fn file_in(&self, filed: &[(&str, &str, &[&str])]) {
        let order: Vec<&str> = filed.iter().map(|(id, _, _)| *id).collect();
        let spaces: serde_json::Map<String, Value> = filed
            .iter()
            .map(|(id, name, projects)| {
                let space = json!({
                    "spaceId": id, "name": name, "icon": "stack", "color": "#3aa675",
                    "memberCollectionIds": [], "memberProjectIds": projects,
                });
                (id.to_string(), space)
            })
            .collect();
        self.call(
            "/api/updateSidebarSpaces",
            json!({ "state": { "order": order, "spaces": spaces } }),
        )
        .await;
    }

    async fn members(&self) -> Value {
        self.members_of(SPACE).await
    }

    async fn members_of(&self, space: &str) -> Value {
        let read = self.call("/api/readSidebarSpaces", json!({})).await;
        let spaces = read.get("sidebarSpaces").unwrap_or(&read);
        spaces["spaces"][space]["memberProjectIds"].clone()
    }

    /// A round that finds both computers alike: this computer's edits go into its entries and
    /// nothing is applied, as when no other computer can be reached.
    async fn round_that_applies_nothing(&self) {
        self.exchange_with(json!({
            "serverId": "S8b", "name": "Laptop", "probe": true, "digest": "other",
            "categories": ["spaces", "group", "always", "primary", "boosts"],
        }))
        .await;
    }

    /// Makes `project` the most recently updated one, which lists it first.
    fn touch(&self, project: &str, day: u8) {
        let changed = self
            .db()
            .execute(
                "UPDATE projects SET updatedAt = ?2 WHERE projectId = ?1",
                [project, &format!("2099-01-{day:02}T00:00:00.000Z")],
            )
            .expect("touch");
        assert_eq!(changed, 1);
    }

    /// `caller` sends `entries`; the answer holds everything this computer has.
    async fn exchange(&self, caller: &str, entries: Value) -> Value {
        let name = crate::connected_computers::this_computer_name();
        self.exchange_with(json!({ "serverId": caller, "name": name, "entries": entries }))
            .await
    }

    async fn exchange_with(&self, params: Value) -> Value {
        let routed = route_http(
            self.state.clone(),
            rpc_request(
                crate::settings_sync::EXCHANGE_ENDPOINT,
                &self.state.auth_token,
                params,
            ),
            "exchange".to_string(),
        )
        .await;
        assert_eq!(routed.response.status(), StatusCode::OK);
        response_json(routed.response).await["result"].clone()
    }

    fn db(&self) -> crate::storage::GxserverDatabase {
        crate::storage::open_gxserver_database(&self.state.paths).expect("db")
    }

    fn stored(&self) -> Value {
        let text: String = self
            .db()
            .query_row(
                "SELECT value FROM metadata WHERE key = 'settingsSync'",
                [],
                |row| row.get(0),
            )
            .expect("settings sync row");
        serde_json::from_str(&text).expect("json")
    }

    fn place(&self) -> Value {
        self.stored()["entries"][PLACE].clone()
    }

    fn moves(&self) -> Vec<String> {
        self.stored()["moves"]
            .as_array()
            .expect("moves")
            .iter()
            .map(|moved| moved["text"].as_str().unwrap_or_default().to_string())
            .collect()
    }

    /// Leaves the stored row as a version that ignored a `null` place did: the shared entry says
    /// null while this computer's Spaces and its baseline still have the project in its Space.
    fn holds_an_ignored_null(&self) {
        let mut stored = self.stored();
        let parent = stored["entries"][PLACE]["hlc"].clone();
        stored["entries"][PLACE] = json!({
            "key": PLACE, "value": null, "hlc": OLD_NULL_HLC, "parent": parent,
            "origin": "S8b", "originName": "Laptop",
        });
        stored
            .as_object_mut()
            .expect("row")
            .remove("ignoredPlacesSettled");
        self.save(&stored);
    }

    fn save(&self, stored: &Value) {
        self.db()
            .execute(
                "UPDATE metadata SET value = ?1 WHERE key = 'settingsSync'",
                [stored.to_string()],
            )
            .expect("save");
    }
}

fn probed(path: &str) {
    set_cached_project_git_remote_for_test(
        path,
        Some(ProjectGitRemote {
            origin_url: Some("https://github.com/acme/films.git".to_string()),
            repository_root_path: Some(path.to_string()),
        }),
    );
}

fn entries(answer: &Value) -> Value {
    answer["entries"].clone()
}

/// A stamp `ahead_ms` from now, written by `server_id`.
fn stamp(ahead_ms: i64, server_id: &str) -> String {
    let now = chrono::Utc::now().timestamp_millis();
    format!("{:013}-{:06}-{server_id}", now + ahead_ms, 0)
}

/// The computer with its films project in the Films Space, synced once.
async fn studio() -> (Computer, String) {
    let studio = Computer::new("S7a");
    let project = studio.add_checkout("films").await;
    studio.file(&[&project]).await;
    studio.exchange("S8b", json!([])).await;
    assert_eq!(studio.place()["value"], json!({ "space": SPACE }));
    (studio, project)
}

/// Something else that changed on another computer, which is all it takes for the next round to be
/// a full one. (Not a settings-file value: those go to the app through a queue the whole test
/// process shares.)
fn an_unrelated_change() -> Value {
    json!([{
        "key": "spaces/repo/pos/github.com/acme/shorts", "value": 1.0,
        "hlc": stamp(0, "S8b"), "origin": "S8b", "originName": "Laptop",
    }])
}

#[tokio::test]
async fn an_old_null_this_computer_ignored_does_not_empty_its_space_after_an_update() {
    let (studio, project) = studio().await;
    studio.holds_an_ignored_null();

    // Rounds that find both computers alike apply nothing, however long the server runs.
    studio.round_that_applies_nothing().await;
    assert_eq!(studio.members().await, json!([project]));

    // The first full one, for a change that has nothing to do with this project.
    studio.exchange("S8b", an_unrelated_change()).await;
    assert_eq!(studio.members().await, json!([project]));
    assert_eq!(studio.place()["value"], json!({ "space": SPACE }));
}

/// Another computer's own write of the project's place, newer than anything here.
fn place_edit(value: Value) -> Value {
    json!([{
        "key": PLACE, "value": value, "hlc": stamp(1_000, "S8b"),
        "origin": "S8b", "originName": "Laptop",
    }])
}

#[tokio::test]
async fn a_removal_made_on_another_computer_now_still_arrives_and_leaves_a_line() {
    // `null` is what the versions before this one write, the object what this one does.
    for removal in [json!(null), json!({ "space": null })] {
        let (studio, _) = studio().await;
        studio.exchange("S8b", place_edit(removal.clone())).await;
        assert_eq!(studio.members().await, json!([]), "{removal}");
        assert_eq!(
            studio.moves(),
            vec!["Sync moved 1 project: films out of Films (from Laptop)"],
            "{removal}"
        );
        let log = std::fs::read_to_string(&studio.state.paths.log_file).expect("log");
        assert!(log.contains("settingsSyncProjectLeftSpace"), "{log}");

        // Nothing more happens in the next round.
        let settled = studio.stored()["entries"].clone();
        studio.exchange("S8b", json!([])).await;
        assert_eq!(studio.members().await, json!([]), "{removal}");
        assert_eq!(studio.stored()["entries"], settled, "{removal}");
        assert_eq!(studio.moves().len(), 1, "{removal}");
    }
}

#[tokio::test]
async fn a_removal_arrives_after_the_old_null_was_settled_too() {
    let (studio, _) = studio().await;
    studio.holds_an_ignored_null();
    studio.exchange("S8b", an_unrelated_change()).await;
    studio.exchange("S8b", place_edit(json!(null))).await;
    assert_eq!(studio.members().await, json!([]));
}

#[tokio::test]
async fn a_removal_made_here_is_written_so_that_older_versions_take_it() {
    let (studio, _) = studio().await;
    studio.file(&[]).await;
    studio.exchange("S8b", json!([])).await;
    // Versions before 13.9.0 ignore a null but read an object without a Space as "nowhere".
    assert_eq!(studio.place()["value"], json!({ "space": null }));
    assert_eq!(studio.members().await, json!([]));
    assert_eq!(studio.moves(), Vec::<String>::new());
}

#[tokio::test]
async fn a_place_no_computer_synced_keeps_the_local_one() {
    let (studio, project) = studio().await;
    let mut stored = studio.stored();
    stored["entries"]
        .as_object_mut()
        .expect("entries")
        .remove(PLACE);
    studio.save(&stored);
    studio.exchange("S8b", an_unrelated_change()).await;
    assert_eq!(studio.members().await, json!([project]));
}

#[tokio::test]
async fn both_computers_settle_on_the_same_place_and_a_second_round_changes_nothing() {
    let (studio, films) = studio().await;
    // The laptop took the project out while on an old version: nowhere there, ignored here.
    let laptop = Computer::new("S8b");
    laptop.add_checkout("films").await;
    laptop.file(&[]).await;
    studio.holds_an_ignored_null();

    let mut sent = laptop.exchange("S7a", json!([])).await;
    for _ in 0..2 {
        let answer = studio.exchange("S8b", entries(&sent)).await;
        sent = laptop.exchange("S7a", entries(&answer)).await;
    }
    assert_eq!(studio.members().await, json!([films]));
    assert_eq!(laptop.members().await.as_array().expect("list").len(), 1);

    let held = |computer: &Computer| computer.stored()["entries"].clone();
    let (here, there) = (held(&studio), held(&laptop));
    assert_eq!(here[PLACE], there[PLACE]);
    let answer = studio.exchange("S8b", entries(&sent)).await;
    laptop.exchange("S7a", entries(&answer)).await;
    assert_eq!(held(&studio), here);
    assert_eq!(held(&laptop), there);
}

#[tokio::test]
async fn a_restart_changes_nothing_before_the_origins_are_probed() {
    let (studio, project) = studio().await;
    let path = path_to_string(&studio.folder.path().join("films"));
    studio.holds_an_ignored_null();
    forget_cached_project_git_remote_for_test(&path);
    studio.exchange("S8b", an_unrelated_change()).await;
    assert_eq!(studio.members().await, json!([project]));
    probed(&path);
    studio.exchange("S8b", json!([])).await;
    assert_eq!(studio.members().await, json!([project]));

    // The restarts after that one write no place again.
    let settled = studio.place();
    forget_cached_project_git_remote_for_test(&path);
    studio.exchange("S8b", json!([])).await;
    assert_eq!(studio.place(), settled);
    probed(&path);
    studio.exchange("S8b", json!([])).await;
    assert_eq!(studio.place(), settled);
    assert_eq!(studio.members().await, json!([project]));
}

#[tokio::test]
async fn a_second_checkout_of_a_filed_repository_joins_its_space() {
    let (studio, first) = studio().await;
    let synced = studio.place();
    let second = studio.add_checkout("films-review").await;
    studio.exchange("S8b", json!([])).await;
    assert_eq!(studio.place(), synced);
    let members = studio.members().await;
    let members = members.as_array().expect("list");
    assert!(members.contains(&json!(first)) && members.contains(&json!(second)));

    // Taking one copy out leaves the other one, and the repository, where they are.
    studio.file(&[&first]).await;
    studio.exchange("S8b", an_unrelated_change()).await;
    assert_eq!(studio.place(), synced);
    assert_eq!(studio.members().await, json!([first]));

    // Taking the last one out takes the repository out.
    studio.file(&[]).await;
    studio.exchange("S8b", json!([])).await;
    assert_eq!(studio.place()["value"], json!({ "space": null }));
    assert_eq!(studio.members().await, json!([]));
}

#[tokio::test]
async fn a_project_removed_and_added_back_between_two_rounds_keeps_its_space() {
    let (studio, project) = studio().await;
    let synced = studio.place();
    studio
        .call("/api/removeProject", json!({ "projectId": project }))
        .await;
    let again = studio.add_checkout("films").await;
    assert_ne!(again, project);
    studio.exchange("S8b", json!([])).await;
    assert_eq!(studio.place(), synced);
    assert!(studio
        .members()
        .await
        .as_array()
        .expect("list")
        .contains(&json!(again)));
}

#[tokio::test]
async fn a_computer_joining_sync_keeps_a_project_the_others_never_filed() {
    // The laptop has synced for a while and never filed the repository: its place is a seed.
    let laptop = Computer::new("S8b");
    laptop.add_checkout("films").await;
    let theirs = laptop.exchange("S9c", json!([])).await;
    assert_eq!(laptop.place()["value"], json!(null));
    tokio::time::sleep(std::time::Duration::from_millis(1_100)).await;

    let studio = Computer::new("S7a");
    let project = studio.add_checkout("films").await;
    studio.file(&[&project]).await;
    let answer = studio.exchange("S8b", entries(&theirs)).await;
    assert_eq!(studio.members().await, json!([project]));
    laptop.exchange("S7a", entries(&answer)).await;
    assert_eq!(laptop.members().await.as_array().expect("list").len(), 1);
}

/// The computer with two checkouts of the repository in the Films Space, synced, as listed.
async fn studio_with_two_checkouts() -> (Computer, [String; 2]) {
    let (studio, first) = studio().await;
    let second = studio.add_checkout("films-review").await;
    studio.file(&[&first, &second]).await;
    studio.touch(&second, 1);
    studio.exchange("S8b", json!([])).await;
    (studio, [second, first])
}

fn sorted(members: Value) -> Vec<String> {
    let mut members: Vec<String> = serde_json::from_value(members).expect("members");
    members.sort();
    members
}

#[tokio::test]
async fn one_of_two_checkouts_taken_out_and_put_back_keeps_both_in_the_space() {
    for moved in [0, 1] {
        let (studio, checkouts) = studio_with_two_checkouts().await;
        let both = sorted(json!(checkouts));
        let synced = studio.place();

        studio.file(&[&checkouts[1 - moved]]).await;
        studio.round_that_applies_nothing().await;
        assert_eq!(studio.place(), synced, "{moved}");
        studio.file(&[&checkouts[0], &checkouts[1]]).await;
        studio.round_that_applies_nothing().await;
        assert_eq!(
            studio.place()["value"],
            json!({ "space": SPACE }),
            "{moved}"
        );

        studio.exchange("S8b", an_unrelated_change()).await;
        assert_eq!(sorted(studio.members().await), both, "{moved}");
    }
}

#[tokio::test]
async fn one_of_two_checkouts_taken_out_stays_out_and_the_other_stays_in() {
    for moved in [0, 1] {
        let (studio, checkouts) = studio_with_two_checkouts().await;
        let stays = checkouts[1 - moved].as_str();
        let synced = studio.place();
        studio.file(&[stays]).await;
        for _ in 0..2 {
            studio.exchange("S8b", an_unrelated_change()).await;
            assert_eq!(studio.members().await, json!([stays]), "{moved}");
            assert_eq!(studio.place(), synced, "{moved}");
        }
        assert_eq!(studio.moves(), Vec::<String>::new(), "{moved}");

        // Another computer moving the repository moves the checkout that is filed.
        let mut elsewhere = place_edit(json!({ "space": OTHER_SPACE }));
        elsewhere.as_array_mut().expect("list").push(json!({
            "key": format!("spaces/space/exists/{OTHER_SPACE}"), "value": true,
            "hlc": stamp(1_000, "S8b"), "origin": "S8b", "originName": "Laptop",
        }));
        studio.exchange("S8b", elsewhere).await;
        assert_eq!(studio.members_of(OTHER_SPACE).await, json!([stays]));

        // Out everywhere and filed again: every checkout follows.
        for (place, there) in [
            (json!({ "space": null }), vec![]),
            (json!({ "space": SPACE }), sorted(json!(checkouts))),
        ] {
            let mut edit = place_edit(place);
            edit[0]["hlc"] = json!(stamp(if there.is_empty() { 2_000 } else { 3_000 }, "S8b"));
            studio.exchange("S8b", edit).await;
            assert_eq!(sorted(studio.members().await), there, "{moved}");
        }
    }
}

const OTHER_SPACE: &str = "space-3-shorts";

#[tokio::test]
async fn one_of_two_checkouts_moved_to_another_space_and_back_keeps_both_in_the_first() {
    for moved in [0, 1] {
        let (studio, checkouts) = studio_with_two_checkouts().await;
        let both = sorted(json!(checkouts));
        let (stays, moves) = (checkouts[1 - moved].as_str(), checkouts[moved].as_str());

        studio
            .file_in(&[
                (SPACE, "Films", &[stays]),
                (OTHER_SPACE, "Shorts", &[moves]),
            ])
            .await;
        studio.round_that_applies_nothing().await;
        assert_eq!(
            studio.place()["value"],
            json!({ "space": OTHER_SPACE }),
            "{moved}"
        );
        studio
            .file_in(&[
                (SPACE, "Films", &[stays, moves]),
                (OTHER_SPACE, "Shorts", &[]),
            ])
            .await;
        studio.round_that_applies_nothing().await;
        assert_eq!(
            studio.place()["value"],
            json!({ "space": SPACE }),
            "{moved}"
        );

        studio.exchange("S8b", an_unrelated_change()).await;
        assert_eq!(sorted(studio.members().await), both, "{moved}");
        assert_eq!(studio.members_of(OTHER_SPACE).await, json!([]), "{moved}");
    }
}

#[tokio::test]
async fn a_checkout_moved_here_stays_the_edit_when_the_other_one_is_listed_first() {
    for moved in [0, 1] {
        let (studio, checkouts) = studio_with_two_checkouts().await;
        let (stays, moves) = (checkouts[1 - moved].as_str(), checkouts[moved].as_str());
        studio.touch(moves, 2);
        studio
            .file_in(&[
                (SPACE, "Films", &[stays]),
                (OTHER_SPACE, "Shorts", &[moves]),
            ])
            .await;
        studio.round_that_applies_nothing().await;
        let edit = studio.place();
        assert_eq!(edit["value"], json!({ "space": OTHER_SPACE }), "{moved}");

        // Work in the other checkout lists it first. No one moved anything.
        studio.touch(stays, 3);
        studio.round_that_applies_nothing().await;
        assert_eq!(studio.place(), edit, "{moved}");
        studio.exchange("S8b", an_unrelated_change()).await;
        assert_eq!(
            sorted(studio.members_of(OTHER_SPACE).await),
            sorted(json!(checkouts)),
            "{moved}"
        );
    }
}

const GROUP: &str = "group-1-kino";

#[tokio::test]
async fn a_group_another_computer_took_a_project_out_of_leaves_a_line_and_one_deleted_here_does_not(
) {
    for change in [
        "deleted there",
        "moved there",
        "deleted here",
        "Space deleted there",
    ] {
        let (studio, project) = studio().await;
        studio
            .call(
                "/api/updateSidebarProjectCollections",
                json!({ "state": { "order": [GROUP], "nextCollectionNumber": 2, "collections": {
                    GROUP: { "collectionId": GROUP, "title": "Kino", "color": "#3aa675",
                             "projectIds": [project] },
                } } }),
            )
            .await;
        studio
            .call(
                "/api/updateSidebarSpaces",
                json!({ "state": { "order": [SPACE], "spaces": { SPACE: {
                    "spaceId": SPACE, "name": "Films", "icon": "stack", "color": "#3aa675",
                    "memberCollectionIds": [GROUP], "memberProjectIds": [],
                } } } }),
            )
            .await;
        studio.exchange("S8b", json!([])).await;
        assert_eq!(studio.place()["value"], json!({ "group": GROUP }));
        assert_eq!(studio.moves(), Vec::<String>::new());

        if change == "Space deleted there" {
            let deletion = json!([{
                "key": format!("spaces/space/exists/{SPACE}"), "value": null,
                "hlc": stamp(1_000, "S8b"), "origin": "S8b", "originName": "Laptop",
            }]);
            studio.exchange("S8b", deletion).await;
            assert_eq!(
                studio.moves(),
                vec!["Sync moved 1 project: films out of Films (from Laptop)"]
            );
            let groups = studio
                .call("/api/readSidebarProjectCollections", json!({}))
                .await;
            assert!(groups.to_string().contains(&project), "{groups}");
            continue;
        }

        // Each leaves the project directly in the group's Space.
        match change {
            "deleted there" => {
                let deletion = json!([{
                    "key": format!("spaces/group/exists/{GROUP}"), "value": null,
                    "hlc": stamp(1_000, "S8b"), "origin": "S8b", "originName": "Laptop",
                }]);
                studio.exchange("S8b", deletion).await;
            }
            "moved there" => {
                let edit = place_edit(json!({ "space": SPACE }));
                studio.exchange("S8b", edit).await;
            }
            _ => {
                let params = json!({ "collectionId": GROUP });
                studio.call("/api/deleteSyncedProjectGroup", params).await;
            }
        }
        let elsewhere = change != "deleted here";
        assert_eq!(studio.members().await, json!([project]), "{change}");
        let line = "Sync moved 1 project: films out of Kino to Films (from Laptop)";
        let lines: Vec<String> = elsewhere.then(|| line.to_string()).into_iter().collect();
        assert_eq!(studio.moves(), lines, "{change}");
        let log = std::fs::read_to_string(&studio.state.paths.log_file).unwrap_or_default();
        assert_eq!(
            log.contains("settingsSyncProjectLeftSpace"),
            elsewhere,
            "{change}"
        );
    }
}

/// A bot is filed by its own id (the 2026-12-30 decision in gx-core sidebar_view/gbots.rs): one of
/// the same name on another computer is another bot.
#[tokio::test]
async fn a_bots_space_syncs_as_that_bots_and_not_as_a_folder_of_its_name() {
    let (studio, project) = studio().await;
    let settings = crate::shared_settings_file::shared_settings_path(&studio.state.paths);
    std::fs::create_dir_all(&studio.state.paths.app_config_dir).expect("settings folder");
    std::fs::write(settings, json!({ "gbotsEnabled": true }).to_string()).expect("settings");
    let added = json!({ "op": "create", "name": "Ada", "agentId": "claude" });
    let bot = studio.call("/api/gbots", added).await["bot"].clone();
    let bot_id = bot["botId"].as_str().expect("its id");
    let of_bot = bot["projectId"].as_str().expect("its project");

    studio.file(&[of_bot, &project]).await;
    studio.exchange("S8b", json!([])).await;
    let key = format!("spaces/repo/place/gbot:{bot_id}");
    let stored = studio.stored();
    assert_eq!(stored["entries"][&key]["value"], json!({ "space": SPACE }));
    let places = stored["entries"].as_object().expect("entries").keys();
    let places = places.filter(|key| key.starts_with("spaces/repo/place/"));
    assert_eq!(places.count(), 2, "the project and the bot, nothing else");

    let from_laptop = |key: &str, value: Value| {
        json!([{ "key": key, "value": value, "hlc": stamp(1_000, "S8b"),
                 "origin": "S8b", "originName": "Laptop" }])
    };
    let nowhere = json!({ "space": null });
    let folder = bot["folder"].as_str().expect("its folder");
    let name = folder.rsplit('/').next().unwrap_or_default();
    let theirs = format!("spaces/repo/place/dir:{name}");
    let answer = studio
        .exchange("S8b", from_laptop(&theirs, nowhere.clone()))
        .await;
    assert!(answer.is_object());
    assert_eq!(studio.members().await, json!([of_bot, project]));

    // The bot itself taken out there is taken out here, and so back at Home.
    studio.exchange("S8b", from_laptop(&key, nowhere)).await;
    assert_eq!(studio.members().await, json!([project]));
}
