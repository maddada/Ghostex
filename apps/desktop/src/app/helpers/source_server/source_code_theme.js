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
 * CDXC:CodeEditor 2026-12-30 DECISION:
 * User (Q3942): disable VS Code's built-in Copilot Chat and hide its empty secondary sidebar by default in Ghostex's unlinked editor settings (`chat.disableAIFeatures: true`, `workbench.secondarySideBar.defaultVisibility: "hidden"`), saving ~130 MB RAM and 3-5 seconds of startup contention without touching linked VS Code configs or overriding choices the user explicitly makes later.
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
  const blankComments = (text) =>
    text.replace(/"(?:\\.|[^"\\])*"|\/\/[^\n]*|\/\*[\s\S]*?\*\//g, (part) =>
      part[0] === '"' ? part : " ".repeat(part.length),
    );
  const insertAtObjectStart = (text, plain, entries) => {
    const opensAt = plain.search(/\S/);
    // VS Code takes a file that is empty, or has only comments, for empty settings.
    if (opensAt < 0) {
      const above = text.trim() ? `${text.trimEnd()}\n` : "";
      return `${above}{\n  ${entries.join(",\n  ")}\n}\n`;
    }
    if (plain[opensAt] !== "{") return undefined;
    const empty = /^\{\s*\}/.test(plain.slice(opensAt));
    const joined = entries.join(",\n  ");
    return `${text.slice(0, opensAt + 1)}\n  ${joined}${empty ? "\n" : ","}${text.slice(opensAt + 1)}`;
  };
  const writeAtomic = (settingsPath, content, existing) => {
    fs.mkdirSync(path.dirname(settingsPath), { recursive: true });
    const temporary = `${settingsPath}.${process.pid}.tmp`;
    fs.writeFileSync(temporary, content, { mode: 0o600 });
    if (existing) fs.chmodSync(temporary, existing.mode & 0o777);
    fs.renameSync(temporary, settingsPath);
  };
  try {
    const userDataDir = valueOf("--user-data-dir");
    const linkConfig = process.argv.includes("--link-vscode-user-config");
    const linkedDir = linkConfig && valueOf("--vscode-user-config-dir");
    if (!userDataDir) return;
    if (linkedDir && fs.existsSync(path.join(linkedDir, "settings.json"))) return;

    const settingsPath = path.join(userDataDir, "User", "settings.json");
    const themeMarker = path.join(userDataDir, "ghostex-follows-theme");
    const aiMarker = path.join(userDataDir, "ghostex-default-ai-chat-off");
    const follow = '"window.autoDetectColorScheme": true';
    const seededTheme = '"workbench.colorTheme": "Dark 2026"';
    const disableAi = '"chat.disableAIFeatures": true';
    const hideSecondary = '"workbench.secondarySideBar.defaultVisibility": "hidden"';
    const existing = fs.lstatSync(settingsPath, { throwIfNoEntry: false });
    if (existing && !existing.isFile()) return;

    const canSeedAiDefaults = !linkConfig;
    let text;
    let changed = false;
    let aiSettled = true;

    if (!existing) {
      const entries = [follow, seededTheme];
      if (canSeedAiDefaults) entries.push(disableAi, hideSecondary);
      text = `{\n  ${entries.join(",\n  ")}\n}\n`;
      changed = true;
    } else {
      text = fs.readFileSync(settingsPath, "utf8");
      if (!fs.existsSync(themeMarker)) {
        const plain = blankComments(text);
        const themeKeys =
          plain.match(/"(?:workbench\.(?:colorTheme|preferred\w*ColorTheme)|window\.autoDetectColorScheme)"\s*:/g) ?? [];
        const seededAt = plain.search(/"workbench\.colorTheme"\s*:\s*"Dark 2026"/);
        if (themeKeys.length === 1 && seededAt >= 0) {
          text = `${text.slice(0, seededAt)}${follow},\n  ${text.slice(seededAt)}`;
          changed = true;
        } else if (themeKeys.length === 0) {
          const updated = insertAtObjectStart(text, plain, [follow]);
          if (updated !== undefined) {
            text = updated;
            changed = true;
          }
        }
      }
      if (canSeedAiDefaults && !fs.existsSync(aiMarker)) {
        const plain = blankComments(text);
        const additions = [];
        if (!/"chat\.disableAIFeatures"\s*:/.test(plain)) additions.push(disableAi);
        if (!/"workbench\.secondarySideBar\.defaultVisibility"\s*:/.test(plain)) {
          additions.push(hideSecondary);
        }
        if (additions.length > 0) {
          const updated = insertAtObjectStart(text, plain, additions);
          if (updated !== undefined) {
            text = updated;
            changed = true;
          } else {
            aiSettled = false;
          }
        }
      }
    }

    if (changed && text !== undefined) {
      writeAtomic(settingsPath, text, existing);
    }
    if (!fs.existsSync(themeMarker)) {
      fs.mkdirSync(userDataDir, { recursive: true });
      fs.writeFileSync(themeMarker, "");
    }
    if (canSeedAiDefaults && aiSettled && !fs.existsSync(aiMarker)) {
      fs.mkdirSync(userDataDir, { recursive: true });
      fs.writeFileSync(aiMarker, "");
    }
  } catch {
    // The editor opens without it, in the settings it already has.
  }
})();
