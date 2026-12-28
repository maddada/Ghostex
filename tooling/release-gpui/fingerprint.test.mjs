import { afterAll, describe, expect, test } from 'vitest';
import {
  FINGERPRINT_ALGORITHM_REVISION,
  computeFingerprints,
  computeNodeFingerprint,
  describeFingerprintDifference,
  explainFingerprintDifference,
  normalizePathspec,
  parseTreeEntries,
  projectPackageJson,
} from './fingerprint.mjs';
import { defaultScope } from './product-inputs.mjs';
import { createFixtureRepo } from './plan-test-fixtures.mjs';

const repo = createFixtureRepo({ files: { 'apps/desktop/target/release/ghostex': 'compiled output\n' } });
afterAll(() => repo.dispose());

function fingerprintsAt(sha, { scope = defaultScope(), version = '7.7.0' } = {}) {
  const map = computeFingerprints({
    context: { scope, version },
    entries: repo.reader.listTree(sha),
    readObject: (objectId) => repo.reader.readObject(objectId),
  });
  return Object.fromEntries([...map.entries()].map(([id, value]) => [id, value.fingerprint]));
}

function changed(before, after) {
  return Object.keys(before)
    .filter((id) => before[id] !== after[id])
    .sort();
}

const base = repo.head;
const baseFingerprints = fingerprintsAt(base);

