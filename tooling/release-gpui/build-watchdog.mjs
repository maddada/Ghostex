#!/usr/bin/env node
/*
 * CDXC:Release 2026-12-27 WHY:
 * Unix counterpart to tooling/release-gpui/windows-build-watchdog.ps1.
 * Runs one release compile command in its own process group and retries it
 * once if it goes completely silent (no stdout or stderr bytes) for
 * GHOSTEX_BUILD_SILENCE_SECONDS (or --silence-seconds). Silence, not elapsed
 * time, is the wedged-runner signal: a non-zero exit fails immediately on the
 * first attempt and is never retried, so real compile, link or test errors are
 * never masked.
 *
 * Node's `spawn(..., { detached: true })` creates a POSIX session/process
 * group on both macOS and Linux (macOS has no `/usr/bin/setsid`), so
 * `process.kill(-pid, ...)` reliably tears down the entire cargo/rustc/zig
 * tree before retrying.
 *
 * Usage:
 *   node tooling/release-gpui/build-watchdog.mjs \
 *     --label "macOS arm64 build-desktop" \
 *     [--silence-seconds 3600] \
 *     [--max-attempts 2] \
 *     [--retry-delay-seconds 15] \
 *     [--poll-seconds 5] \
 *     [--kill-grace-seconds 10] \
 *     [--close-grace-seconds 2] \
 *     -- <command> [args...]
 */

import { spawn } from 'node:child_process';
import { appendFileSync } from 'node:fs';
import { pathToFileURL } from 'node:url';

export const DEFAULT_SILENCE_SECONDS = 2400;
export const DEFAULT_MAX_ATTEMPTS = 2;
export const DEFAULT_RETRY_DELAY_SECONDS = 15;
export const DEFAULT_POLL_SECONDS = 5;
export const DEFAULT_KILL_GRACE_SECONDS = 10;
export const DEFAULT_CLOSE_GRACE_SECONDS = 2;

export function parseWatchdogArgs(argv, env = process.env) {
  const envSilence = Number(env.GHOSTEX_BUILD_SILENCE_SECONDS);
  const options = {
    closeGraceSeconds: DEFAULT_CLOSE_GRACE_SECONDS,
    command: [],
    killGraceSeconds: DEFAULT_KILL_GRACE_SECONDS,
    label: '',
    maxAttempts: DEFAULT_MAX_ATTEMPTS,
    pollSeconds: DEFAULT_POLL_SECONDS,
    retryDelaySeconds: DEFAULT_RETRY_DELAY_SECONDS,
    silenceSeconds: Number.isFinite(envSilence) && envSilence > 0 ? envSilence : DEFAULT_SILENCE_SECONDS,
  };
  let index = 0;
  while (index < argv.length) {
    const arg = argv[index];
    if (arg === '--') {
      options.command = argv.slice(index + 1);
      break;
    }
    const next = () => {
      const value = argv[index + 1];
      if (value === undefined) throw new Error(`${arg} requires a value`);
      index += 1;
      return value;
    };
    if (arg === '--label') options.label = next();
    else if (arg === '--silence-seconds') options.silenceSeconds = Number(next());
    else if (arg === '--max-attempts') options.maxAttempts = Number(next());
    else if (arg === '--retry-delay-seconds') options.retryDelaySeconds = Number(next());
    else if (arg === '--poll-seconds') options.pollSeconds = Number(next());
    else if (arg === '--kill-grace-seconds') options.killGraceSeconds = Number(next());
    else if (arg === '--close-grace-seconds') options.closeGraceSeconds = Number(next());
    else throw new Error(`Unknown option: ${arg}`);
    index += 1;
  }
  if (options.command.length === 0) {
    throw new Error('build-watchdog.mjs requires -- <command> [args...]');
  }
  if (!options.label) options.label = options.command[0];
  if (!Number.isFinite(options.silenceSeconds) || options.silenceSeconds <= 0) {
    throw new Error('--silence-seconds must be a positive number');
  }
  if (!Number.isInteger(options.maxAttempts) || options.maxAttempts < 1) {
    throw new Error('--max-attempts must be an integer >= 1');
  }
  if (!Number.isFinite(options.retryDelaySeconds) || options.retryDelaySeconds < 0) {
    throw new Error('--retry-delay-seconds must be >= 0');
  }
  if (!Number.isFinite(options.pollSeconds) || options.pollSeconds <= 0) {
    throw new Error('--poll-seconds must be > 0');
  }
  if (!Number.isFinite(options.killGraceSeconds) || options.killGraceSeconds <= 0) {
    throw new Error('--kill-grace-seconds must be > 0');
  }
  if (!Number.isFinite(options.closeGraceSeconds) || options.closeGraceSeconds < 0) {
    throw new Error('--close-grace-seconds must be >= 0');
  }
  return options;
}

function formatDuration(ms) {
  const totalSeconds = Math.max(0, Math.round(ms / 1000));
  const minutes = Math.floor(totalSeconds / 60);
  const seconds = totalSeconds % 60;
  return `${minutes}m${seconds}s`;
}

