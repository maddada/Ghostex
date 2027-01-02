//! How long a Settings page is before anyone opened it on this computer: asked once, quietly, a
//! little after the app's start, and kept with what the pages remember of their last visit
//! (`listRows` in `settingsModalNavigation`), so the first visit waits with as many rows as it gets.
//!
//! CDXC:Settings 2026-12-30 DECISION:
//! User: "I don't like how the page jumps", and "Make sure the skeleton that you show me matches the size of the final." A page remembers its size when it is drawn, so its first visit had only a guess, and after an update that is the visit everybody sees. The app asks for it beforehand, one page after the other and only while something of a page is unknown; what a visit remembered is never replaced. A read may stand here only if it brings up no sign-in, password or permission question (so it opens no saved key), costs nothing and asks no other company more than opening the page does. Nothing of an answer is kept but the number of rows and which cloud services are set up. A failed read keeps nothing and isn't repeated before the next start.
//! SEE-ALSO: fields/steady.rs (the skeletons), app/updates/first_shapes.rs (when the app asks).
use super::model::SettingsTabId;
use super::store::SettingsStore;
use super::tabs::general::muted;
use super::tabs::security::agent_changes;
use super::tabs::{
    accounts, autopilot, cloud_boxes, coordinators, integrations, media_gen, permissions, projects,
    remote, secrets, voice_agent, voice_dictate, workspaces,
};
use serde_json::{Value, json};

/// What a page's answers say about its size before it was ever opened (app/updates/first_shapes.rs).
#[derive(Debug, Default)]
pub(crate) struct FirstShape {
    /// For [`SettingsStore::remember_rows`].
    pub(crate) rows: Vec<(String, usize)>,
    /// The cloud services that are set up, from the one page that knows them.
    pub(crate) services_on: Option<Vec<String>>,
}

