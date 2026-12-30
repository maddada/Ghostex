//! Keeps the page still while its answers come in (CDXC:Settings 2026-12-29 in fields/steady.rs).
//! Up to eight reads feed one workspace's card, a team's over the network. The workspaces
//! themselves are known to the app, so on the first visit their first rows stand at once, and what
//! the other reads bring is a skeleton of its size (coming.rs). What this computer answers comes
//! together ([`WorkspacesTab::card_stands`]), a team's own answers when they are there. Opened
//! again, all of it stands from the last answers. Each part waits for this visit's own before it
//! can be used: many saves here send a whole list.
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
    /// Why one of the reads for all workspaces failed the last time.
    why: HashMap<Read, String>,
    /// All of it is being read again after a failure.
    again: bool,
    /// [`WAITS_FOR`] is over, and what isn't there yet is no longer waited for.
    waited: bool,
    /// What this computer answers is drawn, from now until the page closes.
    card: bool,
    /// All the rest is known too.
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

impl Reads {
    pub(super) fn failed_because(&mut self, read: Read, error: String) {
        self.why.insert(read, error);
    }

    /// Each workspace's `read` starts once more with the page's next reload, and its last answer
    /// stands until then.
    pub(super) fn ask_again(&mut self, read: Read) {
        self.started.retain(|(started, _)| *started != read);
    }
}

