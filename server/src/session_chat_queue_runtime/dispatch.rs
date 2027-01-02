use super::*;

impl SessionChatQueueRuntime {
    /*
    The whole readiness pass, synchronous so the SQLite connection is opened,
    used and dropped without ever crossing an await point.
    */
    pub(super) fn collect_ready_deliveries(&self) -> Vec<ReadyDelivery> {
        let Ok(targets) = list_sessions_with_pending_queue(&self.paths) else {
            return Vec::new();
        };
        self.retain_gates(&targets);
        if targets.is_empty() {
            return Vec::new();
        }
        let Ok(db) = open_gxserver_database(&self.paths) else {
            return Vec::new();
        };
        let repository = DomainRepository::new(&db, self.server_id.as_str());
        let now = Utc::now();
        let generated_at = now.to_rfc3339_opts(SecondsFormat::Millis, true);
        let mut ready: Vec<ReadyDelivery> = Vec::new();
        let mut blocked: Vec<(String, String, String, String)> = Vec::new();
        let mut to_wake: Vec<(String, String, String)> = Vec::new();
        let mut to_publish: Vec<(String, String)> = Vec::new();
        let mut to_notify: Vec<(String, String, StuckReport)> = Vec::new();
        let mut stale: Vec<(String, String, String, String)> = Vec::new();

        for (project_id, session_id) in targets {
            let key = session_queue_key(&project_id, &session_id);
            let assessment = self.assess(
                &db,
                &repository,
                &project_id,
                &session_id,
                &key,
                now,
                &generated_at,
            );
            // CDXC:SessionChat 2026-11-12 WHY: GitHub #555 review: a row put back for a missing
            // input box has two minutes before a further miss marks it Not sent, and that clock ran
            // on while an approval waited for the user, so a row held through a long approval
            // failed on its next miss. Time the row waits for the user's answer does not count.
            if let Assessment::Hold {
                prompt_id,
                reason: WaitReason::Answer,
                ..
            } = &assessment
            {
                self.composer_holds.restart_clock(&key, prompt_id, now);
            }
            let held = match &assessment {
                Assessment::Hold {
                    prompt_id, reason, ..
                } => Some(Some((prompt_id.as_str(), reason.clone()))),
                Assessment::HoldAndWake(prompt_id) => Some(Some((
                    prompt_id.as_str(),
                    asleep_wait_reason(
                        repository
                            .get_session(&project_id, &session_id)
                            .ok()
                            .flatten()
                            .as_ref(),
                    ),
                ))),
                Assessment::Skip | Assessment::Fail { .. } | Assessment::DropStale { .. } => {
                    Some(None)
                }
                // A delivery in flight or about to start may put the row back (a held send), so
                // its wait clock, the ladder's clock and its words stand until the row is gone.
                Assessment::Deliver(_) | Assessment::Delivering => None,
            };
            if let Some(held) = held {
                let noted = self.note_wait(
                    &key,
                    held.as_ref().map(|(id, reason)| (*id, reason)),
                    now,
                    |waited| {
                        crate::session_chat_slow_start::slow_agent(&project_id, &session_id, waited)
                    },
                    || (self.composer_reader)(&project_id, &session_id).screen_tail,
                );
                if noted.changed {
                    to_publish.push((project_id.clone(), session_id.clone()));
                }
                if let Some(stuck) = noted.stuck {
                    to_notify.push((project_id.clone(), session_id.clone(), stuck));
                }
            }
            match assessment {
                Assessment::Skip | Assessment::Delivering => {}
                Assessment::Deliver(delivery) => ready.push(delivery),
                Assessment::Fail { prompt_id, reason } => {
                    blocked.push((project_id, session_id, prompt_id, reason));
                }
                Assessment::DropStale { prompt_id, reason } => {
                    stale.push((project_id, session_id, prompt_id, reason));
                }
                Assessment::HoldAndWake(prompt_id) => {
                    to_wake.push((project_id, session_id, prompt_id));
                }
                Assessment::Hold {
                    prompt_id,
                    startup_send,
                    reason,
                } => {
                    if let Some(delivery) = self.watchdog(
                        &repository,
                        &project_id,
                        &session_id,
                        &key,
                        &prompt_id,
                        startup_send,
                        &reason,
                        now,
                        &generated_at,
                    ) {
                        let head =
                            read_session_chat_queue_snapshot_with(&db, &project_id, &session_id)
                                .queue
                                .into_iter()
                                .find(|prompt| prompt.id == delivery.prompt_id);
                        if let Some(reason) = head.as_ref().and_then(|head| {
                            self.stale_stall_report_at_delivery(
                                &db,
                                &repository,
                                head,
                                &generated_at,
                            )
                        }) {
                            let noted = self.note_wait(
                                &key,
                                None,
                                now,
                                |_| None,
                                || (self.composer_reader)(&project_id, &session_id).screen_tail,
                            );
                            if noted.changed {
                                to_publish.push((project_id.clone(), session_id.clone()));
                            }
                            stale.push((project_id, session_id, delivery.prompt_id, reason));
                        } else {
                            ready.push(delivery);
                        }
                    }
                }
            }
        }
        drop(repository);
        drop(db);

        for (project_id, session_id) in to_publish {
            (self.publisher_factory)(&project_id, &session_id)();
        }
        for (project_id, session_id, stuck) in to_notify {
            crate::session_chat_send_diagnostics::record_send_recovery_from_worker(
                "sessionChatQueueStuckOnInputBox",
                &project_id,
                &session_id,
                &stuck.text,
                &stuck.screen,
            );
            (self.stuck_notifier)(&project_id, &session_id, &stuck.body, &stuck.visible);
        }
        for (project_id, session_id, prompt_id, reason) in blocked {
            if let Ok(snapshot) = fail_session_chat_queued_prompt(
                &self.paths,
                &project_id,
                &session_id,
                &prompt_id,
                &reason,
            ) {
                (self.publisher_factory)(&project_id, &session_id)();
                if let Some(prompt) = snapshot.queue.iter().find(|prompt| prompt.id == prompt_id) {
                    self.notify_sender(&project_id, &session_id, &prompt.id, &prompt.text, &reason);
                }
            }
            self.reset_gate(&session_queue_key(&project_id, &session_id));
        }
        for (project_id, session_id, prompt_id, reason) in stale {
            if crate::session_chat_queue::drop_queued_prompt(
                &self.paths,
                &project_id,
                &session_id,
                &prompt_id,
            ) {
                crate::session_chat_send_diagnostics::record_send_recovery_from_worker(
                    "sessionChatQueueDroppedStaleReport",
                    &project_id,
                    &session_id,
                    &reason,
                    &[],
                );
                (self.publisher_factory)(&project_id, &session_id)();
            }
            self.reset_gate(&session_queue_key(&project_id, &session_id));
        }
        for (project_id, session_id, prompt_id) in to_wake {
            if crate::session_chat_queue::hold_queued_prompt_for_wake(
                &self.paths,
                &project_id,
                &session_id,
                &prompt_id,
            ) {
                (self.publisher_factory)(&project_id, &session_id)();
                // Seeds the wake check's backoff, so the next ticks do not wake it again at once.
                self.composer_holds.wake_check_due(
                    &session_queue_key(&project_id, &session_id),
                    &prompt_id,
                    now,
                );
                (self.waker)(&project_id, &session_id, &prompt_id);
            }
        }
        ready
    }

