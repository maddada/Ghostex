//! The questions the agent asked and where they sit: every ```questions form, every one-click
//! question written with answer links (`inline_answers.rs`, a one-question form), and every question
//! page card (`ghostex show` of a page with `<gx-questions>`, whose block carries `"questions"`),
//! oldest first, with the tags they ask, whether their answers came back, and whether a later
//! question made them obsolete. Also the Q-tag links in the agent's replies.
//!
//! An asked question is unanswered while the transcript carries no answers for it and nothing
//! later made it obsolete: a form or page that asks every one of its tags again (it supersedes
//! the earlier one), or a ```questions block whose `"withdraw"` names them. A question without
//! tags can only be answered, since nothing can name it.
//!
//! CDXC:SessionChat 2026-10-14 DECISION:
//! User (Q81 = C, Q82): a "Previous question" pill beside Scroll to bottom steps through the unanswered question forms and question pages, and Q-tags (Q80, Q81…) in the agent's messages are links to the form or page that asked that tag (the latest one, answered or not). Questions the agent marks obsolete drop off the count: a later form or page asking the same tags supersedes the earlier one, and a later ```questions block can withdraw tags with `"withdraw": ["Q40"]`.
//!
//! CDXC:SessionChat 2026-10-14 SEE-ALSO:
//! questions/open_questions/ steps the pill and lands the jumps (the document's `openQuestions`); apps/desktop/src/app/native_chat/open_questions.rs and apps/mobile/app/src/chat/native/transcript/OpenQuestions.tsx draw the pill and the highlight; server/src/ghostex_cli/show.rs writes a page block's `"questions"`; server/src/ghostex_cli/visual_guide.md teaches tags and `withdraw`. Change them together.

use crate::state::ChatRow;
use std::collections::{HashMap, HashSet};

use ghostex_gx_protocol::{ChatMessage, ChatRole};
use serde_json::Value;

use crate::transcript::jsstr::{js_trim, split_lf};
use crate::transcript::native_markdown::{fence_close, fence_open};
use crate::transcript::prose::prose_markdown;
use crate::transcript::question_forms::{finished_fences, is_questions_language, parse_form};

/// The href a Q-tag link carries; the chat jumps to the question instead of opening anything.
/// The tag follows it, then `;` and its [`TagState`] (`#gx-question=Q80;open`).
pub const QUESTION_LINK_PREFIX: &str = "#gx-question=";

/// What became of the question a Q-tag names, which the renderers draw the tag's pill from.
///
/// CDXC:SessionChat 2026-10-15 DECISION:
/// User: "i want them to show different pill color when not answered and greenish one when answered so i dont keep clicking on them thinking they need answering and finding i already replied", then picked option B, outline tags (docs/2026-10-15/chat-visual-options/question-tags.html, Q137): a Q-tag in an agent's reply is an outlined pill, amber with a ? while its question waits for an answer, green with a check once answered, grey and struck through once withdrawn. Then: "the colors of the ? here and the "Previous question" color should be calmer please", so the tones are muted, and the "Previous question" ? pill is neutral like Threads (chat_pills.rs), superseding its amber outline. The state is the latest form or page that asked the tag, as the link's jump is; answers that are sending or queued count as answered, as the pill counts them.
/// SEE-ALSO: packages/gx-chat-core/visual/question-tags.json (the colours), apps/desktop/src/app/native_chat/open_questions.rs and markdown_links.rs, apps/mobile/app/src/chat/native/transcript/markdown/Markdown.tsx and OpenQuestions.tsx, gpui-component's `InlineLinkFrame`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TagState {
    Open,
    Answered,
    Withdrawn,
    /// Answered with Skip (`"skipped"`): drawn in the withdrawn grey, without the strike-through.
    Skipped,
}

impl TagState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Answered => "answered",
            Self::Withdrawn => "withdrawn",
            Self::Skipped => "skipped",
        }
    }

    pub fn parse(word: &str) -> Option<Self> {
        match word {
            "open" => Some(Self::Open),
            "answered" => Some(Self::Answered),
            "withdrawn" => Some(Self::Withdrawn),
            "skipped" => Some(Self::Skipped),
            _ => None,
        }
    }
}

/// A tag a reply's words can link to, uppercased, with the state of its question.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuestionTag {
    pub tag: String,
    pub state: TagState,
}

/// What asked a question.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AskerKind {
    /// A ```questions block, drawn as a form.
    Form,
    /// A question page's card.
    Page,
}

/// One form or question page, as the transcript holds it.
#[derive(Clone, Debug, PartialEq)]
pub struct Asker {
    /// The form's id or the page's id: the key `questionForms` and `answeredPages` use.
    pub id: String,
    pub kind: AskerKind,
    /// The reply that holds it.
    pub message_id: String,
    pub tags: Vec<String>,
    /// The transcript carries its answers, or the session's resource index records them when the
    /// loaded rows do not (`questions::resource_index::settle_loaded`).
    pub answered: bool,
    /// A later form or page asks all of its tags again, or a later block withdrew them (also when
    /// only the resource index holds that later block).
    pub obsolete: bool,
    /// Its tags a later ```questions block withdrew.
    pub withdrawn: Vec<String>,
    /// A form's tags with the answer key each one's question answers under (a page's are not known
    /// to the chat).
    pub keys: Vec<(String, String)>,
    /// Its tags whose answers came back as Skip (`mark_skipped`).
    pub skipped: Vec<String>,
    /// Its tags a later form or page asks again or a later block withdrew: those questions wait on
    /// the reader there, or nowhere, not here.
    pub superseded: Vec<String>,
    /// Asked before this session was forked from another (`mark_inherited`): it waits in the
    /// parent, not here.
    pub inherited: bool,
    /// Its tags the reader answered in their own words after it was asked ("Q12: yes",
    /// [`tags_answered_in_words`]), or answered on another form or page that asks the same tag
    /// ([`share_answers`]); once every tag it still asks here is among them, it is answered.
    pub said: Vec<String>,
    /// What the questions list (`questions/open_questions/`) calls it: a page's title, or a
    /// form's first question (its title is often just "Open questions").
    pub title: String,
    /// When the reply that holds it arrived (epoch ms), if the transcript says.
    pub at: Option<i64>,
    /// A page that asks nothing but waits until the reader marks it seen (its block's
    /// `"awaitsSeen": true`, CDXC:SessionChat 2026-11-11 DECISION in
    /// server/src/visual_pages/publish.rs). It has no tags, counts as one thing waiting, and is
    /// answered once the page's answers (`{"seen": true, …}`) come back.
    pub seen_only: bool,
    /// A page's `"source"` (server/src/ghostex_cli/show.rs `source_key`): which file it was
    /// published from. `None` for a form and for page blocks printed before 2026-11-16.
    pub source: Option<String>,
    /// A later page from the same file replaced it ([`settle_askers`]): it no longer waits, and its
    /// card reads Replaced ([`withdrawn_pages`]).
    pub replaced: bool,
    /// Each tag with what it asks ([`question_print`]): the question's words up to its first `?`
    /// and its choices, so the same question asked again under its tag is told from a new question
    /// that reuses the tag ([`share_answers`]). Empty for a page, whose questions the chat does not
    /// know.
    pub prints: Vec<(String, String)>,
    /// Each tag with how many answers to it the transcript holds before this was asked
    /// ([`settle_askers`]): two askers of a tag with no answer between them ask it in one round.
    pub rounds: Vec<(String, usize)>,
    /// Names of outside visitors who answered this shared Live page (`source="shared-link"`),
    /// in order of arrival. Does not mark the page answered for the user so they can still
    /// review and answer/override.
    pub outside_answerers: Vec<String>,
    /// Latest timestamp (epoch ms) when an outside visitor answered this shared Live page.
    pub outside_answered_at: Option<i64>,
}

impl Asker {
    /// Whether the chat draws what asks, so "Show in chat" has somewhere to go. A thread's page
    /// that waits stands only in the Inbox.
    pub fn in_chat(&self) -> bool {
        !self.message_id.is_empty()
            && !crate::transcript::published_pages::waits_in_the_inbox(&self.message_id)
    }

    /// How many of its questions still wait on the reader here while it is unanswered: a form's
    /// questions (given `form`, the form it is) and a page's tags, less those superseded, at least
    /// one. A form without its parsed questions counts its tags.
    ///
    /// CDXC:SessionStatus 2026-10-22 WHY:
    /// Agents ask the questions still open again in a new "Open questions" form that leaves out the ones settled meanwhile (Q24 to Q29, then Q24 and Q26 to Q33, then Q26 to Q33). Counting every question of each earlier form, because one of its tags was never asked again, showed `answer requested (24)` on a session where 7 questions were left unanswered, the rest answered in the later forms. Each tag counts once, where it was asked last, as the 2026-10-14 decision on superseding reads.
    pub fn waiting(&self, form: Option<&crate::transcript::question_forms::QuestionForm>) -> usize {
        // A tag answered in words waits no more than one asked again elsewhere.
        let superseded = |tag: &str| {
            self.superseded
                .iter()
                .chain(self.said.iter())
                .any(|known| same_tag(known, tag))
        };
        let waiting = match (self.kind, form) {
            (AskerKind::Form, Some(form)) => form
                .questions
                .iter()
                .filter(|question| question.tag.is_empty() || !superseded(&question.tag))
                .count(),
            _ => self.tags.iter().filter(|tag| !superseded(tag)).count(),
        };
        waiting.max(1)
    }

