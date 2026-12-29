//! The installer from double-click to an open Ghostex. Everything here runs on the main thread except the unpacking.
use crate::{
    place::{self, Place, APP_NAME},
    signature,
    window::{ask, tell, ProgressWindow},
};
use block2::RcBlock;
use ghostex_mac_installer::{
    messages,
    payload::{self, Progress, UnpackError},
};
use objc2::{
    define_class, msg_send,
    rc::Retained,
    runtime::{AnyObject, ProtocolObject},
    sel, DefinedClass, MainThreadMarker, MainThreadOnly, Message,
};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSApplicationDelegate,
    NSApplicationTerminateReply, NSMenu, NSMenuItem, NSRunningApplication, NSWindow,
    NSWindowDelegate, NSWorkspace, NSWorkspaceOpenConfiguration,
};
use objc2_foundation::{
    ns_string, NSBundle, NSError, NSNotification, NSObject, NSObjectProtocol, NSString, NSTimer,
    NSURL,
};
use std::{
    cell::{Cell, RefCell},
    fs, io,
    path::{Path, PathBuf},
    ptr::NonNull,
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

const GHOSTEX_ID: &str = "com.madda.ghostex.host";
/// How long Ghostex gets to close before the installer asks the person to do it.
const CLOSING_TIME: Duration = Duration::from_secs(20);
/// Trial: how long macOS gets to take in the new Ghostex before it is opened.
const REGISTERING_TIME: Duration = Duration::from_secs(6);

#[link(name = "CoreServices", kind = "framework")]
extern "C" {
    fn LSRegisterURL(url: &objc2_core_foundation::CFURL, update: u8) -> i32;
}

/// What a worker or a macOS callback hands back to the main thread.
type Answer<T> = Arc<Mutex<Option<T>>>;

fn taken<T>(answer: &Answer<T>) -> Option<T> {
    answer
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .take()
}

fn give<T>(answer: &Answer<T>, value: T) {
    *answer
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(value);
}

enum Failure {
    Unpack(UnpackError),
    Signature(String),
}

enum Step {
    Starting,
    Unpacking(Answer<Result<(), Failure>>),
    /// Waiting for a running Ghostex to close.
    Closing(Instant),
    /// Trial: macOS knows about the new Ghostex and is taking it in.
    Registering(Instant),
    Opening(Answer<Result<(), String>>),
    Finished,
}

/// The version this installer carries, from its own Info.plist.
struct Carried {
    version: String,
    build: u64,
    unpacked_bytes: u64,
}

struct State {
    carried: Carried,
    progress: Arc<Progress>,
    step: RefCell<Step>,
    /// The folder Ghostex goes into, set once the questions are answered.
    folder: RefCell<PathBuf>,
    staging: RefCell<Option<PathBuf>>,
    may_close_ghostex: Cell<bool>,
    window: RefCell<Option<ProgressWindow>>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = State]
    struct Installer;

    unsafe impl NSObjectProtocol for Installer {}

    unsafe impl NSApplicationDelegate for Installer {
        #[unsafe(method(applicationDidFinishLaunching:))]
        fn did_finish_launching(&self, _notification: &NSNotification) {
            NSApplication::sharedApplication(self.mtm()).activate();
            self.start();
        }

        #[unsafe(method(applicationShouldTerminate:))]
        fn should_terminate(&self, _app: &NSApplication) -> NSApplicationTerminateReply {
            self.stop()
        }
    }

    unsafe impl NSWindowDelegate for Installer {
        #[unsafe(method(windowShouldClose:))]
        fn window_should_close(&self, _window: &NSWindow) -> bool {
            NSApplication::sharedApplication(self.mtm()).terminate(None);
            false
        }
    }
);

pub fn run() {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
    app.setMainMenu(Some(&menu(mtm)));
    let installer = Installer::new(mtm);
    app.setDelegate(Some(ProtocolObject::from_ref(&*installer)));
    app.run();
}

fn menu(mtm: MainThreadMarker) -> Retained<NSMenu> {
    let quit = unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mtm),
            ns_string!("Quit"),
            Some(sel!(terminate:)),
            ns_string!("q"),
        )
    };
    let items = NSMenu::new(mtm);
    items.addItem(&quit);
    let app_item = NSMenuItem::new(mtm);
    app_item.setSubmenu(Some(&items));
    let bar = NSMenu::new(mtm);
    bar.addItem(&app_item);
    bar
}

fn info(bundle: &NSBundle, key: &str) -> Option<String> {
    let value = bundle.objectForInfoDictionaryKey(&NSString::from_str(key))?;
    Some(value.downcast::<NSString>().ok()?.to_string())
}

/// Every open Ghostex that has to close first: the released one wherever it is, and whatever runs from the app at `replaced`.
///
/// CDXC:Release 2026-12-28 WHY: a Ghostex someone built from source has another identifier (com.madda.ghostex.gpui).
/// Looked up by the released identifier alone, it was replaced while it ran.
fn running_ghostex(replaced: &Path) -> Vec<Retained<NSRunningApplication>> {
    let released = NSString::from_str(GHOSTEX_ID);
    NSWorkspace::sharedWorkspace()
        .runningApplications()
        .iter()
        .filter(|app| !app.isTerminated())
        .filter(|app| {
            app.bundleIdentifier().is_some_and(|id| id == released)
                || app
                    .bundleURL()
                    .and_then(|url| url.path())
                    .is_some_and(|path| Path::new(&path.to_string()) == replaced)
        })
        .collect()
}

