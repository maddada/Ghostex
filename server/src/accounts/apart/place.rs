//! Whether the account a chat is saved with reaches the chat's conversation, by where its file is.
//!
//! CDXC:AgentProviders 2026-12-30 WHY:
//! Ghostex 15.0.2 and older don't know an account that keeps its chats apart. Whoever went back to one could have such a chat moved to another account, by hand or automatically at a limit; Codex then answered "No saved session found", and the chat stayed unopenable in the newer Ghostex too, since no chat may move to an account kept apart. So the file decides, but only when it can: exactly one account's own history has the conversation and the saved account can't reach any. Nothing here changes a file.
//! SEE-ALSO: apart.rs (`claimed`, `owner`), files.rs.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::{codex_home, files};
use crate::accounts::{claude_resets::ClaudeSlot, conversation_link, model::*};
use crate::agent_transcripts::codex_lookup;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Place {
    /// The saved account reaches the conversation, or it can't be told: nothing to correct.
    Reached,
    /// Only the own history of this account has it.
    OnlyIn(String),
    /// The saved account can't reach it, and the own history of each of these accounts has one.
    Several(Vec<String>),
    /// Its file is nowhere, which the agent says itself when it starts.
    Nowhere,
}

/// `ids` are the accounts kept apart, `data` is Ghostex's data folder.
pub(super) fn of_chat(
    home: &Path,
    data: &Path,
    ids: &BTreeSet<String>,
    registry: &Registry,
    session: &Value,
) -> Place {
    let runtime = &session["runtimeSettings"];
    let (Some(saved), Some(chat)) = (
        runtime["accountId"].as_str(),
        runtime["agentSessionId"]
            .as_str()
            .filter(|id| conversation_link::is_conversation_id(id)),
    ) else {
        return Place::Reached;
    };
    let provider = match runtime["accountProvider"].as_str() {
        Some("claude") => Provider::Claude,
        Some("codex") => Provider::Codex,
        _ => return Place::Reached,
    };
    let others: Vec<&SavedAccount> = registry
        .accounts
        .iter()
        .filter(|a| a.provider == provider && a.id != saved)
        .filter(|a| !a.selector.is_empty() && ids.contains(&a.id))
        .collect();
    if others.is_empty() {
        return Place::Reached;
    }
    let holds = |history: &Path| match provider {
        Provider::Claude => {
            let name = format!("{chat}.jsonl");
            conversation_link::newest_copy(&[history.to_path_buf()], &name).is_some()
        }
        _ => codex_lookup::in_home(chat, history).is_some(),
    };
    let account = registry.accounts.iter().find(|a| a.id == saved);
    // A history that can't be found on disk could hold it as well, so nothing is clear then.
    let Some(reached) = reached_by(home, data, provider, account) else {
        return Place::Reached;
    };
    if reached.iter().any(|history| holds(history)) {
        return Place::Reached;
    }
    let mut having = Vec::new();
    for other in others {
        let Some(history) = own_history(home, data, other) else {
            return Place::Reached;
        };
        if holds(&history) {
            having.push(other.id.clone());
        }
    }
    match having.len() {
        0 => Place::Nowhere,
        1 => Place::OnlyIn(having.remove(0)),
        _ => Place::Several(having),
    }
}

/// The histories a chat on `account` can go on from: the shared one, which an account kept apart
/// is given a chat from too (`bring_conversation`), and its own.
fn reached_by(
    home: &Path,
    data: &Path,
    provider: Provider,
    account: Option<&SavedAccount>,
) -> Option<Vec<PathBuf>> {
    let shared = match provider {
        Provider::Claude => ghostex_paths::agent_homes::claude_default_home(home).join("projects"),
        _ => ghostex_paths::agent_homes::codex_home(home, true),
    };
    let mut histories = vec![shared];
    if let Some(account) = account.filter(|a| !a.selector.is_empty()) {
        histories.push(own_history(home, data, account)?);
    }
    Some(histories)
}