    pub(super) async fn deliver(&self, key: String, ready: ReadyDelivery) {
        if ready.input_box_reload {
            let prompt_id = ready.prompt_id.clone();
            if (self.input_box_reloader)(ready.project_id, ready.session_id, ready.prompt_id).await
            {
                self.settle_input_box_reload(&key, &prompt_id);
            }
            self.composer_holds.clear(&key);
            self.reset_gate(&key);
            self.finish_delivery(&key);
            return;
        }
        if let Some(selection) = ready.model_selection {
            (self.model_selector)(
                ready.project_id.clone(),
                ready.session_id.clone(),
                selection,
            )
            .await;
            self.reset_gate(&key);
            self.finish_delivery(&key);
            let still_pending = open_gxserver_database(&self.paths).ok().is_some_and(|db| {
                crate::session_chat_model_selection::read_pending(
                    &db,
                    &ready.project_id,
                    &ready.session_id,
                )
                .is_some_and(|current| current.state != "failed")
            });
            if !still_pending {
                kick_session_chat_queue();
            }
            return;
        }
        let sender = (self.sender_factory)(&ready.project_id, &ready.session_id);
        /*
        The shared claim → send → settle path. It deletes the row on success and
        marks it `failed` with the reason on error, so "Send now" and the
        scheduler can never both deliver the same row.
        */
        let may_hold =
            self.composer_holds
                .may_hold(&key, &ready.prompt_id, ready.startup_send, Utc::now());
        let delivered = deliver_session_chat_queued_prompt(
            &self.paths,
            &self.server_id,
            &ready.project_id,
            &ready.session_id,
            &ready.prompt_id,
            &sender,
            crate::session_chat_queue::SessionChatQueueDeliveryOptions {
                hold_when_composer_missing: may_hold,
                allow_paused: false,
            },
        )
        .await;
        let mut kick_next = false;
        if let Ok(delivery) = &delivered {
            (self.publisher_factory)(&ready.project_id, &ready.session_id)();
            if delivery.held_for_draft {
                // A ready terminal would otherwise claim and requeue the same report on every
                // publication. Keep the short retry spacing without spending the missing-box budget.
                let now = Utc::now();
                self.composer_holds
                    .restart_clock(&key, &ready.prompt_id, now);
                self.composer_holds
                    .record(&key, &ready.prompt_id, true, now);
            } else if delivery.held_for_prompt || delivery.held_for_busy {
                // Waiting on the user's answer or an active Native reply is no missing input box
                // (session_chat_queue.rs).
                self.composer_holds
                    .restart_clock(&key, &ready.prompt_id, Utc::now());
            } else if delivery.held {
                self.composer_holds
                    .record(&key, &ready.prompt_id, ready.startup_send, Utc::now());
            } else {
                self.composer_holds.clear(&key);
            }
            if let Ok(mut gates) = self.gates.lock() {
                let gate = gates.entry(key.clone()).or_default();
                if delivery.sent {
                    gate.delivered_at = Some(Utc::now());
                }
                gate.terminal_draft = delivery.held_for_draft.then(|| ready.prompt_id.clone());
                gate.agent_not_running = delivery
                    .held_agent_not_running
                    .then(|| ready.prompt_id.clone());
            }
            if delivery.sent
                && delivery
                    .snapshot
                    .queue
                    .iter()
                    .any(|prompt| prompt.startup_send && prompt.state == "queued")
            {
                kick_next = true;
            }
            if let Some(reason) = delivery.error_message.as_deref() {
                crate::session_chat_send_diagnostics::record_send_recovery_from_worker(
                    "sessionChatQueueNotSent",
                    &ready.project_id,
                    &ready.session_id,
                    reason,
                    &[],
                );
                if let Some(prompt) = delivery
                    .snapshot
                    .queue
                    .iter()
                    .find(|prompt| prompt.id == ready.prompt_id)
                {
                    self.notify_sender(
                        &ready.project_id,
                        &ready.session_id,
                        &prompt.id,
                        &prompt.text,
                        reason,
                    );
                }
            }
        }
        /*
        ONE prompt per idle window, whatever happened: a fresh stability window
        has to elapse before the next row is even considered.
        */
        self.reset_gate(&key);
        self.finish_delivery(&key);
        if kick_next {
            kick_session_chat_queue();
        }
    }

