//! Interactive Media Gen chat cards (`mediacard:<id>`):
//! 1. First use: which model comes first and which one if that fails, with room to type another.
//! 2. Which video model, with the price of each for this video.
//! 3. A picture, video or sound above the user's limits: make it, a cheaper model, or cancel.
//! 4. The first model failed and the second one is above the limits: use it, or cancel.
//!
//! Reuses `SessionChatInteractivePrompt::Question`, so Desktop, Web, and all existing phones
//! (11.2.1+) render and answer these cards with zero new card types. Answering is intercepted in
//! `server/src/session_chat_send/answer_http.rs` and never types into the agent's terminal.
//! Autopilot leaves them all to the user: they spend money. An agent never agrees to a price for
//! its own request (`agrees_to_price`).

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use rusqlite::{Transaction, TransactionBehavior};
use serde_json::{json, Map, Value};
use tokio::sync::oneshot;

use crate::domain::{DomainRepository, DomainStateError};
use crate::server::AppState;
use crate::session_chat_interactive::{
    parse_stored_session_chat_prompt, SessionChatInteractivePrompt, SessionChatQuestion,
    SessionChatQuestionOption, SessionChatQuestionSelection,
};
use crate::storage::open_gxserver_database;

use super::second_model::Limits;
use super::types::{about_dollars, dollars, CatalogModel, MediaKind, MediaProviderId, ModelRef};

pub(crate) const CARD_TIMEOUT: Duration = Duration::from_secs(15 * 60);
const RESHOW_EVERY: Duration = Duration::from_secs(10);
pub(crate) const TOOL_USE_PREFIX: &str = "mediacard:";
const CARD_TOOL_NAME: &str = "ghostex_media_gen";
/// What the id of a card that asks about a price starts with (2 to 4 above).
const PRICE_ID: &str = "price-";
const CANCEL: &str = "Cancel";

/// Raw answer returned from a waiting media card.
#[derive(Clone, Debug)]
pub(crate) enum CardReply {
    Answered(Vec<SessionChatQuestionSelection>),
    Cancelled,
    Expired,
    Restarting,
}

struct PendingCard {
    id: String,
    project_id: String,
    session_id: String,
    prompt: SessionChatInteractivePrompt,
    sender: Option<oneshot::Sender<CardReply>>,
}

static CARDS: Mutex<Vec<PendingCard>> = Mutex::new(Vec::new());
static WAITING_CARDS_GEN: AtomicU64 = AtomicU64::new(1);

pub(crate) fn waiting_cards_generation() -> u64 {
    WAITING_CARDS_GEN.load(Ordering::Acquire)
}

fn note_waiting_cards_changed() {
    WAITING_CARDS_GEN.fetch_add(1, Ordering::AcqRel);
}

fn with_cards<T>(f: impl FnOnce(&mut Vec<PendingCard>) -> T) -> T {
    f(&mut CARDS.lock().unwrap_or_else(PoisonError::into_inner))
}

fn is_waiting(card_id: &str) -> bool {
    with_cards(|cards| cards.iter().any(|c| c.id == card_id))
}

fn card_id_of(prompt: &SessionChatInteractivePrompt) -> Option<&str> {
    prompt.tool_use_id()?.strip_prefix(TOOL_USE_PREFIX)
}

pub(crate) fn is_media_card(prompt: &SessionChatInteractivePrompt) -> bool {
    card_id_of(prompt).is_some()
}

