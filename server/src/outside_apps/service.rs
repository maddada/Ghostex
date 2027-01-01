//! Opens and closes the door for the apps outside Ghostex, gives it its public address, and answers
//! what the owner's calls ([`super::http`]) ask.
//!
//! CDXC:OutsideApps 2026-12-30 DECISION:
//! The user: an app may at most look, send messages and start chats; the way in is the built-in tunnel or the user's own address; for everyone, in 15.1. An app never approves a permission, a merge or a secret, lets nobody in, changes no settings, opens no files or terminal and closes no chats.
//!
//! CDXC:OutsideApps 2026-12-30 WHY:
//! The tunnel has an identity of its own, beside the one for share links: stopping every share link, or its sharing service losing that address, must not cut off the connected apps, and the other way round. It follows the sharing service set for share links neither, because an agent may change that one.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::door::{self, Door, Note, Runtime};
use super::oauth;
use super::store::{
    token_hash, Closed, Closing, Level, OutsideApp, Projects, Store, There, Visitor,
};
use crate::audit::{self, Action, Actor, Outcome};
use crate::constants::GXSERVER_PROTOCOL_VERSION;
use crate::logging::{GxserverLogInput, LogLevel};
use crate::server::AppState;
use crate::sharing::{OpenTunnelProvider, TunnelProvider};

pub(crate) const CHANGED_EVENT_TYPE: &str = "outsideAppsChanged";

/// Where the user's own proxy finds the door. Beside Ghostex's other ports, which end at 58760.
pub(crate) const OWN_ADDRESS_PORT: u16 = 58761;

const LOOK_AFTER_EVERY: Duration = Duration::from_secs(2);
/// The wait before a door that couldn't open is tried again.
const TRY_AGAIN_AFTER: Duration = Duration::from_secs(30);

/// How the apps reach this computer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Way {
    Tunnel,
    Own(String),
}

struct Opened {
    door: Door,
    /// The tunnel's route to it; none with the user's own address.
    route: Option<String>,
}

/// What a read shows without waiting for a door that is opening.
#[derive(Clone, Default, PartialEq, Eq)]
struct Shown {
    origin: Option<String>,
    opening: bool,
    problem: Option<String>,
    /// The tunnel's service no longer knows this computer: only a new address helps.
    lost: bool,
}

pub(crate) struct Service {
    pub(crate) runtime: Arc<Runtime>,
    tunnel: Arc<OpenTunnelProvider>,
    own_port: u16,
    /// Held while the door opens, moves or closes.
    opened: tokio::sync::Mutex<Option<Opened>>,
    shown: Mutex<Shown>,
    try_again_at: Mutex<Option<Instant>>,
    state: Arc<OnceLock<Weak<AppState>>>,
}

/// Why the door didn't open the wanted way. Nothing changed then.
pub(super) enum NotOpened {
    /// So many connected apps know the other address and would stop working.
    MovesApps(usize),
    /// The tunnel's service no longer knows this computer: only a new address helps.
    Lost,
    Failed(String),
}

/// Who asks for the door to open.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum For {
    /// The switch: it stays on.
    Good,
    /// The connect window: off again with it when no app came of it.
    Window,
}

fn locked<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(super) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as i64)
}

fn broadcast(state: &AppState) {
    state.event_hub.broadcast(json!({
        "type": CHANGED_EVENT_TYPE,
        "protocolVersion": GXSERVER_PROTOCOL_VERSION,
        "serverId": state.metadata.server_id.clone(),
    }));
}

/// What the door reports, into the security log and to the open windows.
fn tell(state: &AppState, note: Note) {
    match note {
        // Logged with the user's yes (`decide` in http.rs).
        Note::Connected { .. } => {}
        Note::CopyUsed { app_id, name } => {
            let summary = format!(
                "\"{name}\" was signed out: an old copy of its sign-in was used. Connect it again if you still want it"
            );
            let action = Action::new("outsideApps.copyUsed", summary).target(app_id);
            audit::record(action, Actor::Ghostex, Outcome::Done, None);
        }
        Note::SignedOut { app_id, name } => {
            let action = Action::new("outsideApps.signedOut", format!("\"{name}\" signed out"));
            audit::record(action.target(app_id), Actor::Ghostex, Outcome::Done, None);
        }
    }
    broadcast(state);
}

impl Service {
    pub(crate) fn new(auth_dir: &Path, state_dir: PathBuf) -> Self {
        Self::on_port(auth_dir, state_dir, OWN_ADDRESS_PORT)
    }

