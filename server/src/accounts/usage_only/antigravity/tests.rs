use super::*;

#[test]
fn file_login_explains_missing_usage_without_reconnect() {
    let home = tempfile::tempdir().unwrap();
    let cli = home.path().join(".gemini/antigravity-cli");
    std::fs::create_dir_all(&cli).unwrap();
    let login = cli.join("antigravity-oauth-token");
    assert!(matches!(
        isolated_login_failure(home.path()),
        Failure::NeedsSignIn(_)
    ));
    std::os::unix::fs::symlink("/dev/null", &login).unwrap();
    assert!(matches!(
        isolated_login_failure(home.path()),
        Failure::NeedsSignIn(_)
    ));
    std::fs::remove_file(&login).unwrap();
    std::fs::File::create(&login).unwrap();
    assert!(matches!(
        isolated_login_failure(home.path()),
        Failure::FileLogin
    ));
    let cached = file_login_reading();
    assert_eq!(cached.status, "ready");
    assert!(cached.usage.is_empty() && cached.updated_at.is_none());
    assert!(cached.error.unwrap().contains("Secret Service"));
}

#[test]
fn file_login_reads_only_the_current_disposable_copy() {
    use std::os::unix::fs::PermissionsExt;
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let paths = crate::paths::get_gxserver_paths(Some(home.to_owned()));
    let cli = home.join(".gemini/antigravity-cli");
    std::fs::create_dir_all(&cli).unwrap();
    let login = cli.join("antigravity-oauth-token");
    let program = home.join("agy");
    std::fs::write(&program, r#"#!/bin/sh
set -eu
if [ "$1" = "--settings" ]; then echo 'Not signed in'; exit 1; fi
test "$*" = "usage --json"
test "$(cat "$HOME/.gemini/config/mcp_config.json")" = '{"mcpServers":{}}'
test ! -e "$HOME/.gemini/antigravity-cli/settings.json"
file="$HOME/.gemini/antigravity-cli/antigravity-oauth-token"
if [ -e "$file-unified-session" ]; then test ! -e "$file"; file="$file-unified"; fi
test ! -L "$file"
test "$(stat -c %a "$file")" = 600
account=$(cat "$file")
if [ "$account" = unavailable ]; then exit 1; fi
echo rewritten > "$file"
echo "$HOME" > "$0.last"
printf '{"command":{"name":"usage","data":{"groups":[{"buckets":[{"id":"gemini-5h","remaining_fraction":0.75}]}],"email":"%s"}}}\n' "$account"
"#).unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700)).unwrap();
    std::fs::write(cli.join("settings.json"), "private").unwrap();
    let folder = Folder::prepare(&paths, home).unwrap();
    let cached = folder
        .home
        .join(".gemini/antigravity-cli/antigravity-oauth-token");
    std::os::unix::fs::symlink(&login, &cached).unwrap();
    let folder = Folder::prepare(&paths, home).unwrap();
    assert!(cached.symlink_metadata().is_err());
    let program = program.to_str().unwrap();
    let read = || match status_line_read(program, &folder, home) {
        Err(Failure::FileLogin) => retry_file_login(program, home, false),
        result => result,
    };
    for account in ["first@example.invalid", "second@example.invalid"] {
        write_private(&login, account.as_bytes()).unwrap();
        let status = read().unwrap();
        assert_eq!(status_email(&status), account);
        assert_eq!(status["quota"]["gemini-5h"]["remaining_fraction"], 0.75);
        assert_eq!(std::fs::read_to_string(&login).unwrap(), account);
        let last = std::fs::read_to_string(home.join("agy.last")).unwrap();
        assert!(!Path::new(last.trim()).exists());
    }
    // The newer sign-in: its marker picks its own file, even beside an older login.
    let newer = cli.join(NEWER_LOGIN_FILE);
    let marker = cli.join(NEWER_LOGIN_MARKER);
    write_private(&newer, b"newer@example.invalid").unwrap();
    assert_eq!(status_email(&read().unwrap()), "second@example.invalid");
    write_private(&marker, b"").unwrap();
    assert_eq!(status_email(&read().unwrap()), "newer@example.invalid");
    std::fs::remove_file(&newer).unwrap();
    assert!(matches!(read(), Err(Failure::NeedsSignIn(_))));
    std::fs::remove_file(&marker).unwrap();
    let old = UsageAccount {
        id: "removed".into(),
        provider: UsageProvider::Antigravity,
        identity: IDENTITY.into(),
        name: "old@example.invalid".into(),
        email: "old@example.invalid".into(),
        user_disabled: false,
        show_in_titlebar: false,
        credential: Credential::default(),
    };
    let stale = login_generation().wrapping_sub(1);
    finish_refresh(&paths, &old, stale, Ok(json!({"ghostexFileLogin":true})));
    assert!(super::super::reading(&old.id).is_none());
    super::super::keep_reading(
        &old.id,
        super::super::fresh_reading(map(
            &json!({"quota":{"gemini-5h":{"remaining_fraction":0.75}}}),
        )),
    );
    assert!(!super::super::reading(&old.id).unwrap().usage.is_empty());
    super::super::publish(&paths, &old, Err(Failure::Unavailable(NO_USAGE.into())));
    assert!(super::super::reading(&old.id).unwrap().usage.is_empty());
    super::super::forget_reading(&old.id);
    assert!(matches!(
        apply_status(&paths, &old, json!({"ghostexFileLogin":true})),
        Err(Failure::Unavailable(_))
    ));
    write_private(&login, b"unavailable").unwrap();
    assert!(matches!(read(), Err(Failure::Unavailable(_))));
    assert!(matches!(
        retry_file_login(program, home, true),
        Err(Failure::FileLogin)
    ));
    std::fs::hard_link(&login, home.join("other")).unwrap();
    assert!(matches!(read(), Err(Failure::FileLogin)));
    std::fs::remove_file(login).unwrap();
    assert!(matches!(read(), Err(Failure::NeedsSignIn(_))));
}

#[test]
fn the_keyring_marker_follows_the_real_home() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let paths = crate::paths::get_gxserver_paths(Some(home.to_owned()));
    let real = home.join(".gemini").join(KEYRING_MARKER);
    std::fs::create_dir_all(real.parent().unwrap()).unwrap();
    let marked = || {
        let folder = Folder::prepare(&paths, home).unwrap();
        folder.home.join(".gemini").join(KEYRING_MARKER).exists()
    };
    assert!(!marked());
    std::fs::write(&real, "").unwrap();
    assert!(marked());
    std::fs::remove_file(&real).unwrap();
    assert!(!marked());
}
