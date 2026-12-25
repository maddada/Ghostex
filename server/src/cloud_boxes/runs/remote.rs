//! Talking to one run box: commands, the box's script (`box_side.sh`), and files both ways. The
//! services differ in how much one call may carry; everything larger goes in parts, side by side.

use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use base64::Engine as _;
use ghostex_gx_cloud::boat::shell_quote;
use ghostex_gx_cloud::provider::ExecOutput;
use sha2::{Digest, Sha256};

use super::super::ops::{Ops, Target};
use super::store::Answer;

const BOX_SCRIPT: &[u8] = include_bytes!("box_side.sh");
/// Calls at a time for one file.
const LANES: usize = 8;

#[derive(Clone)]
pub(super) struct Remote {
    pub(super) ops: Ops,
    pub(super) target: Target,
    /// The folder on the box everything is in.
    pub(super) root: String,
}

/// How a job on the box is doing.
pub(super) enum JobState {
    Running,
    Ended {
        code: i64,
        why: String,
    },
    /// Its process is gone without a result: the box restarted.
    Gone,
}

pub(super) struct Followed {
    pub(super) size: u64,
    pub(super) state: JobState,
    pub(super) bytes: Vec<u8>,
}

/// SHA-256 in hex, as `sha256sum` on the box prints it.
pub(super) fn checksum(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

fn hex(digest: &[u8]) -> String {
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn file_checksum(path: &Path) -> std::io::Result<String> {
    let mut file = std::fs::File::open(path)?;
    let (mut hasher, mut buffer) = (Sha256::new(), vec![0; 1024 * 1024]);
    loop {
        match file.read(&mut buffer)? {
            0 => return Ok(hex(&hasher.finalize())),
            read => hasher.update(&buffer[..read]),
        }
    }
}

fn decode(text: &str) -> Answer<Vec<u8>> {
    base64::engine::general_purpose::STANDARD
        .decode(text.trim())
        .map_err(|_| "The box sent an unreadable answer.".to_string())
}

/// Tries a call that may be repeated again when the network or the service had a bad moment.
fn patiently<T>(mut call: impl FnMut() -> Answer<T>) -> Answer<T> {
    let mut wait = 1;
    loop {
        match call() {
            Err(_) if wait <= 4 => {
                std::thread::sleep(Duration::from_secs(wait));
                wait *= 2;
            }
            answer => return answer,
        }
    }
}

/// Does `parts` pieces of work, [`LANES`] at a time.
fn side_by_side<T: Send>(parts: usize, work: impl Fn(usize) -> Answer<T> + Sync) -> Answer<Vec<T>> {
    let next = AtomicUsize::new(0);
    let done: Mutex<Vec<(usize, Answer<T>)>> = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..LANES.min(parts) {
            scope.spawn(|| loop {
                let part = next.fetch_add(1, Ordering::Relaxed);
                if part >= parts {
                    return;
                }
                let answer = work(part);
                let failed = answer.is_err();
                done.lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .push((part, answer));
                if failed {
                    next.store(parts, Ordering::Relaxed);
                }
            });
        }
    });
    let mut done = done
        .into_inner()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    done.sort_by_key(|(part, _)| *part);
    done.into_iter().map(|(_, answer)| answer).collect()
}

impl Remote {
    /// Runs shell text as the box's ordinary user.
    pub(super) fn sh(&self, script: &str, seconds: u64) -> Answer<ExecOutput> {
        self.ops
            .exec(&self.target, &["bash", "-c", script], None, seconds)
    }

    /// Runs one function of the box's script and gives what it printed.
    fn side(&self, args: &[&str], seconds: u64) -> Answer<String> {
        let words: Vec<String> = args.iter().map(|word| shell_quote(word)).collect();
        let output = self.sh(
            &format!(
                "bash {} {}",
                shell_quote(&format!("{}/run.sh", self.root)),
                words.join(" ")
            ),
            seconds,
        )?;
        if output.exit_code == 0 {
            return Ok(output.stdout);
        }
        let said = output.failure_tail();
        Err(if said.is_empty() {
            format!("The box couldn't do `{}`.", args[0])
        } else {
            format!("The box couldn't do `{}`: {said}", args[0])
        })
    }