/// Whether this answer lets the price on `card` be spent: each one but a plain Cancel.
///
/// CDXC:MediaGen 2026-12-29 DECISION:
/// User, asked who may say yes to a price above their limit, "Only me" or "My agents too": "My agents too", which read "A coordinator or another chat's agent can agree to the price for you. An agent still can't agree to its own request." So these cards follow the rule for other sessions' cards (CDXC:Security 2026-11-08 in security/policy.rs).
fn agrees_to_price(
    card: &SessionChatInteractivePrompt,
    selections: &[SessionChatQuestionSelection],
) -> bool {
    let SessionChatInteractivePrompt::Question { questions, .. } = card else {
        return false;
    };
    if !card_id_of(card).is_some_and(|id| id.starts_with(PRICE_ID)) {
        return false;
    }
    let picked = selections
        .first()
        .filter(|first| {
            first
                .other
                .as_deref()
                .is_none_or(|typed| typed.trim().is_empty())
        })
        .and_then(|first| first.indices.first())
        .and_then(|index| questions.first()?.options.get(*index));
    picked.is_none_or(|option| option.label != CANCEL)
}

pub(crate) fn waiting_card(session: &Value) -> Option<String> {
    let stored = crate::agents::session_chat_prompt_setting(session)
        .as_deref()
        .and_then(parse_stored_session_chat_prompt)?;
    let card_id = card_id_of(&stored)?;
    is_waiting(card_id).then(|| format!("{TOOL_USE_PREFIX}{card_id}"))
}

fn set_session_prompt(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    prompt: Option<&SessionChatInteractivePrompt>,
    clear_only: Option<&str>,
) {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return;
    };
    let server_id = state.metadata.server_id.as_str();
    let updated = {
        let Ok(transaction) = Transaction::new_unchecked(&db, TransactionBehavior::Immediate)
        else {
            return;
        };
        let repository = DomainRepository::new(&transaction, server_id);
        let Ok(Some(session)) = repository.get_session(project_id, session_id) else {
            return;
        };
        let stored = crate::agents::session_chat_prompt_setting(&session)
            .as_deref()
            .and_then(parse_stored_session_chat_prompt);
        let stored_card = stored.as_ref().and_then(card_id_of).map(str::to_string);
        if let Some(card_id) = clear_only {
            if stored_card.as_deref() != Some(card_id) {
                return;
            }
        } else if stored.is_some() {
            let Some(stored_card) = stored_card else {
                return;
            };
            let replacing_itself = prompt.and_then(card_id_of) == Some(stored_card.as_str());
            if !replacing_itself && is_waiting(&stored_card) {
                return;
            }
        }
        let mut runtime = session
            .get("runtimeSettings")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let activity = runtime
            .entry("agentActivity".to_string())
            .or_insert_with(|| json!({}));
        let Some(activity) = activity.as_object_mut() else {
            return;
        };
        match prompt {
            Some(prompt) => {
                activity.insert(
                    "sessionChatPrompt".to_string(),
                    Value::String(serde_json::to_string(prompt).unwrap_or_default()),
                );
            }
            None => {
                activity.remove("sessionChatPrompt");
            }
        }
        let mut update = Map::new();
        update.insert("projectId".to_string(), json!(project_id));
        update.insert("sessionId".to_string(), json!(session_id));
        update.insert("runtimeSettings".to_string(), Value::Object(runtime));
        let Ok(updated) = repository.update_session(&update) else {
            return;
        };
        if transaction.commit().is_err() {
            return;
        }
        updated
    };
    let repository = DomainRepository::new(&db, server_id);
    crate::session_chat_interactive::emit_session_chat_prompt_state_frame(state, &updated);
    let _ = crate::server::schedule_presentation_session_delta(
        state,
        &db,
        &repository,
        project_id,
        session_id,
    );
}

fn show_next(state: &AppState, project_id: &str, session_id: &str) {
    let next = with_cards(|cards| {
        cards
            .iter()
            .find(|c| c.project_id == project_id && c.session_id == session_id)
            .map(|c| c.prompt.clone())
    });
    if let Some(prompt) = next {
        set_session_prompt(state, project_id, session_id, Some(&prompt), None);
    }
}

fn finish(state: &AppState, card_id: &str, reply: CardReply) {
    let card = with_cards(|cards| {
        let index = cards.iter().position(|c| c.id == card_id)?;
        let removed = cards.remove(index);
        note_waiting_cards_changed();
        Some(removed)
    });
    let Some(mut card) = card else {
        return;
    };
    if let Some(sender) = card.sender.take() {
        let _ = sender.send(reply);
    }
    set_session_prompt(
        state,
        &card.project_id,
        &card.session_id,
        None,
        Some(&card.id),
    );
    show_next(state, &card.project_id, &card.session_id);
}