    /// The tags it still asks here, in its order: not asked again or withdrawn later, not answered
    /// in the reader's own words, not skipped. A dock row's Reply and Mention name them.
    pub fn waiting_tags(&self) -> Vec<String> {
        let gone = |tag: &str| {
            self.superseded
                .iter()
                .chain(self.said.iter())
                .chain(self.withdrawn.iter())
                .chain(self.skipped.iter())
                .any(|known| same_tag(known, tag))
        };
        self.tags.iter().filter(|tag| !gone(tag)).cloned().collect()
    }

    /// Every tag it still asks here (not asked again or withdrawn later) was answered in the
    /// reader's own words or on another copy of it ([`share_answers`]), and it asks at least one.
    pub fn answered_in_words(&self) -> bool {
        let mut asked = self
            .tags
            .iter()
            .filter(|tag| !self.superseded.iter().any(|known| same_tag(known, tag)))
            .peekable();
        asked.peek().is_some()
            && asked.all(|tag| self.said.iter().any(|known| same_tag(known, tag)))
    }

    /// How many answers to `tag` came before this was asked.
    fn round(&self, tag: &str) -> usize {
        self.rounds
            .iter()
            .find(|(known, _)| same_tag(known, tag))
            .map_or(0, |(_, round)| *round)
    }

    /// What it asks under `tag`, empty when the chat does not know.
    fn print(&self, tag: &str) -> &str {
        self.prints
            .iter()
            .find(|(known, _)| same_tag(known, tag))
            .map_or("", |(_, print)| print.as_str())
    }
}

/// Whether `a` and `b` ask `tag` as one question, so an answer on either answers both: no answer
/// to the tag came between them, or they ask the same question in the same words and choices.
///
/// CDXC:SessionChat 2026-11-12 WHY:
/// Issue #579: after a context compaction a coordinator reused tags it had already asked and the user had answered (Q49, Q51 to Q55) for new questions. Every new form and one-click question drew as answered with "Sent · Change", the user saw nothing to answer, a click sent nothing (it went to the old copy as a change), and the coordinator waited for answers that never came. A tag's answer now reaches only the copies asked before it arrived, and a copy asked after it only when it asks the same question (the 2026-11-07 decision on [`share_answers`], Q1652: same words up to its `?`, same choices). A tag reused for a different question after its answer is a new, open question; old answered questions stay answered.
/// CDXC:SessionChat 2026-11-12 DECISION:
/// User (Q2632, asked again): "Exact copies only (as first built)". A question asked after its tag's answer counts as the same question only when its words up to the `?` and its choices match the answered one; a reworded copy is a new, open question. The alternative, "Treat reworded copies as the same question" (matching on shared words and the same choices), was declined because a wrong guess hides a new question as answered, which is issue #579 again.
pub fn asks_alike(a: &Asker, b: &Asker, tag: &str) -> bool {
    if a.round(tag) == b.round(tag) {
        return true;
    }
    let print = a.print(tag);
    !print.is_empty() && print == b.print(tag)
}

