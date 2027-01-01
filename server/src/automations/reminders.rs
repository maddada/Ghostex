//! Reminders an agent sets for itself (`ghostex reminder add "<message>" --in 2h`): gxserver keeps
//! them in `agent_reminders` and, once due, puts the message into the agent's own session through
//! its chat queue, the way a chat message the user typed arrives.
//!
//! CDXC:Automations 2026-12-09 DECISION:
//! User: "we should have a tool for agents to remind themselves about stuff at certain time (part
//! of automation in ghostex cli and shows in automations page too)". A coordinator that had to
//! "start a worker once the 12.16.0 release starts" could only park a memory note. A reminder is a
//! message plus a time, owned by gxserver so every client lists the same ones; the Automations page
//! shows who set it, when it fires, and a Cancel button.
//! SEE-ALSO: server/src/ghostex_cli/reminders.rs (the verbs),
//! apps/desktop/src/app/native_automate/reminders.rs (the page's section),
//! server/src/coordinators/playbook_chapters.md (coordinators park work with it).

use chrono::{DateTime, Duration, Local, NaiveDate, NaiveDateTime, NaiveTime, TimeZone, Utc};
use rusqlite::{params, Connection};
use serde_json::{json, Value};

use crate::domain::{DomainRepository, DomainStateError};

use super::*;

/// How far ahead a reminder may be set.
const REMINDER_MAX_DAYS: i64 = 365;
/// How long fired and cancelled reminders stay listed before they are deleted.
const REMINDER_HISTORY_DAYS: i64 = 30;
/// How many pending reminders one session may hold.
const REMINDER_MAX_PENDING_PER_SESSION: i64 = 50;
const REMINDER_MAX_MESSAGE_CHARS: usize = 4_000;

#[derive(Clone)]
pub(super) struct ReminderRecord {
    pub(super) id: String,
    pub(super) number: i64,
    pub(super) project_id: String,
    pub(super) session_id: String,
    pub(super) agent_id: Option<String>,
    pub(super) agent_session_id: Option<String>,
    pub(super) set_by: String,
    pub(super) message: String,
    pub(super) due_at: String,
    pub(super) status: String,
    pub(super) created_at: String,
    pub(super) fired_at: Option<String>,
    pub(super) delivered_session_id: Option<String>,
    pub(super) error_message: Option<String>,
}

impl ReminderRecord {
    pub(super) fn tag(&self) -> String {
        format!("R{}", self.number)
    }

    pub(super) fn to_value(&self) -> Value {
        json!({
            "id": self.id,
            "tag": self.tag(),
            "projectId": self.project_id,
            "sessionId": self.session_id,
            "agentId": self.agent_id,
            "setBy": self.set_by,
            "message": self.message,
            "dueAt": self.due_at,
            "status": self.status,
            "createdAt": self.created_at,
            "firedAt": self.fired_at,
            "deliveredSessionId": self.delivered_session_id,
            "errorMessage": self.error_message,
        })
    }
}

const REMINDER_COLUMNS: &str =
    "reminderId, number, projectId, sessionId, agentId, agentSessionId, \
     setBy, message, dueAt, status, createdAt, firedAt, deliveredSessionId, errorMessage";

fn reminder_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ReminderRecord> {
    Ok(ReminderRecord {
        id: row.get(0)?,
        number: row.get(1)?,
        project_id: row.get(2)?,
        session_id: row.get(3)?,
        agent_id: row.get(4)?,
        agent_session_id: row.get(5)?,
        set_by: row.get(6)?,
        message: row.get(7)?,
        due_at: row.get(8)?,
        status: row.get(9)?,
        created_at: row.get(10)?,
        fired_at: row.get(11)?,
        delivered_session_id: row.get(12)?,
        error_message: row.get(13)?,
    })
}