describe('release fingerprint algorithm', () => {
  test('is deterministic for the same commit, version, and scope', () => {
    expect(fingerprintsAt(base)).toEqual(baseFingerprints);
  });

  test('binds every digest to the algorithm revision and the node id', () => {
    const entries = repo.reader.listTree(base);
    const shared = {
      entries,
      pathspecs: [{ pathspec: 'package.json' }],
      readObject: (objectId) => repo.reader.readObject(objectId),
      releaseVersion: '7.7.0',
    };
    const first = computeNodeFingerprint({ ...shared, nodeId: 'alpha' });
    const second = computeNodeFingerprint({ ...shared, nodeId: 'beta' });
    expect(FINGERPRINT_ALGORITHM_REVISION).toBe('fp7');
    expect(first.fingerprint).not.toBe(second.fingerprint);
    expect(first.inputs.paths).toEqual([
      { digest: expect.stringMatching(/^[0-9a-f]{64}$/u), entryCount: 1, pathspec: 'package.json' },
    ]);
  });

  test('ignores tracked paths that no product declares', () => {
    repo.write('CHANGELOG.md', '## 7.8.0 - unrelated notes\n');
    repo.write('plans/007-some-plan.md', 'planning\n');
    const after = fingerprintsAt(repo.commit('metadata only'));
    expect(changed(baseFingerprints, after)).toEqual([]);
  });

  test('ignores tracked paths inside a declared exclusion', () => {
    const before = fingerprintsAt(repo.head ?? base);
    repo.write('apps/desktop/target/release/ghostex', 'different compiled output\n');
    const after = fingerprintsAt(repo.commit('build output churn'));
    expect(changed(before, after)).toEqual([]);
  });

  test('moves only the products that declare a changed path', () => {
    const before = fingerprintsAt(repo.commit('checkpoint'));
    repo.write('packages/shared/ghostex-settings.ts', 'export const settings = { changed: true };\n');
    const after = fingerprintsAt(repo.commit('shared change'));
    const moved = changed(before, after);
    expect(moved).toContain('macos-arm64');
    expect(moved).toContain('linux-deb-x64');
    expect(moved).toContain('linux-rpm-x64');
    expect(moved).toContain('windows-x64');
    expect(moved).toContain('windows-arm64');
    /* §4.11 rule 3: packages/shared/** was deliberately removed from the remote Linux package. */
    expect(moved).not.toContain('gxserver-linux-x64');
    expect(moved).not.toContain('gxserver-linux-arm64');
    /* §4.5: the mobile submodule is self-contained. */
    expect(moved).not.toContain('android');
  });

  test('tracks submodule pins through gitlinks without a checkout', () => {
    const before = fingerprintsAt(repo.commit('checkpoint'));
    repo.setGitlink('apps/mobile/app', '1111111111111111111111111111111111111111');
    const after = fingerprintsAt(repo.commit('mobile pin bump'));
    const moved = changed(before, after);
    expect(moved).toEqual(['android']);
  });

  test('moves every desktop package, and nothing else, when a theme palette or the notices change', () => {
    const desktop = ['macos-arm64', 'linux-deb-x64', 'linux-rpm-x64', 'windows-x64', 'windows-arm64'];
    for (const [file, text] of [
      ['.dependencies/theme-presets/palettes/Ghostex Nord', 'background = #2e3440\n'],
      ['THIRD_PARTY_NOTICES.md', '# Third-party notices\n\nchanged\n'],
    ]) {
      const before = fingerprintsAt(repo.commit('checkpoint'));
      repo.write(file, text);
      const moved = changed(before, fingerprintsAt(repo.commit(`${file} change`)));
      for (const product of desktop) expect(moved).toContain(product);
      expect(moved).not.toContain('android');
      expect(moved).not.toContain('gxserver-linux-x64');
    }
  });

  test('propagates a gxserver change into every desktop product through composition', () => {
    const before = fingerprintsAt(repo.commit('checkpoint'));
    repo.setGitlink('.dependencies/zmx', '2222222222222222222222222222222222222222');
    const after = fingerprintsAt(repo.commit('zmx pin bump'));
    const moved = changed(before, after);
    for (const product of [
      'gxserver-linux-x64',
      'gxserver-linux-arm64',
      'gxserver-wsl-windows-x64',
      'gxserver-wsl-windows-arm64',
      'macos-arm64',
      'linux-deb-x64',
      'linux-rpm-x64',
      'windows-x64',
      'windows-arm64',
    ]) {
      expect(moved).toContain(product);
    }
    expect(moved).not.toContain('android');
  });

  test('moves macOS, Windows and Linux gxserver/desktop products when apps/tray-helper changes', () => {
    const before = fingerprintsAt(repo.commit('checkpoint'));
    repo.write('apps/tray-helper/src/main.rs', 'fn main() { /* changed */ }\n');
    const moved = changed(before, fingerprintsAt(repo.commit('tray-helper change')));
    for (const product of [
      'gxserver-linux-x64',
      'gxserver-linux-arm64',
      'gxserver-wsl-windows-x64',
      'gxserver-wsl-windows-arm64',
      'macos-arm64',
      'linux-deb-x64',
      'linux-deb-arm64',
      'windows-x64',
      'windows-arm64',
    ]) {
      expect(moved).toContain(product);
    }
    expect(moved).not.toContain('android');
    expect(moved).not.toContain('cef');
    expect(moved).not.toContain('code-server');

    const beforeTarget = fingerprintsAt(repo.commit('before tray target'));
    repo.write('apps/tray-helper/target/release/ghostex-tray', 'binary');
    expect(changed(beforeTarget, fingerprintsAt(repo.commit('tray target')))).toEqual([]);
  });

  test('ignores docs-only changes across every product', () => {
    const before = fingerprintsAt(repo.commit('checkpoint before docs'));
    repo.write('docs/release-notes-draft.md', '# Draft\n');
    expect(changed(before, fingerprintsAt(repo.commit('docs-only change')))).toEqual([]);
  });

  test('moves only the expected products for platform-specific and newly covered inputs', () => {
    const beforeWmx = fingerprintsAt(repo.commit('before wmx'));
    repo.setGitlink('.dependencies/wmx', '5555555555555555555555555555555555555555');
    expect(changed(beforeWmx, fingerprintsAt(repo.commit('wmx bump')))).toEqual(['windows-arm64', 'windows-x64']);

    const beforeDmg = fingerprintsAt(repo.commit('before dmg'));
    repo.write('tooling/release-gpui/dmg/background.tiff', 'tiff bytes');
    expect(changed(beforeDmg, fingerprintsAt(repo.commit('dmg art change')))).toEqual(['macos-arm64']);

    const beforeAccesskit = fingerprintsAt(repo.commit('before accesskit'));
    repo.write('.dependencies/accesskit_macos/src/lib.rs', '// macOS only\n');
    expect(changed(beforeAccesskit, fingerprintsAt(repo.commit('accesskit_macos change')))).toEqual(['macos-arm64']);

    const beforeFonts = fingerprintsAt(repo.commit('before app-fonts'));
    repo.write('.dependencies/app-fonts/inter/Inter-Regular.ttf', 'font bytes');
    const movedFonts = changed(beforeFonts, fingerprintsAt(repo.commit('app-fonts change')));
    expect(movedFonts).toContain('macos-arm64');
    expect(movedFonts).toContain('windows-x64');
    expect(movedFonts).toContain('linux-deb-x64');
    expect(movedFonts).not.toContain('gxserver-linux-x64');
    expect(movedFonts).not.toContain('android');

    const beforeI18n = fingerprintsAt(repo.commit('before i18n'));
    repo.write('packages/i18n/src/lib.rs', 'pub fn t() {}\n');
    const movedI18n = changed(beforeI18n, fingerprintsAt(repo.commit('i18n change')));
    expect(movedI18n).toContain('macos-arm64');
    expect(movedI18n).toContain('windows-x64');
    expect(movedI18n).toContain('linux-deb-x64');
    expect(movedI18n).toContain('gxserver-linux-x64');
    expect(movedI18n).toContain('android');

    const beforeWasm = fingerprintsAt(repo.commit('before gx-chat-wasm'));
    repo.write('packages/gx-chat-wasm/src/lib.rs', 'pub fn wasm() {}\n');
    expect(changed(beforeWasm, fingerprintsAt(repo.commit('gx-chat-wasm change')))).toEqual(['android']);
  });

  test('propagates a cef-rs pin change into the cef node and every desktop product', () => {
    const before = fingerprintsAt(repo.commit('checkpoint'));
    repo.setGitlink('.dependencies/cef-rs', '3333333333333333333333333333333333333333');
    const after = fingerprintsAt(repo.commit('cef pin bump'));
    const moved = changed(before, after);
    expect(moved).toContain('cef');
    expect(moved).toContain('macos-arm64');
    expect(moved).toContain('windows-x64');
    expect(moved).toContain('linux-deb-x64');
    expect(moved).not.toContain('android');
    expect(moved).not.toContain('gxserver-linux-x64');
  });

  test('propagates a code-server pin change into every desktop package', () => {
    const before = fingerprintsAt(repo.commit('checkpoint'));
    repo.setGitlink('.dependencies/code-server', '4444444444444444444444444444444444444444');
    const after = fingerprintsAt(repo.commit('code-server pin bump'));
    const moved = changed(before, after);
    expect(moved).toContain('code-server');
    expect(moved).toContain('macos-arm64');
    expect(moved).toContain('windows-x64');
    expect(moved).toContain('windows-arm64');
    /* §4.11 rule 6: Linux stages code-server for the on-demand Source runtime. */
    expect(moved).toContain('linux-deb-x64');
    expect(moved).toContain('linux-rpm-x64');
    expect(moved).toContain('linux-tar-x64');
    expect(moved).toContain('linux-appimage-x64');
  });

  test('a package.json version bump alone changes nothing', () => {
    const head = repo.commit('checkpoint');
    const before = fingerprintsAt(head, { version: '7.7.0' });
    repo.write(
      'package.json',
      `${JSON.stringify(
        {
          dependencies: { react: '19.0.0' },
          devDependencies: { vitest: '3.0.0' },
          name: 'ghostex',
          packageManager: 'bun@1.4.0',
          private: true,
          scripts: { 'release:test': 'vitest run --config tooling/release-gpui/vitest.release.config.ts' },
          version: '7.8.0',
        },
        null,
        2
      )}\n`
    );
    const after = fingerprintsAt(repo.commit('version bump'), { version: '7.7.0' });
    expect(changed(before, after)).toEqual([]);
  });

  test('a release version bump moves version-stamped products only', () => {
    const head = repo.commit('checkpoint');
    const atOldVersion = fingerprintsAt(head, { version: '7.7.0' });
    const atNewVersion = fingerprintsAt(head, { version: '7.8.0' });
    expect(changed(atOldVersion, atNewVersion)).toEqual([
      'gxserver-wsl-windows-arm64',
      'gxserver-wsl-windows-x64',
      'linux-appimage-arm64',
      'linux-appimage-x64',
      'linux-deb-arm64',
      'linux-deb-x64',
      'linux-rpm-arm64',
      'linux-rpm-x64',
      'linux-tar-arm64',
      'linux-tar-x64',
      'macos-arm64',
      'windows-arm64',
      'windows-x64',
    ]);
  });

  test('a package.json script change does move every product', () => {
    const before = fingerprintsAt(repo.commit('checkpoint'));
    repo.write(
      'package.json',
      `${JSON.stringify(
        {
          dependencies: { react: '19.0.0' },
          devDependencies: { vitest: '3.0.0' },
          name: 'ghostex',
          packageManager: 'bun@1.4.0',
          private: true,
          scripts: {
            'release:test': 'vitest run --config tooling/release-gpui/vitest.release.config.ts',
            'release:plan': 'node x.mjs',
          },
          version: '7.8.0',
        },
        null,
        2
      )}\n`
    );
    const after = fingerprintsAt(repo.commit('script change'));
    for (const product of ['android', 'macos-arm64', 'gxserver-linux-x64']) {
      expect(changed(before, after)).toContain(product);
    }
  });

  test('signing mode and Sparkle scope are fingerprint values', () => {
    const head = repo.commit('checkpoint');
    const unsigned = fingerprintsAt(head, { scope: defaultScope({ signWindows: false }) });
    const signed = fingerprintsAt(head, { scope: defaultScope({ signWindows: true }) });
    expect(changed(unsigned, signed)).toEqual(['windows-arm64', 'windows-x64']);

    const withSparkle = fingerprintsAt(head, { scope: defaultScope({ updateSparkle: true }) });
    const withoutSparkle = fingerprintsAt(head, { scope: defaultScope({ updateSparkle: false }) });
    expect(changed(withSparkle, withoutSparkle)).toEqual(['macos-arm64']);
  });
});

