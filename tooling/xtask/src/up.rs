//! `cargo up` (`cargo xtask up`): gets the newest `main` into this checkout, builds it and installs it over the user's Ghostex, on macOS, Linux and Windows.
//!
//! CDXC:Build 2027-01-01 DECISION:
//! User: "add a way for me to be able to get latest from main remote and rebuild the app with 1 very very short command in this project folder locally on each machine (windows/mac/linux) so i dont say to you to rebuild again", "best way ever to do this and to not leak storage needlessly at all".
//! It gets with a fast-forward only and never stashes, resets or cleans; local changes, another branch or commits of its own stop it with what to do. The build and the install are `cargo xtask start`'s own, so the app lands in the same place with the same signature and data. It builds in this checkout, never in a new one, and what it keeps has a fixed number: one app to go back to, two copies of the database, one log. It deletes only what it made itself (`store.rs`).
//!
//! CDXC:Build 2027-01-01 WHY: the work runs apart from the terminal it was typed in (`run.rs`), because that terminal is often one of Ghostex's own and installing restarts Ghostex. That first process still runs the old checkout's code; once the newest source is in place it hands over to the command built from it, so an update is always installed the way the new version wants it.

use std::path::Path;
use std::process::Command;

use crate::rebuild::{self, health};
use crate::util::{self, acquire_start_lock, root, Res};
use crate::{bail, start};

mod get;
mod machine;
mod run;
mod store;

const USAGE: &str = "cargo up [--force] [--back] [--last] [--build-only]";
/// Set for the start that installs, so it keeps the way back and the data first (`before_install`).
const INSTALL_ENV: &str = "GHOSTEX_UP_INSTALL";

#[derive(Default)]
struct Options {
    force: bool,
    back: bool,
    last: bool,
    build_only: bool,
    /// The process that works apart from the terminal.
    worker: bool,
    /// The newest source is in place and this is its own code: build and install it.
    pulled: bool,
}

impl Options {
    fn parse(args: &[String]) -> Res<Self> {
        let mut opts = Self::default();
        for arg in args {
            match arg.as_str() {
                "--force" => opts.force = true,
                "--back" => opts.back = true,
                "--last" => opts.last = true,
                "--build-only" => opts.build_only = true,
                "--worker" => opts.worker = true,
                "--pulled" => opts.pulled = true,
                "--help" | "-h" => {
                    println!("Usage: {USAGE}\n\nGets the newest main, builds it and installs it over your Ghostex.\n  --force       builds it again when you already have the newest\n  --back        puts the version before the last update back\n  --last        shows how the last update went, or follows the one that runs now\n  --build-only  gets and builds, installs nothing");
                    std::process::exit(0);
                }
                other => bail!("Unknown argument `{other}`.\nUsage: {USAGE}"),
            }
        }
        Ok(opts)
    }

    fn passed_on(&self) -> Vec<&'static str> {
        [
            (self.force, "--force"),
            (self.back, "--back"),
            (self.build_only, "--build-only"),
        ]
        .into_iter()
        .filter_map(|(on, flag)| on.then_some(flag))
        .collect()
    }
}

pub fn run(args: &[String]) -> Res<i32> {
    if start::runs_in_wsl() {
        bail!("Run cargo up in PowerShell, in the Windows checkout.");
    }
    let opts = Options::parse(args)?;
    if opts.back && opts.build_only {
        bail!("--back installs the version before, so it can't go with --build-only.");
    }
    if !opts.build_only && !opts.last {
        // Here and not only in the start: the process apart from the terminal no longer sees whose shell this was.
        start::refuse_test_shell()?;
    }
    if opts.pulled {
        return build_and_install(&opts);
    }
    if opts.worker {
        return Ok(run::finish(work(&opts)));
    }
    if opts.last {
        return run::show_last();
    }
    if run::is_running() {
        println!("An update already runs. Showing it:");
        return run::follow(None);
    }
    if let Some(problem) = rebuild::stale_login_session() {
        bail!("This terminal belongs to a login that has ended, so it can't sign the app ({problem}). Open a new Ghostex session or Terminal and type it there.");
    }
    if opts.back {
        let Some(previous) = store::previous() else {
            bail!(
                "There is no version to go back to yet: cargo up keeps one each time it installs."
            );
        };
        println!("Putting {} back.", previous.name);
    } else {
        let news = get::look()?;
        let installed = store::installed_commit();
        if installed.as_deref() == Some(&news.newest)
            && news.head == news.newest
            && !opts.force
            && !opts.build_only
        {
            println!(
                "You already have the newest: {}. Nothing to do.",
                get::name(&news.newest)
            );
            return Ok(0);
        }
        println!("{}", news.line(installed.as_deref()));
    }
    if !opts.back && util::output(&mut util::bun(["--version"])).is_err() {
        bail!("bun isn't on this terminal's PATH, and the build needs it. Install it from https://bun.sh, or open a new terminal. Nothing was changed.");
    }
    let worker = run::start_worker(&opts.passed_on())?;
    run::follow(worker)
}

