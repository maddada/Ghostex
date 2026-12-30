//! Keeps the page still while its answers come in (CDXC:Settings 2026-12-29 in fields/steady.rs).
//! Up to eight reads feed one workspace's card, a team's over the network, and each row above the
//! last one moves the rest. So on the first visit the first card starts with what
//! `/api/readWorkspaces` alone fills, and everything from Primary tracker on comes together, once
//! every read ended or after [`WAITS_FOR`]. Opened again, all of it stands from the last answers,
//! and each part waits for this visit's own: many saves here send a whole list.
use super::super::super::fields::{Off, Wait, keep_answer, last_answer};
use super::*;

const PAGE: &str = "workspaces";
/// How long the first visit waits for the slowest answer (a team's may take 30 seconds).
const WAITS_FOR: Duration = Duration::from_secs(3);

/// One of the page's reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Read {
    Workspaces,
    Status,
    Accounts,
    Instructions,
    // These once for each workspace.
    Tracker,
    Team,
    SlackFlow,
    Steps,
}

type ReadOf = (Read, String);

fn read_of(read: Read, workspace_id: &str) -> ReadOf {
    let one_for_all = matches!(
        read,
        Read::Workspaces | Read::Status | Read::Accounts | Read::Instructions
    );
    let workspace_id = if one_for_all { "" } else { workspace_id };
    (read, workspace_id.to_string())
}

#[derive(Default)]
pub(crate) struct Reads {
    wait: Wait,
    /// The reads of this visit that ended, and whether one worked.
    ended: HashMap<ReadOf, bool>,
    /// The ones whose answer of an earlier visit is drawn until then.
    kept: HashSet<ReadOf>,
    /// Each workspace's own reads that were started.
    started: HashSet<ReadOf>,
    /// [`WAITS_FOR`] is over, and what isn't there yet is no longer waited for.
    waited: bool,
    /// Everything is drawn, from now until the page closes.
    stands: bool,
    /// The section a link opened the page at, while it isn't drawn yet.
    pub(super) linked: Option<String>,
}

impl Reads {
    pub(super) fn begin(cx: &Context<WorkspacesTab>) -> Self {
        cx.spawn(async move |page, cx| {
            cx.background_executor().timer(WAITS_FOR).await;
            let _ = page.update(cx, |page, cx| {
                page.reads.waited = true;
                cx.notify();
            });
        })
        .detach();
        Self {
            wait: Wait::begin(cx),
            ..Self::default()
        }
    }
}

impl WorkspacesTab {
    /// `read` ended. Once it worked, what is drawn of it is this visit's own answer.
    pub(super) fn read_ended(&mut self, read: Read, workspace_id: &str, worked: bool) {
        *self
            .reads
            .ended
            .entry(read_of(read, workspace_id))
            .or_default() |= worked;
        if worked {
            self.keep(read, workspace_id);
        } else if self.waits_for(read, workspace_id) {
            self.say_why(read, workspace_id);
        }
    }

    /// `read` failed: these rows say so, which the last visit's answer would hide.
    fn say_why(&mut self, read: Read, id: &str) {
        match read {
            Read::Tracker => self.trackers.entry(id.to_string()).or_default().forget(),
            Read::SlackFlow => self.slack_flows.entry(id.to_string()).or_default().forget(),
            Read::Steps => self.flow_steps.entry(id.to_string()).or_default().forget(),
            _ => return,
        }
        self.reads.kept.remove(&read_of(read, id));
    }

    /// Only what the page draws, and no team's address.
    fn keep(&self, read: Read, id: &str) {
        let key = format!("{read:?} {}", read_of(read, id).1);
        match read {
            Read::Workspaces => keep_answer(PAGE, None, &key, self.workspaces.clone()),
            Read::Status => keep_answer(
                PAGE,
                None,
                &key,
                (self.linear_keys.clone(), self.jira.clone()),
            ),
            Read::Accounts => {
                let accounts = (
                    self.claude_accounts.clone(),
                    self.codex_accounts.clone(),
                    self.grok_accounts.clone(),
                );
                keep_answer(PAGE, None, &key, accounts)
            }
            Read::Instructions => {
                keep_answer(PAGE, None, &key, instructions::to_keep(&self.instructions))
            }
            Read::Tracker => keep_answer(PAGE, None, &key, self.trackers[id].to_keep()),
            Read::Team => keep_answer(PAGE, None, &key, self.team[id].to_keep()),
            Read::SlackFlow => keep_answer(PAGE, None, &key, self.slack_flows[id].to_keep()),
            Read::Steps => keep_answer(PAGE, None, &key, self.flow_steps[id].to_keep()),
        }
    }

