//! Gives each chat's commands and hooks that chat's own variables.
//!
//! CDXC:Security 2027-01-01 WHY:
//! `agy` starts commands and hooks with its own environment and offers no other per conversation, so a chat's session and token can't go the way Codex's do (`shell_environment_policy.set`). In the shared `agy`'s environment they would reach every chat. It does name the conversation there, and finds `bash` and `sh` through its `PATH` (checked with agy 1.6.7), so the first folder on that `PATH` holds a `bash` and a `sh` of ours: they read the variables of that one conversation from a file only the user can read, take themselves off `PATH`, and become the real shell. A conversation without a file (a subagent in a hook, one that is closed) gets none, never another chat's.
//! A command in agy's own terminal sandbox does not pass here and sees none of these variables. Ghostex can't be reached from there either (ghostex_tools/launch.rs), so it could not use them.

use std::collections::BTreeMap;
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

const SHELLS: [&str; 2] = ["bash", "sh"];

pub(super) struct Shells {
    /// The first folder on the shared agy's `PATH`.
    bin: PathBuf,
    /// One file per conversation. They hold session tokens, so they lie beside gxserver's own.
    pub(super) chats: PathBuf,
}

impl Shells {
    /// Writes the shells of the group `key`. An error means the chats can't share.
    /// This program's alone: one of the same group that takes no more chats can still run.
    pub(super) fn prepare(key: &str, path: &str) -> Result<Self, String> {
        let paths = crate::paths::get_gxserver_paths(None);
        let [bins, chats] =
            [paths.runtime_dir, paths.auth_dir].map(|dir| dir.join(super::ANTIGRAVITY.folder));
        remove_left_behind(&bins);
        remove_left_behind(&chats);
        let own = format!("{key}-{}", std::process::id());
        Self::prepare_in(bins.join(format!("{own}.bin")), chats.join(own), path)
    }

    pub(super) fn prepare_in(bin: PathBuf, chats: PathBuf, path: &str) -> Result<Self, String> {
        let failed = |error: std::io::Error| error.to_string();
        for dir in [&bin, &chats] {
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(dir)
                .map_err(failed)?;
        }
        let shells = Self { bin, chats };
        for shell in SHELLS {
            let real = path
                .split(':')
                .map(|folder| Path::new(folder).join(shell))
                .find(|file| file.is_file() && !file.starts_with(&shells.bin));
            // Without the real one agy has to find none, as it would without us.
            if let Some(real) = real {
                shells.write_shell(shell, &real).map_err(failed)?;
            } else if shell == "sh" {
                return Err("there is no sh on this chat's PATH".to_string());
            }
        }
        Ok(shells)
    }

    fn write_shell(&self, name: &str, real: &Path) -> std::io::Result<()> {
        let quoted = |path: &Path| quote(&path.to_string_lossy());
        let (bin, chats) = (quoted(&self.bin), quoted(&self.chats));
        let text = format!(
            r#"#!/bin/sh
# Written by Ghostex: gives a command of a shared Antigravity the variables of its own chat.
_gx_bin={bin}
case ":$PATH:" in
  *":$_gx_bin:"*)
    _gx_rest="${{PATH#*"$_gx_bin"}}"
    _gx_first="${{PATH%%"$_gx_bin"*}}"
    if [ -n "$_gx_first" ]; then PATH="${{_gx_first%:}}$_gx_rest"; else PATH="${{_gx_rest#:}}"; fi
    export PATH
    ;;
esac
{chats_env}={chats}
export {chats_env}
_gx_chat="${{ANTIGRAVITY_ROOT_CONVERSATION_ID:-${{ANTIGRAVITY_CONVERSATION_ID:-}}}}"
case "$_gx_chat" in
  ''|*[!0-9A-Za-z-]*) ;;
  *) if [ -r {chats}/"$_gx_chat" ]; then . {chats}/"$_gx_chat"; fi ;;
