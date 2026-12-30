//! The one sound player of Ghostex: a small row with Play, the position to drag, the length and the
//! name, for a sound an agent made or links (chat, Media Gen and wherever else a sound shows).
//! [`sound_player`] draws it for a [`SoundSource`]; [`SoundStage`] owns the one sound that plays.
//!
//! CDXC:SessionChat 2026-12-29 DECISION:
//! User: "pls add sound support from codex please". One sound plays at a time in the whole app, nothing starts by itself, and it goes on while its row scrolls away or its chat is left. Nothing is read before Play is pressed except the length, from the file's first kilobytes.
//! SEE-ALSO: the phone's twin, apps/mobile/app/src/components/sound/SoundPlayer.tsx.

#[cfg(not(ghostex_web))]
mod engine;
#[cfg(ghostex_web)]
#[path = "engine_web.rs"]
mod engine;
mod look;
#[cfg(not(ghostex_web))]
mod opus;

use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{App, AppContext as _, Context, Entity, Global, SharedString, Task};

use crate::app::helpers::download_button::DownloadPress;
use engine::Engine;
pub(crate) use look::{SoundLook, sound_player};

/// How often a playing sound's position is read.
const TICK: Duration = Duration::from_millis(200);

/// What a sound's bytes are, once they are here. The web page has no files: it takes bytes, or an
/// address its audio element may read where the page's own code may not (gxserver's file links).
#[derive(Clone)]
pub(crate) enum SoundData {
    #[cfg_attr(ghostex_web, allow(dead_code))]
    File(PathBuf),
    #[cfg_attr(not(ghostex_web), allow(dead_code))]
    Bytes(Arc<[u8]>),
    #[cfg(ghostex_web)]
    Address(String),
}

/// Why a sound does not play.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SoundFailure {
    Gone,
    Unreachable,
    TooLarge,
    Unreadable,
    NoSpeakers,
    /// The other side's own sentence.
    Said(String),
}

impl SoundFailure {
    pub(crate) fn words(&self) -> SharedString {
        use ghostex_i18n::tr;
        match self {
            Self::Gone => tr("This sound was moved or deleted.").to_string().into(),
            Self::Unreachable => tr("Ghostex couldn't reach the computer it's on.")
                .to_string()
                .into(),
            Self::TooLarge => tr("This sound is too large to play here.")
                .to_string()
                .into(),
            Self::Unreadable => tr("This file couldn't be played.").to_string().into(),
            Self::NoSpeakers => tr("No speakers or headphones were found.")
                .to_string()
                .into(),
            Self::Said(words) => words.clone().into(),
        }
    }
}

type Fetch = Rc<dyn Fn(&mut App) -> Task<Result<SoundData, SoundFailure>>>;

/// Where a sound comes from.
#[derive(Clone)]
pub(crate) enum SoundLoad {
    /// Already here.
    Ready(SoundData),
    /// Asked for when Play is pressed, never before.
    Fetch(Fetch),
}

/// A sound as a player shows it.
#[derive(Clone)]
pub(crate) struct SoundSource {
    /// The sound's identity: two players with the same key show and steer the same sound.
    pub(crate) key: SharedString,
    pub(crate) name: SharedString,
    /// Known before it plays, when whoever shows it has it; a file on this computer is asked.
    pub(crate) length: Option<Duration>,
    pub(crate) load: SoundLoad,
    /// Its Download button.
    pub(crate) download: Option<DownloadPress>,
}

impl SoundSource {
    pub(crate) fn new(
        key: impl Into<SharedString>,
        name: impl Into<SharedString>,
        load: SoundLoad,
    ) -> Self {
        Self {
            key: key.into(),
            name: name.into(),
            length: None,
            load,
            download: None,
        }
    }

    pub(crate) fn download(mut self, press: Option<DownloadPress>) -> Self {
        self.download = press;
        self
    }

    pub(crate) fn length(mut self, length: Option<Duration>) -> Self {
        self.length = length;
        self
    }
}

/// What the engine last said.
#[derive(Clone)]
enum EngineState {
    Opening,
    Playing { length: Option<Duration> },
    Ended,
    Failed(SoundFailure),
}