/// What one question asks, for [`asks_alike`]: its words up to the first `?` (without the tag
/// written in front, lowercased, letters and digits only) and its choices' values, sorted.
pub fn question_print<'a>(
    tag: &str,
    title: &str,
    choices: impl IntoIterator<Item = &'a str>,
) -> String {
    let mut words = title.trim();
    if words
        .get(..tag.len())
        .is_some_and(|start| start.eq_ignore_ascii_case(tag))
    {
        words = words[tag.len()..]
            .trim_start_matches(|c: char| c == ':' || c == '-' || c.is_whitespace());
    }
    let words = words.split('?').next().unwrap_or_default();
    let words: String = words
        .chars()
        .map(|c| {
            if c.is_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                ' '
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let mut choices: Vec<String> = choices
        .into_iter()
        .map(|choice| choice.trim().to_lowercase())
        .collect();
    choices.sort();
    format!("{words}\u{1f}{}", choices.join("\u{1f}"))
}

/// One thing a message says about the questions: a reply's form or page asking, a reply's
/// withdrawal, or the reader answering tags in their own words.
#[derive(Clone, Debug, PartialEq)]
pub enum Found {
    Asker(Asker),
    Withdraw(Vec<String>),
    /// The tags a reader's message answers in words (`tags_answered_in_words`).
    Said(Vec<String>),
    /// A form's or page's answers envelope, where it arrived: the id it answers and the keys it
    /// gives an answer under (not skipped). [`settle_askers`] reads the tags it answers off the
    /// asker with that id, so an answer settles the copies of its tags asked before it.
    Answers(String, Vec<String>),
    /// Outside answers submitted on a shared Live page: tracks who answered and when for the
    /// Inbox ping `"Answered by <name>"` without settling the page for the user.
    OutsideAnswers {
        page_id: String,
        by: String,
        at: Option<i64>,
    },
}

fn same_tag(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// Every form and question page the agent's replies hold, oldest first, once each.
/// `answered` lists the ids whose answers the transcript carries (`page_answers.rs`).
pub fn askers(messages: &[ChatRow], answered: &[String]) -> Vec<Asker> {
    settle_askers(
        &asker_entries(crate::state::messages_of(messages), &[]),
        answered,
    )
}

/// What the replies in `messages` ask and withdraw, and what the reader's messages answer in words,
/// in order: the reading half of [`askers`]. `prior` is what the messages before these already
/// held, so a form or page they asked first is not counted again here.
pub fn asker_entries<'a>(
    messages: impl IntoIterator<Item = &'a ChatMessage>,
    prior: &[Found],
) -> Vec<Found> {
    let mut found: Vec<Found> = Vec::new();
    for message in messages {
        if message.role == ChatRole::User {
            if crate::transcript::page_answers::is_unsent_or_failed(message) {
                continue;
            }
            let text = prose_markdown(&message.blocks);
            let (envelopes, _) = crate::transcript::page_answers::split_all_page_answers(&text);
            let said = said_in(message);
            if !said.is_empty() {
                found.push(Found::Said(said));
            }
            for answers in envelopes {
                if answers.outside {
                    found.push(Found::OutsideAnswers {
                        page_id: answers.page_id,
                        by: answers.by.unwrap_or_else(|| "Visitor".to_string()),
                        at: message.timestamp,
                    });
                } else {
                    found.push(Found::Answers(
                        answers.page_id,
                        keys_answered_in_envelope(&answers.answers),
                    ));
                }
            }
            continue;
        }
        if message.role != ChatRole::Assistant {
            continue;
        }
        let markdown = prose_markdown(&message.blocks);
        // One-click answers in the reply's prose ask as one-question forms (`inline_answers.rs`).
        for question in crate::transcript::inline_answers::inline_questions(&markdown) {
            let form = question.form();
            let seen = prior
                .iter()
                .chain(found.iter())
                .any(|known| matches!(known, Found::Asker(known) if known.id == form.id));
            if seen {
                continue;
            }
            found.push(Found::Asker(Asker {
                id: form.id,
                kind: AskerKind::Form,
                message_id: message.id.clone(),
                tags: vec![question.tag.clone()],
                answered: false,
                obsolete: false,
                withdrawn: Vec::new(),
                keys: vec![(question.tag.clone(), question.tag.clone())],
                skipped: Vec::new(),
                superseded: Vec::new(),
                inherited: false,
                seen_only: false,
                source: None,
                replaced: false,
                said: Vec::new(),
                title: question.question.clone(),
                at: message.timestamp,
                prints: vec![(
                    question.tag.clone(),
                    question_print(
                        &question.tag,
                        &question.question,
                        question.choices.iter().map(|choice| choice.value.as_str()),
                    ),
                )],
                rounds: Vec::new(),
                outside_answerers: Vec::new(),
                outside_answered_at: None,
            }));
        }
        if !markdown.contains("```") && !markdown.contains("~~~") {
            continue;
        }
        for (language, body) in finished_fences(&markdown) {
            let asker = if is_questions_language(&language) {
                let form = parse_form(&body);
                if !form.error.is_empty() {
                    continue;
                }
                // A block's withdrawals apply to what came before it, not to its own questions.
                if !form.withdraw.is_empty() {
                    found.push(Found::Withdraw(form.withdraw.clone()));
                }
                if form.questions.is_empty() {
                    continue;
                }
                let mut tags: Vec<String> = Vec::new();
                for tag in form.questions.iter().map(|question| question.tag.as_str()) {
                    if !tag.is_empty() && !tags.iter().any(|known| same_tag(known, tag)) {
                        tags.push(tag.to_string());
                    }
                }
                let keys = form
                    .questions
                    .iter()
                    .filter(|question| !question.tag.is_empty())
                    .map(|question| (question.tag.clone(), question.key.clone()))
                    .collect();
                let title = form
                    .questions
                    .iter()
                    .map(|question| question.title.trim())
                    .find(|title| !title.is_empty())
                    .unwrap_or(form.title.trim())
                    .to_string();
                let mut prints: Vec<(String, String)> = Vec::new();
                for question in form
                    .questions
                    .iter()
                    .filter(|question| !question.tag.is_empty())
                {
                    if !prints
                        .iter()
                        .any(|(known, _)| same_tag(known, &question.tag))
                    {
                        prints.push((
                            question.tag.clone(),
                            question_print(
                                &question.tag,
                                &question.title,
                                question.choices.iter().map(|choice| choice.value.as_str()),
                            ),
                        ));
                    }
                }
                Asker {
                    id: form.id,
                    kind: AskerKind::Form,
                    message_id: message.id.clone(),
                    tags,
                    answered: false,
                    obsolete: false,
                    withdrawn: Vec::new(),
                    keys,
                    skipped: Vec::new(),
                    superseded: Vec::new(),
                    inherited: false,
                    seen_only: false,
                    source: None,
                    replaced: false,
                    said: Vec::new(),
                    title,
                    at: message.timestamp,
                    prints,
                    rounds: Vec::new(),
                    outside_answerers: Vec::new(),
                    outside_answered_at: None,
                }
            } else if ghostex_gx_visual::is_visual_language(&language) {
                let Some(page) = ghostex_gx_visual::page_reference(&body) else {
                    continue;
                };
                // A page that asks nothing waits only when its block says it waits to be seen.
                let seen_only = page.questions.is_none() && page.awaits_seen;
                let (Some(id), Some(tags)) = (
                    page.page_id(),
                    page.questions.clone().or_else(|| seen_only.then(Vec::new)),
                ) else {
                    continue;
                };
                Asker {
                    id: id.to_string(),
                    kind: AskerKind::Page,
                    message_id: crate::transcript::published_pages::drawn_row_id(&message.id),
                    tags,
                    answered: false,
                    obsolete: false,
                    withdrawn: Vec::new(),
                    keys: Vec::new(),
                    skipped: Vec::new(),
                    superseded: Vec::new(),
                    inherited: false,
                    seen_only,
                    source: page.source.clone(),
                    replaced: false,
                    said: Vec::new(),
                    title: page.title.trim().to_string(),
                    at: message.timestamp,
                    prints: Vec::new(),
                    rounds: Vec::new(),
                    outside_answerers: Vec::new(),
                    outside_answered_at: None,
                }
            } else {
                continue;
            };
            let seen = prior
                .iter()
                .chain(found.iter())
                .any(|known| matches!(known, Found::Asker(known) if known.id == asker.id));
            if !seen {
                found.push(Found::Asker(asker));
            }
        }
    }
    found
}

/// The tags a user message answers in the reader's own words, or by name in a form's or page's
/// answers envelope (which also answers by id, [`tags_answered_in_envelope`]): none for a thread's
/// report or another agent's message, or a system envelope.
///
/// CDXC:SessionChat 2026-11-05 DECISION:
/// User (Q1285, "Yes, typed answers count"): a question answered in plain words ("Q12: yes") is
/// answered everywhere, the ? pill's count, the coordinator board's Needs you, the sidebar's
/// question dot and the Q-tag pills, by the same rules the board's items use: written after the
/// question was asked, not a quoted line, not a thread's report. Supersedes, in part, the
/// SessionStatus 2026-10-20 rule (server/src/session_chat_open_questions/) that only a form's,
/// a page's or queued answers, a withdrawal or the same tags asked again clear a question.
///
/// CDXC:SessionStatus 2026-12-31 WHY:
/// A page with two open questions left the user's Inbox as answered, twice, and nobody had answered: its thread's report listed them ("- Q12: Which colour? I recommend blue."), and gxserver had put its `<ghostex-system>` note under the report, so the text no longer ended in the sender block that marks another agent's message. Whose message it is, and what it answers, is read without Ghostex's notes.
pub fn said_in(message: &ChatMessage) -> Vec<String> {
    if crate::transcript::page_answers::is_unsent_or_failed(message) {
        return Vec::new();
    }
    let sent = prose_markdown(&message.blocks);
    let text = crate::session::appended_notes::without_added_notes(&sent);
    let from_agent = crate::transcript::turns::is_agent_conversation(message);
    let (envelopes, around) = crate::transcript::page_answers::split_all_page_answers(&text);
    if !envelopes.is_empty() {
        let all = envelopes.len();
        let user_envelopes: Vec<_> = envelopes
            .into_iter()
            .filter(|answers| !answers.outside)
            .collect();
        let mut tags = tags_answered_in_envelopes(&user_envelopes);
        // Answers collected in the chat box go with a card's in one message, as pills under it
        // (`questions/box_answers.rs`). Not when another agent passes such a message on.
        if user_envelopes.len() == all && !from_agent {
            tags.extend(crate::questions::answer_pills::answered_tags(&around));
            tags.sort();
            tags.dedup();
        }
        return tags;
    }
    if from_agent
        || sent.trim_start().starts_with('<')
        || !text.bytes().any(|byte| byte.is_ascii_digit())
    {
        return Vec::new();
    }
    tags_answered_in_words(&text)
}

fn tags_answered_in_envelopes(
    envelopes: &[crate::transcript::page_answers::PageAnswers],
) -> Vec<String> {
    let mut tags: Vec<String> = envelopes
        .iter()
        .flat_map(|answers| tags_answered_in_envelope(&answers.answers))
        .collect();
    tags.sort();
    tags.dedup();
    tags
}

/// The tags a form's or page's answers envelope answers by name: its keys shaped like a tag
/// ("Q1277"), uppercased, sorted and once each, leaving out a key answered with Skip or nothing
/// (those keep their skipped or open state from the asker the envelope's id names).
///
/// CDXC:SessionStatus 2026-11-08 WHY:
/// The coordinator's sidebar row and the floating button's list showed the pink asking dot with no ? pill in its chat. Its open question was Q1277, a one-click question asked on 2026-11-05 and answered then; 804a8118c (2026-11-07) moved a one-click question's asking line from the sub-bullet holding its links to the tagged bullet above, which changed the question's id, so the answer's envelope (sent under the old id) no longer matched and gxserver's sweep, which reads the whole transcript, counted it open again. The chat's pill missed it only because the reply was older than the rows it had loaded. An envelope's keys name the tags it answers, so they answer those tags as typed words do ([`Found::Said`]) whatever id the asker gets now.
/// SEE-ALSO: transcript/inline_answers.rs (`asking_line`, `form_body`), server/src/session_chat_open_questions/chat_ledger.rs (`Ledger::observe`, `SAVED_LEDGER_FORMAT`).
fn tags_answered_in_envelope(answers: &Value) -> Vec<String> {
    use crate::transcript::question_forms::SKIPPED;
    let Some(values) = answers.as_object() else {
        return Vec::new();
    };
    let mut tags: Vec<String> = values
        .iter()
        .filter(|(_, value)| !value.is_null() && value.as_str() != Some(SKIPPED))
        .filter(|(key, _)| is_tag(key))
        .map(|(key, _)| key.to_ascii_uppercase())
        .collect();
    tags.sort();
    tags.dedup();
    tags
}

/// The keys an answers envelope gives an answer under: every key whose value is not empty or a
/// Skip ([`Found::Answers`]). A body that is not an object answers as a whole, under no key.
fn keys_answered_in_envelope(answers: &Value) -> Vec<String> {
    use crate::transcript::question_forms::SKIPPED;
    answers.as_object().map_or_else(Vec::new, |values| {
        values
            .iter()
            .filter(|(_, value)| !value.is_null() && value.as_str() != Some(SKIPPED))
            .map(|(key, _)| key.clone())
            .collect()
    })
}

/// The tags an answers envelope answers on `asker`, the form or page its id names: a form's tags
/// whose question it answers, a page's tags unless every answer it sent is a Skip.
fn tags_answered_on(asker: &Asker, answered_keys: &[String]) -> Vec<String> {
    match asker.kind {
        AskerKind::Form => asker
            .keys
            .iter()
            .filter(|(_, key)| answered_keys.contains(key))
            .map(|(tag, _)| tag.clone())
            .collect(),
        AskerKind::Page if answered_keys.is_empty() => Vec::new(),
        AskerKind::Page => asker.tags.clone(),
    }
}

/// `word` is a whole tag: up to eight letters, an optional `-`, then up to six digits ("Q12",
/// "OQ-3"), as [`answered_tag`] reads one.
fn is_tag(word: &str) -> bool {
    let letters = word.bytes().take_while(u8::is_ascii_alphabetic).count();
    let rest = word[letters..]
        .strip_prefix('-')
        .unwrap_or(&word[letters..]);
    (1..=8).contains(&letters)
        && (1..=6).contains(&rest.len())
        && rest.bytes().all(|byte| byte.is_ascii_digit())
}

/// Whether an agent's reply asks the reader something: it holds a ```questions form or a question
/// page's card. A finished turn keeps such a reply in view (`transcript/turns.rs`
/// `partition_completed_work`), and gxserver never defers it into a collapsed turn's work
/// (server/src/session_chat_history.rs), so the ? pill, a Q-tag link and Resources reach its card.
///
/// CDXC:SessionChat 2026-11-02 WHY:
/// The ? pill counted a question its click could not show: an agent that asks in a form and then keeps working (tool calls, then a last "done") ended its turn with the form among the folded work, so gxserver left it out of history pages and the snapshot until the fold opened, and the chat drew it inside the closed "Previous turn". The pill's jump and "Go to chat" then landed on a fold or on nothing. Such a reply now stays like an AskUserQuestion call and an image do.
/// SEE-ALSO: server/src/session_chat_history.rs (`Turn::push`), transcript/turns.rs (`partition_completed_work`).
pub fn asks_questions(message: &ChatMessage) -> bool {
    message.role == ChatRole::Assistant
        && asker_entries(std::slice::from_ref(message), &[])
            .iter()
            .any(|found| matches!(found, Found::Asker(_)))
}

/// The askers `found` holds, each marked answered, superseded, obsolete and withdrawn by what came
/// after it: the deciding half of [`askers`].
pub fn settle_askers(found: &[Found], answered: &[String]) -> Vec<Asker> {
    // CDXC:SessionChat 2026-11-08 WHY:
    // Each asker searched everything after it, three times per tag, and every pass over a long chat
    // settles them again: a coordinator chat with ~500 forms spent a large share of each new row and
    // each backfill pass here. One walk from the newest entry back gathers what comes after each
    // one (tags compared ASCII-case-insensitively, as `same_tag` does), which reads the same.
    let answered: HashSet<&str> = answered.iter().map(String::as_str).collect();
    // The tags each entry answers, lowercased, in order: typed words, and an answers envelope's
    // tags read off the form or page asked before it under the id it names.
    let mut asked: HashMap<&str, &Asker> = HashMap::new();
    let mut answers_total: HashMap<String, usize> = HashMap::new();
    let answer_tags: Vec<Vec<String>> = found
        .iter()
        .map(|entry| {
            let tags: Vec<String> = match entry {
                Found::Asker(asker) => {
                    asked.entry(asker.id.as_str()).or_insert(asker);
                    Vec::new()
                }
                Found::Withdraw(_) | Found::OutsideAnswers { .. } => Vec::new(),
                Found::Said(tags) => tags.iter().map(|tag| tag.to_ascii_lowercase()).collect(),
                Found::Answers(id, keys) => asked.get(id.as_str()).map_or_else(Vec::new, |asker| {
                    tags_answered_on(asker, keys)
                        .iter()
                        .map(|tag| tag.to_ascii_lowercase())
                        .collect()
                }),
            };
            for tag in &tags {
                *answers_total.entry(tag.clone()).or_default() += 1;
            }
            tags
        })
        .collect();
    // Collect outside answerers per page id in arrival order.
    let mut outside_by_page: HashMap<&str, (Vec<String>, Option<i64>)> = HashMap::new();
    for entry in found {
        if let Found::OutsideAnswers { page_id, by, at } = entry {
            let slot = outside_by_page.entry(page_id.as_str()).or_default();
            if !slot.0.iter().any(|existing| existing == by) {
                slot.0.push(by.clone());
            }
            if let Some(ts) = at {
                slot.1 = Some(slot.1.map_or(*ts, |prev| prev.max(*ts)));
            }
        }
    }
    let (mut asked_later, mut withdrawn_later) = (HashSet::new(), HashSet::new());
    // The files later pages were published from (`Asker::source`): an earlier page from one of
    // them is replaced (CDXC:SessionChat 2026-11-16 DECISION in server/src/ghostex_cli/show.rs
    // `source_key`).
    let mut sources_later: HashSet<String> = HashSet::new();
    let mut said_later: HashMap<String, usize> = HashMap::new();
    let mut askers = Vec::new();
    for (entry, answers) in found.iter().zip(answer_tags.iter()).rev() {
        match entry {
            Found::Asker(asker) => {
                let mut asker = asker.clone();
                if let Some((names, latest_at)) = outside_by_page.get(asker.id.as_str()) {
                    asker.outside_answerers = names.clone();
                    asker.outside_answered_at = *latest_at;
                }
                let later = |seen: &dyn Fn(&str) -> bool| -> Vec<String> {
                    asker
                        .tags
                        .iter()
                        .filter(|tag| seen(&tag.to_ascii_lowercase()))
                        .cloned()
                        .collect()
                };
                asker.superseded = later(&|tag| asked_later.contains(tag));
                asker.said = later(&|tag| said_later.contains_key(tag));
                asker.withdrawn = later(&|tag| withdrawn_later.contains(tag));
                asker.rounds = asker
                    .tags
                    .iter()
                    .map(|tag| {
                        let tag_key = tag.to_ascii_lowercase();
                        let total = answers_total.get(&tag_key).copied().unwrap_or(0);
                        let after = said_later.get(&tag_key).copied().unwrap_or(0);
                        (tag.clone(), total - after)
                    })
                    .collect();
                asker.answered = answered.contains(asker.id.as_str()) || asker.answered_in_words();
                asker.replaced = asker.kind == AskerKind::Page
                    && asker
                        .source
                        .as_deref()
                        .is_some_and(|source| sources_later.contains(source));
                asker.obsolete = asker.replaced
                    || (!asker.tags.is_empty() && asker.superseded.len() == asker.tags.len());
                asked_later.extend(asker.tags.iter().map(|tag| tag.to_ascii_lowercase()));
                if asker.kind == AskerKind::Page {
                    if let Some(source) = &asker.source {
                        sources_later.insert(source.clone());
                    }
                }
                askers.push(asker);
            }
            Found::Withdraw(tags) => {
                for tag in tags {
                    asked_later.insert(tag.to_ascii_lowercase());
                    withdrawn_later.insert(tag.to_ascii_lowercase());
                }
            }
            Found::Said(_) | Found::Answers(..) => {
                for tag in answers {
                    *said_later.entry(tag.clone()).or_default() += 1;
                }
            }
            Found::OutsideAnswers { .. } => {}
        }
    }
    askers.reverse();
    share_answers(&mut askers);
    askers
}

/// Counts a tag answered on one form, one-click question or page as answered on every other one
/// that asks it alike ([`asks_alike`]: no answer to the tag between them, or the same question
/// asked again; a tag reused for a new question after its answer stays open): each such tag joins the others' `said` (and `skipped`, when it was skipped), and
/// one whose tags are all answered so is answered. Run again after anything that marks more
/// askers answered (`mark_skipped`, `resource_index::settle_loaded`, gxserver's answered pages).
///
/// CDXC:SessionChat 2026-11-07 DECISION:
/// User, of a one-click question (Q1652) the coordinator asked in two messages and the reader answered on the first copy, whose later copy still drew the ? chip, the open pill and a count: "why this showing as unanswered even tho i did answer". A tag answered anywhere is answered everywhere: every copy of it, in any message, earlier or later than the one answered, shows as answered, and the ? pill's count, "Previous question" and gxserver's sidebar count drop it. Refines the 2026-10-14 superseding rule for answers: asking a tag again still moves where it waits, but no longer reopens it once answered.
/// SEE-ALSO: questions/inline_answers.rs `owner` (which copy a one-click pill follows), server/src/session_chat_open_questions/.
pub fn share_answers(askers: &mut [Asker]) {
    // Each answered tag, ASCII-lowercased as `same_tag` compares: where it was answered and whether
    // it was skipped there.
    let mut answered: HashMap<String, Vec<(usize, bool)>> = HashMap::new();
    for (at, asker) in askers.iter().enumerate() {
        let tags = asker
            .tags
            .iter()
            .filter(|tag| asker.answered || asker.said.iter().any(|known| same_tag(known, tag)));
        for tag in tags {
            let skipped = asker.answered && asker.skipped.iter().any(|known| same_tag(known, tag));
            answered
                .entry(tag.to_ascii_lowercase())
                .or_default()
                .push((at, skipped));
        }
    }
    if answered.is_empty() {
        return;
    }
    // The tags each unanswered asker takes an answer for from a copy that asks it alike
    // ([`asks_alike`]), and whether every such copy skipped it.
    let shared: Vec<(usize, Vec<(String, bool)>)> = askers
        .iter()
        .enumerate()
        .filter(|(_, asker)| !asker.answered && !asker.tags.is_empty())
        .map(|(at, asker)| {
            let tags = asker
                .tags
                .iter()
                .filter_map(|tag| {
                    let copies: Vec<bool> = answered
                        .get(&tag.to_ascii_lowercase())?
                        .iter()
                        .filter(|(other, _)| {
                            *other != at && asks_alike(&askers[*other], asker, tag)
                        })
                        .map(|(_, skipped)| *skipped)
                        .collect();
                    // Answered anywhere with words beats skipped somewhere else.
                    (!copies.is_empty())
                        .then(|| (tag.clone(), copies.iter().all(|skipped| *skipped)))
                })
                .collect();
            (at, tags)
        })
        .collect();
    for (at, tags) in shared {
        let asker = &mut askers[at];
        for (tag, skipped) in tags {
            if !asker.said.iter().any(|known| same_tag(known, &tag)) {
                asker.said.push(tag.clone());
            }
            if skipped && !asker.skipped.iter().any(|known| same_tag(known, &tag)) {
                asker.skipped.push(tag);
            }
        }
        if asker.answered_in_words() {
            asker.answered = true;
        }
    }
}

/// The form or page a Q-tag link goes to: the latest one that asked the tag, answered or not.
pub fn tag_target<'a>(askers: &'a [Asker], tag: &str) -> Option<&'a Asker> {
    askers
        .iter()
        .rev()
        .find(|asker| asker.tags.iter().any(|known| same_tag(known, tag)))
}