    /// Whether the reload step is due for this held row now: not settled yet, and past the wait
    /// after a passing refusal. Answering yes starts that wait.
    pub(super) fn claim_input_box_reload(
        &self,
        key: &str,
        prompt_id: &str,
        now: DateTime<Utc>,
    ) -> bool {
        self.gates.lock().is_ok_and(|mut gates| {
            gates
                .get_mut(key)
                .and_then(|gate| gate.input_box_hold.as_mut())
                .filter(|hold| {
                    hold.prompt_id == prompt_id
                        && !hold.reload_done
                        && hold.reload_retry_at.is_none_or(|at| now >= at)
                })
                .map(|hold| {
                    hold.reload_retry_at =
                        Some(now + chrono::Duration::milliseconds(INPUT_BOX_RELOAD_RETRY_MS));
                })
                .is_some()
        })
    }

    /// The reload step ran, or was refused for good, for this row: it is not tried again.
    fn settle_input_box_reload(&self, key: &str, prompt_id: &str) {
        if let Ok(mut gates) = self.gates.lock() {
            if let Some(hold) = gates
                .get_mut(key)
                .and_then(|gate| gate.input_box_hold.as_mut())
                .filter(|hold| hold.prompt_id == prompt_id)
            {
                hold.reload_done = true;
            }
        }
    }

