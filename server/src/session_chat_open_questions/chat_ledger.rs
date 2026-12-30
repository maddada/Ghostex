//! What the chat asked and answered so far, kept in memory for each chat.

use super::*;

/// One form or question page still waiting on the user.
#[derive(Clone, Debug)]
pub(crate) struct OpenAsker {
    /// The form's id or the page's id.
    pub(crate) id: String,
    pub(crate) kind: AskerKind,
    /// The form itself, for a ```questions block.
    pub(crate) form: Option<QuestionForm>,
    /// How many of its questions wait on the user (`Asker::waiting`).
    pub(super) waiting: usize,
    /// It was asked after the user's last message.
    pub(super) latest_turn: bool,
    /// The question tags it asks, uppercased.
    pub(super) tags: Vec<String>,
    /// When the reply that asks it arrived (epoch ms), if the transcript says.
    pub(super) at: Option<i64>,
    /// A page that asks nothing (gx-chat-core's `Asker::seen_only`): a status, which the Inbox
    /// lists apart from the asks. It is no question, so it stays out of the pink dot's count and
    /// never notifies ([`open_questions_record`], `newly` in `refresh`).
    pub(super) seen_only: bool,
    /// Surfaced automatically from `sessionChatPublishedPages` because its ```visual block was
    /// not pasted into a reply (Q673).
    pub(crate) unpasted_published: bool,
}

impl OpenAsker {
    pub(crate) fn count(&self) -> usize {
        self.waiting
    }

    /// The question tags it still asks (the coordinator's open questions note, send.rs).
    pub(crate) fn waiting_tags(&self) -> Vec<String> {
        self.tags.clone()
    }

    /// When it was asked (epoch ms), if the transcript says.
    pub(crate) fn asked_at(&self) -> Option<i64> {
        self.at
    }
}

/// Cached settled output inputs for one ledger: when all of these match, `open_with` and
/// `index_with` return the previously computed results without re-settling or checking page files.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct SettledCacheKey {
    pub(super) version: TranscriptFileVersion,
    pub(super) queued: Vec<String>,
    pub(super) forked_at: Option<i64>,
    pub(super) cli_withdrawn: Vec<(String, i64)>,
    pub(super) page_records_gen: u64,
}

/// Compact per-entry settlement overlay against `Ledger::entries`, avoiding holding a full
/// duplicate `Vec<ResourceEntry>` (titles, URLs, sources, thread refs) in memory per ledger.
#[derive(Clone)]
pub(super) struct SettledEntryState {
    entry_index: usize,
    pub(super) status: &'static str,
    tags_override: Option<Vec<String>>,
    answers_offset: Option<u64>,
}

/// What the transcript has said about questions so far.
#[derive(Default)]
pub(crate) struct Ledger {
    pub(super) path: PathBuf,
    pub(super) identity: String,
    pub(super) incremental: SessionChatIncrementalState,
    /// Last transcript file version observed by `catch_up`, so unchanged files skip `File::open`.
    pub(super) last_version: Option<TranscriptFileVersion>,
    /// The replies that can ask or withdraw questions, oldest first, with the user's message count
    /// when each arrived.
    pub(super) asking: Vec<(ChatMessage, usize)>,
    /// The forms and pages whose answers are in the transcript.
    pub(super) answered: Vec<String>,
    /// The pages whose answers the user took back (visual_pages/take_back.rs) as of the last
    /// [`read_open`]: the transcript keeps their answers for good, and they count for nothing.
    pub(super) taken_back: Arc<HashSet<String>>,
    /// Where each answers message starts in the file, by form or page id: the last one, since a
    /// page can be answered again.
    pub(super) answers_at: HashMap<String, u64>,
    /// How many messages the user (or anyone) sent.
    pub(super) turns: usize,
    /// The forms and pages a turn end already notified about.
    pub(super) notified: HashSet<String>,
    /// Every form, page and chart the transcript holds, as the resource index records them
    /// (statuses decided in [`Ledger::index`]).
    pub(super) entries: Vec<ResourceEntry>,
    /// What the replies ask and withdraw, in order, kept small: the readings behind `entries`'
    /// statuses (`asking` keeps the messages themselves for the open questions).
    pub(super) found: Vec<Found>,
    /// Parsed question forms indexed by form id, built incrementally as `asking` messages arrive
    /// so `open()` never re-clones or re-parses the whole conversation's markdown every sweep.
    pub(super) forms: HashMap<String, QuestionForm>,
    /// Latest message timestamps (epoch ms) observed per uppercased tag in transcript `Found`
    /// items. Derived in memory during `observe` and `restore` (not persisted in `SavedLedger`)
    /// so unpasted/imported Live pages and board items honor transcript withdrawals and answers.
    pub(super) tag_times: TranscriptTagTimes,
    /// Cached `tag_states(&[], |_| false)` for `asked_question_tags`, invalidated when `observe()`
    /// adds new questions or answers.
    pub(super) cached_tag_states: Option<HashMap<String, bool>>,
    /// Cached `(open, settled entry states)` from the last `open_with` + `index_with` pass.
    pub(super) cached_settled_key: Option<SettledCacheKey>,
    pub(super) cached_open: Vec<OpenAsker>,
    pub(super) cached_entry_states: Vec<SettledEntryState>,
    /// The index as last stored, loaded on first use and kept current, so a sweep that finds
    /// nothing new never reads or writes the table.
    pub(super) stored: Option<Vec<ResourceEntry>>,
    /// Where the copy kept across restarts stops, and when it was written ([`Ledger::save`]).
    pub(super) saved_offset: u64,
    pub(super) saved_at: Option<Instant>,
    /// Last access timestamp for bounded LRU retention in `ledgers()`.
    pub(super) last_accessed: Option<Instant>,
}

/// Cap on in-memory open-question ledgers; evicted ledgers restore cleanly from their saved copy
/// on disk if a session becomes active again. Large enough to hold busy machines with hundreds of
/// running sessions without Belady LRU thrashing during sweeps (stopped sessions are also pruned
/// every sweep).
const MAX_LEDGERS: usize = 1024;

