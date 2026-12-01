import assert from 'node:assert/strict';
import { mkdirSync, mkdtempSync, realpathSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { execFileSync } from 'node:child_process';
import { createServer } from 'node:net';
import { tmpdir } from 'node:os';
import { join, relative } from 'node:path';
import test from 'node:test';

import { allocatePorts, resolvePorts, sharedPortsPath } from './ports.ts';

function fixture() {
  const root = join(import.meta.dirname, '..', '..', 'target', 'browser-tests');
  mkdirSync(root, { recursive: true });
  const directory = mkdtempSync(join(root, 'ports-unit-'));
  return { path: join(directory, 'ports.json'), cleanup: () => rmSync(directory, { recursive: true, force: true }) };
}

test('concurrent allocations reserve disjoint pairs until released', async () => {
  const f = fixture();
  try {
    const [a, b] = await Promise.all([allocatePorts(2, { path: f.path, isFree: async () => true }), allocatePorts(1, { path: f.path, isFree: async () => true })]);
    assert.equal(a.pairs.length, 2);
    assert.equal(b.pairs.length, 1);
    const ports = [...a.pairs, ...b.pairs].flatMap((p) => [p.demo, p.database]);
    assert.equal(new Set(ports).size, 6);
    assert.deepEqual(JSON.parse(readFileSync(f.path, 'utf8')).map((e: { pairs: unknown }) => e.pairs).sort((x: unknown, y: unknown) => JSON.stringify(x).localeCompare(JSON.stringify(y))), [a.pairs, b.pairs].sort((x, y) => JSON.stringify(x).localeCompare(JSON.stringify(y))));
    await a.release();
    await b.release();
  } finally { f.cleanup(); }
});

test('dead pid reservations are reclaimed through the supplied liveness check', async () => {
  const f = fixture();
  try {
    writeFileSync(f.path, JSON.stringify([{ id: 'dead', pid: 123, pairs: [{ demo: 18400, database: 18401 }] }]));
    const checked: number[] = [];
    const a = await allocatePorts(1, { path: f.path, isFree: async () => true, isAlive: (pid) => { checked.push(pid); return false; } });
    assert.deepEqual(checked, [123]);
    assert.deepEqual(a.pairs, [{ demo: 18400, database: 18401 }]);
    assert.deepEqual(JSON.parse(readFileSync(f.path, 'utf8')), [{ id: a.id, pid: process.pid, pairs: a.pairs }]);
    await a.release();
  } finally { f.cleanup(); }
});

test('allocation skips a port currently bound on the machine', async () => {
  const f = fixture();
  const server = createServer();
  try {
    await new Promise<void>((resolve, reject) => { server.once('error', reject); server.listen(0, '127.0.0.1', resolve); });
    const address = server.address();
    assert.ok(address && typeof address === 'object');
    const a = await allocatePorts(1, { path: f.path, first: address.port, last: address.port + 100 });
    assert.equal(a.pairs.length, 1);
    const [pair] = a.pairs;
    assert.ok(pair.demo > address.port, `demo ${pair.demo} must skip bound port ${address.port}`);
    assert.ok(pair.database > pair.demo);
    await a.release();
  } finally {
    if (server.listening) await new Promise<void>((resolve) => server.close(() => resolve()));
    f.cleanup();
  }
});

test('release removes only the callers reservation even with the same pid', async () => {
  const f = fixture();
  try {
    const a = await allocatePorts(1, { path: f.path, isFree: async () => true });
    const b = await allocatePorts(1, { path: f.path, isFree: async () => true });
    await a.release();
    assert.deepEqual(JSON.parse(readFileSync(f.path, 'utf8')), [{ id: b.id, pid: process.pid, pairs: b.pairs }]);
    await b.release();
    assert.deepEqual(JSON.parse(readFileSync(f.path, 'utf8')), []);
  } finally { f.cleanup(); }
});

test('explicit environment ports bypass allocation and preserve pinned values', async () => {
  const f = fixture();
  try {
    const a = await resolvePorts({ PRAKARI_TEST_DEMO_PORT: '18200', PRAKARI_TEST_DATABASE_PORT: '18201' }, 1, { path: f.path, isFree: async () => true });
    assert.deepEqual(a.pairs, [{ demo: 18200, database: 18201 }]);
    assert.throws(() => readFileSync(f.path), { code: 'ENOENT' });
    await a.release();
    const partial = await resolvePorts({ PRAKARI_TEST_DEMO_PORT: '18202' }, 1, { path: f.path, isFree: async () => true });
    assert.deepEqual(partial.pairs, [{ demo: 18202, database: 18081 }]);
    await partial.release();
    assert.throws(() => readFileSync(f.path), { code: 'ENOENT' });
  } finally { f.cleanup(); }
});

test('unset environment ports allocate and release a reservation', async () => {
  const f = fixture();
  try {
    const a = await resolvePorts({}, 1, { path: f.path, isFree: async () => true });
    assert.equal(a.pairs.length, 1);
    assert.deepEqual(JSON.parse(readFileSync(f.path, 'utf8')), [{ id: a.id, pid: process.pid, pairs: a.pairs }]);
    await a.release();
    assert.deepEqual(JSON.parse(readFileSync(f.path, 'utf8')), []);
  } finally { f.cleanup(); }
});

test('explicit ports pin a single pair even when several are requested', async () => {
  const f = fixture();
  try {
    const a = await resolvePorts({ PRAKARI_TEST_DEMO_PORT: '18210', PRAKARI_TEST_DATABASE_PORT: '18211' }, 4, { path: f.path, isFree: async () => true });
    assert.deepEqual(a.pairs, [{ demo: 18210, database: 18211 }]);
  } finally { f.cleanup(); }
});

test('unset ports reserve one pair per requested worker', async () => {
  const f = fixture();
  try {
    const a = await resolvePorts({}, 4, { path: f.path, isFree: async () => true });
    assert.equal(a.pairs.length, 4);
    assert.equal(new Set(a.pairs.flatMap((p) => [p.demo, p.database])).size, 8);
    await a.release();
  } finally { f.cleanup(); }
});

test('allocation skips unavailable candidates reported by the probe', async () => {
  const f = fixture();
  try {
    const a = await allocatePorts(1, { path: f.path, isFree: async (port) => port !== 18400 });
    assert.deepEqual(a.pairs, [{ demo: 18401, database: 18402 }]);
    await a.release();
  } finally { f.cleanup(); }
});

function twoCheckouts() {
  const root = realpathSync(mkdtempSync(join(tmpdir(), 'ports-checkouts-')));
  const git = (cwd: string, ...args: string[]) => execFileSync('git', args, { cwd, stdio: 'ignore' });
  const main = join(root, 'main');
  const linked = join(root, 'linked');
  mkdirSync(main);
  git(main, 'init', '-q');
  git(main, '-c', 'user.name=t', '-c', 'user.email=t@t', 'commit', '-q', '--allow-empty', '-m', 'x');
  git(main, 'worktree', 'add', '-q', linked);
  return { main, linked, cleanup: () => rmSync(root, { recursive: true, force: true }) };
}

test('two checkouts of one repository share a port file that lives in neither working tree', () => {
  const c = twoCheckouts();
  try {
    const fromMain = sharedPortsPath(c.main);
    assert.equal(sharedPortsPath(c.linked), fromMain);
    assert.ok(relative(c.linked, fromMain).startsWith('..'));
  } finally { c.cleanup(); }
});

test('allocations made from two checkouts of one repository get disjoint ports', async () => {
  const c = twoCheckouts();
  try {
    const a = await allocatePorts(2, { cwd: c.main, isFree: async () => true });
    const b = await allocatePorts(2, { cwd: c.linked, isFree: async () => true });
    const ports = [...a.pairs, ...b.pairs].flatMap((p) => [p.demo, p.database]);
    assert.equal(new Set(ports).size, 8);
    await a.release();
    await b.release();
  } finally { c.cleanup(); }
});
