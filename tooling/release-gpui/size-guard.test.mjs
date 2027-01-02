import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { afterEach, describe, expect, test } from 'vitest';

import { PRODUCT_IDS, productDefinition } from './product-inputs.mjs';
import {
  canonicalDownloadKey,
  evaluateArtifactSize,
  evaluateReleaseSizes,
  fetchPreviousStableReleaseAssets,
  findRepeatedBlocks,
  loadSizeBudgets,
  validateSizeBudgets,
} from './size-guard.mjs';

const scriptPath = path.join(path.dirname(fileURLToPath(import.meta.url)), 'size-guard.mjs');
const scratchDirs = [];
afterEach(() => {
  for (const dir of scratchDirs.splice(0)) rmSync(dir, { force: true, recursive: true });
});

describe('release size budgets contract', () => {
  test('size-budgets.json is valid and covers every downloadable release artifact', () => {
    const budgets = loadSizeBudgets();
    const version = '14.3.0';
    for (const productId of PRODUCT_IDS) {
      const def = productDefinition(productId);
      const allNames = [...def.artifacts(version), ...(def.optionalArtifacts?.(version) ?? [])];
      for (const name of allNames) {
        const key = canonicalDownloadKey(name);
        if (!key) continue;
        expect(budgets.ceilings[key], `${productId} artifact ${name} (${key}) missing ceiling`).toBeDefined();
        expect(budgets.ceilings[key].maxBytes).toBeGreaterThan(0);
      }
    }
  });

  test('maps versioned download filenames to canonical keys and ignores metadata sidecars', () => {
    expect(canonicalDownloadKey('ghostex-14.2.0-arm64.dmg')).toBe('macos-arm64.dmg');
    expect(canonicalDownloadKey('ghostex-14.2.0-windows-x64.exe')).toBe('windows-x64.exe');
    expect(canonicalDownloadKey('Ghostex-14.2.0-win-arm64-stable-full.nupkg')).toBe('windows-arm64-full.nupkg');
    expect(canonicalDownloadKey('Ghostex-14.2.0-win-x64-stable-delta.nupkg')).toBe('windows-x64-delta.nupkg');
    expect(canonicalDownloadKey('ghostex_14.2.0_amd64.deb')).toBe('linux-deb-x64');
    expect(canonicalDownloadKey('ghostex_14.2.0_arm64.deb')).toBe('linux-deb-arm64');
    expect(canonicalDownloadKey('ghostex-14.2.0-1.x86_64.rpm')).toBe('linux-rpm-x64');
    expect(canonicalDownloadKey('ghostex-14.2.0-1.aarch64.rpm')).toBe('linux-rpm-arm64');
    expect(canonicalDownloadKey('ghostex-14.2.0-linux-x64.tar.zst')).toBe('linux-tar-x64');
    expect(canonicalDownloadKey('ghostex-14.2.0-linux-arm64.AppImage')).toBe('linux-appimage-arm64');
    expect(canonicalDownloadKey('gxserver-linux-x64.tar.gz')).toBe('gxserver-linux-x64.tar.gz');
    expect(canonicalDownloadKey('gxserver-linux-arm64.tar.xz')).toBe('gxserver-linux-arm64.tar.xz');
    expect(canonicalDownloadKey('gxserver-wsl-windows-x64.zip')).toBe('gxserver-wsl-windows-x64.zip');
    expect(canonicalDownloadKey('ghostex-android.apk')).toBe('android.apk');

    expect(canonicalDownloadKey('ghostex-14.2.0-linux-x64.AppImage.zsync')).toBeNull();
    expect(canonicalDownloadKey('releases.win-x64-stable.json')).toBeNull();
    expect(canonicalDownloadKey('assets.win-x64-stable.json')).toBeNull();
    expect(canonicalDownloadKey('RELEASES-win-x64-stable')).toBeNull();
    expect(canonicalDownloadKey('release-provenance-14.2.0.json')).toBeNull();
  });

  test('rejects short or unversioned growthOverrides in budgets validation', () => {
    const valid = loadSizeBudgets();
    expect(() =>
      validateSizeBudgets({
        ...valid,
        growthOverrides: { '14.3.0': { 'macos-arm64.dmg': 'too short' } },
      })
    ).toThrow(/at least 10 characters/u);
    expect(() =>
      validateSizeBudgets({
        ...valid,
        growthOverrides: { latest: { 'macos-arm64.dmg': 'A detailed explanation for growth.' } },
      })
    ).toThrow(/MAJOR\.MINOR\.PATCH/u);
  });
});

