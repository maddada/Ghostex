//! From the words to a coordinator: which one, the ten seconds to undo, and the message.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use ghostex_gx_core::{MachineId, SessionKey};
use ghostex_hey_ghostex::words::{self, Ending, Target};
use gpui::{Context, Task};
use serde_json::{Value, json};

use super::state::{Outgoing, Pick, Picked, Stage};
use crate::GhostexGpuiApp;
use crate::app::ghostex_capture::{save, send};
use crate::app::gx_store::{gx_rpc, gx_rpc_with_timeout};
use crate::app::model::GpuiRemoteGxserverRequestTarget;

/// CDXC:HeyGhostex 2026-12-24 DECISION: User approved the Live page (Q2472 "Build it"): it goes out by itself, and Undo works for 10 seconds. The message waits here that long, because a coordinator that got it has started on it.
pub(super) const UNDO_FOR: Duration = Duration::from_secs(10);
/// A small model picks among the coordinators.
const PICK_TIMEOUT: Duration = Duration::from_secs(40);
/// The most the user is asked to choose between.
const MOST_ASKED: usize = 4;
/// After a start, a computer may need this long to be connected again.
const LEFT_OVER_TRIES: u32 = 24;
const LEFT_OVER_EVERY: Duration = Duration::from_secs(5);

type Remote = Option<GpuiRemoteGxserverRequestTarget>;

impl GhostexGpuiApp {
    /// The coordinators of every connected computer.
    pub(super) fn hey_ghostex_targets(&self) -> Vec<Target> {
        let now = chrono::Utc::now().timestamp_millis().max(0) as u64;
        self.gx_store_capture_targets(now)
            .into_iter()
            .flat_map(|project| {
                let (name, computer) = (project.title, project.machine);
                let coordinators = project
                    .sessions
                    .into_iter()
                    .filter(|session| session.coordinator);
                coordinators.map(move |session| Target {
                    id: session.sidebar_session_id,
                    title: session.title,
                    project: name.clone(),
                    computer: computer.clone(),
                    main: session.main_coordinator,
                })
            })
            .collect()
    }

    /// Asks which coordinator `words` are for, while the user may still go on talking.
    pub(super) fn pick_hey_ghostex_target(&mut self, words: &str, cx: &mut Context<Self>) {
        let last = self.hey_ghostex.saved.last_target.clone();
        let Some(talk) = self.hey_ghostex.talk.as_mut() else {
            return;
        };
        if talk.pick.as_ref().is_some_and(|pick| pick.words == words) {
            return;
        }
        let targets = talk.targets.clone();
        let mains = || -> Vec<Target> {
            let mut mains = targets.clone();
            mains.sort_by_key(|target| (last.as_ref() != Some(&target.id), !target.main));
            mains.truncate(MOST_ASKED);
            mains
        };
        let known = words::named(words, &targets).cloned();
        let answer = match (known, targets.as_slice()) {
            (Some(target), _) => Some(Picked::One(target)),
            (None, [only]) => Some(Picked::One(only.clone())),
            // Only circles: there is nothing to pick by.
            (None, _) if words.trim().is_empty() => Some(Picked::Ask(mains())),
            _ => None,
        };
        let asking = if answer.is_some() {
            Task::ready(())
        } else {
            let request = json!({
                "text": words,
                "screen": talk.front,
                "lastId": last,
                "targets": targets.iter().map(|target| json!({
                    "id": target.id,
                    "title": target.title,
                    "project": target.project,
                    "computer": target.computer,
                    "main": target.main,
                })).collect::<Vec<_>>(),
            });
            let fallback = mains();
            cx.spawn(async move |this, cx| {
                let answer =
                    gx_rpc_with_timeout(None, "/api/heyGhostexPick", request, PICK_TIMEOUT).await;
                let find = |id: &Value| {
                    targets
                        .iter()
                        .find(|target| id == &json!(target.id))
                        .cloned()
                };
                let picked = answer.ok().and_then(|answer| {
                    if let Some(target) = find(&answer["pick"]) {
                        return Some(Picked::One(target));
                    }
                    let asked: Vec<Target> =
                        answer["ask"].as_array()?.iter().filter_map(find).collect();
                    (!asked.is_empty()).then_some(Picked::Ask(asked))
                });
                let _ = this.update(cx, |app, cx| {
                    if let Some(pick) = app
                        .hey_ghostex
                        .talk
                        .as_mut()
                        .and_then(|talk| talk.pick.as_mut())
                    {
                        pick.answer = Some(picked.unwrap_or(Picked::Ask(fallback)));
                    }
                    app.go_on_with_hey_ghostex(cx);
                });
            })
        };
        talk.pick = Some(Pick {
            words: words.to_string(),
            answer,
            _asking: asking,
        });
        self.redraw_hey_ghostex(cx);
    }

