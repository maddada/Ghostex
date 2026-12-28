#!/usr/bin/env node
/*
 * Puts the tested small Mac installer (ai/mac-installer.md) on the page of a release that is already out, with its
 * download link. It adds that one file and proves every other one is unchanged. Starting it again finishes a run that
 * stopped between the upload and the link.
 *
 * Usage: node tooling/release-gpui/add-mac-installer.mjs <version> <folder> <sha256 of the tested installer>
 *
 * The folder is what the tested run kept: the installer, and made-from.txt with the digest of the Mac disk image it was
 * made from.
 */
import { createHash } from 'node:crypto';
import { execFileSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import os from 'node:os';
import path from 'node:path';

import { assertUnrelatedAssetsUnchanged } from './amend-existing-lib.mjs';
import { customerDownloadUrl, macInstallerName, mergeCustomerDownloadNotes } from './customer-downloads.mjs';

const REPO = 'maddada/Ghostex';
/* Everything that can still add files to a release. Its later steps stop at a file they don't know. */
const RELEASE_WORKFLOWS = [
  'release-gpui.yml',
  'release-gpui-publish.yml',
  'release-amend-existing.yml',
  'release-replace-android.yml',
];

const [version, folder, testedSha] = process.argv.slice(2);
if (!/^\d+\.\d+\.\d+$/u.test(version ?? '')) throw new Error('Version must be MAJOR.MINOR.PATCH');
if (!/^[0-9a-f]{64}$/u.test(testedSha ?? '')) throw new Error('The tested file needs its SHA-256, 64 lowercase digits');
const name = macInstallerName(version);
const file = path.join(folder, name);
const madeFrom = readFileSync(path.join(folder, 'made-from.txt'), 'utf8').trim();
const digest = createHash('sha256').update(readFileSync(file)).digest('hex');
if (digest !== testedSha) throw new Error(`${name} is not the tested file: ${digest} != ${testedSha}`);
const tag = `v${version}`;

function gh(...args) {
  return execFileSync('gh', args, { encoding: 'utf8', stdio: ['ignore', 'pipe', 'inherit'] });
}

function readRelease() {
  return JSON.parse(gh('release', 'view', tag, '--repo', REPO, '--json', 'assets,body,isDraft,isPrerelease,url'));
}

for (const workflow of RELEASE_WORKFLOWS) {
  const runs = JSON.parse(
    gh('run', 'list', '--repo', REPO, '--workflow', workflow, '--limit', '20', '--json', 'status,url')
  );
  const active = runs.find((run) => run.status !== 'completed');
  if (active) throw new Error(`A release is still running, try again when it has finished: ${active.url}`);
}

/* Read only now, so what is merged below is never older than the check above. */
const before = readRelease();
if (before.isDraft || before.isPrerelease) throw new Error(`${tag} must be a public stable release`);
const macApp = before.assets.find((asset) => asset.name === `ghostex-${version}-arm64.dmg`);
if (!macApp || macApp.digest !== madeFrom) {
  throw new Error(
    `The installer was made from another Mac app (${madeFrom}) than ${tag} has now (${macApp?.digest ?? 'none'})`
  );
}

const present = before.assets.find((asset) => asset.name === name);
if (present && present.digest !== `sha256:${testedSha}`) throw new Error(`${tag} already has another ${name}`);
if (!present) gh('release', 'upload', tag, '--repo', REPO, file);

const names = new Set([...before.assets.map((asset) => asset.name), name]);
const body = mergeCustomerDownloadNotes(before.body, version, [...names]);
if (body !== before.body) {
  const temporary = mkdtempSync(path.join(os.tmpdir(), 'mac-installer-notes-'));
  try {
    const notes = path.join(temporary, 'notes.md');
    writeFileSync(notes, body);
    gh('release', 'edit', tag, '--repo', REPO, '--notes-file', notes);
  } finally {
    rmSync(temporary, { force: true, recursive: true });
  }
}

const after = readRelease();
assertUnrelatedAssetsUnchanged({ afterAssets: after.assets, beforeAssets: before.assets, mutateNames: [name] });
const live = after.assets.find((asset) => asset.name === name);
if (live?.digest !== `sha256:${testedSha}`) throw new Error(`Live ${name} is ${live?.digest ?? 'missing'}`);
if (!after.body.includes(customerDownloadUrl(version, name))) throw new Error(`${after.url} has no link to ${name}`);
console.log(`Added ${name} (${live.size} bytes, sha256 ${testedSha}) to ${after.url}`);