/// Marks the tags whose questions came back skipped (see the SessionChat 2026-10-16 DECISION on
/// `SKIPPED` in packages/gx-visual/src/questions.rs): a form's by each tag's answer key, and a
/// page's (whose keys the chat does not know) only when every answer it sent is a skip.
pub fn mark_skipped(
    askers: &mut [Asker],
    answers: &[crate::transcript::page_answers::PageAnswers],
) {
    use crate::transcript::question_forms::{NOTE_SUFFIX, SKIPPED};
    // The first answers sent for each id, as a search from the front finds them.
    let mut by_id: std::collections::HashMap<&str, &crate::transcript::page_answers::PageAnswers> =
        std::collections::HashMap::new();
    for sent in answers {
        by_id.entry(sent.page_id.as_str()).or_insert(sent);
    }
    for asker in askers.iter_mut() {
        let Some(sent) = by_id.get(asker.id.as_str()) else {
            continue;
        };
        let Some(values) = sent.answers.as_object() else {
            continue;
        };
        asker.skipped = match asker.kind {
            AskerKind::Form => asker
                .keys
                .iter()
                .filter(|(_, key)| values.get(key).and_then(Value::as_str) == Some(SKIPPED))
                .map(|(tag, _)| tag.clone())
                .collect(),
            AskerKind::Page => {
                let mut asked = values
                    .iter()
                    .filter(|(key, _)| !key.ends_with(NOTE_SUFFIX))
                    .peekable();
                let all_skipped = asked.peek().is_some()
                    && asked.all(|(_, value)| value.as_str() == Some(SKIPPED));
                if all_skipped {
                    asker.tags.clone()
                } else {
                    Vec::new()
                }
            }
        };
    }
}