    /// The final words are there: makes them a message, with the circles where they were drawn.
    pub(super) fn compose_hey_ghostex(&mut self, text: String, cx: &mut Context<Self>) {
        let Some(talk) = self.hey_ghostex.talk.as_ref() else {
            return;
        };
        let said = words::without_name(&text, &self.hey_ghostex.saved.like);
        let said = match words::ending(said) {
            Ending::Over(before) => before,
            _ => said,
        };
        let said = words::sentence(said.trim());
        if said.is_empty() && talk.circles.is_empty() {
            return self.hey_ghostex_note(
                "I didn't catch that",
                "Say \u{201c}Hey Ghostex\u{201d} to try again.",
                cx,
            );
        }
        if talk.targets.is_empty() {
            return self.hey_ghostex_note(
                "There is no coordinator yet",
                "Start one in Ghostex first. What you said is in Past recordings.",
                cx,
            );
        }
        let places: Vec<(u32, usize)> = talk
            .circles
            .iter()
            .map(|circle| {
                let after = circle.said.count_in(&said).unwrap_or(circle.after);
                (circle.number, after)
            })
            .collect();
        let mut message = words::with_circles(&said, &places);
        let front = if talk.front.is_empty() {
            String::new()
        } else {
            format!(" On screen: {}.", talk.front)
        };
        message.push_str(&format!(
            "\n\n(Spoken with Hey Ghostex, so a word may be misheard.{front})"
        ));
        let pictures: Vec<_> = talk
            .circles
            .iter()
            .map(|circle| (circle.number, circle.picture.clone()))
            .collect();
        // Asked already with the words as they were spoken; a name that only the final words have counts.
        let named = words::named(&said, &talk.targets).cloned();
        let asked = talk.pick.is_some();
        match (named, asked) {
            (None, true) => {}
            (Some(target), true) => {
                if let Some(pick) = self
                    .hey_ghostex
                    .talk
                    .as_mut()
                    .and_then(|talk| talk.pick.as_mut())
                {
                    pick.answer = Some(Picked::One(target));
                }
            }
            (_, false) => self.pick_hey_ghostex_target(&said, cx),
        }
        let Some(began) = self.hey_ghostex.talk.as_ref().map(|talk| talk.began) else {
            return;
        };
        let saved = cx.background_executor().spawn(async move {
            pictures
                .into_iter()
                .map(|(number, picture)| Ok((number, save::save_png(&picture, true)?)))
                .collect::<Result<Vec<(u32, PathBuf)>, String>>()
        });
        cx.spawn(async move |this, cx| {
            let saved = saved.await;
            let _ = this.update(cx, |app, cx| match saved {
                // Cancelled meanwhile, and perhaps another one began.
                _ if app
                    .hey_ghostex
                    .talk
                    .as_ref()
                    .is_none_or(|talk| talk.began != began) => {}
                Ok(pictures) => {
                    if let Some(talk) = app.hey_ghostex.talk.as_mut()
                        && let Stage::Finishing { message: ready } = &mut talk.stage
                    {
                        *ready = Some(Outgoing {
                            text: message,
                            pictures,
                            request_id: uuid::Uuid::new_v4().to_string(),
                            ..Default::default()
                        });
                    }
                    app.go_on_with_hey_ghostex(cx);
                }
                Err(problem) => app.hey_ghostex_note("Couldn't save the pictures", &problem, cx),
            });
        })
        .detach();
    }