describe('fingerprint helpers', () => {
  test('normalizes pathspec sugar and refuses unsupported globs', () => {
    expect(normalizePathspec('apps/desktop/**')).toEqual({ negative: false, prefix: 'apps/desktop' });
    expect(normalizePathspec(':(exclude)apps/desktop/target')).toEqual({
      negative: true,
      prefix: 'apps/desktop/target',
    });
    expect(() => normalizePathspec('apps/desktop/**/*.rs')).toThrow(/Unsupported glob/u);
  });

  test('parses ls-tree records including gitlinks', () => {
    const NUL = String.fromCharCode(0);
    const output = `100644 blob abc\tpackage.json${NUL}160000 commit def\tmobile${NUL}`;
    expect(parseTreeEntries(output)).toEqual([
      { mode: '160000', objectId: 'def', path: 'mobile', type: 'commit' },
      { mode: '100644', objectId: 'abc', path: 'package.json', type: 'blob' },
    ]);
  });

  test('projects package.json without its version', () => {
    const withVersion = projectPackageJson(Buffer.from(JSON.stringify({ scripts: { a: 'b' }, version: '1.0.0' })));
    const withOther = projectPackageJson(Buffer.from(JSON.stringify({ scripts: { a: 'b' }, version: '2.0.0' })));
    expect(withVersion).toBe(withOther);
    expect(withVersion).not.toContain('1.0.0');
  });

  test('explains which declared inputs moved', () => {
    const current = {
      composed: { 'gxserver-linux-x64': 'aa' },
      paths: [
        { digest: '1', entryCount: 1, pathspec: 'apps/desktop/**' },
        { digest: '2', entryCount: 1, pathspec: 'packages/shared/**' },
      ],
      values: { zig: '0.17.1' },
    };
    const baseline = {
      composed: { 'gxserver-linux-x64': 'bb' },
      paths: [
        { digest: '1', entryCount: 1, pathspec: 'apps/desktop/**' },
        { digest: '9', entryCount: 1, pathspec: 'packages/shared/**' },
      ],
      values: { zig: '0.15.2' },
    };
    const difference = explainFingerprintDifference(current, baseline);
    expect(difference).toEqual({
      composed: ['gxserver-linux-x64'],
      paths: ['packages/shared/**'],
      values: ['zig'],
    });
    expect(describeFingerprintDifference(difference)).toBe(
      'packages/shared/**; values zig; embedded gxserver-linux-x64'
    );
  });
});