struct WaitGuard {
    state: Arc<AppState>,
    card_id: String,
}

impl Drop for WaitGuard {
    fn drop(&mut self) {
        if !is_waiting(&self.card_id) {
            return;
        }
        let state = self.state.clone();
        let card_id = self.card_id.clone();
        std::thread::spawn(move || finish(&state, &card_id, CardReply::Cancelled));
    }
}

async fn ask_questions(
    state: &Arc<AppState>,
    project_id: &str,
    session_id: &str,
    questions: Vec<SessionChatQuestion>,
    asks_about_price: bool,
) -> CardReply {
    let mut shutdown = state.shutdown_tx.subscribe();
    let id = format!(
        "{}{}",
        if asks_about_price { PRICE_ID } else { "" },
        uuid::Uuid::new_v4()
    );
    let prompt = SessionChatInteractivePrompt::Question {
        questions,
        tool_use_id: Some(format!("{TOOL_USE_PREFIX}{id}")),
    };
    let (sender, mut receiver) = oneshot::channel();
    with_cards(|cards| {
        cards.push(PendingCard {
            id: id.clone(),
            project_id: project_id.to_string(),
            session_id: session_id.to_string(),
            prompt,
            sender: Some(sender),
        });
        note_waiting_cards_changed();
    });
    let _guard = WaitGuard {
        state: state.clone(),
        card_id: id.clone(),
    };
    let show = {
        let state = state.clone();
        let (p, s) = (project_id.to_string(), session_id.to_string());
        move || show_next(&state, &p, &s)
    };
    let _ = tokio::task::spawn_blocking(show.clone()).await;
    let deadline = tokio::time::Instant::now() + CARD_TIMEOUT;
    loop {
        let wake = (tokio::time::Instant::now() + RESHOW_EVERY).min(deadline);
        let waited = tokio::select! {
            waited = tokio::time::timeout_at(wake, &mut receiver) => waited,
            _ = shutdown.recv() => {
                let state = state.clone();
                let id = id.clone();
                let _ = tokio::task::spawn_blocking(move || finish(&state, &id, CardReply::Restarting)).await;
                return CardReply::Restarting;
            }
        };
        match waited {
            Ok(Ok(reply)) => return reply,
            Ok(Err(_)) => return CardReply::Cancelled,
            Err(_) if tokio::time::Instant::now() >= deadline => {
                let state = state.clone();
                let id = id.clone();
                let _ =
                    tokio::task::spawn_blocking(move || finish(&state, &id, CardReply::Expired))
                        .await;
                return CardReply::Expired;
            }
            Err(_) => {
                let _ = tokio::task::spawn_blocking(show.clone()).await;
            }
        }
    }
}

/// Intercepts `answerSessionChatPrompt` when the session is showing a `mediacard:<id>` card.
/// `own_call`: the session whose request waits on the card sent this answer itself.
pub(crate) fn answer_from_chat(
    state: &AppState,
    session: &Value,
    params: &Map<String, Value>,
    own_call: bool,
) -> Option<Result<Value, DomainStateError>> {
    if params.get("kind").and_then(Value::as_str) != Some("question") {
        return None;
    }
    let stored = crate::agents::session_chat_prompt_setting(session)
        .as_deref()
        .and_then(parse_stored_session_chat_prompt)?;
    let card_id = card_id_of(&stored)?.to_string();
    if let Some(answered) = params
        .get("toolUseId")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
    {
        if Some(answered) != stored.tool_use_id() {
            return Some(Err(DomainStateError::bad_request(
                "That Media Gen prompt changed before your answer arrived. Check the chat again.",
            )));
        }
    }
    let project_id = session.get("projectId").and_then(Value::as_str)?;
    let session_id = session.get("sessionId").and_then(Value::as_str)?;
    if !is_waiting(&card_id) {
        set_session_prompt(state, project_id, session_id, None, Some(&card_id));
        show_next(state, project_id, session_id);
        return Some(Ok(json!({ "answered": true })));
    }
    let selections: Vec<SessionChatQuestionSelection> = params
        .get("selections")
        .cloned()
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default();
    if own_call && agrees_to_price(&stored, &selections) {
        return Some(Err(DomainStateError {
            code: "forbidden",
            message: "Only the user can agree to this price. You may cancel it or wait. Tell the user the card is there; never agree for them.".to_string(),
        }));
    }
    finish(state, &card_id, CardReply::Answered(selections));
    Some(Ok(json!({ "answered": true })))
}

