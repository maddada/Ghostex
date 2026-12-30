import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { afterEach, describe, expect, test } from 'vitest';
import { artifactsFor, archiveName, matrix, namesFor, versionOf } from '../first-use-parts/parts.mjs';
import { parseWorkflowYaml } from '../release-workflow-yaml.mjs';
import { PRODUCT_IDS, productDefinition } from './product-inputs.mjs';
import {
  assertPlansAgree,
  assertSourceRunNotBuildOnly,
  readPublishPlan,
  resolvePublishRecoveryInputs,
} from './publish-provenance.mjs';
import { validatePlan } from './plan.mjs';

const repoRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');

const FORBIDDEN_PUBLISHING_SECRETS = new Set([
  'COMPONENTS_GITHUB_TOKEN',
  'SPARKLE_PRIVATE_KEY',
  'GOOGLE_PLAY_SERVICE_ACCOUNT_JSON',
  'AUR_SSH_PRIVATE_KEY',
  'GHOSTEX_OTA_UPLOAD_TOKEN',
  'GHOSTEX_OTA_SIGNING_KEY',
]);

const temporaryRoots = [];
function temporaryRoot() {
  const root = mkdtempSync(path.join(tmpdir(), 'ghostex-build-only-test-'));
  temporaryRoots.push(root);
  return root;
}
afterEach(() => {
  for (const root of temporaryRoots.splice(0)) rmSync(root, { recursive: true, force: true });
});

function loadWorkflow(relativePath) {
  const fullPath = path.join(repoRoot, relativePath);
  return parseWorkflowYaml(readFileSync(fullPath, 'utf8'), relativePath);
}

function assertReadOnlyPermissions(permissions, label) {
  if (!permissions) return;
  for (const [scope, level] of Object.entries(permissions)) {
    expect(level, `${label} must not grant write permission for ${scope}`).toBe('read');
  }
}

function envSecretNames(envObj) {
  if (!envObj || typeof envObj !== 'object') return [];
  const found = [];
  for (const value of Object.values(envObj)) {
    if (typeof value !== 'string') continue;
    for (const match of value.matchAll(/secrets\.([A-Z0-9_]+)/g)) found.push(match[1]);
  }
  return found;
}

describe('release-gpui.yml hold_publish', () => {
  test('a held run skips every job that calls a publish workflow, and is held only when asked', () => {
    const { jobs, on } = loadWorkflow('.github/workflows/release-gpui.yml');
    expect(on.workflow_dispatch.inputs.hold_publish.default).toBe(false);
    const publishing = Object.entries(jobs).filter(([, job]) => /-publish\.yml$/u.test(String(job.uses ?? '')));
    expect(publishing.map(([name]) => name).sort()).toEqual([
      'publish_android',
      'publish_linux',
      'publish_linux_arm64',
      'publish_macos',
      'publish_ota',
      'publish_windows_arm64',
      'publish_windows_x64',
    ]);
    for (const [name, job] of publishing) {
      expect(String(job.if), `jobs.${name}`).toMatch(/&&\s*!inputs\.hold_publish\s*&&/u);
    }
  });
});

