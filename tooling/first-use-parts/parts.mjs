#!/usr/bin/env node
// The parts of Ghostex that download on first use, as the release sees them: what each is built
// from, its version, and whether a package leaves it out. The list itself, which the apps read
// too, is packages/first-use/parts.json.
//
// A part's version is `<contract>-<revision>-<12 hex of its build inputs>`, so a release whose
// inputs did not change finds the archives already published, builds nothing, and nobody downloads
// the part again after the update.
//
// Usage:
//   parts.mjs names <platform>                  the parts that platform has, one a line
//   parts.mjs artifacts <platform>              Actions artifact names that platform needs
//   parts.mjs version <part>                    its version
//   parts.mjs archive <part> <platform>         its archive's file name
//   parts.mjs left-out <part> <platform>        exit 0 when a package leaves the part out, 1 when it carries it
//   parts.mjs seal <platform> <components.json> records every left-out part (waits until it is published,
//                                               or seals from GHOSTEX_FIRST_USE_PARTS_LOCAL_DIR in build-only runs)
//   parts.mjs check <platform> <on-demand-resources.json> <part>=<path>...
//                                               fails unless each part is in the package at that path or sealed, never both
//   parts.mjs matrix [--all]                    the workflow's build jobs, as JSON (only what is not published yet)
//   parts.mjs contract <part>, parts.mjs platforms <part>
//
// CDXC:FirstUseParts 2026-12-26 WHY: a package leaves a part out only when
// GHOSTEX_FIRST_USE_PARTS_SEAL=1 (the release workflows set it) says its record will be sealed, so
// leaving out and sealing can't disagree: any other build carries every part where it always was,
// and the apps look there first. A build-only run also sets GHOSTEX_FIRST_USE_PARTS_OPTIONAL=1 and
// carries the parts nobody has published yet.
import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { copyFileSync, existsSync, mkdirSync, readdirSync, readFileSync, statSync, writeFileSync } from 'node:fs';
import { dirname, join, posix, relative } from 'node:path';
import { fileURLToPath } from 'node:url';

import { componentsGithubRepo } from '../release-gpui/components-repo.mjs';

const here = dirname(fileURLToPath(import.meta.url));
const root = join(here, '..', '..');

/**
 * What decides a part's contents. `contract` is where the code writes the number `parts.json` repeats. `revision` is for what the inputs can't show, such as a new x264
 * on the build computers or a new signing profile: raise it to build and publish the part again.
 */
const BUILD = {
  'screen-helper': {
    revision: 1,
    inputs: [
      'apps/screen-helper',
      'tooling/build-screen-helper.sh',
      'tooling/build-screen-helper.ps1',
      'tooling/first-use-parts/recipes/screen-helper.sh',
    ],
  },
  'video-converter': {
    revision: 1,
    inputs: ['packages/video-convert', 'tooling/first-use-parts/recipes/video-converter.sh'],
  },
  'code-grammars-common': {
    revision: 1,
    inputs: [
      'tooling/code-grammars-common',
      'tooling/code-grammars/src/check.rs',
      'tooling/first-use-parts/recipes/code-grammars-common.sh',
    ],
    // Both packs share one table layout, and the desktop reads them with one loader.
    contract: ['tooling/code-grammars-common/src/lib.rs', /pub const GRAMMAR_PACK_ABI: u32 = (\d+);/],
  },
  'diagrams-maths': {
    revision: 1,
    inputs: ['tooling/diagrams-maths', 'tooling/first-use-parts/recipes/diagrams-maths.sh'],
    contract: ['tooling/diagrams-maths/src/lib.rs', /pub const DRAWINGS_ABI: u32 = (\d+);/],
  },
  'prompt-editor': {
    revision: 1,
    inputs: [
      'apps/editor/desktop',
      'apps/editor/macos',
      'apps/editor/scripts',
      'apps/editor/web/index.html',
      'packages/editor-client/src',
      'tooling/first-use-parts/recipes/prompt-editor.sh',
    ],
    bundle: 'apps/editor/web/editor.ts',
    contract: ['apps/desktop/src/app/consts.rs', /const GHOSTEX_EDITOR_PROTOCOL_VERSION: u\w+ = (\d+);/],
  },
  sounds: {
    revision: 1,
    inputs: ['media/sounds', 'tooling/first-use-parts/recipes/sounds.sh', 'tooling/first-use-parts/sounds.mjs'],
  },
};