/// Resolves a user's selection (option index OR custom typed text) into a `ModelRef`.
fn resolve_picked_model(
    sel: Option<&SessionChatQuestionSelection>,
    options: &[CatalogModel],
    fallback_provider: Option<MediaProviderId>,
) -> Option<ModelRef> {
    let sel = sel?;
    if let Some(custom) = sel
        .other
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if custom.eq_ignore_ascii_case("none") || custom.eq_ignore_ascii_case("cancel") {
            return None;
        }
        if let Some(parsed) = ModelRef::parse(custom, fallback_provider) {
            return Some(parsed);
        }
        // Fuzzy match against available option labels or model IDs when user writes a natural name
        // like "nano banana", "flux schnell", "kling pro", "veo fast", "codex", "antigravity".
        let lower = custom.to_ascii_lowercase();
        if let Some(found) = options.iter().find(|m| {
            m.id.to_ascii_lowercase().contains(&lower)
                || m.label.to_ascii_lowercase().contains(&lower)
                || m.spec.to_ascii_lowercase().contains(&lower)
                || m.provider.id().eq_ignore_ascii_case(&lower)
        }) {
            return Some(ModelRef::new(found.provider, &found.id));
        }
        // Fallback: attach to first available direct API provider if user typed a raw model slug.
        let prov = fallback_provider
            .or_else(|| options.first().map(|m| m.provider))
            .unwrap_or(MediaProviderId::Openrouter);
        return Some(ModelRef::new(prov, custom));
    }
    let idx = *sel.indices.first()?;
    options.get(idx).map(|m| ModelRef::new(m.provider, &m.id))
}

/// Outcome of the unset-defaults Main + Secondary picker card.
pub(crate) struct DefaultPickOutcome {
    pub primary: ModelRef,
    pub secondary: Option<ModelRef>,
}

