mod model;
mod scan;
mod ui;

#[cfg(test)]
ghostex_paths::isolate_test_process!("ghostex-history");

use crate::model::Agent;
use crate::model::Session;
use crate::scan::ScanOptions;
use std::io;
use std::io::Write;
use std::path::{Path, PathBuf};

/*
CDXC:PromptSearch 2026-06-25-20:43:
The scriptable --list mode is a companion to the alt-screen viewer for quick filtering and smoke checks.
Treat closed stdout pipes as normal termination so commands like ghostex-history --list | head do not report a panic.

CDXC:PromptSearch 2026-06-25-21:54:
Ctrl+R resume should follow Zehn's agent command matrix and accept-all option shape.
Expose --accept-all/--no-accept-all on ghostex-history so Ghostex-owned launchers
can pass the gxserver global permission policy through without parsing TUI state
themselves.
*/

/// Times as Settings > General > Time format says (CDXC:TimeFormat 2026-12-31 in
/// packages/i18n/src/clock.rs).
fn use_time_format() {
    let path = ghostex_paths::GhostexPaths::resolve()
        .config_dir
        .join("native-sidebar-settings.json");
    let settings = ghostex_paths::settings_file::read(&path)
        .ok()
        .and_then(|read| read.object);
    ghostex_i18n::clock::set_from_settings(settings.as_ref());
}

/// Run the same viewer from the standalone binary and the installed Ghostex CLI.
/// Check filenames before reading transcripts and the parsed ids before displaying them.
pub fn run(
    args: &[String],
    allows_file: &dyn Fn(&Path) -> bool,
    allows_id: &dyn Fn(&str) -> bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let cli = Cli::parse(args)?;
    if cli.help {
        print_help("ghostex-history");
        return Ok(());
    }
    use_time_format();
    let sessions = scan::scan_sessions(&ScanOptions {
        home: cli.home,
        agent_filter: cli.agent,
        allows_file,
        allows_id,
    });
    if cli.list {
        write_session_list(&sessions)?;
        return Ok(());
    }
    ui::run(sessions, cli.accept_all_resume)?;
    Ok(())
}

struct Cli {
    accept_all_resume: bool,
    agent: Option<Agent>,
    help: bool,
    home: PathBuf,
    list: bool,
}

impl Cli {
    fn parse(args: &[String]) -> Result<Self, String> {
        let mut args = args.iter();
        let mut agent = None;
        let mut help = false;
        let mut home = ghostex_paths::user_home_dir();
        let mut list = false;
        let mut accept_all_resume = false;

        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--accept-all" => accept_all_resume = true,
                "--agent" => {
                    let value = args
                        .next()
                        .ok_or_else(|| "--agent requires a value".to_string())?;
                    agent = Agent::from_filter(value)
                        .ok_or_else(|| format!("unknown agent '{value}'"))
                        .map(Some)?;
                }
                "--help" | "-h" => help = true,
                "--home" => {
                    let value = args
                        .next()
                        .ok_or_else(|| "--home requires a value".to_string())?;
                    home = PathBuf::from(value);
                }
                "--list" => list = true,
                "--no-accept-all" => accept_all_resume = false,
                other => return Err(format!("unknown argument '{other}'")),
            }
        }

        Ok(Self {
            accept_all_resume,
            agent,
            help,
            home,
            list,
        })
    }
}

fn write_session_list(sessions: &[Session]) -> io::Result<()> {
    let stdout = io::stdout();
    let mut output = io::BufWriter::new(stdout.lock());
    for session in sessions {
        if let Err(error) = writeln!(
            output,
            "{}\t{}\t{}\t{}\t{}",
            session.agent,
            session.updated_at,
            session.id,
            session.project,
            session.display_title()
        ) {
            if error.kind() == io::ErrorKind::BrokenPipe {
                return Ok(());
            }
            return Err(error);
        }
    }
    Ok(())
}

pub fn print_help(command: &str) {
    println!(
        "{command}\n\nUSAGE:\n    {command} [--agent codex|claude|pi|cursor|grok] [--home PATH] [--accept-all|--no-accept-all] [--list]\n\nKEYS:\n    type search text, up/down or ctrl+p/ctrl+n move, pageup/pagedown page\n    enter or ctrl+t opens the transcript, ctrl+r resumes the selected agent session\n    ctrl+e expands preview, ctrl+o toggles density\n    tab focuses filter/sort, left/right changes the focused option\n    transcript: up/down, pageup/pagedown, ctrl+u/ctrl+d, home/end scroll; ctrl+r resumes; q/esc/ctrl+t closes\n"
    );
}
