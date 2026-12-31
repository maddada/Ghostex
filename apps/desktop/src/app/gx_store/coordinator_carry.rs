//! Carries a coordinator from one computer to another over the app's own connections to both
//! (`/api/coordinatorMove`, server/src/coordinator_move/http.rs), and finishes later what a lost
//! connection left half done.
//!
//! Until the old computer gives its key away, the coordinator goes on there whatever happens here:
//! an app that vanishes is noticed after five minutes. From then on it can only go forward, or back
//! when the new computer says it will never open it. So this decides nothing by itself; it asks
//! again, and what gets no answer is tried anew when both computers are connected.

use std::time::Duration;

use futures::future::{Either, select};
use ghostex_i18n::{tr, tr_args};
use serde_json::{Value, json};

use super::GxRpcError;

/// How often the old computer hears that this app is still at it. It waits five minutes.
const RENEW_EVERY: Duration = Duration::from_secs(60);
/// Before a step whose answer got lost is asked again, and again.
const AGAIN_AFTER: [Duration; 3] = [
    Duration::from_secs(1),
    Duration::from_secs(4),
    Duration::from_secs(15),
];
/// How often messages that came meanwhile are brought before the rest waits for the next time.
const MAIL_ROUNDS: usize = 5;

/// Through how many later moves a message follows its coordinator at once.
const FOLLOWED_AT_MOST: usize = 5;

/// Something in the coordinator changed after it was packed (server `CHANGED_CODE`).
const CHANGED: &str = "coordinatorChanged";
/// The computer has nothing, or not all, of that move (server `NOT_KNOWN_CODE`).
const NOT_KNOWN: &str = "moveNotKnown";
/// Another app is bringing that worker (server `UNDER_WAY_CODE`).
const UNDER_WAY: &str = "moveUnderWay";
/// Messages came that the new computer doesn't have (server `MAIL_WAITS_CODE`).
const MAIL_WAITS: &str = "moveMailWaits";

/// Which computer a step is for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Side {
    Old,
    New,
    /// Another one, by its server's id: where the coordinator went on to.
    At(String),
}

pub(super) struct Trip {
    pub(super) project_id: String,
    pub(super) session_id: String,
    /// The project on the new computer.
    pub(super) to_project: String,
    pub(super) from_name: String,
    pub(super) to_name: String,
    /// The user agreed that what its agent is doing stops.
    pub(super) stop: bool,
    /// The workers that follow it.
    pub(super) crew: Vec<Follower>,
}

/// A worker that follows its coordinator.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Follower {
    pub(crate) project_id: String,
    pub(crate) session_id: String,
    pub(crate) title: String,
    /// Its project on the new computer.
    pub(crate) to_project: String,
}

impl Follower {
    fn to_value(&self) -> Value {
        json!({
            "projectId": self.project_id, "sessionId": self.session_id,
            "title": self.title, "toProject": self.to_project,
        })
    }

    fn of(value: &Value) -> Self {
        Self {
            project_id: text(value, "projectId"),
            session_id: text(value, "sessionId"),
            title: text(value, "title"),
            to_project: text(value, "toProject"),
        }
    }
}

/// What became of the workers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct CrewWent {
    pub(crate) came: Vec<String>,
    /// Those that stayed, by name, and why.
    pub(crate) stayed: Vec<(String, String)>,
    /// An answer is missing: the rest goes on by itself once both computers are connected.
    pub(crate) left: bool,
}

/// The coordinator on its new computer, whose workers follow.
pub(super) struct Lead<'a> {
    pub(super) project_id: &'a str,
    pub(super) session_id: &'a str,
    pub(super) old_server: &'a str,
}

/// The coordinator is open on the new computer.
#[derive(Debug, PartialEq)]
pub(super) struct Arrived {
    pub(super) project_id: String,
    pub(super) session_id: String,
    /// It is called this now, and was called that: what a worker on a third computer is told.
    pub(super) now: String,
    pub(super) before: String,
    /// Its row on the old computer is still open; that is made up for later.
    pub(super) left_open: bool,
}