/// One lock per session, so a long first read holds up only that session's own readers (a turn
/// end waits for the sweep's read instead of reading the file again).
pub(super) fn ledgers() -> &'static Mutex<HashMap<String, Arc<Mutex<Ledger>>>> {
    static LEDGERS: OnceLock<Mutex<HashMap<String, Arc<Mutex<Ledger>>>>> = OnceLock::new();
    LEDGERS.get_or_init(Default::default)
}

pub(super) fn get_or_insert_ledger(key: String) -> Option<Arc<Mutex<Ledger>>> {
    let mut map = ledgers().lock().ok()?;
    if let Some(existing) = map.get(&key) {
        return Some(Arc::clone(existing));
    }
    if map.len() >= MAX_LEDGERS {
        let oldest = map
            .iter()
            .filter(|(_, entry)| Arc::strong_count(entry) == 1)
            .min_by_key(|(_, entry)| {
                entry
                    .try_lock()
                    .ok()
                    .and_then(|ledger| ledger.last_accessed)
            })
            .map(|(k, _)| k.clone());
        if let Some(oldest) = oldest {
            map.remove(&oldest);
        }
    }
    Some(Arc::clone(map.entry(key).or_default()))
}

/// When this session was forked from another, in epoch ms: the time Ghostex created it. The chat
/// carries it as `forkedAt`, and questions asked before it belong to the parent
/// (gx-chat-core's `mark_inherited`). `None` when the session is no fork.
pub(crate) fn forked_at(session: &Value) -> Option<i64> {
    let forked = ["runtimeSettings", "launchSettings"]
        .iter()
        .any(|settings| session[settings]["forkedFromSessionId"].is_string());
    let created = session["createdAt"].as_str().filter(|_| forked)?;
    chrono::DateTime::parse_from_rfc3339(created)
        .ok()
        .map(|at| at.timestamp_millis())
}