fn query_reminders(
    db: &Connection,
    filter: &str,
    values: &[&dyn rusqlite::ToSql],
) -> Result<Vec<ReminderRecord>, DomainStateError> {
    let sql = format!("SELECT {REMINDER_COLUMNS} FROM agent_reminders WHERE {filter}");
    let mut statement = db.prepare(&sql).map_err(sql_error)?;
    let rows = statement
        .query_map(values, reminder_from_row)
        .map_err(sql_error)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(sql_error)
}

/// The project's reminders for the Automations page: pending first (soonest first), then the
/// ones that fired or were cancelled in the last [`REMINDER_HISTORY_DAYS`], newest first.
pub(super) fn read_reminders_for_project(
    db: &Connection,
    project_id: &str,
) -> Result<Vec<ReminderRecord>, DomainStateError> {
    let mut pending = query_reminders(
        db,
        "projectId = ?1 AND status = 'pending' ORDER BY dueAt ASC",
        &[&project_id],
    )?;
    let history = query_reminders(
        db,
        "projectId = ?1 AND status != 'pending' ORDER BY COALESCE(firedAt, dueAt) DESC LIMIT 20",
        &[&project_id],
    )?;
    pending.extend(history);
    Ok(pending)
}

pub(super) fn reminders_to_value(reminders: &[ReminderRecord]) -> Value {
    Value::Array(reminders.iter().map(ReminderRecord::to_value).collect())
}

/// One session's reminders for `ghostex reminder list`; `all` adds the fired and cancelled ones.
pub(super) fn read_reminders_for_session(
    db: &Connection,
    project_id: &str,
    session_id: &str,
    all: bool,
) -> Result<Vec<ReminderRecord>, DomainStateError> {
    let filter = if all {
        "projectId = ?1 AND sessionId = ?2 ORDER BY (status = 'pending') DESC, dueAt ASC"
    } else {
        "projectId = ?1 AND sessionId = ?2 AND status = 'pending' ORDER BY dueAt ASC"
    };
    query_reminders(db, filter, &[&project_id, &session_id])
}

/// A reminder by its tag (`R3`), number (`3`) or id.
pub(super) fn read_reminder(
    db: &Connection,
    reference: &str,
) -> Result<ReminderRecord, DomainStateError> {
    let reference = reference.trim();
    let number = reference
        .strip_prefix(['R', 'r'])
        .unwrap_or(reference)
        .parse::<i64>()
        .ok();
    let found = match number {
        Some(number) => query_reminders(db, "number = ?1", &[&number])?,
        None => query_reminders(db, "reminderId = ?1", &[&reference])?,
    };
    found
        .into_iter()
        .next()
        .ok_or_else(|| DomainStateError::not_found(format!("No reminder {reference}.")))
}

/// Sets a reminder for the session `project_id`/`session_id`, due at `due_at`.
pub(super) fn add_reminder(
    db: &Connection,
    repository: &DomainRepository<'_>,
    project_id: &str,
    session_id: &str,
    message: &str,
    due_at: DateTime<Utc>,
) -> Result<ReminderRecord, DomainStateError> {
    let message = message.trim();
    if message.is_empty() {
        return Err(DomainStateError::bad_request(
            "A reminder needs a message: what you want to be reminded of.",
        ));
    }
    if message.chars().count() > REMINDER_MAX_MESSAGE_CHARS {
        return Err(DomainStateError::bad_request(format!(
            "A reminder's message is limited to {REMINDER_MAX_MESSAGE_CHARS} characters."
        )));
    }
    // Number allocation and the pending limit must see the same committed queue.
    crate::coordinators::in_write_transaction(db, |db| {
        insert_reminder(db, repository, project_id, session_id, message, due_at)
    })
}

