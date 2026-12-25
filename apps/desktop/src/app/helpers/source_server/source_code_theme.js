/**
 * CDXC:CodeEditor 2026-12-25 WHY:
 * An open VS Code stayed dark after Ghostex went light, because its settings were made with a fixed
 * `Dark 2026`. Ghostex's own editor settings now ask VS Code to follow the page's light or dark
 * signal, which Ghostex sets to its own theme (`app_page_appearance` in cef/shell/browser_appearance.rs),
 * so an open editor changes in place and keeps its files and unsaved text.
 * Settings made before this, with nothing but Ghostex's own `Dark 2026` or no theme at all, are
 * switched over once; the marker file remembers that, so turning it off in VS Code stays off. A theme
 * picked in VS Code, and the user's own linked VS Code settings, are never touched.
 *
 * Runs inside Node ahead of code-server, on this computer, in WSL and on a remote Linux or macOS
 * computer, so all of them behave the same.
 */
(() => {
  const fs = require("node:fs");
  const path = require("node:path");
  const valueOf = (name) => {
    const at = process.argv.indexOf(name);
    return at < 0 ? undefined : process.argv[at + 1];
  };
  try {
    const userDataDir = valueOf("--user-data-dir");
    const linkedDir =
      process.argv.includes("--link-vscode-user-config") && valueOf("--vscode-user-config-dir");
    if (!userDataDir) return;
    if (linkedDir && fs.existsSync(path.join(linkedDir, "settings.json"))) return;

    const settingsPath = path.join(userDataDir, "User", "settings.json");
    const marker = path.join(userDataDir, "ghostex-follows-theme");
    const follow = '"window.autoDetectColorScheme": true';
    const seededTheme = '"workbench.colorTheme": "Dark 2026"';
    const existing = fs.lstatSync(settingsPath, { throwIfNoEntry: false });
    let next;
    if (!existing) {
      next = `{\n  ${follow},\n  ${seededTheme}\n}\n`;
    } else if (existing.isFile() && !fs.existsSync(marker)) {
      const text = fs.readFileSync(settingsPath, "utf8");
      // The settings with their comments blanked out, so every place in it is the same one in `text`.
      const plain = text.replace(/"(?:\\.|[^"\\])*"|\/\/[^\n]*|\/\*[\s\S]*?\*\//g, (part) =>
        part[0] === '"' ? part : " ".repeat(part.length),
      );
      const themeKeys =
        plain.match(/"(?:workbench\.(?:colorTheme|preferred\w*ColorTheme)|window\.autoDetectColorScheme)"\s*:/g) ?? [];
      const seededAt = plain.search(/"workbench\.colorTheme"\s*:\s*"Dark 2026"/);
      const opensAt = plain.search(/\S/);
      if (themeKeys.length === 1 && seededAt >= 0) {
        next = `${text.slice(0, seededAt)}${follow},\n  ${text.slice(seededAt)}`;
      } else if (themeKeys.length === 0 && plain[opensAt] === "{") {
        const empty = /^\{\s*\}/.test(plain.slice(opensAt));
        next = `${text.slice(0, opensAt + 1)}\n  ${follow}${empty ? "\n" : ","}${text.slice(opensAt + 1)}`;
      }
    } else {
      return;
    }
    if (next !== undefined) {
      fs.mkdirSync(path.dirname(settingsPath), { recursive: true });
      const temporary = `${settingsPath}.${process.pid}.tmp`;
      fs.writeFileSync(temporary, next, { mode: 0o600 });
      if (existing) fs.chmodSync(temporary, existing.mode & 0o777);
      fs.renameSync(temporary, settingsPath);
    }
    fs.writeFileSync(marker, "");
  } catch {
    // The editor opens without it, in the theme its settings already have.
  }
})();
