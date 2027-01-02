/** Runs cases inside the lab's own namespaces and writes one line of JSON per run. Started by main.ts. */
import { loadavg } from 'node:os';

import { CASES, runCase } from './cases';
import { Lab, type Setup } from './lab';

if (process.pid !== 1)
  throw new Error(
    'net-lab: inside.ts stops processes and changes networks; only main.ts starts it, in namespaces of its own.'
  );
const { setup, cases, runs } = JSON.parse(process.argv[2]!) as { setup: Setup; cases: string[]; runs: number };
const lab = new Lab(setup);
const say = (line: object) => process.stdout.write(`${JSON.stringify(line)}\n`);
let code = 0;
try {
  const began = Date.now();
  await lab.start();
  say({ started: Date.now() - began });
  // One of each case in turn, so a busy minute on this computer touches them all alike.
  for (let run = 1; run <= runs; run++) {
    for (const name of cases) {
      const from = Date.now();
      try {
        const outcome = await runCase(lab, name);
        say({ case: name, title: CASES[name]!.title, run, took: Date.now() - from, load: loadavg()[0]!, ...outcome });
      } catch (error) {
        say({
          case: name,
          title: CASES[name]!.title,
          run,
          error: error instanceof Error ? error.message : String(error),
        });
      }
    }
  }
} catch (error) {
  console.error(error);
  code = 1;
} finally {
  lab.stop();
}
process.exit(code);