/// Shows an interactive 2-question card letting the user pick Main + Secondary (fallback) models
/// (or type what they want!) when no default is configured yet. `what` is "a picture" or "music";
/// without `remember` the usual model stays the usual one.
pub(crate) async fn ask_default_models(
    state: &Arc<AppState>,
    project_id: &str,
    session_id: &str,
    what: &str,
    remember: bool,
    options: &[CatalogModel],
) -> Result<DefaultPickOutcome, String> {
    let capped: Vec<CatalogModel> = options.iter().take(6).cloned().collect();
    if capped.is_empty() {
        return Err(format!(
            "Nothing is set up for {what} yet. The user can sign in to Codex or Antigravity, or add a key, in Settings > Media Gen."
        ));
    }

    let primary_opts: Vec<SessionChatQuestionOption> = capped
        .iter()
        .map(|m| SessionChatQuestionOption {
            label: m.label.clone(),
            description: Some(format!(
                "{} · {} · {}",
                m.price_label, m.quality_tier, m.notes
            )),
            preview: None,
        })
        .collect();

    let mut secondary_opts: Vec<SessionChatQuestionOption> = capped
        .iter()
        .map(|m| SessionChatQuestionOption {
            label: m.label.clone(),
            description: Some(m.price_label.clone()),
            preview: None,
        })
        .collect();
    secondary_opts.push(SessionChatQuestionOption {
        label: "None".to_string(),
        description: Some("Stop when the first one can't make it.".to_string()),
        preview: None,
    });

    let rec_primary = capped.iter().position(|m| m.recommended).unwrap_or(0);
    let rec_secondary = if capped.len() > 1 {
        if rec_primary == 0 {
            1
        } else {
            0
        }
    } else {
        capped.len()
    };

    let questions = vec![
        SessionChatQuestion {
            question: if remember {
                format!(
                    "Which model should make {what}? Ghostex remembers it. You can also type a provider:model."
                )
            } else {
                format!(
                    "The model you picked can't make {what}. Which one should make it this time? You can also type a provider:model."
                )
            },
            header: Some("First".to_string()),
            multi_select: false,
            allow_custom: Some(true),
            tool_name: Some(CARD_TOOL_NAME.to_string()),
            recommended: Some(rec_primary),
            preview_layout: false,
            options: primary_opts,
        },
        SessionChatQuestion {
            question: "And if that one fails?".to_string(),
            header: Some("If that fails".to_string()),
            multi_select: false,
            allow_custom: Some(true),
            tool_name: Some(CARD_TOOL_NAME.to_string()),
            recommended: Some(rec_secondary),
            preview_layout: false,
            options: secondary_opts,
        },
    ];

    match ask_questions(state, project_id, session_id, questions, false).await {
        CardReply::Answered(selections) => {
            let primary = resolve_picked_model(selections.first(), &capped, None)
                .ok_or_else(|| "Media generation cancelled (no model picked).".to_string())?;
            let secondary = match selections.get(1) {
                Some(sel) if sel.other.is_none() && sel.indices.first() == Some(&capped.len()) => {
                    None
                }
                other => resolve_picked_model(other, &capped, None).filter(|sec| sec != &primary),
            };
            Ok(DefaultPickOutcome { primary, secondary })
        }
        CardReply::Cancelled => Err("Media generation cancelled.".to_string()),
        CardReply::Expired => {
            Err("Timed out waiting for you to pick a Media Gen model.".to_string())
        }
        CardReply::Restarting => {
            Err("Ghostex restarted while waiting for your Media Gen model pick.".to_string())
        }
    }
}

/// Outcome of the Video model picker card (with OpenRouter / fal.ai / Google AI Studio options).
pub(crate) struct VideoPickOutcome {
    pub model: ModelRef,
    pub save_as_default: bool,
}

