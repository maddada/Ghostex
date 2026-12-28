// Fails when a Cargo.lock or bun.lock brings in a package version published less than 10 days ago.
//
//   node tooling/check-package-age.mjs --base <git ref>
//
// Only versions no lockfile has at <git ref> are looked up. Our own crates and git packages are left out.
// An urgent security fix the user agreed to goes in package-age-exceptions.json beside this file:
//   { "registry": "npm", "package": "ws", "version": "8.23.4", "reason": "…", "until": "2026-12-28" }
// ("registry" is "crates.io" or "npm"; "until" is the last day, UTC, on which the entry counts).
// Cargo and Bun refuse a young version themselves (.cargo/config.toml, bunfig.toml), so take it by hand
// with the commands in HOW_TO_TAKE_ONE.

import { execFileSync } from 'node:child_process';
import { readFileSync } from 'node:fs';

/**
 * CDXC:Deps 2026-12-28 DECISION: A new package version waits until it is 10 days old before it reaches
 * main (user, on field-offset 0.3.8, which got in two hours after it was published: "Wait, update it
 * after 10 days"). cargo-deny has no such rule. An unreachable registry or an unknown date fails the
 * check, because a silent pass is how that one got in.
 */
const MIN_AGE_DAYS = 10;
const DAY_MS = 24 * 60 * 60 * 1000;
const EXCEPTIONS_FILE = 'tooling/package-age-exceptions.json';
const HOW_TO_TAKE_ONE = [
  'With the entry in place, take that one version by hand, in the folder of its lockfile:',
  '  CARGO_RESOLVER_INCOMPATIBLE_PUBLISH_AGE=allow cargo update -p <package> --precise <version>',
  '  bun add <package>@<version> --minimum-release-age=0',
].join('\n');
const CRATES_IO = new Set(['registry+https://github.com/rust-lang/crates.io-index', 'sparse+https://index.crates.io/']);

const problems = [];

function git(...args) {
  return execFileSync('git', args, { encoding: 'utf8', maxBuffer: 256 * 1024 * 1024 });
}

function cargoPackages(text, file) {
  const found = [];
  for (const block of text.split(/^\[\[package\]\]$/m).slice(1)) {
    const field = (name) => block.match(new RegExp(`^${name} = "([^"]*)"$`, 'm'))?.[1];
    const source = field('source');
    if (!source || source.startsWith('git+')) continue;
    found.push({
      registry: CRATES_IO.has(source) ? 'crates.io' : source,
      name: field('name'),
      version: field('version'),
      file,
    });
  }
  return found;
}

function bunPackages(text, file) {
  // bun.lock is JSON with trailing commas.
  const json = text.replace(/("(?:\\.|[^"\\])*")|,(\s*[}\]])/g, (_, string, close) => string ?? close);
  const found = [];
  for (const [spec, registry] of Object.values(JSON.parse(json).packages ?? {})) {
    const at = spec.indexOf('@', 1);
    const version = spec.slice(at + 1);
    if (/^(workspace|link|file|root|git|github|git\+\w+):/.test(version)) continue;
    const fromNpm = /^\d/.test(version) && (!registry || String(registry).startsWith('https://registry.npmjs.org/'));
    found.push({
      registry: fromNpm ? 'npm' : String(registry || version),
      name: spec.slice(0, at),
      version,
      file,
    });
  }
  return found;
}

function lockedPackages(ref) {
  const packages = new Map();
  for (const file of git('ls-tree', '-r', '-z', '--name-only', ref).split('\0')) {
    const read = /(^|\/)Cargo\.lock$/.test(file) ? cargoPackages : /(^|\/)bun\.lock$/.test(file) ? bunPackages : null;
    if (!read) continue;
    for (const entry of read(git('show', `${ref}:${file}`), file)) {
      const key = `${entry.registry} ${entry.name} ${entry.version}`;
      const known = packages.get(key);
      if (known) known.files.add(file);
      else packages.set(key, { ...entry, files: new Set([file]) });
    }
  }
  return packages;
}

