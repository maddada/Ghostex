#!/usr/bin/env node
/*
 * CDXC:Release 2026-12-26 WHY:
 * Release size guard (ceiling per download + 2 MB growth limit over the
 * previous stable release unless a written reason is recorded). Replaces the
 * stale 300 MiB macOS-only DMG check in common.sh so size regressions fail
 * loudly in the producing job (ceilings) and before tag/upload (growth).
 */

import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { existsSync, readFileSync, statSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

export const DEFAULT_BUDGETS_PATH = path.join(path.dirname(fileURLToPath(import.meta.url)), 'size-budgets.json');
export const MIN_GROWTH_REASON_LENGTH = 10;
const MB = 1_000_000;
// Shaders, lookup tables and pieces the Inter faces share repeat too, up to 70 KB (measured in 15.1.0).
const REPEATED_BLOCK_MIN_BYTES = 100_000;

export function formatMB(bytes) {
  return `${(bytes / MB).toFixed(2)} MB`;
}

export function formatSignedMB(bytes) {
  const sign = bytes >= 0 ? '+' : '-';
  return `${sign}${(Math.abs(bytes) / MB).toFixed(2)} MB`;
}

/*
 * Map a versioned release asset filename onto its stable budget key so
 * v14.3.0 can be compared with v14.2.0. Returns null for small metadata and
 * update-feed files that are not customer download binaries.
 */
export function canonicalDownloadKey(assetName) {
  const name = path.basename(String(assetName ?? ''));
  if (!name) return null;
  if (/^ghostex-\d+\.\d+\.\d+-arm64\.dmg$/u.test(name)) return 'macos-arm64.dmg';
  if (/^ghostex-\d+\.\d+\.\d+-arm64-installer\.dmg$/u.test(name)) return 'macos-arm64-installer.dmg';
  let match = /^ghostex-\d+\.\d+\.\d+-windows-(x64|arm64)\.exe$/u.exec(name);
  if (match) return `windows-${match[1]}.exe`;
  match = /^Ghostex-\d+\.\d+\.\d+-win-(x64|arm64)-stable-(full|delta)\.nupkg$/u.exec(name);
  if (match) return `windows-${match[1]}-${match[2]}.nupkg`;
  if (/^ghostex_\d+\.\d+\.\d+_amd64\.deb$/u.test(name)) return 'linux-deb-x64';
  if (/^ghostex_\d+\.\d+\.\d+_arm64\.deb$/u.test(name)) return 'linux-deb-arm64';
  if (/^ghostex-\d+\.\d+\.\d+-1\.x86_64\.rpm$/u.test(name)) return 'linux-rpm-x64';
  if (/^ghostex-\d+\.\d+\.\d+-1\.aarch64\.rpm$/u.test(name)) return 'linux-rpm-arm64';
  match = /^ghostex-\d+\.\d+\.\d+-linux-(x64|arm64)\.tar\.zst$/u.exec(name);
  if (match) return `linux-tar-${match[1]}`;
  match = /^ghostex-\d+\.\d+\.\d+-linux-(x64|arm64)\.AppImage$/u.exec(name);
  if (match) return `linux-appimage-${match[1]}`;
  match = /^gxserver-linux-(x64|arm64)\.tar\.(gz|xz)$/u.exec(name);
  if (match) return `gxserver-linux-${match[1]}.tar.${match[2]}`;
  match = /^gxserver-wsl-windows-(x64|arm64)\.zip$/u.exec(name);
  if (match) return `gxserver-wsl-windows-${match[1]}.zip`;
  if (name === 'ghostex-android.apk') return 'android.apk';
  if (name === 'ghostex-android-play.aab') return 'android-play.aab';
  return null;
}

export function validateSizeBudgets(raw) {
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) {
    throw new Error('Invalid size-budgets.json: root must be an object');
  }
  if (raw.schemaVersion !== 1) {
    throw new Error(`Invalid size-budgets.json: schemaVersion must be 1, got ${raw.schemaVersion}`);
  }
  if (!Number.isSafeInteger(raw.maxGrowthBytes) || raw.maxGrowthBytes <= 0) {
    throw new Error(`Invalid size-budgets.json: maxGrowthBytes must be a positive integer`);
  }
  if (!raw.ceilings || typeof raw.ceilings !== 'object' || Array.isArray(raw.ceilings)) {
    throw new Error('Invalid size-budgets.json: ceilings must be an object');
  }
  for (const [key, entry] of Object.entries(raw.ceilings)) {
    if (!entry || typeof entry !== 'object' || Array.isArray(entry)) {
      throw new Error(`Invalid size-budgets.json: ceilings.${key} must be an object`);
    }
    if (!Number.isSafeInteger(entry.maxBytes) || entry.maxBytes <= 0) {
      throw new Error(`Invalid size-budgets.json: ceilings.${key}.maxBytes must be a positive integer`);
    }
    if (entry.checkGrowth !== undefined && typeof entry.checkGrowth !== 'boolean') {
      throw new Error(`Invalid size-budgets.json: ceilings.${key}.checkGrowth must be a boolean`);
    }
  }
  if (raw.growthOverrides !== undefined) {
    if (!raw.growthOverrides || typeof raw.growthOverrides !== 'object' || Array.isArray(raw.growthOverrides)) {
      throw new Error('Invalid size-budgets.json: growthOverrides must be an object');
    }
    for (const [version, perKey] of Object.entries(raw.growthOverrides)) {
      if (!/^\d+\.\d+\.\d+$/u.test(version)) {
        throw new Error(
          `Invalid size-budgets.json: growthOverrides key ${JSON.stringify(version)} must be MAJOR.MINOR.PATCH`
        );
      }
      if (!perKey || typeof perKey !== 'object' || Array.isArray(perKey)) {
        throw new Error(`Invalid size-budgets.json: growthOverrides.${version} must be an object`);
      }
      for (const [key, reason] of Object.entries(perKey)) {
        if (typeof reason !== 'string' || reason.trim().length < MIN_GROWTH_REASON_LENGTH) {
          throw new Error(
            `Invalid size-budgets.json: growthOverrides.${version}.${key} must be a written reason of at least ${MIN_GROWTH_REASON_LENGTH} characters`
          );
        }
      }
    }
  }
  return raw;
}

