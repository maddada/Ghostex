import { spawnSync } from 'node:child_process';
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { afterEach, describe, expect, test } from 'vitest';
import { evaluateWorkflowAssertions } from '../release-workflow-assertions.mjs';

const repoRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');
const watchdogPath = path.join(repoRoot, 'tooling/release-gpui/build-watchdog.mjs');

const temporaryRoots = [];
function temporaryRoot() {
  const root = mkdtempSync(path.join(tmpdir(), 'ghostex-watchdog-test-'));
  temporaryRoots.push(root);
  return root;
}

afterEach(() => {
  for (const root of temporaryRoots.splice(0)) rmSync(root, { force: true, recursive: true });
});

function runWatchdog(args, env = {}) {
  return spawnSync(process.execPath, [watchdogPath, ...args], {
    encoding: 'utf8',
    env: { ...process.env, ...env },
  });
}

describe('build-watchdog.mjs (Unix silence watchdog)', () => {
  test('passes through exit 0 and stdout/stderr on a healthy build', () => {
    const result = runWatchdog([
      '--label',
      'healthy-test',
      '--silence-seconds',
      '5',
      '--poll-seconds',
      '0.05',
      '--',
      process.execPath,
      '-e',
      'console.log("hello-out"); console.error("hello-err");',
    ]);
    expect(result.status).toBe(0);
    expect(result.stdout).toContain('hello-out');
    expect(result.stderr).toContain('hello-err');
    expect(result.stdout).not.toContain('restarting');
  });

  test('fails immediately without retrying a real non-zero exit', () => {
    const root = temporaryRoot();
    const counterFile = path.join(root, 'attempts.txt');
    const script = `
      const fs = require('node:fs');
      fs.appendFileSync(${JSON.stringify(counterFile)}, '1\\n');
      console.error('compiler error');
      process.exit(42);
    `;
    const result = runWatchdog([
      '--label',
      'real-error-test',
      '--silence-seconds',
      '5',
      '--poll-seconds',
      '0.05',
      '--retry-delay-seconds',
      '0',
      '--',
      process.execPath,
      '-e',
      script,
    ]);
    expect(result.status).toBe(42);
    expect(readFileSync(counterFile, 'utf8').trim().split('\n')).toHaveLength(1);
    expect(result.stdout).not.toContain('restarting');
  });

  test('kills a silent hung process group, retries once, and exits 0 when attempt 2 succeeds', () => {
    const root = temporaryRoot();
    const counterFile = path.join(root, 'attempts.txt');
    const grandchildPidFile = path.join(root, 'grandchild.pid');
    const summaryFile = path.join(root, 'summary.md');
    writeFileSync(summaryFile, '');
    const workerScript = path.join(root, 'worker.cjs');
    writeFileSync(
      workerScript,
      `
const { spawn } = require('node:child_process');
const fs = require('node:fs');
const count = fs.existsSync(${JSON.stringify(counterFile)})
  ? fs.readFileSync(${JSON.stringify(counterFile)}, 'utf8').trim().split('\\n').length + 1
  : 1;
fs.appendFileSync(${JSON.stringify(counterFile)}, count + '\\n');
if (count === 1) {
  const grandchild = spawn(process.execPath, ['-e', 'setInterval(() => {}, 1000)'], { stdio: 'ignore' });
  fs.writeFileSync(${JSON.stringify(grandchildPidFile)}, String(grandchild.pid));
  console.log('attempt 1 hanging');
  setInterval(() => {}, 1000);
} else {
  console.log('attempt 2 succeeded');
  process.exit(0);
}
`
    );

    const result = runWatchdog(
      [
        '--label',
        'wedge-recover-test',
        '--silence-seconds',
        '0.35',
        '--poll-seconds',
        '0.05',
        '--kill-grace-seconds',
        '0.2',
        '--retry-delay-seconds',
        '0.05',
        '--',
        process.execPath,
        workerScript,
      ],
      { GITHUB_STEP_SUMMARY: summaryFile }
    );
    expect(result.status).toBe(0);
    expect(readFileSync(counterFile, 'utf8').trim().split('\n')).toEqual(['1', '2']);
    expect(result.stdout).toContain('::warning::wedge-recover-test (attempt 1 of 2):');
    expect(result.stdout).not.toContain('::error::');
    expect(result.stdout).toContain('attempt 2 succeeded');
    expect(readFileSync(summaryFile, 'utf8')).toContain('Wedged-runner watchdog fired on wedge-recover-test attempt 1');

    // Confirm the grandchild in the wedged process group was terminated too.
    expect(existsSync(grandchildPidFile)).toBe(true);
    const grandchildPid = Number(readFileSync(grandchildPidFile, 'utf8').trim());
    let alive = true;
    try {
      process.kill(grandchildPid, 0);
    } catch {
      alive = false;
    }
    expect(alive).toBe(false);
  });

  test('fails with exit 1 when both attempts wedge silently', () => {
    const result = runWatchdog([
      '--label',
      'double-wedge-test',
      '--silence-seconds',
      '0.25',
      '--poll-seconds',
      '0.05',
      '--kill-grace-seconds',
      '0.15',
      '--retry-delay-seconds',
      '0.05',
      '--',
      process.execPath,
      '-e',
      'console.log("stuck"); setInterval(() => {}, 1000);',
    ]);
    expect(result.status).toBe(1);
    expect(result.stdout).toContain('::warning::double-wedge-test (attempt 1 of 2):');
    expect(result.stdout).toContain('::error::double-wedge-test (attempt 2 of 2):');
    expect(result.stderr).toContain('wedged 2 times in a row');
  });

  test('does not kill a slow build that keeps emitting output within the silence window', () => {
    const result = runWatchdog([
      '--label',
      'steady-output-test',
      '--silence-seconds',
      '0.35',
      '--poll-seconds',
      '0.05',
      '--',
      process.execPath,
      '-e',
      'let n = 0; const t = setInterval(() => { console.log("tick " + (++n)); if (n >= 6) { clearInterval(t); } }, 100);',
    ]);
    expect(result.status).toBe(0);
    expect(result.stdout).toContain('tick 6');
    expect(result.stdout).not.toContain('restarting');
  });

  test('returns exit 0 promptly when the build exits cleanly even if a background helper keeps stdout open', () => {
    const root = temporaryRoot();
    const helperPidFile = path.join(root, 'helper.pid');
    const counterFile = path.join(root, 'attempts.txt');
    const workerScript = path.join(root, 'worker-leaky-helper.cjs');
    writeFileSync(
      workerScript,
      `
const { spawn } = require('node:child_process');
const fs = require('node:fs');
fs.appendFileSync(${JSON.stringify(counterFile)}, '1\\n');
const helper = spawn(process.execPath, ['-e', 'setInterval(() => {}, 1000)'], {
  detached: true,
  stdio: ['ignore', 'inherit', 'inherit'],
});
fs.writeFileSync(${JSON.stringify(helperPidFile)}, String(helper.pid));
helper.unref();
console.log('build finished cleanly');
process.exit(0);
`
    );

    try {
      const result = runWatchdog([
        '--label',
        'leaky-helper-test',
        '--silence-seconds',
        '0.3',
        '--poll-seconds',
        '0.05',
        '--close-grace-seconds',
        '0.15',
        '--',
        process.execPath,
        workerScript,
      ]);
      expect(result.status).toBe(0);
      expect(result.stdout).toContain('build finished cleanly');
      expect(result.stdout).not.toContain('assuming wedged runner');
      expect(result.stdout).not.toContain('restarting');
      expect(readFileSync(counterFile, 'utf8').trim().split('\n')).toHaveLength(1);
    } finally {
      if (existsSync(helperPidFile)) {
        const helperPid = Number(readFileSync(helperPidFile, 'utf8').trim());
        try {
          process.kill(helperPid, 'SIGKILL');
        } catch {
          /* Already gone. */
        }
      }
    }
  });
});

describe('release build speed and watchdog contracts', () => {
  test('windows-build-watchdog.ps1 clears stale LASTEXITCODE after taskkill and exits 0 explicitly', () => {
    const ps1 = readFileSync(path.join(repoRoot, 'tooling/release-gpui/windows-build-watchdog.ps1'), 'utf8');
    expect(ps1).toContain('$global:LASTEXITCODE = 0');
    expect(ps1).toContain("$ErrorActionPreference = 'Continue'");
    expect(ps1).toMatch(/\$level = if \(\$attempt -lt \$MaxAttempts\) \{ 'warning' \} else \{ 'error' \}/u);
    expect(ps1.trimEnd().endsWith('exit 0')).toBe(true);
  });

  test('every parsed release workflow assertion passes with zero stale checks or regressions', async () => {
    const evaluation = await evaluateWorkflowAssertions({ repoRoot });
    expect(evaluation.stale).toEqual([]);
    expect(evaluation.regressions).toEqual([]);
    expect(evaluation.ok.length).toBeGreaterThan(20);
  });
});