/// Shows an interactive card comparing real video models across configured OpenRouter, fal.ai,
/// and Google AI Studio providers with estimated cost for this clip's duration & resolution.
pub(crate) async fn ask_video_model(
    state: &Arc<AppState>,
    project_id: &str,
    session_id: &str,
    prompt: &str,
    duration_secs: u32,
    resolution: &str,
    options: &[CatalogModel],
    today_spend: Option<f64>,
    daily_cap: f64,
) -> Result<VideoPickOutcome, String> {
    let capped: Vec<CatalogModel> = options.iter().take(7).cloned().collect();
    if capped.is_empty() {
        return Err(
            "Nothing is set up for video yet. The user can add an OpenRouter, fal.ai or Google AI Studio key in Settings > Media Gen."
                .to_string(),
        );
    }

    let prompt_snippet: String = prompt.chars().take(90).collect();
    let mut model_opts: Vec<SessionChatQuestionOption> = capped
        .iter()
        .map(|m| {
            let est = m.estimate_cost_usd(MediaKind::Video, Some(duration_secs), Some(resolution));
            let cap_warn = if today_spend.is_some_and(|spent| spent + est > daily_cap) {
                format!(" · over your {} a day", dollars(daily_cap))
            } else {
                String::new()
            };
            SessionChatQuestionOption {
                label: format!("{} · {}", m.label, about_dollars(est)),
                description: Some(format!(
                    "{} ({duration_secs}s {resolution}) · {}{cap_warn}",
                    m.quality_tier, m.notes
                )),
                preview: None,
            }
        })
        .collect();
    model_opts.push(SessionChatQuestionOption {
        label: CANCEL.to_string(),
        description: Some("No video is made and nothing is spent.".to_string()),
        preview: None,
    });

    let rec = capped.iter().position(|m| m.recommended).unwrap_or(0);
    let spent = match today_spend {
        Some(spent) => format!(
            "You have spent {} of {} today.",
            dollars(spent),
            dollars(daily_cap)
        ),
        None => "Ghostex can't read what was spent today.".to_string(),
    };
    let questions = vec![
        SessionChatQuestion {
            question: format!(
                "Which model should make this video? \"{prompt_snippet}\" ({duration_secs} s, {resolution}). {spent} You can also type a provider:model."
            ),
            header: Some("Video model".to_string()),
            multi_select: false,
            allow_custom: Some(true),
            tool_name: Some(CARD_TOOL_NAME.to_string()),
            recommended: Some(rec),
            preview_layout: false,
            options: model_opts,
        },
        SessionChatQuestion {
            question: "Use this model for the next videos too?".to_string(),
            header: Some("Next time".to_string()),
            multi_select: false,
            allow_custom: Some(false),
            tool_name: Some(CARD_TOOL_NAME.to_string()),
            recommended: Some(0),
            preview_layout: false,
            options: vec![
                SessionChatQuestionOption {
                    label: "Ask me each time".to_string(),
                    description: Some("Videos differ a lot in price and quality.".to_string()),
                    preview: None,
                },
                SessionChatQuestionOption {
                    label: "Use it from now on".to_string(),
                    description: Some("You can change it in Settings > Media Gen.".to_string()),
                    preview: None,
                },
            ],
        },
    ];

    match ask_questions(state, project_id, session_id, questions, true).await {
        CardReply::Answered(selections) => {
            if selections
                .first()
                .is_some_and(|s| s.other.is_none() && s.indices.first() == Some(&capped.len()))
            {
                return Err("Video generation cancelled by user.".to_string());
            }
            let model = resolve_picked_model(selections.first(), &capped, None)
                .ok_or_else(|| "Video generation cancelled.".to_string())?;
            let save_as_default =
                selections.get(1).and_then(|s| s.indices.first().copied()) == Some(1);
            Ok(VideoPickOutcome {
                model,
                save_as_default,
            })
        }
        CardReply::Cancelled => Err("Video generation cancelled.".to_string()),
        CardReply::Expired => Err("Timed out waiting for your video model pick.".to_string()),
        CardReply::Restarting => {
            Err("Ghostex restarted while waiting for your video model pick.".to_string())
        }
    }
}

pub(crate) enum SpendDecision {
    Approve,
    SwitchTo(ModelRef),
    Cancel,
}

