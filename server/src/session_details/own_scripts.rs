//! The scripts a session started that its agent keeps no list of: one it detached (`setsid`,
//! `nohup … &`) and a command in a Quick terminal it opened. BLOCKING.
//!
//! CDXC:Coordinators 2026-12-26 DECISION:
//! User ("Do it", on "Stop reminding threads that only wait for a long-running script"): a script that still runs is not a finished job, however long it runs and whether it was started in the background tool, as a Monitor or in a Quick terminal. A thread (G0sr9) waited on two scripts it had started with `setsid -f`; the agent lists no job for those, so its idle watch read "no job runs" and told it three times that its job looked finished.
//!
//! CDXC:Coordinators 2026-12-26 WHY:
//! Such a script is no longer below its agent, so it is found by the environment it inherited (the session's name). That alone is not enough: test runs and tools leave helpers behind with the same environment (display servers, `adb`, container shims), and one of them would hide a stuck thread for days. So the script also has to be named in the session's transcript, as the command that started it is. macOS hides the environment of Apple's own programs (`/bin/bash`, `/bin/sleep`), and Windows has no such list; there a thread gets one reminder and its answer settles it (coordinators/idle_wait.rs).

use std::collections::HashSet;
use std::path::Path;

/// One script, by the process that runs it (its pid and start) or the Quick terminal it runs in.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum OwnScript {
    Process(i64, String),
    QuickTerminal(String),
}

/// Whether the transcript names `name`, on its own and not inside a longer word.
#[cfg_attr(not(unix), allow(dead_code))]
fn names(transcript: &str, name: &str) -> bool {
    let word = |ch: char| ch.is_alphanumeric() || matches!(ch, '_' | '-' | '.');
    transcript.match_indices(name).any(|(at, _)| {
        !transcript[..at].chars().next_back().is_some_and(word)
            && !transcript[at + name.len()..]
                .chars()
                .next()
                .is_some_and(|ch| ch.is_alphanumeric() || matches!(ch, '_' | '-'))
    })
}

#[cfg(not(unix))]
pub(crate) fn running_own_scripts(_zmx_name: &str, _transcript: &Path) -> HashSet<OwnScript> {
    HashSet::new()
}

#[cfg(not(unix))]
pub(crate) fn session_command_runs(_zmx_name: &str, _command: &str) -> Option<bool> {
    None
}

#[cfg(unix)]
pub(crate) use processes::{running_own_scripts, session_command_runs};

