/** Tables of what the runs measured. */
import type { Outcome } from './cases';

export type Run = { case: string; title: string; run: number; took?: number; load?: number } & (
  | Outcome
  | { error: string }
);
export type Results = {
  checkout: { commit: string; app: string; name: string; server: string };
  startedAt: string;
  load: number;
  runs: Run[];
};

export function quantile(values: number[], q: number): number {
  const sorted = [...values].sort((a, b) => a - b);
  const at = (sorted.length - 1) * q;
  const low = sorted[Math.floor(at)]!;
  return low + (sorted[Math.ceil(at)]! - low) * (at % 1);
}

const WORDS: Record<string, string> = {
  listSaved: 'saved list',
  listFresh: 'fresh list',
  chatSaved: 'saved chat',
  chatFresh: 'fresh chat',
  chatWhole: 'whole chat',
  sendAccepted: 'message accepted',
  dropNoticed: 'drop noticed',
  nativeAnswer: 'longest wait for a native answer',
  forwardStopped: 'forward given up',
  newDial: 'first new dial',
  newInUse: 'new connection in use',
  messageBack: 'message back in the box',
  pausedThere: 'paused on the computer',
  listGap: 'longest gap in the list',
  keyRefused: 'refused key noticed',
  whyShown: 'reason shown',
  chatGap: 'longest gap in the chat',
  secondList: 'second live computer',
  terminalOpen: 'terminal open',
  pictureShown: 'picture there',
  uploadDone: 'upload there',
  messageThere: 'message with the agent',
  secondKey: 'second key registered',
  pairingSaved: 'pairing saved on the phone',
  linkUp: 'connected',
  linkEnded: 'first connection ended',
  linkAgain: 'connected again',
  chatAfterTap: 'tap to chat',
};
const seconds = (ms: number) =>
  ms === Infinity ? 'never' : ms < 995 ? `${Math.round(ms)} ms` : `${(ms / 1000).toFixed(2)} s`;

export type Row = {
  case: string;
  title: string;
  measure: string;
  count: number;
  median: number;
  slowest: number;
  missed: number;
};

/** Median and slowest 5% of each measure; a run where it never came counts as endless, not as absent. */
export function rows(results: Results): Row[] {
  const table: Row[] = [];
  for (const name of [...new Set(results.runs.map((run) => run.case))]) {
    const runs = results.runs.filter((run): run is Run & Outcome => run.case === name && !('error' in run));
    for (const measure of new Set(runs.flatMap((run) => Object.keys(run.times)))) {
      // A measure a run leaves out did not apply there (no drop to notice); null means it was waited for in vain.
      const values = runs.filter((run) => measure in run.times).map((run) => run.times[measure] ?? Infinity);
      const missed = values.filter((value) => value === Infinity).length;
      const at = (q: number) =>
        missed === 0 ? quantile(values, q) : [...values].sort((a, b) => a - b)[Math.ceil((values.length - 1) * q)]!;
      table.push({
        case: name,
        title: runs[0]!.title,
        measure,
        count: values.length,
        median: at(0.5),
        slowest: at(0.95),
        missed,
      });
    }
  }
  return table;
}

function problems(results: Results): string[] {
  return results.runs.flatMap((run) => {
    if ('error' in run) return [`- Case ${run.case}, run ${run.run}: ${run.error.split('\n')[0]}`];
    const faults = (run.faults ?? []).map((fault) => `- Case ${run.case}, run ${run.run}: ${fault.toUpperCase()}`);
    const { sent, arrived, twice, inOrder, returned = 0, both = 0, notSent = 0, notSentArrived = 0 } = run.messages;
    return sent === arrived && twice === 0 && inOrder && both === 0 && notSent === 0
      ? faults
      : [
          ...faults,
          `- Case ${run.case}, run ${run.run}: ${sent} messages sent, ${arrived} arrived, ${twice} twice, ${inOrder ? 'in order' : 'OUT OF ORDER'}${returned > both ? `; ${returned - both} went back into the chat box unsent` : ''}${both > 0 ? `; ${both} ARRIVED AND WENT BACK INTO THE CHAT BOX` : ''}${notSent > 0 ? `; ${notSent} said "Not sent"${notSentArrived > 0 ? `, ${notSentArrived} of them had arrived` : ''}` : ''}`,
        ];
  });
}

