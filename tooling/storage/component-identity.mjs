#!/usr/bin/env node
// The Storage component's immutable identity: `<crate version>-<12 hex of its build inputs>`, so a
// release rebuilds `ghostex-storage` only when its source, its lockfile, its toolchain, the wire
// contract it shares with gxserver, the pinned disktree commit or the build script change, and
// otherwise reuses the published archives (like the Collab component).
// disktree is hashed by its submodule commit, so this runs in a checkout without submodules.
// Usage: component-identity.mjs [--platform <os-arch>] [--github-output]
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { readdirSync, readFileSync, statSync } from 'node:fs';
import { dirname, join, relative } from 'node:path';
import { fileURLToPath } from 'node:url';

const here = dirname(fileURLToPath(import.meta.url));
const root = join(here, '..', '..');
const INPUTS = [
  'server/storage-scan/Cargo.toml',
  'server/storage-scan/Cargo.lock',
  'server/storage-scan/rust-toolchain.toml',
  'server/storage-scan/src',
  'packages/gx-protocol/Cargo.toml',
  'packages/gx-protocol/src',
  'tooling/storage/build-component.sh',
  'tooling/storage/storage.entitlements',
];
const DISKTREE = '.dependencies/disktree';

function files(path) {
  const full = join(root, path);
  if (statSync(full).isDirectory()) {
    return readdirSync(full)
      .filter((name) => !name.startsWith('.'))
      .sort()
      .flatMap((name) => files(join(path, name)));
  }
  return [path];
}

function disktreeCommit() {
  // The commit the superproject pins (its index), not whatever is checked out inside the submodule.
  const line = execFileSync('git', ['ls-files', '--stage', '--', DISKTREE], { cwd: root, encoding: 'utf8' }).trim();
  const commit = /^160000 ([0-9a-f]{40}) /.exec(line)?.[1];
  if (!commit) throw new Error(`${DISKTREE} is not a pinned submodule`);
  return commit;
}

export function storageComponentIdentity(platform) {
  const hash = createHash('sha256');
  for (const file of INPUTS.flatMap(files)) {
    hash.update(`${relative(root, join(root, file)).split('\\').join('/')}\0`);
    hash.update(readFileSync(join(root, file)));
    hash.update('\0');
  }
  hash.update(`${DISKTREE}\0${disktreeCommit()}\0`);
  const cargo = readFileSync(join(root, 'server/storage-scan/Cargo.toml'), 'utf8');
  const crateVersion = /^version\s*=\s*"([^"]+)"/m.exec(cargo)?.[1];
  if (!crateVersion) throw new Error('server/storage-scan/Cargo.toml has no version');
  const componentVersion = `${crateVersion}-${hash.digest('hex').slice(0, 12)}`;
  return {
    componentVersion,
    downloadTag: `storage-${componentVersion}`,
    archiveName: platform ? `storage-${componentVersion}-${platform}.tar.gz` : undefined,
    artifactName: platform ? `storage-component-${platform}` : undefined,
  };
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) {
  const args = process.argv.slice(2);
  const platformIndex = args.indexOf('--platform');
  const platform = platformIndex === -1 ? undefined : args[platformIndex + 1];
  const identity = storageComponentIdentity(platform);
  if (args.includes('--github-output')) {
    process.stdout.write(`component_version=${identity.componentVersion}\n`);
    process.stdout.write(`download_tag=${identity.downloadTag}\n`);
    if (platform) {
      process.stdout.write(`archive_name=${identity.archiveName}\n`);
      process.stdout.write(`artifact_name=${identity.artifactName}\n`);
    }
  } else {
    process.stdout.write(`${identity.componentVersion}\n`);
  }
}