/// Everything that changes this checkout or the installed app, under the lock every start takes.
fn work(opts: &Options) -> Res<i32> {
    run::announce()?;
    let _lock = acquire_start_lock("up")?;
    run::stop_if_asked()?;
    std::env::set_var(util::START_LOCK_HELD_ENV, "1");
    if opts.back {
        return go_back();
    }
    let news = get::look()?;
    get::check_libraries(&news)?;
    get::fast_forward(&news)?;
    #[cfg(windows)]
    get::free_own_program(&news);
    // Now by the code that just arrived.
    util::status_code(
        util::command("cargo")
            .args(["run", "--quiet", "--manifest-path"])
            .arg(root().join("tooling/xtask/Cargo.toml"))
            .args(["--", "up", "--pulled"])
            .args(opts.passed_on()),
    )
}

/// "9 min"
fn minutes(took: std::time::Duration) -> String {
    match (took.as_secs() + 30) / 60 {
        0 => "under a minute".into(),
        minutes => format!("{minutes} min"),
    }
}

fn build_and_install(opts: &Options) -> Res<i32> {
    let commit = get::head()?;
    let installed = store::installed_commit();
    if let Some(installed) = installed
        .as_deref()
        .filter(|_| !opts.force && !opts.build_only)
    {
        if !get::changes_the_app(installed, &commit) {
            store::remember_installed(&commit)?;
            println!("Your folder is on the newest main. Nothing in it changes the app since your version, so there is nothing to install.");
            return Ok(0);
        }
    }
    store::trim();
    let jobs = machine::check_room(store::has_build_output())?;
    let ready = match rebuild::ready_to_start(false, !opts.build_only)? {
        Ok(ready) => ready,
        Err(why) => bail!("Not started: {why}"),
    };
    if !opts.build_only {
        store::check_database(&commit)?;
    }
    run::say("Getting the libraries and packages that belong to it.");
    get::libraries()?;
    util::check(&mut util::bun(["install", "--frozen-lockfile", "--silent"]))?;
    run::stop_if_asked()?;

    run::say(&format!(
        "Building {}, {jobs} job{} at once.{}",
        get::name(&commit),
        if jobs == 1 { "" } else { "s" },
        store::last_build()
            .map(|took| format!(" The last one took {}.", minutes(took)))
            .unwrap_or_else(
                || " The first one takes the longest, later ones are much shorter.".into()
            )
    ));
    let marks = health::LogMarks::now();
    let output = store::BuildOutput::before();
    // macOS builds and installs in one start: its installed bundle alone may claim documents in Finder, so a --build-only one is not the same app.
    let one_start = cfg!(target_os = "macos") && !opts.build_only;
    let prepare = |command: &mut Command| {
        command
            .env("CARGO_BUILD_JOBS", jobs.to_string())
            .env_remove("GHOSTEX_ZIG")
            .env_remove("ZIG");
        if let Some(identity) = &ready.identity {
            command.env("GHOSTEX_GPUI_SIGN_IDENTITY", identity);
        }
        if cfg!(target_os = "linux") && rebuild::build_cache().is_none() {
            command.env("RUSTC_WRAPPER", "");
        }
    };
    let own = std::env::current_exe()?;
    let mut build = if one_start {
        let mut command = util::command(&own);
        command.arg("start").env(INSTALL_ENV, "1");
        command
    } else {
        machine::in_turn(&own, &["start", "--build-only"])
    };
    prepare(&mut build);
    let stopped = |_: &_| output.after(None);
    let (mut code, mut took) = run::build(&mut build).inspect_err(stopped)?;
    if code != 0 && !run::replacing() {
        if let Some(why) = rebuild::kache_retry(&mut build, &run::build_log()) {
            run::say(&format!("Trying once more, {why}."));
            (code, took) = run::build(&mut build).inspect_err(stopped)?;
        }
    }
    output.after(Some(took));
    if code != 0 {
        return Ok(failed(code));
    }
    if opts.build_only {
        store::trim();
        run::say(&format!(
            "Built {} in {}. Nothing was installed.",
            get::name(&commit),
            minutes(took)
        ));
        return Ok(0);
    }
    if !one_start {
        run::say(&format!("Built in {}.", minutes(took)));
        let mut install = util::command(&own);
        install
            .args(["start", "--install-only"])
            .env(INSTALL_ENV, "1");
        prepare(&mut install);
        code = run::build(&mut install)?.0;
        if code != 0 {
            return Ok(failed(code));
        }
    }
    store::remember_installed(&commit)?;
    store::trim();
    Ok(checked(&marks, &get::name(&commit), true))
}