fn file_url(path: &Path) -> Retained<NSURL> {
    NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()))
}

impl Installer {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let bundle = NSBundle::mainBundle();
        let number = |key| info(&bundle, key).and_then(|text| text.parse().ok());
        let this = Self::alloc(mtm).set_ivars(State {
            carried: Carried {
                version: info(&bundle, "CFBundleShortVersionString").unwrap_or_default(),
                build: number("CFBundleVersion").unwrap_or(0),
                unpacked_bytes: number("GhostexUnpackedBytes").unwrap_or(0),
            },
            progress: Arc::default(),
            step: RefCell::new(Step::Starting),
            folder: RefCell::default(),
            staging: RefCell::default(),
            may_close_ghostex: Cell::new(false),
            window: RefCell::default(),
        });
        unsafe { msg_send![super(this), init] }
    }

    /// Asks what has to be asked, then unpacks. Nothing changes on the computer before every question is answered.
    fn start(&self) {
        let mtm = self.mtm();
        let state = self.ivars();
        let folder = match place::choose() {
            Place::Folder(folder) => folder,
            Place::NeedsAdministrator {
                installed_for_everyone,
            } => {
                if ask(&messages::needs_administrator(installed_for_everyone), mtm) != 0 {
                    return self.quit();
                }
                place::only_me()
            }
        };
        if let Some(bundle) = NSBundle::bundleWithURL(&file_url(&folder.join(APP_NAME))) {
            let build = info(&bundle, "CFBundleVersion").and_then(|text| text.parse::<u64>().ok());
            let version = info(&bundle, "CFBundleShortVersionString").unwrap_or_default();
            if build.is_some_and(|build| build > state.carried.build)
                && ask(
                    &messages::newer_installed(&version, &state.carried.version),
                    mtm,
                ) == 0
            {
                return self.quit();
            }
        }
        *state.folder.borrow_mut() = folder;
        if !self.running_ghostex().is_empty() && !self.ask_to_close() {
            return self.quit();
        }
        self.unpack();
    }

    fn running_ghostex(&self) -> Vec<Retained<NSRunningApplication>> {
        running_ghostex(&self.ivars().folder.borrow().join(APP_NAME))
    }

    fn ask_to_close(&self) -> bool {
        let agreed = ask(&messages::ghostex_is_open(), self.mtm()) == 0;
        self.ivars().may_close_ghostex.set(agreed);
        agreed
    }

    fn unpack(&self) {
        let state = self.ivars();
        let staging = match place::staging_folder(&state.folder.borrow()) {
            Ok(staging) => staging,
            Err(error) => {
                tell(&messages::not_installed(), &error.to_string(), self.mtm());
                return self.quit();
            }
        };
        *state.staging.borrow_mut() = Some(staging.clone());

        let window = ProgressWindow::show(
            &state.carried.version,
            state.carried.unpacked_bytes,
            self.mtm(),
        );
        window
            .window
            .setDelegate(Some(ProtocolObject::from_ref(self)));
        *state.window.borrow_mut() = Some(window);

        let answer = Answer::default();
        *state.step.borrow_mut() = Step::Unpacking(answer.clone());
        let progress = state.progress.clone();
        thread::spawn(move || give(&answer, unpack_and_check(&staging, &progress)));

        // The main thread looks at the running step instead of being called back, so every step ends here.
        let this = self.retain();
        let tick = RcBlock::new(move |_timer: NonNull<NSTimer>| this.tick());
        unsafe {
            NSTimer::scheduledTimerWithTimeInterval_repeats_block(1.0 / 30.0, true, &tick);
        }
    }

    fn tick(&self) {
        let state = self.ivars();
        // Quit can arrive while a card below is on screen, and `stop` reads the step, so it is taken out while it is worked on.
        let step = state.step.replace(Step::Finished);
        let next = match step {
            Step::Unpacking(answer) => match taken(&answer) {
                None => {
                    if let Some(window) = &*state.window.borrow() {
                        window.set_done(state.progress.unpacked());
                    }
                    Step::Unpacking(answer)
                }
                Some(Ok(())) if state.progress.is_cancelled() => self.give_up(),
                Some(Ok(())) => self.close_ghostex(),
                Some(Err(failure)) => self.failed(&failure),
            },
            Step::Closing(_) if self.running_ghostex().is_empty() => self.put_in_place_and_open(),
            Step::Closing(since) if since.elapsed() > CLOSING_TIME => {
                if ask(&messages::ghostex_still_open(), self.mtm()) == 0 {
                    self.close_ghostex()
                } else {
                    self.give_up()
                }
            }
            Step::Registering(since) if since.elapsed() > REGISTERING_TIME => {
                Step::Opening(open(&state.folder.borrow().join(APP_NAME)))
            }
            Step::Opening(answer) => match taken(&answer) {
                None => Step::Opening(answer),
                Some(Ok(())) => self.give_up(),
                Some(Err(reason)) => {
                    let folder = state.folder.borrow().clone();
                    let name = if folder == place::everyone() {
                        "Applications".to_string()
                    } else {
                        folder.display().to_string()
                    };
                    tell(
                        &messages::installed_but_not_opened(&name),
                        &reason,
                        self.mtm(),
                    );
                    self.give_up()
                }
            },
            other => other,
        };
        let finished = matches!(next, Step::Finished);
        *state.step.borrow_mut() = next;
        if finished && state.staging.borrow().is_none() {
            self.quit();
        }
    }

    /// Ghostex is asked to close only now, with the new one ready, so it is gone for a moment and not for the whole unpacking.
    fn close_ghostex(&self) -> Step {
        let running = self.running_ghostex();
        if !running.is_empty() && !self.ivars().may_close_ghostex.get() && !self.ask_to_close() {
            return self.give_up();
        }
        for app in &running {
            app.terminate();
        }
        Step::Closing(Instant::now())
    }

    fn put_in_place_and_open(&self) -> Step {
        let state = self.ivars();
        let folder = state.folder.borrow().clone();
        let staged = state.staging.borrow().clone().unwrap_or_default();
        if let Err(error) = place::put_in_place(&staged.join(APP_NAME), &folder) {
            let message = if error.kind() == io::ErrorKind::PermissionDenied {
                messages::could_not_replace()
            } else {
                messages::not_installed()
            };
            tell(&message, &error.to_string(), self.mtm());
            return self.give_up();
        }
        self.remove_staging();
        if let Some(url) = objc2_core_foundation::CFURL::from_directory_path(&folder.join(APP_NAME))
        {
            unsafe { LSRegisterURL(&url, 1) };
        }
        Step::Registering(Instant::now())
    }

    fn failed(&self, failure: &Failure) -> Step {
        let (message, reason) = match failure {
            Failure::Unpack(UnpackError::Cancelled) => return self.give_up(),
            Failure::Unpack(error) => {
                let message = match error {
                    UnpackError::Damaged(_) => messages::download_damaged(),
                    UnpackError::NoSpace(_) => {
                        messages::not_enough_space(self.ivars().carried.unpacked_bytes)
                    }
                    _ => messages::not_installed(),
                };
                (message, error.to_string())
            }
            Failure::Signature(reason) => (messages::download_damaged(), reason.clone()),
        };
        tell(&message, &reason, self.mtm());
        self.give_up()
    }

    /// Leaves the computer as it is now and ends the installer.
    fn give_up(&self) -> Step {
        self.remove_staging();
        Step::Finished
    }

    /// Removes the unpacked app, or the old one after the two changed places.
    fn remove_staging(&self) {
        if let Some(staging) = self.ivars().staging.take() {
            // macOS clears this folder by itself later if a file in it can't be removed now.
            let _ = fs::remove_dir_all(staging);
        }
    }

    /// Quit, or the window's close button.
    fn stop(&self) -> NSApplicationTerminateReply {
        let unpacking = self
            .ivars()
            .step
            .try_borrow()
            .is_ok_and(|step| matches!(*step, Step::Unpacking(_)));
        if unpacking {
            // The unpacking ends within a moment, and `tick` then removes its files and quits.
            self.ivars().progress.cancel();
            return NSApplicationTerminateReply::TerminateCancel;
        }
        self.remove_staging();
        NSApplicationTerminateReply::TerminateNow
    }

    fn quit(&self) {
        NSApplication::sharedApplication(self.mtm()).terminate(None::<&AnyObject>);
    }
}

