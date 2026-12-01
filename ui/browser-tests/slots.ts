import { execFileSync } from 'node:child_process';
import { closeSync, openSync, readFileSync, renameSync, rmSync, statSync, writeSync } from 'node:fs';
import { join } from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';

export const DEFAULT_SLOTS = 2;
export const SLOT_POLL_MS = 500;
export const EMPTY_SLOT_MAX_AGE_MS = 10_000;

type Holder = { pid: number; branch: string };
export type SlotOptions = { directory: string; slots: number; branch: string; pollMs?: number; log?: (line: string) => void };

export function slotCount(env: NodeJS.ProcessEnv): number {
  const raw = env.PRAKARI_BROWSER_SLOTS;
  if (raw === undefined || raw === '') return DEFAULT_SLOTS;
  const count = Number(raw);
  if (!Number.isInteger(count) || count < 0) throw new Error('PRAKARI_BROWSER_SLOTS must be a non-negative integer');
  return count;
}

export function gitCommonDirectory(cwd: string): string {
  return execFileSync('git', ['rev-parse', '--path-format=absolute', '--git-common-dir'], { cwd, encoding: 'utf8' }).trim();
}

export function currentBranch(cwd: string): string {
  return execFileSync('git', ['rev-parse', '--abbrev-ref', 'HEAD'], { cwd, encoding: 'utf8' }).trim();
}

function pidAlive(pid: number): boolean {
  try {
    process.kill(pid, 0);
    return true;
  } catch (error) {
    return (error as NodeJS.ErrnoException).code === 'EPERM';
  }
}

function readHolder(file: string): Holder | null {
  try {
    return JSON.parse(readFileSync(file, 'utf8')) as Holder;
  } catch {
    return null;
  }
}

function tryCreate(file: string, branch: string): boolean {
  let descriptor: number;
  try {
    descriptor = openSync(file, 'wx');
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === 'EEXIST') return false;
    throw error;
  }
  writeSync(descriptor, JSON.stringify({ pid: process.pid, branch }));
  closeSync(descriptor);
  return true;
}

function emptyExpired(file: string): boolean {
  try {
    return !readHolder(file) && Date.now() - statSync(file).mtimeMs > EMPTY_SLOT_MAX_AGE_MS;
  } catch {
    return false;
  }
}

function removeStale(file: string, deadPid: number | null): void {
  const stale = `${file}.stale.${process.pid}.${Date.now()}`;
  try {
    renameSync(file, stale);
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === 'ENOENT') return;
    throw error;
  }
  const renamed = readHolder(stale);
  const same = deadPid === null ? emptyExpired(stale) : renamed?.pid === deadPid;
  if (same) rmSync(stale, { force: true });
  else renameSync(stale, file);
}

function takeFree(file: string, branch: string): boolean {
  if (tryCreate(file, branch)) return true;
  const holder = readHolder(file);
  if (holder && !pidAlive(holder.pid)) removeStale(file, holder.pid);
  else if (!holder && emptyExpired(file)) removeStale(file, null);
  return tryCreate(file, branch);
}

function describeHolders(files: string[]): string {
  return files
    .map((file) => readHolder(file))
    .map((holder) => (holder ? `pid ${holder.pid} on ${holder.branch}` : 'an unreadable slot'))
    .join(', ');
}

export async function acquireSlot(options: SlotOptions): Promise<() => void> {
  if (options.slots === 0) return () => {};
  const log = options.log ?? ((line: string) => console.error(line));
  const files = Array.from({ length: options.slots }, (_, index) => join(options.directory, `browser-slot.${index + 1}`));
  let held: string | null = null;
  let announced = false;
  while (held === null) {
    held = files.find((file) => takeFree(file, options.branch)) ?? null;
    if (held !== null) break;
    if (!announced) log(`waiting for a browser slot; held by ${describeHolders(files)}`);
    announced = true;
    await delay(options.pollMs ?? SLOT_POLL_MS);
  }
  const file = held;
  const release = (): void => {
    if (held === null) return;
    held = null;
    if (readHolder(file)?.pid === process.pid) rmSync(file, { force: true });
  };
  process.on('exit', release);
  return release;
}
