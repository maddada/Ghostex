//! Finds a Chromium browser on this computer.

use super::*;

/// A Chromium browser to check with: the `GHOSTEX_CHROME` of this process's own environment
/// (gxserver's, never a caller's) when set, else a standalone headless shell
/// when installed (no Dock icon on macOS, no 2 GB code-sign bundle copy), else the usual install
/// places.
pub(super) fn chrome_binary() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("GHOSTEX_CHROME")
        .map(PathBuf::from)
        .filter(|path| path.is_file())
    {
        return Some(path);
    }
    chrome_candidates().into_iter().find(|path| path.is_file())
}

fn chrome_candidates() -> Vec<PathBuf> {
    let mut candidates = headless_shell_candidates();
    if cfg!(target_os = "macos") {
        let apps = [
            "Google Chrome.app/Contents/MacOS/Google Chrome",
            "Chromium.app/Contents/MacOS/Chromium",
            "Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
            "Brave Browser.app/Contents/MacOS/Brave Browser",
        ];
        let mut roots = vec![PathBuf::from("/Applications")];
        if let Some(home) = std::env::var_os("HOME") {
            roots.push(PathBuf::from(home).join("Applications"));
        }
        for root in &roots {
            for app in apps {
                candidates.push(root.join(app));
            }
        }
    } else if cfg!(windows) {
        let programs = [
            "Google/Chrome/Application/chrome.exe",
            "Microsoft/Edge/Application/msedge.exe",
            "BraveSoftware/Brave-Browser/Application/brave.exe",
            "Chromium/Application/chrome.exe",
        ];
        for root in ["PROGRAMFILES", "PROGRAMFILES(X86)", "LOCALAPPDATA"] {
            if let Some(root) = std::env::var_os(root) {
                for program in programs {
                    candidates.push(PathBuf::from(&root).join(program));
                }
            }
        }
    } else {
        let names = [
            "google-chrome",
            "google-chrome-stable",
            "chromium",
            "chromium-browser",
            "microsoft-edge",
            "brave-browser",
        ];
        if let Some(path) = std::env::var_os("PATH") {
            for dir in std::env::split_paths(&path) {
                for name in names {
                    candidates.push(dir.join(name));
                }
            }
        }
    }
    candidates
}