    /// Goes on once both the message and the coordinator are there.
    fn go_on_with_hey_ghostex(&mut self, cx: &mut Context<Self>) {
        self.redraw_hey_ghostex(cx);
        let Some(talk) = self.hey_ghostex.talk.as_mut() else {
            return;
        };
        let (Stage::Finishing { message }, Some(picked)) = (
            &mut talk.stage,
            talk.pick.as_ref().and_then(|pick| pick.answer.clone()),
        ) else {
            return;
        };
        let Some(message) = message.take() else {
            return;
        };
        match picked {
            Picked::One(target) => self.send_hey_ghostex_to(target, message, cx),
            Picked::Ask(targets) => {
                talk.stage = Stage::Choosing {
                    targets,
                    message,
                    since: Instant::now(),
                };
                self.listen_for_hey_ghostex_choice();
            }
        }
    }

    pub(super) fn choose_hey_ghostex_target(&mut self, target: Target, cx: &mut Context<Self>) {
        let Some(talk) = self.hey_ghostex.talk.as_mut() else {
            return;
        };
        let Stage::Choosing { message, .. } = &mut talk.stage else {
            return;
        };
        let message = std::mem::take(message);
        self.stop_hey_ghostex_choice(cx);
        self.send_hey_ghostex_to(target, message, cx);
    }

    fn send_hey_ghostex_to(
        &mut self,
        target: Target,
        mut message: Outgoing,
        cx: &mut Context<Self>,
    ) {
        message.target = target.id;
        message.title = target.title;
        self.hey_ghostex.saved.waiting = Some(message.clone());
        self.hey_ghostex.saved.save();
        if let Some(talk) = self.hey_ghostex.talk.as_mut() {
            talk.stage = Stage::Going {
                message,
                at: Instant::now() + UNDO_FOR,
            };
            // Another width: the window is opened anew at its place.
            talk.window.close(cx);
        }
        self.show_hey_ghostex_tab(cx);
        self.show_hey_ghostex_card(cx);
    }

    /// Open: it goes now, and Ghostex shows the coordinator.
    pub(super) fn open_hey_ghostex_message(&mut self, cx: &mut Context<Self>) {
        let target = match self.hey_ghostex.talk.as_ref().map(|talk| &talk.stage) {
            Some(Stage::Going { message, .. }) => message.target.clone(),
            _ => return,
        };
        self.send_hey_ghostex_now(cx);
        if let Some(session) = SessionKey::parse_sidebar_session_id(&target) {
            self.open_ghostex_capture_session(&session, cx);
        }
    }

    /// The ten seconds are over, or the user asked for it now.
    pub(super) fn send_hey_ghostex_now(&mut self, cx: &mut Context<Self>) {
        let message = match self.hey_ghostex.talk.as_ref().map(|talk| &talk.stage) {
            Some(Stage::Going { message, .. } | Stage::Failed { message, .. }) => message.clone(),
            _ => return,
        };
        self.close_hey_ghostex_talk(cx);
        let sending = self.deliver_hey_ghostex(&message);
        cx.spawn(async move |this, cx| {
            let sent = sending.await;
            let _ = this.update(cx, |app, cx| match sent {
                Ok(()) => app.hey_ghostex_sent(&message),
                Err(problem) => app.hey_ghostex_failed(message, problem, cx),
            });
        })
        .detach();
    }

    fn hey_ghostex_sent(&mut self, message: &Outgoing) {
        let saved = &mut self.hey_ghostex.saved;
        saved.last_target = Some(message.target.clone());
        if saved
            .waiting
            .as_ref()
            .is_some_and(|waiting| waiting.request_id == message.request_id)
        {
            saved.waiting = None;
        }
        saved.save();
    }

