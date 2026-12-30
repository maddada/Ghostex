//! "Move all workers" in the Move Coordinator window: which of the coordinator's workers can go to
//! the picked computer, which the user left ticked, and bringing them once the coordinator is there
//! (coordinator_carry.rs `bring_crew`).

use std::collections::HashSet;

use ghostex_gx_core::{MachineId, RowWork, SessionKey};
use ghostex_i18n::{tr, tr_args};
use serde_json::{Value, json};

use super::coordinator_carry::{Between, CrewWent, Follower, Lead, Side, crew_there, why};
use super::coordinator_move::{ask_step, machine_of, not_connected};
use crate::GhostexGpuiApp;
use crate::app::window::{MoveCoordinatorCrew, MoveCoordinatorWorker};

/// What the window knows of the workers.
#[derive(Clone, Default)]
pub(super) struct Crew {
    on: bool,
    picked: Option<String>,
    /// Counts the looks, so an answer for a computer that isn't picked any more is dropped.
    look: u64,
    looking: bool,
    error: Option<String>,
    workers: Vec<Seen>,
    /// The ones the user took out.
    left_out: HashSet<String>,
}

/// A worker as both computers see it.
#[derive(Clone)]
struct Seen {
    follower: Follower,
    ends: Vec<String>,
    works: bool,
    stays: Option<String>,
}

impl Seen {
    fn id(&self) -> String {
        format!("{}:{}", self.follower.project_id, self.follower.session_id)
    }

    fn line(&self) -> Option<String> {
        if let Some(why) = &self.stays {
            return Some(tr_args("Stays here: {why}.", &[("why", why)]));
        }
        if !self.ends.is_empty() {
            return Some(tr_args("Ends: {jobs}", &[("jobs", &self.ends.join(", "))]));
        }
        self.works.then(|| tr("Running").to_string())
    }
}

fn texts(value: &Value) -> Vec<String> {
    let texts = value.as_array().into_iter().flatten();
    let texts = texts.filter_map(Value::as_str);
    texts.map(str::to_string).collect()
}

impl Crew {
    fn is_left_out(&self, seen: &Seen) -> bool {
        self.left_out.contains(&seen.id())
    }

    /// The ones that go.
    pub(super) fn followers(&self) -> Vec<Follower> {
        let goes = |seen: &&Seen| seen.stays.is_none() && !self.is_left_out(seen);
        match self.on && !self.looking && self.error.is_none() {
            true => (self.workers.iter().filter(goes))
                .map(|seen| seen.follower.clone())
                .collect(),
            false => Vec::new(),
        }
    }

    pub(super) fn drawn(&self) -> MoveCoordinatorCrew {
        let worker = |seen: &Seen| MoveCoordinatorWorker {
            id: seen.id(),
            title: seen.follower.title.clone(),
            line: seen.line(),
            can_go: seen.stays.is_none(),
            ticked: seen.stays.is_none() && !self.is_left_out(seen),
        };
        MoveCoordinatorCrew {
            on: self.on,
            looking: self.looking,
            error: self.error.clone(),
            workers: self.workers.iter().map(worker).collect(),
        }
    }
}

/// What the user reads once all of them came or stayed.
pub(super) fn went(coordinator: &str, computer: &str, went: &CrewWent) -> (String, Option<String>) {
    let title = match went.came.as_slice() {
        [] => tr_args(
            "{name} is on {computer} now",
            &[("name", coordinator), ("computer", computer)],
        ),
        [only] => tr_args(
            "{name} and {worker} are on {computer} now",
            &[
                ("name", coordinator),
                ("worker", only),
                ("computer", computer),
            ],
        ),
        came => tr_args(
            "{name} and {count} workers are on {computer} now",
            &[
                ("name", coordinator),
                ("count", &came.len().to_string()),
                ("computer", computer),
            ],
        ),
    };
    let stayed: Vec<String> = (went.stayed.iter())
        .map(|(name, why)| tr_args("{worker} stayed: {why}.", &[("worker", name), ("why", why)]))
        .collect();
    let mut lines = stayed;
    if went.left {
        lines.push(
            tr("The connection was lost. The others follow by themselves once both computers are connected.")
                .to_string(),
        );
    }
    (title, (!lines.is_empty()).then(|| lines.join("\n")))
}

