//! Keeps a test server, and everything started from its `env.sh`, off the user's screen.
//!
//! CDXC:Build 2026-12-29 WHY: a connector test asked a test server's CLI to sign in, and Chrome's first-start window came up on the user's real screen again and again ("i keep getting this"). Three ways led there. The server and `env.sh` kept the caller's display. Without a display `xdg-open` runs `$BROWSER`, and Omarchy's (`omarchy-launch-browser`) starts the browser through `systemd-run --user`, which needs no display variable. And gxserver looks the desktop up in the systemd user manager when it has no display (server/src/platform/linux_desktop_env.rs, which skips that for a test server). So the display variables go, and the programs that open something are stand-ins first on PATH (opener.sh), which write the address down in the server's `opened.log`.
//! A test with a display of its own names it (`start --display :150`) and is not guessed from DISPLAY: a guess that is wrong once is a window on the user's screen.
//! A test that needs sound runs `start` with PULSE_SERVER set to a sound server of its own. What gxserver and the app do on the desktop without a program (lock, password prompts, Keep Awake) they refuse themselves: `is_test_server` in server/src/config.rs.
//! Not covered: a program called by its full path (`/usr/bin/open`, which the macOS app uses), macOS's own `openURL`, a plain `open` in a session on macOS (gxserver leaves its PATH out there, server/src/zmx/launch.rs, so only BROWSER helps), programs that try the socket `wayland-0` without `WAYLAND_DISPLAY`, and with `--real-home` anything sent over the real session bus.
//! SEE-ALSO: server/src/ghostex_cli/app_restart.rs (a test copy of the app keeps its own environment).

use std::fs;
use std::path::Path;

use super::Server;
use crate::bail;
use crate::util::{env_trimmed, Res};

const OPENER: &str = include_str!("opener.sh");
/// The stand-in's own name, which BROWSER points at.
const OPENER_NAME: &str = "ghostex-test-opener";
/// The programs it stands in for. Browsers keep their own names: a test starts them itself.
const OPENERS: &[&str] = &[
    "xdg-open",
    "gio",
    "open",
    "gnome-open",
    "gvfs-open",
    "kde-open",
    "kde-open5",
    "exo-open",
    "wslview",
    "sensible-browser",
    "x-www-browser",
    "www-browser",
    "omarchy-launch-browser",
    "omarchy-launch-webapp",
    "omarchy-notification-send",
    "notify-send",
];

/// Variables that lead to the desktop of whoever starts the server or loads its `env.sh`.
pub(super) const SCREEN_VARIABLES: &[&str] = &[
    "DISPLAY",
    "WAYLAND_DISPLAY",
    "WAYLAND_SOCKET",
    "XAUTHORITY",
    "XDG_CURRENT_DESKTOP",
    "XDG_SESSION_DESKTOP",
    "XDG_SESSION_TYPE",
    "DESKTOP_SESSION",
    "HYPRLAND_INSTANCE_SIGNATURE",
    "SWAYSOCK",
    "I3SOCK",
    "NIRI_SOCKET",
    "XDG_ACTIVATION_TOKEN",
    "DESKTOP_STARTUP_ID",
];

/// A socket that cannot exist: only root can make `/nonexistent`.
const NO_SOUND_SERVER: &str = "/nonexistent/ghostex-test-server-has-no-sound";

/// Holds the test's own display, for a server started with `--display`.
const DISPLAY_FILE: &str = "display";

/// Accepts `:<number>` from 10 up: a desktop and its XWayland take the first free numbers from 0.
pub(super) fn check_display(display: &str) -> Res {
    let number = display
        .strip_prefix(':')
        .filter(|number| !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit()))
        .and_then(|number| number.parse::<u32>().ok());
    match number {
        Some(10..) => Ok(()),
        Some(_) => bail!("--display {display} can be the user's own screen. Start a display of your own from :10 up (Xvfb :150) and name that."),
        None => bail!("--display takes an X11 display of your own, such as :150."),
    }
}

