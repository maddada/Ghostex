#!/usr/bin/env bun
/** The bad network lab's commands; see ../README.md. */
import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { loadavg } from 'node:os';
import { basename, join, resolve } from 'node:path';
import { parseArgs } from 'node:util';

import { build, LAB, MEMORY } from './build';
import { CASES, NAMES } from './cases';
import type { Setup } from './lab';
import { comparison, table, type Results, type Run } from './results';

const USAGE = `net-lab: how long the phone app waits on bad networks, measured with the real app, bridge, SSH code and server.

  bun tooling/net-lab/src/main.ts run [--checkout <folder>] [--server <folder>] [--app <folder>] [--case 1,2,4a] [--runs 20] [--out <file.json>]
      Runs each case that many times and prints a table. --server: a folder with gxserver, ghostex, zmx and tailcat.
      --app: a phone app other than the checkout's own.
      --sessions 400: a list as long as people's lists get; without it there are three. --chats 20: so many of them have a chat to read.
      --text docs: answers of a few paragraphs that pack as real chats do; --text pages: ten times as long. --turns 200: so many of them.
      --capture: the time and length of every packet of each run, never what is in it, beside the phone's logs; keeps the files.
  bun tooling/net-lab/src/main.ts compare <before> <after> [--case …] [--runs 20] [--out <folder>]
      Two result files, or two checkouts, which then run in turns. A checkout is a folder, or <folder>=<server folder>,<phone app folder>.
  bun tooling/net-lab/src/main.ts cases

Without --server the checkout's own build is used (server/target/{release,debug}). Everything runs in namespaces of its own:
no real network, home folder, server or Tailscale is touched. Needs Linux, bun, Go, a JDK and the Android SDK.`;

const { values, positionals } = parseArgs({
  allowPositionals: true,
  options: {
    checkout: { type: 'string' },
    server: { type: 'string' },
    app: { type: 'string' },
    case: { type: 'string' },
    runs: { type: 'string', default: '20' },
    out: { type: 'string' },
    turns: { type: 'string', default: '200' },
    text: { type: 'string', default: '' },
    sessions: { type: 'string', default: '0' },
    chats: { type: 'string', default: '0' },
    keep: { type: 'boolean', default: false },
    capture: { type: 'boolean', default: false },
    'chat-core': { type: 'string' },
  },
});

function fail(message: string): never {
  console.error(`net-lab: ${message}`);
  process.exit(1);
}
const commit = (folder: string) =>
  spawnSync('git', ['-C', folder, 'describe', '--always', '--dirty', '--exclude', '*'], {
    encoding: 'utf8',
  }).stdout.trim();

function serverOf(checkout: string, given?: string): string {
  const folders =
    given === undefined
      ? ['server/target/release', 'server/target/debug'].map((one) => join(checkout, one))
      : [resolve(given)];
  const found = folders.find((folder) =>
    ['gxserver', 'zmx', 'tailcat'].every((program) => existsSync(join(folder, program)))
  );
  return found ?? fail(`no gxserver, zmx and tailcat in ${folders.join(' or ')}; give their folder with --server.`);
}

/** Which gxserver ran, as it need not come from the same checkout. */
const serverName = (programs: string): string =>
  `${basename(programs)} ${createHash('sha256')
    .update(readFileSync(join(programs, 'gxserver')))
    .digest('hex')
    .slice(0, 8)}`;

const wanted = (): string[] => {
  const names = values.case?.split(',') ?? NAMES;
  const unknown = names.filter((name) => CASES[name] === undefined);
  return unknown.length === 0 ? names : fail(`no case ${unknown.join(', ')}; see \`cases\`.`);
};

type Side = { checkout: string; server?: string; app?: string };

