import { execFileSync } from 'node:child_process';
import { existsSync, readdirSync, readFileSync } from 'node:fs';
import path from 'node:path';
import { describe, expect, test } from 'vitest';
import {
  CODE_SERVER_IDENTITY_REVISION,
  COMPONENT_IDS,
  IGNORED_FOR_RELEASE,
  NODES,
  PRODUCT_IDS,
  TOOLCHAIN,
  componentPlatformRequirements,
  nodeIdsInDependencyOrder,
  nodePathspecs,
  nodeValues,
  productDefinition,
  validateProductGraph,
} from './product-inputs.mjs';
import { createGitTreeReader, normalizePathspec } from './fingerprint.mjs';
import { defaultScope } from './product-inputs.mjs';
import { CODE_SERVER_COMPONENT_IDENTITY_REVISION } from './code-server-component-identity.mjs';
import { computePlan } from './plan.mjs';
import { THREADED_PLAN_WARN_BYTES, compactPlanForThreading } from './plan-cli.mjs';
import { componentTagStateFixture, releaseBaselineFromPlan } from './plan-test-fixtures.mjs';

const reader = createGitTreeReader({ repoRoot: process.cwd() });
const entries = reader.listTree('HEAD');
const trackedPaths = new Set(entries.map((entry) => entry.path));
const topLevelPaths = execFileSync('git', ['ls-tree', 'HEAD', '--name-only'], { encoding: 'utf8' })
  .split('\n')
  .map((line) => line.trim())
  .filter(Boolean);

function positivePathspecs() {
  const result = [];
  for (const nodeId of Object.keys(NODES)) {
    const declarations = [...nodePathspecs(nodeId), ...(NODES[nodeId].identityRevisionPathspecs ?? [])];
    for (const declaration of declarations) {
      const { negative, prefix } = normalizePathspec(declaration.pathspec);
      if (!negative) result.push({ declaration, nodeId, prefix });
    }
  }
  return result;
}

/*
 * Resolution is checked against the working tree rather than `git ls-tree HEAD`
 * so a pathspec for a file that is added in this same change still resolves.
 * Coverage of tracked top-level paths still uses the committed tree.
 */
function resolves(prefix) {
  if (existsSync(prefix)) return true;
  for (const path of trackedPaths) {
    if (path === prefix || path.startsWith(`${prefix}/`)) return true;
  }
  return false;
}