    /// The page opens with what it knew the last time, and reads it again.
    pub(super) fn start_with_the_last_answers(&mut self) {
        fn last<T: Clone + 'static>(reads: &mut Reads, read: Read, id: &str) -> Option<T> {
            let of = read_of(read, id);
            let answer = last_answer(PAGE, None, &format!("{read:?} {}", of.1))?;
            reads.kept.insert(of);
            Some(answer)
        }
        let reads = &mut self.reads;
        self.workspaces = last::<Option<Value>>(reads, Read::Workspaces, "").flatten();
        if let Some((keys, jira)) = last(reads, Read::Status, "") {
            (self.linear_keys, self.jira) = (keys, jira);
        }
        if let Some((claude, codex, grok)) = last(reads, Read::Accounts, "") {
            (
                self.claude_accounts,
                self.codex_accounts,
                self.grok_accounts,
            ) = (claude, codex, grok);
        }
        self.instructions = last(reads, Read::Instructions, "").unwrap_or_default();
        for workspace in self.ordered_workspaces() {
            let (id, reads) = (text(&workspace, "workspaceId"), &mut self.reads);
            let tracker = last(reads, Read::Tracker, &id);
            self.trackers.extend(tracker.map(|it| (id.clone(), it)));
            let team = last(reads, Read::Team, &id);
            self.team.extend(team.map(|it| (id.clone(), it)));
            let flow = last(reads, Read::SlackFlow, &id);
            self.slack_flows.extend(flow.map(|it| (id.clone(), it)));
            let steps = last(reads, Read::Steps, &id);
            self.flow_steps.extend(steps.map(|it| (id, it)));
        }
    }

    /// Each workspace's own reads, once a visit: its rows, which start them too, aren't drawn yet
    /// or stand from an earlier answer.
    pub(super) fn read_each_workspace(&mut self, cx: &mut Context<Self>) {
        for workspace in self.ordered_workspaces() {
            let id = text(&workspace, "workspaceId");
            if self.reads.started.insert(read_of(Read::Tracker, &id)) {
                self.load_tracker(id.clone(), cx);
            }
            // Also later, when a Personal one becomes a Work one.
            if text(&workspace, "kind") == "work"
                && self.reads.started.insert(read_of(Read::Team, &id))
            {
                self.load_team(id.clone(), cx);
                self.load_flow_steps(id, cx);
            }
        }
    }

    /// Whether what stands from Primary tracker on is drawn: every read that makes some of it
    /// higher ended, now or on an earlier visit, or it was waited for long enough.
    pub(super) fn rest_stands(&mut self, cx: &App) -> bool {
        if !self.reads.stands {
            let mut makes_it_higher: Vec<ReadOf> = [
                Read::Workspaces,
                Read::Status,
                Read::Accounts,
                Read::Instructions,
            ]
            .map(|read| read_of(read, ""))
            .into();
            for workspace in self.ordered_workspaces() {
                let id = text(&workspace, "workspaceId");
                makes_it_higher.push(read_of(Read::Tracker, &id));
                if text(&workspace, "kind") == "work" {
                    makes_it_higher.push(read_of(Read::Team, &id));
                    makes_it_higher.push(read_of(Read::Steps, &id));
                    if self.team.get(&id).is_some_and(|team| team.connected()) {
                        makes_it_higher.push(read_of(Read::SlackFlow, &id));
                    }
                }
            }
            let reads = &self.reads;
            self.reads.stands = reads.waited
                || !self.rpc_available(cx)
                || makes_it_higher
                    .iter()
                    .all(|read| reads.ended.contains_key(read) || reads.kept.contains(read));
        }
        self.reads.stands
    }

    /// Whether `read` is still drawn from an earlier visit's answer.
    fn waits_for(&self, read: Read, workspace_id: &str) -> bool {
        let read = read_of(read, workspace_id);
        self.reads.kept.contains(&read) && self.reads.ended.get(&read) != Some(&true)
    }

    /// `rows` are filled from `reads`, and wait for this visit's own answers: a press would save
    /// over what may have changed since. One lock lies over each row, for all that is in it.
    pub(super) fn hold(
        &self,
        reads: &[Read],
        workspace_id: &str,
        rows: impl IntoIterator<Item = AnyElement>,
        cx: &App,
    ) -> Vec<AnyElement> {
        let off = reads.iter().fold(Off::No, |off, read| {
            let failed = (self.reads.ended).contains_key(&read_of(*read, workspace_id));
            let waits = self.waits_for(*read, workspace_id);
            off.or(self.reads.wait.off(!waits, failed, cx))
        });
        // The page greys all of it out.
        let unreachable = self.error.as_deref().is_some_and(is_service_unreachable);
        rows.into_iter()
            .map(|row| {
                if unreachable || !off.locked() {
                    return row;
                }
                div()
                    .w_full()
                    .capture_any_mouse_down(|_, _window, cx| cx.stop_propagation())
                    .capture_any_mouse_up(|_, _window, cx| cx.stop_propagation())
                    .capture_key_down(|_, _window, cx| cx.stop_propagation())
                    .child(if off.dimmed() { greyed_out(row) } else { row })
                    .into_any_element()
            })
            .collect()
    }
}

#[cfg(all(test, feature = "modal-demo-snapshot"))]
mod tests {
    use super::super::super::sync::tests::{Host, settings};
    use super::*;
    use gpui::TestAppContext;
    use std::cell::RefCell;
    use std::rc::Rc;