describe('size guard evaluation', () => {
  const baseBudgets = {
    schemaVersion: 1,
    maxGrowthBytes: 2_000_000,
    ceilings: {
      'macos-arm64.dmg': { maxBytes: 105_000_000 },
      'windows-x64-delta.nupkg': { maxBytes: 125_000_000, checkGrowth: false },
      'gxserver-linux-x64.tar.xz': { maxBytes: 60_000_000 },
    },
    growthOverrides: {},
  };

  test('passes when under ceiling and within the 2 MB growth limit', () => {
    const evaluated = evaluateReleaseSizes({
      artifacts: [
        { name: 'ghostex-14.3.0-arm64.dmg', size: 101_000_000 },
        { name: 'gxserver-linux-x64.tar.xz', size: 51_600_000 },
      ],
      budgets: baseBudgets,
      previousAssets: [{ name: 'ghostex-14.2.0-arm64.dmg', size: 99_393_696 }],
      previousTag: 'v14.2.0',
      version: '14.3.0',
    });
    expect(evaluated.ok).toBe(true);
    expect(evaluated.violations).toEqual([]);
    expect(evaluated.report).toContain('+1.61 MB');
    expect(evaluated.report).toContain('| new |');
  });

  test('fails when an artifact exceeds its absolute ceiling', () => {
    const res = evaluateArtifactSize({
      budgets: baseBudgets,
      name: 'ghostex-14.3.0-arm64.dmg',
      size: 106_000_000,
      version: '14.3.0',
    });
    expect(res.violations).toHaveLength(1);
    expect(res.violations[0]).toMatch(/exceeding its 105\.00 MB ceiling/u);
  });

  test('fails when an artifact grows by more than 2 MB without a written reason', () => {
    const evaluated = evaluateReleaseSizes({
      artifacts: [{ name: 'ghostex-14.3.0-arm64.dmg', size: 101_500_000 }],
      budgets: baseBudgets,
      previousAssets: [{ name: 'ghostex-14.2.0-arm64.dmg', size: 99_393_696 }],
      previousTag: 'v14.2.0',
      version: '14.3.0',
    });
    expect(evaluated.ok).toBe(false);
    expect(evaluated.violations[0]).toMatch(/grew by \+2\.11 MB.*exceeding the 2\.00 MB per-release growth limit/u);
  });

  test('allows >2 MB growth only when a version-matching written reason or env reason is supplied', () => {
    const withVersionOverride = {
      ...baseBudgets,
      growthOverrides: {
        '14.3.0': { 'macos-arm64.dmg': 'Bundled updated ICU tables for new locale support' },
      },
    };
    const ok = evaluateReleaseSizes({
      artifacts: [{ name: 'ghostex-14.3.0-arm64.dmg', size: 102_500_000 }],
      budgets: withVersionOverride,
      previousAssets: [{ name: 'ghostex-14.2.0-arm64.dmg', size: 99_393_696 }],
      previousTag: 'v14.2.0',
      version: '14.3.0',
    });
    expect(ok.ok).toBe(true);
    expect(ok.report).toContain('Bundled updated ICU tables');

    const nextVersionFails = evaluateReleaseSizes({
      artifacts: [{ name: 'ghostex-14.4.0-arm64.dmg', size: 102_500_000 }],
      budgets: withVersionOverride,
      previousAssets: [{ name: 'ghostex-14.3.0-arm64.dmg', size: 99_393_696 }],
      previousTag: 'v14.3.0',
      version: '14.4.0',
    });
    expect(nextVersionFails.ok).toBe(false);

    const envOverrideOk = evaluateReleaseSizes({
      artifacts: [{ name: 'ghostex-14.4.0-arm64.dmg', size: 102_500_000 }],
      budgets: baseBudgets,
      envReason: 'Temporary growth during migration tracked in issue #999',
      previousAssets: [{ name: 'ghostex-14.3.0-arm64.dmg', size: 99_393_696 }],
      previousTag: 'v14.3.0',
      version: '14.4.0',
    });
    expect(envOverrideOk.ok).toBe(true);
  });

  test('skips growth comparison for delta.nupkg while still enforcing its ceiling', () => {
    const ok = evaluateReleaseSizes({
      artifacts: [{ name: 'Ghostex-14.3.0-win-x64-stable-delta.nupkg', size: 115_000_000 }],
      budgets: baseBudgets,
      previousAssets: [{ name: 'Ghostex-14.2.0-win-x64-stable-delta.nupkg', size: 5_000_000 }],
      previousTag: 'v14.2.0',
      version: '14.3.0',
    });
    expect(ok.ok).toBe(true);

    const overCeiling = evaluateReleaseSizes({
      artifacts: [{ name: 'Ghostex-14.3.0-win-x64-stable-delta.nupkg', size: 126_000_000 }],
      budgets: baseBudgets,
      previousAssets: [{ name: 'Ghostex-14.2.0-win-x64-stable-delta.nupkg', size: 5_000_000 }],
      previousTag: 'v14.2.0',
      version: '14.3.0',
    });
    expect(overCeiling.ok).toBe(false);
    expect(overCeiling.violations[0]).toMatch(/ceiling/u);
  });

  test('fetchPreviousStableReleaseAssets ignores drafts, prereleases, and the current tag', () => {
    const prev = fetchPreviousStableReleaseAssets({
      currentVersion: '14.3.0',
      gh: () => ({
        status: 0,
        stdout: JSON.stringify([
          { tag_name: 'v14.3.0', draft: false, prerelease: false, assets: [] },
          { tag_name: 'v14.2.1-nightly', draft: false, prerelease: true, assets: [] },
          { tag_name: 'v14.2.0', draft: true, prerelease: false, assets: [] },
          {
            tag_name: 'v14.1.0',
            draft: false,
            prerelease: false,
            assets: [{ name: 'ghostex-14.1.0-arm64.dmg', size: 89_720_000 }],
          },
        ]),
      }),
    });
    expect(prev).toEqual({
      tag: 'v14.1.0',
      assets: [{ name: 'ghostex-14.1.0-arm64.dmg', size: 89_720_000 }],
    });
  });

  test('CLI check-file enforces ceilings on disk', () => {
    const dir = mkdtempSync(path.join(tmpdir(), 'ghostex-size-guard-'));
    scratchDirs.push(dir);
    const tinyBudgets = path.join(dir, 'budgets.json');
    writeFileSync(
      tinyBudgets,
      JSON.stringify({
        schemaVersion: 1,
        maxGrowthBytes: 2_000_000,
        ceilings: { 'linux-deb-x64': { maxBytes: 16 } },
        growthOverrides: {},
      })
    );
    const okFile = path.join(dir, 'ghostex_14.3.0_amd64.deb');
    writeFileSync(okFile, '0123456789');
    const stdout = execFileSync(process.execPath, [scriptPath, 'check-file', okFile, '--budgets', tinyBudgets], {
      encoding: 'utf8',
    });
    expect(stdout).toContain('Release size budget OK');

    writeFileSync(okFile, '01234567890123456789');
    expect(() =>
      execFileSync(process.execPath, [scriptPath, 'check-file', okFile, '--budgets', tinyBudgets], {
        stdio: 'pipe',
      })
    ).toThrow();
  });
});

