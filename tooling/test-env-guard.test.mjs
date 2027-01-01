import { chmodSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { spawnSync } from 'node:child_process';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { describe, expect, test } from 'vitest';
import { ISOLATED_FOLDER_ENV_VARS } from './test-env-guard.mjs';

const repoRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');

function extractRustConstArray(relativePath, constName) {
  const source = readFileSync(path.join(repoRoot, relativePath), 'utf8');
  const match = source.match(new RegExp(`const ${constName}:[^=]+=\\s*&\\[([\\s\\S]*?)\\];`));
  if (!match) throw new Error(`Could not find ${constName} in ${relativePath}`);
  return [...match[1].matchAll(/"([^"]+)"/g)].map((entry) => entry[1]);
}

function extractPythonTuple(relativePath, name) {
  const source = readFileSync(path.join(repoRoot, relativePath), 'utf8');
  const match = source.match(new RegExp(`${name}\\s*=\\s*\\(([\\s\\S]*?)\\)`));
  if (!match) throw new Error(`Could not find ${name} in ${relativePath}`);
  return [...match[1].matchAll(/"([^"]+)"/g)].map((entry) => entry[1]);
}

function extractShellUnset(relativePath) {
  const source = readFileSync(path.join(repoRoot, relativePath), 'utf8');
  const match = source.match(/unset\s+\\\n([\s\S]*?)\n\n/);
  if (!match) throw new Error(`Could not find unset block in ${relativePath}`);
  return match[1].replace(/\\/g, ' ').trim().split(/\s+/).filter(Boolean);
}

function extractCargoRunnerUnset(relativePath) {
  const source = readFileSync(path.join(repoRoot, relativePath), 'utf8');
  const match = source.match(/unset ([A-Za-z0-9_ ]+); HOME=/);
  if (!match) throw new Error(`Could not find unset list in ${relativePath}`);
  return match[1].trim().split(/\s+/).filter(Boolean);
}

describe('test environment isolation contract', () => {
  test('vitest setup guard drops all isolated variables and moves HOME into temp', () => {
    const tempPrefix = path.resolve(tmpdir());
    expect(path.resolve(process.env.HOME ?? '').startsWith(tempPrefix)).toBe(true);
    expect(path.resolve(process.env.USERPROFILE ?? '').startsWith(tempPrefix)).toBe(true);
    for (const variable of ISOLATED_FOLDER_ENV_VARS) {
      expect(process.env[variable], `${variable} should be unset`).toBeUndefined();
    }
  });

  test('every test-isolation copy drops the exact same set of environment variables', () => {
    const canonical = [...ISOLATED_FOLDER_ENV_VARS].sort();
    const copies = {
      '.cargo/config.toml': extractCargoRunnerUnset('.cargo/config.toml'),
      'packages/paths/src/test_isolation.rs': extractRustConstArray(
        'packages/paths/src/test_isolation.rs',
        'ISOLATED_FOLDER_ENV_VARS'
      ),
      'server/tests/private_mesh.py': extractPythonTuple('server/tests/private_mesh.py', 'ISOLATED_ENV_VARS'),
      'server/tests/private_pair.py': extractPythonTuple('server/tests/private_pair.py', 'ISOLATED_ENV_VARS'),
      'tooling/run-clean-test-env.sh': extractShellUnset('tooling/run-clean-test-env.sh'),
      'tooling/xtask/src/test_env.rs': extractRustConstArray(
        'tooling/xtask/src/test_env.rs',
        'ISOLATED_FOLDER_ENV_VARS'
      ),
    };
    for (const [file, vars] of Object.entries(copies)) {
      expect([...vars].sort(), `${file} drifted from tooling/test-env-guard.mjs`).toEqual(canonical);
    }
  });

  test.skipIf(process.platform === 'win32')(
    'cargo runner isolates test binaries without matching checkouts inside a folder named deps',
    () => {
      const toml = readFileSync(path.join(repoRoot, '.cargo/config.toml'), 'utf8');
      const scriptMatch = toml.match(/'''([\s\S]*?)'''/);
      expect(scriptMatch, 'cargo runner script in .cargo/config.toml').not.toBeNull();
      const script = scriptMatch[1];

      const scratch = mkdtempSync(path.join(tmpdir(), 'ghostex-cargo-runner-test-'));
      try {
        const probeBody =
          '#!/bin/sh\nprintf "HOME=%s\\nXDG=%s\\nTOKEN=%s\\n" "$HOME" "${XDG_DATA_HOME:-}" "${GHOSTEX_SESSION_TOKEN:-}"\n';
        const nonTest = path.join(scratch, 'deps/ghostex/target/debug/xtask');
        const unitTest = path.join(
          scratch,
          'target/debug/build/gxserver-core/0123456789abcdef/out/gxserver_core-0123456789abcdef'
        );
        const oldLayoutUnitTest = path.join(scratch, 'target/debug/deps/gxserver_core-0123456789abcdef');
        const docTest = path.join(scratch, 'rustdoctestAbCdEf/rust_out');
        for (const bin of [nonTest, unitTest, oldLayoutUnitTest, docTest]) {
          mkdirSync(path.dirname(bin), { recursive: true });
          writeFileSync(bin, probeBody);
          chmodSync(bin, 0o755);
        }

        const callerHome = path.join(scratch, 'caller-home');
        mkdirSync(callerHome, { recursive: true });
        const poisonedEnv = {
          ...process.env,
          GHOSTEX_SESSION_TOKEN: 'gxs_secret',
          HOME: callerHome,
          XDG_DATA_HOME: path.join(scratch, 'caller-xdg'),
        };

        const nonTestRun = spawnSync('sh', ['-c', script, 'ghostex-cargo-runner', nonTest], {
          encoding: 'utf8',
          env: poisonedEnv,
        });
        expect(nonTestRun.status).toBe(0);
        expect(nonTestRun.stdout).toContain(`HOME=${callerHome}\n`);
        expect(nonTestRun.stdout).toContain(`XDG=${poisonedEnv.XDG_DATA_HOME}\n`);

        for (const testBin of [unitTest, oldLayoutUnitTest, docTest]) {
          const run = spawnSync('sh', ['-c', script, 'ghostex-cargo-runner', testBin], {
            encoding: 'utf8',
            env: poisonedEnv,
          });
          expect(run.status, testBin).toBe(0);
          expect(run.stdout, testBin).not.toContain(`HOME=${callerHome}\n`);
          expect(run.stdout, testBin).toContain('XDG=\n');
          expect(run.stdout, testBin).toContain('TOKEN=\n');
        }
      } finally {
        rmSync(scratch, { force: true, recursive: true });
      }
    }
  );
});