    type Shared = Rc<RefCell<Host>>;

    fn open(store: &Entity<SettingsStore>, cx: &mut TestAppContext) -> Entity<WorkspacesTab> {
        let page = cx.update(|cx| cx.new(|cx| WorkspacesTab::new(store.clone(), cx)));
        cx.run_until_parked();
        page
    }

    fn answer(host: &Shared, path: &str, result: Result<Value, String>, cx: &mut TestAppContext) {
        let (_, reply) = {
            let mut host = host.borrow_mut();
            let at = host.asked.iter().position(|(asked, _)| asked == path);
            host.asked
                .remove(at.unwrap_or_else(|| panic!("{path} wasn't asked")))
        };
        cx.update(|cx| reply(result, cx));
        cx.run_until_parked();
    }

    fn stands(page: &Entity<WorkspacesTab>, cx: &mut TestAppContext) -> bool {
        page.update(cx, |page, cx| page.rest_stands(cx))
    }

    fn workspaces() -> Value {
        json!({ "sidebarWorkspaces": {
            "order": ["personal", "shop"],
            "workspaces": {
                "personal": { "workspaceId": "personal", "name": "Personal", "kind": "personal" },
                "shop": { "workspaceId": "shop", "name": "Shop", "kind": "work" },
            },
        } })
    }

    fn answer_all(host: &Shared, cx: &mut TestAppContext) {
        answer(host, "/api/readWorkspaces", Ok(workspaces()), cx);
        answer(host, "/api/readWorkModeStatus", Ok(json!({})), cx);
        answer(host, "/api/agentAccounts", Ok(json!({})), cx);
        let instructions = json!({ "workspaces": { "shop": { "content": "Be kind." } } });
        answer(host, "/api/readWorkspaceInstructions", Ok(instructions), cx);
        for _ in 0..2 {
            let tracker = json!({ "tracker": "github" });
            answer(host, "/api/readWorkTracker", Ok(tracker), cx);
        }
        let team =
            json!({ "connections": [{ "teamName": "Shop", "siteUrl": "https://x.example" }] });
        answer(host, "/api/readTeamSyncStatus", Ok(team), cx);
        answer(host, "/api/readTeamFlow", Ok(json!({ "steps": [] })), cx);
    }

    #[gpui::test]
    fn the_rest_comes_together_and_stands_the_next_time(cx: &mut TestAppContext) {
        let (store, host) = settings(cx);
        let page = open(&store, cx);
        answer_all(&host, cx);
        // The team is connected, so its Slack flow is still to come.
        assert!(!stands(&page, cx));
        answer(
            &host,
            "/api/readSlackFlowSettings",
            Ok(json!({ "canEdit": true })),
            cx,
        );
        assert!(stands(&page, cx));

        host.borrow_mut().asked.clear();
        let again = open(&store, cx);
        assert!(stands(&again, cx));
        again.read_with(cx, |page, _| {
            assert!(page.waits_for(Read::Workspaces, "") && page.waits_for(Read::Steps, "shop"));
            // The box keeps its height and stays locked until the file was read again.
            let instructions = &page.instructions["shop"];
            assert_eq!(
                (instructions.content.as_str(), instructions.loaded),
                ("Be kind.", false)
            );
            assert!(!page.team["shop"].names("siteUrl"));
        });
        answer_all(&host, cx);
        again.read_with(cx, |page, _| {
            assert!(!page.waits_for(Read::Workspaces, "") && !page.waits_for(Read::Steps, "shop"));
            assert!(page.waits_for(Read::SlackFlow, "shop"));
        });
        // A read that fails is said in its own row.
        answer(
            &host,
            "/api/readSlackFlowSettings",
            Err("no answer".to_string()),
            cx,
        );
        again.read_with(cx, |page, _| {
            assert!(!page.waits_for(Read::SlackFlow, "shop"));
            assert!(page.slack_flows["shop"].failed());
        });
    }

    #[gpui::test]
    fn a_failed_or_slow_read_does_not_hide_the_rest(cx: &mut TestAppContext) {
        let (store, host) = settings(cx);
        let page = open(&store, cx);
        answer(&host, "/api/readWorkspaces", Ok(workspaces()), cx);
        let failed = || Err("no answer".to_string());
        for path in [
            "/api/readWorkModeStatus",
            "/api/agentAccounts",
            "/api/readWorkspaceInstructions",
            "/api/readWorkTracker",
            "/api/readWorkTracker",
            "/api/readTeamSyncStatus",
        ] {
            answer(&host, path, failed(), cx);
            assert!(!stands(&page, cx));
        }
        answer(&host, "/api/readTeamFlow", failed(), cx);
        assert!(stands(&page, cx));

        let slow = open(&store, cx);
        assert!(!stands(&slow, cx));
        cx.executor().advance_clock(WAITS_FOR);
        cx.run_until_parked();
        assert!(stands(&slow, cx));
    }
}
