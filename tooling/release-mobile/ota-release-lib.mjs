/**
 * The decisions behind an OTA-only release of the phone app (tooling/release-mobile/ota-release.mjs):
 * which runtime versions the installed apps run, whether this checkout's JavaScript may go to them,
 * and which version it carries. Pure functions plus thin git and HTTP readers, so the rules are unit
 * tested (ota-release-lib.test.mjs) and the dispatcher and the workflow's check share them.
 *
 * CDXC:Release 2026-10-28 DECISION: a phone-only JavaScript change ships over the air without a
 * Ghostex release: no desktop builds, no Sparkle appcast, no tag and no GitHub release (user, after
 * 10.38.1 went out as a full release only to carry a phone JavaScript fix: "Yes, add it"). It is
 * refused when the phone's native side changed, because an update can't carry native code.
 *
 * CDXC:Release 2026-10-28 WHY: "the runtime the installed apps run" is read from the update server,
 * not recomputed from an old tag. A full release publishes its update to exactly the runtime its
 * APK was built with, so a runtime with a record on ota.ghostex.dev is one installed apps run, and a
 * runtime with none means the native inputs changed since the last app build. The update carries the
 * newest GitHub release's version (app.config.js only takes MAJOR.MINOR.PATCH, and the APK updater in
 * apps/mobile/app/src/updates/appUpdateStore.ts offers a new app unless the server's version is at
 * or above the newest release), so phones read it as "that release, plus a fix".
 */

import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

export const REPO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
export const MOBILE_APP = 'apps/mobile/app';
/**
 * What an update is exported and published for, each a folder of ota-export.sh's output. The update
 * server and expo-updates know two platforms; Android has two apps with their own runtime versions,
 * the direct download (`android`, the GitHub APK) and the Google Play app (`android-play`).
 *
 * CDXC:Release 2026-12-25 DECISION: phones with Ghostex from Google Play get the same updates as the
 * others, with a release and with `release:ota` (user: "Yes, send them there too"). The Play app's
 * update is exported with GHOSTEX_ANDROID_SELF_UPDATE=0, because the update's own app config
 * (`extra.androidSelfUpdate`) decides whether the JavaScript offers an APK, which Google forbids.
 */
export const OTA_TARGETS = ['android', 'android-play', 'ios'];
export const PLAY_TARGET = 'android-play';
export const DEFAULT_CHANNEL = 'production';

export function otaServer(env = process.env) {
  return (env.GHOSTEX_OTA_SERVER || 'https://ota.ghostex.dev').replace(/\/+$/, '');
}

/** The platform (`expo-platform`, the update server's route) a target's phones ask for. */
export function targetPlatform(target) {
  return target === PLAY_TARGET ? 'android' : target;
}

/**
 * The workflow's choice input → the target list: `both` is every phone, `android` both Android apps,
 * `android-play` only the Google Play app.
 */
export function parsePlatforms(value) {
  if (value === undefined || value === '' || value === 'both') return [...OTA_TARGETS];
  if (value === 'android') return ['android', PLAY_TARGET];
  if (OTA_TARGETS.includes(value)) return [value];
  throw new Error(`platforms must be both, android, android-play or ios, got ${value}`);
}

export const PLAY_PRODUCTION_FILE = 'tooling/release-mobile/play-store/production.json';

/** The app on Google Play's production track: `{ version, playRuntime, ... }`. */
export function playProduction() {
  return JSON.parse(readFileSync(path.join(REPO_ROOT, PLAY_PRODUCTION_FILE), 'utf8'));
}

/**
 * Why the Play app can't take an update for `runtime`, or null when it can.
 *
 * CDXC:Release 2026-12-25 WHY: a Play runtime with no update on the server yet is normal (every new
 * Play version starts that way, and the first one ever did), so "the server has a record" can't say
 * whether phones run it. The Play app's own build can: only the runtime recorded from the bundle on
 * the production track counts, never any other. A recorded direct-download runtime (production.json
 * held that until 2026-12-25) fails here too, because the two hashes always differ.
 */
