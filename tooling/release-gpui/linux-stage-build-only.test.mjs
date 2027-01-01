import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { afterEach, describe, expect, test } from 'vitest';

const repoRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');
const stageScript = readFileSync(path.join(repoRoot, 'tooling/release-gpui/linux-stage.sh'), 'utf8');
// The publishing moved out of linux-stage.sh into its own script (CDXC:Release 2026-11-14), which
// linux-stage.sh runs unless signatures are deferred and the release workflow runs as a step of its own.
const componentScript = readFileSync(path.join(repoRoot, 'tooling/release-gpui/linux-publish-components.sh'), 'utf8');
const publishScript = path.join(repoRoot, 'tooling/release-gpui/publish-component.mjs');

/*
 * CDXC:Release 2026-10-19 WHY: a build-only run publishes nothing, the
 * components repository included, so every publish-component call
 * linux-publish-components.sh makes (CEF, the Easy Connect helper and code-server) must take the same
 * metadata-only mode.
 */
const publishBlock = componentScript.slice(componentScript.indexOf('COMPONENT_PUBLISH_MODE=()'));

const temporaryRoots = [];
function temporaryRoot() {
  const root = mkdtempSync(path.join(tmpdir(), 'ghostex-linux-stage-test-'));
  temporaryRoots.push(root);
  return root;
}
afterEach(() => {
  for (const root of temporaryRoots.splice(0)) rmSync(root, { recursive: true, force: true });
});

/* Runs the publish block with `node` replaced by a recorder; returns each publish call's arguments. */
function recordedPublishCalls(buildOnly) {
  const root = temporaryRoot();
  const log = path.join(root, 'calls.log');
  const script = [
    /* No -u: macOS bash 3.2 calls an empty array unbound; the script itself runs on Linux CI (bash 5). */
    'set -eo pipefail',
    `node() { printf '%s\\n' "$*" >> "${log}"; }`,
    'REPO_ROOT=/repo',
    'CEF_COMPONENT_VERSION=1',
    'TAILCAT_COMPONENT_VERSION=3',
    'SEALED_CODE_SERVER_COMPONENT_VERSION=2',
    'CODE_SERVER_ARCHIVE=/archives/code-server.tar.gz',
    publishBlock,
  ].join('\n');
  const env = { ...process.env };
  delete env.GHOSTEX_RELEASE_BUILD_ONLY;
  if (buildOnly !== undefined) env.GHOSTEX_RELEASE_BUILD_ONLY = buildOnly;
  const result = spawnSync('bash', ['-c', script], { encoding: 'utf8', env });
  expect(result.stderr).toBe('');
  expect(result.status).toBe(0);
  return readFileSync(log, 'utf8').trim().split('\n');
}

