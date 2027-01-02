import { spawnSync } from 'node:child_process';
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { afterEach, beforeEach, describe, expect, test } from 'vitest';
import { PLAN_SCHEMA_VERSION } from './plan.mjs';
import { PRODUCT_IDS } from './product-inputs.mjs';
import { missingDesktopAssets } from './publish-stage.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));
const version = '15.3.0';
const everyDesktopAsset = missingDesktopAssets({ assetNames: [], version });

/* A redispatch for Windows x64 alone. */
const plan = {
  algorithmRevision: 'test',
  expectedPlatforms: ['windows-x64'],
  products: Object.fromEntries(
    PRODUCT_IDS.map((id) => [
      id,
      { action: id === 'windows-x64' ? 'build' : 'skip', reason: 'test', requested: id === 'windows-x64' },
    ])
  ),
  schemaVersion: PLAN_SCHEMA_VERSION,
  version,
};

let root;
beforeEach(() => {
  root = mkdtempSync(path.join(tmpdir(), 'ghostex-publish-staged-'));
  mkdirSync(path.join(root, 'bin'));
});
afterEach(() => rmSync(root, { force: true, recursive: true }));

/* A program of this name that the script under test finds first. */
function standIn(name, body) {
  const file = path.join(root, 'bin', name);
  writeFileSync(file, `#!/usr/bin/env bash\n${body}\n`);
  chmodSync(file, 0o755);
}

function runWithStandIns(command, args, env = {}) {
  return spawnSync(command, args, {
    encoding: 'utf8',
    env: { ...process.env, ...env, PATH: `${path.join(root, 'bin')}${path.delimiter}${process.env.PATH}` },
  });
}

/* Publishes the Windows x64 stage onto a release that is already out with `assetNames`. */
function publishWindows({ assetNames, editFails = false, latest = '15.2.0', prerelease = false, publisher = 0 }) {
  const file = (name) => path.join(root, name);
  writeFileSync(
    file('release.json'),
    JSON.stringify({ assets: assetNames.map((name) => ({ name, state: 'uploaded' })) })
  );
  writeFileSync(file('latest.json'), JSON.stringify({ tag_name: `v${latest}` }));
  standIn('git', 'exit 0');
  standIn('sleep', 'exit 0');
  standIn('node', `exit ${publisher}`);
  standIn(
    'gh',
    `case "$*" in
  "release list"*) echo '[{"tagName":"v${version}","isDraft":false}]' ;;
  "api"*"/releases/tags/v${version}") cat "${file('release.json')}" ;;
  "api"*"/releases/latest") cat "${file('latest.json')}" ;;
  "release edit v${version}"*"--latest")
    echo marked >>"${file('marks')}"
    ${editFails ? 'echo "HTTP 502" >&2; exit 1' : `echo '{"tag_name":"v${version}"}' >"${file('latest.json')}"`} ;;
  *) echo "unexpected: gh $*" >&2; exit 9 ;;
esac`
  );
  const result = runWithStandIns(process.execPath, [path.join(here, 'publish-staged.mjs'), version, root], {
    GHOSTEX_RELEASE_PLAN: JSON.stringify(plan),
    GHOSTEX_RELEASE_PRERELEASE: prerelease ? '1' : '0',
    GHOSTEX_RELEASE_STAGE: 'windows-x64',
  });
  const marks = existsSync(file('marks')) ? readFileSync(file('marks'), 'utf8').trim().split('\n').length : 0;
  return { ...result, marks };
}

describe('marking a staged release as Latest', () => {
  test('counts every desktop platform, and not the phone', () => {
    expect(everyDesktopAsset).toEqual(
      expect.arrayContaining([
        `ghostex-${version}-arm64.dmg`,
        `ghostex_${version}_amd64.deb`,
        `ghostex-${version}-linux-arm64.AppImage`,
        'releases.win-x64-stable.json',
        'releases.win-arm64-stable.json',
      ])
    );
    expect(everyDesktopAsset).not.toContain('ghostex-android.apk');
    expect(missingDesktopAssets({ assetNames: everyDesktopAsset, version })).toEqual([]);
  });

  test('the stage that completes the desktop marks it', () => {
    const result = publishWindows({ assetNames: everyDesktopAsset });
    expect(result.stderr).toBe('');
    expect(result).toMatchObject({ marks: 1, status: 0 });
  });

  test('a platform that is still missing keeps the previous version Latest, also outside this plan', () => {
    const dmg = `ghostex-${version}-arm64.dmg`;
    const result = publishWindows({ assetNames: everyDesktopAsset.filter((name) => name !== dmg) });
    expect(result).toMatchObject({ marks: 0, status: 0 });
    expect(result.stdout).toContain(`still missing: ${dmg}`);
  });

  test('never takes the mark from a newer version, and never gives it to a prerelease', () => {
    expect(publishWindows({ assetNames: everyDesktopAsset, latest: '15.10.0' })).toMatchObject({ marks: 0, status: 0 });
    expect(publishWindows({ assetNames: everyDesktopAsset, prerelease: true })).toMatchObject({ marks: 0, status: 0 });
  });

  test('a failed upload marks nothing, and a mark that does not stick fails the stage', () => {
    expect(publishWindows({ assetNames: everyDesktopAsset, publisher: 3 })).toMatchObject({ marks: 0, status: 3 });
    const result = publishWindows({ assetNames: everyDesktopAsset, editFails: true });
    expect(result).toMatchObject({ marks: 5, status: 1 });
    expect(result.stderr).toContain(`Could not mark v${version} as Latest: HTTP 502`);
  });
});

describe('retry.sh', () => {
  test.each([
    [124, 3],
    [1, 1],
  ])('a silent exit %i is tried %i time(s)', (status, tries) => {
    const log = path.join(root, 'tries');
    standIn('sleep', 'exit 0');
    const result = runWithStandIns('bash', [
      path.join(here, 'retry.sh'),
      '3',
      '5',
      '--',
      'bash',
      '-c',
      `echo x >>"${log}"; exit ${status}`,
    ]);
    expect(result.status).toBe(status);
    expect(readFileSync(log, 'utf8').trim().split('\n')).toHaveLength(tries);
  });
});
