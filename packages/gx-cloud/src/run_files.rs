//! What may never go on a cloud box with a project's files.
//!
//! CDXC:CloudBoxes 2026-12-25 DECISION:
//! User, on the page "Agents here, heavy work on cloud boxes", picked the command that checks this
//! itself ("Never without your yes: a project you haven't allowed, security work that isn't public,
//! .env files, sign-ins and databases. The command checks this itself and refuses, so it doesn't
//! depend on the agent remembering"). Files git ignores never go either: only what git would track
//! is collected (server/src/cloud_boxes/runs/source.rs).

/// Why a file stays on this computer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeptHere {
    /// Its name says it holds settings with secrets or a sign-in, whoever has it already.
    Private,
    /// A key, a certificate or a database that isn't part of the project's shared code.
    NotShared,
}

/// Whether the file at `path` (with `/`) must stay here. `shared` is true when the same path is in
/// the code the project already pushed: a test certificate everyone has is part of the project, a
/// new one is not.
pub fn kept_here(path: &str, shared: bool) -> Option<KeptHere> {
    let name = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
    if private_name(&name) {
        return Some(KeptHere::Private);
    }
    (!shared && key_or_database(&name)).then_some(KeptHere::NotShared)
}

fn private_name(name: &str) -> bool {
    if name == ".env" || name.starts_with(".env.") {
        // `.env.example` and friends are the templates a project shares on purpose.
        return ![
            "example", "sample", "template", "dist", "defaults", "schema",
        ]
        .iter()
        .any(|word| name.split('.').any(|part| part == *word));
    }
    if name == ".envrc" || name.ends_with(".env") {
        return true;
    }
    matches!(
        name,
        ".netrc" | "_netrc" | ".pgpass" | ".git-credentials" | "auth.json"
    ) || (["id_rsa", "id_dsa", "id_ecdsa", "id_ed25519"]
        .iter()
        .any(|key| name == *key))
}

fn key_or_database(name: &str) -> bool {
    const ENDINGS: [&str; 16] = [
        ".pem",
        ".key",
        ".p8",
        ".p12",
        ".pfx",
        ".jks",
        ".keystore",
        ".kdbx",
        ".mobileprovision",
        ".sqlite",
        ".sqlite3",
        ".db",
        ".db-wal",
        ".db-shm",
        ".sqlite-wal",
        ".sqlite3-wal",
    ];
    name == ".npmrc"
        || name == ".pypirc"
        || name.starts_with("credentials")
        || name.starts_with("service-account")
        || ENDINGS.iter().any(|ending| name.ends_with(ending))
}

/// What a text looks like when it holds a live key: where the key starts, and how many of its
/// characters must follow.
const KEY_STARTS: [(&str, usize); 17] = [
    ("sk_live_", 16),
    ("rk_live_", 16),
    ("ibk_", 20),
    ("boat_live_", 16),
    ("sk-ant-api", 30),
    ("sk-ant-oat", 30),
    ("sk-proj-", 30),
    ("ghp_", 36),
    ("gho_", 36),
    ("ghu_", 36),
    ("ghs_", 36),
    ("ghr_", 36),
    ("github_pat_", 50),
    ("AKIA", 16),
    ("xoxb-", 20),
    ("xoxp-", 20),
    ("AIza", 35),
];

/// The most of a key that is looked at.
const KEY_BYTES: usize = 256;

/// Whether `bytes` hold what looks like a real key.
pub fn holds_a_key(bytes: &[u8]) -> bool {
    (0..bytes.len()).any(|at| match bytes[at] {
        b'P' => private_key_at(&bytes[at..]),
        // Inside a longer word it is part of something else.
        b's' | b'r' | b'i' | b'b' | b'g' | b'A' | b'x' if at == 0 || !in_word(bytes[at - 1]) => {
            key_at(&bytes[at..])
        }
        _ => false,
    })
}

fn in_word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-')
}

fn key_at(bytes: &[u8]) -> bool {
    KEY_STARTS.iter().any(|(start, length)| {
        let Some(rest) = bytes.strip_prefix(start.as_bytes()) else {
            return false;
        };
        // A made-up one ("ghp_xxxxxxxx…") repeats a character; a real one doesn't.
        let mut seen = [false; 256];
        let run = rest
            .iter()
            .take(KEY_BYTES)
            .take_while(|byte| in_word(**byte))
            .inspect(|byte| seen[**byte as usize] = true)
            .count();
        run >= *length && seen.iter().filter(|used| **used).count() >= 8
    })
}

fn private_key_at(bytes: &[u8]) -> bool {
    let Some(body) = bytes.strip_prefix(b"PRIVATE KEY-----") else {
        return false;
    };
    let base64 = |byte: &u8| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/' | b'=');
    let start = body
        .iter()
        .position(|byte| !byte.is_ascii_whitespace())
        .unwrap_or(body.len());
    start > 0
        && body[start..]
            .iter()
            .take(40)
            .filter(|byte| base64(byte))
            .count()
            == 40
}

#[cfg(test)]
mod tests {
    use super::*;

    // Nobody sees a private file leave with a build, so these rules are held by tests.
    #[test]
    fn private_files_stay_here_even_when_the_project_shares_them() {
        for path in [
            ".env",
            "apps/web/.env.local",
            ".env.production",
            "config/prod.env",
            ".envrc",
            ".netrc",
            "a/id_ed25519",
            "x/auth.json",
        ] {
            assert_eq!(kept_here(path, true), Some(KeptHere::Private), "{path}");
        }
        for path in [".env.example", "a/.env.sample", "src/environment.rs"] {
            assert_eq!(kept_here(path, false), None, "{path}");
        }
    }

    #[test]
    fn new_keys_and_databases_stay_here_and_shared_ones_go() {
        for path in ["certs/dev.pem", "data/app.sqlite3", "a/b.DB", ".npmrc"] {
            assert_eq!(kept_here(path, false), Some(KeptHere::NotShared), "{path}");
            assert_eq!(kept_here(path, true), None, "{path}");
        }
    }

    #[test]
    fn a_live_key_is_seen_and_a_made_up_one_is_not() {
        let real = format!("token = \"ghp_{}\"", "aB3dE5fG7hJ9kL1mN3pQ5rS7tU9vW1xY3zA5");
        assert!(holds_a_key(real.as_bytes()));
        assert!(!holds_a_key(
            format!("token = \"ghp_{}\"", "x".repeat(36)).as_bytes()
        ));
        assert!(!holds_a_key(b"starts with sk_live_ or ibk_"));
        let pem = format!(
            "-----BEGIN PRIVATE KEY-----\n{}\n",
            "MIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcwggSj"
        );
        assert!(holds_a_key(pem.as_bytes()));
        assert!(!holds_a_key(b"-----BEGIN PRIVATE KEY-----\\n..."));
    }
}