describe('release-gpui.yml build_only hard publishing boundary', () => {
  const orchestrator = loadWorkflow('.github/workflows/release-gpui.yml');
  const jobs = orchestrator.jobs;

  test('top-level permissions are strictly read-only', () => {
    expect(orchestrator.permissions).toEqual({ contents: 'read' });
  });

  test('every job reachable when inputs.build_only is true has zero write permissions and zero publishing secrets', () => {
    const buildOnlyReachable = [];
    for (const [jobName, job] of Object.entries(jobs)) {
      const cond = String(job.if ?? '');
      const excludedFromBuildOnly = cond.includes('!inputs.build_only');
      if (excludedFromBuildOnly) continue;

      buildOnlyReachable.push(jobName);
      assertReadOnlyPermissions(job.permissions, `release-gpui.yml jobs.${jobName}`);

      // Never inherit all repository secrets in a build-only job.
      expect(job.secrets, `jobs.${jobName} must not use secrets: inherit`).not.toBe('inherit');

      if (job.secrets && typeof job.secrets === 'object') {
        for (const [secretKey, secretExpr] of Object.entries(job.secrets)) {
          expect(
            FORBIDDEN_PUBLISHING_SECRETS.has(secretKey),
            `jobs.${jobName} passes forbidden publishing secret ${secretKey}`
          ).toBe(false);
          for (const match of String(secretExpr).matchAll(/secrets\.([A-Z0-9_]+)/g)) {
            expect(
              FORBIDDEN_PUBLISHING_SECRETS.has(match[1]),
              `jobs.${jobName} references forbidden publishing secret ${match[1]}`
            ).toBe(false);
          }
        }
      }

      // Never call a publish workflow from any build-only reachable job.
      if (typeof job.uses === 'string') {
        expect(job.uses).not.toMatch(/publish/u);
      }
    }

    // Sanity check: all expected build-only platform jobs are present and reachable.
    for (const required of [
      'prepare',
      'gates',
      'linux_check',
      'gxserver_x64_build_only',
      'gxserver_arm64_build_only',
      'code_server_x64_build_only',
      'code_server_arm64_build_only',
      'code_server_darwin_arm64_build_only',
      'code_server_windows_x64_build_only',
      'code_server_windows_arm64_build_only',
      'first_use_parts_build_only',
      'macos_build_only',
      'linux_x64_build_only',
      'linux_arm64_build_only',
      'gxserver_wsl_windows_x64_build_only',
      'gxserver_wsl_windows_arm64_build_only',
      'windows_x64_build_only',
      'windows_arm64_build_only',
      'android_build_only',
    ]) {
      expect(buildOnlyReachable, `expected ${required} to be reachable in build_only`).toContain(required);
    }
  });

  test('prepare passes zero publishing secrets during build_only and expires release-plan after 3 days', () => {
    const prepareSteps = jobs.prepare.steps;
    const preflightSteps = prepareSteps.filter(
      (step) =>
        typeof step.run === 'string' &&
        step.run.includes('tooling/release-gpui/preflight.mjs') &&
        !step.run.includes('--only-plan')
    );
    expect(preflightSteps).toHaveLength(2);

    const buildOnlyStep = preflightSteps.find(
      (step) =>
        String(step.if ?? '').includes('inputs.build_only') && !String(step.if ?? '').includes('!inputs.build_only')
    );
    const releaseStep = preflightSteps.find((step) => String(step.if ?? '').includes('!inputs.build_only'));
    expect(buildOnlyStep, 'missing build-only preflight step').toBeTruthy();
    expect(releaseStep, 'missing real-release preflight step').toBeTruthy();

    for (const secretName of envSecretNames(buildOnlyStep.env)) {
      expect(
        FORBIDDEN_PUBLISHING_SECRETS.has(secretName),
        `prepare build-only step must not receive ${secretName}`
      ).toBe(false);
    }

    const planUpload = prepareSteps.find(
      (step) => typeof step.uses === 'string' && step.uses.startsWith('actions/upload-artifact')
    );
    expect(String(planUpload?.with?.['retention-days'] ?? '')).toContain('3');
  });

  test('every *_build_only caller job matches its callee inputs, secrets, read-only permissions, and 3-day retention', () => {
    const buildOnlyCallers = Object.entries(jobs).filter(([name]) => name.endsWith('_build_only'));
    expect(buildOnlyCallers.length).toBeGreaterThanOrEqual(15);

    const checkedCallees = new Set();
    for (const [callerName, callerJob] of buildOnlyCallers) {
      expect(typeof callerJob.uses).toBe('string');
      const calleeRelPath = callerJob.uses.replace(/^\.\//, '');
      const callee = loadWorkflow(calleeRelPath);
      const workflowCall = callee.on?.workflow_call;
      expect(workflowCall, `${calleeRelPath} must declare on.workflow_call`).toBeTruthy();

      // Static GitHub Actions permission check: callee must never declare write permissions
      // at workflow level or on any nested job, or GitHub rejects read-only callers at parse time.
      assertReadOnlyPermissions(callee.permissions, `${calleeRelPath} top-level`);
      for (const [nestedName, nestedJob] of Object.entries(callee.jobs ?? {})) {
        assertReadOnlyPermissions(nestedJob.permissions, `${calleeRelPath} jobs.${nestedName}`);
      }

      // Every input passed in `with:` must be declared by `workflow_call.inputs`.
      const declaredInputs = new Set(Object.keys(workflowCall.inputs ?? {}));
      for (const inputKey of Object.keys(callerJob.with ?? {})) {
        expect(
          declaredInputs.has(inputKey),
          `${callerName} passes undeclared input '${inputKey}' to ${calleeRelPath}`
        ).toBe(true);
      }

      // Every secret passed in `secrets:` must be declared by `workflow_call.secrets`.
      const declaredSecrets = new Set(Object.keys(workflowCall.secrets ?? {}));
      if (callerJob.secrets && typeof callerJob.secrets === 'object') {
        for (const secretKey of Object.keys(callerJob.secrets)) {
          expect(
            declaredSecrets.has(secretKey),
            `${callerName} passes undeclared secret '${secretKey}' to ${calleeRelPath}`
          ).toBe(true);
        }
      }

      // Platform-specific build-only invariants.
      if (callerName === 'first_use_parts_build_only') {
        expect(callerJob.with?.publish).toBe(false);
      } else {
        expect(callerJob.with?.build_only).toBe(true);
      }
      if (callerName === 'macos_build_only') {
        expect(callerJob.with?.update_sparkle).toBe(false);
      }

      if (checkedCallees.has(calleeRelPath)) continue;
      checkedCallees.add(calleeRelPath);

      // Every upload-artifact step in a build-only-reachable callee must cap retention to <= 3 days
      // in build_only (or !publish for first-use-parts).
      for (const [nestedName, nestedJob] of Object.entries(callee.jobs ?? {})) {
        for (const step of nestedJob.steps ?? []) {
          if (typeof step.uses !== 'string' || !step.uses.startsWith('actions/upload-artifact')) continue;
          const retention = step.with?.['retention-days'];
          const retentionText = String(retention ?? '');
          const isShortLiteral = typeof retention === 'number' && retention <= 3;
          const isBuildOnly3 =
            retentionText.includes('inputs.build_only && 3') || retentionText.includes('inputs.publish && 14 || 3');
          expect(
            isShortLiteral || isBuildOnly3,
            `${calleeRelPath} jobs.${nestedName} upload '${step.with?.name}' has retention-days=${retentionText}; build-only artifacts must expire in <= 3 days`
          ).toBe(true);
        }
      }
    }
  });

  test('desktop workflows upload 3-day CEF component artifacts on build_only and gate token checks & attestations', () => {
    const desktopWorkflows = [
      { file: '.github/workflows/release-gpui-macos.yml', cefArtifact: 'release-macos-cef-component-arm64' },
      {
        file: '.github/workflows/release-gpui-windows.yml',
        cefArtifact: 'release-windows-cef-component-${{ inputs.arch }}',
      },
      {
        file: '.github/workflows/release-gpui-linux.yml',
        cefArtifact: 'release-linux-cef-component-${{ env.LINUX_ARCH }}',
      },
    ];
    for (const { file, cefArtifact } of desktopWorkflows) {
      const doc = loadWorkflow(file);
      const steps = doc.jobs.build.steps;

      const tokenCheck = steps.find((step) => step.name === 'Require the components publishing token');
      expect(String(tokenCheck?.if ?? ''), `${file} token check must skip on build_only`).toContain(
        '!inputs.build_only'
      );

      const attestSteps = steps.filter(
        (step) => typeof step.uses === 'string' && step.uses.startsWith('actions/attest-build-provenance')
      );
      expect(attestSteps.length, `${file} must have attestation steps`).toBeGreaterThan(0);
      for (const step of attestSteps) {
        expect(String(step.if ?? ''), `${file} attestation must skip on build_only`).toContain('!inputs.build_only');
      }

      const publishSteps = steps.filter((step) => envSecretNames(step.env).includes('COMPONENTS_GITHUB_TOKEN'));
      for (const step of publishSteps) {
        expect(
          String(step.if ?? ''),
          `${file} step '${step.name}' reads COMPONENTS_GITHUB_TOKEN without !inputs.build_only`
        ).toContain('!inputs.build_only');
      }

      const cefUpload = steps.find(
        (step) =>
          typeof step.uses === 'string' &&
          step.uses.startsWith('actions/upload-artifact') &&
          step.with?.name === cefArtifact
      );
      expect(cefUpload, `${file} must upload ${cefArtifact} in build_only`).toBeTruthy();
      expect(String(cefUpload.if ?? '')).toContain('inputs.build_only');
      expect(cefUpload.with?.['retention-days']).toBe(3);
    }
  });
});

describe('macos.sh and windows.ps1 component metadata-only mode', () => {
  const macosScript = readFileSync(path.join(repoRoot, 'tooling/release-gpui/macos.sh'), 'utf8');
  const windowsScript = readFileSync(path.join(repoRoot, 'tooling/release-gpui/windows.ps1'), 'utf8');

  function runMacosPublishComponents(buildOnly) {
    const start = macosScript.indexOf('phase_publish_components() {');
    const end = macosScript.indexOf('\nvalidate_assembled_app()', start);
    expect(start).toBeGreaterThan(-1);
    expect(end).toBeGreaterThan(start);
    const fnBody = macosScript.slice(start, end);

    const root = temporaryRoot();
    const manifest = path.join(root, 'components.json');
    writeFileSync(
      manifest,
      JSON.stringify({
        components: {
          'code-server': { componentVersion: 'cs-1' },
          cef: { componentVersion: 'cef-1' },
        },
      })
    );
    const log = path.join(root, 'calls.log');
    const script = [
      'set -euo pipefail',
      fnBody,
      `node() {
        if [[ "$1" == "-e" ]]; then
          command node "$@"
        else
          printf '%s\\n' "$*" >> "${log}"
        fi
      }`,
      `REPO_ROOT="${root}"`,
      `mkdir -p "${root}/build/on-demand-components"`,
      `cp "${manifest}" "${root}/build/on-demand-components/components.json"`,
      'phase_publish_components',
    ].join('\n');
    const env = { ...process.env };
    delete env.GHOSTEX_RELEASE_BUILD_ONLY;
    if (buildOnly !== undefined) env.GHOSTEX_RELEASE_BUILD_ONLY = buildOnly;
    const result = spawnSync('bash', ['-c', script], { encoding: 'utf8', env });
    expect(result.stderr).toBe('');
    expect(result.status).toBe(0);
    return readFileSync(log, 'utf8').trim().split('\n');
  }

  test('macos.sh passes --metadata-only for every component when GHOSTEX_RELEASE_BUILD_ONLY=1', () => {
    const calls = runMacosPublishComponents('1');
    expect(calls).toHaveLength(2);
    expect(calls.map((c) => /--component (\S+)/.exec(c)?.[1])).toEqual(['code-server', 'cef']);
    for (const call of calls) expect(call).toContain('--metadata-only');
  });

  test.each([undefined, '0'])('macos.sh omits --metadata-only when GHOSTEX_RELEASE_BUILD_ONLY=%s', (value) => {
    const calls = runMacosPublishComponents(value);
    expect(calls).toHaveLength(2);
    for (const call of calls) expect(call).not.toContain('--metadata-only');
  });

  test('windows.ps1 adds --metadata-only when GHOSTEX_RELEASE_BUILD_ONLY=1', () => {
    expect(windowsScript).toContain('if ($env:GHOSTEX_RELEASE_BUILD_ONLY -eq "1")');
    expect(windowsScript).toContain('$PublishArgs += "--metadata-only"');
  });
});

describe('first-use parts local build-only artifact sealing', () => {
  const partsScript = path.join(repoRoot, 'tooling/first-use-parts/parts.mjs');

  test('artifactsFor lists every platform-specific and shared part artifact', () => {
    expect(artifactsFor('darwin-arm64')).toEqual([
      'first-use-part-screen-helper-darwin-arm64',
      'first-use-part-video-converter-darwin-arm64',
      'first-use-part-code-grammars-common-darwin-arm64',
      'first-use-part-diagrams-maths-darwin-arm64',
      'first-use-part-prompt-editor-darwin-arm64',
      'first-use-part-sounds-any',
    ]);
    expect(artifactsFor('linux-x64')).toEqual([
      'first-use-part-screen-helper-linux-x64',
      'first-use-part-code-grammars-common-linux-x64',
      'first-use-part-diagrams-maths-linux-x64',
      'first-use-part-sounds-any',
    ]);
    expect(artifactsFor('windows-x64')).toEqual([
      'first-use-part-screen-helper-windows-x64',
      'first-use-part-code-grammars-common-windows-x64',
      'first-use-part-diagrams-maths-windows-x64',
      'first-use-part-prompt-editor-windows-x64',
      'first-use-part-sounds-any',
    ]);
  });

  test('seals from GHOSTEX_FIRST_USE_PARTS_LOCAL_DIR without invoking gh', () => {
    const root = temporaryRoot();
    const localDir = path.join(root, 'local-assets');
    const binDir = path.join(root, 'bin');
    mkdirSync(localDir);
    mkdirSync(binDir);

    const ghLog = path.join(root, 'gh.log');
    const gh = path.join(binDir, 'gh');
    writeFileSync(gh, `#!/bin/sh\necho "$@" >> "${ghLog}"\nexit 1\n`);
    chmodSync(gh, 0o755);

    const platform = 'linux-x64';
    const expectedSha = {};
    for (const part of namesFor(platform)) {
      const file = archiveName(part, platform);
      const bytes = Buffer.from(`fake-${part}-${platform}`);
      const digest = createHash('sha256').update(bytes).digest('hex');
      expectedSha[part] = digest;
      writeFileSync(path.join(localDir, file), bytes);
      writeFileSync(path.join(localDir, `${file}.sha256`), `${digest}  ${file}\n`);
    }

    const manifest = path.join(root, 'components.json');
    const env = {
      ...process.env,
      PATH: `${binDir}${path.delimiter}${process.env.PATH}`,
      GHOSTEX_FIRST_USE_PARTS_SEAL: '1',
      GHOSTEX_FIRST_USE_PARTS_OPTIONAL: '1',
      GHOSTEX_FIRST_USE_PARTS_LOCAL_DIR: localDir,
      GHOSTEX_COMPONENT_SIGNATURES_DEFERRED: '1',
      GITHUB_ACTIONS: 'true',
    };
    delete env.GHOSTEX_COMPONENT_SIGNING_KEY;

    const leftOutResult = spawnSync(process.execPath, [partsScript, 'left-out', 'screen-helper', platform], {
      encoding: 'utf8',
      env,
    });
    expect(leftOutResult.status).toBe(0);

    const sealResult = spawnSync(process.execPath, [partsScript, 'seal', platform, manifest], {
      encoding: 'utf8',
      env,
    });
    expect(sealResult.stderr).toBe('');
    expect(sealResult.status).toBe(0);
    expect(existsSync(ghLog)).toBe(false);

    const recorded = JSON.parse(readFileSync(manifest, 'utf8')).components;
    for (const part of namesFor(platform)) {
      const key = part === 'sounds' ? 'any' : platform;
      expect(recorded[part]?.componentVersion).toBe(versionOf(part));
      expect(recorded[part]?.platforms?.[key]?.sha256).toBe(expectedSha[part]);
    }
  }, 60_000);
});

describe('preflight.mjs build-only validation', () => {
  const preflightScript = path.join(repoRoot, 'tooling/release-gpui/preflight.mjs');
  const pkgVersion = JSON.parse(readFileSync(path.join(repoRoot, 'package.json'), 'utf8')).version;

  function makePlan(codeServerAction = 'reuse') {
    const products = {};
    for (const id of PRODUCT_IDS) {
      products[id] = { action: 'build', fingerprint: 'a'.repeat(64), reason: 'force-all', requested: true };
    }
    return {
      schemaVersion: 1,
      algorithmRevision: '1',
      version: pkgVersion,
      sourceSha: '0'.repeat(40),
      expectedPlatforms: [...PRODUCT_IDS],
      feeds: { sparkle: false },
      jobs: {
        gxserver_x64: 'build',
        gxserver_arm64: 'build',
        code_server_x64: codeServerAction,
        code_server_arm64: codeServerAction,
        code_server_darwin_arm64: codeServerAction,
        code_server_windows_x64: codeServerAction,
        code_server_windows_arm64: codeServerAction,
        macos: 'build',
        linux_x64: 'build',
        linux_arm64: 'build',
        linux_arm64_gxserver_source: 'run',
        wsl_x64: 'build',
        wsl_arm64: 'build',
        windows_x64: 'build',
        windows_arm64: 'build',
        android: 'build',
      },
      products,
    };
  }

  function allPlatformsEnv(extra = {}) {
    const env = {
      ...process.env,
      GITHUB_REF: 'refs/heads/main',
      GITHUB_EVENT_NAME: 'workflow_dispatch',
      GHOSTEX_RELEASE_BUILD_ONLY: 'true',
      GHOSTEX_RELEASE_UPDATE_SPARKLE: 'false',
      GHOSTEX_RELEASE_PRERELEASE: 'false',
      GHOSTEX_RELEASE_MACOS: 'true',
      GHOSTEX_RELEASE_LINUX_DEB: 'true',
      GHOSTEX_RELEASE_LINUX_RPM: 'true',
      GHOSTEX_RELEASE_LINUX_TAR: 'true',
      GHOSTEX_RELEASE_LINUX_APPIMAGE: 'true',
      GHOSTEX_RELEASE_LINUX_DEB_ARM64: 'true',
      GHOSTEX_RELEASE_LINUX_RPM_ARM64: 'true',
      GHOSTEX_RELEASE_LINUX_TAR_ARM64: 'true',
      GHOSTEX_RELEASE_LINUX_APPIMAGE_ARM64: 'true',
      GHOSTEX_RELEASE_WINDOWS_X64: 'true',
      GHOSTEX_RELEASE_WINDOWS_ARM64: 'true',
      GHOSTEX_RELEASE_SIGN_WINDOWS: 'true',
      GHOSTEX_RELEASE_ANDROID: 'true',
      GHOSTEX_RELEASE_GXSERVER_LINUX_X64: 'true',
      GHOSTEX_RELEASE_GXSERVER_LINUX_ARM64: 'true',
      GHOSTEX_RELEASE_GXSERVER_WSL_WINDOWS_X64: 'true',
      GHOSTEX_RELEASE_GXSERVER_WSL_WINDOWS_ARM64: 'true',
      ...extra,
    };
    delete env.GITHUB_SHA;
    return env;
  }

  test('accepts an all-platform build-only plan when code-server is reused', () => {
    const root = temporaryRoot();
    const planPath = path.join(root, 'plan.json');
    writeFileSync(planPath, JSON.stringify(makePlan('reuse')));
    const env = allPlatformsEnv();
    const result = spawnSync(process.execPath, [preflightScript, pkgVersion, '--only-plan', '--plan', planPath], {
      cwd: repoRoot,
      encoding: 'utf8',
      env,
    });
    expect(result.stderr).toBe('');
    expect(result.status).toBe(0);
    expect(result.stdout).toContain(`Plan validated for ${pkgVersion}`);
  });

  test('refuses a build-only plan that would build and publish code-server', () => {
    const root = temporaryRoot();
    const planPath = path.join(root, 'plan.json');
    writeFileSync(planPath, JSON.stringify(makePlan('build')));
    const env = allPlatformsEnv();
    const result = spawnSync(process.execPath, [preflightScript, pkgVersion, '--only-plan', '--plan', planPath], {
      cwd: repoRoot,
      encoding: 'utf8',
      env,
    });
    expect(result.status).not.toBe(0);
    expect(result.stderr).toContain('code_server_');
  });

  test('refuses build-only when update_sparkle is true or publishing secrets are injected', () => {
    const sparkleResult = spawnSync(process.execPath, [preflightScript, pkgVersion], {
      cwd: repoRoot,
      encoding: 'utf8',
      env: allPlatformsEnv({ GHOSTEX_RELEASE_UPDATE_SPARKLE: 'true' }),
    });
    expect(sparkleResult.status).not.toBe(0);
    expect(sparkleResult.stderr).toContain('Sparkle');

    const secretResult = spawnSync(process.execPath, [preflightScript, pkgVersion], {
      cwd: repoRoot,
      encoding: 'utf8',
      env: allPlatformsEnv({ COMPONENTS_GITHUB_TOKEN: 'leaked-token' }),
    });
    expect(secretResult.status).not.toBe(0);
    expect(secretResult.stderr).toContain('COMPONENTS_GITHUB_TOKEN');
  });

  test('sanity check: PRODUCT_IDS covers every desktop, server, WSL and Android product', () => {
    expect(PRODUCT_IDS.length).toBeGreaterThanOrEqual(16);
    expect(productDefinition('macos-arm64')).toBeTruthy();
  });

  test('refuses publishing a build-only plan or a source run with non-skipped *_build_only jobs', () => {
    const buildOnlyPlan = validatePlan({ ...makePlan('reuse'), buildOnly: true });
    const normalPlan = validatePlan(makePlan('reuse'));
    const root = temporaryRoot();
    const planFile = path.join(root, 'release-plan', 'release-plan.json');
    mkdirSync(path.dirname(planFile), { recursive: true });
    writeFileSync(planFile, JSON.stringify(buildOnlyPlan));

    expect(() =>
      readPublishPlan({
        artifactsRoot: root,
        env: {},
        fileExists: existsSync,
        readTextFile: (file) => readFileSync(file, 'utf8'),
      })
    ).toThrow(/build-only/u);
    expect(() => resolvePublishRecoveryInputs({ flags: {}, plan: buildOnlyPlan })).toThrow(/build-only/u);
    expect(() => assertPlansAgree(normalPlan, buildOnlyPlan)).toThrow(/buildOnly/u);

    expect(() =>
      assertSourceRunNotBuildOnly(
        [
          { conclusion: 'success', name: 'prepare', status: 'completed' },
          { conclusion: 'success', name: 'macos_build_only / build', status: 'completed' },
        ],
        { runId: '999' }
      )
    ).toThrow(/999.*macos_build_only/u);

    expect(
      assertSourceRunNotBuildOnly(
        [
          { conclusion: 'success', name: 'prepare', status: 'completed' },
          { conclusion: 'success', name: 'macos / build', status: 'completed' },
          { conclusion: 'skipped', name: 'macos_build_only / build', status: 'completed' },
        ],
        { runId: '1000' }
      )
    ).toBe(true);
  });

  test('release-gpui-publish.yml and release-gpui-actions.mjs refuse build-only source runs', () => {
    const publishWorkflow = loadWorkflow('.github/workflows/release-gpui-publish.yml');
    expect(publishWorkflow.permissions).toEqual({ actions: 'read', contents: 'write' });
    const steps = publishWorkflow.jobs.publish.steps;
    const guardIndex = steps.findIndex((step) => step.name === 'Refuse to publish a build-only source run');
    const downloadIndex = steps.findIndex((step) => String(step.uses ?? '').startsWith('actions/download-artifact'));
    expect(guardIndex).toBeGreaterThan(0);
    expect(guardIndex).toBeLessThan(downloadIndex);
    expect(String(steps[guardIndex].run)).toContain('assertSourceRunNotBuildOnly');

    const amendWorkflow = loadWorkflow('.github/workflows/release-amend-existing.yml');
    expect(amendWorkflow.jobs.publish.permissions).toEqual({ actions: 'read', contents: 'write' });

    const releaseWorkflow = loadWorkflow('.github/workflows/release-gpui.yml');
    const planStep = releaseWorkflow.jobs.prepare.steps.find((step) => step.id === 'plan');
    expect(String(planStep?.run ?? '')).toContain('--build-only');
  });

  test('code-server workflows attest before publishing and fail fast without id-token permission', () => {
    for (const file of [
      '.github/workflows/release-gpui-code-server.yml',
      '.github/workflows/release-gpui-code-server-macos.yml',
      '.github/workflows/release-gpui-code-server-windows.yml',
    ]) {
      const wf = loadWorkflow(file);
      const job = Object.values(wf.jobs).find((candidate) => Array.isArray(candidate?.steps));
      const steps = job.steps;
      const requireStep = steps.find((step) => step.name === 'Require the components publishing token');
      expect(String(requireStep?.run ?? ''), `${file} require step`).toContain('ACTIONS_ID_TOKEN_REQUEST_URL');
      const attestIndex = steps.findIndex((step) =>
        String(step.uses ?? '').startsWith('actions/attest-build-provenance')
      );
      const publishIndex = steps.findIndex((step) => step.name === 'Publish the immutable component');
      expect(attestIndex, `${file} attest step`).toBeGreaterThan(-1);
      expect(publishIndex, `${file} publish step`).toBeGreaterThan(-1);
      expect(attestIndex, `${file} must attest before publishing`).toBeLessThan(publishIndex);
    }
  });

  test('build workflows require id-token on planned releases and skip attestation only on standalone dispatch', () => {
    for (const file of [
      '.github/workflows/release-gpui-macos.yml',
      '.github/workflows/release-gpui-windows.yml',
      '.github/workflows/release-gpui-linux.yml',
      '.github/workflows/release-gpui-android.yml',
      '.github/workflows/release-gpui-gxserver.yml',
      '.github/workflows/release-gpui-wsl-runtime.yml',
    ]) {
      const wf = loadWorkflow(file);
      const job = Object.values(wf.jobs).find((candidate) =>
        candidate?.steps?.some((step) => String(step.uses ?? '').startsWith('actions/attest-build-provenance'))
      );
      expect(job, `${file} missing attesting job`).toBeTruthy();
      const steps = job.steps;
      const checkStep = steps.find((step) => step.id === 'attest_ready');
      expect(checkStep, `${file} missing attest_ready check`).toBeTruthy();
      expect(String(checkStep.run)).toContain('ACTIONS_ID_TOKEN_REQUEST_URL');
      expect(String(checkStep.run)).toContain('HAS_PLAN');
      const attestSteps = steps.filter((step) => String(step.uses ?? '').startsWith('actions/attest-build-provenance'));
      expect(attestSteps.length, `${file} missing attest step`).toBeGreaterThan(0);
      for (const step of attestSteps) {
        expect(String(step.if), `${file} ${step.name}`).toContain("steps.attest_ready.outputs.enabled == 'true'");
      }
    }
  });
});

describe('manual first-use parts publisher workflow', () => {
  const EXPECTED_PART_SECRETS = [
    'APPLE_DEVELOPER_ID_P12_BASE64',
    'APPLE_DEVELOPER_ID_P12_PASSWORD',
    'APPLE_KEYCHAIN_PASSWORD',
    'APPLE_NOTARY_KEY_BASE64',
    'APPLE_NOTARY_KEY_ID',
    'APPLE_NOTARY_ISSUER_ID',
    'APPLE_NOTARY_APPLE_ID',
    'APPLE_NOTARY_TEAM_ID',
    'APPLE_NOTARY_APP_PASSWORD',
    'CERTUM_SIMPLYSIGN_EMAIL',
    'CERTUM_SIMPLYSIGN_TOTP',
    'GHOSTEX_COMPONENT_SIGNING_KEY',
    'COMPONENTS_GITHUB_TOKEN',
  ].sort();

  test('starts only by hand from main with explicit publish confirmation, exact permissions and exact secrets', () => {
    const starter = loadWorkflow('.github/workflows/release-publish-first-use-parts.yml');
    expect(Object.keys(starter.on)).toEqual(['workflow_dispatch']);
    const inputs = starter.on.workflow_dispatch.inputs ?? {};
    expect(Object.keys(inputs)).toEqual(['publish']);
    expect(inputs.publish.type).toBe('boolean');
    expect(inputs.publish.required).toBe(true);
    expect(inputs.publish.default).toBe(false);
    expect(starter.permissions).toEqual({ contents: 'read' });

    const guard = starter.jobs.guard;
    expect(guard.permissions).toEqual({ contents: 'read' });
    const guardRun = guard.steps.map((step) => String(step.run ?? '')).join('\n');
    expect(guardRun).toContain('refs/heads/main');
    expect(guardRun).toContain('CONFIRM_PUBLISH');

    const caller = starter.jobs.publish_parts;
    expect(caller.needs).toBe('guard');
    expect(String(caller.if)).toContain("github.ref == 'refs/heads/main'");
    expect(String(caller.if)).toContain('inputs.publish');
    expect(caller.permissions).toEqual({
      attestations: 'write',
      contents: 'read',
      'id-token': 'write',
    });
    expect(caller.uses).toBe('./.github/workflows/release-gpui-first-use-parts.yml');
    expect(caller.with).toEqual({ all_or_nothing: true, publish: true });
    expect(typeof caller.secrets).toBe('object');
    expect(caller.secrets).not.toBe('inherit');
    expect(Object.keys(caller.secrets).sort()).toEqual(EXPECTED_PART_SECRETS);

    const starterRaw = readFileSync(
      path.join(repoRoot, '.github/workflows/release-publish-first-use-parts.yml'),
      'utf8'
    );
    expect(starterRaw).toContain('Re-run failed jobs');
    expect(starterRaw).toContain('Release Ghostex');
  });

  test('release-gpui-first-use-parts.yml supports all_or_nothing for the starter while keeping staged releases independent', () => {
    const partsWf = loadWorkflow('.github/workflows/release-gpui-first-use-parts.yml');
    expect(partsWf.on.workflow_call.inputs.all_or_nothing).toMatchObject({
      default: false,
      required: false,
      type: 'boolean',
    });

    const releaseWf = loadWorkflow('.github/workflows/release-gpui.yml');
    expect(releaseWf.jobs['first-use-parts'].with?.all_or_nothing).toBeUndefined();

    const planRun = partsWf.jobs.plan.steps.map((step) => String(step.run ?? '')).join('\n');
    expect(planRun).toContain('refs/heads/main');

    const buildSteps = partsWf.jobs.build.steps;
    const permCheck = buildSteps.find(
      (step) => step.name === 'Require main and attestation permission when publishing'
    );
    expect(permCheck).toBeTruthy();
    expect(String(permCheck.run)).toContain('refs/heads/main');
    expect(String(permCheck.run)).toContain('ACTIONS_ID_TOKEN_REQUEST_URL');

    const attestIndex = buildSteps.findIndex((step) =>
      String(step.uses ?? '').startsWith('actions/attest-build-provenance')
    );
    const uploadIndex = buildSteps.findIndex((step) => String(step.uses ?? '').startsWith('actions/upload-artifact'));
    expect(attestIndex).toBeGreaterThan(-1);
    expect(uploadIndex).toBeGreaterThan(attestIndex);

    const publishJob = partsWf.jobs.publish;
    expect(publishJob.needs).toEqual(['plan', 'build']);
    expect(String(publishJob.if)).toContain('always()');
    expect(String(publishJob.if)).toContain("needs.plan.result == 'success'");
    expect(String(publishJob.if)).toContain("(!inputs.all_or_nothing || needs.build.result == 'success')");
    expect(String(publishJob.if)).toContain("github.ref == 'refs/heads/main'");

    const downloadStep = publishJob.steps.find((step) =>
      String(step.uses ?? '').startsWith('actions/download-artifact')
    );
    expect(downloadStep).toBeTruthy();
    expect(downloadStep.with?.['run-id']).toBeUndefined();

    const publishStep = publishJob.steps.find((step) => step.name === 'Publish the archives');
    expect(publishStep.env?.ALL_OR_NOTHING).toBe('${{ inputs.all_or_nothing }}');
    const publishRun = String(publishStep?.run ?? '');
    expect(publishRun).toContain('if [[ "$ALL_OR_NOTHING" == "true" ]]; then');
    expect(publishRun).toContain('Missing built archive or checksum');
    expect(publishRun).toContain('Skipping missing built archive');
    expect(publishRun).toContain('--require-platforms "$PLATFORMS"');
  });

  test('Publish the archives bash logic refuses partial sets in all_or_nothing mode and publishes present archives otherwise', () => {
    const partsWf = loadWorkflow('.github/workflows/release-gpui-first-use-parts.yml');
    const publishStep = partsWf.jobs.publish.steps.find((step) => step.name === 'Publish the archives');
    const publishScript = String(publishStep.run);

    const runPublishScript = (allOrNothing) => {
      const root = temporaryRoot();
      const assetsDir = path.join(root, 'build/first-use-parts/assets');
      mkdirSync(assetsDir, { recursive: true });
      const logFile = path.join(root, 'publish-calls.log');

      mkdirSync(path.join(root, 'tooling/first-use-parts'), { recursive: true });
      mkdirSync(path.join(root, 'tooling/release-gpui'), { recursive: true });
      writeFileSync(
        path.join(root, 'tooling/first-use-parts/parts.mjs'),
        `const [cmd, part, platform] = process.argv.slice(2);
if (cmd === 'version') process.stdout.write('1-1-abcdef012345\\n');
else if (cmd === 'archive') process.stdout.write(\`\${part}-1-1-abcdef012345-\${platform}.tar.xz\\n\`);
`
      );
      const retryStub = path.join(root, 'tooling/release-gpui/retry.sh');
      writeFileSync(
        retryStub,
        `#!/usr/bin/env bash
set -euo pipefail
while [[ "$1" != "--" ]]; do shift; done
shift
"$@"
`
      );
      chmodSync(retryStub, 0o755);
      writeFileSync(
        path.join(root, 'tooling/release-gpui/publish-component.mjs'),
        `import { appendFileSync } from 'node:fs';
appendFileSync(${JSON.stringify(logFile)}, process.argv.slice(2).join(' ') + '\\n');
`
      );

      writeFileSync(path.join(assetsDir, 'screen-helper-1-1-abcdef012345-darwin-arm64.tar.xz'), 'ok');
      writeFileSync(path.join(assetsDir, 'screen-helper-1-1-abcdef012345-darwin-arm64.tar.xz.sha256'), 'ok');

      const fakeMatrix = JSON.stringify({
        include: [
          { part: 'screen-helper', platform: 'darwin-arm64', runner: 'macos-15', certumSlot: '' },
          { part: 'screen-helper', platform: 'windows-x64', runner: 'windows-2025', certumSlot: '0/1' },
        ],
      });
      const result = spawnSync('bash', ['-euo', 'pipefail', '-c', publishScript], {
        cwd: root,
        encoding: 'utf8',
        env: {
          ...process.env,
          ALL_OR_NOTHING: allOrNothing ? 'true' : 'false',
          COMPONENTS_GITHUB_TOKEN: 'fake-token',
          PARTS_MATRIX: fakeMatrix,
        },
      });
      const calls = existsSync(logFile) ? readFileSync(logFile, 'utf8').trim().split('\n').filter(Boolean) : [];
      return { calls, result };
    };

    const strict = runPublishScript(true);
    expect(strict.result.status).not.toBe(0);
    expect(strict.result.stdout).toContain('Missing built archive or checksum');
    expect(strict.calls).toEqual([]);

    const partial = runPublishScript(false);
    expect(partial.result.status).toBe(0);
    expect(partial.result.stdout).toContain('Skipping missing built archive');
    expect(partial.calls).toHaveLength(1);
    expect(partial.calls[0]).toContain('--require-platforms darwin-arm64');
    expect(partial.calls[0]).not.toContain('windows-x64');
  });

  test('parts.mjs matrix gives every Windows job a distinct Certum k/N TOTP slot', () => {
    const plan = matrix(true);
    const windows = plan.include.filter((entry) => entry.platform.startsWith('windows-'));
    const nonWindows = plan.include.filter((entry) => !entry.platform.startsWith('windows-'));
    expect(windows.length).toBeGreaterThanOrEqual(8);
    expect(windows.map((entry) => entry.certumSlot)).toEqual(windows.map((_, index) => `${index}/${windows.length}`));
    expect(nonWindows.every((entry) => entry.certumSlot === '')).toBe(true);

    const partsWf = loadWorkflow('.github/workflows/release-gpui-first-use-parts.yml');
    const loginStep = partsWf.jobs.build.steps.find((step) => step.name === 'Log in to SimplySign for Certum signing');
    expect(String(loginStep?.env?.GHOSTEX_CERTUM_LOGIN_SLOT ?? '')).toContain('matrix.certumSlot');

    const certumScript = readFileSync(path.join(repoRoot, 'tooling/release-gpui/certum-simplysign-login.ps1'), 'utf8');
    expect(certumScript).toContain('function Test-LoginSlotMatches');
    expect(certumScript).toContain('$Counter % $Total -eq $Index');
    expect(certumScript).toContain('"even"');
    expect(certumScript).toContain('"odd"');
  });
});