#[cfg(unix)]
mod processes {
    use super::*;
    use std::collections::HashMap;
    use std::io::{Read, Seek, SeekFrom};
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex, OnceLock};
    use std::time::{Duration, Instant};

    use crate::lru_map::LruMap;
    use crate::session_chat::{read_transcript_file_version, TranscriptFileVersion};

    /// How long one read of the computer's processes is reused by every waiting thread.
    const FRESH_FOR: Duration = Duration::from_secs(5);
    /// How much of a transcript's end is searched for the command that started a script.
    const TRANSCRIPT_TAIL_BYTES: u64 = 8 * 1024 * 1024;
    /// Transcripts whose tail search answers are cached by file version (small booleans only,
    /// never the 8 MiB tail buffer itself).
    const TAIL_CACHE_CAPACITY: usize = 512;
    const MAX_CACHED_NEEDLES_PER_TRANSCRIPT: usize = 256;
    /// Programs that stay behind for whoever needs them next, Ghostex's own, and an agent that
    /// outlived its host: never a script a thread waits on, even when it ran them by name.
    const RESIDENTS: &[&str] = &[
        "adb",
        "agy",
        "claude",
        "codex",
        "crashpad_handler",
        "dbus-daemon",
        "ghostex",
        "gpg-agent",
        "gxserver",
        "kache",
        "ssh-agent",
        "tailcat",
        "zmx",
    ];

    struct Started {
        pid: i64,
        start: String,
        session: String,
        /// What started it is gone and a process outside the session took it over: init, the
        /// user's systemd, or whatever a container puts in their place.
        detached: bool,
        /// It is the command its terminal is running, started from the session's shell.
        in_front: bool,
        command: String,
    }

    #[cfg(target_os = "macos")]
    fn holds_terminal(pid: i64) -> bool {
        crate::zmx::process_table_macos::process_group_and_foreground(pid)
            .is_some_and(|(group, front)| group == front)
    }

    #[cfg(not(target_os = "macos"))]
    fn holds_terminal(pid: i64) -> bool {
        u32::try_from(pid)
            .ok()
            .and_then(crate::proc_snapshot_linux::read_proc_stat)
            .is_some_and(|stat| stat.foreground_group > 0 && stat.group == stat.foreground_group)
    }

    #[cfg(target_os = "macos")]
    fn parent_and_command(pid: i64) -> Option<(i64, String)> {
        use crate::zmx::process_table_macos as table;
        let (parent, _, _) = table::process_parent_start_stopped(pid)?;
        Some((parent, table::process_command(pid)?))
    }

    #[cfg(not(target_os = "macos"))]
    fn parent_and_command(pid: i64) -> Option<(i64, String)> {
        let pid = u32::try_from(pid).ok()?;
        let stat = crate::proc_snapshot_linux::read_proc_stat(pid)?;
        if matches!(stat.state, 'Z' | 'X' | 'x') {
            return None;
        }
        let bytes = std::fs::read(format!("/proc/{pid}/cmdline")).ok()?;
        let command = String::from_utf8_lossy(&bytes).replace('\0', " ");
        Some((stat.ppid, command.trim().to_string()))
    }

    fn is_resident(program: &str) -> bool {
        RESIDENTS.contains(&program)
    }

    /// The session a process inherited.
    fn session_of(pid: i64) -> Option<String> {
        let value = |environment: &dyn Fn(&str) -> Option<String>| {
            environment("GHOSTEX_SESSION_ID").or_else(|| environment("ZMX_SESSION"))
        };
        #[cfg(target_os = "macos")]
        {
            let environment = crate::zmx::process_table_macos::process_environment(pid)?;
            value(&|name| {
                environment
                    .get(name)
                    .filter(|value| !value.is_empty())
                    .cloned()
            })
        }
        #[cfg(not(target_os = "macos"))]
        {
            let bytes = std::fs::read(format!("/proc/{pid}/environ")).ok()?;
            value(&|name| {
                bytes.split(|byte| *byte == 0).find_map(|entry| {
                    let value = entry.strip_prefix(name.as_bytes())?.strip_prefix(b"=")?;
                    (!value.is_empty()).then(|| String::from_utf8_lossy(value).into_owned())
                })
            })
        }
    }

    /// Every process on this computer that a session's shell or agent started.
    fn started() -> Arc<Vec<Started>> {
        static READ: Mutex<Option<(Instant, Arc<Vec<Started>>)>> = Mutex::new(None);
        let mut read = READ.lock().unwrap_or_else(|error| error.into_inner());
        if let Some((_, started)) = read.as_ref().filter(|(at, _)| at.elapsed() < FRESH_FOR) {
            return started.clone();
        }
        let mut found: Vec<(Started, i64)> = crate::zmx::all_process_ids()
            .into_iter()
            .filter_map(|pid| {
                let session = session_of(pid)?;
                let (parent, command) = parent_and_command(pid)?;
                let start =
                    crate::platform::process_start::start_identity(u32::try_from(pid).ok()?)?;
                let process = Started {
                    pid,
                    start,
                    session,
                    detached: false,
                    in_front: false,
                    command,
                };
                Some((process, parent))
            })
            .collect();
        let sessions: HashMap<i64, String> = found
            .iter()
            .map(|(process, _)| (process.pid, process.session.clone()))
            .collect();
        for (process, parent) in &mut found {
            // The session's own shell and agent hang below Ghostex's programs.
            if parent_and_command(*parent)
                .and_then(|(_, command)| crate::zmx::command_program(&command))
                .is_some_and(|program| is_resident(&program))
            {
                continue;
            }
            process.detached = sessions.get(parent) != Some(&process.session);
            process.in_front = !process.detached && holds_terminal(process.pid);
        }
        let started = Arc::new(
            found
                .into_iter()
                .map(|(process, _)| process)
                .collect::<Vec<_>>(),
        );
        *read = Some((Instant::now(), started.clone()));
        started
    }

    /// Whether a process of the session runs `command`; `None` when none of its processes can be read.
    pub(crate) fn session_command_runs(zmx_name: &str, command: &str) -> Option<bool> {
        let started = started();
        let mut own = started
            .iter()
            .filter(|process| process.session == zmx_name)
            .peekable();
        own.peek()?;
        Some(own.any(|process| process.command.contains(command)))
    }

    struct TailQueryCacheEntry {
        version: TranscriptFileVersion,
        opens_terminals: bool,
        named: HashMap<String, bool>,
    }

    fn tail_query_cache() -> &'static Mutex<LruMap<PathBuf, TailQueryCacheEntry>> {
        static CACHE: OnceLock<Mutex<LruMap<PathBuf, TailQueryCacheEntry>>> = OnceLock::new();
        CACHE.get_or_init(|| Mutex::new(LruMap::new(TAIL_CACHE_CAPACITY)))
    }

    /// Evaluates `running_own_scripts` needles against `transcript`'s 8 MiB tail, caching small
    /// boolean answers keyed by `TranscriptFileVersion` so unchanged transcripts do zero reads.
    ///
    /// CDXC:Coordinators 2026-12-28 WHY:
    /// Whenever any Quick terminal on the computer ran a foreground command, every idle-watch and
    /// remote-relay check opened and read 8 MiB from each transcript even when the file had not
    /// changed (W130, Refs #2587). Caching `opens_terminals` and queried program/session matches
    /// by `TranscriptFileVersion` keeps memory tiny while cutting idle reads to zero.
    fn resolve_tail_matches(
        path: &Path,
        detached: &[(&Started, String)],
        in_terminals: &[(&str, String)],
    ) -> Option<(bool, HashMap<String, bool>)> {
        let version = read_transcript_file_version(path).ok()?;
        let mut needed: Vec<String> = detached.iter().map(|(_, p)| p.clone()).collect();
        let terminal_needles = |out: &mut Vec<String>| {
            for (name, program) in in_terminals {
                out.push(program.clone());
                out.push((*name).to_string());
                let colon = name.replace('-', ":");
                if colon != *name {
                    out.push(colon);
                }
            }
        };
        if let Ok(mut cache) = tail_query_cache().lock() {
            if let Some(entry) = cache.get(path) {
                if entry.version == version {
                    let mut all_needed = needed.clone();
                    if entry.opens_terminals {
                        terminal_needles(&mut all_needed);
                    }
                    if all_needed
                        .iter()
                        .all(|needle| entry.named.contains_key(needle))
                    {
                        let resolved = all_needed
                            .into_iter()
                            .map(|needle| {
                                let matched = entry.named.get(&needle).copied().unwrap_or(false);
                                (needle, matched)
                            })
                            .collect();
                        return Some((entry.opens_terminals, resolved));
                    }
                }
            }
        }
        let tail = transcript_tail(path)?;
        let opens_terminals = tail.contains("ghostex terminal ");
        if opens_terminals {
            terminal_needles(&mut needed);
        }
        let mut resolved = HashMap::with_capacity(needed.len());
        for needle in needed {
            resolved
                .entry(needle)
                .or_insert_with_key(|needle| names(&tail, needle));
        }
        if read_transcript_file_version(path).ok().as_ref() == Some(&version) {
            if let Ok(mut cache) = tail_query_cache().lock() {
                if let Some(entry) = cache.get_mut(path).filter(|e| e.version == version) {
                    entry.opens_terminals = opens_terminals;
                    if entry.named.len() + resolved.len() > MAX_CACHED_NEEDLES_PER_TRANSCRIPT {
                        entry.named.clear();
                    }
                    if resolved.len() <= MAX_CACHED_NEEDLES_PER_TRANSCRIPT {
                        entry.named.extend(resolved.clone());
                    }
                } else {
                    let named = if resolved.len() <= MAX_CACHED_NEEDLES_PER_TRANSCRIPT {
                        resolved.clone()
                    } else {
                        HashMap::new()
                    };
                    cache.insert(
                        path.to_path_buf(),
                        TailQueryCacheEntry {
                            version,
                            opens_terminals,
                            named,
                        },
                    );
                }
            }
        }
        Some((opens_terminals, resolved))
    }

    /// The scripts of the session `zmx_name` that still run and that its agent keeps no list of.
    pub(crate) fn running_own_scripts(zmx_name: &str, transcript: &Path) -> HashSet<OwnScript> {
        let started = started();
        let mut detached: Vec<(&Started, String)> = Vec::new();
        let mut in_terminals: Vec<(&str, String)> = Vec::new();
        for process in started.iter() {
            let own = process.session == zmx_name;
            if !(if own {
                process.detached
            } else {
                process.in_front
            }) {
                continue;
            }
            let Some(program) = crate::zmx::command_program(&process.command)
                .filter(|program| !is_resident(program))
            else {
                continue;
            };
            if own {
                detached.push((process, program));
            } else {
                // Not `zmx_session_runs_foreground_command`: it takes `bash build.sh` for a shell at
                // its prompt.
                in_terminals.push((&process.session, program));
            }
        }
        if detached.is_empty() && in_terminals.is_empty() {
            return HashSet::new();
        }
        let Some((opens_terminals, matched)) =
            resolve_tail_matches(transcript, &detached, &in_terminals)
        else {
            return HashSet::new();
        };
        let has = |needle: &str| matched.get(needle).copied().unwrap_or(false);
        let scripts = detached
            .into_iter()
            .filter(|(_, program)| has(program))
            .map(|(process, _)| OwnScript::Process(process.pid, process.start.clone()));
        // `ghostex terminal` prints the session it opened, as `S1u:P2b2m:G0sr9` or its zmx name.
        let terminals = in_terminals
            .into_iter()
            .filter(|(name, program)| {
                opens_terminals && has(program) && (has(name) || has(&name.replace('-', ":")))
            })
            .map(|(name, _)| OwnScript::QuickTerminal(name.to_string()));
        scripts.chain(terminals).collect()
    }

    fn transcript_tail(path: &Path) -> Option<String> {
        let mut file = std::fs::File::open(path).ok()?;
        let length = file.metadata().ok()?.len();
        let start = length.saturating_sub(TRANSCRIPT_TAIL_BYTES);
        file.seek(SeekFrom::Start(start)).ok()?;
        let mut bytes = Vec::with_capacity((length - start) as usize);
        file.take(TRANSCRIPT_TAIL_BYTES)
            .read_to_end(&mut bytes)
            .ok()?;
        Some(String::from_utf8_lossy(&bytes).into_owned())
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    /// G0sr9, 2026-12-26: `setsid -f bash mac16send.sh`.
    #[test]
    fn a_detached_script_counts_while_it_runs_and_only_when_the_thread_named_it() {
        let folder = tempfile::tempdir().expect("folder");
        let session = format!("S1t-P1own-G{}", std::process::id());
        let script = folder.path().join("w1071watch.sh");
        std::fs::write(&script, "echo $$ > pid\nsleep 60\ntrue\n").expect("script");
        let status = std::process::Command::new("setsid")
            .args(["-f", "bash", "w1071watch.sh"])
            .current_dir(folder.path())
            .env("GHOSTEX_SESSION_ID", &session)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .expect("setsid");
        assert!(status.success());
        let pid = (0..100)
            .find_map(|_| {
                std::thread::sleep(std::time::Duration::from_millis(50));
                let text = std::fs::read_to_string(folder.path().join("pid")).ok()?;
                text.trim().parse::<i32>().ok()
            })
            .expect("the script started");
        let transcript = folder.path().join("thread.jsonl");
        std::fs::write(&transcript, "setsid -f bash other.sh\n").expect("transcript");
        let unnamed = running_own_scripts(&session, &transcript);
        std::fs::write(&transcript, "\"setsid -f bash w1071watch.sh >/dev/null\"\n")
            .expect("transcript");
        let named = running_own_scripts(&session, &transcript);
        let elsewhere = running_own_scripts("S1t-P1own-Gother", &transcript);
        // SAFETY: the process group this test started, led by the script's own shell.
        unsafe { libc::kill(-pid, libc::SIGKILL) };
        assert!(unnamed.is_empty(), "{unnamed:?}");
        assert_eq!(named.len(), 1, "{named:?}");
        assert!(elsewhere.is_empty(), "{elsewhere:?}");
        // The process list is kept for a few seconds.
        std::thread::sleep(std::time::Duration::from_millis(5_200));
        assert!(running_own_scripts(&session, &transcript).is_empty());
    }

    #[test]
    fn a_name_inside_a_longer_word_is_not_that_name() {
        assert!(names("bash /tmp/watch.py \\n", "watch.py"));
        assert!(!names("bash rewatch.py", "watch.py"));
        assert!(!names("S1u-P2b2m-G0sr99", "S1u-P2b2m-G0sr9"));
    }
}