fn insert_reminder(
    db: &Connection,
    repository: &DomainRepository<'_>,
    project_id: &str,
    session_id: &str,
    message: &str,
    due_at: DateTime<Utc>,
) -> Result<ReminderRecord, DomainStateError> {
    let session = repository
        .get_session(project_id, session_id)?
        .ok_or_else(|| DomainStateError::not_found("That session was not found."))?;
    let pending: i64 = db
        .query_row(
            "SELECT COUNT(*) FROM agent_reminders WHERE projectId = ?1 AND sessionId = ?2 AND status = 'pending'",
            params![project_id, session_id],
            |row| row.get(0),
        )
        .map_err(sql_error)?;
    if pending >= REMINDER_MAX_PENDING_PER_SESSION {
        return Err(DomainStateError::bad_request(format!(
            "This session already has {REMINDER_MAX_PENDING_PER_SESSION} reminders waiting; cancel some first."
        )));
    }
    let text = |key: &str| {
        session
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    };
    let runtime_text = |key: &str| {
        session
            .get("runtimeSettings")
            .and_then(|settings| settings.get(key))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    };
    let agent_id = text("agentId").or_else(|| runtime_text("launchAgentId"));
    let set_by = text("title").unwrap_or_else(|| session_id.to_string());
    let number: i64 = db
        .query_row(
            "SELECT COALESCE(MAX(number), 0) + 1 FROM agent_reminders",
            [],
            |row| row.get(0),
        )
        .map_err(sql_error)?;
    let now = now_iso();
    let record = ReminderRecord {
        id: format!("reminder-{}", uuid::Uuid::new_v4()),
        number,
        project_id: project_id.to_string(),
        session_id: session_id.to_string(),
        agent_id,
        agent_session_id: runtime_text("agentSessionId"),
        set_by,
        message: message.to_string(),
        due_at: due_at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        status: "pending".to_string(),
        created_at: now.clone(),
        fired_at: None,
        delivered_session_id: None,
        error_message: None,
    };
    db.execute(
        "INSERT INTO agent_reminders (reminderId, number, projectId, sessionId, agentId, agentSessionId, setBy, message, dueAt, status, createdAt, updatedAt)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 'pending', ?10, ?10)",
        params![
            record.id,
            record.number,
            record.project_id,
            record.session_id,
            record.agent_id,
            record.agent_session_id,
            record.set_by,
            record.message,
            record.due_at,
            now,
        ],
    )
    .map_err(sql_error)?;
    Ok(record)
}

/// `(message, due at)` of what is still to come in a chat that moves to another computer
/// (joined_chat/open_asks.rs).
pub(crate) fn pending_reminders(
    db: &Connection,
    project_id: &str,
    session_id: &str,
) -> Result<Vec<(String, String)>, DomainStateError> {
    Ok(
        read_reminders_for_session(db, project_id, session_id, false)?
            .into_iter()
            .map(|reminder| (reminder.message, reminder.due_at))
            .collect(),
    )
}

pub(crate) fn add_moved_reminder(
    db: &Connection,
    repository: &DomainRepository<'_>,
    project_id: &str,
    session_id: &str,
    message: &str,
    due_at: &str,
) -> Result<(), DomainStateError> {
    let due_at = DateTime::parse_from_rfc3339(due_at)
        .map_err(|_| DomainStateError::bad_request("A reminder of the chat has no time."))?
        .with_timezone(&Utc);
    add_reminder(db, repository, project_id, session_id, message, due_at).map(|_| ())
}

/// The chat's reminders fire on the computer it went to.
pub(crate) fn let_go_of_reminders(
    db: &Connection,
    project_id: &str,
    session_id: &str,
    computer: &str,
) -> Result<(), DomainStateError> {
    for reminder in read_reminders_for_session(db, project_id, session_id, false)? {
        settle_reminder(
            db,
            &reminder.id,
            "cancelled",
            None,
            Some(&format!("Moved to {computer} with its chat.")),
        )?;
    }
    Ok(())
}