impl Server {
    pub(super) fn openers(&self) -> std::path::PathBuf {
        self.folder.join("openers")
    }

    /// What the browser on the test's own display is started with, and nothing else is.
    pub(super) fn browser_argument(&self) -> String {
        format!("--user-data-dir={} ", self.folder.join("browser").display())
    }

    /// The test's own display, `None` when everything is only written down.
    pub(super) fn display(&self) -> Option<String> {
        let display = fs::read_to_string(self.folder.join(DISPLAY_FILE)).ok()?;
        let display = display.trim();
        (!display.is_empty()).then(|| display.to_string())
    }

    /// Writes the stand-ins, and keeps or drops the test's own display.
    pub(super) fn prepare_screen(&self, display: Option<&str>) -> Res {
        install(&self.openers())?;
        let file = self.folder.join(DISPLAY_FILE);
        match display {
            Some(display) => fs::write(file, display)?,
            None => {
                let _ = fs::remove_file(file);
            }
        }
        Ok(())
    }

    pub(super) fn screen_environment(&self) -> Vec<(&'static str, String)> {
        let browser = self.openers().join(OPENER_NAME).display().to_string();
        let sound = env_trimmed("PULSE_SERVER").unwrap_or(format!("unix:{NO_SOUND_SERVER}"));
        // No speakers or microphone either: a test copy's sounds came out of the user's.
        let mut environment = vec![
            ("BROWSER", browser),
            ("PULSE_SERVER", sound),
            ("PIPEWIRE_REMOTE", NO_SOUND_SERVER.into()),
        ];
        if let Some(display) = self.display() {
            environment.push(("DISPLAY", display));
            environment.push(("XDG_SESSION_TYPE", "x11".into()));
        }
        environment
    }
}