const RUNNERS = {
  'darwin-arm64': 'macos-15',
  // The desktop's own Linux runners (glibc 2.35).
  'linux-x64': 'ubuntu-22.04',
  'linux-arm64': 'ubuntu-22.04-arm',
  'windows-x64': 'windows-2025',
  'windows-arm64': 'windows-11-arm',
  any: 'ubuntu-24.04',
};

const parts = JSON.parse(readFileSync(join(root, 'packages/first-use/parts.json'), 'utf8')).parts;

function find(name) {
  const part = parts.find((candidate) => candidate.name === name);
  if (!part) throw new Error(`${name} is not in packages/first-use/parts.json`);
  if (!BUILD[name]) throw new Error(`${name} has no build inputs in tooling/first-use-parts/parts.mjs`);
  return part;
}

/** The platform folder a part is published under on `platform`, or null where it has none. */
function platformOf(part, platform) {
  if (part.holds.any) return 'any';
  return part.holds[platform.split('-')[0]] ? platform : null;
}

export function namesFor(platform) {
  return parts.filter((part) => platformOf(part, platform)).map((part) => part.name);
}

export function artifactsFor(platform) {
  return namesFor(platform).map((name) => `first-use-part-${name}-${platformOf(find(name), platform)}`);
}

/** What a build leaves in the source folders (`.build` is Swift's): with it, a part would have another name after it was built than before. */
const NOT_INPUTS = new Set(['target', 'node_modules', '.build', '.swiftpm', '.DS_Store']);

function files(path) {
  const full = join(root, path);
  if (!statSync(full).isDirectory()) return [path];
  return readdirSync(full)
    .filter((name) => !NOT_INPUTS.has(name))
    .sort()
    .flatMap((name) => files(join(path, name)));
}

/**
 * What a web bundle is made of: the files `entry` imports, followed through the repository, and the
 * lockfile's line for each npm package they name. Whole folders would give the part a new version
 * in almost every release, and everyone who has it a download that changes nothing.
 */