export function playRefusal(runtime, production) {
  if (typeof production?.playRuntime !== 'string' || !/^[0-9a-f]{16}$/.test(production.playRuntime)) {
    return `${PLAY_PRODUCTION_FILE} names no playRuntime`;
  }
  if (runtime === production.playRuntime) return null;
  return (
    `the app on Google Play (${production.version}) runs runtime ${production.playRuntime}, this checkout's is ${runtime}. ` +
    `Send a new Play version first, or record it in ${PLAY_PRODUCTION_FILE} when it is already there`
  );
}

/**
 * The record a phone on `runtime` is served, read from an Expo Updates v1 manifest response.
 * @returns {{ kind: 'none' } | { kind: 'rollBackToEmbedded' } |
 *   { kind: 'update', id: string, createdAt: string, version: string | null, gitSha: string | null }}
 */
export function parseManifestResponse(status, contentType, text) {
  if (status === 204 || status === 404) return { kind: 'none' };
  if (status !== 200) throw new Error(`the update server answered ${status}: ${text.slice(0, 200)}`);
  const boundary = /boundary=("?)([^";]+)\1/i.exec(contentType ?? '')?.[2];
  if (!boundary) throw new Error(`the update server sent ${contentType}, not a multipart manifest`);
  for (const part of text.split(`--${boundary}`)) {
    const split = part.indexOf('\r\n\r\n');
    if (split === -1) continue;
    const headers = part.slice(0, split).toLowerCase();
    const body = part.slice(split + 4).replace(/\r\n$/, '');
    if (headers.includes('name="directive"')) return { kind: 'rollBackToEmbedded' };
    if (!headers.includes('name="manifest"')) continue;
    const manifest = JSON.parse(body);
    const version = manifest.extra?.ghostex?.version ?? manifest.extra?.expoClient?.version ?? null;
    return {
      kind: 'update',
      id: manifest.id,
      createdAt: manifest.createdAt,
      version: typeof version === 'string' ? version : null,
      gitSha: typeof manifest.extra?.ghostex?.gitSha === 'string' ? manifest.extra.ghostex.gitSha : null,
    };
  }
  throw new Error('the update server sent a multipart response with neither a manifest nor a directive');
}

/** What the update server serves phones on `runtime` (the public route phones use; no token). */
export async function fetchServed({
  target,
  runtime,
  channel = DEFAULT_CHANNEL,
  server = otaServer(),
  fetchImpl = fetch,
}) {
  const response = await fetchImpl(`${server}/v1/manifest/${channel}`, {
    headers: {
      accept: 'multipart/mixed',
      'expo-protocol-version': '1',
      'expo-platform': targetPlatform(target),
      'expo-runtime-version': runtime,
    },
  });
  return parseManifestResponse(response.status, response.headers.get('content-type'), await response.text());
}

/**
 * Whether this checkout's JavaScript may go over the air, and as which version. The Play app has its
 * own rule (`playRefusal`): when it can't take the update the others still go out, with a warning,
 * and it is refused only when it was the only target asked for.
 * @param {{
 *   platforms: string[],
 *   runtimes: Record<string, string>,
 *   served: Record<string, ReturnType<typeof parseManifestResponse>>,
 *   latestRelease: string,
 *   production?: { version: string, playRuntime: string },
 * }} input
 */