    pub(crate) fn on_port(auth_dir: &Path, state_dir: PathBuf, own_port: u16) -> Self {
        let state: Arc<OnceLock<Weak<AppState>>> = Arc::default();
        let known = state.clone();
        let runtime = Runtime::new(
            Store::load(auth_dir),
            Box::new(move |note| {
                if let Some(state) = known.get().and_then(Weak::upgrade) {
                    tell(&state, note);
                }
            }),
        );
        Self {
            runtime: Arc::new(runtime),
            tunnel: Arc::new(OpenTunnelProvider::for_outside_apps(state_dir)),
            own_port,
            opened: tokio::sync::Mutex::new(None),
            shown: Mutex::default(),
            try_again_at: Mutex::default(),
            state,
        }
    }

    /// Opens the door again when it was open, and looks after it until gxserver stops.
    pub(crate) fn start(state: Arc<AppState>) {
        let service = state.outside_apps.clone();
        let _ = service.state.set(Arc::downgrade(&state));
        service.runtime.work_in(&state);
        let mut shutdown = state.shutdown_tx.subscribe();
        tokio::spawn(async move {
            let mut every = crate::ticks::steady_interval(LOOK_AFTER_EVERY);
            loop {
                tokio::select! {
                    _ = shutdown.recv() => {
                        let mut opened = service.opened.lock().await;
                        service.shut(&mut opened).await;
                        return;
                    }
                    _ = every.tick() => service.look_after().await,
                }
            }
        });
    }

    pub(super) fn own_port(&self) -> u16 {
        self.own_port
    }

    pub(super) fn changed(&self) {
        self.runtime.events.wake();
        if let Some(state) = self.state.get().and_then(Weak::upgrade) {
            broadcast(&state);
        }
    }

    fn show(&self, change: impl FnOnce(&mut Shown)) {
        let differs = {
            let mut shown = locked(&self.shown);
            let before = shown.clone();
            change(&mut shown);
            *shown != before
        };
        if differs {
            self.changed();
        }
    }