export function loadSizeBudgets(budgetPath = DEFAULT_BUDGETS_PATH) {
  return validateSizeBudgets(JSON.parse(readFileSync(budgetPath, 'utf8')));
}

export function resolveGrowthOverride({ budgets, envReason = '', key, version }) {
  const versionOverrides = version ? budgets.growthOverrides?.[version] : null;
  const candidate =
    versionOverrides?.[key] ?? versionOverrides?.['*'] ?? (typeof envReason === 'string' ? envReason : '');
  const trimmed = String(candidate ?? '').trim();
  return trimmed.length >= MIN_GROWTH_REASON_LENGTH ? trimmed : null;
}

export function indexPreviousAssetsByKey(previousAssets = []) {
  const map = new Map();
  for (const asset of previousAssets ?? []) {
    const key = canonicalDownloadKey(asset?.name);
    if (!key) continue;
    const size = Number(asset?.size);
    if (!Number.isFinite(size) || size < 0) continue;
    map.set(key, { name: asset.name, size });
  }
  return map;
}

export function evaluateArtifactSize({
  budgets = loadSizeBudgets(),
  envReason = '',
  name,
  previousByKey = new Map(),
  size,
  version = null,
}) {
  const key = canonicalDownloadKey(name);
  if (!key) {
    return {
      ceilingBytes: null,
      growthBytes: null,
      key: null,
      name,
      overrideReason: null,
      previousSize: null,
      size,
      skipped: true,
      violations: [],
    };
  }
  const budget = budgets.ceilings[key];
  if (!budget) {
    return {
      ceilingBytes: null,
      growthBytes: null,
      key,
      name,
      overrideReason: null,
      previousSize: null,
      size,
      skipped: false,
      violations: [`${name} (${key}) has no entry in tooling/release-gpui/size-budgets.json`],
    };
  }

  const violations = [];
  if (size > budget.maxBytes) {
    violations.push(
      `${name} is ${formatMB(size)}, exceeding its ${formatMB(budget.maxBytes)} ceiling (+${formatMB(size - budget.maxBytes)})`
    );
  }

  const checkGrowth = budget.checkGrowth !== false;
  const previous = previousByKey.get(key) ?? null;
  const previousSize = previous ? previous.size : null;
  const growthBytes = previousSize === null ? null : size - previousSize;
  let overrideReason = null;

  if (checkGrowth && growthBytes !== null && growthBytes > budgets.maxGrowthBytes) {
    overrideReason = resolveGrowthOverride({ budgets, envReason, key, version });
    if (!overrideReason) {
      violations.push(
        `${name} grew by ${formatSignedMB(growthBytes)} (${formatMB(previousSize)} -> ${formatMB(size)}), ` +
          `exceeding the ${formatMB(budgets.maxGrowthBytes)} per-release growth limit without a written reason. ` +
          `Shrink it, or add a written reason under growthOverrides.${version ?? '<version>'}.${JSON.stringify(key)} ` +
          `in tooling/release-gpui/size-budgets.json (or pass GHOSTEX_RELEASE_SIZE_GROWTH_REASON).`
      );
    }
  }

  return {
    ceilingBytes: budget.maxBytes,
    checkGrowth,
    growthBytes,
    key,
    name,
    overrideReason,
    previousSize,
    size,
    skipped: false,
    violations,
  };
}