export function planOtaRelease({ platforms: requested, runtimes, served, latestRelease, production }) {
  const refusals = [];
  const warnings = [];
  const playProblem = requested.includes(PLAY_TARGET) ? playRefusal(runtimes[PLAY_TARGET], production) : null;
  const skipPlay = playProblem !== null && requested.length > 1;
  const platforms = skipPlay ? requested.filter((target) => target !== PLAY_TARGET) : requested;
  if (skipPlay) warnings.push(`Google Play phones get NO update: ${playProblem}`);
  else if (playProblem !== null) refusals.push(`${PLAY_TARGET}: ${playProblem}`);
  if (!/^\d+\.\d+\.\d+$/.test(latestRelease ?? '')) {
    refusals.push(`the newest GitHub release is ${latestRelease || 'missing'}, not a MAJOR.MINOR.PATCH version`);
  }
  for (const platform of platforms) {
    const runtime = runtimes[platform];
    const record = served[platform];
    if (!runtime) {
      refusals.push(`${platform}: no runtime version was computed`);
    } else if (record === undefined || record.kind === 'none') {
      if (platform === PLAY_TARGET) continue; // playRefusal decided; its first update has no record.
      refusals.push(
        `${platform}: no installed app runs runtime ${runtime}. The phone's native side changed since the last app build ` +
          '(Kotlin, Swift, config plugins, native dependencies or the tailcat bridge), and an ' +
          'over-the-air update cannot carry native code. Ship it with a full release (bun run release:actions).'
      );
    } else if (record.kind === 'rollBackToEmbedded') {
      warnings.push(
        `${platform}: runtime ${runtime} is rolled back to the code inside the app; this update replaces the rollback`
      );
    } else if (record.version !== null && record.version !== latestRelease) {
      warnings.push(
        `${platform}: runtime ${runtime} last got ${record.version} over the air, while the newest release is ${latestRelease}; ` +
          `phones on it will show ${latestRelease}`
      );
    }
  }
  const bases = [
    ...new Set(
      platforms
        .map((platform) => served[platform])
        .map((record) => (record?.kind === 'update' ? record.gitSha : null))
        .filter(Boolean)
    ),
  ];
  return {
    ok: refusals.length === 0,
    version: latestRelease,
    platforms,
    runtimes: Object.fromEntries(platforms.map((platform) => [platform, runtimes[platform]])),
    /* The main-repo commit of the update phones run now; the change list starts there. */
    lastOtaGitSha: bases.length === 1 ? bases[0] : null,
    refusals,
    warnings,
  };
}

/** The export must be exactly what the check approved: same platforms, runtimes and version. */
export function verifyExport(plan, exported) {
  const problems = [];
  const names = Object.keys(exported).sort();
  if (names.join(',') !== [...plan.platforms].sort().join(',')) {
    problems.push(`the export holds ${names.join(', ') || 'nothing'}, the check approved ${plan.platforms.join(', ')}`);
  }
  for (const [platform, info] of Object.entries(exported)) {
    if (info.platform !== targetPlatform(platform)) problems.push(`${platform}/ota.json is for ${info.platform}`);
    if (info.runtimeVersion !== plan.runtimes[platform]) {
      problems.push(
        `${platform}: exported runtime ${info.runtimeVersion}, the check approved ${plan.runtimes[platform]}`
      );
    }
    if (info.version !== plan.version)
      problems.push(`${platform}: exported version ${info.version}, expected ${plan.version}`);
    const expectedUrgency = plan.urgent === true ? 'urgent' : undefined;
    const exportedUrgency = info.urgency === 'urgent' ? 'urgent' : undefined;
    if (exportedUrgency !== expectedUrgency) {
      problems.push(
        `${platform}: exported urgency ${exportedUrgency ?? 'normal'}, expected ${expectedUrgency ?? 'normal'}`
      );
    }
  }
  return problems;
}

/**
 * Why an exported app config must not go to `target`'s phones, or null. The JavaScript reads
 * `extra.androidSelfUpdate` from the update it runs: `true` on the Google Play app would offer to
 * download and install an APK (Google removes apps for that), `false` on the direct download would
 * send its owner to Google Play.
 */
export function appConfigProblem(target, expoConfig) {
  if (targetPlatform(target) !== 'android') return null;
  const expected = target !== PLAY_TARGET;
  const actual = expoConfig?.extra?.androidSelfUpdate;
  return actual === expected ? null : `${target}: extra.androidSelfUpdate is ${actual}, it must be ${expected}`;
}

