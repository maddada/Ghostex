//! What a new lane could take along, while its name is typed: the projects and chats of the picked
//! Space that share its words.

use serde::{Deserialize, Serialize};

use super::list::{FlowChat, FlowLane, FlowList};
use super::sidebar::FlowScope;

/// Words too common to say what a lane is about.
const FILLER: [&str; 14] = [
    "and", "for", "the", "with", "from", "into", "that", "this", "our", "new", "chat", "lane",
    "project", "work",
];

/// The shortest word that finds anything.
const SHORTEST: usize = 3;

/// A project or a chat a new lane could take along.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FlowOffer {
    pub title: String,
    #[serde(flatten)]
    pub of: FlowOfferOf,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum FlowOfferOf {
    Project {
        key: String,
        chats: usize,
    },
    Chat {
        id: String,
        /// The name of the lane it is in now; `None` in Ungrouped.
        lane: Option<String>,
    },
}

impl FlowOffer {
    /// What a tick is kept under while the list changes.
    pub fn id(&self) -> &str {
        match &self.of {
            FlowOfferOf::Project { key, .. } => key,
            FlowOfferOf::Chat { id, .. } => id,
        }
    }
}

/// The best fits for a lane called `name`, at most `most`: projects first, then the chats used
/// last. Only what fits it as well as the best one does, so "web shop" doesn't bring everything
/// about the web once something is about the shop. What the user has already grouped stays where
/// it is.
pub fn flow_offers(list: &FlowList, scope: &FlowScope, name: &str, most: usize) -> Vec<FlowOffer> {
    let wanted = flow_words(name);
    if wanted.is_empty() {
        return Vec::new();
    }
    let fit = |title: &str| flow_words_fit(&wanted, title);
    // (fit, project, last used, offer)
    let mut found: Vec<(usize, bool, i64, FlowOffer)> = Vec::new();
    let ungrouped = list.recent.iter().chain(&list.more);
    let mut chats: Vec<(Option<&FlowLane>, &FlowChat)> =
        ungrouped.map(|chat| (None, chat)).collect();
    for lane in scope.all(list) {
        let [project] = lane.projects.as_slice() else {
            continue;
        };
        if lane.made {
            continue;
        }
        let fits = fit(&lane.name).max(fit(&project.label));
        if fits == 0 {
            chats.extend(lane.chats.iter().map(|chat| (Some(lane), chat)));
            continue;
        }
        let of = FlowOfferOf::Project {
            key: project.key.clone(),
            chats: lane.chat_count(),
        };
        let title = lane.name.clone();
        found.push((fits, true, lane.last_used_ms, FlowOffer { title, of }));
    }
    for (lane, chat) in chats {
        let fits = fit(&chat.title);
        if fits > 0 {
            let of = FlowOfferOf::Chat {
                id: chat.id.clone(),
                lane: lane.map(|lane| lane.name.clone()),
            };
            let title = chat.title.clone();
            found.push((fits, false, chat.last_used_ms, FlowOffer { title, of }));
        }
    }
    let best = found.iter().map(|(fits, ..)| *fits).max().unwrap_or(0);
    found.retain(|(fits, ..)| *fits == best);
    found.sort_by_key(|(_, project, last_used_ms, _)| std::cmp::Reverse((*project, *last_used_ms)));
    found.truncate(most);
    found.into_iter().map(|(.., offer)| offer).collect()
}

/// The words of `text` that say what it is about.
pub fn flow_words(text: &str) -> Vec<String> {
    words(text)
        .filter(|word| word.chars().count() >= SHORTEST && !FILLER.contains(&word.as_str()))
        .collect()
}

/// How many of `wanted` the title has.
pub fn flow_words_fit(wanted: &[String], title: &str) -> usize {
    let title: Vec<String> = words(title).collect();
    wanted
        .iter()
        .filter(|word| title.iter().any(|known| same_word(word, known)))
        .count()
}

fn words(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split(|letter: char| !letter.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
}

/// `known` starts with what was typed, or the two are forms of one word ("licensing", "license").
fn same_word(typed: &str, known: &str) -> bool {
    if known.starts_with(typed) {
        return true;
    }
    let shared = typed
        .chars()
        .zip(known.chars())
        .take_while(|(left, right)| left == right)
        .count();
    let longer = typed.chars().count().max(known.chars().count());
    shared >= 5 && shared * 3 >= longer * 2
}