export function renderSizeGuardReport({ checked, maxGrowthBytes, previousTag, violations }) {
  const lines = [
    `## Release size guard${previousTag ? ` (vs ${previousTag}, growth limit ${formatMB(maxGrowthBytes)})` : ''}`,
    '',
    '| Artifact | Size | Ceiling | vs previous | Status |',
    '|---|---:|---:|---:|---|',
  ];
  for (const item of checked) {
    const ceiling = item.ceilingBytes === null ? '—' : formatMB(item.ceilingBytes);
    const delta =
      item.growthBytes === null
        ? item.checkGrowth === false
          ? 'n/a (delta)'
          : 'new'
        : formatSignedMB(item.growthBytes);
    let status = 'OK';
    if (item.violations.length > 0) status = 'FAIL';
    else if (item.overrideReason) status = `OK (reason: ${item.overrideReason})`;
    lines.push(`| \`${item.name}\` | ${formatMB(item.size)} | ${ceiling} | ${delta} | ${status} |`);
  }
  if (violations.length > 0) {
    lines.push('', 'Violations:');
    for (const violation of violations) lines.push(`- ${violation}`);
  }
  return lines.join('\n');
}

export function evaluateReleaseSizes({
  artifacts,
  budgets = loadSizeBudgets(),
  envReason = '',
  previousAssets = [],
  previousTag = null,
  version = null,
}) {
  const previousByKey = indexPreviousAssetsByKey(previousAssets);
  const checked = [];
  const skipped = [];
  const violations = [];
  for (const artifact of artifacts ?? []) {
    const result = evaluateArtifactSize({
      budgets,
      envReason,
      name: artifact.name,
      previousByKey,
      size: Number(artifact.size),
      version,
    });
    if (result.skipped) {
      skipped.push(result);
    } else {
      checked.push(result);
      violations.push(...result.violations);
    }
  }
  const report = renderSizeGuardReport({
    checked,
    maxGrowthBytes: budgets.maxGrowthBytes,
    previousTag,
    violations,
  });
  return { checked, ok: violations.length === 0, previousTag, report, skipped, violations };
}