    pub(super) fn notice_confirmed(
        &self,
        key: &str,
        prompt_id: &str,
        title: &str,
        now: DateTime<Utc>,
    ) -> bool {
        self.gates.lock().is_ok_and(|mut gates| {
            let gate = gates.entry(key.to_string()).or_default();
            notice_check_confirmed(&mut gate.notice_check, prompt_id, title, now)
        })
    }

    /// Logs, once per row, that the input-box ladder hands it to the send path.
    pub(super) fn log_last_resort(
        &self,
        project_id: &str,
        session_id: &str,
        prompt_id: &str,
        composer: &crate::session_chat_composer::SessionChatComposerReadiness,
    ) {
        let first = self.gates.lock().is_ok_and(|mut gates| {
            gates
                .get_mut(&session_queue_key(project_id, session_id))
                .and_then(|gate| gate.input_box_hold.as_mut())
                .filter(|hold| hold.prompt_id == prompt_id && !hold.last_resort_logged)
                .map(|hold| hold.last_resort_logged = true)
                .is_some()
        });
        if first {
            crate::session_chat_send_diagnostics::record_send_recovery_from_worker(
                "sessionChatQueueLastResort",
                project_id,
                session_id,
                &format!(
                    "{} Sending through the send path, which checks the screen again.",
                    composer.reason.as_deref().unwrap_or_default()
                ),
                &composer.screen_tail,
            );
        }
    }

