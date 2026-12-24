//! A row in the Inbox for a page opened through a link on another Live page (a cover's section):
//! tapping it opens the page, also when no message in the chat holds the cover, and a page that is
//! gone leaves the list.

use super::*;
use ghostex_gx_chat_core::{
    questions::resource_index::ResourceEntry,
    state::{ChatContext, ChatState},
    Effect, OpenTarget,
};

const COVER: &str = "<!doctype html><html><head><meta name=\"ghostex-page\" content=\"v2\">\
    <title>Three looks</title></head><body><a href=\"fixes.html\">The fixes</a><a href=\"more.html\">More</a><gx-questions>\
    <gx-question tag=\"auto\" name=\"look\" title=\"Which look?\"><gx-choice value=\"a\">A</gx-choice></gx-question>\
    </gx-questions></body></html>";

const FIXES: &str = "<!doctype html><html><head><meta name=\"ghostex-page\" content=\"v2\">\
    <title>19 fixes</title></head><body><gx-questions>\
    <gx-question tag=\"auto\" name=\"fixes\" title=\"Fix all 19?\"><gx-choice value=\"yes\">Yes</gx-choice><gx-choice value=\"no\">No</gx-choice></gx-question>\
    <gx-question tag=\"auto\" name=\"when\" title=\"When?\"><gx-choice value=\"now\">Now</gx-choice><gx-choice value=\"later\">Later</gx-choice></gx-question>\
    </gx-questions></body></html>";

struct Linked {
    temp: tempfile::TempDir,
    state: Arc<AppState>,
    project_id: String,
    session_id: String,
    cover: String,
    page: String,
}

impl Linked {
    /// A coordinator's chat with a cover page published into its Inbox and never put in a message,
    /// and the section page the user opened through the cover's link.
    async fn new() -> Self {
        Self::with(FIXES).await
    }

    async fn with(section: &str) -> Self {
        let temp = tempfile::tempdir().expect("tempdir");
        let state = test_app_state(get_gxserver_paths(Some(temp.path().join("home"))));
        let transcript = temp.path().join("chat.jsonl");
        std::fs::write(
            &transcript,
            format!(
                "{}\n",
                json!({
                    "type": "user", "uuid": "u1", "sessionId": "chat",
                    "timestamp": "2026-12-23T17:00:00.000Z",
                    "message": { "role": "user", "content": "Show me the looks" },
                })
            ),
        )
        .expect("transcript");
        let pages = temp.path().join("pages");
        std::fs::create_dir_all(&pages).expect("pages folder");
        std::fs::write(pages.join("cover.html"), COVER).expect("cover");
        std::fs::write(pages.join("fixes.html"), section).expect("section");
        let (project_id, session_id) = {
            let db = open_gxserver_database(&state.paths).expect("db");
            let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
            let project = repository
                .create_project(
                    json!({ "name": "Pages", "path": temp.path() })
                        .as_object()
                        .expect("project params"),
                )
                .expect("project");
            let session = repository
                .create_session(
                    json!({
                        "projectId": project["projectId"], "kind": "agent", "agentId": "claude",
                        "title": "Coordinator", "lifecycleState": "running",
                        "runtimeSettings": {
                            "agentName": "claude", "agentSessionId": "chat",
                            "agentSessionPath": transcript,
                        },
                    })
                    .as_object()
                    .expect("session params"),
                    false,
                )
                .expect("session");
            let key = (
                session["projectId"]
                    .as_str()
                    .expect("projectId")
                    .to_string(),
                session["sessionId"]
                    .as_str()
                    .expect("sessionId")
                    .to_string(),
            );
            crate::coordinators::insert_coordinator(&db, &key.0, &key.1, "", "")
                .expect("coordinator");
            crate::coordinators::mark_coordinator_v2(&db, &key).expect("v2");
            key
        };
        let session_ref = crate::ids::create_global_session_ref(
            state.metadata.server_id.as_str(),
            &project_id,
            &session_id,
        );
        let published = route_http(
            state.clone(),
            rpc_request(
                "/api/publishVisualPage",
                &state.auth_token,
                json!({ "params": {
                    "title": "Three looks", "html": COVER, "sessionRef": session_ref,
                    "sourcePath": pages.join("cover.html"),
                } }),
            ),
            "publish".to_string(),
        )
        .await;
        let cover = response_json(published.response).await["result"]["id"]
            .as_str()
            .expect("cover id")
            .to_string();
        let mut linked = Self {
            temp,
            state,
            project_id,
            session_id,
            cover,
            page: String::new(),
        };
        linked.page = linked.follow_link().await;
        linked
    }

    /// The user follows the cover's link; the id of the page it opens.
    async fn follow_link(&self) -> String {
        self.follow("fixes.html").await
    }

    async fn follow(&self, file: &str) -> String {
        let followed = self
            .get(&format!("/visual/{}/link?href={file}", self.cover))
            .await;
        assert_eq!(followed.status(), StatusCode::SEE_OTHER);
        followed.headers()["location"]
            .to_str()
            .expect("location")
            .trim_start_matches("/visual/")
            .to_string()
    }

    async fn get(&self, path: &str) -> Response<Body> {
        route_http(
            self.state.clone(),
            Request::get(path).body(Body::empty()).expect("request"),
            "get".to_string(),
        )
        .await
        .response
    }

    /// The chat's index as every client gets it.
    fn index(&self) -> Vec<Value> {
        crate::session_chat_open_questions::refresh(
            &self.state,
            &self.project_id,
            &self.session_id,
            None,
        );
        let db = open_gxserver_database(&self.state.paths).expect("db");
        crate::session_chat_resources::read_entries(&db, &self.project_id, &self.session_id)
            .into_iter()
            .map(|entry| serde_json::to_value(entry).expect("entry"))
            .collect()
    }