esac
unset _gx_bin _gx_rest _gx_first _gx_chat
exec {real} "$@"
"#,
            chats_env = super::CHATS_ENV,
            real = quoted(real),
        );
        let part = self.bin.join(format!("{name}.{}", std::process::id()));
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o700)
            .open(&part)?;
        file.write_all(text.as_bytes())?;
        drop(file);
        std::fs::rename(&part, self.bin.join(name))
    }

    /// The shared agy's `PATH`.
    pub(super) fn path(&self, path: &str) -> String {
        format!("{}:{path}", self.bin.display())
    }

    /// From now on the commands and hooks of `conversation` get `variables`.
    pub(super) fn open(
        &self,
        conversation: &str,
        variables: &BTreeMap<String, String>,
    ) -> Result<(), String> {
        let file = self
            .file_of(conversation)
            .ok_or_else(|| "this conversation's id can't name a file".to_string())?;
        let text: String = variables
            .iter()
            .filter(|(name, _)| is_shell_name(name))
            .map(|(name, value)| format!("export {name}={}\n", quote(value)))
            .collect();
        let part = self.chats.join(format!("{conversation}.new"));
        std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&part)
            .and_then(|mut out| out.write_all(text.as_bytes()))
            .and_then(|()| std::fs::rename(&part, &file))
            .map_err(|error| error.to_string())
    }

    pub(super) fn close(&self, conversation: &str) {
        if let Some(file) = self.file_of(conversation) {
            let _ = std::fs::remove_file(file);
        }
    }

    /// No token stays behind in a file.
    pub(super) fn remove(&self) {
        for dir in [&self.chats, &self.bin] {
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    fn file_of(&self, conversation: &str) -> Option<PathBuf> {
        let plain = |c: char| c.is_ascii_alphanumeric() || c == '-';
        (!conversation.is_empty() && conversation.chars().all(plain))
            .then(|| self.chats.join(conversation))
    }
}

impl Drop for Shells {
    fn drop(&mut self) {
        self.remove();
    }
}

/// Removes the folders of programs that were killed. They are named after their process.
fn remove_left_behind(folder: &Path) {
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let owner = name
            .trim_end_matches(".bin")
            .rsplit_once('-')
            .and_then(|(_, pid)| pid.parse::<libc::pid_t>().ok())
            .filter(|pid| *pid > 1);
        // SAFETY: signal 0 only asks whether the process is there.
        if owner.is_some_and(|pid| unsafe { libc::kill(pid, 0) } != 0) {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

fn is_shell_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with(|c: char| c.is_ascii_digit())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    /// A chat's token in another chat's command would let that one speak as the first.
    #[test]
    fn a_command_gets_the_variables_of_its_own_chat_and_of_no_other() {
        let dir = std::env::temp_dir().join(format!("ghostex agy's shells {}", std::process::id()));
        let path = std::env::var("PATH").unwrap();
        let shells = Shells::prepare_in(dir.join("bin"), dir.join("chats"), &path).unwrap();
        let variables = |token: &str| {
            BTreeMap::from([
                ("GHOSTEX_SESSION_TOKEN".to_string(), token.to_string()),
                ("NOT A NAME".to_string(), "x".to_string()),
            ])
        };
        shells
            .open("chat-a", &variables("it's a\n$(echo no)"))
            .unwrap();
        shells.open("chat-b", &variables("b")).unwrap();
        assert!(shells.open("../chat-b", &variables("c")).is_err());
        let run = |shell: &str, names: &[(&str, &str)]| {
            let said = Command::new(dir.join("bin").join(shell))
                .args([
                    "-c",
                    r#"printf '%s|%s' "${GHOSTEX_SESSION_TOKEN-none}" "$PATH""#,
                ])
                .env_clear()
                .env("PATH", shells.path(&path))
                .envs(names.iter().copied())
                .output()
                .unwrap();
            let said = String::from_utf8(said.stdout).unwrap();
            let (token, its_path) = said.rsplit_once('|').unwrap();
            assert_eq!(its_path, path, "our folder is off its PATH");
            token.to_string()
        };
        const ROOT: &str = "ANTIGRAVITY_ROOT_CONVERSATION_ID";
        const OWN: &str = "ANTIGRAVITY_CONVERSATION_ID";
        for shell in SHELLS {
            // A subagent's command belongs to its chat.
            let of_a = [(OWN, "helper"), (ROOT, "chat-a")];
            assert_eq!(run(shell, &of_a), "it's a\n$(echo no)");
            assert_eq!(run(shell, &[(OWN, "chat-b")]), "b");
            for nobody in ["helper", "../chats/chat-a", ""] {
                assert_eq!(run(shell, &[(OWN, nobody)]), "none", "{nobody}");
            }
            assert_eq!(run(shell, &[]), "none");
        }
        shells.close("chat-a");
        assert_eq!(run("sh", &[(OWN, "chat-a")]), "none");
        drop(shells);
        assert!(!dir.join("chats").exists() && !dir.join("bin").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