/// Cancels a pending reminder. A reminder that already fired or was cancelled is refused.
pub(super) fn cancel_reminder(
    db: &Connection,
    reference: &str,
) -> Result<ReminderRecord, DomainStateError> {
    let mut reminder = read_reminder(db, reference)?;
    if reminder.status != "pending" {
        return Err(DomainStateError::bad_request(format!(
            "Reminder {} is already {}.",
            reminder.tag(),
            reminder.status
        )));
    }
    let now = now_iso();
    db.execute(
        "UPDATE agent_reminders SET status = 'cancelled', updatedAt = ?2, firedAt = ?2 WHERE reminderId = ?1 AND status = 'pending'",
        params![reminder.id, now],
    )
    .map_err(sql_error)?;
    reminder.status = "cancelled".to_string();
    reminder.fired_at = Some(now);
    Ok(reminder)
}

fn settle_reminder(
    db: &Connection,
    reminder_id: &str,
    status: &str,
    delivered_session_id: Option<&str>,
    error_message: Option<&str>,
) -> Result<(), DomainStateError> {
    let now = now_iso();
    db.execute(
        "UPDATE agent_reminders SET status = ?2, firedAt = ?3, updatedAt = ?3, deliveredSessionId = ?4, errorMessage = ?5 WHERE reminderId = ?1 AND status = 'pending'",
        params![reminder_id, status, now, delivered_session_id, error_message],
    )
    .map_err(sql_error)?;
    Ok(())
}

/// The text the agent receives when its reminder fires.
fn reminder_prompt(reminder: &ReminderRecord) -> String {
    let set_at = DateTime::parse_from_rfc3339(&reminder.created_at)
        .map(|date| crate::clock_text::moment(&date.with_timezone(&Local), "%Y-%m-%d {time}"))
        .unwrap_or_else(|_| reminder.created_at.clone());
    format!(
        "Reminder {} (you set it on {set_at} with `ghostex reminder add`):\n\n{}",
        reminder.tag(),
        reminder.message
    )
}

impl AutomationRuntime {
    /*
    CDXC:Automations 2026-12-09 WHY:
    A due reminder goes through the session's chat queue, not a typed write: the queue waits until
    the agent is free (a busy agent gets it after its turn), wakes a sleeping session and holds the
    text until the woken agent's input box is up. A session that was closed is resumed on its own
    agent conversation in a new pane, under its old title, with the reminder as its first message;
    one that cannot be resumed (no conversation id) ends the reminder as failed with the reason.
    */
    pub(super) fn fire_due_reminders(
        &self,
        repository: &DomainRepository<'_>,
        db: &Connection,
    ) -> Result<(), DomainStateError> {
        let now = now_iso();
        let due = query_reminders(
            db,
            "status = 'pending' AND dueAt <= ?1 ORDER BY dueAt ASC LIMIT 50",
            &[&now],
        )?;
        for reminder in due {
            // It goes along with a coordinator that moves to another computer, or fires here once
            // that move is off.
            let key = (reminder.project_id.clone(), reminder.session_id.clone());
            if crate::coordinator_move::on_its_way(db, &key).is_some() {
                continue;
            }
            match self.deliver_reminder(repository, db, &reminder) {
                Ok((session_project_id, session_id)) => {
                    self.publish_chat_queue(&session_project_id, &session_id);
                }
                Err(error) => {
                    settle_reminder(db, &reminder.id, "failed", None, Some(&error.message))?;
                }
            }
        }
        let cutoff = (Utc::now() - Duration::days(REMINDER_HISTORY_DAYS))
            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        db.execute(
            "DELETE FROM agent_reminders WHERE status != 'pending' AND updatedAt < ?1",
            params![cutoff],
        )
        .map_err(sql_error)?;
        Ok(())
    }