    /// Runs what waits for the disk off the async threads.
    pub(super) async fn off_thread<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Runtime) -> T + Send + 'static,
    ) -> Result<T, String> {
        let runtime = self.runtime.clone();
        tokio::task::spawn_blocking(move || work(&runtime))
            .await
            .map_err(|_| "Something went wrong. Try again.".to_string())
    }

    async fn make(&self, way: &Way, name: &str, at_start: bool) -> Result<Opened, String> {
        let port = match way {
            Way::Tunnel => 0,
            Way::Own(_) => self.own_port,
        };
        let listener = door::bind(port).await?;
        let address = listener.local_addr().map_err(|error| error.to_string())?;
        let origin = match way {
            Way::Own(origin) => origin.clone(),
            Way::Tunnel => {
                let saved = if at_start {
                    self.tunnel.saved_hostname().await
                } else {
                    None
                };
                match saved {
                    // Known from before: it connects by itself, also when the internet is away now.
                    Some(host) => {
                        let routes = vec![(name.to_string(), address)];
                        self.tunnel.restore_routes(routes).await;
                        format!("https://{name}.{host}")
                    }
                    None => {
                        let added = self.tunnel.add_route(name.to_string(), address).await;
                        let added = added.map_err(|reason| self.no_address(reason))?;
                        format!("https://{}.{}", added.route_name, added.hostname)
                    }
                }
            }
        };
        Ok(Opened {
            door: door::serve(self.runtime.clone(), origin, listener)?,
            route: (*way == Way::Tunnel).then(|| name.to_string()),
        })
    }

    /// The tunnel's own words are for the log, the user gets a sentence that helps.
    fn no_address(&self, reason: String) -> String {
        if let Some(state) = self.runtime.state() {
            let _ = state.logger.log(GxserverLogInput {
                level: LogLevel::Warn,
                event: "outsideApps.noAddress".to_string(),
                server_id: None,
                request_id: None,
                client: None,
                duration_ms: None,
                error: Some(reason),
                details: None,
            });
        }
        "Ghostex couldn't get an address for this computer. Check that it is online, then try again."
            .to_string()
    }

    async fn shut(&self, opened: &mut Option<Opened>) {
        if let Some(old) = opened.take() {
            old.door.close().await;
            if old.route.is_some() {
                let _ = self.tunnel.stop_all().await;
            }
        }
        self.show(|shown| *shown = Shown::default());
    }

    /// The door stands open the wanted way when this returns; `None` keeps the way it had.
    /// `may_move`: the user knows that the connected apps lose an address that changes.
    pub(super) async fn switch_on(
        &self,
        way: Option<Way>,
        asked: For,
        may_move: bool,
    ) -> Result<(), NotOpened> {
        let mut opened = self.opened.lock().await;
        let (on, for_window, had, name, count) = self.runtime.store.read(|apps| {
            let had = apps.own_address.clone().map_or(Way::Tunnel, Way::Own);
            let count = apps.apps().count() + apps.from_newer().count();
            (
                apps.on,
                apps.for_window,
                had,
                apps.route_name.clone(),
                count,
            )
        });
        let way = way.unwrap_or_else(|| had.clone());
        if way != had && count > 0 && !may_move {
            return Err(NotOpened::MovesApps(count));
        }
        // What the user switched on stays on, also behind a window.
        let for_window = asked == For::Window && (!on || for_window);
        let stands = on && opened.is_some() && way == had;
        if stands && for_window == self.runtime.store.read(|apps| apps.for_window) {
            return Ok(());
        }
        if stands {
            return self
                .off_thread(move |runtime| {
                    (runtime.store).change(|apps| apps.for_window = for_window)
                })
                .await
                .and_then(|saved| saved)
                .map_err(|reason| NotOpened::Failed(format!("Couldn't save it: {reason}")));
        }
        let name = name.unwrap_or_else(|| {
            let random = token_hash(&oauth::random_token());
            format!("apps-{}", &random[..16])
        });
        // Both ways of one kind share a port or a route, so the old one goes first.
        self.shut(&mut opened).await;
        self.show(|shown| shown.opening = true);
        let made = self.make(&way, &name, false).await;
        self.show(|shown| shown.opening = false);
        let new = match made {
            Ok(new) => new,
            Err(reason) => {
                let problem = self.tunnel.route_problem(name).await;
                let lost = way == Way::Tunnel && problem.is_some_and(|problem| problem.lost);
                return Err(if lost {
                    NotOpened::Lost
                } else {
                    NotOpened::Failed(reason)
                });
            }
        };
        let origin = new.door.origin.clone();
        *opened = Some(new);
        let own = match way {
            Way::Tunnel => None,
            Way::Own(origin) => Some(origin),
        };
        let saved = self
            .off_thread(move |runtime| {
                runtime.store.change(|apps| {
                    apps.on = true;
                    apps.for_window = for_window;
                    apps.own_address = own;
                    apps.route_name = Some(name);
                })
            })
            .await
            .and_then(|saved| saved);
        if let Err(reason) = saved {
            self.shut(&mut opened).await;
            return Err(NotOpened::Failed(format!("Couldn't save it: {reason}")));
        }
        self.show(|shown| {
            *shown = Shown {
                origin: Some(origin),
                ..Shown::default()
            }
        });
        Ok(())
    }

    /// Closes the door for every app, and ends what is still signing in. It counts at once, saved
    /// or not.
    pub(super) async fn switch_off(&self) -> Closed {
        self.runtime.sign_ins(|all| all.end_all(now_ms()));
        let closed = self.close(Closing::Off).await;
        let mut opened = self.opened.lock().await;
        // Switched on again meanwhile: that one stays.
        if !self.runtime.store.read(|apps| apps.on) {
            self.shut(&mut opened).await;
        }
        closed
    }

    pub(super) async fn close(&self, closing: Closing) -> Closed {
        let closed = self
            .off_thread(move |runtime| runtime.store.close(closing))
            .await
            .unwrap_or_else(Closed::NotSaved);
        self.changed();
        closed
    }

    /// A new address from the tunnel: the old one is lost, or somebody floods it. Every app has to
    /// be connected again, so only the user asks for it.
    pub(super) async fn new_address(&self) -> Result<(), NotOpened> {
        {
            let mut opened = self.opened.lock().await;
            self.shut(&mut opened).await;
            let forgotten = self.tunnel.forget_identity().await;
            forgotten.map_err(NotOpened::Failed)?;
        }
        self.switch_on(None, For::Good, false).await
    }

    pub(super) async fn look_after(&self) {
        // Somebody is opening or closing it right now.
        let Ok(mut opened) = self.opened.try_lock() else {
            return;
        };
        let (on, unwanted, way, name) = self.runtime.store.read(|apps| {
            let empty = apps.apps().next().is_none() && apps.from_newer().next().is_none();
            let way = apps.own_address.clone().map_or(Way::Tunnel, Way::Own);
            (
                apps.on,
                empty || apps.for_window,
                way,
                apps.route_name.clone(),
            )
        });
        if !on {
            return self.shut(&mut opened).await;
        }
        // Open for nobody, or only for a window that ended without a new app: what the user had
        // switched off doesn't stay open behind it.
        if unwanted && self.runtime.sign_ins(|all| all.is_idle(now_ms())) {
            let _ = self.close(Closing::Off).await;
            return self.shut(&mut opened).await;
        }
        let Some(open) = opened.as_ref() else {
            let due = locked(&self.try_again_at).is_none_or(|at| at <= Instant::now());
            let Some(name) = name.filter(|_| due) else {
                return;
            };
            *locked(&self.try_again_at) = Some(Instant::now() + TRY_AGAIN_AFTER);
            match self.make(&way, &name, true).await {
                Ok(new) => {
                    let origin = Some(new.door.origin.clone());
                    *opened = Some(new);
                    self.show(|shown| {
                        *shown = Shown {
                            origin,
                            ..Shown::default()
                        }
                    });
                }
                Err(reason) => self.show(|shown| shown.problem = Some(reason)),
            }
            return;
        };
        let Some(route) = open.route.clone() else {
            return;
        };
        self.tunnel.keep_up().await;
        let problem = self.tunnel.route_problem(route).await;
        let lost = problem.as_ref().is_some_and(|problem| problem.lost);
        let problem = problem.map(|problem| {
            if lost {
                "The tunnel's service no longer knows this computer's address. A new address works, but every app has to be connected again.".to_string()
            } else {
                // Share links say "the link" there.
                problem.reason.replace("The link comes", "It comes")
            }
        });
        self.show(|shown| (shown.problem, shown.lost) = (problem, lost));
    }

    /// What the connect window and Settings show.
    pub(super) fn read(&self) -> Value {
        let now = now_ms();
        let shown = locked(&self.shown).clone();
        let url = shown
            .origin
            .as_ref()
            .map(|origin| format!("{origin}{}", oauth::MCP_PATH));
        let own = self.runtime.store.read(|apps| apps.own_address.clone());
        let funnel_off = own.as_deref().and_then(super::funnel::off_command);
        self.runtime.store.read(|apps| {
            json!({
                "on": apps.on,
                "way": if apps.own_address.is_some() { "own" } else { "tunnel" },
                "ownAddress": apps.own_address,
                "ownPort": self.own_port,
                "funnelOff": funnel_off,
                "url": url,
                "opening": shown.opening,
                "problem": shown.problem,
                "addressLost": shown.lost,
                "apps": apps.apps().map(|app| app_json(app, now)).collect::<Vec<_>>(),
                "fromNewer": apps
                    .from_newer()
                    .map(|(id, name)| json!({ "id": id, "name": name }))
                    .collect::<Vec<_>>(),
                "kinds": super::apps::list(url.as_deref()),
                "visitors": apps.visitors().map(visitor_json).collect::<Vec<_>>(),
            })
        })
    }
}