fn go_back() -> Res<i32> {
    let Some(previous) = store::previous() else {
        bail!("There is no version to go back to.");
    };
    if let Err(why) = rebuild::ready_to_start(true, true)? {
        bail!("Not started: {why}");
    }
    store::check_way_back(&previous)?;
    let marks = health::LogMarks::now();
    let mut install = util::command(std::env::current_exe()?);
    install
        .arg("start")
        .arg(format!("--install-only={}", previous.app.display()))
        .env(INSTALL_ENV, "back");
    let (code, _) = run::build(&mut install)?;
    if code != 0 {
        return Ok(failed(code));
    }
    match &previous.commit {
        Some(commit) => store::remember_installed(commit)?,
        None => store::forget_installed(),
    }
    Ok(checked(&marks, &previous.name, false))
}

/// The start found that it may not change the installed app, before it touched anything.
pub fn refused(why: &str) {
    if util::env_trimmed(INSTALL_ENV).is_some() {
        run::note_stop(why);
    }
}

/// Any finished install over the same app, also a plain start's, repairs one that broke off.
pub fn installed(app: &Path) {
    if app == rebuild::installed_app() && store::is_replacing() {
        let _ = store::mark_replacing(false);
    }
}

/// Called by the start right before it closes and replaces the installed app; does nothing for a plain start.
pub fn before_install(installed: &Path) -> Res {
    let Some(kind) = util::env_trimmed(INSTALL_ENV) else {
        return Ok(());
    };
    std::env::remove_var(INSTALL_ENV);
    keep_and_begin(&kind, installed).inspect_err(|why| run::note_stop(&why.to_string()))?;
    run::say("Replacing Ghostex now. It closes and opens again by itself.");
    Ok(())
}

fn keep_and_begin(kind: &str, installed: &Path) -> Res {
    // Copied before Ghostex closes: a full disk or a damaged database stops here, with everything still running.
    store::keep_database()?;
    if kind != "back" {
        store::keep_installed(installed, &get::head()?)?;
    }
    // An install before this one may have broken off; stopping here leaves its mark.
    let broken_before = store::is_replacing();
    store::mark_replacing(true)?;
    run::begin_replacing().inspect_err(|_| {
        let _ = store::mark_replacing(broken_before);
    })
}

fn failed(code: i32) -> i32 {
    if let Some(why) = run::noted_stop() {
        println!("{why}\nYour Ghostex was not touched.");
        return code;
    }
    let log = run::build_log();
    for line in rebuild::error_lines(&log).iter().rev().take(6).rev() {
        println!("  {line}");
    }
    if run::replacing() {
        run::say(if store::previous().is_some() {
            "The install did not finish, see above. Run cargo up again, or cargo up --back for the version before."
        } else {
            "The install did not finish, see above. Run cargo up again."
        });
    } else {
        run::say("The build failed, see above. Your Ghostex was not touched.");
    }
    println!("Full output: {}", run::build_log_path().display());
    code
}

/// The health check a minute after the start, and the last lines.
fn checked(marks: &health::LogMarks, name: &str, can_go_back: bool) -> i32 {
    run::say("Ghostex is open again. Checking it for a minute.");
    let server = rebuild::wait_for_gxserver();
    let verdict = health::check(
        server.map(|run| run.pid),
        marks,
        health::SETTLE,
        health::SAMPLE_GAP,
    );
    if verdict.healthy() {
        run::say(&format!("Done, you're on {name}."));
        return 0;
    }
    run::say(&format!(
        "{name} is installed, but something is wrong: {}",
        verdict.line()
    ));
    if can_go_back && store::previous().is_some() {
        println!("cargo up --back puts the version before back.");
    }
    4
}
