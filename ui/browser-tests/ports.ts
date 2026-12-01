import { execFileSync } from 'node:child_process';
import { randomUUID } from 'node:crypto';
import { mkdir, open, readFile, rename, unlink, writeFile } from 'node:fs/promises';
import { createServer } from 'node:net';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';

export type PortPair = { demo: number; database: number };
type Entry = { id: string; pid: number; pairs: PortPair[] };
export type PortAllocation = { id: string; pairs: PortPair[]; release: () => Promise<void> };
type Options = {
  path?: string;
  cwd?: string;
  isAlive?: (pid: number) => boolean;
  isFree?: (port: number) => Promise<boolean>;
  first?: number;
  last?: number;
};

export function sharedPortsPath(cwd: string = process.cwd()): string {
  try {
    const common = execFileSync('git', ['rev-parse', '--path-format=absolute', '--git-common-dir'], { cwd, encoding: 'utf8' }).trim();
    return join(common, 'prakari-browser-ports.json');
  } catch {
    return join(tmpdir(), 'prakari-browser-ports.json');
  }
}

function isAlive(pid: number): boolean {
  try {
    process.kill(pid, 0);
    return true;
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === 'ESRCH') return false;
    return true;
  }
}

export function portFree(port: number): Promise<boolean> {
  return new Promise((resolve, reject) => {
    const server = createServer();
    server.once('error', (error: NodeJS.ErrnoException) => {
      if (error.code === 'EADDRINUSE') resolve(false);
      else reject(error);
    });
    server.listen(port, '127.0.0.1', () => server.close(() => resolve(true)));
  });
}

async function locked<T>(path: string, action: () => Promise<T>): Promise<T> {
  await mkdir(dirname(path), { recursive: true });
  const sidecar = `${path}.lock`;
  const deadline = Date.now() + 10_000;
  while (true) {
    try {
      const handle = await open(sidecar, 'wx');
      await handle.writeFile(String(process.pid));
      await handle.close();
      break;
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code !== 'EEXIST') throw error;
      try {
        const pid = Number(await readFile(sidecar, 'utf8'));
        if (pid > 0 && !isAlive(pid)) await unlink(sidecar);
      } catch (readError) {
        if ((readError as NodeJS.ErrnoException).code !== 'ENOENT') throw readError;
      }
      if (Date.now() >= deadline) throw new Error(`timed out locking ${path}`);
      await delay(25);
    }
  }
  try { return await action(); }
  finally { await unlink(sidecar); }
}

async function readEntries(path: string): Promise<Entry[]> {
  try { return JSON.parse(await readFile(path, 'utf8')) as Entry[]; }
  catch (error) {
    if ((error as NodeJS.ErrnoException).code === 'ENOENT') return [];
    throw error;
  }
}

async function saveEntries(path: string, entries: Entry[]): Promise<void> {
  const temporary = `${path}.${process.pid}.new`;
  await writeFile(temporary, JSON.stringify(entries));
  await rename(temporary, path);
}

export async function allocatePorts(count = 1, options: Options = {}): Promise<PortAllocation> {
  if (!Number.isInteger(count) || count < 1) throw new Error('port pair count must be a positive integer');
  const id = randomUUID();
  const path = options.path ?? sharedPortsPath(options.cwd);
  const pairs = await locked(path, async () => {
    const entries = (await readEntries(path)).filter((entry) => (options.isAlive ?? isAlive)(entry.pid));
    const reserved = new Set(entries.flatMap((entry) => entry.pairs.flatMap((pair) => [pair.demo, pair.database])));
    const available: number[] = [];
    for (let port = options.first ?? 18400; port <= (options.last ?? 18999) && available.length < count * 2; port += 1) {
      if (!reserved.has(port) && await (options.isFree ?? portFree)(port)) available.push(port);
    }
    if (available.length !== count * 2) throw new Error(`no room for ${count} browser port pairs`);
    const pairs = Array.from({ length: count }, (_, index) => ({ demo: available[index * 2], database: available[index * 2 + 1] }));
    entries.push({ id, pid: process.pid, pairs });
    await saveEntries(path, entries);
    return pairs;
  });
  return {
    id,
    pairs,
    release: () => locked(path, async () => {
      await saveEntries(path, (await readEntries(path)).filter((entry) => entry.id !== id));
    }),
  };
}

export async function resolvePorts(env: NodeJS.ProcessEnv, count = 1, options: Options = {}): Promise<PortAllocation> {
  if (env.PRAKARI_TEST_DEMO_PORT !== undefined || env.PRAKARI_TEST_DATABASE_PORT !== undefined) {
    const pair = { demo: Number(env.PRAKARI_TEST_DEMO_PORT ?? 18080), database: Number(env.PRAKARI_TEST_DATABASE_PORT ?? 18081) };
    if (![pair.demo, pair.database].every((port) => Number.isInteger(port) && port > 0 && port <= 65535) || pair.demo === pair.database) {
      throw new Error('browser ports must be distinct integers from 1 to 65535');
    }
    return { id: '', pairs: [pair], release: async () => {} };
  }
  return allocatePorts(count, options);
}