#[derive(Debug, PartialEq)]
pub(super) enum Stopped {
    /// The move ends this, so the user is asked first.
    Asks(String),
    /// It goes on where it was.
    StaysThere(String),
    /// The key is out and an answer is missing: it goes on by itself once both are connected.
    OnItsWay,
}

fn text(value: &Value, key: &str) -> String {
    value[key].as_str().unwrap_or_default().trim().to_string()
}

fn reference(place: &Value) -> String {
    let [server, project, session] =
        ["serverId", "projectId", "sessionId"].map(|key| text(place, key));
    format!("{server}:{project}:{session}")
}

/// A gxserver from before coordinators could move.
fn is_older(error: &GxRpcError) -> bool {
    matches!(
        error.code.as_deref(),
        Some("notFound" | "unknownEndpoint" | "notImplemented")
    ) && error.message.contains("/api/")
}

/// It can take a coordinator in, but not something this one keeps (`newer` in
/// server/src/coordinator_move/records.rs, and parcel.rs). It says "this computer" and means itself.
fn lacks_an_update(error: &GxRpcError) -> bool {
    error
        .message
        .starts_with("Update Ghostex on this computer first")
}

pub(super) fn why(error: GxRpcError, computer: &str) -> String {
    if is_older(&error) || lacks_an_update(&error) {
        tr_args(
            "Update Ghostex on {computer} first.",
            &[("computer", computer)],
        )
    } else if error.unanswered {
        tr_args(
            "{computer} doesn't answer. Nothing moved.",
            &[("computer", computer)],
        )
    } else {
        error.message
    }
}

fn has_code(error: &GxRpcError, code: &str) -> bool {
    error.code.as_deref() == Some(code)
}

/// The two computers, and a clock.
pub(super) struct Between<Ask, Wait> {
    pub(super) ask: Ask,
    pub(super) wait: Wait,
}