    fn hey_ghostex_failed(&mut self, message: Outgoing, problem: String, cx: &mut Context<Self>) {
        // The user knows now that it wasn't sent, so the next start doesn't send it either.
        self.hey_ghostex.saved.waiting = None;
        self.hey_ghostex.saved.save();
        if self.hey_ghostex.talk.is_some() {
            // The user is saying the next thing already: Ghostex itself tells.
            let title = format!("Couldn't send to {}", message.title);
            return self.dispatch_gpui_app_modal_toast("warning", &title, &problem, cx);
        }
        self.start_hey_ghostex_stage(Stage::Failed { message, problem }, String::new(), cx);
        self.show_hey_ghostex_card(cx);
    }

    /// Undo, ✕, a pause and turning it off: the message is not sent after all.
    pub(super) fn forget_hey_ghostex_message(&mut self) {
        let undone = matches!(
            self.hey_ghostex.talk.as_ref().map(|talk| &talk.stage),
            Some(Stage::Going { .. } | Stage::Failed { .. })
        );
        if undone {
            self.hey_ghostex.saved.waiting = None;
            self.hey_ghostex.saved.save();
        }
    }

    /// Ghostex quit within the ten seconds: the message goes out now. Not while Hey Ghostex is paused
    /// or off: then it was stopped, not cut off by the quit (`sync_hey_ghostex`).
    pub(super) fn send_hey_ghostex_left_over(&mut self, cx: &mut Context<Self>) {
        let Some(message) = self.hey_ghostex.saved.waiting.clone() else {
            return;
        };
        if self.hey_ghostex.saved.paused || !self.hey_ghostex.on {
            self.hey_ghostex.saved.waiting = None;
            self.hey_ghostex.saved.save();
            return;
        }
        cx.spawn(async move |this, cx| {
            let mut problem = String::new();
            for _ in 0..LEFT_OVER_TRIES {
                cx.background_executor().timer(LEFT_OVER_EVERY).await;
                let Ok(sending) = this.update(cx, |app, _| app.deliver_hey_ghostex(&message))
                else {
                    return;
                };
                match sending.await {
                    Ok(()) => {
                        let _ = this.update(cx, |app, _| app.hey_ghostex_sent(&message));
                        return;
                    }
                    Err(error) => problem = error,
                }
            }
            let _ = this.update(cx, |app, cx| app.hey_ghostex_failed(message, problem, cx));
        })
        .detach();
    }

    fn deliver_hey_ghostex(
        &self,
        message: &Outgoing,
    ) -> impl Future<Output = Result<(), String>> + use<> {
        let key = SessionKey::parse_sidebar_session_id(&message.target);
        let remote: Result<Remote, String> = match key.as_ref().map(|key| &key.machine) {
            None => Err("That coordinator is gone.".to_string()),
            Some(MachineId::Local) => Ok(None),
            Some(MachineId::Remote(id)) => self
                .gpui_remote_gxserver_request_target(id)
                .map(Some)
                .ok_or_else(|| "Its computer isn't connected.".to_string()),
        };
        let message = message.clone();
        async move {
            let (Some(key), remote) = (key, remote?) else {
                return Err("That coordinator is gone.".to_string());
            };
            let pictures =
                send::upload_images(&remote, &key.project_id, &key.session_id, &message.pictures)
                    .await?;
            gx_rpc(
                remote,
                "/api/sendSessionChatMessage",
                json!({
                    "projectId": key.project_id,
                    "sessionId": key.session_id,
                    "text": send::compose(&message.text, &pictures),
                    // The same on every try, so a message that did arrive isn't sent twice.
                    "sendRequestId": message.request_id,
                }),
            )
            .await
            .map(|_| ())
            .map_err(|error| error.message)
        }
    }
}