export function fetchPreviousStableReleaseAssets({
  currentVersion,
  gh = (args) => spawnSync('gh', args, { encoding: 'utf8', maxBuffer: 16 * 1024 * 1024 }),
  repo = 'maddada/Ghostex',
}) {
  const result = gh(['api', `repos/${repo}/releases?per_page=10`]);
  if (result.error || result.status !== 0) {
    return null;
  }
  const releases = JSON.parse(result.stdout || '[]');
  const currentTag = currentVersion ? `v${currentVersion}` : null;
  const previous = releases.find(
    (release) => !release.draft && !release.prerelease && release.tag_name && release.tag_name !== currentTag
  );
  if (!previous) return null;
  return {
    assets: (previous.assets ?? []).map((asset) => ({ name: asset.name, size: Number(asset.size) })),
    tag: previous.tag_name,
  };
}

// One fixed random number per byte value, for the rolling sum below.
const GEAR = Uint32Array.from({ length: 256 }, (_, value) =>
  createHash('sha256').update(String(value)).digest().readUInt32LE(0)
);

/*
 * CDXC:Build 2026-12-31 WHY:
 * Finds data that sits in a program more than once. A Rust `const` with include_bytes!/include_str!
 * is copied into every compile unit that uses it, and the compiler picks the units: 15.1.0 had three
 * sets of the Inter fonts on Linux and two on the Mac and Windows (2.5 MB each), a Mac trial build of
 * the same night three. A `static` sits there once.
 * Two copies start at any address, so the program is cut where its own bytes say so (a rolling sum
 * over the last 32). When a piece was there before, the two copies are followed to their ends. One
 * pass, a second or two for a whole app.
 */
export function findRepeatedBlocks(bytes) {
  const pieceOffsets = new Map();
  const blocks = [];
  let searched = 0; // nothing before this address can start another block
  let sum = 0;
  let start = 0;
  for (let at = 0; at < bytes.length; at += 1) {
    sum = ((sum << 1) + GEAR[bytes[at]]) | 0;
    if ((sum >>> 21 !== 0 || at - start < 255) && at !== bytes.length - 1) continue;
    const digest = createHash('sha1')
      .update(bytes.subarray(start, at + 1))
      .digest('latin1');
    let firstOffset = pieceOffsets.get(digest);
    if (firstOffset === undefined) {
      pieceOffsets.set(digest, start);
    } else {
      let offset = start;
      let size = at + 1 - start;
      // Neither loop lets the two copies run into each other, which a steady pattern would.
      while (
        offset > searched &&
        offset > firstOffset + size &&
        firstOffset > 0 &&
        bytes[offset - 1] === bytes[firstOffset - 1]
      ) {
        offset -= 1;
        firstOffset -= 1;
        size += 1;
      }
      while (
        offset + size < bytes.length &&
        firstOffset + size < offset &&
        bytes[offset + size] === bytes[firstOffset + size]
      ) {
        size += 1;
      }
      if (size >= REPEATED_BLOCK_MIN_BYTES) {
        // Padding is no block.
        if (new Set(bytes.subarray(offset, offset + size)).size >= 16) blocks.push({ firstOffset, offset, size });
        searched = offset + size;
        at = Math.max(at, searched - 1);
      }
    }
    start = at + 1;
  }
  return blocks;
}

export function renderRepeatedBlocks({ blocks, bytes, name }) {
  if (blocks.length === 0)
    return `Repeated data OK: no block over ${formatMB(REPEATED_BLOCK_MIN_BYTES)} sits in ${name} twice`;
  const lines = blocks.map(({ firstOffset, offset, size }) => {
    const head = Buffer.from(bytes.subarray(offset, offset + 60)).toString('latin1');
    return `  ${formatMB(size)} at 0x${offset.toString(16)}, first at 0x${firstOffset.toString(16)}: ${head.replace(/[^\x20-\x7e]+/gu, '.')}`;
  });
  const total = formatMB(blocks.reduce((sum, block) => sum + block.size, 0));
  return [
    `Repeated data in ${name}:`,
    ...lines,
    `::warning title=Repeated data in ${name}::${total} sit in this program more than once (listed in the log above). ` +
      'An embedded file repeats when it is a `const`: make its include_bytes!/include_str! a `static`.',
  ].join('\n');
}