    fn entry(&self) -> ResourceEntry {
        self.index()
            .into_iter()
            .find(|entry| entry["id"] == self.page.as_str())
            .map(|entry| serde_json::from_value(entry).expect("entry"))
            .expect("the section's index entry")
    }

    /// What tapping the page's row does in the chat.
    fn tap(&self) -> Vec<Effect> {
        let mut chat = ChatState::default();
        *chat.session.resource_index = self.index().into();
        ghostex_gx_chat_core::questions::open_questions::open_resource(
            &mut chat,
            &ChatContext::default(),
            &self.page,
        )
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_linked_pages_row_opens_though_no_message_holds_its_cover() {
    let linked = Linked::new().await;
    assert_eq!(linked.entry().status, "waiting");
    let effects = linked.tap();
    let url = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Open(OpenTarget::Url { url, .. }) => Some(url.clone()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("the page opens, not {effects:?}"));
    let path = &url[url.find("/visual/").expect("a page address")..];
    assert_eq!(path, format!("/visual/{}", linked.page));
    assert_eq!(linked.get(path).await.status(), StatusCode::OK);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_linked_pages_questions_get_numbers_and_keep_them() {
    let linked = Linked::new().await;
    // The cover took Q1.
    assert_eq!(linked.entry().tags, ["Q2", "Q3"]);
    assert!(!linked.entry().seen_only());
    // The agent edits the file, with a question put before the others: those keep their numbers.
    let file = linked.temp.path().join("pages/fixes.html");
    let edited = FIXES.replace(
        "<gx-questions>",
        "<gx-questions><gx-question tag=\"auto\" name=\"who\" title=\"Who?\"><gx-choice value=\"me\">Me</gx-choice></gx-question>",
    );
    std::fs::write(&file, edited).expect("edit");
    let later = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
    std::fs::File::options()
        .write(true)
        .open(&file)
        .and_then(|file| file.set_modified(later))
        .expect("newer file");
    assert_eq!(linked.follow_link().await, linked.page);
    assert_eq!(linked.entry().tags, ["Q4", "Q2", "Q3"]);
}

/// A section that writes the cover's own Q1 would be settled by the cover's answer.
#[tokio::test(flavor = "multi_thread")]
async fn a_linked_pages_tag_that_another_question_has_is_changed() {
    let linked = Linked::with(&FIXES.replacen("tag=\"auto\"", "tag=\"Q1\"", 1)).await;
    let tags = linked.entry().tags;
    assert_eq!(tags.len(), 2);
    assert!(!tags.contains(&"Q1".to_string()), "{tags:?}");
    // The file still says Q1 when it is read again.
    let file = linked.temp.path().join("pages/fixes.html");
    std::fs::File::options()
        .write(true)
        .open(&file)
        .and_then(|file| {
            file.set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(5))
        })
        .expect("newer file");
    assert_eq!(linked.follow_link().await, linked.page);
    assert_eq!(linked.entry().tags, tags);
}

/// Two sections of one cover that write the same tag: answering one must not settle the other.
#[tokio::test(flavor = "multi_thread")]
async fn two_linked_pages_never_share_a_tag() {
    let section = FIXES.replacen("tag=\"auto\"", "tag=\"Q7\"", 1);
    let linked = Linked::with(&section).await;
    assert_eq!(linked.entry().tags[0], "Q7");
    std::fs::write(linked.temp.path().join("pages/more.html"), &section).expect("second section");
    let more = linked.follow("more.html").await;
    let first = linked.entry().tags;
    let second = linked
        .index()
        .into_iter()
        .find(|entry| entry["id"] == more.as_str())
        .expect("the second section's entry");
    let second: ResourceEntry = serde_json::from_value(second).expect("entry");
    assert_eq!(second.tags.len(), 2);
    assert!(
        second.tags.iter().all(|tag| !first.contains(tag)),
        "{first:?} {:?}",
        second.tags
    );
}

/// A page a link made before links numbered them, opened from its row.
#[tokio::test(flavor = "multi_thread")]
async fn an_older_linked_page_gets_its_numbers_when_it_is_opened() {
    let linked = Linked::new().await;
    let stored = linked
        .state
        .paths
        .root_dir
        .join(format!("visual-pages/{}.html", linked.page));
    let html = std::fs::read_to_string(&stored).expect("stored page");
    let older = html
        .replace("tag=\"Q2\"", "tag=\"auto\"")
        .replace("tag=\"Q3\"", "tag=\"auto\"");
    assert_ne!(older, html);
    std::fs::write(&stored, older).expect("older page");
    assert!(linked.entry().tags.is_empty());
    let opened = linked.get(&format!("/visual/{}", linked.page)).await;
    assert_eq!(opened.status(), StatusCode::OK);
    assert_eq!(linked.entry().tags.len(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_linked_page_that_is_gone_leaves_the_list_and_says_so() {
    let linked = Linked::new().await;
    assert_eq!(linked.entry().status, "waiting");
    let folder = linked.state.paths.root_dir.join("visual-pages");
    for extension in ["html", "json"] {
        std::fs::remove_file(folder.join(format!("{}.{extension}", linked.page))).expect("remove");
    }
    assert_eq!(linked.entry().status, "withdrawn");
    let gone = linked.get(&format!("/visual/{}", linked.page)).await;
    assert_eq!(gone.status(), StatusCode::NOT_FOUND);
    let body = axum::body::to_bytes(gone.into_body(), 64 * 1024)
        .await
        .expect("body");
    assert!(String::from_utf8_lossy(&body).contains("This page is gone"));
}
