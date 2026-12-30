/*
 * CDXC:Build 2026-12-29 WHY:
 * Vitest setup guard (loaded by both vitest.config.ts and tooling/release-gpui/vitest.release.config.ts)
 * so JavaScript/TypeScript test suites and child processes they spawn with `...process.env` never
 * inherit or touch the user's real HOME, XDG, AppData, Ghostex, live server session, or agent folders.
 * SEE-ALSO: packages/paths/src/test_isolation.rs, .cargo/config.toml, tooling/run-clean-test-env.sh, tooling/test-env-guard.test.mjs.
 */
import { existsSync, mkdtempSync, readdirSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';

export const ISOLATED_FOLDER_ENV_VARS = [
  'XDG_DATA_HOME',
  'XDG_CONFIG_HOME',
  'XDG_STATE_HOME',
  'XDG_CACHE_HOME',
  'XDG_RUNTIME_DIR',
  'APPDATA',
  'LOCALAPPDATA',
  'GHOSTEX_HOME',
  'ghostex_SETTINGS_PATH',
  'GHOSTEX_GPUI_CEF_CACHE_DIR',
  'GHOSTEX_COMPONENT_STORE_DIR',
  'GHOSTEX_ON_DEMAND_CACHE_DIR',
  'GHOSTEX_AGENT_HOOK_STATE_DIR',
  'GHOSTEX_LIVE_PAGES_DIR',
  'GHOSTEX_TAILCAT_BIN',
  'GHOSTEX_GXSERVER_AUTH_TOKEN_FILE',
  'GHOSTEX_GXSERVER_BASE_URL',
  'GHOSTEX_GXSERVER_DEV_PORT',
  'GHOSTEX_SESSION_TOKEN',
  'GHOSTEX_SESSION_TOKEN_FILE',
  'GHOSTEX_GLOBAL_SESSION_REF',
  'GHOSTEX_SESSION_ID',
  'GHOSTEX_NATIVE_SESSION_ID',
  'GHOSTEX_SESSION_STATE_FILE',
  'GHOSTEX_PROMPT_HANDSHAKE_DIR',
  'GHOSTEX_QUICK_COMPACT_DIR',
  'CODEX_HOME',
  'CLAUDE_CONFIG_DIR',
  'CLAUDE_SECURESTORAGE_CONFIG_DIR',
  'CLAUDE_JOB_DIR',
  'XSWAP_HOME',
  'T3CODE_HOME',
  'HERMES_HOME',
  'GROK_HOME',
  'COPILOT_HOME',
  'CURSOR_CONFIG_DIR',
  'OPENCODE_CONFIG_DIR',
  'KIRO_HOME',
  'CODEBUDDY_CONFIG_DIR',
  'QODER_CONFIG_DIR',
  'PI_CONFIG_DIR',
  'PI_CODING_AGENT_DIR',
  'VIBE_HOME',
  'AUTOHAND_HOME',
  'SARVAM_HOME',
  'FREEBUFF_CONFIG_DIR',
  'DSH_HOME',
  'AMP_DATA_DIR',
  'AMP_CONFIG_DIR',
  'GOOSE_CONFIG_DIR',
  'MUX_ROOT',
  'HEX_APPLICATION_SUPPORT_DIR',
  'GOOGLE_WORKSPACE_CLI_CONFIG_DIR',
  'ZMX_DIR',
  'ZMX_ROOT',
  'ZDOTDIR',
  'MISE_DATA_DIR',
  'ASDF_DATA_DIR',
  'ASDF_DIR',
  'UV_TOOL_DIR',
  'VOXL_TLS_DIR',
];

const GUARD_KEY = Symbol.for('ghostex.vitest.isolatedHome');

function promoteRealMiseBinsInPath() {
  const rawPath = process.env.PATH;
  if (!rawPath) return;
  const entries = rawPath.split(path.delimiter);
  const hasMiseShims = entries.some(
    (dir) => path.basename(dir) === 'shims' && path.basename(path.dirname(dir)) === 'mise'
  );
  if (!hasMiseShims) return;

  const promoted = [];
  const pushUnique = (dir) => {
    if (dir && existsSync(dir) && !promoted.includes(dir)) promoted.push(dir);
  };
  for (const dir of entries) {
    if (dir.includes(`${path.sep}mise${path.sep}installs${path.sep}`)) {
      pushUnique(dir);
    }
  }
  const hasTool = (tool) =>
    promoted.some((dir) => dir.includes(`${path.sep}mise${path.sep}installs${path.sep}${tool}${path.sep}`));

  const origHome = process.env.HOME || process.env.USERPROFILE || '';
  const miseData =
    process.env.MISE_DATA_DIR ||
    (process.env.XDG_DATA_HOME ? path.join(process.env.XDG_DATA_HOME, 'mise') : '') ||
    (origHome ? path.join(origHome, '.local', 'share', 'mise') : '');
  if (miseData) {
    for (const [tool, versionEnv] of [
      ['bun', 'MISE_BUN_VERSION'],
      ['node', 'MISE_NODE_VERSION'],
    ]) {
      if (hasTool(tool)) continue;
      const toolDir = path.join(miseData, 'installs', tool);
      const pinned = process.env[versionEnv];
      if (pinned) {
        const pinnedBin = path.join(toolDir, pinned, 'bin');
        if (existsSync(pinnedBin)) {
          pushUnique(pinnedBin);
          continue;
        }
      }
      const latest = path.join(toolDir, 'latest', 'bin');
      if (existsSync(latest)) {
        pushUnique(latest);
        continue;
      }
      if (existsSync(toolDir)) {
        try {
          const versions = readdirSync(toolDir).sort();
          const newest = versions.at(-1);
          if (newest) pushUnique(path.join(toolDir, newest, 'bin'));
        } catch {
          /* ignore unreadable mise installs directory */
        }
      }
    }
  }
  if (promoted.length > 0) {
    const rest = entries.filter((dir) => !promoted.includes(dir));
    process.env.PATH = [...promoted, ...rest].join(path.delimiter);
  }
}

if (!globalThis[GUARD_KEY]) {
  promoteRealMiseBinsInPath();
  const testHome = mkdtempSync(path.join(tmpdir(), 'ghostex-vitest-home-'));
  globalThis[GUARD_KEY] = testHome;

  for (const key of ISOLATED_FOLDER_ENV_VARS) {
    delete process.env[key];
  }
  process.env.HOME = testHome;
  process.env.USERPROFILE = testHome;

  process.once('exit', () => {
    try {
      rmSync(testHome, { force: true, recursive: true });
    } catch {
      /* Best-effort cleanup of temp home at worker exit. */
    }
  });
}