    /// Finds the folder that lasts on this box and puts the script there.
    pub(super) fn set_up(&mut self) -> Answer<()> {
        if matches!(self.ops, Ops::Agent37 { .. }) {
            // Its image has no sudo; `sh -c` is the one form that runs as root there.
            let output = self.ops.exec(
                &self.target,
                &[
                    "sh",
                    "-c",
                    "command -v sudo >/dev/null || { export DEBIAN_FRONTEND=noninteractive; apt-get update -qq && apt-get install -y -qq --no-install-recommends sudo zstd unzip; } >/tmp/setup.log 2>&1; echo 'node ALL=(ALL) NOPASSWD:ALL' >/etc/sudoers.d/ghostex && chmod 440 /etc/sudoers.d/ghostex",
                ],
                None,
                300,
            )?;
            if output.exit_code != 0 {
                return Err("The box couldn't be set up.".to_string());
            }
        }
        let found = patiently(|| {
            self.sh(
                "if [ -d /data ] && [ -w /data ]; then d=/data/ghostex-run; else d=$HOME/.ghostex-run; fi; mkdir -p \"$d/in\" && echo \"$d\"",
                60,
            )
        })?;
        self.root = found.stdout.trim().to_string();
        if !self.root.starts_with('/') {
            return Err("The box has no folder to work in.".to_string());
        }
        self.push_script()?;
        // A box in Docker shares its computer's kernel: swap made in it would be the computer's.
        let swap = !matches!(self.ops, Ops::AgentBox { .. });
        self.side(&["setup", if swap { "swap" } else { "-" }], 300)
            .map(|_| ())
    }

    pub(super) fn push_script(&self) -> Answer<()> {
        self.push("run.sh", BOX_SCRIPT)
    }

    /// The most one call carries to the box.
    fn part_up(&self) -> usize {
        match self.ops {
            Ops::Instabox { .. } => 8 * 1024 * 1024,
            Ops::Boat { .. } => 3 * 1024 * 1024,
            Ops::AgentBox { .. } => 32 * 1024 * 1024,
            _ => 600 * 1024,
        }
    }

    /// The most of a file one answer carries back: a call's text is cut above 1 MB at Instabox and
    /// 512 KB at Agent 37, and base64 takes a third more.
    fn part_down(&self) -> usize {
        match self.ops {
            Ops::Instabox { .. } => 720 * 1024,
            Ops::Agent37 { .. } => 370 * 1024,
            Ops::AgentBox { .. } => 2 * 1024 * 1024,
            _ => 180 * 1024,
        }
    }

    fn write_part(&self, path: &str, bytes: &[u8]) -> Answer<()> {
        patiently(|| match &self.ops {
            Ops::Agent37 { key } => super::super::http::call(
                ghostex_gx_cloud::agent37::write(key, &self.target.provider_box_id, path, bytes),
                ghostex_gx_cloud::agent37::parse_write,
            )
            .map(|_| ())
            .map_err(|error| error.message),
            _ => self.ops.write_file(&self.target, path, bytes),
        })
    }

    /// Writes `bytes` to `name` in the box's folder.
    pub(super) fn push(&self, name: &str, bytes: &[u8]) -> Answer<()> {
        let path = format!("{}/{name}", self.root);
        let parts: Vec<&[u8]> = bytes.chunks(self.part_up()).collect();
        if parts.len() <= 1 {
            return self.write_part(&path, bytes);
        }
        side_by_side(parts.len(), |part| {
            self.write_part(&format!("{path}.{part:05}"), parts[part])
        })?;
        let sum = checksum(bytes);
        self.side(&["join", &path, &sum], 300).map(|_| ())
    }

    /// Whether the box could get `commit` from `address` without any sign-in.
    pub(super) fn base(&self, folder: &str, address: &str, commit: &str) -> bool {
        self.side(&["base", folder, address, commit], 300)
            .is_ok_and(|said| said.trim() == "yes")
    }