/// What a player shows for its sound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SoundPhase {
    /// Not started, or played to its end.
    Still,
    Loading,
    Playing,
    Paused,
}

struct Current {
    key: SharedString,
    phase: SoundPhase,
    position: Duration,
    engine: Option<Engine>,
    /// Fetches the sound, then follows it; dropping it stops both.
    _follow: Task<()>,
}

/// The one sound of the app, and what is known of the others.
#[derive(Default)]
pub(crate) struct SoundStage {
    current: Option<Current>,
    /// `None` while the length is being read, or when the file does not tell it.
    lengths: HashMap<SharedString, Option<Duration>>,
    failures: HashMap<SharedString, SoundFailure>,
}

struct StageGlobal(Entity<SoundStage>);

impl Global for StageGlobal {}

impl SoundStage {
    /// Observe it to be drawn again when a sound starts, moves on or stops.
    pub(crate) fn global(cx: &mut App) -> Entity<Self> {
        if let Some(stage) = cx.try_global::<StageGlobal>() {
            return stage.0.clone();
        }
        let stage = cx.new(|_| Self::default());
        cx.set_global(StageGlobal(stage.clone()));
        stage
    }

    pub(crate) fn phase(&self, key: &str) -> SoundPhase {
        self.current(key).map_or(SoundPhase::Still, |c| c.phase)
    }

    /// The sound that can be heard right now.
    pub(crate) fn playing_key(&self) -> Option<&SharedString> {
        self.current
            .as_ref()
            .filter(|current| current.phase == SoundPhase::Playing)
            .map(|current| &current.key)
    }

    pub(crate) fn failure(&self, key: &str) -> Option<&SoundFailure> {
        self.failures.get(key)
    }

    fn current(&self, key: &str) -> Option<&Current> {
        self.current
            .as_ref()
            .filter(|current| current.key.as_ref() == key)
    }

    fn position(&self, key: &str) -> Duration {
        self.current(key).map_or(Duration::ZERO, |c| c.position)
    }

    fn length(&self, source: &SoundSource) -> Option<Duration> {
        (self.lengths.get(&source.key).copied().flatten()).or(source.length)
    }

    /// Reads the length of a file on this computer from its header, once.
    #[cfg_attr(ghostex_web, allow(unused_variables))]
    fn learn_length(&mut self, source: &SoundSource, cx: &mut Context<Self>) {
        #[cfg(not(ghostex_web))]
        if source.length.is_none()
            && !self.lengths.contains_key(&source.key)
            && let SoundLoad::Ready(SoundData::File(path)) = &source.load
        {
            self.lengths.insert(source.key.clone(), None);
            let (key, path) = (source.key.clone(), path.clone());
            let read = cx.background_spawn(async move {
                // Opening a pipe that is named like a sound would never end.
                std::fs::metadata(&path).ok().filter(|it| it.is_file())?;
                ghostex_gx_protocol::sound_file::length(&mut std::fs::File::open(path).ok()?)
            });
            cx.spawn(async move |stage, cx| {
                let length = read.await;
                let _ = stage.update(cx, |stage, cx| {
                    if length.is_some() {
                        stage.lengths.insert(key, length);
                        cx.notify();
                    }
                });
            })
            .detach();
        }
    }

    /// Play, Pause or Resume, whichever the sound's button shows.
    pub(crate) fn press(&mut self, source: &SoundSource, cx: &mut Context<Self>) {
        match self
            .current
            .as_mut()
            .filter(|current| current.key == source.key)
        {
            Some(current) => {
                match (current.phase, &current.engine) {
                    (SoundPhase::Playing, Some(engine)) => {
                        engine.set_paused(true);
                        current.phase = SoundPhase::Paused;
                    }
                    (SoundPhase::Paused, Some(engine)) => {
                        engine.set_paused(false);
                        current.phase = SoundPhase::Playing;
                    }
                    // Still on its way: the second press takes the first one back.
                    _ => self.current = None,
                }
                cx.notify();
            }
            None => self.start(source, Duration::ZERO, cx),
        }
    }