/// Marks the forms and pages a forked session's transcript carries from before the fork: the replies
/// that hold them are older than `forked_at` (the session's fork time, epoch ms). A reply without a
/// time is the fork's own.
///
/// CDXC:SessionStatus 2026-10-23 DECISION:
/// User, asked whether a fork should count the open questions it inherits from the conversation it was forked from: "No, only questions asked after the fork". The pink question dot, `answer requested (n)` and the Previous question pill count only questions the fork itself asked; the parent still counts its own. The fork point is the time gxserver created the forked session (`forkedAt`, from its `createdAt`): a Claude fork copies the parent's lines with their original times, all older than that, and every line the fork writes is newer.
pub fn mark_inherited(askers: &mut [Asker], messages: &[ChatRow], forked_at: Option<i64>) {
    let Some(forked_at) = forked_at else {
        return;
    };
    for asker in askers.iter_mut() {
        asker.inherited = messages
            .iter()
            .find(|message| message.id == asker.message_id)
            .and_then(|message| message.timestamp)
            .is_some_and(|at| at < forked_at);
    }
}

/// A question page some or all of whose questions were withdrawn before it was answered: the tags
/// withdrawn, and how many tags it asked.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WithdrawnPage {
    pub tags: Vec<String>,
    pub total: usize,
    /// A later page from the same file or `--replaces` replaced it: its card reads Replaced,
    /// whether it asked questions or only waited to be seen.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub replaced: bool,
    /// Newer replacement page reference (`{id, title, url?}`), so the Replaced chat card can offer
    /// an "Open new version" button directly.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replaced_by: Option<serde_json::Value>,
    /// True when the user withdrew this page via "Withdraw page" (renders Withdrawn, not Replaced).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub withdrawn_by_user: bool,
    /// True when the agent retired this page without a replacement (renders Withdrawn, not Replaced).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub retired: bool,
    /// True while an "Ask for changes…" revision is in progress on this page.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub updating: bool,
    /// Target agent or computer name while `updating` is true.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updating_target: Option<String>,
}

/// The question pages whose cards say what was withdrawn, by page id: a page not answered whose
/// tags a later block withdrew, or that a later form or page asked again (the same grey state the
/// Q-tag pills take, `tag_state`).
///
/// CDXC:SessionChat 2026-10-20 DECISION: User, of a page card whose questions were all withdrawn: "You show "withdrawn, no answer needed" here but not here ... do u think we can show it in Image #2 also?". The card carries a grey Withdrawn pill where an answered page's Answered pill sits, saying "Withdrawn, no answer needed"; when only some of its questions were withdrawn the pill says how many ("2 of 4 withdrawn"), so the reader knows the rest still wait. An answered page keeps its Answered pill. Drawn by apps/desktop/src/app/native_chat/page_card.rs and the phone's PageCard.tsx.
pub fn withdrawn_pages(askers: &[Asker]) -> std::collections::BTreeMap<String, WithdrawnPage> {
    askers
        .iter()
        .filter(|asker| {
            asker.kind == AskerKind::Page
                && !asker.answered
                && (asker.replaced || !asker.tags.is_empty())
        })
        .filter_map(|asker| {
            let tags: Vec<String> = if asker.obsolete {
                asker.tags.clone()
            } else {
                asker
                    .tags
                    .iter()
                    .filter(|tag| asker.withdrawn.iter().any(|known| same_tag(known, tag)))
                    .cloned()
                    .collect()
            };
            (asker.replaced || !tags.is_empty()).then(|| {
                (
                    asker.id.clone(),
                    WithdrawnPage {
                        tags,
                        total: asker.tags.len(),
                        replaced: asker.replaced,
                        ..WithdrawnPage::default()
                    },
                )
            })
        })
        .collect()
}

/// The state of the question a tag names: answered (or skipped) once the latest form or page that
/// asked it has its answers, withdrawn once a later block withdrew it there, open otherwise.
pub fn tag_state(askers: &[Asker], tag: &str) -> Option<TagState> {
    let asker = tag_target(askers, tag)?;
    Some(
        if asker.answered && asker.skipped.iter().any(|known| same_tag(known, tag)) {
            TagState::Skipped
        } else if asker.answered || asker.said.iter().any(|known| same_tag(known, tag)) {
            TagState::Answered
        } else if asker.obsolete || asker.withdrawn.iter().any(|known| same_tag(known, tag)) {
            TagState::Withdrawn
        } else {
            TagState::Open
        },
    )
}

/// The tags a reply's words can link to, uppercased and sorted, with their states: the tags some
/// form or page asked that look like a tag (`Q80`, `GX-12`), so a tag that is an ordinary word
/// never turns words into links.
pub fn linkable_tags(askers: &[Asker]) -> Vec<QuestionTag> {
    let mut tags: Vec<String> = askers
        .iter()
        .flat_map(|asker| asker.tags.iter())
        .filter(|tag| tag_length(tag, 0) == Some(tag.len()))
        .map(|tag| tag.to_ascii_uppercase())
        .collect();
    tags.sort();
    tags.dedup();
    tags.into_iter()
        .filter_map(|tag| {
            let state = tag_state(askers, &tag)?;
            Some(QuestionTag { tag, state })
        })
        .collect()
}

/// The entry of `tags` (sorted) for a word, whatever its case.
fn find_tag<'a>(tags: &'a [QuestionTag], word: &str) -> Option<&'a QuestionTag> {
    let word = word.to_ascii_uppercase();
    tags.binary_search_by(|known| known.tag.as_str().cmp(&word))
        .ok()
        .map(|at| &tags[at])
}

/// A Q-tag link's destination: the tag as written and its question's state.
fn question_href(word: &str, state: TagState) -> String {
    format!("{QUESTION_LINK_PREFIX}{word};{}", state.as_str())
}

/// The length of a tag-shaped word starting at `at` (`[A-Za-z]{1,8}-?[0-9]{1,6}`), when the word
/// ends there too.
fn tag_length(text: &str, at: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut end = at;
    while end < bytes.len() && bytes[end].is_ascii_alphabetic() {
        end += 1;
    }
    let letters = end - at;
    if letters == 0 || letters > 8 {
        return None;
    }
    if bytes.get(end) == Some(&b'-') {
        end += 1;
    }
    let digits_start = end;
    while end < bytes.len() && bytes[end].is_ascii_digit() {
        end += 1;
    }
    let digits = end - digits_start;
    if digits == 0 || digits > 6 {
        return None;
    }
    if bytes.get(end).is_some_and(|byte| is_word_byte(*byte)) {
        return None;
    }
    Some(end - at)
}

fn is_word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte >= 0x80
}