    pub(super) fn take(&self, folder: &str, commit: &str, base: Option<&str>) -> Answer<()> {
        self.side(&["take", folder, commit, base.unwrap_or("-")], 600)
            .map(|_| ())
    }

    /// Starts `command` in `folder` of the project, detached. `app` is what `look` opens.
    pub(super) fn start(
        &self,
        run_id: &str,
        folder: &str,
        seconds: u64,
        command: &str,
        app: Option<&str>,
    ) -> Answer<()> {
        let encode = |text: &str| base64::engine::general_purpose::STANDARD.encode(text);
        let (command, app) = (encode(command), app.map_or("-".to_string(), encode));
        patiently(|| {
            self.side(
                &[
                    "start",
                    run_id,
                    folder,
                    &seconds.to_string(),
                    &command,
                    &app,
                ],
                60,
            )
        })
        .map(|_| ())
    }

    /// The log from `offset` on, waiting up to `seconds` for more of it.
    pub(super) fn follow(&self, run_id: &str, offset: u64, seconds: u64) -> Answer<Followed> {
        let said = self.side(
            &[
                "follow",
                run_id,
                &offset.to_string(),
                &seconds.to_string(),
                &self.part_down().to_string(),
            ],
            seconds + 30,
        )?;
        let (first, rest) = said.split_once('\n').unwrap_or((said.as_str(), ""));
        let words: Vec<&str> = first.split(' ').collect();
        let size = words
            .first()
            .and_then(|word| word.parse().ok())
            .ok_or("The box sent an unreadable answer.")?;
        let state = match words.get(1).copied() {
            Some("running") => JobState::Running,
            Some("ended") => JobState::Ended {
                code: words.get(2).and_then(|code| code.parse().ok()).unwrap_or(1),
                why: words.get(3).unwrap_or(&"ended").to_string(),
            },
            _ => JobState::Gone,
        };
        Ok(Followed {
            size,
            state,
            bytes: decode(rest)?,
        })
    }

    pub(super) fn stop(&self, run_id: &str) -> Answer<()> {
        patiently(|| self.side(&["stop", run_id], 60)).map(|_| ())
    }

    /// Writes the asked files to `into` as one `.tar.gz`, part by part, since they may be larger than
    /// this computer's memory. Whether there are any, and the ones that aren't there.
    pub(super) fn files(
        &self,
        run_id: &str,
        folder: &str,
        wanted: &[String],
        into: &Path,
    ) -> Answer<(bool, Vec<String>)> {
        let mut args = vec!["files", run_id, folder];
        args.extend(wanted.iter().map(String::as_str));
        let said = self.side(&args, 600)?;
        let missing = said
            .lines()
            .filter_map(|line| line.strip_prefix("missing "))
            .map(str::to_string)
            .collect();
        let (size, sum) = said
            .lines()
            .find_map(|line| line.strip_prefix("size ")?.split_once(' '))
            .ok_or("The box sent an unreadable answer.")?;
        let size: usize = size
            .parse()
            .map_err(|_| "The box sent an unreadable answer.")?;
        if size == 0 {
            return Ok((false, missing));
        }
        if size > super::returned::MAX_PACKED {
            return Err("The files are more than 8 GB. Ask for fewer.".to_string());
        }
        let (path, part_size) = (format!("{}/out/{run_id}.tgz", self.root), self.part_down());
        let unwritten = |error: std::io::Error| format!("Couldn't save the files: {error}");
        let file = Mutex::new(std::fs::File::create(into).map_err(unwritten)?);
        side_by_side(size.div_ceil(part_size), |part| {
            let bytes = patiently(|| {
                decode(&self.side(
                    &[
                        "part",
                        &path,
                        &(part * part_size).to_string(),
                        &part_size.to_string(),
                    ],
                    120,
                )?)
            })?;
            let mut file = file.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            file.seek(SeekFrom::Start((part * part_size) as u64))
                .and_then(|_| file.write_all(&bytes))
                .map_err(unwritten)
        })?;
        if file_checksum(into).map_err(unwritten)? != sum.trim() {
            return Err("The files didn't arrive whole.".to_string());
        }
        Ok((true, missing))
    }
}