impl GhostexGpuiApp {
    /// Another computer is picked, or the box was ticked or unticked.
    pub(super) fn move_coordinator_crew(
        &mut self,
        machine_id: Option<String>,
        on: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(about) = self.gx_store.coordinator_move.as_mut() else {
            return;
        };
        let crew = &mut about.crew;
        let same = crew.on == on && crew.picked == machine_id;
        if same && crew.error.is_none() {
            return;
        }
        crew.on = on;
        crew.picked = machine_id.clone();
        crew.look += 1;
        crew.error = None;
        crew.looking = false;
        crew.workers.clear();
        let (session, look) = (about.session.clone(), crew.look);
        // Without a computer there is nothing to ask yet.
        if let (true, Some(machine_id)) = (on, machine_id) {
            about.crew.looking = true;
            self.look_at_crew(session, machine_of(&machine_id), look, cx);
        }
        self.refresh_move_coordinator(cx);
    }

    pub(super) fn move_coordinator_worker(
        &mut self,
        id: String,
        goes: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        if let Some(about) = self.gx_store.coordinator_move.as_mut() {
            match goes {
                true => about.crew.left_out.remove(&id),
                false => about.crew.left_out.insert(id),
            };
            self.refresh_move_coordinator(cx);
        }
    }

    /// Asks both computers about each worker. Nothing stops.
    fn look_at_crew(
        &mut self,
        session: SessionKey,
        machine: MachineId,
        look: u64,
        cx: &mut gpui::Context<Self>,
    ) {
        let remotes = (
            self.gx_store_chat_move_remote(&session.machine),
            self.gx_store_chat_move_remote(&machine),
        );
        let names = (
            self.computer_called(&session.machine),
            self.computer_called(&machine),
        );
        cx.spawn(async move |this, cx| {
            let result = async {
                let (Some(old), Some(new)) = remotes else {
                    return Err(not_connected().message);
                };
                let step = json!({
                    "action": "crewLook",
                    "projectId": session.project_id, "sessionId": session.session_id,
                });
                let looks = ask_step(old, step)
                    .await
                    .map_err(|error| why(error, &names.0))?;
                let looks = looks["workers"].as_array().cloned().unwrap_or_default();
                let seen = this
                    .update(cx, |this, _| {
                        let seen = looks
                            .iter()
                            .map(|it| this.seen_worker(&session, &machine, it));
                        seen.collect::<Vec<Seen>>()
                    })
                    .map_err(|error| error.to_string())?;
                let mut all = Vec::new();
                for (mut seen, look) in seen.into_iter().zip(&looks) {
                    if seen.stays.is_none() {
                        let step = crew_there(&seen.follower, &names.1, look);
                        let there = ask_step(new.clone(), step)
                            .await
                            .map_err(|error| why(error, &names.1))?;
                        seen.stays = there["stays"].as_str().map(str::to_string);
                    }
                    all.push(seen);
                }
                Ok(all)
            }
            .await;
            let _ = this.update(cx, |this, cx| {
                let about = this.gx_store.coordinator_move.as_mut();
                let Some(about) =
                    about.filter(|about| about.session == session && about.crew.look == look)
                else {
                    return;
                };
                about.crew.looking = false;
                match result {
                    Ok(workers) => about.crew.workers = workers,
                    Err(error) => about.crew.error = Some(error),
                }
                this.refresh_move_coordinator(cx);
            });
        })
        .detach();
    }

    fn seen_worker(&self, coordinator: &SessionKey, machine: &MachineId, look: &Value) -> Seen {
        let text = |name: &str| look[name].as_str().unwrap_or_default().to_string();
        let its = SessionKey {
            machine: coordinator.machine.clone(),
            project_id: text("projectId").into(),
            session_id: text("sessionId").into(),
        };
        let to_project = self.same_project_on(&its, machine);
        let gone = || tr("its project isn't there").to_string();
        Seen {
            stays: (look["stays"].as_str().map(str::to_string))
                .or_else(|| to_project.is_none().then(gone)),
            ends: texts(&look["ends"]),
            works: look["works"] == true,
            follower: Follower {
                project_id: text("projectId"),
                session_id: text("sessionId"),
                title: text("title"),
                to_project: to_project.unwrap_or_default(),
            },
        }
    }