    /// Goes to `to`; a sound that was not playing starts there, as a press on its line asks.
    pub(crate) fn seek(&mut self, source: &SoundSource, to: Duration, cx: &mut Context<Self>) {
        match self
            .current
            .as_mut()
            .filter(|current| current.key == source.key)
        {
            Some(current) => {
                current.position = to;
                if let Some(engine) = &current.engine {
                    engine.seek(to);
                }
                cx.notify();
            }
            None => self.start(source, to, cx),
        }
    }

    pub(crate) fn stop(&mut self, key: &str, cx: &mut Context<Self>) {
        if self.current(key).is_some() {
            self.current = None;
            cx.notify();
        }
    }

    fn start(&mut self, source: &SoundSource, at: Duration, cx: &mut Context<Self>) {
        self.failures.remove(&source.key);
        // The one before stops here, before this one is even fetched.
        self.current = None;
        let data = match &source.load {
            SoundLoad::Ready(data) => Task::ready(Ok(data.clone())),
            SoundLoad::Fetch(fetch) => fetch(cx),
        };
        let key = source.key.clone();
        let follow = cx.spawn(async move |stage, cx| {
            let data = data.await;
            let started = stage.update(cx, |stage, cx| {
                // A drag along the line while it was on its way moved the start.
                let at = stage.current.as_ref().map_or(at, |c| c.position);
                match data.and_then(|data| Engine::start(data, at)) {
                    Ok(engine) => {
                        if let Some(current) = stage.current.as_mut() {
                            current.engine = Some(engine);
                        }
                        true
                    }
                    Err(failure) => {
                        stage.fail(&key, failure, cx);
                        false
                    }
                }
            });
            if !started.unwrap_or(false) {
                return;
            }
            loop {
                cx.background_executor().timer(TICK).await;
                let going = stage.update(cx, |stage, cx| stage.tick(cx));
                if !going.unwrap_or(false) {
                    return;
                }
            }
        });
        self.current = Some(Current {
            key: source.key.clone(),
            phase: SoundPhase::Loading,
            position: at,
            engine: None,
            _follow: follow,
        });
        cx.notify();
    }

    fn fail(&mut self, key: &SharedString, failure: SoundFailure, cx: &mut Context<Self>) {
        self.failures.insert(key.clone(), failure);
        self.current = None;
        cx.notify();
    }

    /// Reads the engine; `false` when there is nothing left to follow.
    fn tick(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(current) = self.current.as_mut() else {
            return false;
        };
        let Some(engine) = &current.engine else {
            return false;
        };
        let (state, position) = (engine.state(), engine.position());
        match state {
            EngineState::Opening => true,
            EngineState::Playing { length } => {
                let started = current.phase == SoundPhase::Loading;
                if started {
                    current.phase = SoundPhase::Playing;
                }
                let moved = position != current.position;
                current.position = position;
                let key = current.key.clone();
                let learned = length.is_some() && self.lengths.get(&key) != Some(&length);
                if learned {
                    self.lengths.insert(key, length);
                }
                // A paused sound stands still, and drawing it again would only cost.
                if started || moved || learned {
                    cx.notify();
                }
                true
            }
            EngineState::Ended => {
                self.current = None;
                cx.notify();
                false
            }
            EngineState::Failed(failure) => {
                let key = current.key.clone();
                self.fail(&key, failure, cx);
                false
            }
        }
    }
}

/// Stops the sound with this key, when its file or card goes away.
pub(crate) fn stop_sound(key: &str, cx: &mut App) {
    SoundStage::global(cx).update(cx, |stage, cx| stage.stop(key, cx));
}

/// The sound that can be heard right now ([`SoundStage::playing_key`]).
#[cfg_attr(ghostex_web, allow(dead_code))]
pub(crate) fn playing_now(cx: &App) -> Option<SharedString> {
    let stage = cx.try_global::<StageGlobal>()?;
    stage.0.read(cx).playing_key().cloned()
}

/// Pauses whatever plays, from a place that does not show the player.
#[cfg_attr(ghostex_web, allow(dead_code))]
pub(crate) fn pause(cx: &mut App) {
    SoundStage::global(cx).update(cx, |stage, cx| {
        if let Some(current) = stage.current.as_mut()
            && current.phase == SoundPhase::Playing
            && let Some(engine) = &current.engine
        {
            engine.set_paused(true);
            current.phase = SoundPhase::Paused;
            cx.notify();
        }
    });
}