/**
 * The manifest `key` of one exported asset (not the launch bundle): the MD5 of its bytes, which is
 * the hash Metro registers the asset under in the JavaScript bundle and the name `expo export` gives
 * the file (`assets/<md5>`). Throws when the two disagree, so an export that names its files some
 * other way stops the publish instead of shipping assets the app cannot find.
 *
 * CDXC:Release 2026-11-02 WHY: issue #393. expo-asset finds an update's asset by
 * `ExpoUpdates.localAssets[<Metro md5>]`, and expo-updates fills that map with each manifest
 * asset's `key`. ota-publish.mjs used the SHA-256 as the key, so no OTA asset was ever found: a
 * page or picture byte-identical to the one inside the app fell back to the app's copy (the
 * embedded manifest keys by MD5), and a changed one resolved to an empty URI. On iOS expo-modules
 * turns "" into the app's working directory, `file:///`, so the chat core's WebView failed every
 * load with -1101 (NSURLErrorFileIsDirectory). Android's 10.42.1 APK and its OTA were built in one
 * job with the same page, so Android found the APK's copy and never showed it; the iOS app is built
 * on macOS, its page bytes differ, and every iPhone broke on the first OTA.
 *
 * CDXC:Release 2026-11-02 DECISION: the user wants iOS over-the-air updates back ("Is there really
 * no way to do ota for ios??"), so the fix ships without a new iOS build: this key, plus the app's
 * own fallback in apps/mobile/app/src/chat/rust/wasm-core/pageLoad.ts (pageFromUpdate).
 */
export function manifestAssetKey(bytes, exportedPath) {
  const md5 = createHash('md5').update(bytes).digest('hex');
  const name = path.basename(exportedPath);
  if (name !== md5) {
    throw new Error(
      `${exportedPath}: expo export named it ${name}, but its MD5 (the key the app looks it up by) is ${md5}`
    );
  }
  return md5;
}

/**
 * The asset keys in a signed update manifest that the app cannot look up (anything but a Metro MD5,
 * see {@link manifestAssetKey}). ota-publish.mjs refuses to republish such an update: 10.42.1 and
 * every update before it keyed assets by SHA-256, and serving one again breaks chat on iOS.
 */
export function unreachableAssetKeys(manifest) {
  return (manifest.assets ?? []).map((asset) => asset.key).filter((key) => !/^[0-9a-f]{32}$/.test(key ?? ''));
}

/**
 * Main-repo files the phone's update is built from: the chat agents list ota-export.sh generates
 * the phone's copy from, and every input of the chat core's WebAssembly page, the same list the
 * release workflows cache the page on (tooling/release-mobile/chat-core-page.sh). A path ending in
 * `/` is a folder.
 *
 * CDXC:Release 2026-10-28 WHY: the chat core travels in the update since the native core left the
 * app (apps/mobile/app/scripts/ota-runtime-version.js), so a change to it alone is a phone change;
 * without it here, release:ota refused a core-only change as "nothing changed in the phone app".
 */
export const BUNDLED_MAIN_INPUTS = [
  'packages/shared/session-chat-agents.ts',
  'packages/gx-chat-wasm/src/',
  'packages/gx-chat-wasm/page/',
  'packages/gx-chat-wasm/Cargo.toml',
  'packages/gx-chat-wasm/Cargo.lock',
  'packages/gx-chat-wasm/rust-toolchain.toml',
  'packages/gx-chat-json/',
  'packages/gx-chat-core/',
  'packages/gx-protocol/',
  'packages/gx-visual/',
  'tooling/xtask/src/mobile_chat_wasm.rs',
  'tooling/release-mobile/chat-core-page.sh',
];

/** The files of a changed-file list that the phone's update is built from (`BUNDLED_MAIN_INPUTS`). */
export function bundledMainChanges(changedFiles) {
  return changedFiles.filter((file) =>
    BUNDLED_MAIN_INPUTS.some((input) => (input.endsWith('/') ? file.startsWith(input) : file === input))
  );
}

/** Keeps the runtime-input files (from ota-runtime-version.js) out of a changed-file list. */
export function nativeChanges(changedFiles, runtimeInputFiles) {
  const inputs = new Set(runtimeInputFiles);
  return changedFiles.filter((file) => inputs.has(file));
}

