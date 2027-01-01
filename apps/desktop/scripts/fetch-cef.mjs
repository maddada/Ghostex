#!/usr/bin/env node
/*
 Puts the CEF build named in apps/desktop/cef-distribution.json where cef-dll-sys looks for it, so
 cargo links it and the build scripts package it:

   node fetch-cef.mjs --cache <folder> --target <rust target>

 It lands in <folder>/<CEF build>/cef_<os>_<arch>, laid out as download-cef (cef-rs) does, and that
 path is printed. A copy that is already there and matches the pin is used as it is.

 CDXC:CefRuntime 2026-12-27 DECISION:
 User: "Please do the MP4. I need the MP4 to be working ... I think we're going to use the one from the Open Code team, right? We can use that browser directly, which includes this MP4." So Ghostex packages the CEF build of anomalyco/cef-builds, which has the H.264 and AAC decoders the official CEF builds leave out (HEVC plays only where the computer itself decodes it), instead of the official one. It is the same CEF and Chromium version as the pinned cef-rs, and never an older one. It is read only while Ghostex is built: people download our own signed component, whose version ends in `componentSuffix`, so a Ghostex from before this keeps its own browser.
 SEE-ALSO: apps/desktop/build.rs (emit_cef_component_version), cef-distribution.sh, build-windows-app.ps1.
*/
import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import {
  createReadStream,
  createWriteStream,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  renameSync,
  rmSync,
  statSync,
  writeFileSync,
} from 'node:fs';
import path from 'node:path';
import { Readable } from 'node:stream';
import { pipeline } from 'node:stream/promises';
import { fileURLToPath } from 'node:url';
import { parseArgs } from 'node:util';

const pin = JSON.parse(readFileSync(new URL('../cef-distribution.json', import.meta.url), 'utf8'));

/** The folder name download-cef gives a target, such as `cef_macos_aarch64`. */
function distributionFolder(target) {
  const os = target.includes('-apple-') ? 'macos' : target.includes('-windows-') ? 'windows' : 'linux';
  return `cef_${os}_${target.split('-')[0]}`;
}

function matchesPin(folder, archive) {
  try {
    return JSON.parse(readFileSync(path.join(folder, 'archive.json'), 'utf8')).sha256 === archive.sha256;
  } catch {
    return false;
  }
}

async function download(url, file, archive) {
  for (let attempt = 1; ; attempt += 1) {
    try {
      const response = await fetch(url);
      if (!response.ok) throw new Error(`HTTP ${response.status}`);
      await pipeline(Readable.fromWeb(response.body), createWriteStream(file));
      break;
    } catch (error) {
      if (attempt === 4) throw new Error(`Could not download ${url}: ${error.message}`);
      console.error(`Download of the CEF build failed (${error.message}); trying again.`);
      await new Promise((resolve) => setTimeout(resolve, attempt * 5000));
    }
  }
  const hash = createHash('sha256');
  await pipeline(createReadStream(file), hash);
  const sha256 = hash.digest('hex');
  const { size } = statSync(file);
  if (size !== archive.sizeBytes || sha256 !== archive.sha256) {
    throw new Error(
      `${url} is ${size} bytes with SHA-256 ${sha256}, but cef-distribution.json pins ${archive.sizeBytes} bytes with ${archive.sha256}`
    );
  }
}

function extract(archiveFile, into) {
  // Windows' own tar reads bzip2; the one in Git Bash needs a bzip2 program beside it.
  const tar = process.platform === 'win32' ? path.join(process.env.SystemRoot, 'System32', 'tar.exe') : 'tar';
  const result = spawnSync(tar, ['-xjf', path.basename(archiveFile), '-C', path.basename(into)], {
    cwd: path.dirname(archiveFile),
    stdio: ['ignore', 'inherit', 'inherit'],
  });
  if (result.status !== 0) {
    throw new Error(`Could not unpack ${archiveFile}: ${result.error?.message ?? `tar exited ${result.status}`}`);
  }
}

export async function fetchCef({ cache, target }) {
  const archive = pin.archives[target];
  if (!archive) throw new Error(`cef-distribution.json has no CEF build for ${target}`);
  const location = path.join(cache, pin.cefVersion.split('+')[0]);
  const folder = path.join(location, distributionFolder(target));
  if (matchesPin(folder, archive)) return folder;

  mkdirSync(location, { recursive: true });
  const work = mkdtempSync(path.join(location, '.fetch-'));
  try {
    const name = `cef_binary_${pin.cefVersion}_${archive.platform}_minimal`;
    const archiveFile = path.join(work, 'cef.tar.bz2');
    console.error(`Downloading CEF ${pin.cefVersion} for ${target}`);
    await download(`${pin.source}/${name}.tar.bz2`, archiveFile, archive);
    const unpacked = path.join(work, 'unpacked');
    mkdirSync(unpacked);
    extract(archiveFile, unpacked);

    const root = path.join(unpacked, name);
    const ready = path.join(root, 'Release');
    if (!target.includes('-apple-')) {
      const resources = path.join(root, 'Resources');
      for (const entry of readdirSync(resources)) {
        renameSync(path.join(resources, entry), path.join(ready, entry));
      }
    }
    for (const entry of ['CMakeLists.txt', 'cmake', 'include', 'libcef_dll', 'CREDITS.html']) {
      renameSync(path.join(root, entry), path.join(ready, entry));
    }
    // What cef-dll-sys checks (`name`), plus the digest matchesPin compares.
    writeFileSync(
      path.join(ready, 'archive.json'),
      `${JSON.stringify({ type: 'minimal', name: `${name}.tar.bz2`, sha1: '', sha256: archive.sha256 }, null, 2)}\n`
    );
    if (existsSync(folder)) renameSync(folder, path.join(work, 'replaced'));
    try {
      renameSync(ready, folder);
    } catch (error) {
      // Worktrees share the cache, so another build may have put the same copy there meanwhile.
      if (!matchesPin(folder, archive)) throw error;
    }
  } finally {
    rmSync(work, { recursive: true, force: true });
  }
  return folder;
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const { values } = parseArgs({ options: { cache: { type: 'string' }, target: { type: 'string' } } });
  if (!values.cache || !values.target) {
    console.error('Usage: fetch-cef.mjs --cache <folder> --target <rust target>');
    process.exit(2);
  }
  console.log(await fetchCef({ cache: path.resolve(values.cache), target: values.target }));
}