function bundleInputs(entry) {
  const lock = readFileSync(join(root, 'bun.lock'), 'utf8').split(/\r?\n/);
  const found = new Set();
  const packages = new Set();
  const follow = (path) => {
    if (found.has(path)) return;
    found.add(path);
    if (!/\.(tsx?|mjs|js|css)$/.test(path)) return;
    for (const [, name] of readFileSync(join(root, path), 'utf8').matchAll(
      /(?:from|import)\s*\(?\s*['"]([^'"\n]+)['"]/g
    )) {
      // With / on Windows too: its `join` writes \, and a file that is also imported as "@/…" counted
      // twice there, so Windows named another version than Linux and macOS.
      const local = name.startsWith('@/')
        ? name.slice(2)
        : name.startsWith('.')
          ? posix.join(posix.dirname(path), name)
          : null;
      if (local === null) {
        packages.add(
          name
            .split('/')
            .slice(0, name.startsWith('@') ? 2 : 1)
            .join('/')
        );
        continue;
      }
      const file = ['', '.ts', '.tsx', '.mjs', '.js', '.css', '/index.ts', '/index.tsx']
        .map((end) => local + end)
        .find((candidate) => existsSync(join(root, candidate)) && statSync(join(root, candidate)).isFile());
      if (!file) throw new Error(`${path} imports ${name}, which is not a file here`);
      follow(file);
    }
  };
  follow(entry);
  const pinned = [...packages].sort().flatMap((name) => lock.filter((line) => line.startsWith(`    "${name}": ["`)));
  return { files: [...found].sort(), pinned };
}

/** CRLF read as LF: Windows checkouts of a file without .gitattributes would name another version. */
function withLfLineEndings(bytes) {
  return Buffer.from(bytes.toString('latin1').replaceAll('\r\n', '\n'), 'latin1');
}

export function versionOf(name) {
  const part = find(name);
  const { inputs, revision, bundle, contract } = BUILD[name];
  if (contract) {
    const [file, pattern] = contract;
    const written = pattern.exec(readFileSync(join(root, file), 'utf8'))?.[1];
    if (written !== part.contract) {
      throw new Error(`${name}: ${file} says ${written}, packages/first-use/parts.json says ${part.contract}`);
    }
  }
  const { files: bundled, pinned } = bundle ? bundleInputs(bundle) : { files: [], pinned: [] };
  const hash = createHash('sha256');
  for (const file of [...inputs.flatMap(files), ...bundled]) {
    hash.update(`${relative(root, join(root, file)).split('\\').join('/')}\0`);
    hash.update(withLfLineEndings(readFileSync(join(root, file))));
    hash.update('\0');
  }
  for (const line of pinned) hash.update(`${line}\0`);
  return `${part.contract}-${revision}-${hash.digest('hex').slice(0, 12)}`;
}

export function archiveName(name, platform) {
  const published = platformOf(find(name), platform);
  if (!published) throw new Error(`${name} has no ${platform} archive`);
  return `${name}-${versionOf(name)}-${published}.tar.xz`;
}

function gh(args) {
  return spawnSync('gh', args, { encoding: 'utf8' });
}

/** The assets already published for a part's current version. */
function publishedAssets(name) {
  const answer = gh([
    'api',
    `repos/${componentsGithubRepo()}/releases/tags/${name}-${versionOf(name)}`,
    '--jq',
    '.assets[].name',
  ]);
  return answer.status === 0 ? answer.stdout.split('\n').filter(Boolean) : [];
}

const isPublished = (name, platform) => publishedAssets(name).includes(`${archiveName(name, platform)}.sha256`);

/** Whether a package for `platform` leaves `name` out (it is sealed and downloads on first use). */
export function leftOut(name, platform) {
  if (process.env.GHOSTEX_FIRST_USE_PARTS_SEAL !== '1' || !platformOf(find(name), platform)) return false;
  if (process.env.GHOSTEX_FIRST_USE_PARTS_LOCAL_DIR?.trim()) return true;
  if (process.env.GHOSTEX_FIRST_USE_PARTS_OPTIONAL !== '1') return true;
  // Asked once per build: the steps that stage and the one that seals must agree.
  const answer = join(root, 'build/first-use-parts', `left-out-${archiveName(name, platform)}.json`);
  if (!existsSync(answer)) {
    mkdirSync(dirname(answer), { recursive: true });
    writeFileSync(answer, JSON.stringify(isPublished(name, platform)));
  }
  return JSON.parse(readFileSync(answer, 'utf8'));
}

async function seal(platform, manifest) {
  const localDir = process.env.GHOSTEX_FIRST_USE_PARTS_LOCAL_DIR?.trim() || '';
  const deadline = Date.now() + Number(process.env.GHOSTEX_FIRST_USE_PARTS_WAIT_SECONDS ?? 2700) * 1000;
  for (const name of namesFor(platform).filter((part) => leftOut(part, platform))) {
    const published = platformOf(find(name), platform);
    const assetDir = join(root, 'build/on-demand-components', `${name}-${published}`);
    const publishArgs = [join(root, 'tooling/release-gpui/publish-component.mjs')];
    if (localDir) {
      const archive = archiveName(name, platform);
      const sidecar = `${archive}.sha256`;
      const sourceArchive = join(localDir, archive);
      const sourceSidecar = join(localDir, sidecar);
      if (!existsSync(sourceArchive) || !existsSync(sourceSidecar)) {
        throw new Error(
          `Missing local first-use part archive or checksum in ${localDir}: expected ${archive} and ${sidecar}`
        );
      }
      mkdirSync(assetDir, { recursive: true });
      copyFileSync(sourceArchive, join(assetDir, archive));
      copyFileSync(sourceSidecar, join(assetDir, sidecar));
    } else {
      while (!isPublished(name, platform)) {
        if (Date.now() >= deadline) {
          throw new Error(
            `${archiveName(name, platform)} was not published in time (release-gpui-first-use-parts.yml)`
          );
        }
        await new Promise((resolve) => setTimeout(resolve, 20_000));
      }
      publishArgs.push('--reuse-published');
    }
    publishArgs.push(
      '--metadata-only',
      '--require-sha256-sidecars',
      '--component',
      name,
      '--version',
      versionOf(name),
      '--platform',
      published,
      '--extension',
      'tar.xz',
      '--asset-dir',
      assetDir,
      '--output',
      manifest
    );
    const recorded = spawnSync(process.execPath, publishArgs, { stdio: 'inherit' });
    if (recorded.status !== 0) throw new Error(`Could not record ${name} for ${platform}`);
    console.log(`Sealed ${name} ${versionOf(name)} for ${platform}${localDir ? ' (local build-only artifact)' : ''}.`);
  }
}

/**
 * The packages' one check: a part somebody can use is in the package or can be downloaded. Nothing
 * on a user's computer could tell them why it is missing otherwise (no Linux package through 13.6.0
 * could share its screen, CDXC:RemoteScreen 2026-12-17, and no build noticed).
 */
function check(platform, manifestPath, carried) {
  const manifest = JSON.parse(readFileSync(manifestPath, 'utf8'));
  for (const entry of carried) {
    const [name, path] = [entry.slice(0, entry.indexOf('=')), entry.slice(entry.indexOf('=') + 1)];
    const component = manifest.components?.[name];
    const asset = component?.platforms?.[platformOf(find(name), platform)];
    const sealed =
      component?.componentVersion === versionOf(name) &&
      component.downloadTag === `${name}-${component.componentVersion}` &&
      /^[0-9a-f]{64}$/.test(asset?.sha256 ?? '');
    const bundled = existsSync(path);
    if (bundled === sealed) {
      throw new Error(
        bundled
          ? `${name} is both in the package (${path}) and sealed as a download`
          : `${name} is missing: it is neither at ${path} nor sealed in ${manifestPath}`
      );
    }
    console.log(`${name}: ${sealed ? `downloads on first use (${component.componentVersion})` : 'in the package'}`);
  }
}

export function matrix(all) {
  const raw = parts.flatMap((part) => {
    const done = all ? [] : publishedAssets(part.name);
    return Object.entries(RUNNERS)
      .filter(([platform]) => (platform === 'any') === Boolean(part.holds.any) && platformOf(part, platform))
      .filter(([platform]) => !done.includes(`${archiveName(part.name, platform)}.sha256`))
      .map(([platform, runner]) => ({ part: part.name, platform, runner, version: versionOf(part.name) }));
  });
  const windowsTotal = raw.filter((entry) => entry.platform.startsWith('windows-')).length;
  let windowsIndex = 0;
  const include = raw.map((entry) => {
    if (!entry.platform.startsWith('windows-')) return { ...entry, certumSlot: '' };
    const certumSlot = `${windowsIndex}/${windowsTotal}`;
    windowsIndex += 1;
    return { ...entry, certumSlot };
  });
  return { include };
}

/** Every platform a part is published for, for `publish-component.mjs --require-platforms`. */
const platformsOf = (name) =>
  Object.keys(RUNNERS).filter(
    (platform) => (platform === 'any') === Boolean(find(name).holds.any) && platformOf(find(name), platform)
  );

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) {
  const [command, first, second] = process.argv.slice(2);
  const print = (value) => process.stdout.write(`${value}\n`);
  if (command === 'names') print(namesFor(first).join('\n'));
  else if (command === 'artifacts') print(artifactsFor(first).join(','));
  else if (command === 'version') print(versionOf(first));
  else if (command === 'archive') print(archiveName(first, second));
  else if (command === 'contract') print(find(first).contract);
  else if (command === 'platforms') print(platformsOf(first).join(','));
  else if (command === 'left-out') process.exit(leftOut(first, second) ? 0 : 1);
  else if (command === 'seal') await seal(first, second);
  else if (command === 'check') check(first, second, process.argv.slice(5));
  else if (command === 'matrix') print(JSON.stringify(matrix(process.argv.includes('--all'))));
  else throw new Error(`Unknown command: ${command ?? '(none)'}`);
}
