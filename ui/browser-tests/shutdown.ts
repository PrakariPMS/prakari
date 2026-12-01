import { setTimeout as delay } from 'node:timers/promises';

import type { WatchedServer } from './server-exit.ts';
import { closeSessions } from './sessions.ts';

export const STOP_WAIT_MS = 5_000;
const POLL_MS = 100;

function signalGroup(pid: number, signal: NodeJS.Signals): void {
  if (!Number.isInteger(pid) || pid <= 1) throw new Error(`refusing to signal pid ${pid}`);
  try {
    process.kill(-pid, signal);
  } catch (error) {
    const code = typeof error === 'object' && error !== null && 'code' in error ? String(error.code) : '';
    if (code !== 'ESRCH') throw error;
  }
}

async function waitUntilExited(group: WatchedServer[], waitMs: number): Promise<void> {
  const deadline = Date.now() + waitMs;
  while (Date.now() < deadline && group.some((server) => !server.exited)) await delay(POLL_MS);
}

export async function stopServers(group: WatchedServer[], waitMs = STOP_WAIT_MS): Promise<void> {
  const live = group.filter((server) => !server.exited);
  for (const server of group) server.expectedExit = true;
  for (const server of live) signalGroup(server.pid, 'SIGTERM');
  await waitUntilExited(group, waitMs);
  const stubborn = group.filter((server) => !server.exited);
  for (const server of stubborn) signalGroup(server.pid, 'SIGKILL');
  await waitUntilExited(stubborn, waitMs);
}

export async function interrupt(
  group: WatchedServer[],
  opened: Set<string>,
  close: (session: string) => Promise<void>,
  waitMs = STOP_WAIT_MS,
): Promise<void> {
  await stopServers(group, waitMs);
  await closeSessions(opened, close);
}