/// Asks before a picture, video or sound that is above the user's limits, and offers a cheaper model.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn ask_spend_approval(
    state: &Arc<AppState>,
    project_id: &str,
    session_id: &str,
    kind: MediaKind,
    model: &CatalogModel,
    est_cost: f64,
    limits: &Limits,
    prompt: &str,
    cheaper: Option<(&CatalogModel, f64)>,
) -> Result<SpendDecision, String> {
    let prompt_snippet: String = prompt.chars().take(90).collect();
    let mut options = vec![SessionChatQuestionOption {
        label: format!("Make It for {}", about_dollars(est_cost)),
        description: Some(format!("{}: \"{prompt_snippet}\"", model.maker())),
        preview: None,
    }];
    let switch_index = if let Some((alt, alt_cost)) = cheaper {
        options.push(SessionChatQuestionOption {
            label: if alt.included_in_plan {
                format!("Use {}", alt.maker())
            } else {
                format!("Use {} for {}", alt.maker(), about_dollars(alt_cost))
            },
            description: Some(if alt.included_in_plan {
                "In your plan, costs nothing extra.".to_string()
            } else {
                alt.quality_tier.clone()
            }),
            preview: None,
        });
        Some(1usize)
    } else {
        None
    };
    options.push(cancel_option(kind));

    let questions = vec![SessionChatQuestion {
        question: format!(
            "Make this {} for {}? {}",
            kind.noun(),
            about_dollars(est_cost),
            limits.reason(est_cost)
        ),
        header: Some("Media Gen".to_string()),
        multi_select: false,
        allow_custom: Some(false),
        tool_name: Some(CARD_TOOL_NAME.to_string()),
        recommended: Some(if switch_index.is_some() { 1 } else { 0 }),
        preview_layout: false,
        options,
    }];

    match ask_questions(state, project_id, session_id, questions, true).await {
        CardReply::Answered(selections) => {
            match selections.first().and_then(|s| s.indices.first().copied()) {
                Some(0) => Ok(SpendDecision::Approve),
                idx if idx == switch_index => {
                    if let Some((alt, _)) = cheaper {
                        Ok(SpendDecision::SwitchTo(ModelRef::new(
                            alt.provider,
                            &alt.id,
                        )))
                    } else {
                        Ok(SpendDecision::Cancel)
                    }
                }
                _ => Ok(SpendDecision::Cancel),
            }
        }
        CardReply::Cancelled | CardReply::Expired | CardReply::Restarting => Err(format!(
            "The user didn't answer whether {} may make this {} for {}, so nothing was made and nothing was spent.",
            model.maker(),
            kind.noun(),
            about_dollars(est_cost)
        )),
    }
}

fn cancel_option(kind: MediaKind) -> SessionChatQuestionOption {
    SessionChatQuestionOption {
        label: CANCEL.to_string(),
        description: Some(format!("No {} is made and nothing is spent.", kind.noun())),
        preview: None,
    }
}