    /// The coordinator is open on `machine` as `project_id` and `session_id`: its workers follow.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn bring_coordinator_crew(
        &mut self,
        coordinator: String,
        from: &SessionKey,
        machine: &MachineId,
        (project_id, session_id, old_server): (String, String, String),
        crew: Vec<Follower>,
        cx: &mut gpui::Context<Self>,
    ) {
        let remotes = (
            self.gx_store_chat_move_remote(&from.machine),
            self.gx_store_chat_move_remote(machine),
        );
        // Without one of them the next connection goes on with it.
        let (Some(old), Some(new)) = remotes else {
            return;
        };
        let names = (
            self.computer_called(&from.machine),
            self.computer_called(machine),
        );
        let rows: Vec<SessionKey> = (crew.iter())
            .map(|worker| SessionKey {
                machine: from.machine.clone(),
                project_id: worker.project_id.clone().into(),
                session_id: worker.session_id.clone().into(),
            })
            .collect();
        for row in &rows {
            self.gx_store_say_row_work(row, Some(RowWork::Moving), cx);
        }
        // The pass that finishes what was left would bring the same ones.
        self.gx_store.coordinator_crews_on_the_way += 1;
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let between = Between {
                ask: async |side, step| match side {
                    Side::Old => ask_step(old.clone(), step).await,
                    Side::New => ask_step(new.clone(), step).await,
                    Side::At(_) => Err(not_connected()),
                },
                wait: async |time| executor.timer(time).await,
            };
            let lead = Lead {
                project_id: &project_id,
                session_id: &session_id,
                old_server: &old_server,
            };
            let result = between.bring_crew(&lead, &crew, (&names.0, &names.1)).await;
            let _ = this.update(cx, |this, cx| {
                let on_the_way = &mut this.gx_store.coordinator_crews_on_the_way;
                *on_the_way = on_the_way.saturating_sub(1);
                for row in &rows {
                    this.gx_store_say_row_work(row, None, cx);
                }
                let (title, description) = went(&coordinator, &names.1, &result);
                let level = match result.stayed.is_empty() && !result.left {
                    true => "success",
                    false => "warning",
                };
                this.receive_gpui_app_toast_bridge_message(
                    &json!({
                        "type": "toast", "level": level, "title": title,
                        "description": description,
                    }),
                    cx,
                );
                this.finish_coordinator_moves(cx);
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(title: &str, stays: Option<&str>) -> Seen {
        Seen {
            follower: Follower {
                project_id: "P1".into(),
                session_id: title.into(),
                title: title.into(),
                to_project: "P1".into(),
            },
            ends: Vec::new(),
            works: false,
            stays: stays.map(str::to_string),
        }
    }

    #[test]
    fn only_ticked_workers_that_can_go_follow() {
        let mut crew = Crew {
            on: true,
            workers: vec![
                seen("Paint", None),
                seen("Glue", Some("a rebase is open")),
                seen("Oil", None),
            ],
            ..Crew::default()
        };
        let names = |crew: &Crew| -> Vec<String> {
            let followers = crew.followers().into_iter();
            followers.map(|it| it.title).collect()
        };
        assert_eq!(names(&crew), ["Paint", "Oil"]);
        crew.left_out.insert("P1:Oil".into());
        assert_eq!(names(&crew), ["Paint"]);
        let drawn = crew.drawn();
        let ticks: Vec<bool> = drawn.workers.iter().map(|it| it.ticked).collect();
        assert_eq!(ticks, [true, false, false]);
        assert_eq!(
            drawn.workers[1].line.as_deref(),
            Some("Stays here: a rebase is open.")
        );
        // Unticked, or while nobody knows yet, none goes.
        crew.looking = true;
        assert!(names(&crew).is_empty());
        crew.looking = false;
        crew.on = false;
        assert!(names(&crew).is_empty());
    }

    #[test]
    fn a_worker_says_which_commands_end() {
        let mut worker = seen("Paint", None);
        assert_eq!(worker.line(), None);
        worker.works = true;
        assert_eq!(worker.line().as_deref(), Some("Running"));
        worker.ends = vec!["npm run dev".into(), "tail -f log".into()];
        assert_eq!(
            worker.line().as_deref(),
            Some("Ends: npm run dev, tail -f log")
        );
    }

    #[test]
    fn the_end_names_who_stayed_and_why() {
        let result = CrewWent {
            came: vec!["Oil".into(), "Wax".into()],
            stayed: vec![("Paint".into(), "a rebase is open".into())],
            left: false,
        };
        let (title, lines) = went("Shop lead", "Studio PC", &result);
        assert_eq!(title, "Shop lead and 2 workers are on Studio PC now");
        assert_eq!(lines.as_deref(), Some("Paint stayed: a rebase is open."));
    }
}