/// Standalone `chrome-headless-shell` builds (Playwright cache, Puppeteer cache, PATH), newest
/// first. On macOS this avoids launching `Google Chrome.app`, so LaunchServices never flashes a
/// Dock icon and Chrome never clones its 2 GB bundle.
fn headless_shell_candidates() -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    let subpaths: &[&str] = if cfg!(target_os = "macos") {
        if cfg!(target_arch = "aarch64") {
            &[
                "chrome-headless-shell-mac-arm64/chrome-headless-shell",
                "chrome-headless-shell-mac-x64/chrome-headless-shell",
                "chrome-headless-shell-mac/chrome-headless-shell",
                "chrome-mac/headless_shell",
            ]
        } else {
            &[
                "chrome-headless-shell-mac-x64/chrome-headless-shell",
                "chrome-headless-shell-mac-arm64/chrome-headless-shell",
                "chrome-headless-shell-mac/chrome-headless-shell",
                "chrome-mac/headless_shell",
            ]
        }
    } else if cfg!(windows) {
        &[
            "chrome-headless-shell-win64/chrome-headless-shell.exe",
            "chrome-headless-shell-win32/chrome-headless-shell.exe",
            "chrome-win/headless_shell.exe",
        ]
    } else if cfg!(target_arch = "aarch64") {
        &[
            "chrome-headless-shell-linux-arm64/chrome-headless-shell",
            "chrome-headless-shell-linux64/chrome-headless-shell",
            "chrome-linux/headless_shell",
        ]
    } else {
        &[
            "chrome-headless-shell-linux64/chrome-headless-shell",
            "chrome-headless-shell-linux-arm64/chrome-headless-shell",
            "chrome-linux/headless_shell",
        ]
    };

    // 1. Playwright browser caches (newest revision first).
    let mut playwright_roots = Vec::new();
    if let Some(env_path) = std::env::var_os("PLAYWRIGHT_BROWSERS_PATH") {
        if !env_path.is_empty() && env_path != "0" {
            playwright_roots.push(PathBuf::from(env_path));
        }
    }
    if cfg!(target_os = "macos") {
        if let Some(home) = std::env::var_os("HOME") {
            let home = PathBuf::from(home);
            playwright_roots.push(home.join("Library/Caches/ms-playwright"));
            playwright_roots.push(home.join(".cache/ms-playwright"));
        }
    } else if cfg!(windows) {
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            playwright_roots.push(PathBuf::from(local).join("ms-playwright"));
        }
    } else {
        if let Some(xdg) = std::env::var_os("XDG_CACHE_HOME") {
            if !xdg.is_empty() {
                playwright_roots.push(PathBuf::from(xdg).join("ms-playwright"));
            }
        }
        if let Some(home) = std::env::var_os("HOME") {
            playwright_roots.push(PathBuf::from(home).join(".cache/ms-playwright"));
        }
    }
    for root in playwright_roots {
        let Ok(entries) = std::fs::read_dir(&root) else {
            continue;
        };
        let mut revisions: Vec<(u64, PathBuf)> = entries
            .filter_map(Result::ok)
            .filter_map(|entry| {
                let name = entry.file_name();
                let rev = name
                    .to_str()?
                    .strip_prefix("chromium_headless_shell-")?
                    .parse::<u64>()
                    .ok()?;
                Some((rev, entry.path()))
            })
            .collect();
        revisions.sort_by(|a, b| b.0.cmp(&a.0));
        for (_, dir) in revisions {
            for subpath in subpaths {
                candidates.push(dir.join(subpath));
            }
        }
    }

    // 2. Puppeteer browser caches (newest version first).
    let mut puppeteer_roots = Vec::new();
    if let Some(env_path) = std::env::var_os("PUPPETEER_CACHE_DIR") {
        if !env_path.is_empty() {
            puppeteer_roots.push(PathBuf::from(env_path));
        }
    }
    if cfg!(windows) {
        if let Some(profile) = std::env::var_os("USERPROFILE") {
            puppeteer_roots.push(PathBuf::from(profile).join(".cache/puppeteer"));
        }
    } else if let Some(home) = std::env::var_os("HOME") {
        puppeteer_roots.push(PathBuf::from(home).join(".cache/puppeteer"));
    }
    for root in puppeteer_roots {
        let shell_root = root.join("chrome-headless-shell");
        let Ok(entries) = std::fs::read_dir(&shell_root) else {
            continue;
        };
        let mut versions: Vec<(Vec<u64>, PathBuf)> = entries
            .filter_map(Result::ok)
            .filter_map(|entry| {
                let name = entry.file_name();
                let key = version_sort_key(name.to_str()?);
                Some((key, entry.path()))
            })
            .collect();
        versions.sort_by(|a, b| b.0.cmp(&a.0));
        for (_, dir) in versions {
            for subpath in subpaths {
                candidates.push(dir.join(subpath));
            }
        }
    }

    // 3. Standalone binary on PATH (and Homebrew bins on macOS for GUI-launched callers).
    let bin_names: &[&str] = if cfg!(windows) {
        &["chrome-headless-shell.exe", "headless_shell.exe"]
    } else {
        &["chrome-headless-shell", "headless_shell"]
    };
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            for name in bin_names {
                candidates.push(dir.join(name));
            }
        }
    }
    if cfg!(target_os = "macos") {
        for dir in ["/opt/homebrew/bin", "/usr/local/bin"] {
            for name in bin_names {
                candidates.push(Path::new(dir).join(name));
            }
        }
    }

    candidates
}

fn version_sort_key(name: &str) -> Vec<u64> {
    name.split(|c: char| !c.is_ascii_digit())
        .filter(|part| !part.is_empty())
        .filter_map(|part| part.parse::<u64>().ok())
        .collect()
}