    fn queue_reminder(
        db: &Connection,
        reminder: &ReminderRecord,
        project_id: &str,
        session_id: &str,
        prompt: &str,
        startup: bool,
    ) -> Result<(), DomainStateError> {
        let tx = rusqlite::Transaction::new_unchecked(db, rusqlite::TransactionBehavior::Immediate)
            .map_err(sql_error)?;
        let pending: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM agent_reminders WHERE reminderId=?1 AND status='pending')",
            [&reminder.id], |r| r.get(0),
        ).map_err(sql_error)?;
        if pending {
            crate::session_chat_queue::enqueue_session_chat_prompt(
                db, project_id, session_id, prompt, startup,
            )?;
            settle_reminder(db, &reminder.id, "sent", Some(session_id), None)?;
        }
        tx.commit().map_err(sql_error)
    }
    fn deliver_reminder(
        &self,
        repository: &DomainRepository<'_>,
        db: &Connection,
        reminder: &ReminderRecord,
    ) -> Result<(String, String), DomainStateError> {
        let prompt = reminder_prompt(reminder);
        // If the session that set this reminder handed off to a verified successor (or is a
        // retired owner), route the reminder to the successor rather than waking a closed copy.
        let origin_key = (reminder.project_id.clone(), reminder.session_id.clone());
        if let Some(succ) = crate::coordinators::resolve_verified_successor(
            db,
            repository,
            repository.server_id.as_str(),
            &origin_key,
        )
        .filter(|s| s.same_server)
        {
            Self::queue_reminder(
                db,
                reminder,
                &succ.project_id,
                &succ.session_id,
                &prompt,
                false,
            )?;
            return Ok((succ.project_id, succ.session_id));
        }
        if crate::coordinators::is_session_retired_owner(db, &origin_key) {
            return Err(DomainStateError {
                code: "targetRetired",
                message: "The session that set this reminder is retired with no open successor, so it was not woken.".to_string(),
            });
        }
        // Its chat moved to another computer without it, as every move did in 14.2.0.
        if let Some(refusal) = repository
            .get_session(&reminder.project_id, &reminder.session_id)?
            .as_ref()
            .and_then(crate::joined_chat::moved_away::wake_refusal)
        {
            return Err(DomainStateError::bad_request(refusal));
        }
        // The session is still there (running, idle or asleep): queue it like a chat message.
        let mut target = repository
            .get_session(&reminder.project_id, &reminder.session_id)?
            .map(|_| (reminder.project_id.clone(), reminder.session_id.clone()));
        // Closed, but its conversation lives on in another pane.
        if target.is_none() {
            if let (Some(agent_id), Some(agent_session_id)) =
                (&reminder.agent_id, &reminder.agent_session_id)
            {
                target = resolve_agent_thread_session(
                    repository,
                    &reminder.project_id,
                    None,
                    agent_id,
                    agent_session_id,
                )?;
            }
        }
        if let Some((project_id, session_id)) = target {
            Self::queue_reminder(db, reminder, &project_id, &session_id, &prompt, false)?;
            return Ok((project_id, session_id));
        }
        let (Some(agent_id), Some(agent_session_id)) =
            (&reminder.agent_id, &reminder.agent_session_id)
        else {
            return Err(DomainStateError::not_found(
                "The session that set this reminder was closed and can't be resumed.",
            ));
        };
        let project = resolve_project_by_id(repository, &reminder.project_id)?;
        let definition = AutomationDefinitionRecord {
            agent_id: agent_id.clone(),
            created_at: reminder.created_at.clone(),
            enabled: true,
            execution_mode: json!({ "kind": "thread" }),
            id: reminder.id.clone(),
            name: reminder.set_by.clone(),
            next_run_at: None,
            project_id: reminder.project_id.clone(),
            prompt: prompt.clone(),
            schedule: json!({}),
            updated_at: reminder.created_at.clone(),
            owner_bot_id: None,
            precheck: None,
            deliver: None,
            model: None,
            effort: None,
            report_to: None,
        };
        let session = create_and_start_titled_agent_session(
            self,
            repository,
            db,
            &project,
            &definition,
            &prompt,
            Some(agent_session_id),
            &reminder.set_by,
            None,
        )?;
        let project_id = required_value_text(&session, "projectId")?;
        let session_id = required_value_text(&session, "sessionId")?;
        Self::queue_reminder(db, reminder, &project_id, &session_id, &prompt, true)?;
        Ok((project_id, session_id))
    }
}