/// One read: its path, its parameters and its answer. A page that waits for a failed one gets no
/// shape, so here it is always there.
pub(crate) type Answered = (&'static str, Value, Option<Value>);

pub(crate) struct FirstRead {
    pub(crate) page: SettingsTabId,
    /// It is asked while one of these is unknown. The answers give every one of them, or it would
    /// be asked again at each start.
    lists: &'static [&'static str],
    /// Its answers also say which cloud services are set up.
    services: bool,
    /// The next read after those that were answered.
    pub(crate) next: fn(&[Answered]) -> Option<(&'static str, Value)>,
    pub(crate) shape: fn(&SettingsStore, &[Answered]) -> FirstShape,
}

pub(crate) const FIRST_READS: &[FirstRead] = &[
    FirstRead {
        page: SettingsTabId::Integrations,
        lists: &[integrations::SKILL_AGENTS],
        services: false,
        next: |answered| {
            let read = ("/api/machineIntegrations", json!({ "action": "status" }));
            in_turn(answered, [read])
        },
        shape: |_, answered| rows(integrations::skill_rows_of(said(answered, 0))),
    },
    FirstRead {
        page: SettingsTabId::Integrations,
        lists: &[integrations::TOOLS],
        services: false,
        next: |answered| {
            let params = json!({ "action": "list", "includeDesktopControl": false });
            in_turn(answered, [("/api/managedTools", params)])
        },
        shape: |store, answered| rows(integrations::tool_rows_of(store, said(answered, 0))),
    },
    // GBots first: while they are off, that is an error and the rest isn't asked. The page then
    // counts by the settings, which name every project with a level of its own.
    FirstRead {
        page: SettingsTabId::Permissions,
        lists: &[permissions::EXCEPTIONS],
        services: false,
        next: |answered| {
            let reads = [
                ("/api/gbots", json!({ "op": "list" })),
                ("/api/autopilot", json!({ "op": "read", "limit": 0 })),
            ];
            in_turn(answered, reads)
        },
        shape: |store, answered| {
            let count = permissions::exception_rows_of(store, said(answered, 0), said(answered, 1));
            rows([(permissions::EXCEPTIONS, count)])
        },
    },
    FirstRead {
        page: SettingsTabId::Permissions,
        lists: &[agent_changes::LIST],
        services: false,
        next: |answered| in_turn(answered, [agent_changes::first_read()]),
        shape: |_, answered| {
            let count = agent_changes::rows_of(said(answered, 0));
            rows(count.map(|count| (agent_changes::LIST, count)))
        },
    },
    FirstRead {
        page: SettingsTabId::Workspaces,
        lists: &[workspaces::WORKSPACES],
        services: false,
        next: workspaces::shape::next_read,
        shape: |_, answered| FirstShape {
            rows: workspaces::shape::shape(answered),
            services_on: None,
        },
    },
    FirstRead {
        page: SettingsTabId::Coordinators,
        lists: &[
            coordinators::COMPUTERS,
            coordinators::AWAY_AFTER,
            coordinators::SWITCH_TO,
        ],
        services: false,
        next: |answered| in_turn(answered, [(coordinators::SHAPE, json!({}))]),
        shape: |_, answered| rows(coordinators::shape(said(answered, 0)).into_iter().flatten()),
    },
    FirstRead {
        page: SettingsTabId::Autopilot,
        lists: &[
            autopilot::SCOPE_ROWS,
            autopilot::SUPERVISOR_LINES,
            autopilot::SUMMARY_ROWS,
        ],
        services: false,
        next: |answered| {
            // The page's own read. Of the log it needs only whether there is one.
            let read = ("/api/autopilot", json!({ "op": "read", "limit": 1 }));
            in_turn(answered, [read])
        },
        shape: |_, answered| rows(autopilot::rows_of(said(answered, 0)).into_iter().flatten()),
    },
    FirstRead {
        page: SettingsTabId::Dictation,
        lists: &[voice_dictate::HEX_LINES, voice_dictate::REMOVE_ROWS],
        services: false,
        next: voice_dictate::shape::next_read,
        shape: |_, answered| rows(voice_dictate::shape::shape(answered)),
    },
    // Dictation's key row has the same buttons, also while the Voice Agent is turned off.
    key_buttons(SettingsTabId::VoiceAgent),
    key_buttons(SettingsTabId::Dictation),
    FirstRead {
        page: SettingsTabId::Notifications,
        lists: &[muted::ROWS],
        services: false,
        next: |answered| in_turn(answered, [(muted::READ, json!({}))]),
        shape: |_, answered| rows([(muted::ROWS, muted::rows_of(said(answered, 0)))]),
    },
    FirstRead {
        page: SettingsTabId::MediaGen,
        lists: &[media_gen::CARDS],
        services: false,
        next: |answered| in_turn(answered, [(media_gen::SHAPE_ENDPOINT, json!({}))]),
        shape: |_, answered| rows(media_gen::rows_of(said(answered, 0))),
    },
    FirstRead {
        page: SettingsTabId::Secrets,
        lists: &[secrets::ACCOUNT_ROWS, secrets::NOTICE],
        services: false,
        next: |answered| in_turn(answered, [(secrets::SHAPE, json!({}))]),
        shape: |_, answered| rows(secrets::shape(said(answered, 0)).into_iter().flatten()),
    },
    FirstRead {
        page: SettingsTabId::CloudBoxes,
        lists: &[
            cloud_boxes::AWAKE_BOXES,
            cloud_boxes::ASLEEP_BOXES,
            cloud_boxes::ACCOUNTS,
        ],
        services: true,
        next: |answered| {
            let reads = [
                json!({ "action": "providers" }),
                json!({ "action": "list", "refresh": false }),
                json!({ "action": "runs", "limit": 1 }),
                json!({ "action": "agentLogins" }),
            ];
            in_turn(answered, reads.map(|params| ("/api/cloudBoxes", params)))
        },
        shape: |_, answered| {
            let said = |at| said(answered, at);
            cloud_boxes::shape_of(said(0), said(1), said(2), said(3))
                .map(|shape| FirstShape {
                    services_on: Some(shape.services_on),
                    ..rows(shape.rows)
                })
                .unwrap_or_default()
        },
    },
    // For all of the Devices pages.
    FirstRead {
        page: SettingsTabId::Remote,
        lists: remote::shape::LISTS,
        services: false,
        next: |answered| in_turn(answered, [(remote::shape::SHAPE, json!({}))]),
        shape: |store, answered| rows(remote::shape::shape(store, said(answered, 0))),
    },
    // A project's Cloud box group goes by the services that are set up: after Cloud Boxes.
    FirstRead {
        page: SettingsTabId::Projects,
        lists: &[projects::shape::ASKED],
        services: false,
        next: |answered| {
            let read = ("/api/cloudBoxes", json!({ "action": "snapshots" }));
            in_turn(answered, [read])
        },
        shape: |store, answered| {
            let known = store.sidebar_state()["hud"]["projectSettingsProjects"].as_array();
            let rows = known
                .filter(|projects| !projects.is_empty())
                .zip(store.cloud_services_on())
                .and_then(|(known, on)| projects::shape::shape_of(said(answered, 0), known, on));
            FirstShape {
                rows: rows.unwrap_or_default(),
                services_on: None,
            }
        },
    },
    // These answers wait for the first reading after gxserver's start: last, so nobody waits for them.
    FirstRead {
        page: SettingsTabId::Workspaces,
        lists: &[workspaces::shape::ACCOUNTS],
        services: false,
        next: workspaces::shape::next_accounts_read,
        shape: |_, answered| FirstShape {
            rows: workspaces::shape::accounts_shape(answered),
            services_on: None,
        },
    },
    FirstRead {
        page: SettingsTabId::Accounts,
        lists: accounts::LISTS,
        services: false,
        next: |answered| in_turn(answered, [(accounts::SHAPE, json!({}))]),
        shape: |_, answered| rows(accounts::shape(said(answered, 0))),
    },
];

const fn key_buttons(page: SettingsTabId) -> FirstRead {
    FirstRead {
        page,
        lists: &[voice_agent::FORGET_BUTTON],
        services: false,
        next: |answered| in_turn(answered, [(voice_agent::shape::SHAPE, json!({}))]),
        shape: |_, answered| rows(voice_agent::shape::shape(said(answered, 0))),
    }
}

/// The next of `reads`, none of which needs another's answer.
fn in_turn<const N: usize>(
    answered: &[Answered],
    reads: [(&'static str, Value); N],
) -> Option<(&'static str, Value)> {
    reads.into_iter().nth(answered.len())
}

fn said(answered: &[Answered], at: usize) -> &Value {
    let answer = answered.get(at).and_then(|read| read.2.as_ref());
    answer.unwrap_or(&Value::Null)
}

fn rows(rows: impl IntoIterator<Item = (&'static str, usize)>) -> FirstShape {
    let rows = rows.into_iter();
    FirstShape {
        rows: rows.map(|(list, rows)| (list.to_string(), rows)).collect(),
        services_on: None,
    }
}

impl FirstRead {
    /// Whether something it says is unknown here, for a page that is there and turned on.
    pub(crate) fn wanted(&self, store: &SettingsStore) -> bool {
        let unknown = |list: &&str| store.known_rows(list).is_none();
        let on = |page| store.page_exists_here(page) && store.built_in_extension_allows_page(page);
        // A project has the group only while Cloud Boxes is on.
        let group_on = self.page != SettingsTabId::Projects || on(SettingsTabId::CloudBoxes);
        // With Don't allow no account is read, and Accounts remembers nothing.
        let readable = self.page != SettingsTabId::Accounts || !accounts::sign_ins_denied(store);
        on(self.page)
            && group_on
            && readable
            && (self.lists.iter().any(unknown)
                || (self.services && store.cloud_services_on().is_none()))
    }
}

#[cfg(all(test, feature = "modal-demo-snapshot"))]
mod tests {
    use super::super::super::native_modal_kit::ModalPalette;
    use super::super::model::SettingsOpenRequest;
    use super::super::palette::SettingsPalette;
    use super::super::restore::OpenFormMemory;
    use super::*;
    use gpui::AppContext as _;
    use std::rc::Rc;

    /// A list its answers don't give would be asked for at every start.
    #[gpui::test]
    fn every_list_that_is_asked_for_is_in_the_answers(cx: &mut gpui::TestAppContext) {
        let state = json!({ "hud": {
            "settings": { "settingsModalNavigation": { "cloudServices": { "on": [] } } },
            "projectSettingsProjects": [{ "projectId": "boats", "name": "Boats", "path": "/boats" }],
        } });
        let store = cx.new(|_| {
            SettingsStore::new(
                Rc::new(|_, _| {}),
                SettingsPalette::resolve(&ModalPalette::resolve(false, None)),
                SettingsOpenRequest {
                    drawn_by_app: true,
                    ..Default::default()
                },
                state,
                OpenFormMemory::default(),
            )
        });
        let answer = |path: &str, params: &Value| match (path, params["action"].as_str()) {
            ("/api/machineIntegrations", _) => json!({ "skills": [] }),
            ("/api/managedTools", _) => json!({ "tools": [] }),
            ("/api/cloudBoxes", Some("providers")) => json!({ "providers": [] }),
            ("/api/cloudBoxes", Some("agentLogins")) => json!({ "logins": [] }),
            ("/api/cloudBoxes", Some("snapshots")) => json!({ "snapshots": [] }),
            ("/api/cloudBoxes", _) => json!({ "boxes": [] }),
            ("/api/readWorkspaces", _) => json!({ "sidebarWorkspaces": {
                "order": ["personal"],
                "workspaces": {
                    "personal": { "workspaceId": "personal", "name": "Personal", "kind": "personal" },
                },
            } }),
            ("/api/agentControls", _) => json!({ "count": 0 }),
            (voice_agent::shape::SHAPE, _) => json!({ "keys": {} }),
            (coordinators::SHAPE, _) => json!({ "computers": 1 }),
            ("/api/autopilot", _) => json!({ "config": { "enabled": false } }),
            ("/api/readDictateShape", _) => json!({ "settings": { "engine": "openai" } }),
            (remote::shape::SHAPE, _) => json!({
                "phones": 1, "computersLetIn": 0, "links": 0, "helperMissing": 0, "fallsBack": 0,
                "screenAllowed": 0, "microphoneInstalled": 0,
            }),
            (accounts::SHAPE, _) => json!({ "accounts": [], "yearCard": { "states": [] } }),
            (secrets::SHAPE, _) => json!({ "accounts": 0, "onePasswordCliInstalled": true }),
            _ => json!({}),
        };
        store.read_with(cx, |store, _| {
            for read in FIRST_READS {
                let mut answered: Vec<Answered> = Vec::new();
                while let Some((path, params)) = (read.next)(&answered) {
                    let answer = answer(path, &params);
                    answered.push((path, params, Some(answer)));
                    assert!(answered.len() < 20, "{path} is asked without end");
                }
                let shape = (read.shape)(store, &answered);
                for list in read.lists {
                    let given = shape.rows.iter().any(|(given, _)| given == list);
                    assert!(given, "{list} is not in {:?}", shape.rows);
                }
                assert_eq!(shape.services_on.is_some(), read.services);
            }
        });
    }
}
