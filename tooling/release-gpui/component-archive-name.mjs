#!/usr/bin/env node
/*
 * CDXC:FirstUseParts 2026-12-26 WHY:
 * How a component's archive is named, and so packed (create-deterministic-tar.sh reads the
 * extension). xz makes these downloads much smaller, but a version that is already published as
 * `.tar.gz` stays that: its SHA-256 is what installed apps and `--require-published-match` compare,
 * and the same component under a new packing would make everyone who has it download it again for
 * nothing. So the first new version after 2026-12-26 is the first one in xz. The apps read both
 * (packages/first-use/src/packing.rs, apps/desktop/src/component_store/install_files.rs).
 *
 * Not for code-server's Linux archive: the Windows app hands that file to `tar -xzf` inside WSL,
 * where xz may be missing. Its native Windows archive (224 MB, 151 MB in xz) is named by
 * build-windows-code-server.ps1, which is part of every code-server version: change it together
 * with the next code-server upgrade, or everyone downloads the whole editor once more for it.
 *
 * Usage: component-archive-name.mjs <component> <version> <platform>
 */
import { fileURLToPath } from 'node:url';

import { componentsGithubRepo } from './components-repo.mjs';
import { inspectRelease } from './publish-component.mjs';

export function componentArchiveName({ component, version, platform, inspect = inspectRelease }) {
  const stem = `${component}-${version}-${platform}`;
  const release = inspect({ repo: componentsGithubRepo(), tag: `${component}-${version}` });
  return release.assets.some((asset) => asset.name === `${stem}.tar.gz`) ? `${stem}.tar.gz` : `${stem}.tar.xz`;
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) {
  const [component, version, platform] = process.argv.slice(2);
  if (!component || !version || !platform) {
    throw new Error('usage: component-archive-name.mjs <component> <version> <platform>');
  }
  process.stdout.write(`${componentArchiveName({ component, version, platform })}\n`);
}
