import { spawn, type ChildProcess } from 'node:child_process';
import { openSync, readFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';

import { pinnedEnv } from './environment.ts';
import { watchServerExit, type WatchedServer } from './server-exit.ts';
import { currentBranch } from './slots.ts';
import { ensureSite } from './site-build.ts';

export const BROWSER_TARGET = 'target/browser-tests';

const READY_TIMEOUT_MS = 600_000;

export type TrackedServer = WatchedServer & { child: ChildProcess };

let logCount = 0;

export function originOf(port: number): string {
  return `http://127.0.0.1:${port}`;
}

export function serverBinary(repoRoot: string, env: NodeJS.ProcessEnv): string {
  return join(resolve(repoRoot, env.CARGO_TARGET_DIR ?? 'target'), 'debug', 'prakari-server');
}

export function demoOfficeArgs(port: number, shareDirectory: string): string[] {
  return ['--demo-every-day', '--test-clock', '--bind', `127.0.0.1:${port}`, '--share', shareDirectory];
}

export function runInherit(
  command: string,
  args: string[],
  cwd: string,
  env: NodeJS.ProcessEnv,
): Promise<number> {
  return new Promise((resolveCode, reject) => {
    const child = spawn(command, args, { cwd, env: pinnedEnv(env), stdio: 'inherit' });
    child.on('error', reject);
    child.on('exit', (code) => resolveCode(code ?? 1));
  });
}

export async function prepareDemoOffice(repoRoot: string, uiDir: string, env: NodeJS.ProcessEnv): Promise<number> {
  if (env.PRAKARI_SKIP_BUILD === '1') return 0;
  const built = await ensureSite(
    uiDir,
    join(repoRoot, BROWSER_TARGET, 'site-build'),
    currentBranch(repoRoot),
    () => runInherit('npx', ['vite', 'build', '--minify', 'false'], uiDir, env),
  );
  if (built !== 0) return built;
  return runInherit('cargo', ['build', '-p', 'api', '--bin', 'prakari-server'], repoRoot, env);
}

export function startTrackedServer(input: {
  worker: number;
  name: string;
  port: number;
  file: string;
  command: string;
  args: string[];
  cwd: string;
  env: NodeJS.ProcessEnv;
  logDirectory: string;
}): TrackedServer {
  const logPath = join(input.logDirectory, `prakari-${input.name}-w${input.worker}-${process.pid}-${logCount += 1}.log`);
  const fd = openSync(logPath, 'w');
  const child = spawn(input.command, input.args, {
    cwd: input.cwd,
    env: pinnedEnv(input.env),
    detached: true,
    stdio: ['ignore', fd, fd],
  });
  if (child.pid === undefined) throw new Error(`failed to start ${input.name}`);
  const server: TrackedServer = {
    name: input.name,
    pid: child.pid,
    port: input.port,
    file: input.file,
    logPath,
    exited: false,
    expectedExit: false,
    child,
  };
  watchServerExit(child, server);
  console.error(`${input.name} pid ${server.pid} log ${logPath}`);
  return server;
}

function fullLog(path: string): string {
  try {
    return readFileSync(path, 'utf8').trimEnd();
  } catch (error) {
    return error instanceof Error ? error.message : String(error);
  }
}

export async function waitForUrl(server: TrackedServer, url: string): Promise<void> {
  const deadline = Date.now() + READY_TIMEOUT_MS;
  let last = 'not listening';
  while (Date.now() < deadline) {
    if (server.exited) {
      throw new Error(`${server.name} exited before ${url} was ready\n${fullLog(server.logPath)}`);
    }
    const log = fullLog(server.logPath);
    if (log.includes('cannot bind') || log.includes('Address already in use')) {
      throw new Error(`${server.name} failed to bind\n${log}`);
    }
    if (!log.includes('listening on')) {
      last = 'server has not logged that it is listening';
      await delay(25);
      continue;
    }
    try {
      const response = await fetch(url, { signal: AbortSignal.timeout(2_000) });
      if (response.status === 200) return;
      last = `HTTP ${response.status}`;
      if (response.status >= 400 && response.status < 500) {
        throw new Error(`${server.name} at ${url} returned ${response.status}\n${fullLog(server.logPath)}`);
      }
    } catch (error) {
      if (error instanceof Error && error.message.includes('returned')) throw error;
      last = error instanceof Error ? error.message : String(error);
    }
    await delay(25);
  }
  throw new Error(`timed out waiting for ${url} (${last})\n${fullLog(server.logPath)}`);
}