export function git(args, { cwd = REPO_ROOT } = {}) {
  return execFileSync('git', args, { cwd, encoding: 'utf8', maxBuffer: 64 * 1024 * 1024 }).trim();
}

const require = createRequire(import.meta.url);

function runtimeModule() {
  return require(path.join(REPO_ROOT, MOBILE_APP, 'scripts/ota-runtime-version.js'));
}

/**
 * This checkout's runtime version per target, with the native choices each app is built with
 * (GHOSTEX_ANDROID_SELF_UPDATE is 0 for the Play app, in android.sh and in ota-export.sh).
 */
export function checkoutRuntimes(targets) {
  const { otaRuntimeVersion } = runtimeModule();
  return Object.fromEntries(
    targets.map((target) => [
      target,
      otaRuntimeVersion(targetPlatform(target), { androidSelfUpdate: target !== PLAY_TARGET }),
    ])
  );
}

/** Every git-tracked runtime input, as main-repo paths (`apps/mobile/app/...` for the app's). */
export function runtimeInputFiles(platforms) {
  const { otaRuntimeInputs } = runtimeModule();
  const files = new Set();
  for (const platform of new Set(platforms.map(targetPlatform))) {
    for (const group of otaRuntimeInputs(platform, { androidSelfUpdate: true }).groups) {
      for (const file of group.files) files.add(group.label === 'app' ? `${MOBILE_APP}/${file}` : file);
    }
  }
  return [...files];
}

/** The phone app submodule's commit recorded at `ref` in the main repo. */
export function mobileCommitAt(ref) {
  return git(['rev-parse', `${ref}:${MOBILE_APP}`]);
}

/**
 * What changed between main-repo commit `base` and HEAD, as main-repo paths: the main repo's files
 * plus the phone app's files inside its submodule range. Needs both commits locally.
 */
export function changesSince(base) {
  const mainFiles = git(['diff', '--name-only', base, 'HEAD']).split('\n').filter(Boolean);
  const from = mobileCommitAt(base);
  const to = mobileCommitAt('HEAD');
  const appRoot = path.join(REPO_ROOT, MOBILE_APP);
  const appFiles =
    from === to
      ? []
      : git(['diff', '--name-only', from, to], { cwd: appRoot })
          .split('\n')
          .filter(Boolean)
          .map((file) => `${MOBILE_APP}/${file}`);
  const commits =
    from === to
      ? []
      : git(['log', '--oneline', '--no-decorate', `${from}..${to}`], { cwd: appRoot })
          .split('\n')
          .filter(Boolean);
  return { from, to, commits, files: [...mainFiles.filter((file) => file !== MOBILE_APP), ...appFiles] };
}

/** The most lines an update's "What's new" carries, and the longest line. */
export const WHATS_NEW_MAX_LINES = 8;
export const WHATS_NEW_MAX_LENGTH = 120;

/** `text` without a parenthesis left open at its end (a cut inside "(…" drops the whole aside). */
function closeAsides(text) {
  let depth = 0;
  let openedAt = -1;
  for (let index = 0; index < text.length; index += 1) {
    if (text[index] === '(') {
      if (depth === 0) openedAt = index;
      depth += 1;
    } else if (text[index] === ')' && depth > 0) depth -= 1;
  }
  return depth > 0 && openedAt > 20 ? text.slice(0, openedAt).trimEnd() : text;
}

function shortenLine(text) {
  const whole = closeAsides(text);
  if (whole.length <= WHATS_NEW_MAX_LENGTH) return whole;
  const cut = whole.slice(0, WHATS_NEW_MAX_LENGTH - 1);
  const space = cut.lastIndexOf(' ');
  return `${closeAsides(space > 40 ? cut.slice(0, space) : cut).replace(/[\s,;:.(]+$/, '')}…`;
}