impl<Ask, Wait> Between<Ask, Wait>
where
    Ask: AsyncFn(Side, Value) -> Result<Value, GxRpcError>,
    Wait: AsyncFn(Duration),
{
    /// One step, asked again while no answer comes: each answers the same however often it is asked.
    async fn ask(&self, side: Side, step: Value) -> Result<Value, GxRpcError> {
        for pause in AGAIN_AFTER {
            match (self.ask)(side.clone(), step.clone()).await {
                Err(error) if error.unanswered => (self.wait)(pause).await,
                answered => return answered,
            }
        }
        (self.ask)(side, step).await
    }

    /// The whole move.
    pub(super) async fn carry(&self, trip: &Trip) -> Result<Arrived, Stopped> {
        let stays = Stopped::StaysThere;
        let look = json!({
            "action": "look", "projectId": trip.project_id, "sessionId": trip.session_id,
        });
        let look = (self.ask(Side::Old, look).await)
            .map_err(|error| stays(why(error, &trip.from_name)))?;
        if let Some(refused) = look["refused"].as_str() {
            return Err(stays(refused.to_string()));
        }
        let there = json!({
            "action": "lookThere", "projectId": trip.to_project, "toName": trip.to_name,
            "look": look,
        });
        let there =
            (self.ask(Side::New, there).await).map_err(|error| stays(why(error, &trip.to_name)))?;
        if let Some(refused) = there["refused"].as_str() {
            return Err(stays(refused.to_string()));
        }
        if let Some(line) = not_reached(&there["notReached"], &trip.to_name) {
            return Err(stays(line));
        }
        if let (Some(stops), false) = (look["stops"].as_str(), trip.stop) {
            return Err(Stopped::Asks(stops.to_string()));
        }
        // A change that slipped in between costs a second try, not a lost note.
        match self.pack_and_bring(trip).await {
            Err(Failed::Changed(_)) => match self.pack_and_bring(trip).await {
                Err(Failed::Changed(line)) => Err(stays(line)),
                Err(Failed::For(stopped)) => Err(stopped),
                Ok(arrived) => Ok(arrived),
            },
            Err(Failed::For(stopped)) => Err(stopped),
            Ok(arrived) => Ok(arrived),
        }
    }

    async fn pack_and_bring(&self, trip: &Trip) -> Result<Arrived, Failed> {
        let stays = |line| Failed::For(Stopped::StaysThere(line));
        // Not asked again: a second one is refused while the first holds the coordinator.
        let pack = json!({
            "action": "pack", "projectId": trip.project_id, "sessionId": trip.session_id,
            "fromName": trip.from_name, "toName": trip.to_name, "stopWorking": trip.stop,
        });
        let packed = (self.ask)(Side::Old, pack).await.map_err(|error| {
            stays(match error.unanswered {
                true => tr_args(
                    "The connection to {computer} was lost. The coordinator goes on there within five minutes.",
                    &[("computer", &trip.from_name)],
                ),
                false => why(error, &trip.from_name),
            })
        })?;
        let move_id = text(&packed, "moveId");
        let received = match self
            .bring(
                &move_id,
                &packed["pack"],
                &trip.to_project,
                None,
                &trip.crew,
            )
            .await
        {
            Ok(received) => received,
            Err(error) => {
                self.call_off(&move_id).await;
                return Err(stays(why(error, &trip.to_name)));
            }
        };
        let mut place = received.clone();
        place["computer"] = json!(trip.to_name);
        let row = json!({
            "moveId": move_id, "other": place,
            "seal": received["seal"], "counts": received["counts"],
        });
        let before = json!({
            "serverId": packed["pack"]["from"]["serverId"],
            "projectId": trip.project_id, "sessionId": trip.session_id,
        });
        let left_open = self.finish(&row, &trip.from_name).await?;
        Ok(Arrived {
            project_id: text(&place, "projectId"),
            session_id: text(&place, "sessionId"),
            now: reference(&place),
            before: reference(&before),
            left_open,
        })
    }

    /// Step 2, while the old computer hears that the pack is still on its way.
    async fn bring(
        &self,
        move_id: &str,
        pack: &Value,
        to_project: &str,
        chat: Option<&str>,
        crew: &[Follower],
    ) -> Result<Value, GxRpcError> {
        let crew: Vec<Value> = crew.iter().map(Follower::to_value).collect();
        let receive = json!({
            "action": "receive", "projectId": to_project, "sessionId": chat, "pack": pack,
            "followers": crew,
        });
        let mut bringing = std::pin::pin!(self.ask(Side::New, receive));
        loop {
            let minute = std::pin::pin!((self.wait)(RENEW_EVERY));
            if let Either::Left((received, _)) = select(bringing.as_mut(), minute).await {
                return received;
            }
            let renew = json!({ "action": "renew", "moveId": move_id });
            let _ = (self.ask)(Side::Old, renew).await;
        }
    }

    /// The key is still on the old computer: it goes on there, and what the new one got is dropped.
    async fn call_off(&self, move_id: &str) {
        let cancel = json!({ "action": "cancel", "moveId": move_id });
        let ended = self.ask(Side::Old, cancel).await;
        if ended.is_ok_and(|answer| answer["ended"] == true) {
            let _ = (self.ask)(Side::New, json!({ "action": "drop", "moveId": move_id })).await;
        }
    }

    /// Steps 3 to 5, from wherever they stopped. `row` names the move as `list` does. Answers
    /// whether the row on the old computer is still open.
    async fn finish(&self, row: &Value, from_name: &str) -> Result<bool, Failed> {
        let move_id = text(row, "moveId");
        let hand_over = json!({
            "action": "handOver", "moveId": move_id, "to": row["other"], "seal": row["seal"],
        });
        let on_its_way = || Failed::For(Stopped::OnItsWay);
        let secret = match self.ask(Side::Old, hand_over).await {
            Ok(answer) => text(&answer, "key"),
            // It may have given the key away and only the answer is missing.
            Err(error) if error.unanswered => return Err(on_its_way()),
            Err(error) => {
                self.call_off(&move_id).await;
                return Err(match has_code(&error, CHANGED) {
                    true => Failed::Changed(error.message),
                    false => Failed::For(Stopped::StaysThere(why(error, from_name))),
                });
            }
        };
        self.open(&move_id, &secret, &row["other"]).await?;
        Ok(!self.close(row).await)
    }

    async fn open(&self, move_id: &str, secret: &str, place: &Value) -> Result<(), Failed> {
        let on_its_way = || Failed::For(Stopped::OnItsWay);
        let open = json!({ "action": "open", "moveId": move_id, "key": secret });
        let mut opened = self.ask(Side::New, open.clone()).await;
        if opened
            .as_ref()
            .is_err_and(|error| has_code(error, NOT_KNOWN))
        {
            // It lost what it had. The old one still has all of it.
            let again = json!({ "action": "packAgain", "moveId": move_id });
            let Ok(packed) = self.ask(Side::Old, again).await else {
                return Err(on_its_way());
            };
            // As the chat it was: the old computer closes and tells its workers for that one.
            let [project, chat] = ["projectId", "sessionId"].map(|key| text(place, key));
            let brought = self
                .bring(move_id, &packed["pack"], &project, Some(&chat), &[])
                .await;
            opened = match brought {
                Ok(there) if reference(&there) == reference(place) => {
                    self.ask(Side::New, open).await
                }
                Ok(_) => Err(GxRpcError::transport(
                    "/api/coordinatorMove",
                    tr("The other computer lost what it had of this coordinator."),
                )),
                Err(error) => Err(error),
            };
        }
        let Err(error) = opened else {
            return Ok(());
        };
        if error.unanswered {
            return Err(on_its_way());
        }
        // Only when it says that it never opens it, the old one may go on.
        let drop = json!({ "action": "drop", "moveId": move_id });
        let dropped = self.ask(Side::New, drop).await;
        if !dropped.is_ok_and(|answer| answer["refused"] == true) {
            return Err(on_its_way());
        }
        let back = json!({ "action": "takeBack", "moveId": move_id });
        match self.ask(Side::Old, back).await {
            Ok(_) => Err(Failed::For(Stopped::StaysThere(error.message))),
            Err(_) => Err(on_its_way()),
        }
    }

    /// Step 5: brings what came meanwhile and closes the old row. False when that has to wait.
    async fn close(&self, row: &Value) -> bool {
        let move_id = &row["moveId"];
        for _ in 0..MAIL_ROUNDS {
            let mail = json!({ "action": "mail", "moveId": move_id });
            let Ok(mail) = self.ask(Side::Old, mail).await else {
                return false;
            };
            let mut brought = Vec::new();
            for message in mail["messages"].as_array().into_iter().flatten() {
                if !self.deliver(Side::New, move_id, message).await {
                    return false;
                }
                brought.push(message["id"].clone());
            }
            let close = json!({
                "action": "close", "moveId": move_id, "to": row["other"],
                "counts": row["counts"], "mail": brought,
            });
            match self.ask(Side::Old, close).await {
                Ok(_) => return true,
                Err(error) if has_code(&error, MAIL_WAITS) => {}
                Err(_) => return false,
            }
        }
        false
    }

    /// Brings one message to the coordinator, which may have gone on to another computer since.
    async fn deliver(&self, mut side: Side, move_id: &Value, message: &Value) -> bool {
        for _ in 0..FOLLOWED_AT_MOST {
            let deliver = json!({
                "action": "deliver", "moveId": move_id, "message": message,
            });
            let Ok(answer) = self.ask(side, deliver).await else {
                return false;
            };
            match answer["movedOn"]["serverId"].as_str() {
                Some(server) => side = Side::At(server.to_string()),
                None => return true,
            }
        }
        false
    }

    /// The workers of a coordinator that is open on the new computer follow it, one after the other.
    pub(super) async fn bring_crew(
        &self,
        lead: &Lead<'_>,
        crew: &[Follower],
        (from_name, to_name): (&str, &str),
    ) -> CrewWent {
        let mut went = CrewWent::default();
        for worker in crew {
            let seen = json!({
                "action": "crewSeen", "projectId": lead.project_id, "sessionId": lead.session_id,
            });
            let _ = (self.ask)(Side::New, seen).await;
            let why = match self.bring_worker(worker, from_name, to_name).await {
                Ok(()) => {
                    went.came.push(worker.title.clone());
                    continue;
                }
                Err(Stopped::OnItsWay) => {
                    went.left = true;
                    continue;
                }
                Err(Stopped::Asks(why) | Stopped::StaysThere(why)) => why,
            };
            let stays = json!({
                "action": "crewStays", "projectId": lead.project_id, "sessionId": lead.session_id,
                "why": why,
                "worker": {
                    "serverId": lead.old_server,
                    "projectId": worker.project_id, "sessionId": worker.session_id,
                },
            });
            // Until the coordinator knows, it waits for this one.
            went.left |= self.ask(Side::New, stays).await.is_err();
            went.stayed.push((worker.title.clone(), why));
        }
        went
    }

    async fn bring_worker(
        &self,
        worker: &Follower,
        from_name: &str,
        to_name: &str,
    ) -> Result<(), Stopped> {
        // No answer before it stops means only that nobody knows: it is tried again later.
        let before = not_known_or_stays;
        let look = json!({
            "action": "crewLook", "one": true,
            "projectId": worker.project_id, "sessionId": worker.session_id,
        });
        let look = (self.ask(Side::Old, look).await).map_err(|error| before(error, from_name))?;
        if let Some(why) = look["stays"].as_str() {
            return Err(Stopped::StaysThere(why.to_string()));
        }
        let there = crew_there(worker, to_name, &look);
        let there = (self.ask(Side::New, there).await).map_err(|error| before(error, to_name))?;
        if let Some(why) = there["stays"].as_str() {
            return Err(Stopped::StaysThere(why.to_string()));
        }
        let mut have = there["have"].as_array().cloned().unwrap_or_default();
        if look["code"]["places"]
            .as_array()
            .is_some_and(|all| !all.is_empty())
        {
            // Most of its code goes while it still works. Without this it only stands still longer.
            let ahead = json!({
                "action": "crewAhead", "have": have,
                "projectId": worker.project_id, "sessionId": worker.session_id,
            });
            if let Ok(sent) = self.ask(Side::Old, ahead).await {
                let ahead = json!({
                    "action": "crewAheadThere", "projectId": worker.to_project, "sent": sent,
                });
                if let Ok(got) = self.ask(Side::New, ahead).await {
                    have.extend(got["have"].as_array().cloned().unwrap_or_default());
                }
            }
        }
        match self
            .pack_and_bring_worker(worker, &have, from_name, to_name)
            .await
        {
            Err(Failed::Changed(_)) => self
                .pack_and_bring_worker(worker, &have, from_name, to_name)
                .await
                .map_err(Stopped::from),
            went => went.map_err(Stopped::from),
        }
    }

    async fn pack_and_bring_worker(
        &self,
        worker: &Follower,
        have: &[Value],
        from_name: &str,
        to_name: &str,
    ) -> Result<(), Failed> {
        // Not asked again, as with a coordinator: a lost answer ends by itself after five minutes,
        // and then the next try takes it.
        let pack = json!({
            "action": "crewPack", "have": have,
            "projectId": worker.project_id, "sessionId": worker.session_id,
            "fromName": from_name, "toName": to_name,
        });
        let packed = (self.ask)(Side::Old, pack)
            .await
            .map_err(|error| Failed::For(not_known_or_stays(error, from_name)))?;
        let move_id = text(&packed, "moveId");
        let brought = self
            .bring(&move_id, &packed["pack"], &worker.to_project, None, &[])
            .await;
        let received = match brought {
            Ok(received) => received,
            Err(error) => {
                self.call_off(&move_id).await;
                return Err(Failed::For(not_known_or_stays(error, to_name)));
            }
        };
        let mut place = received.clone();
        place["computer"] = json!(to_name);
        let row = json!({
            "moveId": move_id, "other": place,
            "seal": received["seal"], "counts": received["counts"],
        });
        // A row that is still open closes later.
        self.finish(&row, from_name).await.map(|_| ())
    }

    /// Both are connected: goes on with every move from the old one to the new one that stopped
    /// after the key was out, ends those that can't go on, and puts a copy to sleep that another
    /// one follows. Answers whether something is still left, to be tried again: also when an
    /// answer is missing, because nobody knows then.
    pub(super) async fn finish_what_was_left(&self, from_name: &str) -> bool {
        let list = || json!({ "action": "list" });
        // The new one first: whatever it got from a move under way is then in the old one's list.
        let new = (self.ask)(Side::New, list()).await;
        let (new, old) = match (new, (self.ask)(Side::Old, list()).await) {
            (Ok(new), Ok(old)) => (new, old),
            (new, old) => return [new, old].iter().any(is_missing),
        };
        let rows = |of: &Value, name: &str| of[name].as_array().cloned().unwrap_or_default();
        let is = |row: &Value, side: &str, state: &str, other: &Value| {
            row["side"] == side && row["state"] == state && row["other"]["serverId"] == *other
        };
        let mut left = false;
        for row in rows(&old, "unfinished") {
            if is(&row, "old", "released", &new["serverId"]) {
                left |= match self.finish(&row, from_name).await {
                    Ok(left_open) => left_open,
                    Err(Failed::For(Stopped::OnItsWay)) => true,
                    Err(_) => false,
                };
            }
        }
        let going = rows(&old, "unfinished");
        for row in rows(&new, "unfinished") {
            let goes = going.iter().any(|it| it["moveId"] == row["moveId"]);
            if goes || !is(&row, "new", "received", &old["serverId"]) {
                continue;
            }
            // Not one that is under way: a cancelled or dead one only says so again.
            let cancel = json!({ "action": "cancel", "moveId": row["moveId"] });
            let over = (self.ask)(Side::Old, cancel).await;
            left |= is_missing(&over);
            if over.is_ok_and(|answer| {
                matches!(
                    answer["state"].as_str(),
                    Some("ended" | "takenBack" | "forced")
                )
            }) {
                let drop = json!({ "action": "drop", "moveId": row["moveId"] });
                left |= is_missing(&(self.ask)(Side::New, drop).await);
            }
        }
        // Workers whose coordinator came and that didn't, because an app or a connection went away.
        for crew in rows(&new, "crews") {
            if crew["serverId"] != old["serverId"] {
                continue;
            }
            let [project_id, session_id, old_server] =
                ["projectId", "sessionId", "serverId"].map(|name| text(&crew, name));
            let lead = Lead {
                project_id: &project_id,
                session_id: &session_id,
                old_server: &old_server,
            };
            let workers: Vec<Follower> = rows(&crew, "workers").iter().map(Follower::of).collect();
            let to_name = text(&new, "computer");
            left |= self
                .bring_crew(&lead, &workers, (from_name, &to_name))
                .await
                .left;
        }
        for (earlier, later) in earlier_and_later(&rows(&old, "copies"), &rows(&new, "copies")) {
            left |= self.overrule(Side::Old, earlier, &new, later).await;
        }
        for (earlier, later) in earlier_and_later(&rows(&new, "copies"), &rows(&old, "copies")) {
            left |= self.overrule(Side::New, earlier, &old, later).await;
        }
        // Those that were put to sleep before and lost the connection then.
        for (side, of, other) in [(Side::Old, &old, &new), (Side::New, &new, &old)] {
            for row in rows(of, "asleep") {
                if row["other"]["serverId"] == other["serverId"] {
                    left |= !self.tell_what_it_did(side.clone(), &row["id"]).await;
                }
            }
        }
        left
    }

    /// The copy on `side` sleeps: what it was told and did since goes to the one that goes on, on
    /// the other side. Answers whether it has all of it.
    async fn tell_what_it_did(&self, side: Side, copy: &Value) -> bool {
        for _ in 0..MAIL_ROUNDS {
            let mail = json!({ "action": "mail", "moveId": copy });
            let Ok(mail) = self.ask(side.clone(), mail).await else {
                return false;
            };
            let mut brought = Vec::new();
            for message in mail["messages"].as_array().into_iter().flatten() {
                if !self.deliver(other(&side), copy, message).await {
                    return false;
                }
                brought.push(message["id"].clone());
            }
            let told = json!({ "action": "told", "moveId": copy, "mail": brought });
            match self.ask(side.clone(), told).await {
                Ok(answer) if answer["told"] == true => return true,
                // More came in between.
                Ok(_) => {}
                Err(_) => return false,
            }
        }
        false
    }

    /// `later` was made from `earlier`, so that one sleeps and tells what it did meanwhile. Answers
    /// whether anything of that isn't known to be done.
    async fn overrule(&self, side: Side, earlier: &Value, there: &Value, later: &Value) -> bool {
        // Nothing can start the earlier one again, so the later one has to be there still: the
        // steps before this may have taken a while, and the user can delete a chat any time.
        let list = (self.ask)(other(&side), json!({ "action": "list" })).await;
        let copies = list
            .as_ref()
            .ok()
            .and_then(|list| list["copies"].as_array());
        if !copies.is_some_and(|copies| copies.iter().any(|copy| copy["id"] == later["id"])) {
            return is_missing(&list);
        }
        let mut to = later.clone();
        to["serverId"] = there["serverId"].clone();
        to["computer"] = there["computer"].clone();
        let step = json!({
            "action": "overrule",
            "projectId": earlier["projectId"], "sessionId": earlier["sessionId"],
            "winner": later["id"], "winnerLine": later["line"], "to": to,
        });
        match (self.ask)(side.clone(), step).await {
            Ok(_) => !self.tell_what_it_did(side, &earlier["id"]).await,
            answer => is_missing(&answer),
        }
    }
}