async function fetchText(url) {
  let failure;
  for (let attempt = 0; attempt < 4; attempt += 1) {
    if (attempt) await new Promise((resolve) => setTimeout(resolve, 1000 * 2 ** attempt));
    try {
      const response = await fetch(url, {
        headers: { 'user-agent': 'package-age-check' },
        signal: AbortSignal.timeout(30_000),
      });
      if (response.ok) return await response.text();
      failure = `HTTP ${response.status}`;
      if (response.status === 404) break;
    } catch (error) {
      failure = error.cause?.code ?? error.message;
    }
  }
  throw new Error(`${url} did not answer (${failure})`);
}

const documents = new Map();
function document(url) {
  if (!documents.has(url)) documents.set(url, fetchText(url));
  return documents.get(url);
}

async function publishedAt({ registry, name, version }) {
  let date;
  if (registry === 'crates.io') {
    const id = name.toLowerCase();
    const folder = id.length < 3 ? id.length : id.length === 3 ? `3/${id[0]}` : `${id.slice(0, 2)}/${id.slice(2, 4)}`;
    const lines = (await document(`https://index.crates.io/${folder}/${id}`)).trim().split('\n');
    date = lines
      .map((line) => JSON.parse(line))
      .find(({ vers }) => vers.split('+')[0] === version.split('+')[0])?.pubtime;
  } else if (registry === 'npm') {
    const answer = await document(`https://registry.npmjs.org/${name.replace('/', '%2f')}`);
    date = JSON.parse(answer).time?.[version];
  } else {
    throw new Error(`it comes from ${registry}, and this check only knows crates.io and npm`);
  }
  const time = Date.parse(date);
  if (Number.isNaN(time)) throw new Error(`${registry} gives no publish date for it`);
  return time;
}

function readExceptions() {
  const accepted = new Set();
  for (const entry of JSON.parse(readFileSync(new URL(`../${EXCEPTIONS_FILE}`, import.meta.url)))) {
    const { registry, package: name, version, reason, until } = entry;
    const end = /^\d{4}-\d{2}-\d{2}$/.test(until ?? '') ? Date.parse(until) + DAY_MS : NaN;
    if (!['crates.io', 'npm'].includes(registry) || !name || !version || !reason || !(end > 0)) {
      problems.push(
        `${EXCEPTIONS_FILE}: an entry needs registry, package, version, reason and until (YYYY-MM-DD): ${JSON.stringify(entry)}`
      );
    } else if (Date.now() >= end) {
      problems.push(`${EXCEPTIONS_FILE}: the exception for ${name} ${version} ended on ${until}. Remove it.`);
    } else {
      accepted.add(`${registry} ${name} ${version}`);
    }
  }
  return accepted;
}

const base = process.argv[2] === '--base' ? process.argv[3] : undefined;
if (!base) {
  console.error('Usage: node tooling/check-package-age.mjs --base <git ref>');
  process.exit(2);
}

const accepted = readExceptions();
const before = lockedPackages(base);
const added = [...lockedPackages('HEAD')].filter(([key]) => !before.has(key));
const queue = [...added];
await Promise.all(
  Array.from({ length: 8 }, async () => {
    for (let next = queue.shift(); next; next = queue.shift()) {
      const [key, entry] = next;
      const label = `${entry.name} ${entry.version} (${[...entry.files].join(', ')})`;
      if (accepted.has(key)) {
        console.log(`Accepted by ${EXCEPTIONS_FILE}: ${label}`);
        continue;
      }
      try {
        const published = await publishedAt(entry);
        const ready = published + MIN_AGE_DAYS * DAY_MS;
        if (Date.now() < ready) {
          const minute = (time) => `${new Date(time).toISOString().slice(0, 16).replace('T', ' ')} UTC`;
          problems.push(
            `${label} was published on ${minute(published)} and is ${MIN_AGE_DAYS} days old on ${minute(ready)}.`
          );
        }
      } catch (error) {
        problems.push(`${label}: its age could not be checked: ${error.message}.`);
      }
    }
  })
);

console.log(`${added.length} package versions are new compared with ${base}.`);
if (problems.length) {
  for (const problem of problems.sort()) console.error(`::error::${problem}`);
  console.error(
    `Take an older version, or run this check again once the version is ${MIN_AGE_DAYS} days old. Only an urgent security fix the user agreed to goes in ${EXCEPTIONS_FILE}. ${HOW_TO_TAKE_ONE}`
  );
  process.exit(1);
}
console.log(`All of them are at least ${MIN_AGE_DAYS} days old or accepted.`);