/** Commit types that change nothing a phone user sees; their commits stay out of "What's new". */
const INTERNAL_COMMIT_TYPES =
  /^(chore|docs|style|test|tests|ci|build|refactor|revert|release|bump|wip)(\([^)]*\))?!?:/i;

/** Subjects that are bookkeeping, not a change: merges, reverts, version bumps, fixups. */
function isBookkeeping(subject) {
  return (
    /^merge\b/i.test(subject) ||
    /^revert\b/i.test(subject) ||
    /^(fixup|squash|amend)!/i.test(subject) ||
    /^bump\b/i.test(subject) ||
    /^(release|version)\s+v?\d/i.test(subject) ||
    /^v?\d+\.\d+\.\d+\S*$/.test(subject) ||
    INTERNAL_COMMIT_TYPES.test(subject.replace(/^\[[^\]]*\]\s*/, ''))
  );
}

/** An issue or PR reference: `#127`, `GH-127`, `PR 127`, `maddada/ghostex-mobile#127`. */
const REF = String.raw`(?:[\w.-]+\/[\w.-]+)?#\d+|\bGH-\d+\b|\bPR\s*#?\d+\b`;
/** One of our question tags: Q5593. */
const QUESTION_TAG = String.raw`\bQ\d+\b`;
/** A run of tags or refs joined by "and", commas, "+", "/" or "&": `Q5593 and Q5594`, `#12, #13`. */
const TAG_RUN = new RegExp(
  String.raw`(?:${QUESTION_TAG}|${REF})(?:\s*(?:,|\+|&|\/|\band\b)\s*(?:${QUESTION_TAG}|${REF}))*`,
  'gi'
);
/** A bracketed or parenthesised aside that names a tag or ref anywhere in it: the whole aside is ours. */
const TAGGED_ASIDE = new RegExp(String.raw`\s*[(\[][^()\[\]]*(?:${QUESTION_TAG}|${REF})[^()\[\]]*[)\]]`, 'gi');

/**
 * A word only we would write: a backticked span, a snake_case name, a file name, a branch or path
 * (`feat/sign-in-code-box`, `src/updates`), or a CDXC tag.
 */