export function table(results: Results): string {
  const lines = [
    `Ghostex ${results.checkout.commit}, phone app ${results.checkout.app}, server ${results.checkout.server}, ${results.startedAt}, load ${results.load.toFixed(0)}`,
    '',
    '| Case | What | Runs | Median | Slowest 5% |',
    '| --- | --- | ---: | ---: | ---: |',
  ];
  let last = '';
  for (const row of rows(results)) {
    lines.push(
      `| ${row.case === last ? '' : `${row.case} ${row.title}`} | ${WORDS[row.measure] ?? row.measure} | ${row.count} | ${seconds(row.median)} | ${seconds(row.slowest)}${row.missed > 0 ? ` (${row.missed} never)` : ''} |`
    );
    last = row.case;
  }
  for (const name of [...new Set(results.runs.map((run) => run.case))]) {
    const runs = results.runs.filter((run): run is Run & Outcome => run.case === name && !('error' in run));
    if (runs.length > 0)
      lines.push(
        `| ${name} | data | ${runs.length} | ${(
          quantile(
            runs.map((run) => run.sentBytes + run.receivedBytes),
            0.5
          ) / 1024
        ).toFixed(0)} kB | ${quantile(
          runs.map((run) => run.packets),
          0.5
        ).toFixed(0)} packets |`
      );
  }
  for (const name of [...new Set(results.runs.map((run) => run.case))]) {
    const shown = results.runs.flatMap((run) =>
      run.case === name && !('error' in run) && run.notices?.length ? [run.notices] : []
    );
    if (shown.length > 0)
      lines.push(
        `| ${name} | card above the chat box | ${shown.length} | ${[...new Set(shown.flat())].map((title) => `"${title}"`).join(', ')} | |`
      );
  }
  const keys = [...new Set(results.runs.flatMap((run) => (!('error' in run) && run.secondKey ? [run.case] : [])))];
  if (keys.length > 0) lines.push('', `Phones with a second Easy Connect key: in cases ${keys.join(', ')}.`);
  lines.push(...roundTrips(results));
  const wrong = problems(results);
  return [
    ...lines,
    '',
    wrong.length === 0
      ? 'Every message arrived exactly once and in order.'
      : `Not a clean result:\n${wrong.join('\n')}`,
    '',
  ].join('\n');
}

/** Two cases that differ only in distance, 270 ms there and back: the time between them says how often the phone waited for an answer before it went on. */
function roundTrips(results: Results): string[] {
  const all = rows(results);
  const median = (name: string, measure: string) =>
    all.find((row) => row.case === name && row.measure === measure)?.median ?? Infinity;
  return [
    ['1', '7'],
    ['2', '7e'],
  ].flatMap(([near, far]) => {
    const counts = ['listFresh', 'chatFresh', 'sendAccepted'].map(
      (measure) => [WORDS[measure], (median(far!, measure) - median(near!, measure)) / 270] as const
    );
    return counts.every(([, count]) => Number.isFinite(count))
      ? [
          '',
          `Round trips one after another, from cases ${near} and ${far}: ${counts.map(([word, count]) => `${word} ${count.toFixed(1)}`).join(', ')}.`,
        ]
      : [];
  });
}

/** Before and after; `×` is how many times faster, and the goal is 4. */
export function comparison(before: Results, after: Results): string {
  const old = new Map(rows(before).map((row) => [`${row.case} ${row.measure}`, row]));
  const lines = [
    `Before: Ghostex ${before.checkout.commit}, app ${before.checkout.app}. After: Ghostex ${after.checkout.commit}, app ${after.checkout.app}.`,
    '',
    '| Case | What | Median before | after | × | Slowest 5% before | after | × | |',
    '| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | --- |',
  ];
  for (const now of rows(after)) {
    const then = old.get(`${now.case} ${now.measure}`);
    if (then === undefined) continue;
    const [median, slowest] = [then.median / now.median, then.slowest / now.slowest];
    const verdict =
      median < 0.9 || slowest < 0.8 ? 'WORSE' : median >= 4 && slowest >= 4 ? 'a quarter or less' : 'not yet a quarter';
    lines.push(
      `| ${now.case} ${now.title} | ${WORDS[now.measure] ?? now.measure} | ${seconds(then.median)} | ${seconds(now.median)} | ${median.toFixed(1)} | ${seconds(then.slowest)} | ${seconds(now.slowest)} | ${slowest.toFixed(1)} | ${verdict} |`
    );
  }
  const wrong = [
    ...problems(before).map((line) => `${line} (before)`),
    ...problems(after).map((line) => `${line} (after)`),
  ];
  return [
    ...lines,
    '',
    wrong.length === 0
      ? 'Every message arrived exactly once and in order, before and after.'
      : `Not a clean result:\n${wrong.join('\n')}`,
    '',
  ].join('\n');
}