/// The tags the reader's own message answers in words, uppercased, sorted and once each: a line,
/// or a part of one between commas or semicolons, that starts with a tag and then gives an answer
/// after `:`, `=`, `-` or an arrow ("Q12: yes", "Q12 = B", "Q12-recommended"), or a choice's
/// capital letter or yes, no, skip, done or recommended ("Q12B", "Q12 B, Q13 skip"). A quoted line
/// (`>`) repeats the question and answers nothing; neither does a tag followed by other words
/// ("Q12 what does it mean?").
///
/// CDXC:Coordinators 2026-11-05 WHY:
/// A Discord user answered a coordinator's questions and its Needs you cards stayed on the board.
/// A board item that names a question's tag leaves Needs you once that question is answered,
/// including when the user answers it in plain words instead of the form or the one-click links
/// (server/src/coordinators/board.rs `settle_answered_items`).
pub fn tags_answered_in_words(text: &str) -> Vec<String> {
    let mut tags = Vec::new();
    for line in text.lines() {
        let line = line.trim_start();
        if line.starts_with('>') {
            continue;
        }
        for part in line.split([',', ';']) {
            let part = part.trim_start_matches(|c: char| {
                c.is_whitespace() || matches!(c, '-' | '*' | '+' | '_' | '#' | '\u{2022}')
            });
            // "1. Q12: yes" or "1) Q12: yes".
            let digits = part.bytes().take_while(u8::is_ascii_digit).count();
            let part = match part[digits..].strip_prefix(['.', ')']) {
                Some(rest) if digits > 0 => rest.trim_start(),
                _ => part,
            };
            if let Some(tag) = answered_tag(without_work_ref(part)) {
                tags.push(tag);
            }
        }
    }
    // A Reply in chat box's pill answers the questions it names (`questions/answer_pills.rs`).
    tags.extend(crate::questions::answer_pills::answered_tags(text));
    tags.sort();
    tags.dedup();
    tags
}