impl WorkspacesTab {
    /// `read` ended. Once it worked, what is drawn of it is this visit's own answer.
    pub(super) fn read_ended(&mut self, read: Read, workspace_id: &str, worked: bool) {
        if read == Read::Workspaces {
            self.reads.again = false;
        }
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

    /// `read` failed: the last visit's answer gives way to the skeletons, and the page says why.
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

    /// The page opens with what it knew the last time, or with the workspaces as the `app` knows
    /// them, and reads it all again.
    pub(super) fn start_with_the_last_answers(&mut self, app: Option<Value>) {
        fn last<T: Clone + 'static>(reads: &mut Reads, read: Read, id: &str) -> Option<T> {
            let of = read_of(read, id);
            let answer = last_answer(PAGE, None, &format!("{read:?} {}", of.1))?;
            reads.kept.insert(of);
            Some(answer)
        }
        let reads = &mut self.reads;
        self.workspaces = last::<Option<Value>>(reads, Read::Workspaces, "").flatten();
        if self.workspaces.is_none() && app.is_some() {
            self.workspaces = app;
            reads.kept.insert(read_of(Read::Workspaces, ""));
        }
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

    /// Each workspace's own reads, once a visit, as soon as it is known.
    pub(super) fn read_each_workspace(&mut self, cx: &mut Context<Self>) {
        for workspace in self.ordered_workspaces() {
            let id = text(&workspace, "workspaceId");
            if self.reads.started.insert(read_of(Read::Tracker, &id)) {
                self.load_tracker(id.clone(), cx);
            }
            // Also later, when a Personal one becomes a Work one.
            if text(&workspace, "kind") != "work" {
                continue;
            }
            if self.reads.started.insert(read_of(Read::Team, &id)) {
                self.load_team(id.clone(), cx);
            }
            if self.reads.started.insert(read_of(Read::Steps, &id)) {
                self.load_flow_steps(id, cx);
            }
        }
    }

    /// Whether `read`, one for all workspaces, is answered: now or on an earlier visit.
    pub(super) fn knows(&self, read: Read) -> bool {
        let read = read_of(read, "");
        self.reads.kept.contains(&read) || self.reads.ended.get(&read) == Some(&true)
    }

    /// Why the first of the reads failed that hasn't worked on this visit, for the page's head.
    /// The instructions say it in their own row.
    pub(super) fn unread(&self) -> Option<String> {
        let failed = |read, id: &str| self.reads.ended.get(&read_of(read, id)) == Some(&false);
        if let Some(error) = &self.error {
            return Some(error.clone());
        }
        for read in [Read::Status, Read::Accounts] {
            if failed(read, "") {
                return self.reads.why.get(&read).cloned();
            }
        }
        self.ordered_workspaces().iter().find_map(|workspace| {
            let id = text(workspace, "workspaceId");
            let errors = [
                (Read::Tracker, self.trackers.get(&id).map(|it| &it.error)),
                (Read::Team, self.team.get(&id).map(|it| &it.error)),
                (
                    Read::SlackFlow,
                    self.slack_flows.get(&id).map(|it| &it.error),
                ),
                (Read::Steps, self.flow_steps.get(&id).map(|it| &it.error)),
            ];
            let mut errors = errors.into_iter();
            errors.find_map(|(read, error)| error?.clone().filter(|_| failed(read, &id)))
        })
    }

    /// Try again. The reason stays until an answer comes.
    pub(super) fn read_again(&mut self, cx: &mut Context<Self>) {
        self.reads.again = true;
        self.reload(cx);
        cx.notify();
    }

    /// Each workspace's own reads that haven't worked yet belong to a reload too.
    pub(super) fn ask_failed_again(&mut self, cx: &mut Context<Self>) {
        let ended = &self.reads.ended;
        let failed = |read: &ReadOf| ended.get(read) == Some(&false);
        self.reads.started.retain(|read| !failed(read));
        let flows = ended.keys().filter(|read| read.0 == Read::SlackFlow);
        let flows: Vec<String> = (flows.filter(|read| failed(read)))
            .map(|(_, id)| id.clone())
            .collect();
        for id in flows {
            self.load_slack_flow(id, cx);
        }
    }

    pub(super) fn reading_again(&self) -> bool {
        self.reads.again
            || self.reloading_accounts
            || self.trackers.values().any(|it| it.loading)
            || self.team.values().any(|it| it.loading)
            || self.slack_flows.values().any(|it| it.loading)
            || self.flow_steps.values().any(|it| it.loading)
    }

    /// Every one of `reads` ended, now or on an earlier visit, or it was waited for long enough.
    fn no_longer_waits_for(&self, mut reads: impl Iterator<Item = ReadOf>, cx: &App) -> bool {
        let of = &self.reads;
        of.waited
            || !self.rpc_available(cx)
            || reads.all(|read| of.ended.contains_key(&read) || of.kept.contains(&read))
    }

    /// Whether the trackers, keys and accounts are drawn. They come together, so a card that has
    /// more or fewer rows than the last time changes only once.
    pub(super) fn card_stands(&mut self, cx: &App) -> bool {
        if !self.reads.card {
            let for_all =
                [Read::Workspaces, Read::Status, Read::Accounts].map(|it| read_of(it, ""));
            let trackers = self.ordered_workspaces().into_iter().map(|workspace| {
                let id = text(&workspace, "workspaceId");
                read_of(Read::Tracker, &id)
            });
            self.reads.card = self.no_longer_waits_for(for_all.into_iter().chain(trackers), cx);
        }
        self.reads.card
    }

    /// Whether nothing on the page is still to come that a link could lead to: every read that adds
    /// some of it ended, now or on an earlier visit, or it was waited for long enough.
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
            self.reads.stands = self.no_longer_waits_for(makes_it_higher.into_iter(), cx);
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

    fn asked(host: &Shared, path: &str) -> usize {
        let host = host.borrow();
        host.asked.iter().filter(|(asked, _)| asked == path).count()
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
        // A read that fails is said at the head of the page.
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

    #[gpui::test]
    fn the_first_visit_begins_with_the_workspaces_the_app_knows(cx: &mut TestAppContext) {
        let (store, host) = settings(cx);
        let known = workspaces()["sidebarWorkspaces"].clone();
        store.update(cx, |store, _| {
            store.request_mut().sidebar_workspaces = Some(known);
        });
        let page = open(&store, cx);
        page.read_with(cx, |page, _| {
            assert_eq!(page.ordered_workspaces().len(), 2);
            // Nothing can be saved over what may have changed since.
            assert!(page.waits_for(Read::Workspaces, ""));
        });
        // Their own reads don't wait for that answer, and none starts twice.
        assert_eq!(asked(&host, "/api/readWorkTracker"), 2);
        assert_eq!(asked(&host, "/api/readTeamSyncStatus"), 1);
        answer(&host, "/api/readWorkspaces", Ok(workspaces()), cx);
        assert_eq!(asked(&host, "/api/readWorkTracker"), 2);
        page.read_with(cx, |page, _| assert!(!page.waits_for(Read::Workspaces, "")));
    }

    #[gpui::test]
    fn a_failed_read_is_said_once_and_read_again_alone(cx: &mut TestAppContext) {
        let (store, host) = settings(cx);
        let page = open(&store, cx);
        answer(&host, "/api/readWorkspaces", Ok(workspaces()), cx);
        page.read_with(cx, |page, _| assert_eq!(page.unread(), None));
        let failed = Err("no answer".to_string());
        answer(&host, "/api/readWorkTracker", failed, cx);
        page.read_with(cx, |page, _| {
            // Its skeleton stays, and the reason stands at the head of the page.
            assert!(!page.trackers["personal"].answered());
            assert_eq!(page.unread().as_deref(), Some("no answer"));
        });

        host.borrow_mut().asked.clear();
        page.update(cx, |page, cx| page.read_again(cx));
        cx.run_until_parked();
        assert_eq!(asked(&host, "/api/readWorkTracker"), 1);
        assert_eq!(asked(&host, "/api/readTeamSyncStatus"), 0);
        page.read_with(cx, |page, _| {
            assert!(page.reading_again() && page.unread().is_some());
        });
        let tracker = json!({ "tracker": "github" });
        answer(&host, "/api/readWorkTracker", Ok(tracker), cx);
        page.read_with(cx, |page, _| {
            assert!(page.trackers["personal"].answered());
            assert_eq!(page.unread(), None);
        });
    }

    /// A page with everything on it: two Claude accounts and a Codex one, long instructions, and a
    /// team that the user owns.
    fn full_page(path: &str, workspace_id: &str) -> Value {
        let account = |id: &str, provider: &str, seen: bool| {
            json!({
                "id": id, "provider": provider, "registered": true, "selector": "1", "name": id,
                "claudeAiConnectors": { "detected": seen, "slack": seen, "linear": seen },
            })
        };
        let lines = |count: usize| vec!["Be kind."; count].join("\n");
        let step = |id: &str| json!({ "id": id, "label": id, "rule": { "kind": "ticketExists" } });
        match (path, workspace_id) {
            ("/api/readWorkspaces", _) => workspaces(),
            ("/api/readWorkModeStatus", _) => {
                json!({ "linearKeys": { "shared": true, "workspaces": [] } })
            }
            ("/api/agentAccounts", _) => json!({ "accounts": [
                account("ada", "claude", true),
                account("bob", "claude", false),
                account("cy", "codex", false),
            ] }),
            ("/api/readWorkspaceInstructions", _) => json!({ "workspaces": {
                "personal": { "content": "", "path": "/tmp/personal.md" },
                "shop": { "content": lines(8), "path": "/tmp/shop.md" },
            } }),
            ("/api/readWorkTracker", "personal") => json!({ "tracker": "linear" }),
            ("/api/readWorkTracker", _) => json!({
                "tracker": "github", "githubProjects": { "access": "missingScope" },
            }),
            ("/api/readTeamSyncStatus", _) => {
                json!({ "connections": [{ "teamName": "Shop", "team": {
                "me": { "name": "Ada", "role": "owner" },
                "secrets": { "slackBotToken": true, "slackSigningSecret": true, "linearApiKey": true },
            } }] })
            }
            ("/api/readTeamFlow", _) => {
                json!({ "steps": [step("a"), step("b"), step("c")], "team": true })
            }
            ("/api/readSlackFlowSettings", _) => json!({
                "canEdit": true,
                "channelRepos": [{ "channelId": "C1" }, { "channelId": "C2" }],
                "instructions": lines(9),
            }),
            _ => panic!("{path} isn't one of the page's reads"),
        }
    }

    fn answer_a_full_page(host: &Shared, cx: &mut TestAppContext) {
        for (path, id) in [
            ("/api/readWorkspaces", ""),
            ("/api/readWorkModeStatus", ""),
            ("/api/agentAccounts", ""),
            ("/api/readWorkspaceInstructions", ""),
            ("/api/readWorkTracker", "personal"),
            ("/api/readWorkTracker", "shop"),
            ("/api/readTeamSyncStatus", "shop"),
            ("/api/readTeamFlow", "shop"),
            ("/api/readSlackFlowSettings", "shop"),
        ] {
            answer(host, path, Ok(full_page(path, id)), cx);
        }
    }

    /// The page's cards in a view: buttons, tooltips and text boxes ask which one they are in.
    struct Cards {
        page: Entity<WorkspacesTab>,
        heights: Rc<RefCell<Vec<gpui::Pixels>>>,
    }

    impl Render for Cards {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let cards = self.page.update(cx, |page, cx| {
                let p = page.store.read(cx).palette();
                page.cards(&p, window, cx)
            });
            let seen = self.heights.clone();
            gpui_component::v_flex()
                .w_full()
                .children(cards.into_iter().map(|card| card.element))
                .on_children_prepainted(move |cards, _, _| {
                    *seen.borrow_mut() = cards.iter().map(|card| card.size.height).collect();
                })
        }
    }

    /// How high each card and section is, so wide that no words wrap.
    fn heights(
        page: &Entity<WorkspacesTab>,
        window: &mut gpui::VisualTestContext,
    ) -> Vec<gpui::Pixels> {
        let heights = Rc::new(RefCell::new(Vec::new()));
        let (seen, page) = (heights.clone(), page.clone());
        let cards = window.new(|_| Cards {
            page,
            heights: seen,
        });
        let space = gpui::size(px(2400.0), px(20_000.0));
        window.draw(gpui::Point::default(), space, move |_, _| {
            cards.into_element()
        });
        heights.take()
    }

    #[gpui::test]
    fn a_skeleton_is_as_high_as_what_takes_its_place(cx: &mut TestAppContext) {
        cx.update(gpui_component::init);
        let (store, host) = settings(cx);
        let page = open(&store, cx);
        answer_a_full_page(&host, cx);
        assert!(stands(&page, cx));
        let (_, window) = cx.add_window_view(|_, _| gpui::Empty);
        // A text box knows its lines once it was drawn.
        heights(&page, window);
        let real = heights(&page, window);
        // Two workspaces, a Team flow and its steps.
        assert_eq!(real.len(), 4);

        // The app's next start, and nothing has answered: first without its workspaces.
        super::super::super::super::fields::forget_answers();
        let nothing = open(&store, window);
        nothing.read_with(window, |page, _| assert!(page.workspaces.is_none()));
        heights(&nothing, window);
        assert_eq!(heights(&nothing, window), real);
        let known = workspaces()["sidebarWorkspaces"].clone();
        store.update(window, |store, _| {
            store.request_mut().sidebar_workspaces = Some(known);
        });
        let first_visit = open(&store, window);
        first_visit.read_with(window, |page, _| assert!(page.workspaces.is_some()));
        heights(&first_visit, window);
        assert_eq!(heights(&first_visit, window), real);
    }

    #[gpui::test]
    fn a_text_box_is_as_high_the_first_time_it_is_drawn(cx: &mut TestAppContext) {
        cx.update(gpui_component::init);
        let (store, host) = settings(cx);
        let page = open(&store, cx);
        answer_a_full_page(&host, cx);
        let (_, window) = cx.add_window_view(|_, _| gpui::Empty);
        heights(&page, window);
        let real = heights(&page, window);

        // The next visit has boxes of its own.
        let again = open(&store, window);
        answer_a_full_page(&host, window);
        assert!(stands(&again, window));
        assert_eq!(heights(&again, window), real);
    }

    /// Each read the page makes but for the accounts, and nothing more, answered with `answers`.
    fn read_for_the_shape(answers: impl Fn(&str, &str) -> Option<Value>) -> Vec<shape::Answered> {
        let mut answered = Vec::new();
        while let Some((path, params)) = shape::next_read(&answered) {
            let answer = answers(path, &text(&params, "workspaceId"));
            answered.push((path, params, answer));
        }
        answered
    }

    fn read_accounts_for_the_shape(accounts: Value) -> Vec<shape::Answered> {
        let mut answered = Vec::new();
        while let Some((path, params)) = shape::next_accounts_read(&answered) {
            // The page's own read starts programs when the accounts weren't read yet.
            assert_ne!(path, "/api/agentAccounts");
            let answer = match path {
                "/api/readWorkspaces" => workspaces(),
                _ => accounts.clone(),
            };
            answered.push((path, params, Some(answer)));
        }
        answered
    }

    #[test]
    fn every_agents_accounts_are_counted_but_not_the_paused_ones() {
        let account = |id: &str, provider: &str, paused: bool| {
            json!({
                "id": id, "provider": provider, "registered": true, "userDisabled": paused,
                "claudeAiConnectors": { "detected": id == "ada" },
            })
        };
        let accounts = json!({ "accounts": [
            account("ada", "claude", false),
            account("bob", "claude", false),
            account("cy", "codex", true),
            account("gil", "grok", false),
            account("hal", "grok", false),
        ] });
        let rows = shape::accounts_shape(&read_accounts_for_the_shape(accounts));
        let of = |list: &str| rows.iter().find(|(name, _)| name == list).unwrap().1;
        assert_eq!(of("workspaces/0/claude"), 2);
        assert_eq!(of("workspaces/0/unseen"), 1);
        assert_eq!((of("workspaces/0/codex"), of("workspaces/0/grok")), (0, 2));
        assert_eq!(of(shape::ACCOUNTS), 2);
        assert!(shape::accounts_shape(&[]).is_empty());
    }

    #[gpui::test]
    fn the_answers_alone_give_the_rows_the_page_remembers(cx: &mut TestAppContext) {
        cx.update(gpui_component::init);
        let (store, host) = settings(cx);
        let page = open(&store, cx);
        answer_a_full_page(&host, cx);
        let (_, window) = cx.add_window_view(|_, _| gpui::Empty);
        // A text box knows its lines once it was drawn.
        heights(&page, window);
        heights(&page, window);

        let answered = read_for_the_shape(|path, id| Some(full_page(path, id)));
        assert_eq!(answered.len(), 8);
        let mut shape = shape::shape(&answered);
        let accounts = read_accounts_for_the_shape(full_page("/api/agentAccounts", ""));
        shape.extend(shape::accounts_shape(&accounts));
        // The page itself keeps no such count.
        shape.retain(|(list, _)| list != shape::ACCOUNTS);
        store.read_with(window, |store, _| {
            for (list, rows) in &shape {
                assert_eq!(store.skeleton_rows(list, 99), *rows, "{list}");
            }
            let lists: Vec<&String> = shape.iter().map(|(list, _)| list).collect();
            for list in store.remembered_lists() {
                assert!(lists.contains(&&list), "{list} is missing");
            }
        });
    }

    #[gpui::test]
    fn a_team_that_cannot_be_reached_changes_nothing_that_is_remembered(cx: &mut TestAppContext) {
        cx.update(gpui_component::init);
        let (store, host) = settings(cx);
        let page = open(&store, cx);
        answer_a_full_page(&host, cx);
        let (_, window) = cx.add_window_view(|_, _| gpui::Empty);
        heights(&page, window);
        let known = |store: &SettingsStore| {
            let rows = |list: &str| store.skeleton_rows(&format!("workspaces/1/{list}"), 99);
            (rows("team"), rows("steps"))
        };
        assert_eq!(store.read_with(window, |store, _| known(store)), (7, 3));

        let unreachable = |path: &str, id: &str| match path {
            "/api/readTeamSyncStatus" => {
                json!({ "connections": [{ "teamName": "Shop", "teamError": "No answer" }] })
            }
            "/api/readTeamFlow" => json!({ "steps": [{ "id": "a" }], "source": "teamError" }),
            _ => full_page(path, id),
        };
        page.update(window, |page, cx| {
            page.load_team("shop".to_string(), cx);
            page.load_flow_steps("shop".to_string(), cx);
        });
        for path in ["/api/readTeamSyncStatus", "/api/readTeamFlow"] {
            answer(&host, path, Ok(unreachable(path, "shop")), window);
        }
        heights(&page, window);
        page.read_with(window, |page, _| assert!(page.team["shop"].unreachable()));
        assert_eq!(store.read_with(window, |store, _| known(store)), (7, 3));

        let answered = read_for_the_shape(|path, id| Some(unreachable(path, id)));
        let shape = shape::shape(&answered);
        let of_the_team = |list: &str| list.ends_with("/team") || list.ends_with("/steps");
        assert!(shape.iter().all(|(list, _)| !of_the_team(list)));
    }

    #[test]
    fn a_read_that_failed_gives_no_rows_and_no_further_reads() {
        assert!(shape::shape(&read_for_the_shape(|_, _| None)).is_empty());
        let answered = read_for_the_shape(|path, id| {
            (path != "/api/readTeamSyncStatus").then(|| full_page(path, id))
        });
        assert!(
            answered
                .iter()
                .all(|read| read.0 != "/api/readSlackFlowSettings")
        );
        let shape = shape::shape(&answered);
        assert!(shape.contains(&("workspaces/1/tracker".to_string(), 2)));
        assert!(shape.iter().all(|(list, _)| list != "workspaces/1/team"));
    }
}
