//! Who made a piece of work: the providers a review by "another provider than the work" skips
//! (CDXC:Coordinators 2027-01-02 DECISION in kinds.rs). Read from the threads that did it: those of
//! the work item, or the ones the coordinator names.

use serde_json::Value;

use super::kinds::maker;
use super::records::SessionKey;
use super::setup_lineup::{find_agent, tokens, Agent};
use super::thread_models::THREAD_MODELS_KEY;
use crate::domain::{DomainRepository, DomainStateError};

type Result<T> = std::result::Result<T, DomainStateError>;

/// The `threadModels` member of a thread that checks work: the providers it was kept away from.
pub const NOT_BY: &str = "notBy";

#[derive(Debug, Default, PartialEq)]
pub(super) struct Makers {
    pub names: Vec<String>,
    /// Threads on other computers, which only the caller can ask.
    pub elsewhere: Vec<String>,
}

impl Makers {
    fn add(&mut self, name: String) {
        if !name.is_empty() && !self.names.contains(&name) {
            self.names.push(name);
        }
    }
}

/// `reviews` names the work: thread refs, `W12` or a provider, separated by commas. Without it, it
/// is the threads of `item`.
pub(super) fn makers(
    repository: &DomainRepository<'_>,
    agents: &[Agent],
    coordinator: &SessionKey,
    item: &str,
    reviews: &str,
) -> Result<Makers> {
    let mut found = Makers::default();
    let named = |text: &str| -> Vec<String> {
        text.split(',')
            .map(|part| part.trim().to_string())
            .filter(|part| !part.is_empty())
            .collect()
    };
    let words = if reviews.trim().is_empty() {
        named(item)
    } else {
        named(reviews)
    };
    for word in words {
        if super::work::item_number_of(&word).is_some() {
            add_item(&mut found, repository, agents, coordinator, &word)?;
            continue;
        }
        let parts: Vec<&str> = word.split(':').collect();
        let key = match parts.as_slice() {
            [server, _, _] if *server != repository.server_id => {
                found.elsewhere.push(word.clone());
                continue;
            }
            [_, project, session] | [project, session] => {
                (project.to_string(), session.to_string())
            }
            _ => (coordinator.0.clone(), word.clone()),
        };
        if let Some(session) = repository.get_session(&key.0, &key.1)? {
            found.add(maker_of(agents, &session));
            continue;
        }
        // "claude", "Codex" or a model.
        let agent = find_agent(agents, &word);
        let name = maker(agent.map_or("", |agent| agent.family.as_str()), &word);
        if name.is_empty() || tokens(&name).is_empty() {
            return Err(DomainStateError::bad_request(format!(
                "\"{word}\" is no thread, work item or provider. Use --reviews <thread ref|W12|claude>."
            )));
        }
        found.add(name);
    }
    Ok(found)
}

fn add_item(
    found: &mut Makers,
    repository: &DomainRepository<'_>,
    agents: &[Agent],
    coordinator: &SessionKey,
    word: &str,
) -> Result<()> {
    let number = super::work::item_number_of(word);
    let items = super::work::list_work_items(repository.connection(), coordinator)?;
    let Some(item) = items.into_iter().find(|item| Some(item.number) == number) else {
        return Ok(());
    };
    for thread in &item.threads {
        if !thread.server_id.is_empty() && thread.server_id != repository.server_id {
            found.elsewhere.push(crate::ids::create_global_session_ref(
                &thread.server_id,
                &thread.project_id,
                &thread.session_id,
            ));
            continue;
        }
        let session = repository.get_session(&thread.project_id, &thread.session_id)?;
        // One that only checked it did none of the work.
        let Some(session) = session.filter(|session| !checked_only(session)) else {
            continue;
        };
        found.add(maker_of(agents, &session));
    }
    Ok(())
}

/// Whether a thread was itself started on another provider than the work.
pub(crate) fn checked_only(session: &Value) -> bool {
    session["runtimeSettings"][THREAD_MODELS_KEY][NOT_BY].is_array()
}

fn maker_of(agents: &[Agent], session: &Value) -> String {
    let agent_id = session["agentId"].as_str().unwrap_or_default();
    let agent = find_agent(agents, agent_id);
    let family = agent.map_or(agent_id, |agent| agent.family.as_str());
    let settings = &session["runtimeSettings"];
    let model = settings["agentModel"]
        .as_str()
        .filter(|model| !model.trim().is_empty())
        .or_else(|| {
            settings[THREAD_MODELS_KEY]["now"]["model"]
                .as_str()
                .filter(|model| !model.is_empty())
        })
        .or_else(|| {
            agent
                .and_then(Agent::main_model)
                .map(|model| model.value.as_str())
        })
        .unwrap_or_default();
    maker(family, model)
}