const CODE_WORD =
  /`[^`]*`|\b[A-Za-z0-9]+_[A-Za-z0-9_]+\b|\b[\w-]+\.(?:rs|ts|tsx|js|jsx|mjs|cjs|json|swift|kt|kts|java|md|ya?ml|sh|toml|html|css|plist|gradle)\b|\b(?:feat|fix|hotfix|chore|docs|refactor|release|perf|style|build|ci|test)\/[\w./-]+|\b[\w.-]+\/[\w.-]+\/[\w./-]*|\b[a-z0-9]+(?:-[a-z0-9]+)+\/[\w.-]+|\b[\w.-]+\/[a-z0-9]+(?:-[a-z0-9]+)+|\bCDXC:\w*/;

/**
 * One commit subject as a phone user would read it, or '' when nothing customer-facing is left.
 * Drops the `type(scope):` prefix, our question tags (`(Q5593)`, `Q5593:`, `[Q5593]`,
 * `Q5593 and Q5594`, and any aside that names one), issue and PR references, and everything after
 * the first `: ` or `; ` (the phone's subjects put the headline first and the details after). A
 * clause holding a code word (a snake_case name, a file, a branch) is cut off, and the subject is
 * dropped when its headline itself holds one. Then tidied: single spaces, no trailing punctuation
 * or dangling "and", upper-case first letter.
 */
export function customerLine(subject) {
  const leadingTags = new RegExp(String.raw`^\s*(?:${TAG_RUN.source})\s*[:\-.,]?\s*`, 'i');
  let text = subject.trim();
  // The prefixes come in any order: `[Q5593] fix(chat): ...`, `Q5593: feat: ...`.
  for (let previous = ''; previous !== text;) {
    previous = text;
    text = text
      .replace(/^\[[^\]]*\]\s*/, '')
      .replace(/^[a-z]+(\([^)]*\))?!?:\s*/i, '')
      .replace(leadingTags, '');
  }
  text = text
    .replace(TAGGED_ASIDE, '')
    // A bare tag takes the word that pointed at it along: "fixed for Q5593", "see #127".
    .replace(new RegExp(String.raw`(?:\s+(?:for|from|see|per|via|by|and)\b)?\s*(?:${TAG_RUN.source})`, 'gi'), '')
    .replace(/\(\s*\)|\[\s*\]/g, '');
  let headline = text.split(/:\s|;\s/)[0];
  const clauses = headline.split(/(?=,\s)/);
  const firstCode = clauses.findIndex((clause) => CODE_WORD.test(clause));
  if (firstCode === 0) return '';
  if (firstCode > 0) headline = clauses.slice(0, firstCode).join('');
  headline = headline
    .replace(/\s+/g, ' ')
    .replace(/\s+([,.;:!?)])/g, '$1')
    .replace(/([,;])(?=[A-Za-z])/g, '$1 ')
    .replace(/\(\s+/g, '(')
    .replace(/^[\s,;:.\-+&/]+/, '')
    .replace(/(?:\s*[,;:.\-+&/]|\s+(?:and|or))+$/i, '')
    .trim();
  if (headline.length === 0) return '';
  return headline.charAt(0).toUpperCase() + headline.slice(1);
}

/**
 * The short "What's new" an update carries (Settings > Updates on the phone shows it as a bulleted
 * list under "What's new"): one line per phone commit since the update phones run now, from
 * `git log --oneline` lines, each made customer-facing by `customerLine`. Merges, reverts, bumps,
 * chores and other internal commit types (docs, style, test, ci, build, refactor) are left out.
 *
 * CDXC:Updates 2026-11-12 WHY: the user could not tell which update the phone ran ("I can't see the
 * actual OTA update version here"); updates now say what they bring. Built by the dispatcher, which
 * has the phone's full history (the workflow checks the phone app out at depth 1).
 *
 * CDXC:Updates 2026-12-01 DECISION: no internal word reaches a phone user. An automatic line went
 * out as "The chat engine keeps its page file in the documents folder and copies it again when it
 * is gone (Q5593)" (ghostex-mobile#127) and had to be re-dispatched by hand, so question tags, issue
 * and PR references, commit types, branch names and code words are stripped here (user: "Yes", Q5594).
 */
export function whatsNewFromCommits(onelineCommits) {
  const lines = [];
  for (const entry of onelineCommits) {
    const subject = entry.replace(/^[0-9a-f]{6,40}\s+/, '').trim();
    if (isBookkeeping(subject)) continue;
    const cleaned = customerLine(subject);
    if (cleaned.length === 0) continue;
    const line = shortenLine(cleaned);
    if (!lines.includes(line)) lines.push(line);
  }
  if (lines.length <= WHATS_NEW_MAX_LINES) return lines;
  const rest = lines.length - (WHATS_NEW_MAX_LINES - 1);
  return [...lines.slice(0, WHATS_NEW_MAX_LINES - 1), `And ${rest} more changes`];
}

/**
 * The dispatcher's `--whats-new` value: a JSON array of lines (what the workflow input carries), or
 * plain text with one line per line ("Chats start again after the phone clears its cache").
 */
export function parseWhatsNewOption(text) {
  if (text === undefined || text === null || text.trim() === '') return [];
  if (text.trim().startsWith('[')) return parseWhatsNew(text);
  return parseWhatsNew(JSON.stringify(text.split('\n')));
}

/** A "What's new" list handed over as JSON (the workflow input, the export's environment); throws on anything else. */
export function parseWhatsNew(json) {
  if (json === undefined || json === null || json.trim() === '') return [];
  const value = JSON.parse(json);
  if (!Array.isArray(value) || !value.every((line) => typeof line === 'string')) {
    throw new Error("what's new must be a JSON array of strings");
  }
  return value
    .map((line) => shortenLine(line.trim()))
    .filter(Boolean)
    .slice(0, WHATS_NEW_MAX_LINES);
}