fn install(openers: &Path) -> Res {
    fs::create_dir_all(openers)?;
    let opener = openers.join(OPENER_NAME);
    fs::write(&opener, OPENER)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::{symlink, PermissionsExt};
        fs::set_permissions(&opener, fs::Permissions::from_mode(0o755))?;
        for name in OPENERS {
            let link = openers.join(name);
            let _ = fs::remove_file(&link);
            symlink(OPENER_NAME, link)?;
        }
    }
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;
    use std::process::Command;

    struct Folder(PathBuf);

    impl Folder {
        /// A server folder with the stand-ins, and `system/` with a program that says it ran.
        fn new(name: &str) -> Self {
            let folder =
                std::env::temp_dir().join(format!("gxts-screen-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&folder);
            install(&folder.join("openers")).unwrap();
            fs::create_dir_all(folder.join("system")).unwrap();
            for name in [
                "gio",
                "open",
                "xdg-open",
                "omarchy-launch-browser",
                "chromium",
            ] {
                let program = folder.join("system").join(name);
                let ran = folder.join("ran.log");
                fs::write(
                    &program,
                    format!(
                        "#!/bin/sh\necho \"{name} [$DISPLAY] $*\" >>'{}'\n",
                        ran.display()
                    ),
                )
                .unwrap();
                fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
            }
            Self(folder)
        }

        fn run(&self, program: &str, args: &[&str]) {
            let path = format!(
                "{}:{}:/usr/bin:/bin",
                self.0.join("openers").display(),
                self.0.join("system").display()
            );
            let status = Command::new("sh")
                .args(["-c", "name=$1; shift; \"$name\" \"$@\"", "sh", program])
                .args(args)
                .env("PATH", path)
                .env_remove("DISPLAY")
                .status()
                .unwrap();
            assert!(status.success(), "{program} {args:?}");
        }

        fn text(&self, file: &str) -> String {
            fs::read_to_string(self.0.join(file)).unwrap_or_default()
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn what_a_test_server_opens_is_only_written_down() {
        let folder = Folder::new("written");
        for name in OPENERS.iter().filter(|name| **name != "gio") {
            folder.run(name, &["https://example.test/sign-in?a=1&b=2"]);
        }
        folder.run("gio", &["open", "/some/folder"]);
        folder.run("open", &["-a", "Safari", "/some/file"]);
        assert_eq!(folder.text("ran.log"), "");
        let opened = folder.text("opened.log");
        assert_eq!(opened.lines().count(), OPENERS.len() + 1);
        assert!(opened.contains("\txdg-open\thttps://example.test/sign-in?a=1&b=2"));
        assert!(opened.contains("\tgio\topen /some/folder"));
        let mode = fs::metadata(folder.0.join("opened.log"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o077, 0, "an address can carry a sign-in code");
    }

    #[test]
    fn what_opens_nothing_reaches_the_real_program() {
        let folder = Folder::new("passed");
        folder.run("gio", &["trash", "/some/file"]);
        assert_eq!(folder.text("ran.log"), "gio [] trash /some/file\n");
        assert_eq!(folder.text("opened.log"), "");
    }

    #[test]
    fn macos_open_starts_a_test_copy_and_nothing_else() {
        let folder = Folder::new("macos");
        let installed = folder.0.join("Applications");
        fs::create_dir_all(&installed).unwrap();
        let installed = installed.join("Ghostex.app").display().to_string();
        std::os::unix::fs::symlink(&installed, folder.0.join("Link.app")).unwrap();
        let link = folder.0.join("Link.app").display().to_string();
        let started: &[&[&str]] = &[
            &["/tmp/Test.app"],
            &["-n", "/tmp/Ghostex Test.app/"],
            &["-ng", "-a", "/tmp/Test.app"],
            &["-na", "/tmp/Test.app"],
            &[
                "-n",
                "/tmp/Test.app",
                "--args",
                "--server",
                "http://127.0.0.1:58901",
            ],
            &["-n", "--env", "X=http://127.0.0.1:58901", "/tmp/Test.app"],
        ];
        for args in started {
            folder.run("open", args);
        }
        assert_eq!(folder.text("ran.log").lines().count(), started.len());
        assert_eq!(folder.text("opened.log"), "");
        let written: &[&[&str]] = &[
            &["-a", "/tmp/Safari.app", "/tmp/x.html"],
            &["-a", "/tmp/Safari.app", "http://example.test/"],
            &["-a", "Preview.app"],
            &["-na", "Preview.app"],
            &["-b", "com.example.test"],
            &["-R", "/tmp/Test.app"],
            &["--reveal", "/tmp/Test.app"],
            &["/Applications/Ghostex.app"],
            &[&installed],
            &[&link],
            &["/no/such/folder/Test.app"],
            &["/tmp"],
        ];
        for args in written {
            folder.run("open", args);
        }
        assert_eq!(folder.text("ran.log").lines().count(), started.len());
        assert_eq!(folder.text("opened.log").lines().count(), written.len());
    }

    #[test]
    fn a_page_opens_on_the_tests_own_display_with_its_own_profile() {
        let folder = Folder::new("display");
        fs::write(folder.0.join(DISPLAY_FILE), ":150").unwrap();
        folder.run("xdg-open", &["https://example.test/"]);
        folder.run("notify-send", &["Done", "https://example.test/"]);
        for _ in 0..100 {
            if !folder.text("ran.log").is_empty() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let ran = folder.text("ran.log");
        assert_eq!(ran.lines().count(), 1, "{ran}");
        assert!(ran.starts_with("chromium [:150] --user-data-dir="), "{ran}");
        assert!(ran.trim_end().ends_with("https://example.test/"), "{ran}");
        assert_eq!(folder.text("opened.log").lines().count(), 2);
    }

    #[test]
    fn the_users_own_screen_is_no_test_display() {
        for display in [":10", ":150"] {
            assert!(check_display(display).is_ok(), "{display}");
        }
        for display in [
            ":0",
            ":1",
            ":9",
            "",
            ":",
            "150",
            ":150.0",
            "wayland-1",
            "host:150",
        ] {
            assert!(check_display(display).is_err(), "{display}");
        }
    }
}