function sleepMs(ms) {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

function signalProcessGroup(pid, signal) {
  if (!pid) return;
  try {
    process.kill(-pid, signal);
  } catch (error) {
    if (error && error.code === 'ESRCH') return;
    try {
      process.kill(pid, signal);
    } catch {
      /* Process already gone. */
    }
  }
}

function runAttempt(options, attempt) {
  return new Promise((resolve) => {
    const [cmd, ...args] = options.command;
    const silenceMs = options.silenceSeconds * 1000;
    const pollMs = Math.max(25, Math.round(options.pollSeconds * 1000));
    const killGraceMs = Math.max(100, Math.round(options.killGraceSeconds * 1000));
    const closeGraceMs = Math.max(0, Math.round(options.closeGraceSeconds * 1000));

    process.stdout.write(
      `::group::${options.label} attempt ${attempt} of ${options.maxAttempts} (stdout-silence watchdog: ${options.silenceSeconds}s)\n`
    );

    const child = spawn(cmd, args, {
      cwd: process.cwd(),
      detached: true,
      env: process.env,
      stdio: ['ignore', 'pipe', 'pipe'],
    });

    let lastOutputAt = Date.now();
    let wedged = false;
    let settled = false;
    let exitResult = null;
    let sigkillTimer = null;
    let hardExitTimer = null;
    let closeGraceTimer = null;

    const onOutput = (target) => (chunk) => {
      lastOutputAt = Date.now();
      target.write(chunk);
    };
    child.stdout.on('data', onOutput(process.stdout));
    child.stderr.on('data', onOutput(process.stderr));

    const forwardSignal = (signal) => {
      signalProcessGroup(child.pid, signal);
    };
    process.on('SIGINT', forwardSignal);
    process.on('SIGTERM', forwardSignal);

    const cleanup = () => {
      clearInterval(interval);
      if (sigkillTimer) clearTimeout(sigkillTimer);
      if (hardExitTimer) clearTimeout(hardExitTimer);
      if (closeGraceTimer) clearTimeout(closeGraceTimer);
      process.off('SIGINT', forwardSignal);
      process.off('SIGTERM', forwardSignal);
    };

    const finish = (result) => {
      if (settled) return;
      settled = true;
      cleanup();
      process.stdout.write('::endgroup::\n');
      resolve(result);
    };

    const interval = setInterval(() => {
      if (wedged || settled) return;
      const silentMs = Date.now() - lastOutputAt;
      if (silentMs < silenceMs) return;
      wedged = true;
      const silenceLabel = formatDuration(silentMs);
      const isFinal = attempt >= options.maxAttempts;
      const level = isFinal ? 'error' : 'warning';
      const nextAction = isFinal ? 'killing and failing the job' : 'killing and retrying once';
      process.stdout.write(
        `::${level}::${options.label} (attempt ${attempt} of ${options.maxAttempts}): ` +
          `no stdout or stderr for ${silenceLabel} - assuming wedged runner, ${nextAction}\n`
      );
      signalProcessGroup(child.pid, 'SIGTERM');
      sigkillTimer = setTimeout(() => {
        signalProcessGroup(child.pid, 'SIGKILL');
        hardExitTimer = setTimeout(() => {
          process.stdout.write(`::warning::${options.label}: the wedged process tree did not exit after SIGKILL\n`);
          child.stdout?.destroy();
          child.stderr?.destroy();
          child.unref();
          finish({ exitCode: 124, signal: 'SIGKILL', wedged: true });
        }, 5000);
      }, killGraceMs);
    }, pollMs);

    child.on('error', (error) => {
      process.stderr.write(`::error::${options.label}: failed to spawn ${cmd}: ${error.message}\n`);
      finish({ exitCode: 127, signal: null, wedged: false });
    });

    child.on('exit', (code, signal) => {
      if (settled) return;
      const exitCode = code !== null ? code : signal ? 128 : 1;
      exitResult = { exitCode, signal, wedged };
      if (wedged) {
        // Wait for `close` (or sigkill/hard-exit timers) so every process in
        // the wedged process group is gone before attempt 2 starts.
        return;
      }
      // CDXC:Release 2026-12-27 WHY:
      // Node emits `close` only after every descendant holding stdout/stderr
      // exits. A finished build that leaves a background helper inheriting
      // stdio would never emit `close` and would be misclassified as hung for
      // the full silence window. Stop the silence timer on `exit`, allow a
      // brief drain window for buffered output, then close our pipe ends and
      // return the child's real exit result.
      clearInterval(interval);
      closeGraceTimer = setTimeout(() => {
        if (settled) return;
        child.stdout?.destroy();
        child.stderr?.destroy();
        child.unref();
        finish(exitResult);
      }, closeGraceMs);
    });

    child.on('close', (code, signal) => {
      const result = exitResult ?? { exitCode: code !== null ? code : signal ? 128 : 1, signal, wedged };
      finish(result);
    });
  });
}

export async function runWithWatchdog(options, { stepSummaryPath = process.env.GITHUB_STEP_SUMMARY } = {}) {
  for (let attempt = 1; attempt <= options.maxAttempts; attempt += 1) {
    if (attempt > 1) {
      process.stdout.write(
        `::notice::${options.label}: restarting (attempt ${attempt} of ${options.maxAttempts}) ` +
          `after the wedged-runner watchdog killed attempt ${attempt - 1}\n`
      );
    }
    const result = await runAttempt(options, attempt);
    if (!result.wedged) {
      return result.exitCode;
    }
    if (attempt >= options.maxAttempts) {
      process.stderr.write(
        `::error::${options.label} wedged ${options.maxAttempts} times in a row ` +
          `(no output for ${options.silenceSeconds}s each time). Failing instead of retrying again.\n`
      );
      return 1;
    }
    if (stepSummaryPath) {
      appendFileSync(
        stepSummaryPath,
        `- Wedged-runner watchdog fired on ${options.label} attempt ${attempt} (no output for ${options.silenceSeconds}s); retried once\n`
      );
    }
    if (options.retryDelaySeconds > 0) {
      await sleepMs(Math.round(options.retryDelaySeconds * 1000));
    }
  }
  return 1;
}

async function main() {
  const options = parseWatchdogArgs(process.argv.slice(2));
  const exitCode = await runWithWatchdog(options);
  process.exit(exitCode);
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  main().catch((error) => {
    process.stderr.write(`${error instanceof Error ? error.message : String(error)}\n`);
    process.exit(1);
  });
}