/// Claude's `projects` folder, or the whole Codex home, that `account` runs with.
fn own_history(home: &Path, data: &Path, account: &SavedAccount) -> Option<PathBuf> {
    match account.provider {
        Provider::Claude if account.keep_apart => {
            Some(files::store(data, &account.id).join("projects"))
        }
        Provider::Claude => ClaudeSlot::read(home, &account.selector)
            .ok()
            .map(|slot| PathBuf::from(slot.session_dir()).join("projects")),
        Provider::Codex => codex_home(home, &account.selector).ok(),
        Provider::Grok => None,
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::accounts::{apart, store};
    use crate::domain::DomainRepository;
    use serde_json::json;
    use std::fs;

    const CHAT: &str = "019a0000-0000-7000-8000-000000000001";
    const WORK: &str = "--no-share-history";

    /// A home with three Codex accounts, of which Work (2) and Lab (3) keep their chats apart.
    struct Computer {
        _dir: tempfile::TempDir,
        home: PathBuf,
        paths: crate::paths::GxserverPaths,
    }

    impl Computer {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let home = dir.path().canonicalize().unwrap();
            let computer = Self {
                paths: crate::paths::get_gxserver_paths(Some(home.clone())),
                home,
                _dir: dir,
            };
            let swap = crate::accounts::launch::xswap_root(&computer.home);
            let rows: Vec<Value> = (1..4)
                .map(|n| {
                    let own = computer.codex(n);
                    fs::create_dir_all(&own).unwrap();
                    json!({ "number": n, "home": own, "identity": { "accountId": format!("id-{n}") } })
                })
                .collect();
            fs::write(
                swap.join("accounts.json"),
                json!({ "accounts": rows }).to_string(),
            )
            .unwrap();
            let shared = computer.shared();
            fs::create_dir_all(shared.join("sessions")).unwrap();
            // As Codex Swap links an account that shares.
            std::os::unix::fs::symlink(shared.join("sessions"), computer.codex(1).join("sessions"))
                .unwrap();
            let tool = computer.home.join(".local/bin/xswap");
            fs::create_dir_all(tool.parent().unwrap()).unwrap();
            fs::write(&tool, "#!/bin/sh\n").unwrap();
            use std::os::unix::fs::PermissionsExt as _;
            fs::set_permissions(&tool, fs::Permissions::from_mode(0o755)).unwrap();

            crate::storage::initialize_gxserver_storage(&computer.paths).unwrap();
            let db = computer.db();
            let mut registry = store::read(&db).unwrap();
            registry.accounts = ["Home", "Work", "Lab"]
                .iter()
                .zip(1..)
                .map(|(name, n)| {
                    serde_json::from_value(json!({
                        "id": format!("codex-{n}"), "provider": "codex", "selector": n.to_string(),
                        "identity": format!("id-{n}"), "name": name, "color": "neutral",
                        "eligible": true, "sharedHistory": true,
                    }))
                    .unwrap()
                })
                .collect();
            store::write(&db, &registry).unwrap();
            for id in ["codex-2", "codex-3"] {
                apart::save(&db, id, true).unwrap();
            }
            computer
        }

        fn db(&self) -> crate::storage::GxserverDatabase {
            crate::storage::open_gxserver_database(&self.paths).unwrap()
        }

        fn shared(&self) -> PathBuf {
            ghostex_paths::agent_homes::codex_home(&self.home, true)
        }

        fn codex(&self, n: u32) -> PathBuf {
            crate::accounts::launch::xswap_root(&self.home).join(format!("accounts/{n}-a"))
        }

        /// The chat's file in one Codex home.
        fn write(&self, codex_home: &Path, text: &str) -> PathBuf {
            let file = codex_home.join(format!(
                "sessions/2026/12/30/rollout-2026-12-30T09-00-00-{CHAT}.jsonl"
            ));
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            let head = json!({ "type": "session_meta", "payload": { "id": CHAT } });
            fs::write(&file, format!("{head}\n{text}\n")).unwrap();
            file
        }

        /// The runtime settings a chat stored like this starts with.
        fn starts_with(&self, account: u32, flag: &str) -> Result<Value, String> {
            self.start_on("codex", "xswap", account, flag, "--yolo --share-history")
        }

        fn start_on(
            &self,
            provider: &str,
            helper: &str,
            account: u32,
            flag: &str,
            args: &str,
        ) -> Result<Value, String> {
            let db = self.db();
            let repository = DomainRepository::new(&db, "server");
            let folder = tempfile::tempdir_in(&self.home).unwrap().keep();
            let project = repository
                .create_project(json!({ "name": "P", "path": folder }).as_object().unwrap())
                .unwrap();
            let command = format!("{helper} run '{account}' {flag} -- {args}");
            let session = repository
                .create_session(
                    json!({
                        "agentId": provider, "kind": "agent", "projectId": project["projectId"],
                        "title": "Plan",
                        "runtimeSettings": {
                            "agentName": provider, "accountProvider": provider,
                            "accountId": format!("{provider}-{account}"), "accountName": "Home",
                            "accountSlot": account.to_string(), "agentSessionId": CHAT,
                            "accountBaseCommand": format!("{provider} {args}"),
                            "agentCommand": command, "accountCommand": command,
                        },
                        "launchSettings": { "agentResumePlan": { "command": command } },
                    })
                    .as_object()
                    .unwrap(),
                    false,
                )
                .unwrap();
            let started =
                apart::corrected(&repository, session, &self.home, &self.paths.app_data_dir)
                    .map_err(|error| error.message)?;
            let stored = repository
                .get_session(
                    started["projectId"].as_str().unwrap(),
                    started["sessionId"].as_str().unwrap(),
                )
                .unwrap()
                .unwrap();
            assert_eq!(stored["runtimeSettings"], started["runtimeSettings"]);
            assert_eq!(stored["launchSettings"], started["launchSettings"]);
            Ok(started)
        }
    }

    fn account_and_command(session: &Value) -> (&str, &str) {
        let runtime = &session["runtimeSettings"];
        assert_eq!(runtime["agentCommand"], runtime["accountCommand"]);
        (
            runtime["accountId"].as_str().unwrap(),
            runtime["agentCommand"].as_str().unwrap(),
        )
    }

    /// 15.0.2 moved it to Home, where Codex says "No saved session found".
    #[test]
    fn a_chat_an_older_ghostex_moved_goes_back_to_the_account_that_has_it() {
        let computer = Computer::new();
        let file = computer.write(&computer.codex(2), "work");
        let before = fs::read(&file).unwrap();
        let started = computer.starts_with(1, "--share-history").unwrap();
        let (account, command) = account_and_command(&started);
        assert_eq!(account, "codex-2");
        assert!(
            command.ends_with("run '2' --no-share-history -- --yolo --share-history"),
            "{command}"
        );
        assert!(started["launchSettings"].get("agentResumePlan").is_none());
        assert_eq!(fs::read(&file).unwrap(), before);
        // Moved to another account that keeps its chats apart: the same.
        let started = computer.starts_with(3, WORK).unwrap();
        assert_eq!(account_and_command(&started).0, "codex-2");
        assert!(!computer.codex(3).join("sessions").exists());
    }

    #[test]
    fn a_chat_found_in_two_places_or_in_none_keeps_its_account() {
        // In none: Codex itself says so.
        let computer = Computer::new();
        let started = computer.starts_with(1, "--share-history").unwrap();
        assert_eq!(account_and_command(&started).0, "codex-1");

        // In two others: Ghostex says so, and changes nothing. (A computer of its own each time:
        // a search that found nothing is remembered for a moment.)
        let computer = Computer::new();
        let work = computer.write(&computer.codex(2), "work");
        let lab = computer.write(&computer.codex(3), "lab");
        let refusal = computer.starts_with(1, "--share-history").unwrap_err();
        assert!(refusal.contains("Work, Lab"), "{refusal}");
        assert!(refusal.contains("Nothing was changed"), "{refusal}");
        assert!(fs::read_to_string(work).unwrap().ends_with("work\n"));
        assert!(fs::read_to_string(lab).unwrap().ends_with("lab\n"));

        // One of the two is where its own account finds it.
        let started = computer.starts_with(3, WORK).unwrap();
        assert_eq!(account_and_command(&started).0, "codex-3");

        // In the shared history as well: the account it has opens it there.
        let computer = Computer::new();
        computer.write(&computer.codex(2), "work");
        computer.write(&computer.shared(), "shared");
        let started = computer.starts_with(1, "--share-history").unwrap();
        assert_eq!(account_and_command(&started).0, "codex-1");
    }

    /// Nothing is clear while an account's folder can't be found.
    #[test]
    fn an_unreadable_account_list_moves_no_chat() {
        let computer = Computer::new();
        computer.write(&computer.codex(2), "work");
        let list = crate::accounts::launch::xswap_root(&computer.home).join("accounts.json");
        fs::write(list, "{").unwrap();
        let started = computer.starts_with(1, "--share-history").unwrap();
        assert_eq!(account_and_command(&started).0, "codex-1");
    }

    /// `--share-history` would make Codex Swap share the account's folder again.
    #[test]
    fn a_chat_made_in_an_older_ghostex_starts_with_the_option_of_its_accounts_switch() {
        let computer = Computer::new();
        computer.write(&computer.shared(), "made there");
        let started = computer.starts_with(2, "--share-history").unwrap();
        let (account, command) = account_and_command(&started);
        assert_eq!(account, "codex-2");
        assert!(
            command.ends_with("run '2' --no-share-history -- --yolo --share-history"),
            "{command}"
        );
        assert!(started["launchSettings"].get("agentResumePlan").is_none());

        // The other way round: kept from before the switch was turned off.
        let started = computer.starts_with(1, WORK).unwrap();
        let (account, command) = account_and_command(&started);
        assert_eq!(account, "codex-1");
        assert!(command.contains("run '1' --share-history --"), "{command}");

        // One that fits is left as it is, its plan included.
        let started = computer.starts_with(2, WORK).unwrap();
        assert!(started["launchSettings"].get("agentResumePlan").is_some());
    }

    #[test]
    fn an_older_private_claude_command_is_rewritten_before_launch() {
        let computer = Computer::new();
        let root = crate::accounts::claude_resets::swap_root(&computer.home);
        fs::create_dir_all(&root).unwrap();
        let list = json!({"accounts":{"2":{"email":"work@example.test","organizationUuid":"org"}}});
        fs::write(root.join("sequence.json"), list.to_string()).unwrap();
        let bin = computer.home.join(".local/bin");
        fs::copy(bin.join("xswap"), bin.join("cswap")).unwrap();
        let db = computer.db();
        let mut registry = store::read(&db).unwrap();
        registry.accounts.push(serde_json::from_value(json!({
            "id":"claude-2","provider":"claude","selector":"2","identity":"work@example.test:org",
            "name":"Work","color":"neutral","eligible":true,"sharedHistory":true
        })).unwrap());
        store::write(&db, &registry).unwrap();
        apart::save(&db, "claude-2", true).unwrap();
        drop(db);

        let started = computer
            .start_on("claude", "cswap", 2, WORK, "--model opus")
            .unwrap();
        let (account, command) = account_and_command(&started);
        assert_eq!(account, "claude-2");
        assert!(
            command.ends_with("run '2' --no-share-history --require-session -- --model opus"),
            "{command}"
        );
        assert!(started["launchSettings"].get("agentResumePlan").is_none());
    }

    #[test]
    fn a_claude_chat_is_looked_for_in_the_accounts_own_folder() {
        let dir = tempfile::tempdir().unwrap();
        let (home, data) = (dir.path().join("home"), dir.path().join("data"));
        let account = |id: &str, slot: &str, keep_apart: bool| -> SavedAccount {
            let mut account: SavedAccount = serde_json::from_value(json!({
                "id": id, "provider": "claude", "selector": slot, "identity": id, "name": id,
                "color": "neutral", "eligible": true, "sharedHistory": true,
            }))
            .unwrap();
            account.keep_apart = keep_apart;
            account
        };
        let swap = crate::accounts::claude_resets::swap_root(&home);
        fs::create_dir_all(&swap).unwrap();
        let list =
            json!({ "accounts": { "1": { "email": "a@example.test", "organizationUuid": "o" } } });
        fs::write(swap.join("sequence.json"), list.to_string()).unwrap();
        let registry = Registry {
            accounts: vec![account("home", "1", false), account("work", "2", true)],
            ..Registry::default()
        };
        let ids = BTreeSet::from(["work".to_string()]);
        let chat = json!({ "runtimeSettings": {
            "accountId": "home", "accountProvider": "claude", "agentSessionId": CHAT,
        }});
        let place = || of_chat(&home, &data, &ids, &registry, &chat);
        assert_eq!(place(), Place::Nowhere);
        let own = files::store(&data, "work").join("projects/p");
        fs::create_dir_all(&own).unwrap();
        fs::write(own.join(format!("{CHAT}.jsonl")), "work\n").unwrap();
        assert_eq!(place(), Place::OnlyIn("work".to_string()));
        // The older Ghostex gave it a second name in the shared history: Home opens it.
        let shared = ghostex_paths::agent_homes::claude_default_home(&home).join("projects/p");
        fs::create_dir_all(&shared).unwrap();
        fs::hard_link(
            own.join(format!("{CHAT}.jsonl")),
            shared.join(format!("{CHAT}.jsonl")),
        )
        .unwrap();
        assert_eq!(place(), Place::Reached);
    }
}