fn not_known_or_stays(error: GxRpcError, computer: &str) -> Stopped {
    match error.unanswered || has_code(&error, UNDER_WAY) {
        true => Stopped::OnItsWay,
        false => Stopped::StaysThere(why(error, computer)),
    }
}

/// Asks the new computer whether the worker of `look` can come.
pub(super) fn crew_there(worker: &Follower, to_name: &str, look: &Value) -> Value {
    json!({
        "action": "crewThere", "projectId": worker.to_project, "toName": to_name, "look": look,
    })
}

/// The one of the two computers that `side` isn't.
fn other(side: &Side) -> Side {
    match side {
        Side::Old => Side::New,
        _ => Side::Old,
    }
}

/// No answer came, so nobody knows what became of the step.
pub(super) fn is_missing(answer: &Result<Value, GxRpcError>) -> bool {
    answer.as_ref().is_err_and(|error| error.unanswered)
}

enum Failed {
    /// Something changed after it was packed; it goes on where it was.
    Changed(String),
    For(Stopped),
}

impl From<Failed> for Stopped {
    fn from(failed: Failed) -> Self {
        match failed {
            Failed::Changed(line) => Self::StaysThere(line),
            Failed::For(stopped) => stopped,
        }
    }
}

/// The copies on one computer that a copy on the other one was made from, with that one.
fn earlier_and_later<'a>(here: &'a [Value], there: &'a [Value]) -> Vec<(&'a Value, &'a Value)> {
    let mut pairs = Vec::new();
    for earlier in here {
        let follows = |later: &&Value| {
            let line = later["line"].as_array();
            line.is_some_and(|line| line.contains(&earlier["id"]))
        };
        pairs.extend(there.iter().find(follows).map(|later| (earlier, later)));
    }
    pairs
}

/// Why `computer` couldn't lead the coordinator's workers.
fn not_reached(missing: &Value, computer: &str) -> Option<String> {
    let first = missing.as_array()?.iter().find(|it| it["why"] != "gone")?;
    let other = match text(first, "computer") {
        name if name.is_empty() => tr("another computer").to_string(),
        name => name,
    };
    Some(match first["why"].as_str() {
        Some("notConnected") => tr_args(
            "{computer} isn't connected to every computer this coordinator's workers run on. Connect it to them first.",
            &[("computer", computer)],
        ),
        Some("noAccess") => tr_args(
            "This coordinator has a worker on {other}. Turn on Agent access between {computer} and {other} first, so it can lead it from there.",
            &[("computer", computer), ("other", &other)],
        ),
        _ => tr_args(
            "{computer} couldn't read “{worker}” on {other}. Try again in a moment.",
            &[
                ("computer", computer),
                ("other", &other),
                ("worker", &text(&first["worker"], "title")),
            ],
        ),
    })
}

#[cfg(test)]
#[path = "coordinator_carry_tests.rs"]
mod tests;