describe('linux-publish-components.sh component publishing under a build-only run', () => {
  test('publishes every component metadata-only when GHOSTEX_RELEASE_BUILD_ONLY=1', () => {
    const calls = recordedPublishCalls('1');
    expect(calls).toHaveLength(3);
    expect(calls.map((call) => /--component (\S+)/.exec(call)?.[1])).toEqual(['cef', 'tailcat', 'code-server']);
    for (const call of calls) expect(call).toContain('--metadata-only');
  });

  test.each([undefined, '0'])(
    'publishes neither component metadata-only when GHOSTEX_RELEASE_BUILD_ONLY=%s',
    (value) => {
      const calls = recordedPublishCalls(value);
      expect(calls).toHaveLength(3);
      for (const call of calls) expect(call).not.toContain('--metadata-only');
    }
  );

  test('every publish-component call in the script goes through the shared mode', () => {
    const calls = componentScript.match(/publish-component\.mjs" \\\n[^\n]*\n/g) ?? [];
    expect(calls).toHaveLength(3);
    for (const call of calls) expect(call).toContain('"${COMPONENT_PUBLISH_MODE[@]}"');
    // linux-stage.sh itself publishes nothing; it runs the component script unless signatures are deferred.
    expect(stageScript).not.toMatch(/node "\$REPO_ROOT\/tooling\/release-gpui\/publish-component\.mjs"/u);
    expect(stageScript).toMatch(
      /if \[\[ "\$\{GHOSTEX_COMPONENT_SIGNATURES_DEFERRED:-0\}" != "1" \]\]; then\n\t"\$SCRIPT_DIR\/linux-publish-components\.sh"/u
    );
  });
});

describe('publish-component.mjs --metadata-only with --require-sha256-sidecars', () => {
  test('seals code-server metadata without touching GitHub', () => {
    const root = temporaryRoot();
    const assetDir = path.join(root, 'assets');
    const binDir = path.join(root, 'bin');
    mkdirSync(assetDir);
    mkdirSync(binDir);
    const assetName = 'code-server-abc123-linux-x64.tar.gz';
    const archive = Buffer.from('not a real archive');
    const sha256 = createHash('sha256').update(archive).digest('hex');
    writeFileSync(path.join(assetDir, assetName), archive);
    writeFileSync(path.join(assetDir, `${assetName}.sha256`), `${sha256}  ${assetName}\n`);
    /* A gh that records any call and fails: metadata-only must never invoke it. */
    const ghLog = path.join(root, 'gh.log');
    const gh = path.join(binDir, 'gh');
    writeFileSync(gh, `#!/bin/sh\necho "$@" >> "${ghLog}"\nexit 1\n`);
    chmodSync(gh, 0o755);
    const output = path.join(root, 'components.json');
    const result = spawnSync(
      process.execPath,
      [
        publishScript,
        '--metadata-only',
        '--require-sha256-sidecars',
        '--component',
        'code-server',
        '--version',
        'abc123',
        '--asset-dir',
        assetDir,
        '--output',
        output,
      ],
      {
        encoding: 'utf8',
        env: { ...process.env, PATH: `${binDir}${path.delimiter}${process.env.PATH}`, GITHUB_ACTIONS: 'true' },
      }
    );
    expect(result.stderr).toBe('');
    expect(result.status).toBe(0);
    expect(result.stdout).not.toMatch(/CREATE|UPLOAD/);
    expect(result.stdout).toContain('METADATA-ONLY code-server abc123');
    expect(existsSync(ghLog)).toBe(false);
    const record = JSON.parse(readFileSync(output, 'utf8')).components['code-server'];
    expect(record.platforms['linux-x64']).toMatchObject({
      assetName,
      sha256,
      sha256SidecarName: `${assetName}.sha256`,
    });
  });
});

describe('optional component seal scripts under a build-only run', () => {
  const optionalSealScripts = [
    {
      args: (manifest) => ['linux-x64', manifest],
      name: 'collab',
      optionalEnv: 'GHOSTEX_COLLAB_OPTIONAL',
      script: 'tooling/collab/seal-component.sh',
      sealEnv: 'GHOSTEX_COLLAB_SEAL',
      waitEnv: 'GHOSTEX_COLLAB_WAIT_SECONDS',
    },
    {
      args: (manifest) => ['linux-x64', manifest],
      name: 'storage',
      optionalEnv: 'GHOSTEX_STORAGE_OPTIONAL',
      script: 'tooling/storage/seal-component.sh',
      sealEnv: 'GHOSTEX_STORAGE_SEAL',
      waitEnv: 'GHOSTEX_STORAGE_WAIT_SECONDS',
    },
    {
      args: (manifest) => ['linux-x64', manifest],
      name: 'code-grammars',
      optionalEnv: 'GHOSTEX_CODE_GRAMMARS_OPTIONAL',
      script: 'tooling/code-grammars/seal-component.sh',
      sealEnv: 'GHOSTEX_CODE_GRAMMARS_SEAL',
      waitEnv: 'GHOSTEX_CODE_GRAMMARS_WAIT_SECONDS',
    },
    {
      args: (manifest) => [manifest],
      name: 'languages',
      optionalEnv: 'GHOSTEX_LANGUAGES_OPTIONAL',
      script: 'tooling/i18n/seal-languages.sh',
      sealEnv: 'GHOSTEX_LANGUAGES_SEAL',
      waitEnv: 'GHOSTEX_LANGUAGES_WAIT_SECONDS',
    },
  ];

  test.each(optionalSealScripts)(
    '$name defaults wait to 0 when $optionalEnv=1 and keeps 1800 for real releases',
    ({ args, optionalEnv, script, sealEnv, waitEnv }) => {
      const content = readFileSync(path.join(repoRoot, script), 'utf8');
      expect(content).toContain(`default_wait=1800`);
      expect(content).toContain(`[ "\${${optionalEnv}:-0}" = 1 ] && default_wait=0`);
      expect(content).toContain(`wait_seconds="\${${waitEnv}:-$default_wait}"`);

      // Execute the script with a stubbed `gh` (always 404) and `node` returning a fixed version
      // so the test proves OPTIONAL=1 checks once and exits 0 without sleeping 1800s.
      const root = temporaryRoot();
      const binDir = path.join(root, 'bin');
      mkdirSync(binDir);
      const ghLog = path.join(root, 'gh.log');
      const gh = path.join(binDir, 'gh');
      writeFileSync(gh, `#!/bin/sh\necho "$@" >> "${ghLog}"\nexit 1\n`);
      chmodSync(gh, 0o755);
      const fakeNode = path.join(binDir, 'node');
      writeFileSync(
        fakeNode,
        [
          '#!/bin/sh',
          'case "$*" in',
          '  *components-repo.mjs*) echo "maddada/ghostex-components" ;;',
          '  *build-language-files.mjs*) echo "lang-fr 1.0.0" ;;',
          '  *) echo "1.0.0-test" ;;',
          'esac',
        ].join('\n') + '\n'
      );
      chmodSync(fakeNode, 0o755);
      const manifest = path.join(root, 'components.json');
      writeFileSync(manifest, '{"components":{}}\n');

      const started = Date.now();
      const env = {
        ...process.env,
        PATH: `${binDir}${path.delimiter}${process.env.PATH}`,
        [sealEnv]: '1',
        [optionalEnv]: '1',
      };
      delete env[waitEnv];
      const result = spawnSync('bash', [path.join(repoRoot, script), ...args(manifest)], {
        encoding: 'utf8',
        env,
        timeout: 5000,
      });
      expect(result.status).toBe(0);
      expect(Date.now() - started).toBeLessThan(3000);
      expect(readFileSync(ghLog, 'utf8').trim().split('\n')).toHaveLength(1);
    }
  );
});