    /// Moves the head row's wait clock and puts the words for why it waits on the row (after a
    /// minute), clearing a previous head's. Answers whether the row's words changed, so the
    /// caller republishes the queue, and the bell notification due for a row stuck on the input
    /// box. A wait for anything but the input box ends that ladder. `slow_agent` names the agent
    /// of a row that has waited this long for its start, once the chat should say it is slow
    /// (session_chat_slow_start.rs). `screen` is the session's cached screen, read only for a
    /// stuck row's words.
    fn note_wait(
        &self,
        key: &str,
        held: Option<(&str, &WaitReason)>,
        now: DateTime<Utc>,
        slow_agent: impl FnOnce(std::time::Duration) -> Option<String>,
        screen: impl FnOnce() -> Vec<String>,
    ) -> NotedWait {
        let mut noted = NotedWait::default();
        let Ok(mut gates) = self.gates.lock() else {
            return noted;
        };
        let gate = gates.entry(key.to_string()).or_default();
        let previous = gate.head_wait.as_ref().map(|wait| wait.prompt_id.clone());
        if let Some(previous) = previous.filter(|id| held.is_none_or(|(head, _)| head != id)) {
            noted.changed |= crate::session_chat_queue::set_queue_wait_reason(&previous, None);
            crate::session_chat_queue_agents::forget_hold(&previous);
            gate.head_wait = None;
        }
        let Some((prompt_id, reason)) = held else {
            gate.input_box_hold = None;
            return noted;
        };
        if !reason.is_input_box() {
            gate.input_box_hold = None;
        }
        // An input-box wait whose last try found only a shell says the agent isn't running; it
        // stays on the input box's clock and ladder (same `kind`).
        let not_running =
            reason.is_input_box() && gate.agent_not_running.as_deref() == Some(prompt_id);
        let reason = if not_running {
            &WaitReason::AgentNotRunning
        } else {
            reason
        };
        crate::session_chat_queue_agents::note_hold(
            prompt_id,
            reason.kind(),
            reason.naming().unwrap_or_else(|| reason.text().to_string()),
        );
        let words = HeadWait::observe(&mut gate.head_wait, prompt_id, reason, now);
        let starting_for = gate
            .head_wait
            .as_ref()
            .filter(|_| matches!(reason, WaitReason::Starting))
            .and_then(|wait| u64::try_from(wait.kind_waited_ms(now)).ok())
            .map(std::time::Duration::from_millis);
        let stuck = gate.head_wait.as_mut().and_then(|wait| {
            let minutes = wait.stuck_minutes(reason, now)?;
            Some((minutes, !std::mem::replace(&mut wait.stuck_reported, true)))
        });
        drop(gates);
        let Some((minutes, report)) = stuck else {
            let slow_start = starting_for.and_then(slow_agent);
            let wait = (words.is_some() || slow_start.is_some()).then(|| {
                crate::session_chat_queue::QueueWait {
                    words: words.map(|text| {
                        let text = reason.naming().unwrap_or_else(|| text.to_string());
                        (text, reason.label().to_string())
                    }),
                    send_now: words.is_some() && reason.offers_send_now(),
                    slow_start,
                }
            });
            noted.changed |= crate::session_chat_queue::set_queue_wait_reason(prompt_id, wait);
            return noted;
        };
        let screen = screen();
        let (text, label, body) = if not_running {
            (
                stuck_agent_not_running_text(minutes),
                reason.label(),
                stuck_agent_not_running_body(minutes),
            )
        } else {
            (
                stuck_input_box_text(minutes, &screen),
                STUCK_INPUT_BOX_LABEL,
                stuck_notification_body(minutes, &screen),
            )
        };
        noted.changed |= crate::session_chat_queue::set_queue_wait_reason(
            prompt_id,
            Some(crate::session_chat_queue::QueueWait {
                words: Some((
                    if not_running {
                        format!("The agent has been stopped for {minutes} minutes. Use Full Reload or Sleep and Wake to send this.")
                    } else {
                        format!("The agent’s input box has been hidden for {minutes} minutes. Clear what’s in the way in Terminal view so Ghostex can send this.")
                    },
                    label.to_string(),
                )),
                ..crate::session_chat_queue::QueueWait::default()
            }),
        );
        if report {
            let visible = if not_running {
                format!("A message has waited {minutes} minutes for the agent to restart. Use Full Reload or Sleep and Wake.")
            } else {
                format!("A message has waited {minutes} minutes for the agent’s input box. Clear what’s in the way in Terminal view.")
            };
            noted.stuck = Some(StuckReport {
                body,
                visible,
                text,
                screen,
            });
        }
        noted
    }

    /// CDXC:SessionChat 2026-10-29 WHY:
    /// The server-wide backstop for the user's "this should never happen again": a gate bug in one path must not strand a row. A head row held [`WATCHDOG_AFTER_MS`] for a reason that should have let it go (`WaitReason::escalates`), on a session idle by every independent signal (`idle_by_every_signal`), is logged once with the reason (`sessionChatQueueWatchdog`), gets a fresh screen read (which brings the Ctrl+L and resize steps), and is handed to the send path, whose own fresh capture and dialog, question and working guards decide. The reasons it leaves alone are states a person or another process must end, each already shown on the row.
    #[allow(clippy::too_many_arguments)]
    fn watchdog(
        &self,
        repository: &DomainRepository<'_>,
        project_id: &str,
        session_id: &str,
        key: &str,
        prompt_id: &str,
        startup_send: bool,
        reason: &WaitReason,
        now: DateTime<Utc>,
        generated_at: &str,
    ) -> Option<ReadyDelivery> {
        if !reason.escalates() {
            return None;
        }
        let first = {
            let mut gates = self.gates.lock().ok()?;
            let wait = gates.get_mut(key)?.head_wait.as_mut()?;
            if wait.prompt_id != prompt_id || wait.kind_waited_ms(now) < WATCHDOG_AFTER_MS {
                return None;
            }
            !std::mem::replace(&mut wait.watchdog_logged, true)
        };
        let session = repository.get_session(project_id, session_id).ok()??;
        if !self.idle_by_every_signal(key, &session, generated_at) {
            return None;
        }
        let composer_agent = crate::session_chat_composer::session_chat_composer_agent_id(&session);
        if first {
            crate::session_chat_send_diagnostics::record_send_recovery_from_worker(
                "sessionChatQueueWatchdog",
                project_id,
                session_id,
                &format!(
                    "The first queued row waited five minutes ({}) on an agent idle by every other signal; sending through the send path.",
                    reason.kind()
                ),
                &[],
            );
            (self.compacting_refresher)(project_id, session_id, composer_agent.as_deref());
        }
        if self.composer_holds.waiting(key, prompt_id, now) {
            return None;
        }
        Some(ReadyDelivery {
            project_id: project_id.to_string(),
            session_id: session_id.to_string(),
            prompt_id: prompt_id.to_string(),
            startup_send,
            model_selection: None,
            input_box_reload: false,
        })
    }