describe('release product input map', () => {
  test('declares an acyclic composition graph with one scope flag per product', () => {
    expect(validateProductGraph()).toBe(true);
    const order = nodeIdsInDependencyOrder();
    for (const nodeId of order) {
      for (const child of NODES[nodeId].composedFrom ?? []) {
        expect(order.indexOf(child)).toBeLessThan(order.indexOf(nodeId));
      }
    }
  });

  test('covers exactly the published release platforms', () => {
    expect(PRODUCT_IDS).toEqual([
      'gxserver-linux-x64',
      'gxserver-linux-arm64',
      'android',
      'linux-deb-x64',
      'linux-rpm-x64',
      'linux-tar-x64',
      'linux-appimage-x64',
      'linux-deb-arm64',
      'linux-rpm-arm64',
      'linux-tar-arm64',
      'linux-appimage-arm64',
      'windows-x64',
      'windows-arm64',
      'gxserver-wsl-windows-x64',
      'gxserver-wsl-windows-arm64',
      'macos-arm64',
    ]);
    expect([...COMPONENT_IDS].sort()).toEqual(['cef', 'code-server']);
  });

  test('matches the publisher artifact-name contract', () => {
    const version = '7.8.0';
    expect(productDefinition('macos-arm64').artifacts(version)).toEqual(['ghostex-7.8.0-arm64.dmg']);
    expect(productDefinition('linux-deb-x64').artifacts(version)).toEqual(['ghostex_7.8.0_amd64.deb']);
    expect(productDefinition('linux-rpm-x64').artifacts(version)).toEqual(['ghostex-7.8.0-1.x86_64.rpm']);
    expect(productDefinition('linux-tar-x64').artifacts(version)).toEqual(['ghostex-7.8.0-linux-x64.tar.zst']);
    expect(productDefinition('linux-deb-arm64').artifacts(version)).toEqual(['ghostex_7.8.0_arm64.deb']);
    expect(productDefinition('linux-rpm-arm64').artifacts(version)).toEqual(['ghostex-7.8.0-1.aarch64.rpm']);
    expect(productDefinition('linux-tar-arm64').artifacts(version)).toEqual(['ghostex-7.8.0-linux-arm64.tar.zst']);
    expect(productDefinition('linux-appimage-x64').artifacts(version)).toEqual([
      'ghostex-7.8.0-linux-x64.AppImage',
      'ghostex-7.8.0-linux-x64.AppImage.zsync',
    ]);
    expect(productDefinition('linux-appimage-arm64').artifacts(version)).toEqual([
      'ghostex-7.8.0-linux-arm64.AppImage',
      'ghostex-7.8.0-linux-arm64.AppImage.zsync',
    ]);
    expect(productDefinition('android').artifacts(version)).toEqual(['ghostex-android.apk']);
    expect(productDefinition('gxserver-linux-x64').artifacts(version)).toEqual([
      'gxserver-linux-x64.tar.gz',
      'gxserver-linux-x64.tar.xz',
    ]);
    expect(productDefinition('gxserver-linux-arm64').artifacts(version)).toEqual([
      'gxserver-linux-arm64.tar.gz',
      'gxserver-linux-arm64.tar.xz',
    ]);
    expect(productDefinition('gxserver-wsl-windows-x64').artifacts(version)).toEqual(['gxserver-wsl-windows-x64.zip']);
    expect(productDefinition('windows-x64').artifacts(version)).toEqual([
      'ghostex-7.8.0-windows-x64.exe',
      'releases.win-x64-stable.json',
      'Ghostex-7.8.0-win-x64-stable-full.nupkg',
    ]);
  });

  test('every declared pathspec resolves in the current checkout', () => {
    const unresolved = positivePathspecs()
      .filter(({ declaration, prefix }) => !declaration.allowMissing && !resolves(prefix))
      .map(({ nodeId, declaration }) => `${nodeId}: ${declaration.pathspec}`);
    expect(unresolved).toEqual([]);
  });

  test('documents every pathspec that is allowed to be missing', () => {
    const allowed = positivePathspecs()
      .filter(({ declaration }) => declaration.allowMissing)
      .map(({ declaration }) => declaration.pathspec)
      .sort();
    /*
     * One legitimately-absent pathspec lives inside the code-server gitlink, so
     * it can never appear in this repository's tree. components.json was deleted
     * on 2026-11-06 and stays declared until the next fingerprint revision bump
     * (see product-inputs.mjs). The workflow files the rewiring workstream
     * created now exist and are required.
     */
    expect([...new Set(allowed)]).toEqual(['.dependencies/code-server/.node-version', 'components.json']);
  });

  test('uses only supported pathspec syntax', () => {
    for (const nodeId of Object.keys(NODES)) {
      for (const declaration of nodePathspecs(nodeId)) {
        expect(() => normalizePathspec(declaration.pathspec)).not.toThrow();
      }
    }
  });

  test('claims or explicitly ignores every tracked top-level path', () => {
    const prefixes = positivePathspecs().map(({ prefix }) => prefix);
    const ignored = new Set(IGNORED_FOR_RELEASE.map((entry) => entry.path));
    const unclassified = topLevelPaths.filter((topLevel) => {
      if (ignored.has(topLevel)) return false;
      return !prefixes.some((prefix) => prefix === topLevel || prefix.startsWith(`${topLevel}/`));
    });
    expect(unclassified).toEqual([]);
    for (const entry of IGNORED_FOR_RELEASE) {
      expect(entry.why.length).toBeGreaterThan(10);
    }
  });

  test('keeps every ignored path genuinely tracked and unclaimed', () => {
    const prefixes = positivePathspecs().map(({ prefix }) => prefix);
    for (const entry of IGNORED_FOR_RELEASE) {
      const claimed = prefixes.some((prefix) => prefix === entry.path || prefix.startsWith(`${entry.path}/`));
      expect({ claimed, path: entry.path }).toEqual({ claimed: false, path: entry.path });
    }
  });

  const nodeCovers = (nodeId, targetPath, seen = new Set()) => {
    if (seen.has(nodeId)) return false;
    seen.add(nodeId);
    const parsed = nodePathspecs(nodeId).map((declaration) => normalizePathspec(declaration.pathspec));
    const excluded = parsed
      .filter((spec) => spec.negative)
      .some((spec) => targetPath === spec.prefix || targetPath.startsWith(`${spec.prefix}/`));
    const matchedOwn =
      !excluded &&
      parsed
        .filter((spec) => !spec.negative)
        .some((spec) => targetPath === spec.prefix || targetPath.startsWith(`${spec.prefix}/`));
    if (matchedOwn) return true;
    return (NODES[nodeId].composedFrom ?? []).some((child) => nodeCovers(child, targetPath, seen));
  };

  test('claims or explicitly ignores every tracked apps/* and packages/* directory', () => {
    const ignored = new Set(IGNORED_FOR_RELEASE.map((entry) => entry.path));
    const subdirs = new Set();
    for (const entryPath of trackedPaths) {
      const parts = entryPath.split('/');
      if ((parts[0] === 'apps' || parts[0] === 'packages') && parts.length >= 2) {
        subdirs.add(`${parts[0]}/${parts[1]}`);
      }
    }
    const unclassified = [...subdirs].sort().filter((dir) => {
      if (ignored.has(dir)) return false;
      const filesInDir = entries.filter((entry) => entry.path === dir || entry.path.startsWith(`${dir}/`));
      return !PRODUCT_IDS.some((productId) => filesInDir.some((entry) => nodeCovers(productId, entry.path)));
    });
    expect(unclassified).toEqual([]);
  });

  /*
   * Prevents a repeat of missing bundled crates/helpers (e.g. apps/tray-helper, workspace
   * crates under packages/ or vendored crates under .dependencies/): every shipped Rust crate
   * and its transitive local Cargo path dependencies must be covered by the products that build
   * or seal it (directly or via composedFrom).
   */
  test('covers every shipped Rust crate and its transitive local Cargo path dependencies', () => {
    const splitTopLevel = (expr) => {
      const parts = [];
      let depth = 0;
      let start = 0;
      for (let i = 0; i < expr.length; i += 1) {
        if (expr[i] === '(') depth += 1;
        else if (expr[i] === ')') depth -= 1;
        else if (expr[i] === ',' && depth === 0) {
          parts.push(expr.slice(start, i).trim());
          start = i + 1;
        }
      }
      parts.push(expr.slice(start).trim());
      return parts.filter(Boolean);
    };

    const cfgMatchesOs = (rawExpr, os) => {
      const expr = rawExpr.trim();
      if (expr.startsWith('not(') && expr.endsWith(')')) {
        const inner = expr.slice(4, -1).trim();
        if (!/\b(target_os|windows|unix)\b/u.test(inner)) return true;
        return !cfgMatchesOs(inner, os);
      }
      if (expr.startsWith('any(') && expr.endsWith(')')) {
        return splitTopLevel(expr.slice(4, -1)).some((part) => cfgMatchesOs(part, os));
      }
      if (expr.startsWith('all(') && expr.endsWith(')')) {
        return splitTopLevel(expr.slice(4, -1)).every((part) => cfgMatchesOs(part, os));
      }
      const targetOs = /^target_os\s*=\s*"([^"]+)"$/u.exec(expr);
      if (targetOs) return targetOs[1] === os;
      if (expr === 'windows') return os === 'windows';
      if (expr === 'unix') return os === 'macos' || os === 'linux' || os === 'android';
      return true;
    };

    const workspaceDepsCache = new Map();
    const parseWorkspaceDeps = (manifestDir) => {
      if (workspaceDepsCache.has(manifestDir)) return workspaceDepsCache.get(manifestDir);
      const manifestPath = `${manifestDir}/Cargo.toml`;
      const map = new Map();
      if (existsSync(manifestPath)) {
        let inWorkspaceDeps = false;
        for (const rawLine of readFileSync(manifestPath, 'utf8').split('\n')) {
          const line = rawLine.replace(/#.*$/u, '').trim();
          if (!line) continue;
          if (line.startsWith('[')) {
            inWorkspaceDeps = line === '[workspace.dependencies]';
            continue;
          }
          if (!inWorkspaceDeps) continue;
          const match = /^([A-Za-z0-9_-]+)\s*=\s*\{[^}]*\bpath\s*=\s*"([^"]+)"/u.exec(line);
          if (match) map.set(match[1], path.posix.normalize(path.posix.join(manifestDir, match[2])));
        }
      }
      workspaceDepsCache.set(manifestDir, map);
      return map;
    };

    const nearestWorkspaceDeps = (crateDir) => {
      let current = crateDir;
      while (current && current !== '.') {
        const map = parseWorkspaceDeps(current);
        if (map.size > 0) return map;
        const parent = path.posix.dirname(current);
        if (parent === current) break;
        current = parent;
      }
      return new Map();
    };

    /* [patch.crates-io] is global in Cargo.toml, so OS-only patched crates are scoped here. */
    const patchOnlyOs = new Map([['accesskit_macos', new Set(['macos'])]]);

    const directLocalDeps = (crateDir, os) => {
      const manifestPath = `${crateDir}/Cargo.toml`;
      if (!existsSync(manifestPath)) return [];
      const workspaceDeps = nearestWorkspaceDeps(crateDir);
      const deps = new Set();
      let sectionKind = 'inactive';
      for (const rawLine of readFileSync(manifestPath, 'utf8').split('\n')) {
        const line = rawLine.replace(/#.*$/u, '').trim();
        if (!line) continue;
        if (line.startsWith('[')) {
          if (line === '[dependencies]' || line === '[build-dependencies]') {
            sectionKind = 'deps';
          } else if (line.startsWith('[patch.')) {
            sectionKind = 'patch';
          } else {
            const targetMatch = /^\[target\.'cfg\((.+)\)'\.(?:dependencies|build-dependencies)\]$/u.exec(line);
            sectionKind = targetMatch && cfgMatchesOs(targetMatch[1], os) ? 'deps' : 'inactive';
          }
          continue;
        }
        if (sectionKind === 'inactive') continue;
        const nameMatch = /^([A-Za-z0-9_-]+)\s*=/u.exec(line);
        if (sectionKind === 'patch' && nameMatch && patchOnlyOs.has(nameMatch[1])) {
          if (!patchOnlyOs.get(nameMatch[1]).has(os)) continue;
        }
        const pathMatch = /\bpath\s*=\s*"([^"]+)"/u.exec(line);
        if (pathMatch) {
          deps.add(path.posix.normalize(path.posix.join(crateDir, pathMatch[1])));
          continue;
        }
        const wsMatch = /^([A-Za-z0-9_-]+)\s*=\s*\{[^}]*\bworkspace\s*=\s*true\b/u.exec(line);
        if (wsMatch && workspaceDeps.has(wsMatch[1])) deps.add(workspaceDeps.get(wsMatch[1]));
      }
      return [...deps];
    };

    const transitiveCache = new Map();
    const transitiveLocalCrates = (rootCrateDir, os) => {
      const key = `${rootCrateDir}\0${os}`;
      if (transitiveCache.has(key)) return transitiveCache.get(key);
      const visited = new Set([rootCrateDir]);
      const queue = [rootCrateDir];
      while (queue.length > 0) {
        const current = queue.shift();
        for (const dep of directLocalDeps(current, os)) {
          if (visited.has(dep)) continue;
          visited.add(dep);
          queue.push(dep);
        }
      }
      const result = [...visited].sort();
      transitiveCache.set(key, result);
      return result;
    };

    const desktopProducts = PRODUCT_IDS.filter(
      (id) => id === 'macos-arm64' || id.startsWith('linux-') || id.startsWith('windows-')
    );
    const gxserverProducts = ['gxserver-linux-x64', 'gxserver-linux-arm64'];
    const windowsProducts = ['windows-x64', 'windows-arm64'];
    const shippedCrates = [
      { crateDir: 'apps/desktop', products: desktopProducts },
      { crateDir: 'server', products: [...gxserverProducts, 'macos-arm64', ...windowsProducts] },
      { crateDir: 'apps/tray-helper', products: [...gxserverProducts, ...desktopProducts] },
      { crateDir: 'apps/screen-helper', products: desktopProducts },
      { crateDir: 'apps/editor/desktop', products: windowsProducts },
      { crateDir: 'packages/video-convert', products: ['macos-arm64'] },
      { crateDir: 'tooling/code-grammars-common', products: desktopProducts },
      { crateDir: 'tooling/diagrams-maths', products: desktopProducts },
      { crateDir: 'tooling/code-grammars', products: desktopProducts },
      { crateDir: 'server/collab', products: desktopProducts },
      { crateDir: 'server/storage-scan', products: desktopProducts },
      { crateDir: 'packages/gx-chat-wasm', products: ['android'] },
    ];

    const missing = [];
    for (const { crateDir, products } of shippedCrates) {
      for (const productId of products) {
        const os = productDefinition(productId).platform.os;
        for (const dep of transitiveLocalCrates(crateDir, os)) {
          if (!nodeCovers(productId, dep)) missing.push(`${productId} (${crateDir} -> ${dep})`);
        }
      }
    }
    expect(missing).toEqual([]);
  });

  test('keeps a realistic threaded release plan (with baseline diff and components) below Linux 128 KiB env limit', () => {
    const sha = reader.resolve('HEAD');
    /* Cache blob reads (package.json projection) so git cat-file runs once across all 16 products. */
    const objectCache = new Map();
    const readObject = (objectId) => {
      if (!objectCache.has(objectId)) objectCache.set(objectId, reader.readObject(objectId));
      return objectCache.get(objectId);
    };
    /* Build the pre-PR baseline shape directly from product declarations instead of running computePlan twice. */
    const syntheticBaselinePlan = {
      products: Object.fromEntries(
        PRODUCT_IDS.map((productId) => {
          const positivePaths = nodePathspecs(productId)
            .filter((declaration) => !normalizePathspec(declaration.pathspec).negative)
            .map((declaration) => ({ digest: '1'.repeat(64), entryCount: 1, pathspec: declaration.pathspec }));
          const composed = Object.fromEntries(
            (NODES[productId].composedFrom ?? []).map((child) => [child, '0'.repeat(64)])
          );
          return [
            productId,
            {
              action: 'build',
              fingerprint: '0'.repeat(64),
              inputs: {
                composed,
                paths: [
                  ...positivePaths,
                  { digest: '2'.repeat(64), entryCount: 1, pathspec: 'packages/removed-example/**' },
                ],
                values: nodeValues(productId, { scope: defaultScope(), version: '14.0.0' }),
              },
            },
          ];
        })
      ),
    };
    /* Simulate a first release after a broad product-inputs change against 12 existing fp7 baselines. */
    const baselines = Array.from({ length: 12 }, (_, index) =>
      releaseBaselineFromPlan({ commit: sha, plan: syntheticBaselinePlan, seed: `b${index}`, version: `14.${index}.0` })
    );
    const plan = computePlan({
      baselines,
      componentIdentities: { cef: '158.0.6-g23f1736-chromium-158.0.8127.89', 'code-server': '390f119a145e-p2-abc' },
      componentTagState: componentTagStateFixture(),
      entries,
      isAncestor: () => true,
      readObject,
      scope: defaultScope(),
      sourceSha: sha,
      version: '15.1.0',
    });
    const envPayload = `GHOSTEX_RELEASE_PLAN=${JSON.stringify(compactPlanForThreading(plan))}\0`;
    expect(Buffer.byteLength(envPayload, 'utf8')).toBeLessThanOrEqual(THREADED_PLAN_WARN_BYTES);
  }, 60_000);

  test('encodes the cross-cutting invalidation rules', () => {
    const specs = (nodeId) => nodePathspecs(nodeId).map((declaration) => declaration.pathspec);
    for (const desktop of [
      'macos-arm64',
      'linux-deb-x64',
      'linux-rpm-x64',
      'linux-tar-x64',
      'linux-appimage-x64',
      'linux-deb-arm64',
      'linux-rpm-arm64',
      'linux-tar-arm64',
      'linux-appimage-arm64',
      'windows-x64',
      'windows-arm64',
    ]) {
      /* Rule 1: protocol coupling and the embedded gxserver payload. */
      expect(specs(desktop)).toContain('server/**');
      expect(specs(desktop)).toContain('apps/tray-helper/**');
      /* Rule 2: workspace Rust crates and shared React trees live under packages/** (minus Android-only WASM crates). */
      expect(specs(desktop)).toContain('packages/**');
      expect(specs(desktop)).toContain(':(exclude)packages/gx-chat-wasm');
      expect(specs(desktop)).toContain(':(exclude)packages/gx-chat-json');
      /* apps/desktop/** already covers apps/desktop/views/**, so it is not declared separately. */
      expect(specs(desktop)).toContain('apps/desktop/**');
      /* Rule 4: patched dependency gitlinks. */
      expect(specs(desktop)).toContain('.dependencies/cef-rs');
      /* Rule 10: the graph and manifest definitions invalidate everything. */
      expect(specs(desktop)).toContain('.github/workflows/release-gpui.yml');
      expect(specs(desktop)).toContain('tooling/release-gpui/common.sh');
    }
    /* Rule 3: packages/shared/** is deliberately absent from the remote Linux package. */
    expect(specs('gxserver-linux-x64')).not.toContain('packages/shared/**');
    expect(specs('gxserver-linux-arm64')).not.toContain('packages/shared/**');
    /* The remote Linux gxserver package also compiles and ships bin/ghostex-tray. */
    expect(specs('gxserver-linux-x64')).toContain('apps/tray-helper/**');
    expect(specs('gxserver-linux-arm64')).toContain('apps/tray-helper/**');
    expect(specs('android')).not.toContain('apps/tray-helper/**');
    /* Rule 5: a gxserver rebuild forces every desktop rebuild through composition. */
    expect(productDefinition('macos-arm64').composedFrom).toEqual([
      'gxserver-linux-x64',
      'gxserver-linux-arm64',
      'code-server',
      'cef',
    ]);
    expect(productDefinition('linux-deb-x64').composedFrom).toEqual(['gxserver-linux-x64', 'code-server', 'cef']);
    expect(productDefinition('linux-deb-arm64').composedFrom).toEqual(['gxserver-linux-arm64', 'code-server', 'cef']);
    /* Rule 6: every desktop package stages the platform's on-demand code-server component. */
    expect(productDefinition('windows-arm64').composedFrom).toContain('code-server');
    expect(productDefinition('linux-rpm-x64').composedFrom).toContain('code-server');
    expect(productDefinition('linux-rpm-arm64').composedFrom).toContain('code-server');
    /* The AppImage alone also depends on its AppRun launcher. */
    expect(specs('linux-appimage-x64')).toContain('tooling/release-gpui/linux-appimage.sh');
    expect(specs('linux-appimage-arm64')).toContain('tooling/packaging/appimage/**');
    expect(specs('linux-tar-x64')).not.toContain('tooling/packaging/appimage/**');
    /* Rule 9: a workflow file invalidates only the product it builds. */
    expect(specs('android')).toContain('.github/workflows/release-gpui-android.yml');
    expect(specs('android')).not.toContain('.github/workflows/release-gpui-macos.yml');
  });

  test('marks exactly the version-stamped products', () => {
    const stamped = PRODUCT_IDS.filter((id) => productDefinition(id).versionStamped).sort();
    expect(stamped).toEqual([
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

  test('only version-stamped products may carry side files', () => {
    for (const id of PRODUCT_IDS) {
      const definition = productDefinition(id);
      if (definition.sideFiles?.length) expect(definition.versionStamped).toBe(true);
    }
    expect(productDefinition('macos-arm64').sideFiles).toEqual(['appcast.xml']);
  });

  test('maps component platform requirements to their real consumers', () => {
    /* macos.sh publishes both components; the CEF framework is bundled in the
     * app, but the darwin-arm64 asset is still pushed to the component tag. */
    expect(componentPlatformRequirements('macos-arm64')).toEqual({
      cef: ['darwin-arm64'],
      'code-server': ['darwin-arm64', 'linux-arm64', 'linux-x64'],
    });
    expect(componentPlatformRequirements('windows-arm64')).toEqual({
      cef: ['windows-arm64'],
      'code-server': ['linux-arm64', 'windows-arm64', 'windows-native-arm64'],
    });
    expect(componentPlatformRequirements('linux-deb-x64')).toEqual({
      cef: ['linux-x64'],
      'code-server': ['linux-x64'],
    });
    expect(componentPlatformRequirements('linux-tar-x64')).toEqual({
      cef: ['linux-x64'],
      'code-server': ['linux-x64'],
    });
    expect(componentPlatformRequirements('linux-deb-arm64')).toEqual({
      cef: ['linux-arm64'],
      'code-server': ['linux-arm64'],
    });
    expect(componentPlatformRequirements('linux-appimage-arm64')).toEqual({
      cef: ['linux-arm64'],
      'code-server': ['linux-arm64'],
    });
    expect(componentPlatformRequirements('android')).toEqual({});
  });

  test('resolves scope-dependent values', () => {
    const signed = nodeValues('windows-x64', { scope: defaultScope({ signWindows: true }), version: '7.8.0' });
    const unsigned = nodeValues('windows-x64', { scope: defaultScope({ signWindows: false }), version: '7.8.0' });
    expect(signed.signingMode).toBe('authenticode');
    expect(unsigned.signingMode).toBe('unsigned');
    expect(
      nodeValues('macos-arm64', { scope: defaultScope({ updateSparkle: false }), version: '7.8.0' }).updateSparkle
    ).toBe('false');
    expect(nodeValues('android', { scope: defaultScope(), version: '7.8.0' }).bun).toBe(TOOLCHAIN.bun);
  });
});

describe('pinned toolchain values track the workflows', () => {
  const workflow = (name) => readFileSync(`.github/workflows/${name}`, 'utf8');

  test('bun, node, zig, dotnet, vpk and Android SDK pins match the workflow files', () => {
    const macos = workflow('release-gpui-macos.yml');
    const windows = workflow('release-gpui-windows.yml');
    const android = workflow('release-gpui-android.yml');
    expect(macos).toContain(`bun-version: ${TOOLCHAIN.bun}`);
    expect(macos).toContain(`mise" install zig@${TOOLCHAIN.zig}\n`);
    expect(macos).toContain('"$ZIG_BIN" "$ZIG_BIN" >> "$GITHUB_ENV"');
    expect(workflow('release-gpui-linux.yml')).toContain(`mise" install zig@${TOOLCHAIN.zig}\n`);
    expect(workflow('release-gpui-linux.yml')).toContain('"$ZIG_BIN" "$ZIG_BIN" >> "$GITHUB_ENV"');
    expect(macos).toContain(`[[ "$($ZIG_BIN version)" == "${TOOLCHAIN.zig}" ]]`);
    expect(windows).toContain(`dotnet-version: ${TOOLCHAIN.dotnet}`);
    expect(windows).toContain(`vpk --version ${TOOLCHAIN.vpk}`);
    expect(android).toContain(`node-version: ${TOOLCHAIN.node}`);
    expect(android).toContain(`java-version: '${TOOLCHAIN.java}'`);
    expect(android).toContain(`"platforms;${TOOLCHAIN.androidPlatform}"`);
    expect(android).toContain(`"build-tools;${TOOLCHAIN.androidBuildTools}"`);
    expect(android).toContain(`"ndk;${TOOLCHAIN.androidNdk}"`);
    expect(readFileSync('tooling/release-gpui/prepare-zig.ps1', 'utf8')).toContain(`$Version = "${TOOLCHAIN.zig}"`);
  });

  test('package.json and every workflow name the same Bun version', () => {
    expect(JSON.parse(readFileSync('package.json', 'utf8')).packageManager).toBe(`bun@${TOOLCHAIN.bun}`);
    const files = readdirSync('.github/workflows').map((name) => `.github/workflows/${name}`);
    for (const file of [...files, 'tooling/remote-build/linux-x64.yml']) {
      const text = readFileSync(file, 'utf8');
      const setups = text.match(/uses: oven-sh\/setup-bun@/gu) ?? [];
      const versions = [...text.matchAll(/bun-version: *(\S+)/gu)].map((match) => match[1]);
      expect(versions, file).toEqual(setups.map(() => TOOLCHAIN.bun));
    }
  });

  // The module minimum and the compiler are independently pinned. Require
  // the same Go release line and a compiler at or above the minimum patch.
  test('the tailcat bridge Go and gomobile pins match the workflows and its go.mod', () => {
    for (const name of ['release-gpui-android.yml', 'release-mobile-ios-testflight.yml', 'dependency-checks.yml']) {
      const job = workflow(name);
      expect(job).toContain(`go-version: '${TOOLCHAIN.tailcatBridgeGo}'`);
      expect(job).toContain('GOTOOLCHAIN: local');
      if (name === 'dependency-checks.yml') continue;
      expect(job).toContain(`GOMOBILE_PIN: ${TOOLCHAIN.tailcatBridgeGomobile}`);
      expect(job).toContain(`test "$(go env GOVERSION)" = go${TOOLCHAIN.tailcatBridgeGo}`);
    }
    const android = workflow('release-gpui-android.yml');
    expect(android).toContain('apps/mobile/tailcat-bridge/build.sh --target android');
    expect(android).toContain(`ndk/${TOOLCHAIN.androidNdk}`);
    expect(android).toContain(`-go${TOOLCHAIN.tailcatBridgeGo}-ndk`);
    expect(workflow('release-mobile-ios-testflight.yml')).toContain('apps/mobile/tailcat-bridge/build.sh --target ios');
    const goMod = readFileSync('apps/mobile/tailcat-bridge/go.mod', 'utf8');
    expect(goMod).toContain(`\ngo ${TOOLCHAIN.tailcatBridgeGoMinimum}\n`);
    const [major, minor, patch] = TOOLCHAIN.tailcatBridgeGoMinimum.split('.').map(Number);
    const [buildMajor, buildMinor, buildPatch] = TOOLCHAIN.tailcatBridgeGo.split('.').map(Number);
    expect([buildMajor, buildMinor]).toEqual([major, minor]);
    expect(buildPatch).toBeGreaterThanOrEqual(patch);
    expect(goMod).toContain(`golang.org/x/mobile ${TOOLCHAIN.tailcatBridgeGomobile}`);
  });

  /*
   * Every gxserver Linux package carries (and every Linux desktop package seals
   * as its on-demand component) a tailcat that server/package-remote-linux.mjs builds with
   * `go install <module>@<pin>`. The pin there, the one Settings installs, the
   * oldest version clients dial with, and the Go the release jobs set up must
   * agree with TOOLCHAIN, so a pin change is a declared input of every product
   * that ships it instead of an unnoticed edit inside server/**.
   */
  test('the bundled tailcat pin matches the package script, the Settings install and the workflows', () => {
    const module = `github.com/tailscale/tailcat/cmd/tailcat@${TOOLCHAIN.tailcat}`;
    expect(readFileSync('server/package-remote-linux.mjs', 'utf8')).toContain(`const TAILCAT_MODULE = '${module}';`);
    // install.rs builds the module path from one version macro, which Settings > Updates also
    // reads as the newest helper it offers (6f7f9162b), so the pin is checked in both pieces.
    const install = readFileSync('server/src/tailcat/install.rs', 'utf8');
    expect(/macro_rules! tailcat_version \{\s*\(\) => \{\s*"(v\d+\.\d+\.\d+)"/u.exec(install)?.[1]).toBe(
      TOOLCHAIN.tailcat
    );
    expect(install).toMatch(
      /const TAILCAT_MODULE: &str = concat!\(\s*"github\.com\/tailscale\/tailcat\/cmd\/tailcat@",\s*tailcat_version!\(\)\s*\);/u
    );
    const minimum = /pub const TAILCAT_MIN_VERSION: &str = "v(\d+)\.(\d+)\.(\d+)";/u.exec(
      readFileSync('packages/paths/src/tailcat.rs', 'utf8')
    );
    expect(minimum).not.toBeNull();
    const pinned = /^v(\d+)\.(\d+)\.(\d+)$/u.exec(TOOLCHAIN.tailcat);
    expect(pinned).not.toBeNull();
    const [minMajor, minMinor, minPatch] = minimum.slice(1).map(Number);
    const [major, minor, patch] = pinned.slice(1).map(Number);
    expect(major * 1e6 + minor * 1e3 + patch).toBeGreaterThanOrEqual(minMajor * 1e6 + minMinor * 1e3 + minPatch);
    for (const name of ['release-gpui-gxserver.yml', 'warm-rust-build-cache.yml']) {
      expect(workflow(name)).toContain(`go-version: '${TOOLCHAIN.tailcatGo}'`);
    }
  });

  test('a tailcat pin change is an input of the gxserver and every Linux desktop package', () => {
    const context = { scope: defaultScope(), version: '7.8.0' };
    const linuxDesktop = PRODUCT_IDS.filter((id) => /^linux-(deb|rpm|tar|appimage)-(x64|arm64)$/u.test(id));
    expect(linuxDesktop).toHaveLength(8);
    for (const id of ['gxserver-linux-x64', 'gxserver-linux-arm64']) {
      expect(nodeValues(id, context)).toMatchObject({ tailcat: TOOLCHAIN.tailcat, tailcatGo: TOOLCHAIN.tailcatGo });
    }
    for (const id of linuxDesktop) {
      expect(nodeValues(id, context).tailcat).toBe(TOOLCHAIN.tailcat);
      const arch = id.endsWith('arm64') ? 'arm64' : 'x64';
      expect(productDefinition(id).composedFrom).toContain(`gxserver-linux-${arch}`);
    }
  });

  /*
   * The 7.8.0 Ghostty-sync guard: each vendored Zig source's own
   * minimum_zig_version is the authority for TOOLCHAIN.zig. The standalone check
   * script runs the same assertion pre-dispatch; this test keeps it from rotting.
   * zmx joined the check once its fork was re-ported onto upstream/main (0.16;
   * both moved to 0.17 together), which made TOOLCHAIN.zig the repo's only Zig pin.
   */
  test("the vendored Zig sources' declared minimums are satisfied by the single pin", async () => {
    const { checkGhosttyZigPin, readGhosttyMinimumZig } = await import('./check-ghostty-zig-pin.mjs');
    expect(() => checkGhosttyZigPin({ minimum: readGhosttyMinimumZig(), pin: TOOLCHAIN.zig })).not.toThrow();
    expect(() => checkGhosttyZigPin({ minimum: '0.18.0', pin: TOOLCHAIN.zig })).toThrow(/requires Zig 0\.18\.0/u);
  });

  /*
   * zmx is a submodule a checkout may leave uninitialized (a fresh worktree, a
   * contributor without it), so its half of the check reports as skipped there
   * instead of failing on a missing build.zig.zon. Release runners check it out,
   * and check-ghostty-zig-pin.mjs still requires it before dispatch.
   */
  test.skipIf(!existsSync('.dependencies/zmx/build.zig.zon'))(
    "zmx's declared Zig minimum is satisfied by the single pin",
    async () => {
      const { checkGhosttyZigPin, readZmxMinimumZig } = await import('./check-ghostty-zig-pin.mjs');
      expect(() =>
        checkGhosttyZigPin({ minimum: readZmxMinimumZig(), pin: TOOLCHAIN.zig, source: 'zmx' })
      ).not.toThrow();
    }
  );

  test('code-server identity pin matches its source of truth', () => {
    expect(CODE_SERVER_IDENTITY_REVISION).toBe(CODE_SERVER_COMPONENT_IDENTITY_REVISION);
  });
});