function parseCliArgs(argv) {
  const [command, target, ...rest] = argv;
  const options = { budgetsPath: DEFAULT_BUDGETS_PATH, previousAssetsPath: null, version: null };
  for (let i = 0; i < rest.length; i += 1) {
    const arg = rest[i];
    if (arg === '--budgets') {
      options.budgetsPath = rest[++i];
    } else if (arg === '--version') {
      options.version = rest[++i];
    } else if (arg === '--previous-assets') {
      options.previousAssetsPath = rest[++i];
    } else {
      throw new Error(`Unknown option: ${arg}`);
    }
  }
  return { command, options, target };
}

function main() {
  const { command, options, target } = parseCliArgs(process.argv.slice(2));
  const budgets = loadSizeBudgets(options.budgetsPath);
  const envReason = process.env.GHOSTEX_RELEASE_SIZE_GROWTH_REASON ?? '';

  if (command === 'check-file') {
    if (!target || !existsSync(target)) {
      throw new Error(`Release artifact file is missing: ${target ?? '<empty>'}`);
    }
    const size = statSync(target).size;
    const name = path.basename(target);
    const result = evaluateArtifactSize({ budgets, envReason, name, size, version: options.version });
    if (result.skipped) {
      console.log(`Release size budget skipped for non-download asset: ${name} (${formatMB(size)})`);
      return;
    }
    if (result.violations.length > 0) {
      throw new Error(result.violations.join('\n'));
    }
    console.log(`Release size budget OK: ${name} ${formatMB(size)} / ${formatMB(result.ceilingBytes)} ceiling`);
    return;
  }

  // Only ever a notice: how often a block sits in a program is up to the compiler, and packed it
  // costs a fraction of its size, so it is never worth stopping a release.
  if (command === 'check-repeats') {
    if (!target || !existsSync(target)) {
      throw new Error(`Program is missing: ${target ?? '<empty>'}`);
    }
    const bytes = readFileSync(target);
    console.log(renderRepeatedBlocks({ blocks: findRepeatedBlocks(bytes), bytes, name: path.basename(target) }));
    return;
  }

  if (command === 'check-manifest') {
    if (!target || !existsSync(target)) {
      throw new Error(`Release manifest is missing: ${target ?? '<empty>'}`);
    }
    const manifest = JSON.parse(readFileSync(target, 'utf8').replace(/^\uFEFF/u, ''));
    const previous = options.previousAssetsPath
      ? JSON.parse(readFileSync(options.previousAssetsPath, 'utf8'))
      : { assets: [], tag: null };
    const evaluated = evaluateReleaseSizes({
      artifacts: manifest.artifacts ?? [],
      budgets,
      envReason,
      previousAssets: previous.assets ?? [],
      previousTag: previous.tag ?? null,
      version: options.version ?? manifest.version ?? null,
    });
    console.log(evaluated.report);
    if (!evaluated.ok) {
      throw new Error(`Release size guard failed:\n- ${evaluated.violations.join('\n- ')}`);
    }
    return;
  }

  throw new Error(
    'Usage: size-guard.mjs check-file <path> [--budgets PATH] [--version X.Y.Z] | ' +
      'check-repeats <program> | ' +
      'check-manifest <manifest.json> [--budgets PATH] [--previous-assets JSON] [--version X.Y.Z]'
  );
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    main();
  } catch (error) {
    console.error(error instanceof Error ? error.message : String(error));
    process.exit(1);
  }
}
