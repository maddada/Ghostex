//! Interactive Media Gen chat cards (`mediacard:<id>`):
//! 1. First-use / unset default model picker (Main + Secondary fallback, with custom text input).
//! 2. Video model picker showing options across OpenRouter, fal.ai & Google AI Studio with prices.
//! 3. Paid spend-cap confirmation card (Approve once / Switch to cheaper / Cancel).
//!
//! Reuses `SessionChatInteractivePrompt::Question`, so Desktop, Web, and all existing phones
//! (11.2.1+) render and answer these cards with zero new card types. Answering is intercepted in
//! `server/src/session_chat_send/answer_http.rs` and never types into the agent's terminal.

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

use super::types::{CatalogModel, MediaKind, MediaProviderId, ModelRef};

pub(crate) const CARD_TIMEOUT: Duration = Duration::from_secs(15 * 60);
const RESHOW_EVERY: Duration = Duration::from_secs(10);
pub(crate) const TOOL_USE_PREFIX: &str = "mediacard:";
const CARD_TOOL_NAME: &str = "ghostex_media_gen";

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
        Some(cards.remove(index))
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
) -> CardReply {
    let mut shutdown = state.shutdown_tx.subscribe();
    let id = uuid::Uuid::new_v4().to_string();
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
        })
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
pub(crate) fn answer_from_chat(
    state: &AppState,
    session: &Value,
    params: &Map<String, Value>,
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
/// (or type what they want!) when no default is configured yet. `what` is what gets made; without
/// `saved` the usual model stays as it is and the pick counts once.
pub(crate) async fn ask_default_models(
    state: &Arc<AppState>,
    project_id: &str,
    session_id: &str,
    what: &str,
    saved: bool,
    options: &[CatalogModel],
) -> Result<DefaultPickOutcome, String> {
    let capped: Vec<CatalogModel> = options.iter().take(6).cloned().collect();
    if capped.is_empty() {
        return Err(format!(
            "No providers are ready for {what} yet. Open Settings > Media Gen to add an API key or enable Antigravity/Codex."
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
            description: Some(format!("Fallback if main fails · {}", m.price_label)),
            preview: None,
        })
        .collect();
    secondary_opts.push(SessionChatQuestionOption {
        label: "None (no automatic fallback)".to_string(),
        description: Some("Stop and show the error if the main model fails.".to_string()),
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
            question: if saved {
                format!(
                    "Pick your main {what} model (saved as your default on the main computer — or type any provider:model you want)"
                )
            } else {
                format!("Your usual model can't make {what}. Which one should make it this time?")
            },
            header: Some(format!("Main {what} model")),
            multi_select: false,
            allow_custom: Some(true),
            tool_name: Some(CARD_TOOL_NAME.to_string()),
            recommended: Some(rec_primary),
            preview_layout: false,
            options: primary_opts,
        },
        SessionChatQuestion {
            question: format!(
                "Pick a secondary fallback {what} model if the main one fails (or type another model)"
            ),
            header: Some("Secondary fallback".to_string()),
            multi_select: false,
            allow_custom: Some(true),
            tool_name: Some(CARD_TOOL_NAME.to_string()),
            recommended: Some(rec_secondary),
            preview_layout: false,
            options: secondary_opts,
        },
    ];

    match ask_questions(state, project_id, session_id, questions).await {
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
    today_spend: f64,
    daily_cap: f64,
) -> Result<VideoPickOutcome, String> {
    let capped: Vec<CatalogModel> = options.iter().take(7).cloned().collect();
    if capped.is_empty() {
        return Err(
            "No video providers are configured yet. Add an OpenRouter, fal.ai, or Google AI Studio API key in Settings > Media Gen."
                .to_string(),
        );
    }

    let prompt_snippet: String = prompt.chars().take(90).collect();
    let mut model_opts: Vec<SessionChatQuestionOption> = capped
        .iter()
        .map(|m| {
            let est = m.estimate_cost_usd(MediaKind::Video, Some(duration_secs), Some(resolution));
            let cap_warn = if today_spend + est > daily_cap {
                format!(" · exceeds ${daily_cap:.2} daily cap")
            } else {
                String::new()
            };
            SessionChatQuestionOption {
                label: format!("{} · ~${est:.2}", m.label),
                description: Some(format!(
                    "{} ({duration_secs}s {resolution}) · {}{cap_warn}",
                    m.quality_tier, m.notes
                )),
                preview: None,
            }
        })
        .collect();
    model_opts.push(SessionChatQuestionOption {
        label: "Cancel video generation".to_string(),
        description: Some("Do not spend money or generate this clip.".to_string()),
        preview: None,
    });

    let rec = capped.iter().position(|m| m.recommended).unwrap_or(0);
    let questions = vec![
        SessionChatQuestion {
            question: format!(
                "Choose a video model for \"{prompt_snippet}\" ({duration_secs}s, {resolution}; today's spend ${today_spend:.2}/${daily_cap:.2}) — or type any provider:model"
            ),
            header: Some("Video model & price".to_string()),
            multi_select: false,
            allow_custom: Some(true),
            tool_name: Some(CARD_TOOL_NAME.to_string()),
            recommended: Some(rec),
            preview_layout: false,
            options: model_opts,
        },
        SessionChatQuestion {
            question: "Use this pick just once, or save it as your default video model?".to_string(),
            header: Some("Default behavior".to_string()),
            multi_select: false,
            allow_custom: Some(false),
            tool_name: Some(CARD_TOOL_NAME.to_string()),
            recommended: Some(0),
            preview_layout: false,
            options: vec![
                SessionChatQuestionOption {
                    label: "Ask me each time (recommended)".to_string(),
                    description: Some("Video prices and quality vary widely, so show options every time.".to_string()),
                    preview: None,
                },
                SessionChatQuestionOption {
                    label: "Save as my main video model".to_string(),
                    description: Some("Save this model as default on the main computer and skip asking next time.".to_string()),
                    preview: None,
                },
            ],
        },
    ];

    match ask_questions(state, project_id, session_id, questions).await {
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

/// Shows a paid spend-cap confirmation card when a single call exceeds `confirmAboveUsd` or
/// would exceed `dailyCapUsd`.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn ask_spend_approval(
    state: &Arc<AppState>,
    project_id: &str,
    session_id: &str,
    what: &str,
    model: &CatalogModel,
    est_cost: f64,
    today_spend: f64,
    daily_cap: f64,
    prompt: &str,
    cheaper: Option<(&CatalogModel, f64)>,
) -> Result<SpendDecision, String> {
    let prompt_snippet: String = prompt.chars().take(90).collect();
    let over_daily = today_spend + est_cost > daily_cap;
    let reason = if over_daily {
        format!(
            "This {what} call is estimated at ~${est_cost:.2}, which passes your ${daily_cap:.2} daily cap (today's spend: ${today_spend:.2})."
        )
    } else {
        format!(
            "This {what} call is estimated at ~${est_cost:.2} (today's spend: ${today_spend:.2} of ${daily_cap:.2} daily cap)."
        )
    };

    let mut options = vec![SessionChatQuestionOption {
        label: format!("Approve once (~${est_cost:.2})"),
        description: Some(format!("Run {} for \"{prompt_snippet}\"", model.label)),
        preview: None,
    }];
    let switch_index = if let Some((alt, alt_cost)) = cheaper {
        options.push(SessionChatQuestionOption {
            label: if alt.included_in_plan {
                format!("Use {} (Included)", alt.label)
            } else {
                format!("Use {} (~${alt_cost:.2})", alt.label)
            },
            description: Some(alt.price_label.clone()),
            preview: None,
        });
        Some(1usize)
    } else {
        None
    };
    options.push(SessionChatQuestionOption {
        label: "Cancel".to_string(),
        description: Some("Stop without spending money.".to_string()),
        preview: None,
    });

    let questions = vec![SessionChatQuestion {
        question: format!("Approve paid Media Gen? {reason}"),
        header: Some("Paid Media Gen".to_string()),
        multi_select: false,
        allow_custom: Some(false),
        tool_name: Some(CARD_TOOL_NAME.to_string()),
        recommended: Some(if switch_index.is_some() { 1 } else { 0 }),
        preview_layout: false,
        options,
    }];

    match ask_questions(state, project_id, session_id, questions).await {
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
        CardReply::Cancelled | CardReply::Expired | CardReply::Restarting => {
            Ok(SpendDecision::Cancel)
        }
    }
}