/// `part` without the work item it starts with when a tag follows it: a work item ask's Reply and
/// its one-click answers go as "W358 Q2783: words" (`extras::work_cards`), which answer Q2783.
///
/// CDXC:SessionChat 2026-11-13 WHY:
/// The user answered "W358 Q2783: Wait for the next release" and the one-click question the
/// coordinator had also tagged Q2783 stayed open in gxserver's index, the ? pill and the sidebar
/// count: the line started with the work item, so no tag was read as answered. Coordinator: an
/// answered tag is never listed as open, whatever answered it.
fn without_work_ref(part: &str) -> &str {
    let Some(len) = part
        .strip_prefix(['W', 'w'])
        .filter(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
        .and_then(|_| tag_length(part, 0))
    else {
        return part;
    };
    let rest = &part[len..];
    let after = rest.trim_start();
    if after.len() == rest.len() || tag_length(after, 0).is_none() {
        return part;
    }
    after
}

/// The tag `part` starts with, uppercased, when an answer follows it.
fn answered_tag(part: &str) -> Option<String> {
    let bytes = part.as_bytes();
    let letters = bytes
        .iter()
        .take_while(|byte| byte.is_ascii_alphabetic())
        .count();
    if letters == 0 || letters > 8 {
        return None;
    }
    let mut end = letters;
    if bytes.get(end) == Some(&b'-') {
        end += 1;
    }
    let digits = bytes[end..]
        .iter()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    if digits == 0 || digits > 6 {
        return None;
    }
    end += digits;
    let tag = part[..end].to_ascii_uppercase();
    let rest = part[end..].trim_start_matches(['*', '_']).trim_start();
    for separator in [":", "=", "->", "\u{2192}", "-"] {
        if let Some(answer) = rest.strip_prefix(separator) {
            return (!answer.trim().is_empty()).then_some(tag);
        }
    }
    let word_len = rest.bytes().take_while(|byte| is_word_byte(*byte)).count();
    let word = &rest[..word_len];
    let choice =
        word.len() == 1 && word != "I" && word.bytes().all(|byte| byte.is_ascii_uppercase());
    let answer_word = ["yes", "no", "skip", "done", "recommended"]
        .iter()
        .any(|known| word.eq_ignore_ascii_case(known));
    (choice || answer_word).then_some(tag)
}

/// The tag-shaped words in a reply's prose outside code and links, uppercased, sorted and once
/// each: what the projection cache compares against the session's tags.
pub fn tag_words(markdown: &str) -> Vec<String> {
    let mut words = Vec::new();
    walk_prose(markdown, &mut |line, out| {
        for_each_word(line, out, &mut |word, out| {
            words.push(word.to_ascii_uppercase());
            out.push_str(word);
        });
    });
    words.sort();
    words.dedup();
    words
}

/// The words of `words` (uppercased, sorted) that are among `tags`, each with its state
/// (`Q80;open`), so a cached reply re-projects when one of its tags is answered or withdrawn.
pub fn linked_words(words: &[String], tags: &[QuestionTag]) -> Vec<String> {
    words
        .iter()
        .filter_map(|word| {
            let found = find_tag(tags, word)?;
            Some(format!("{word};{}", found.state.as_str()))
        })
        .collect()
}

/// The reply with each word that names one of `tags` (uppercased, sorted) turned into a link to its
/// question, and each ```questions block that only withdraws questions turned into a line naming
/// them. Code, links and addresses are left alone.
pub fn link_question_tags(markdown: &str, tags: &[QuestionTag]) -> String {
    let withdrawals = markdown.contains("withdraw");
    if tags.is_empty() && !withdrawals {
        return markdown.to_string();
    }
    let mut result = String::with_capacity(markdown.len() + 64);
    let lines = split_lf(markdown);
    let answers = markdown.contains(crate::transcript::inline_answers::ANSWER_SCHEME);
    let mut index = 0;
    let mut first = true;
    let mut push_line = |result: &mut String, line: &str| {
        if !std::mem::take(&mut first) {
            result.push('\n');
        }
        result.push_str(line);
    };
    while index < lines.len() {
        let line = lines[index];
        let Some((character, run, info)) = fence_open(line) else {
            let mut linked = String::with_capacity(line.len());
            let here = if answers {
                crate::transcript::inline_answers::tags_asked_by(&lines, index)
            } else {
                Vec::new()
            };
            link_line(line, tags, &here, &mut linked);
            push_line(&mut result, &linked);
            index += 1;
            continue;
        };
        let close = lines[index + 1..]
            .iter()
            .position(|line| {
                fence_close(line)
                    .is_some_and(|(closing, length)| closing == character && length >= run)
            })
            .map(|offset| index + 1 + offset);
        let language = js_trim(info)
            .split(char::is_whitespace)
            .next()
            .unwrap_or_default();
        if let Some(close) = close.filter(|_| withdrawals && is_questions_language(language)) {
            let body = lines[index + 1..close].join("\n");
            let form = parse_form(&body);
            if form.is_withdrawal() {
                push_line(&mut result, &withdrawal_line(&form.withdraw, tags));
                index = close + 1;
                continue;
            }
        }
        // The fence and its body stay as written; an unclosed fence runs to the end.
        let end = close.unwrap_or(lines.len() - 1);
        for line in &lines[index..=end] {
            push_line(&mut result, line);
        }
        index = end + 1;
    }
    result
}

/// What a withdraw-only block reads as: the tags it withdrew, each a link when its question is in
/// the transcript.
fn withdrawal_line(withdrawn: &[String], tags: &[QuestionTag]) -> String {
    let named: Vec<String> = withdrawn
        .iter()
        .map(|tag| match find_tag(tags, tag) {
            Some(found) => format!("[{tag}]({})", question_href(tag, found.state)),
            None => tag.clone(),
        })
        .collect();
    format!("_Withdrawn, no answer needed: {}_", named.join(", "))
}

/// Links the tags in one line of prose. A tag in `here` is the question this line asks with
/// one-click answers, so its pill is marked as sitting on its own question (`;here`).
fn link_line(line: &str, tags: &[QuestionTag], here: &[String], out: &mut String) {
    if tags.is_empty() {
        out.push_str(line);
        return;
    }
    for_each_word(line, out, &mut |word, out| match find_tag(tags, word) {
        Some(found) => {
            let mut href = question_href(word, found.state);
            if here.iter().any(|tag| same_tag(tag, word)) {
                href.push_str(HERE_SUFFIX);
            }
            out.push_str(&format!("[{word}]({href})"));
        }
        None => out.push_str(word),
    });
}

/// What a Q-tag link's address ends with when the pill sits on the question it names, which a
/// click answers in place instead of jumping (`questions/open_questions/jumps.rs`, `jump_to_tag`).
pub const HERE_SUFFIX: &str = ";here";

/// Calls `line_fn` with each line of prose outside fenced code.
fn walk_prose(markdown: &str, line_fn: &mut dyn FnMut(&str, &mut String)) {
    let lines = split_lf(markdown);
    let mut scratch = String::new();
    let mut index = 0;
    while index < lines.len() {
        if let Some((character, run, _)) = fence_open(lines[index]) {
            let close = lines[index + 1..].iter().position(|line| {
                fence_close(line)
                    .is_some_and(|(closing, length)| closing == character && length >= run)
            });
            index = close.map_or(lines.len(), |offset| index + 1 + offset + 1);
            continue;
        }
        scratch.clear();
        line_fn(lines[index], &mut scratch);
        index += 1;
    }
}

/// Copies `line` into `out`, handing every tag-shaped word outside inline code, links, autolinks
/// and addresses to `word_fn`, which writes it (or its link) itself.
fn for_each_word(line: &str, out: &mut String, word_fn: &mut dyn FnMut(&str, &mut String)) {
    let bytes = line.as_bytes();
    let mut at = 0;
    let mut copied = 0;
    while at < bytes.len() {
        let skip_to = match bytes[at] {
            // Inline code: up to the closing run of the same length.
            b'`' => {
                let run = bytes[at..].iter().take_while(|byte| **byte == b'`').count();
                let fence = &line[at..at + run];
                line[at + run..]
                    .find(fence)
                    .map_or(at + run, |offset| at + run + offset + run)
            }
            // A link or picture: its label and destination stay as written.
            b'[' => line[at..]
                .find("](")
                .and_then(|label_end| {
                    let destination = at + label_end + 2;
                    line[destination..]
                        .find(')')
                        .map(|close| destination + close + 1)
                })
                .unwrap_or(at + 1),
            // An autolink or a tag-like `<…>`.
            b'<' => line[at..]
                .find('>')
                .filter(|close| !line[at + 1..at + close].contains(' '))
                .map_or(at + 1, |close| at + close + 1),
            byte if byte.is_ascii_alphabetic()
                && (at == 0 || !is_word_byte(bytes[at - 1]) && bytes[at - 1] != b'/') =>
            {
                let rest = &line[at..];
                if rest.starts_with("http://")
                    || rest.starts_with("https://")
                    || rest.starts_with("www.")
                {
                    at + rest.find(char::is_whitespace).unwrap_or(rest.len())
                } else if let Some(length) = tag_length(line, at) {
                    out.push_str(&line[copied..at]);
                    word_fn(&line[at..at + length], out);
                    at += length;
                    copied = at;
                    continue;
                } else {
                    at + rest
                        .bytes()
                        .take_while(|byte| is_word_byte(*byte))
                        .count()
                        .max(1)
                }
            }
            _ => at + 1,
        };
        at = skip_to.min(bytes.len());
        // Never stop inside a character.
        while !line.is_char_boundary(at) {
            at += 1;
        }
    }
    out.push_str(&line[copied..]);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reply_message(id: &str, text: &str) -> ChatMessage {
        serde_json::from_value(serde_json::json!({
            "id": id,
            "role": "assistant",
            "source": "transcript",
            "blocks": [{"type": "text", "text": text}],
        }))
        .unwrap()
    }

    fn reply(id: &str, text: &str) -> crate::state::ChatRow {
        std::sync::Arc::new(reply_message(id, text))
    }

    fn form(tags: &[&str]) -> String {
        let questions: Vec<_> = tags
            .iter()
            .map(|tag| serde_json::json!({"tag": tag, "title": format!("About {tag}?"), "choices": ["Yes", "No"]}))
            .collect();
        format!(
            "```questions\n{}\n```",
            serde_json::json!({"title": "Open questions", "questions": questions})
        )
    }

    fn page(id: &str, tags: &[&str]) -> String {
        format!(
            "```visual\n{}\n```",
            serde_json::json!({"page": {"title": "Mockups", "url": format!("http://127.0.0.1:1/visual/{id}"), "questions": tags}})
        )
    }

    const PAGE: &str = "0123456789abcdef0123456789abcdef";

    #[test]
    fn forms_and_question_pages_are_found_oldest_first() {
        let messages = vec![
            reply("a", &format!("First.\n\n{}", form(&["Q1", "Q2"]))),
            reply("b", &page(PAGE, &["Q3"])),
            reply("c", "```visual\n{\"page\":{\"title\":\"Plain\",\"url\":\"http://127.0.0.1:1/visual/ffffffffffffffffffffffffffffffff\"}}\n```"),
        ];
        let found = askers(&messages, &[]);
        assert_eq!(found.len(), 2, "a page that asks nothing is not a question");
        assert_eq!(found[0].kind, AskerKind::Form);
        assert_eq!(found[0].tags, vec!["Q1", "Q2"]);
        assert_eq!(found[0].message_id, "a");
        assert_eq!(found[1].kind, AskerKind::Page);
        assert_eq!(found[1].id, PAGE);
        assert!(found.iter().all(|asker| !asker.answered && !asker.obsolete));
    }

    #[test]
    fn answers_mark_the_question_answered() {
        let messages = vec![reply("b", &page(PAGE, &["Q3"]))];
        assert!(askers(&messages, &[PAGE.to_string()])[0].answered);
    }

    #[test]
    fn asking_every_tag_again_supersedes_and_a_partial_repeat_does_not() {
        let messages = vec![
            reply("a", &form(&["Q1", "Q2"])),
            reply("b", &form(&["Q2"])),
            reply("c", &form(&["Q5"])),
            reply("d", &page(PAGE, &["q5"])),
        ];
        let found = askers(&messages, &[]);
        assert!(
            !found[0].obsolete,
            "Q1 is still only asked by the first form"
        );
        assert!(!found[1].obsolete);
        assert!(
            found[2].obsolete,
            "the page asks Q5 again (tags match whatever their case)"
        );
        assert!(!found[3].obsolete);
    }

    #[test]
    fn a_withdrawal_drops_earlier_questions_only() {
        let withdraw = "```questions\n{\"withdraw\": [\"Q1\", \"Q2\"]}\n```";
        let messages = vec![
            reply("a", &form(&["Q1"])),
            reply("b", withdraw),
            reply("c", &form(&["Q2"])),
        ];
        let found = askers(&messages, &[]);
        assert_eq!(found.len(), 2, "a withdrawal asks nothing");
        assert!(found[0].obsolete);
        assert!(!found[1].obsolete, "Q2 was asked after it was withdrawn");
    }

    #[test]
    fn untagged_questions_never_go_obsolete() {
        let untagged =
            "```questions\n{\"questions\":[{\"title\":\"Anything else?\",\"type\":\"text\"}]}\n```";
        let messages = vec![
            reply("a", untagged),
            reply("b", "```questions\n{\"withdraw\": [\"Q1\"]}\n```"),
        ];
        assert!(!askers(&messages, &[])[0].obsolete);
    }

    #[test]
    fn a_tag_links_to_the_latest_question_that_asked_it() {
        let messages = vec![reply("a", &form(&["Q1"])), reply("b", &page(PAGE, &["Q1"]))];
        let found = askers(&messages, &[]);
        assert_eq!(
            tag_target(&found, "q1").map(|asker| asker.id.as_str()),
            Some(PAGE)
        );
        assert_eq!(
            linkable_tags(&found),
            vec![QuestionTag {
                tag: "Q1".to_string(),
                state: TagState::Open
            }]
        );
    }

    #[test]
    fn tag_words_are_linked_outside_code_and_links() {
        let tags = vec![
            QuestionTag {
                tag: "Q80".to_string(),
                state: TagState::Open,
            },
            QuestionTag {
                tag: "Q81".to_string(),
                state: TagState::Answered,
            },
        ];
        let text = "See Q80 and (Q81). Not Q800, `Q80`, [Q80](https://x/Q80), https://x/Q81 or AQ80.\n```\nQ80\n```\nq80!";
        assert_eq!(
            link_question_tags(text, &tags),
            "See [Q80](#gx-question=Q80;open) and ([Q81](#gx-question=Q81;answered)). Not Q800, `Q80`, [Q80](https://x/Q80), https://x/Q81 or AQ80.\n```\nQ80\n```\n[q80](#gx-question=q80;open)!"
        );
        assert_eq!(tag_words(text), vec!["AQ80", "Q80", "Q800", "Q81"]);
    }

    #[test]
    fn a_withdraw_only_block_reads_as_a_line() {
        let tags = vec![QuestionTag {
            tag: "Q40".to_string(),
            state: TagState::Withdrawn,
        }];
        let text = "Done.\n\n```questions\n{\"withdraw\": [\"Q40\", \"Q41\"]}\n```";
        assert_eq!(
            link_question_tags(text, &tags),
            "Done.\n\n_Withdrawn, no answer needed: [Q40](#gx-question=Q40;withdrawn), Q41_"
        );
    }

    #[test]
    fn a_readers_words_answer_the_tags_they_start_with_an_answer() {
        assert_eq!(
            tags_answered_in_words("Q12: yes\n- Q13 = B, Q14B; q15 skip\n1. Q16-recommended"),
            vec!["Q12", "Q13", "Q14", "Q15", "Q16"]
        );
        assert_eq!(tags_answered_in_words("**Q17**: reformat it"), vec!["Q17"]);
        // Quoting the question, asking about it or only naming it answers nothing.
        assert!(tags_answered_in_words("> Q12: Reformat the drive?").is_empty());
        assert!(tags_answered_in_words("Q12 what does it mean?").is_empty());
        assert!(tags_answered_in_words("Q12 I think so").is_empty());
        assert!(tags_answered_in_words("About Q12: not sure yet").is_empty());
        assert!(tags_answered_in_words("Q12:").is_empty());
    }

    fn user_message(id: &str, text: &str) -> ChatMessage {
        serde_json::from_value(serde_json::json!({
            "id": id,
            "role": "user",
            "source": "transcript",
            "blocks": [{"type": "text", "text": text}],
        }))
        .unwrap()
    }

    fn user(id: &str, text: &str) -> crate::state::ChatRow {
        std::sync::Arc::new(user_message(id, text))
    }

    /// Collected in the chat box, a card's answers and tapped ones go in one message: the pills
    /// under the card's answers must not stay open. A visitor's answers never answer for the reader.
    #[test]
    fn pills_under_a_cards_answers_answer_their_questions_too() {
        const PAGE: &str = "0123456789abcdef0123456789abcdef";
        let pills = "[Which side?](answering:Q1) Left\n[Merge it?](answering:Q2) Not yet";
        let card = |by: &str| {
            format!("<ghostex-page-answers page=\"{PAGE}\"{by} title=\"Launch\">\n{{\"Q3\": \"B\"}}\n</ghostex-page-answers>\n{pills}")
        };
        assert_eq!(said_in(&user_message("u1", &card(""))), ["Q1", "Q2", "Q3"]);
        let visitor = card(" outside=\"true\" by=\"Sam\"");
        let (read, _) = crate::transcript::page_answers::split_all_page_answers(&visitor);
        assert!(read[0].outside);
        assert!(said_in(&user_message("u2", &visitor)).is_empty());
    }

    /// Ghostex's note under the reader's own answer takes nothing from it, and nothing in the note
    /// answers: a held message of another session is no answer of the reader's.
    #[test]
    fn a_note_under_the_readers_answer_leaves_it_an_answer() {
        const PAGE: &str = "0123456789abcdef0123456789abcdef";
        let held = "Q9: yes\n\nMessage from another agent\nAgent: Claude\nSession: Thread\nSession ID: G1\nAgent ID: claude\nAgent Session ID: x\nReply to: S1:P1:G1";
        let held = crate::session::appended_notes::held_notes_note(&[held]).expect("a held note");
        let noted = |text: &str, note: &str| {
            let text = crate::session::appended_notes::with_system_notes(text, &[note]);
            said_in(&user_message("u", &text))
        };
        assert_eq!(noted("Q12: yes", "- W1 now: waits"), ["Q12"]);
        assert_eq!(noted("Q12: yes", &held), ["Q12"]);
        let card = format!("<ghostex-page-answers page=\"{PAGE}\" title=\"Launch\">\n{{\"Q3\": \"B\"}}\n</ghostex-page-answers>\n[Merge it?](answering:Q2) Not yet");
        assert_eq!(noted(&card, "- W1 now: waits"), ["Q2", "Q3"]);
    }

    /// A question answered in the reader's own words after it was asked is answered everywhere the
    /// askers are read (the ? pill, Needs you, the sidebar's count, Q-tag pills); words before it,
    /// a quote, a thread's report or a form only partly answered leave it waiting.
    #[test]
    fn typed_answers_answer_the_questions_asked_before_them() {
        let report = "Q1: yes\n\nMessage from another agent\nAgent: Claude\nSession: Thread\nSession ID: G1\nAgent ID: claude\nAgent Session ID: x\nReply to: S1:P1:G1";
        let messages = vec![
            user("u0", "Q1: yes"),
            reply(
                "a1",
                "- Merge it? [Yes](ghostex-answer:Q1) [No](ghostex-answer:Q1)",
            ),
            reply("a2", &form(&["Q2", "Q3"])),
            user("u1", report),
            user("u2", "> Q1: Merge it?\nQ2 what does it mean?"),
        ];
        let found = askers(&messages, &[]);
        assert!(
            found.iter().all(|asker| !asker.answered),
            "nothing answered yet"
        );
        assert_eq!(tag_state(&found, "Q1"), Some(TagState::Open));

        let mut messages = messages;
        messages.push(user("u3", "Q1: yes\nQ2 = B"));
        let found = askers(&messages, &[]);
        assert!(found[0].answered, "the inline question");
        assert!(!found[1].answered, "Q3 still waits");
        assert_eq!(tag_state(&found, "Q2"), Some(TagState::Answered));
        assert_eq!(tag_state(&found, "Q3"), Some(TagState::Open));
        assert_eq!(found[1].waiting(None), 1);

        messages.push(user("u4", "Q3 skip"));
        let found = askers(&messages, &[]);
        assert!(found[1].answered, "every question of the form");
    }

    #[test]
    fn a_tag_on_its_own_one_click_question_is_marked_here() {
        let tags = vec![QuestionTag {
            tag: "Q7".to_string(),
            state: TagState::Open,
        }];
        let same_line = "- Q7: Add it? [Yes](ghostex-answer:Q7) [No](ghostex-answer:Q7)";
        assert!(link_question_tags(same_line, &tags).contains("(#gx-question=Q7;open;here)"));
        let next_line = "Q7: Add it?\n[Yes](ghostex-answer:Q7) [No](ghostex-answer:Q7)";
        assert!(link_question_tags(next_line, &tags).contains("(#gx-question=Q7;open;here)"));
        let mention = "I asked Q7 above.";
        assert_eq!(
            link_question_tags(mention, &tags),
            "I asked [Q7](#gx-question=Q7;open) above."
        );
    }

    /// Issue #579: a tag reused for a new question after its answer is a new, open question; the
    /// old one stays answered, and an answer to the new one settles the copies asked before it.
    #[test]
    fn a_tag_reused_after_its_answer_asks_a_new_question() {
        use crate::transcript::inline_answers::inline_questions;
        use crate::transcript::question_forms::answers_message;
        let old = "- Q55: Ship the build? [Yes](ghostex-answer:Q55) [No](ghostex-answer:Q55)";
        let new = "- Q55: Rename the branch? [Yes](ghostex-answer:Q55) [No](ghostex-answer:Q55)";
        let old_form = inline_questions(old)[0].form();
        let new_form = inline_questions(new)[0].form();
        let fenced = "```questions\n{\"questions\":[{\"tag\":\"Q55\",\"title\":\"Which layout?\",\"choices\":[\"A\",\"B\"]}]}\n```";
        let mut messages = vec![
            reply("m1", old),
            user(
                "u1",
                &answers_message(&old_form, &serde_json::json!({"Q55": "Yes"})),
            ),
            reply("m2", fenced),
            reply("m3", new),
        ];
        let found = askers(&messages, &[old_form.id.clone()]);
        let answered: Vec<bool> = found.iter().map(|asker| asker.answered).collect();
        assert_eq!(answered, [true, false, false], "{found:#?}");
        assert_eq!(tag_state(&found, "Q55"), Some(TagState::Open));
        messages.push(user(
            "u2",
            &answers_message(&new_form, &serde_json::json!({"Q55": "No"})),
        ));
        let found = askers(&messages, &[old_form.id.clone(), new_form.id.clone()]);
        let answered: Vec<bool> = found.iter().map(|asker| asker.answered).collect();
        // The form between them was asked again by the newest copy: it waits nowhere.
        assert_eq!(answered, [true, false, true], "{found:#?}");
        assert!(found[1].obsolete);
        assert_eq!(tag_state(&found, "Q55"), Some(TagState::Answered));
    }
}

/// Question tags as one short run for a line the reader sees: "Q12", "Q12 and Q13", "Q3310 to
/// Q3324" when they count up one by one, else the first and last ("Q3 to Q9") past three tags,
/// and all of them up to three ("Q3, Q7 and Q9"). Never fifteen tags in a row.
pub fn tag_range(tags: &[String]) -> String {
    let number = |tag: &str| -> Option<(String, u64)> {
        let digits = tag.trim_start_matches(|c: char| c.is_ascii_alphabetic());
        let prefix = &tag[..tag.len() - digits.len()];
        digits
            .parse()
            .ok()
            .map(|n| (prefix.to_ascii_uppercase(), n))
    };
    match tags {
        [] => String::new(),
        [one] => one.clone(),
        [first, second] => format!("{first} and {second}"),
        [first, .., last] => {
            let numbers: Option<Vec<(String, u64)>> = tags.iter().map(|tag| number(tag)).collect();
            let counts_up = numbers.is_some_and(|numbers| {
                numbers
                    .windows(2)
                    .all(|pair| pair[0].0 == pair[1].0 && pair[1].1 == pair[0].1 + 1)
            });
            if counts_up || tags.len() > 3 {
                format!("{first} to {last}")
            } else {
                format!("{}, {} and {last}", tags[0], tags[1])
            }
        }
    }
}

/// Words without the question tag they start with ("Q12: Which one?" is "Which one?").
pub fn strip_leading_tag(words: &str) -> &str {
    let mut chars = words.char_indices();
    let starts_tagged = matches!(chars.next(), Some((_, 'Q' | 'q')))
        && matches!(chars.next(), Some((_, c)) if c.is_ascii_digit());
    if !starts_tagged {
        return words;
    }
    let end = words[1..]
        .find(|c: char| !c.is_ascii_digit())
        .map_or(words.len(), |end| end + 1);
    let rest = &words[end..];
    if rest.is_empty() || rest.starts_with([':', ' ', '.', ')']) {
        rest.trim_start_matches(|c: char| c == ':' || c == '.' || c == ')' || c.is_whitespace())
    } else {
        words
    }
}