/// The first model couldn't make it and the second one is above the user's limits. Only their
/// "Use It" is a yes: no answer, or a restart, spends nothing.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn ask_second_model(
    state: &Arc<AppState>,
    project_id: &str,
    session_id: &str,
    kind: MediaKind,
    failed: &str,
    second: &CatalogModel,
    cost: f64,
    limits: &Limits,
) -> Result<bool, String> {
    let questions = vec![SessionChatQuestion {
        question: format!("{failed} couldn't make it. {}", limits.offer(second, cost)),
        header: Some("Media Gen".to_string()),
        multi_select: false,
        allow_custom: Some(false),
        tool_name: Some(CARD_TOOL_NAME.to_string()),
        recommended: Some(0),
        preview_layout: false,
        options: vec![
            SessionChatQuestionOption {
                label: if second.price_is_a_guess {
                    "Use It".to_string()
                } else {
                    format!("Use It for {}", about_dollars(cost))
                },
                description: Some(second.maker()),
                preview: None,
            },
            SessionChatQuestionOption {
                label: CANCEL.to_string(),
                description: Some(format!("No {} is made.", kind.noun())),
                preview: None,
            },
        ],
    }];
    match ask_questions(state, project_id, session_id, questions, true).await {
        CardReply::Answered(selections) => Ok(selections
            .first()
            .and_then(|s| s.indices.first().copied())
            == Some(0)),
        CardReply::Cancelled | CardReply::Expired | CardReply::Restarting => Err(format!(
            "{failed} couldn't make it, and the user didn't answer whether {} may, so it wasn't used.",
            second.maker()
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audit::{with_caller, Caller};
    use crate::security::{Principal, SessionRole};
    use crate::server::tests::helpers::test_app_state;

    /// A chat whose request waits on the second model's price.
    struct Asked {
        state: Arc<AppState>,
        project: String,
        session: String,
        answer: tokio::task::JoinHandle<Result<bool, String>>,
        _temp: tempfile::TempDir,
    }

    impl Asked {
        async fn new() -> Self {
            let temp = tempfile::tempdir().expect("temp dir");
            let state = test_app_state(crate::paths::get_gxserver_paths(Some(
                temp.path().to_path_buf(),
            )));
            let (project, session) = {
                let db = open_gxserver_database(&state.paths).expect("db");
                let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
                let project = repository
                    .create_project(
                        json!({ "name": "Pictures", "path": temp.path() })
                            .as_object()
                            .expect("params"),
                    )
                    .expect("project")["projectId"]
                    .as_str()
                    .expect("id")
                    .to_string();
                let session = repository
                    .create_session(
                        json!({
                            "projectId": project, "kind": "agent", "agentId": "claude",
                            "title": "Draw", "lifecycleState": "running",
                            "runtimeSettings": { "agentName": "claude" },
                        })
                        .as_object()
                        .expect("params"),
                        false,
                    )
                    .expect("session")["sessionId"]
                    .as_str()
                    .expect("id")
                    .to_string();
                (project, session)
            };
            let answer = tokio::spawn({
                let (state, project, session) = (state.clone(), project.clone(), session.clone());
                async move {
                    let spec = "openrouter:google/gemini-3.1-flash-image-preview";
                    let second = crate::media::catalog::lookup_or_synthesize(
                        &ModelRef::parse(spec, None).expect("a known service"),
                        MediaKind::Image,
                    );
                    let limits = Limits {
                        ask_above: 0.25,
                        a_day: 5.0,
                        spent_today: Some(0.0),
                        running: 0.0,
                    };
                    ask_second_model(
                        &state,
                        &project,
                        &session,
                        MediaKind::Image,
                        "Codex",
                        &second,
                        0.4,
                        &limits,
                    )
                    .await
                }
            });
            let asked = Self {
                state,
                project,
                session,
                answer,
                _temp: temp,
            };
            for _ in 0..100 {
                if asked.waits() {
                    return asked;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            panic!("the card never showed");
        }

        fn row(&self) -> Value {
            let db = open_gxserver_database(&self.state.paths).expect("db");
            DomainRepository::new(&db, self.state.metadata.server_id.as_str())
                .get_session(&self.project, &self.session)
                .expect("read")
                .expect("session")
        }

        fn waits(&self) -> bool {
            waiting_card(&self.row()).is_some()
        }

        /// Presses the button at `position`; whether the press was taken.
        async fn press(&self, caller: Option<&Principal>, position: usize) -> bool {
            crate::session_chat_send::handle_answer_session_chat_prompt_http(
                &self.state,
                caller,
                "/api/answerSessionChatPrompt".to_string(),
                uuid::Uuid::new_v4().to_string(),
                &json!({ "params": {
                    "projectId": self.project, "sessionId": self.session, "kind": "question",
                    "selections": [{ "indices": [position] }],
                } }),
            )
            .await
            .response
            .status()
            .is_success()
        }

        fn agent(&self) -> Principal {
            Principal::Session {
                project_id: self.project.clone(),
                session_id: self.session.clone(),
                role: SessionRole::Agent,
            }
        }
    }

    fn user() -> Principal {
        Principal::Owner {
            device_id: "desk".to_string(),
        }
    }

    /// It would spend the user's money without their yes.
    #[tokio::test(flavor = "multi_thread")]
    async fn an_agents_yes_to_its_own_price_is_refused_and_the_users_is_taken() {
        let asked = Asked::new().await;
        assert!(!asked.press(Some(&asked.agent()), 0).await);
        let from_inside = Caller::SharedToken {
            claimed_session: Some(format!("S7k:{}:{}", asked.project, asked.session)),
        };
        assert!(!with_caller(from_inside, asked.press(Some(&Principal::LocalAgent), 0)).await);
        assert!(asked.waits(), "the card still asks the user");

        assert!(asked.press(Some(&user()), 0).await);
        assert_eq!(asked.answer.await.expect("asked"), Ok(true));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_agent_may_cancel_its_own_price() {
        let asked = Asked::new().await;
        assert!(asked.press(Some(&asked.agent()), 1).await);
        assert_eq!(asked.answer.await.expect("asked"), Ok(false));
    }
}