describe('repeated data in a program', () => {
  // The same bytes on every run, and as varied as a font's.
  const varied = (seed, size) => {
    const parts = [];
    for (let i = 0; i * 32 < size; i += 1) parts.push(createHash('sha256').update(`${seed} ${i}`).digest());
    return Buffer.concat(parts).subarray(0, size);
  };
  const font = varied('font', 150_000);
  const icon = varied('icon', 60_000);
  const padding = Buffer.alloc(200_000);

  test('finds whole copies at any address, and leaves small ones and padding alone', () => {
    const between = varied('between', 70_003);
    const program = Buffer.concat([varied('code', 300_001), font, icon, between, font, padding, icon, padding, font]);
    expect(findRepeatedBlocks(program)).toEqual([
      { firstOffset: 300_001, offset: 300_001 + 150_000 + 60_000 + 70_003, size: 150_000 },
      { firstOffset: 300_001, offset: program.length - 150_000, size: 150_000 },
    ]);
  });

  test('data in a steady pattern is not counted twice', () => {
    const period = varied('period', 99_000);
    const blocks = findRepeatedBlocks(Buffer.concat([varied('code', 300_001), ...Array(8).fill(period)]));
    expect(blocks).not.toEqual([]);
    for (const { firstOffset, offset, size } of blocks) expect(firstOffset + size).toBeLessThanOrEqual(offset);
  });

  test('CLI check-repeats names what repeats and never fails', () => {
    const dir = mkdtempSync(path.join(tmpdir(), 'ghostex-size-guard-'));
    scratchDirs.push(dir);
    const program = path.join(dir, 'ghostex-gpui-runtime');
    const check = () => execFileSync(process.execPath, [scriptPath, 'check-repeats', program], { encoding: 'utf8' });

    writeFileSync(program, Buffer.concat([font, icon, icon]));
    expect(check()).toContain('Repeated data OK');

    writeFileSync(program, Buffer.concat([font, icon, font]));
    expect(check()).toContain('0.15 MB at 0x33450, first at 0x0');
    expect(check()).toContain('::warning title=Repeated data in ghostex-gpui-runtime::0.15 MB');
  });
});