fn unpack_and_check(staging: &Path, progress: &Progress) -> Result<(), Failure> {
    let archive = payload::bundled_archive()
        .map_err(|error| Failure::Unpack(UnpackError::Damaged(error.to_string())))?;
    payload::unpack(&archive, staging, progress).map_err(Failure::Unpack)?;
    signature::check(&staging.join(APP_NAME)).map_err(Failure::Signature)
}

/// CDXC:Release 2026-12-26 WHY: macOS opens Ghostex, and the installer never starts it or its server itself. A program the installer starts counts as the installer's own for macOS permissions (screen, files, the local network), so the server would ask for all of them again under the installer's name.
fn open(app: &Path) -> Answer<Result<(), String>> {
    let answer = Answer::default();
    let configuration = NSWorkspaceOpenConfiguration::configuration();
    // Another copy of Ghostex must not come up instead of the one just installed.
    configuration.setAllowsRunningApplicationSubstitution(false);
    let from_macos = answer.clone();
    let opened = RcBlock::new(
        move |_app: *mut NSRunningApplication, error: *mut NSError| {
            let result = match unsafe { error.as_ref() } {
                Some(error) => Err(error.localizedDescription().to_string()),
                None => Ok(()),
            };
            give(&from_macos, result);
        },
    );
    NSWorkspace::sharedWorkspace().openApplicationAtURL_configuration_completionHandler(
        &file_url(app),
        &configuration,
        Some(&opened),
    );
    answer
}