    /// Idle by every signal the scheduler reads, each checked on its own: running, no compaction
    /// or account recovery, hooks idle (or a finished turn's attention) with no question or
    /// approval standing, and a transcript whose last turn ended.
    pub(super) fn idle_by_every_signal(
        &self,
        key: &str,
        session: &Value,
        generated_at: &str,
    ) -> bool {
        let acp_channel_live = session_text(session, "projectId")
            .zip(session_text(session, "sessionId"))
            .is_some_and(|(project_id, session_id)| {
                crate::acp::channel::live(&project_id, &session_id, "send").is_some()
            });
        session_text(session, "lifecycleState").as_deref() == Some("running")
            && crate::session_chat_compacting::session_chat_compacting_detected_at(session)
                .is_none()
            && !account_recovery_waiting(session)
            && session_chat_queue_activity_is_deliverable(session, generated_at)
            && crate::agents::session_chat_prompt_setting(session).is_none()
            && (acp_channel_live || !self.transcript_lifecycle_is_working(key, session))
    }

    /// Drops the in-memory window for sessions whose queue has gone empty, so a
    /// long-lived daemon does not accumulate a gate per session it ever queued
    /// a prompt for.
    fn retain_gates(&self, targets: &[(String, String)]) {
        let Ok(mut gates) = self.gates.lock() else {
            return;
        };
        if gates.is_empty() {
            return;
        }
        let live: HashSet<String> = targets
            .iter()
            .map(|(project_id, session_id)| session_queue_key(project_id, session_id))
            .collect();
        gates.retain(|key, _| live.contains(key));
        self.composer_holds.retain(|key| live.contains(key));
        let heads: HashSet<String> = gates
            .values()
            .filter_map(|gate| gate.head_wait.as_ref().map(|wait| wait.prompt_id.clone()))
            .collect();
        crate::session_chat_queue::retain_queue_wait_reasons(|id| heads.contains(id));
        crate::session_chat_queue_agents::retain_holds(|id| heads.contains(id));
    }

    fn notify_sender(
        &self,
        project_id: &str,
        session_id: &str,
        prompt_id: &str,
        text: &str,
        reason: &str,
    ) {
        if let Some((sender_project, sender_session)) =
            crate::session_chat_queue_undelivered::notify_sender_of_undelivered_agent_message(
                &self.paths,
                &self.server_id,
                project_id,
                session_id,
                prompt_id,
                text,
                reason,
            )
        {
            (self.publisher_factory)(&sender_project, &sender_session)();
        }
    }

    pub(super) fn is_delivering(&self, key: &str) -> bool {
        self.delivering
            .lock()
            .map(|delivering| delivering.contains(key))
            .unwrap_or(true)
    }

    pub(super) fn begin_delivery(&self, key: &str) -> bool {
        self.delivering
            .lock()
            .map(|mut delivering| delivering.insert(key.to_string()))
            .unwrap_or(false)
    }

    fn finish_delivery(&self, key: &str) {
        if let Ok(mut delivering) = self.delivering.lock() {
            delivering.remove(key);
        }
    }
}