/// When a reminder is due, from `--in` ("2h", "1h30m", "45 minutes") or `--at` ("2026-12-10 09:00",
/// "09:00", "tomorrow 09:00", an ISO 8601 date), read in this computer's time zone.
pub(super) fn parse_reminder_due(
    at: Option<&str>,
    in_text: Option<&str>,
    now: DateTime<Local>,
) -> Result<DateTime<Utc>, DomainStateError> {
    let after = |delay: &str| {
        now.checked_add_signed(parse_reminder_delay(delay)?)
            .ok_or_else(|| {
                DomainStateError::bad_request(format!("\"{delay}\" is too far in the future."))
            })
    };
    let due = match (at.map(str::trim), in_text.map(str::trim)) {
        (Some(_), Some(_)) => {
            return Err(DomainStateError::bad_request(
                "Give either --at or --in, not both.",
            ))
        }
        (None, Some(text)) => after(text)?,
        (Some(text), None) => match text.strip_prefix("in ") {
            Some(delay) => after(delay)?,
            None => parse_reminder_time(text, now)?,
        },
        (None, None) => {
            return Err(DomainStateError::bad_request(
                "A reminder needs a time: --in 2h or --at \"2026-12-10 09:00\".",
            ))
        }
    };
    if due <= now {
        return Err(DomainStateError::bad_request(format!(
            "{} has already passed.",
            crate::clock_text::moment(&due, "%Y-%m-%d {time}")
        )));
    }
    if due > now + Duration::days(REMINDER_MAX_DAYS) {
        return Err(DomainStateError::bad_request(format!(
            "A reminder can be at most {REMINDER_MAX_DAYS} days ahead."
        )));
    }
    Ok(due.with_timezone(&Utc))
}

fn parse_reminder_delay(text: &str) -> Result<Duration, DomainStateError> {
    let invalid = || {
        DomainStateError::bad_request(format!(
            "\"{text}\" is not a delay. Use something like 30m, 2h, 1h30m or 3d."
        ))
    };
    let mut total = Duration::zero();
    let mut rest = text.trim();
    if rest.is_empty() {
        return Err(invalid());
    }
    while !rest.is_empty() {
        let digits_end = rest
            .find(|ch: char| !ch.is_ascii_digit())
            .unwrap_or(rest.len());
        let amount: i64 = rest[..digits_end].parse().map_err(|_| invalid())?;
        rest = rest[digits_end..].trim_start();
        let unit_end = rest
            .find(|ch: char| !ch.is_ascii_alphabetic())
            .unwrap_or(rest.len());
        let unit = rest[..unit_end].to_ascii_lowercase();
        rest = rest[unit_end..].trim_start_matches([' ', ',']);
        rest = rest.strip_prefix("and ").unwrap_or(rest);
        let step = match unit.as_str() {
            "s" | "sec" | "secs" | "second" | "seconds" => Duration::try_seconds(amount),
            "m" | "min" | "mins" | "minute" | "minutes" => Duration::try_minutes(amount),
            "h" | "hr" | "hrs" | "hour" | "hours" => Duration::try_hours(amount),
            "d" | "day" | "days" => Duration::try_days(amount),
            "w" | "week" | "weeks" => Duration::try_weeks(amount),
            _ => return Err(invalid()),
        };
        total = step
            .and_then(|step| total.checked_add(&step))
            .ok_or_else(invalid)?;
    }
    if total < Duration::minutes(1) {
        return Err(DomainStateError::bad_request(
            "A reminder must be at least a minute away.",
        ));
    }
    Ok(total)
}