fn app_json(app: &OutsideApp, now_ms: i64) -> Value {
    json!({
        "id": app.id,
        "name": app.name,
        "kind": app.kind,
        "returnHost": app.return_host,
        "level": app.level.as_str(),
        "projects": projects_json(&app.projects),
        "computers": computers_json(&app.computers),
        "enabled": app.enabled,
        "signedIn": app.is_signed_in(now_ms),
        "connectedAtMs": app.connected_at_ms,
        "lastUsedAtMs": app.last_used_at_ms,
    })
}

fn visitor_json(visitor: &Visitor) -> Value {
    json!({
        "computerId": visitor.server_id,
        "computer": visitor.computer,
        "appId": visitor.app_id,
        "name": visitor.name,
        "kind": visitor.kind,
        "level": visitor.level.as_str(),
        "stopped": visitor.stopped,
        "lastUsedAtMs": visitor.last_used_at_ms,
    })
}

pub(super) fn computers_json(computers: &[There]) -> Value {
    let one = |there: &There| {
        json!({
            "id": there.server_id,
            "name": there.name,
            "projects": projects_json(&there.projects),
        })
    };
    computers.iter().map(one).collect()
}

pub(super) fn projects_json(projects: &Projects) -> Value {
    match projects {
        Projects::All => json!("all"),
        Projects::Only(ids) => json!(ids),
    }
}

/// "send messages in 2 projects, also in 1 project on Mini", for the security log.
pub(super) fn said(level: Level, projects: &Projects, computers: &[There]) -> String {
    let level = match level {
        Level::Look => "look",
        Level::Send => "look and send messages",
        Level::Start => "look, send messages and start chats",
    };
    let within = |projects: &Projects| match projects {
        Projects::All => "all projects".to_string(),
        Projects::Only(ids) if ids.len() == 1 => "1 project".to_string(),
        Projects::Only(ids) => format!("{} projects", ids.len()),
    };
    let mut said = format!("{level} in {}", within(projects));
    for there in computers {
        said += &format!(", also in {} on {}", within(&there.projects), there.name);
    }
    said
}
