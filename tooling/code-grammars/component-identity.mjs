#!/usr/bin/env node
// The code-grammars component's immutable identity:
// `<crate version>-abi<pack ABI>-ts<tree-sitter major.minor>-<12 hex of its build inputs>`.
// The pack ABI (GRAMMAR_PACK_ABI in src/lib.rs) is the layout of the table the desktop reads, and
// the tree-sitter version is the runtime the desktop parses with (apps/desktop/Cargo.lock), so a
// change to either is a new component the desktop of that release seals, never a reused archive.
// A release whose inputs did not change finds the archives already published and builds nothing.
// Usage: component-identity.mjs [--platform <os-arch>] [--github-output]
import { createHash } from 'node:crypto';
import { readdirSync, readFileSync, statSync } from 'node:fs';
import { dirname, join, relative } from 'node:path';
import { fileURLToPath } from 'node:url';

const here = dirname(fileURLToPath(import.meta.url));
const root = join(here, '..', '..');
const FORK_QUERIES = '.dependencies/gpui-component/crates/component/src/highlighter/languages';
export const INPUTS = [
  'tooling/code-grammars/Cargo.toml',
  'tooling/code-grammars/Cargo.lock',
  'tooling/code-grammars/rust-toolchain.toml',
  'tooling/code-grammars/.cargo/config.toml',
  'tooling/code-grammars/src',
  'tooling/code-grammars/build-component.sh',
  `${FORK_QUERIES}/kotlin/highlights.scm`,
  `${FORK_QUERIES}/php/injections.scm`,
];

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

/** The tree-sitter version the desktop links, from its lockfile. */
export function desktopTreeSitterVersion() {
  const lock = readFileSync(join(root, 'apps/desktop/Cargo.lock'), 'utf8');
  const version = /\[\[package\]\]\nname = "tree-sitter"\nversion = "([^"]+)"/.exec(lock)?.[1];
  if (!version) throw new Error('apps/desktop/Cargo.lock has no tree-sitter package');
  return version;
}

/**
 * The bytes with every CRLF read as LF. Windows runners check the gpui-component submodule out
 * with CRLF (it has no .gitattributes), so without this the Windows build named its archive
 * differently from the identity job and 12.9.0's first desktop rebuild waited for an archive that
 * was never published. On LF files this is a no-op, so the identity is unchanged on macOS and Linux.
 */
function withLfLineEndings(bytes) {
  const out = Buffer.alloc(bytes.length);
  let length = 0;
  for (let i = 0; i < bytes.length; i += 1) {
    if (bytes[i] === 0x0d && bytes[i + 1] === 0x0a) continue;
    out[length] = bytes[i];
    length += 1;
  }
  return out.subarray(0, length);
}

export function codeGrammarsComponentIdentity(platform) {
  const hash = createHash('sha256');
  for (const file of INPUTS.flatMap(files)) {
    hash.update(`${relative(root, join(root, file)).split('\\').join('/')}\0`);
    hash.update(withLfLineEndings(readFileSync(join(root, file))));
    hash.update('\0');
  }
  const cargo = readFileSync(join(here, 'Cargo.toml'), 'utf8');
  const crateVersion = /^version\s*=\s*"([^"]+)"/m.exec(cargo)?.[1];
  if (!crateVersion) throw new Error('tooling/code-grammars/Cargo.toml has no version');
  const lib = readFileSync(join(here, 'src/lib.rs'), 'utf8');
  const packAbi = /pub const GRAMMAR_PACK_ABI: u32 = (\d+);/.exec(lib)?.[1];
  if (!packAbi) throw new Error('tooling/code-grammars/src/lib.rs has no GRAMMAR_PACK_ABI');
  // The check binary parses with this exact tree-sitter; it must be the desktop's.
  const pinned = /^tree-sitter = \{ version = "=([^"]+)"/m.exec(cargo)?.[1];
  const desktop = desktopTreeSitterVersion();
  if (pinned !== desktop) {
    throw new Error(
      `tooling/code-grammars/Cargo.toml pins tree-sitter ${pinned}, the desktop links ${desktop}: update the pin`
    );
  }
  const treeSitter = desktop.split('.').slice(0, 2).join('.');
  const componentVersion = `${crateVersion}-abi${packAbi}-ts${treeSitter}-${hash.digest('hex').slice(0, 12)}`;
  return {
    componentVersion,
    downloadTag: `code-grammars-${componentVersion}`,
    archiveName: platform ? `code-grammars-${componentVersion}-${platform}.tar.gz` : undefined,
    artifactName: platform ? `code-grammars-component-${platform}` : undefined,
  };
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) {
  const args = process.argv.slice(2);
  const platformIndex = args.indexOf('--platform');
  const platform = platformIndex === -1 ? undefined : args[platformIndex + 1];
  const identity = codeGrammarsComponentIdentity(platform);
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