async function measure({ checkout, server, app: ownApp }: Side, runs: number, out?: string): Promise<Results> {
  const programs = serverOf(checkout, server);
  const app = ownApp ?? join(checkout, 'apps/mobile/app');
  if (!existsSync(join(app, 'node_modules')))
    fail(`${app} has no packages; run \`bun install --frozen-lockfile\` there.`);
  const chatCore = resolve(
    values['chat-core'] ??
      [join(programs, 'chat-core.html'), join(app, 'assets/chat-core/chat-core.html')].find(existsSync) ??
      fail(`no chat-core.html; build it with \`cargo xtask build-mobile-chat-wasm\` or give --chat-core.`)
  );
  const built = await build(checkout, app);
  mkdirSync(MEMORY, { recursive: true, mode: 0o700 });
  const folder = mkdtempSync(join(MEMORY, 'run-'));
  const env = {
    NETLAB_APP: app,
    NETLAB_CHAT_CORE: chatCore,
    NETLAB_RENDERER: LAB,
    NETLAB_DATA: folder,
    NETLAB_LOG: join(folder, 'bundle'),
    NETLAB_NATIVE: '{}',
  };
  const bundled = spawnSync(process.execPath, [join(LAB, 'phone/bundle.ts'), join(folder, 'bundle')], {
    env: { ...process.env, ...env },
    encoding: 'utf8',
  });
  if (bundled.status !== 0) fail(`the phone app did not bundle:\n${bundled.stderr.slice(-3000)}`);
  const setup: Setup = {
    built,
    app: { app, scripts: join(folder, 'bundle'), chatCore, renderer: LAB },
    programs,
    folder: join(folder, 'lab'),
    turns: Number(values.turns),
    text: values.text,
    sessions: Number(values.sessions),
    chats: Number(values.chats),
    keep: values.keep || values.capture,
    capture: values.capture,
  };
  const results: Results = {
    checkout: { name: basename(checkout), commit: commit(checkout), app: commit(app), server: serverName(programs) },
    startedAt: new Date().toISOString(),
    load: loadavg()[0]!,
    runs: [],
  };
  const inside = Bun.spawn(
    [
      'unshare',
      '-Urnm',
      '--propagation',
      'private',
      '--kill-child',
      '--fork',
      '--pid',
      '--mount-proc',
      process.execPath,
      join(LAB, 'src/inside.ts'),
      JSON.stringify({ setup, cases: wanted(), runs }),
    ],
    {
      stdin: 'ignore',
      stdout: 'pipe',
      stderr: 'inherit',
    }
  );
  // Whoever stops this stops the lab with it.
  for (const signal of ['SIGTERM', 'SIGINT', 'SIGHUP'] as const) {
    process.once(signal, () => {
      inside.kill('SIGKILL');
      process.exit(1);
    });
  }
  const decoder = new TextDecoder();
  let rest = '';
  for await (const chunk of inside.stdout) {
    const lines = (rest + decoder.decode(chunk, { stream: true })).split('\n');
    rest = lines.pop()!;
    for (const line of lines) {
      if (line.startsWith('{"started"'))
        console.error(`net-lab: up after ${(JSON.parse(line).started / 1000).toFixed(1)} s`);
      if (!line.startsWith('{"case"')) continue;
      const run = JSON.parse(line) as Run;
      results.runs.push(run);
      // After each run, so a stopped lab keeps what it has.
      if (out !== undefined) writeFileSync(out, JSON.stringify(results, null, 1));
      const said =
        'error' in run
          ? run.error.split('\n')[0]
          : Object.entries(run.times)
              .map(([name, ms]) => `${name} ${ms === null ? 'never' : Math.round(ms)}`)
              .join('  ');
      console.error(`${run.case} #${run.run}  ${said}`);
    }
  }
  if ((await inside.exited) !== 0) fail(`the lab stopped; its files are in ${folder}`);
  if (values.keep || results.runs.some((run) => 'error' in run)) console.error(`net-lab: files kept in ${folder}`);
  else rmSync(folder, { recursive: true, force: true });
  return results;
}

const merged = (parts: Results[]): Results => ({
  ...parts[0]!,
  runs: parts.flatMap((part) => part.runs).map((run, index) => ({ ...run, run: index + 1 })),
});

switch (positionals[0]) {
  case 'cases':
    for (const name of NAMES) console.log(`${name.padEnd(4)} ${CASES[name]!.title}`);
    break;
  case 'run': {
    const results = await measure(
      {
        checkout: resolve(values.checkout ?? join(LAB, '../..')),
        server: values.server,
        app: values.app && resolve(values.app),
      },
      Number(values.runs),
      values.out
    );
    console.log(table(results));
    break;
  }
  case 'compare': {
    const [, before, after] = positionals;
    if (before === undefined || after === undefined) fail('compare needs two result files or two checkouts.');
    if (before.endsWith('.json')) {
      const [old, now] = [before, after].map((file) => JSON.parse(readFileSync(file, 'utf8')) as Results);
      console.log(comparison(old!, now!));
      break;
    }
    const sides = [before, after].map((side): Side => {
      const [checkout, own = ''] = side.split('=');
      const [server, app] = own.split(',');
      return { checkout: resolve(checkout!), server: server || values.server, app: app && resolve(app) };
    });
    const parts: [Results[], Results[]] = [[], []];
    const half = Math.ceil(Number(values.runs) / 2);
    for (const side of [0, 1, 1, 0] as const) parts[side].push(await measure(sides[side]!, half));
    const [old, now] = [merged(parts[0]), merged(parts[1])];
    if (values.out !== undefined) {
      mkdirSync(values.out, { recursive: true });
      writeFileSync(join(values.out, 'before.json'), JSON.stringify(old, null, 1));
      writeFileSync(join(values.out, 'after.json'), JSON.stringify(now, null, 1));
    }
    console.log(comparison(old, now));
    break;
  }
  default:
    console.log(USAGE);
}