fn parse_reminder_time(
    text: &str,
    now: DateTime<Local>,
) -> Result<DateTime<Local>, DomainStateError> {
    let invalid = || {
        DomainStateError::bad_request(format!(
            "\"{text}\" is not a time. Use \"2026-12-10 09:00\", \"09:00\" or \"tomorrow 09:00\"."
        ))
    };
    if let Ok(date) = DateTime::parse_from_rfc3339(text) {
        return Ok(date.with_timezone(&Local));
    }
    let local = |naive: NaiveDateTime| {
        Local
            .from_local_datetime(&naive)
            .earliest()
            .ok_or_else(invalid)
    };
    // machine-time: what `--at` and the app send; both ways of typing a time are read below.
    for format in [
        "%Y-%m-%d %H:%M",
        "%Y-%m-%dT%H:%M",
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%dT%H:%M:%S",
    ] {
        if let Ok(naive) = NaiveDateTime::parse_from_str(text, format) {
            return local(naive);
        }
    }
    let lower = text.to_ascii_lowercase();
    let (day, time_text) = match lower.split_once(' ') {
        Some(("today", time)) => (Some(now.date_naive()), time.trim().to_string()),
        Some(("tomorrow", time)) => (
            Some(now.date_naive() + Duration::days(1)),
            time.trim().to_string(),
        ),
        Some((date, time)) if NaiveDate::parse_from_str(date, "%Y-%m-%d").is_ok() => (
            NaiveDate::parse_from_str(date, "%Y-%m-%d").ok(),
            time.trim().to_string(),
        ),
        _ => (None, lower.clone()),
    };
    // machine-time: input.
    let time = ["%H:%M", "%H:%M:%S", "%I:%M%p", "%I%p", "%I:%M %p", "%I %p"]
        .iter()
        .find_map(|format| NaiveTime::parse_from_str(&time_text.to_ascii_uppercase(), format).ok())
        .ok_or_else(invalid)?;
    match day {
        Some(day) => local(day.and_time(time)),
        // A bare time is today, or tomorrow once today's has passed.
        None => {
            let today = local(now.date_naive().and_time(time))?;
            if today > now {
                Ok(today)
            } else {
                local((now.date_naive() + Duration::days(1)).and_time(time))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        paths::get_gxserver_paths,
        storage::{initialize_gxserver_storage, open_gxserver_database},
    };

    #[test]
    fn reminder_and_queued_prompt_commit_together_and_retry_only_once() {
        let temp = tempfile::tempdir().unwrap();
        let paths = get_gxserver_paths(Some(temp.path().to_owned()));
        initialize_gxserver_storage(&paths).unwrap();
        let db = open_gxserver_database(&paths).unwrap();
        let repository = DomainRepository::new(&db, "S7k");
        let project = repository
            .create_project(
                json!({"name":"Reminders","path":temp.path()})
                    .as_object()
                    .unwrap(),
            )
            .unwrap();
        let pid = project["projectId"].as_str().unwrap();
        let session = repository
            .create_session(
                json!({"projectId":pid,"title":"Test"}).as_object().unwrap(),
                false,
            )
            .unwrap();
        let sid = session["sessionId"].as_str().unwrap();
        let reminder = add_reminder(&db, &repository, pid, sid, "Check", Utc::now()).unwrap();
        let deliver =
            || AutomationRuntime::queue_reminder(&db, &reminder, pid, sid, "Check", false);
        let status = || {
            db.query_row(
                "SELECT status, (SELECT COUNT(*) FROM session_chat_queued_prompts)
             FROM agent_reminders WHERE reminderId = ?1",
                [&reminder.id],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)),
            )
            .unwrap()
        };

        db.execute_batch(
            "CREATE TRIGGER fail_settle BEFORE UPDATE OF status ON agent_reminders
             BEGIN SELECT RAISE(ABORT, 'failed receipt'); END;",
        )
        .unwrap();
        assert!(deliver().is_err());
        assert_eq!(status(), ("pending".into(), 0));
        db.execute_batch("DROP TRIGGER fail_settle").unwrap();
        deliver().unwrap();
        deliver().unwrap();
        assert_eq!(status(), ("sent".into(), 1));
    }
}