fn text_of(message: &SessionChatMessage) -> String {
    message
        .blocks
        .iter()
        .filter_map(|block| match block {
            SessionChatBlock::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

impl Ledger {
    /// Keeping something else or a new kind of message: raise `SAVED_LEDGER_FORMAT` in
    /// saved_ledger.rs. Its test sees only the messages of its example chat.
    pub(crate) fn observe(&mut self, messages: Vec<SessionChatMessage>) {
        for message in messages.into_iter().filter(|message| !message.queued) {
            match message.role {
                SessionChatRole::User => {
                    // A user message ends the turn every earlier reply still open sits in.
                    if let Some(at) = message.byte_offset {
                        for entry in self.entries.iter_mut().rev() {
                            if entry.turn_end.is_some() {
                                break;
                            }
                            if entry.offset.is_some_and(|offset| offset < at) {
                                entry.turn_end = Some(at);
                            }
                        }
                    }
                    let text = text_of(&message);
                    if text.trim().is_empty() {
                        continue;
                    }
                    self.turns += 1;
                    self.invalidate_settled_cache();
                    let answers_ids = answers_page_ids(&text);
                    for id in &answers_ids {
                        if let Some(at) = message.byte_offset {
                            self.answers_at.insert(id.clone(), at);
                        }
                        self.answered.push(id.clone());
                        self.cached_tag_states = None;
                    }
                    // Answers in the user's own words ("Q12: yes"), and the tags an answers
                    // envelope names ("Q1277": …), settle questions asked before them whatever id
                    // they have now (gx-chat-core's `said_in`, which leaves out a thread's report).
                    if !answers_ids.is_empty() || !tags_answered_in_words(&text).is_empty() {
                        let converted = crate::session_chat::to_chat_message(&message);
                        let found = asker_entries(std::slice::from_ref(&converted), &self.found);
                        if !found.is_empty() {
                            self.tag_times.note(&found, converted.timestamp);
                            self.found.extend(found);
                            self.asking.push((converted, self.turns));
                            self.cached_tag_states = None;
                            self.invalidate_settled_cache();
                        }
                    }
                }
                SessionChatRole::Assistant => {
                    let text = text_of(&message);
                    // One-click answer links ask too (gx-chat-core's transcript/inline_answers.rs).
                    let inline = text.contains("ghostex-answer:");
                    if !(inline || text.contains("```") || text.contains("~~~")) {
                        continue;
                    }
                    // Only a fenced block naming questions can ask or withdraw any, or a page that
                    // waits to be seen (`awaitsSeen`, gx-chat-core's `Asker::seen_only`); one naming
                    // a drawing or a page is a resource too (the index lists them all).
                    //
                    // CDXC:Coordinators 2026-11-14 WHY:
                    // User: "when i do snooze 1h on this guy it keeps coming back omg pls fix!!!",
                    // of a page published with `awaitsSeen` and no questions. Its reply was never
                    // kept here, so the page was not open to gxserver while every client showed it
                    // waiting, and each refresh forgot its snooze (`leave_out_later` keeps the
                    // marks of open forms and pages only): it came back at the next turn.
                    let asks = inline || text.contains("questions") || text.contains("awaitsSeen");
                    if !asks && !text.contains("visual") && !text.contains("vega") {
                        continue;
                    }
                    let converted = crate::session_chat::to_chat_message(&message);
                    resource_index::append_unique(
                        &mut self.entries,
                        resource_index::scan_message(&converted),
                    );
                    if asks {
                        let found = asker_entries(std::slice::from_ref(&converted), &self.found);
                        if !found.is_empty() {
                            self.tag_times.note(&found, converted.timestamp);
                            self.found.extend(found);
                            self.cached_tag_states = None;
                        }
                        let row = Arc::new(converted.clone());
                        for form in question_forms(std::slice::from_ref(&row)) {
                            self.forms.entry(form.id.clone()).or_insert(form);
                        }
                        self.asking.push((converted, self.turns));
                    }
                    self.invalidate_settled_cache();
                }
                _ => {}
            }
        }
    }

    fn invalidate_settled_cache(&mut self) {
        self.cached_settled_key = None;
        self.cached_open.clear();
        self.cached_entry_states.clear();
    }

    /// Every form and page asked, settled by the answers the transcript holds and `also_answered`,
    /// but for those the user took back.
    pub(super) fn settled(
        &self,
        also_answered: &[String],
    ) -> Vec<ghostex_gx_chat_core::transcript::open_questions::Asker> {
        let counts = |id: &&String| {
            self.taken_back.is_empty() || !self.taken_back.contains(&id.to_ascii_lowercase())
        };
        let answered: Vec<String> = self
            .answered
            .iter()
            .chain(also_answered)
            .filter(counts)
            .cloned()
            .collect();
        let back = |entry: &Found| matches!(entry, Found::Answers(id, _) if !counts(&id));
        if self.taken_back.is_empty() || !self.found.iter().any(back) {
            return settle_askers(&self.found, &answered);
        }
        let found: Vec<Found> = (self.found.iter())
            .filter(|entry| !back(entry))
            .cloned()
            .collect();
        settle_askers(&found, &answered)
    }

    /// Takes over which pages' answers are taken back now.
    pub(super) fn note_taken_back(&mut self, pages: Arc<HashSet<String>>) {
        if *self.taken_back != *pages {
            self.taken_back = pages;
            self.cached_tag_states = None;
            self.invalidate_settled_cache();
        }
    }

    /// The open forms and pages, given the answers waiting in the queue or sent from a page.
    #[allow(dead_code)]
    pub(super) fn open(
        &self,
        also_answered: &[String],
        forked_at: Option<i64>,
        page_answered: impl Fn(&str) -> bool,
    ) -> Vec<OpenAsker> {
        self.open_with(also_answered, forked_at, page_answered, &HashMap::new())
    }

    pub(super) fn open_with(
        &self,
        also_answered: &[String],
        forked_at: Option<i64>,
        page_answered: impl Fn(&str) -> bool,
        cli_withdrawn: &HashMap<String, i64>,
    ) -> Vec<OpenAsker> {
        let turn_of: HashMap<&str, usize> = self
            .asking
            .iter()
            .map(|(message, turn)| (message.id.as_str(), *turn))
            .collect();
        self.waiting_askers(also_answered, forked_at, page_answered, cli_withdrawn)
            .map(|asker| {
                let form = self.forms.get(&asker.id).cloned();
                let waiting_tags = if asker.withdrawn.is_empty() {
                    asker.tags.clone()
                } else {
                    asker.waiting_tags()
                };
                OpenAsker {
                    waiting: asker.waiting(form.as_ref()),
                    form,
                    latest_turn: turn_of.get(asker.message_id.as_str()) == Some(&self.turns),
                    tags: waiting_tags
                        .iter()
                        .map(|tag| tag.to_ascii_uppercase())
                        .collect(),
                    at: asker.at,
                    seen_only: asker.seen_only,
                    id: asker.id,
                    kind: asker.kind,
                    unpasted_published: false,
                }
            })
            .collect()
    }

    /// The forms and pages that wait on the user, with how each of their questions stands.
    fn waiting_askers(
        &self,
        also_answered: &[String],
        forked_at: Option<i64>,
        page_answered: impl Fn(&str) -> bool,
        cli_withdrawn: &HashMap<String, i64>,
    ) -> impl Iterator<Item = ghostex_gx_chat_core::transcript::open_questions::Asker> {
        let mut found = self.settled(also_answered);
        apply_cli_withdrawals(&mut found, cli_withdrawn);
        if let Some(forked_at) = forked_at {
            for asker in &mut found {
                asker.inherited = asker.at.is_some_and(|at| at < forked_at);
            }
        }
        for asker in &mut found {
            if asker.kind == AskerKind::Page && !asker.answered && page_answered(&asker.id) {
                asker.answered = true;
            }
        }
        // A tag answered on one copy is answered on every copy (gx-chat-core's `share_answers`).
        share_answers(&mut found);
        found
            .into_iter()
            .filter(|asker| !asker.answered && !asker.obsolete && !asker.inherited)
    }
}

/// A question form of a chat with those of its questions that still wait on the user.
pub(crate) struct OpenForm {
    pub(crate) form: QuestionForm,
    /// When the reply that asks it arrived (epoch ms), if the transcript says.
    pub(crate) asked_at: Option<i64>,
}

/// The question forms still open in a chat, oldest first, and the ids of all it ever asked. A
/// question the user answered in words, one the agent withdrew and one a later form or page asks
/// again are left out of their form. Blocking: it reads what the transcript added since the ledger
/// was last here, all of it when it never was ([`index_only`] does that ahead of a lock, and also
/// refreshes OpenCode's mirror on disk before the write lock; this call never asks OpenCode over
/// HTTP).
///
/// CDXC:Coordinators 2026-12-28 WHY:
/// It reads the transcript itself instead of taking the ledger the sweep keeps: the sweep drops the ledger of every chat that is not running, so the forms of a sleeping coordinator were gone in the middle of its move.
pub(crate) fn open_forms(
    state: &AppState,
    db: &rusqlite::Connection,
    session: &Value,
) -> Option<(Vec<OpenForm>, HashSet<String>)> {
    let project_id = session["projectId"].as_str()?;
    let session_id = session["sessionId"].as_str()?;
    let queued = queued_answers(db, project_id, session_id);
    let cli_withdrawn = read_withdrawn_tags(db, project_id, session_id);
    let (agent, path, version) = transcript_of(session, false)?;
    let entry = get_or_insert_ledger(crate::server::session_observer_key(project_id, session_id))?;
    let mut ledger = entry.lock().ok()?;
    let saved = saved_ledgers_dir(state);
    catch_up(&mut ledger, &path, &version, agent, Some(&saved));
    ledger.note_taken_back(crate::visual_pages::taken_back_pages(&state.paths.root_dir));
    let open = ledger
        .waiting_askers(
            &queued,
            forked_at(session),
            |id| crate::visual_pages::page_answered(&state.paths.root_dir, id),
            &cli_withdrawn,
        )
        .filter(|asker| asker.kind == AskerKind::Form)
        .filter_map(|asker| {
            let mut form = ledger.forms.get(&asker.id)?.clone();
            let waiting = asker.waiting_tags();
            form.questions.retain(|question| {
                question.tag.trim().is_empty()
                    || waiting
                        .iter()
                        .any(|tag| tag.trim().eq_ignore_ascii_case(question.tag.trim()))
            });
            Some(OpenForm {
                form,
                asked_at: asker.at,
            })
        })
        .filter(|open| open.form.error.is_empty() && !open.form.questions.is_empty())
        .collect();
    Some((open, ledger.forms.keys().cloned().collect()))
}

impl Ledger {
    /// Every tag the replies asked, uppercased, and whether its question is settled: answered (in
    /// the form, by a one-click link, from a page, by answers waiting in the queue, or in the
    /// user's own words after it was asked, gx-chat-core's `Found::Said`), skipped, withdrawn, or
    /// asked again and settled there.
    /// The board's Needs you items that name a tag read it (coordinators/board.rs
    /// `settle_answered_items`).
    pub(crate) fn tag_states(
        &self,
        also_answered: &[String],
        page_answered: impl Fn(&str) -> bool,
    ) -> HashMap<String, bool> {
        self.tag_outcomes(also_answered, page_answered)
            .into_iter()
            .map(|(tag, state)| (tag, state != TagState::Open))
            .collect()
    }

    /// [`Ledger::tag_states`] with how each settled: answered, skipped or withdrawn, so a work
    /// item's ask reads "Answered in the chat" only when the user answered it.
    pub(crate) fn tag_outcomes(
        &self,
        also_answered: &[String],
        page_answered: impl Fn(&str) -> bool,
    ) -> HashMap<String, TagState> {
        self.tag_outcomes_with(also_answered, page_answered, &HashMap::new())
    }

    pub(crate) fn tag_outcomes_with(
        &self,
        also_answered: &[String],
        page_answered: impl Fn(&str) -> bool,
        cli_withdrawn: &HashMap<String, i64>,
    ) -> HashMap<String, TagState> {
        let mut settled = self.settled(also_answered);
        apply_cli_withdrawals(&mut settled, cli_withdrawn);
        for asker in &mut settled {
            if asker.kind == AskerKind::Page && !asker.answered && page_answered(&asker.id) {
                asker.answered = true;
            }
        }
        share_answers(&mut settled);
        linkable_tags(&settled)
            .into_iter()
            .map(|tag| (tag.tag, tag.state))
            .collect()
    }
}

impl Ledger {
    /// The session's resource index as the transcript reads now: every form, page and chart, with
    /// the status the answers and withdrawals so far give each. `forked_at` leaves out what a fork
    /// inherited from its parent.
    #[allow(dead_code)]
    pub(crate) fn index(
        &self,
        also_answered: &[String],
        forked_at: Option<i64>,
        page_answered: impl Fn(&str) -> bool,
    ) -> Vec<ResourceEntry> {
        self.index_with(also_answered, forked_at, page_answered, &HashMap::new())
    }

    pub(super) fn compute_settled_entry_states(
        &self,
        also_answered: &[String],
        forked_at: Option<i64>,
        page_answered: impl Fn(&str) -> bool,
        cli_withdrawn: &HashMap<String, i64>,
    ) -> Vec<SettledEntryState> {
        let mut settled = self.settled(also_answered);
        apply_cli_withdrawals(&mut settled, cli_withdrawn);
        if let Some(forked_at) = forked_at {
            for asker in &mut settled {
                asker.inherited = asker.at.is_some_and(|at| at < forked_at);
            }
        }
        let partial_tags: HashMap<&str, Vec<String>> = settled
            .iter()
            .filter(|asker| !asker.answered && !asker.obsolete && !asker.withdrawn.is_empty())
            .map(|asker| (asker.id.as_str(), asker.waiting_tags()))
            .collect();
        let mut states = Vec::with_capacity(self.entries.len());
        for (entry_index, entry) in self.entries.iter().enumerate() {
            let Some(mut status) =
                ghostex_gx_chat_core::questions::resource_index::settled_status(entry, &settled)
            else {
                continue;
            };
            if entry.kind == "page" && status == "waiting" && page_answered(&entry.id) {
                status = "answered";
            }
            let tags_override = if status == "waiting" {
                partial_tags
                    .get(entry.id.as_str())
                    .filter(|remaining| !remaining.is_empty())
                    .cloned()
            } else {
                None
            };
            let answers_offset = if status == "answered" {
                self.answers_at.get(&entry.id).copied()
            } else {
                None
            };
            states.push(SettledEntryState {
                entry_index,
                status,
                tags_override,
                answers_offset,
            });
        }
        states
    }

    pub(super) fn materialize_settled_entries(
        &self,
        states: &[SettledEntryState],
    ) -> Vec<ResourceEntry> {
        states
            .iter()
            .filter_map(|state| {
                let mut entry = self.entries.get(state.entry_index)?.clone();
                entry.status = state.status.to_string();
                if let Some(ref tags) = state.tags_override {
                    entry.tags = tags.clone();
                }
                if state.status == "answered" {
                    entry.answers_offset = state.answers_offset;
                }
                Some(entry)
            })
            .collect()
    }

    pub(crate) fn index_with(
        &self,
        also_answered: &[String],
        forked_at: Option<i64>,
        page_answered: impl Fn(&str) -> bool,
        cli_withdrawn: &HashMap<String, i64>,
    ) -> Vec<ResourceEntry> {
        let states = self.compute_settled_entry_states(
            also_answered,
            forked_at,
            page_answered,
            cli_withdrawn,
        );
        self.materialize_settled_entries(&states)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asker(id: &str, waiting: usize) -> OpenAsker {
        OpenAsker {
            id: id.to_string(),
            kind: AskerKind::Page,
            form: None,
            waiting,
            latest_turn: true,
            tags: Vec::new(),
            at: None,
            seen_only: false,
            unpasted_published: false,
        }
    }

    #[test]
    fn for_later_questions_are_not_counted_and_never_notify() {
        let open = vec![asker("a", 2), asker("b", 3)];
        let newly = vec![asker("b", 3)];
        let later = vec!["b".to_string(), "answered-since".to_string()];
        let (counted, notify, still) = leave_out_later(open, newly, &later, &HashSet::new());
        assert_eq!(counted.iter().map(OpenAsker::count).sum::<usize>(), 2);
        assert!(notify.is_empty());
        assert_eq!(
            still,
            vec!["b".to_string()],
            "a mark whose question settled is forgotten"
        );
    }

    /// A snooze still running holds until its end even for a page this reading does not hold, so a
    /// refresh (a new turn, the sweep) never brings it back early; one whose end passed is not kept
    /// for that alone.
    #[test]
    fn a_running_snooze_is_kept_until_its_end_whatever_the_reading() {
        let later = vec!["unread-page".to_string(), "ended".to_string()];
        let until = json!({ "unread-page": now_ms() + 3_600_000, "ended": now_ms() - 1 });
        let snoozed = snoozes_running(Some(&until));
        let (_, _, still) = leave_out_later(Vec::new(), Vec::new(), &later, &snoozed);
        assert_eq!(still, vec!["unread-page".to_string()]);
    }

    /// A snooze with no end is read as still running, also by a gxserver started later.
    #[test]
    fn an_indefinite_snooze_of_a_form_never_ends() {
        let until = json!({ "form": snooze::INDEFINITE_MS });
        assert!(snoozes_running(Some(&until)).contains("form"));
        let session = json!({ "runtimeSettings": { LATER_KEY: ["form"], LATER_UNTIL_KEY: until } });
        let in_a_century = now_ms() + 100 * 365 * 86_400_000;
        assert_eq!(
            next_question_snooze_deadline_ms(&session, in_a_century),
            Some(snooze::INDEFINITE_MS)
        );
    }

    /// A page published to be marked seen (`awaitsSeen`, no questions) waits like a page that asks,
    /// as every client shows it, so its For later mark and snooze are kept.
    #[test]
    fn a_page_that_waits_to_be_seen_is_open() {
        let page = "```visual\n{\"page\":{\"title\":\"Report\",\"url\":\"http://127.0.0.1:1/visual/0123456789abcdef0123456789abcdef\",\"awaitsSeen\":true}}\n```";
        let mut ledger = Ledger::default();
        ledger.observe(vec![message("p", "assistant", 1, page)]);
        let open = ledger.open(&[], None, |_| false);
        assert_eq!(
            open.iter()
                .map(|asker| (asker.id.as_str(), asker.count()))
                .collect::<Vec<_>>(),
            vec![("0123456789abcdef0123456789abcdef", 1)]
        );
    }

    #[test]
    fn removed_questions_are_not_counted_and_never_notify() {
        let open = vec![asker("a", 2), asker("b", 3)];
        let newly = vec![asker("b", 3)];
        let (counted, notify) = leave_out_removed(open, newly, &["b".to_string()]);
        assert_eq!(counted.iter().map(OpenAsker::count).sum::<usize>(), 2);
        assert!(notify.is_empty());
    }

    #[test]
    fn the_removed_list_reads_from_the_session_record() {
        let session = json!({"runtimeSettings": {REMOVED_KEY: ["p1", 3, "f2"], LATER_KEY: ["x"]}});
        assert_eq!(
            removed_ids(&session),
            vec!["p1".to_string(), "f2".to_string()]
        );
        assert!(removed_ids(&json!({})).is_empty());
    }

    /// An opened page that waits only to be seen stays listed by the clients but leaves the count
    /// (`set_opened`, `refresh`).
    #[test]
    fn an_opened_page_leaves_the_count() {
        let session = json!({"runtimeSettings": {OPENED_KEY: ["p1", 3]}});
        assert_eq!(opened_ids(&session), vec!["p1".to_string()]);
        let status = |id: &str| OpenAsker {
            seen_only: true,
            ..asker(id, 1)
        };
        let open = vec![status("p1"), asker("f2", 2)];
        let (counted, notify) = leave_out_removed(open, vec![status("p1")], &opened_ids(&session));
        assert_eq!(counted.iter().map(OpenAsker::count).sum::<usize>(), 2);
        assert!(notify.is_empty());
        // Answered or withdrawn, it is forgotten.
        let opened = vec!["p1".to_string(), "gone".to_string()];
        assert_eq!(
            opened_still_open(&opened, &[status("p1")], &HashSet::new()),
            vec!["p1".to_string()]
        );
    }

    /// A page that asks keeps counting once opened: its opened mark (left from when it was filed
    /// as a status, or sent by an older phone) is forgotten.
    #[test]
    fn an_opened_page_that_asks_still_counts() {
        let opened = vec!["p1".to_string()];
        let still = opened_still_open(&opened, &[asker("p1", 8)], &HashSet::new());
        assert!(still.is_empty());
        let (counted, _) = leave_out_removed(vec![asker("p1", 8)], Vec::new(), &still);
        assert_eq!(counted.iter().map(OpenAsker::count).sum::<usize>(), 8);
    }

    #[test]
    fn the_later_list_reads_from_the_session_record() {
        let session = json!({"runtimeSettings": {LATER_KEY: ["p1", 3, "f2"]}});
        assert_eq!(
            later_ids(&session),
            vec!["p1".to_string(), "f2".to_string()]
        );
        assert!(later_ids(&json!({})).is_empty());
    }

    fn message(id: &str, role: &str, at: i64, text: &str) -> SessionChatMessage {
        serde_json::from_value(json!({
            "id": id, "role": role, "source": "transcript", "timestamp": at,
            "blocks": [{"type": "text", "text": text}],
        }))
        .expect("message")
    }

    fn form(tag: &str, title: &str) -> String {
        format!(
            "```questions\n{{\"title\":\"{title}\",\"questions\":[{{\"tag\":\"{tag}\",\"title\":\"{title}?\",\"choices\":[\"A\",\"B\"]}}]}}\n```"
        )
    }

    /// The ledger reads the whole transcript once, in batches (the backfill), and the index it
    /// gives covers every form, page and chart with the status the answers so far decide, however
    /// far back they are.
    #[test]
    fn the_ledger_indexes_every_resource_in_the_transcript() {
        let page = "```visual\n{\"page\":{\"title\":\"Notes\",\"url\":\"http://127.0.0.1:1/visual/0123456789abcdef0123456789abcdef\"}}\n```";
        let chart = "```visual\n{\"title\":\"Runs\",\"rows\":[{\"stats\":[{\"label\":\"Passed\",\"value\":3}]}]}\n```";
        let mut ledger = Ledger::default();
        let mut first = Vec::new();
        for n in 0..250 {
            first.push(message(
                &format!("a{n}"),
                "assistant",
                n,
                &form(&format!("Q{n}"), &format!("Title {n}")),
            ));
        }
        ledger.observe(first);
        ledger.observe(vec![
            message("p", "assistant", 300, page),
            message("c", "assistant", 301, chart),
            message("plain", "assistant", 302, "No fences here."),
        ]);
        let index = ledger.index(&[], None, |_| false);
        assert_eq!(
            index.len(),
            252,
            "250 forms, a page and a chart; the plain reply adds none"
        );
        assert!(index
            .iter()
            .filter(|e| e.kind == "form")
            .all(|e| e.status == "waiting"));
        let page_entry = index.iter().find(|e| e.kind == "page").unwrap();
        assert_eq!(
            (page_entry.title.as_str(), page_entry.status.as_str()),
            ("Notes", "other")
        );
        assert!(page_entry
            .url
            .as_deref()
            .is_some_and(|url| url.contains("/visual/")));
        assert_eq!(
            index
                .iter()
                .find(|e| e.kind == "chart")
                .map(|e| e.title.as_str()),
            Some("Runs")
        );
        // A queued answer settles a form; a fork leaves out what it inherited from its parent.
        let first_form = index.iter().find(|e| e.tags == ["Q0"]).unwrap().id.clone();
        let settled = ledger.index(&[first_form.clone()], None, |_| false);
        assert_eq!(
            settled.iter().find(|e| e.id == first_form).unwrap().status,
            "answered"
        );
        let forked = ledger.index(&[], Some(100), |_| false);
        assert!(forked
            .iter()
            .all(|e| e.kind != "form" || e.at_ms >= Some(100)));
    }

    /// A tag reads settled once its question is answered by a one-click link, a form, a page or the
    /// user's own words after it was asked, or withdrawn; a thread's report naming it, or words
    /// sent before it was asked, settle nothing. The board's Needs you items read this.
    #[test]
    fn questions_settle_by_link_form_withdrawal_and_plain_words() {
        use ghostex_gx_chat_core::transcript::inline_answers::inline_questions;
        use ghostex_gx_chat_core::transcript::question_forms::{answers_message, parse_form};
        let inline = "- Reformat the drive? [Yes](ghostex-answer:Q1) [No](ghostex-answer:Q1)";
        let fenced = form("Q2", "Collect audios");
        let mut ledger = Ledger::default();
        ledger.observe(vec![
            message("u0", "user", 0, "Q5: yes, before it was asked"),
            message("a1", "assistant", 1, inline),
            message("a2", "assistant", 2, &fenced),
            message("a3", "assistant", 3, &form("Q3", "Export prompts")),
            message("a4", "assistant", 4, &form("Q4", "Rename")),
            message("a5", "assistant", 5, &form("Q5", "Push")),
        ]);
        let states = ledger.tag_states(&[], |_| false);
        for tag in ["Q1", "Q2", "Q3", "Q4", "Q5"] {
            assert_eq!(states.get(tag), Some(&false), "{tag} waits");
        }
        assert_eq!(states.get("Q9"), None, "never asked");
        let link_form = inline_questions(inline)[0].form();
        let body = fenced
            .trim_start_matches("```questions\n")
            .trim_end_matches("\n```");
        let fenced_form = parse_form(body);
        ledger.observe(vec![
            // One click on an inline answer link.
            message("u1", "user", 6, &answers_message(&link_form, &json!({"Q1": "Yes"}))),
            // The form's Send.
            message("u2", "user", 7, &answers_message(&fenced_form, &json!({"Q2": "A"}))),
            // The agent withdraws Q3.
            message("a6", "assistant", 8, "```questions\n{\"withdraw\":[\"Q3\"]}\n```"),
            // A thread's report quoting Q5 is not the user's answer.
            message(
                "u3",
                "user",
                9,
                "Q5: B\n\nMessage from another agent\nAgent: Claude\nSession: Thread\nSession ID: G1\nAgent ID: claude\nAgent Session ID: x\nReply to: S1:P1:G1",
            ),
        ]);
        let states = ledger.tag_states(&[], |_| false);
        assert_eq!(states.get("Q1"), Some(&true), "inline link");
        assert_eq!(states.get("Q2"), Some(&true), "form");
        assert_eq!(states.get("Q3"), Some(&true), "withdrawn");
        assert_eq!(states.get("Q4"), Some(&false));
        assert_eq!(
            states.get("Q5"),
            Some(&false),
            "words before it was asked, a report"
        );
        // Q4 and Q5 still count toward the sidebar's question dot.
        let open = |ledger: &Ledger| -> usize {
            ledger
                .open(&[], None, |_| false)
                .iter()
                .map(OpenAsker::count)
                .sum()
        };
        assert_eq!(open(&ledger), 2);
        // The user answers in plain words.
        ledger.observe(vec![message("u4", "user", 10, "Q4: B\nQ5 yes")]);
        let states = ledger.tag_states(&[], |_| false);
        assert_eq!(states.get("Q4"), Some(&true), "plain chat");
        assert_eq!(states.get("Q5"), Some(&true), "plain chat");
        assert_eq!(open(&ledger), 0, "the dot clears too");
        let index = ledger.index(&[], None, |_| false);
        assert!(
            index.iter().all(|entry| entry.status != "waiting"),
            "Resources lists them answered"
        );
    }

    /// A one-click question asked in two replies and answered on the first copy (Q1652): the
    /// sidebar's count and the board's tag state read it answered, before and after the second ask.
    #[test]
    fn a_tag_answered_on_an_earlier_copy_settles_every_copy() {
        use ghostex_gx_chat_core::transcript::inline_answers::inline_questions;
        use ghostex_gx_chat_core::transcript::question_forms::answers_message;
        let first = "- Q1652: Include an iOS build?\n  - First I'd apply the crash fix.\n  - [Yes, build iOS too](ghostex-answer:Q1652) [No, Android only](ghostex-answer:Q1652)";
        let again = "- Q1652: Include an iOS build? It brings widgets. [Yes, build iOS too](ghostex-answer:Q1652) [No, Android only](ghostex-answer:Q1652)";
        let form = inline_questions(first)[0].form();
        let answer = answers_message(&form, &json!({"Q1652": "Yes, build iOS too"}));
        let mut ledger = Ledger::default();
        ledger.observe(vec![
            message("a1", "assistant", 1, first),
            message("u1", "user", 2, &answer),
            message("a2", "assistant", 3, again),
        ]);
        assert_eq!(ledger.tag_states(&[], |_| false).get("Q1652"), Some(&true));
        let open: usize = ledger
            .open(&[], None, |_| false)
            .iter()
            .map(OpenAsker::count)
            .sum();
        assert_eq!(open, 0);
    }

    fn claude_reply(id: &str, parent: &str, text: &str) -> String {
        json!({
            "type": "assistant", "uuid": id, "parentUuid": parent,
            "timestamp": "2026-11-07T10:00:01.000Z",
            "message": { "role": "assistant", "content": [{ "type": "text", "text": text }] },
        })
        .to_string()
    }

    fn claude_prompt(id: &str, parent: &str, text: &str) -> String {
        json!({
            "type": "user", "uuid": id, "parentUuid": parent,
            "timestamp": "2026-11-07T10:00:00.000Z",
            "message": { "role": "user", "content": text },
        })
        .to_string()
    }

    fn append_lines(path: &Path, lines: &[String]) {
        use std::io::Write;
        std::fs::OpenOptions::new()
            .append(true)
            .open(path)
            .unwrap()
            .write_all((lines.join("\n") + "\n").as_bytes())
            .unwrap();
    }

    /// Everything a ledger answers, for comparing two of them.
    fn readings(ledger: &Ledger) -> String {
        let mut open: Vec<_> = ledger
            .open(&[], None, |_| false)
            .into_iter()
            .map(|asker| (asker.id, asker.waiting, asker.latest_turn))
            .collect();
        open.sort();
        let mut tags: Vec<_> = ledger.tag_states(&[], |_| false).into_iter().collect();
        tags.sort();
        format!(
            "open {open:?}\ntags {tags:?}\nindex {:?}\nturns {} answered {:?} answers_at {:?} found {:?}",
            ledger.index(&[], None, |_| false),
            ledger.turns,
            ledger.answered,
            ledger.answers_at.iter().collect::<std::collections::BTreeMap<_, _>>(),
            ledger.found,
        )
    }

    fn caught_up(path: &Path, saved_dir: Option<&Path>) -> Ledger {
        let mut ledger = Ledger::default();
        let version = read_transcript_file_version(path).unwrap();
        catch_up(
            &mut ledger,
            path,
            &version,
            SessionChatTranscriptAgent::Claude,
            saved_dir,
        );
        ledger
    }

    fn restored(saved_dir: &Path, path: &Path) -> Option<Ledger> {
        Ledger::restore(
            saved_dir,
            path,
            &read_transcript_file_version(path).unwrap(),
        )
    }

    /// A gxserver start resumes a session's ledger from the copy the last run kept and reads only
    /// what the transcript grew by since, ending where a read from the start ends; a transcript
    /// rewritten, replaced or cut short since is read from the start.
    #[test]
    fn a_restart_resumes_the_ledger_from_its_kept_copy() {
        let dir = tempfile::tempdir().unwrap();
        let saved_dir = dir.path().join("saved");
        let path = dir.path().join("chat.jsonl");
        let first = [
            claude_prompt("u1", "root", "start"),
            claude_reply("a1", "u1", &form("Q1", "One")),
            claude_reply("a2", "a1", &form("Q2", "Two")),
            claude_prompt("u2", "a2", "Q1: A"),
            claude_reply(
                "a3",
                "u2",
                "```visual\n{\"title\":\"Runs\",\"rows\":[{\"stats\":[{\"label\":\"Passed\",\"value\":3}]}]}\n```",
            ),
        ];
        std::fs::write(&path, first.join("\n") + "\n").unwrap();
        let before = caught_up(&path, Some(&saved_dir));
        assert!(before.saved_at.is_some(), "the first read is kept");
        let kept = restored(&saved_dir, &path).expect("the kept copy reads back");
        assert_eq!(readings(&kept), readings(&before));

        // The chat grows while gxserver is down, with half a line at its end.
        append_lines(
            &path,
            &[
                claude_reply("a4", "a3", &form("Q3", "Three")),
                claude_prompt("u3", "a4", "Q2: B"),
            ],
        );
        let half = claude_reply("a5", "u3", &form("Q4", "Four"));
        {
            use std::io::Write;
            std::fs::OpenOptions::new()
                .append(true)
                .open(&path)
                .unwrap()
                .write_all(&half.as_bytes()[..half.len() / 2])
                .unwrap();
        }
        let mut resumed = restored(&saved_dir, &path).expect("an append keeps the copy");
        let version = read_transcript_file_version(&path).unwrap();
        catch_up(
            &mut resumed,
            &path,
            &version,
            SessionChatTranscriptAgent::Claude,
            None,
        );
        assert_eq!(readings(&resumed), readings(&caught_up(&path, None)));
        assert_eq!(
            resumed.incremental.line_start(),
            caught_up(&path, None).incremental.line_start()
        );

        // Rewritten in place (same file, other bytes), replaced by another file, cut short.
        let other = [
            claude_prompt("v1", "root", "other"),
            claude_reply("b1", "v1", &form("Q9", "Nine")),
        ]
        .join("\n")
            + "\n";
        let mut rewritten = other.clone();
        while (rewritten.len() as u64) < version.size {
            rewritten.push_str(&other);
        }
        caught_up(&path, Some(&saved_dir));
        std::fs::write(&path, &rewritten).unwrap();
        assert!(restored(&saved_dir, &path).is_none(), "rewritten in place");
        caught_up(&path, Some(&saved_dir));
        let replacement = dir.path().join("replacement.jsonl");
        std::fs::write(&replacement, &rewritten).unwrap();
        std::fs::rename(&replacement, &path).unwrap();
        assert!(restored(&saved_dir, &path).is_none(), "replaced");
        let full = caught_up(&path, Some(&saved_dir));
        assert_eq!(readings(&full), readings(&caught_up(&path, None)));
        std::fs::write(&path, &other).unwrap();
        assert!(restored(&saved_dir, &path).is_none(), "cut short");
    }

    /// The copy also counts after an update and after a start of the computer, which can give the
    /// disk another number; one of another format doesn't.
    #[test]
    fn a_kept_copy_counts_until_its_format_changes() {
        let dir = tempfile::tempdir().unwrap();
        let saved_dir = dir.path().join("saved");
        let path = dir.path().join("chat.jsonl");
        std::fs::write(&path, claude_reply("a1", "u1", &form("Q1", "One")) + "\n").unwrap();
        caught_up(&path, Some(&saved_dir));
        let mut version = read_transcript_file_version(&path).unwrap();
        let number = version.identity.rsplit(':').next().unwrap().to_string();
        version.identity = format!("another-disk:{number}");
        let restored = Ledger::restore(&saved_dir, &path, &version).expect("another disk number");
        assert_eq!(restored.identity, version.identity);
        version.identity = format!("another-disk:{number}1");
        assert!(Ledger::restore(&saved_dir, &path, &version).is_none());

        let file = saved_ledger_file(&saved_dir, &path);
        let mut kept: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        kept["format"] = json!(kept["format"].as_u64().unwrap() - 1);
        std::fs::write(&file, kept.to_string()).unwrap();
        assert!(self::restored(&saved_dir, &path).is_none());
    }

    #[test]
    fn the_kept_copy_keeps_its_format() {
        let dir = tempfile::tempdir().unwrap();
        let saved_dir = dir.path().join("saved");
        let path = dir.path().join("chat.jsonl");
        let rows = [
            claude_prompt("u1", "root", "start"),
            claude_reply("a1", "u1", &form("Q1", "One")),
            claude_reply(
                "a2",
                "a1",
                "- Q2: Two?\n  - [Yes](ghostex-answer:Q2) [No](ghostex-answer:Q2)",
            ),
            claude_prompt("u2", "a2", "Q1: A"),
            claude_reply(
                "a3",
                "u2",
                "```visual\n{\"title\":\"Runs\",\"rows\":[{\"stats\":[{\"label\":\"Passed\",\"value\":3}]}]}\n```",
            ),
            claude_reply(
                "a4",
                "a3",
                "```visual\n{\"title\":\"Page\",\"url\":\"https://example.com/p\",\"awaitsSeen\":true}\n```",
            ),
            claude_prompt("u3", "a4", &{
                use ghostex_gx_chat_core::transcript::inline_answers::inline_questions;
                use ghostex_gx_chat_core::transcript::question_forms::answers_message;
                let asked = "- Q3: Three? [Yes](ghostex-answer:Q3) [No](ghostex-answer:Q3)";
                answers_message(&inline_questions(asked)[0].form(), &json!({"Q3": "Yes"}))
            }),
        ];
        std::fs::write(&path, rows.join("\n") + "\n").unwrap();
        let mut ledger = Ledger::default();
        ledger.notified.insert("turn-1".to_string());
        catch_up(
            &mut ledger,
            &path,
            &read_transcript_file_version(&path).unwrap(),
            SessionChatTranscriptAgent::Claude,
            Some(&saved_dir),
        );
        let bytes = std::fs::read(saved_ledger_file(&saved_dir, &path)).unwrap();
        let mut kept: Value = serde_json::from_slice(&bytes).unwrap();
        // These two differ from run to run.
        kept["path"] = json!("");
        kept["identity"] = json!("");
        crate::transcript_incremental::assert_kept_format(
            "open-questions",
            u32::try_from(kept["format"].as_u64().unwrap()).unwrap(),
            &kept,
        );
    }

    /// A copy is rewritten only once the ledger read further, and at most once a minute.
    #[test]
    fn the_kept_copy_is_written_at_most_once_a_minute() {
        let dir = tempfile::tempdir().unwrap();
        let saved_dir = dir.path().join("saved");
        let path = dir.path().join("chat.jsonl");
        std::fs::write(&path, claude_reply("a1", "u1", &form("Q1", "One")) + "\n").unwrap();
        let mut ledger = caught_up(&path, Some(&saved_dir));
        let first = ledger.saved_offset;
        append_lines(&path, &[claude_reply("a2", "a1", &form("Q2", "Two"))]);
        let version = read_transcript_file_version(&path).unwrap();
        catch_up(
            &mut ledger,
            &path,
            &version,
            SessionChatTranscriptAgent::Claude,
            Some(&saved_dir),
        );
        assert_eq!(ledger.saved_offset, first, "within the minute");
        ledger.saved_at = Some(Instant::now() - SAVED_LEDGER_EVERY);
        catch_up(
            &mut ledger,
            &path,
            &version,
            SessionChatTranscriptAgent::Claude,
            Some(&saved_dir),
        );
        assert_eq!(ledger.saved_offset, version.size, "a minute later");
    }

    /// A gxserver start on a long chat: the ledger read from the start (before) against the
    /// kept copy plus the rows appended since (after). Run on a disposable copy of a real
    /// transcript (one row is appended, then cut off again):
    /// `GX_OPEN_QUESTIONS_BENCH_TRANSCRIPT=<copy.jsonl> cargo test --release --lib
    /// a_restart_on_a_long_chat -- --ignored --nocapture`
    #[test]
    #[ignore = "benchmark: needs GX_OPEN_QUESTIONS_BENCH_TRANSCRIPT, a disposable copy of a long Claude transcript"]
    fn a_restart_on_a_long_chat() {
        let path = PathBuf::from(std::env::var("GX_OPEN_QUESTIONS_BENCH_TRANSCRIPT").unwrap());
        let original_size = std::fs::metadata(&path).unwrap().len();
        let dir = tempfile::tempdir().unwrap();
        let saved_dir = dir.path().join("saved");
        let started = Instant::now();
        let full = caught_up(&path, None);
        let full_read = started.elapsed();
        let started = Instant::now();
        caught_up(&path, Some(&saved_dir));
        let with_save = started.elapsed();
        let saved_bytes = std::fs::metadata(saved_ledger_file(&saved_dir, &path))
            .unwrap()
            .len();
        append_lines(
            &path,
            &[claude_reply("bench-a", "bench-p", &form("Q99999", "Bench"))],
        );
        let started = Instant::now();
        let resumed = caught_up(&path, Some(&saved_dir));
        let restart = started.elapsed();
        let full_after = caught_up(&path, None);
        assert_eq!(readings(&resumed), readings(&full_after));
        eprintln!(
            "{:.1} MB, {} kept replies: a start reading from the first byte {:.0} ms (and {:.0} ms with the copy written); a start from the kept copy ({:.1} MB) {:.0} ms",
            original_size as f64 / 1_048_576.0,
            full.asking.len(),
            full_read.as_secs_f64() * 1000.0,
            with_save.as_secs_f64() * 1000.0,
            saved_bytes as f64 / 1_048_576.0,
            restart.as_secs_f64() * 1000.0,
        );
        std::fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .unwrap()
            .set_len(original_size)
            .unwrap();
    }
}
