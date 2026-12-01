import assert from 'node:assert/strict';
import { spawn, type ChildProcess } from 'node:child_process';
import { existsSync, mkdtempSync, readFileSync, rmSync, utimesSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { describe, it, type TestContext } from 'node:test';
import { setTimeout as delay } from 'node:timers/promises';

import { slotCount } from './slots.ts';

const TIME_LIMIT_MS = 20_000;
const WAIT_STEPS = 200;
const WAIT_STEP_MS = 25;
const SETTLE_MS = 400;
const FAKE_RUN = join(import.meta.dirname, 'slots.fake-run.ts');

type Fake = { child: ChildProcess; output: () => string; stderr: () => string; exited: Promise<number | null> };

function sandbox(t: TestContext): { directory: string; finish: string } {
  const directory = mkdtempSync(join(tmpdir(), 'browser-slots-'));
  t.after(() => rmSync(directory, { recursive: true, force: true }));
  return { directory, finish: join(directory, 'finish') };
}

function startFake(t: TestContext, directory: string, slots: number, mode: string, finish: string): Fake {
  const child = spawn('node', [FAKE_RUN, directory, String(slots), mode, finish], { stdio: ['ignore', 'pipe', 'pipe'] });
  let out = '';
  let err = '';
  child.stdout.on('data', (chunk) => { out += chunk; });
  child.stderr.on('data', (chunk) => { err += chunk; });
  const exited = new Promise<number | null>((resolve) => child.on('exit', (code) => resolve(code)));
  t.after(() => { child.kill('SIGKILL'); });
  return { child, output: () => out, stderr: () => err, exited };
}

async function until(condition: () => boolean, what: string): Promise<void> {
  for (let step = 0; step < WAIT_STEPS && !condition(); step += 1) await delay(WAIT_STEP_MS);
  assert.ok(condition(), `never saw ${what}`);
}

const holds = (fake: Fake): boolean => fake.output().includes('HELD');
const slotFile = (directory: string, number: number): string => join(directory, `browser-slot.${number}`);

describe('browser slots', () => {
  it('lets two runs proceed and makes a third wait until one finishes', { timeout: TIME_LIMIT_MS }, async (t) => {
    const { directory, finish } = sandbox(t);
    const first = startFake(t, directory, 2, 'wait', finish);
    await until(() => holds(first), 'first run holding');
    const second = startFake(t, directory, 2, 'wait', finish);
    await until(() => holds(second), 'second run holding');
    const third = startFake(t, directory, 2, 'wait', finish);
    await until(() => third.stderr().includes('waiting for a browser slot'), 'third run waiting');
    await delay(SETTLE_MS);
    assert.equal(holds(third), false);
    assert.equal(
      third.stderr(),
      `waiting for a browser slot; held by pid ${first.child.pid} on branch-${first.child.pid}, pid ${second.child.pid} on branch-${second.child.pid}\n`,
    );
    writeFileSync(finish, '');
    await until(() => holds(third), 'third run holding after the others finish');
    assert.deepEqual(await Promise.all([first.exited, second.exited, third.exited]), [0, 0, 0]);
  });

  it('takes over a slot whose holder pid is dead', { timeout: TIME_LIMIT_MS }, async (t) => {
    const { directory, finish } = sandbox(t);
    const dead = spawn('node', ['-e', '']);
    await new Promise((resolve) => dead.on('exit', resolve));
    writeFileSync(slotFile(directory, 1), JSON.stringify({ pid: dead.pid, branch: 'gone' }));
    writeFileSync(slotFile(directory, 2), JSON.stringify({ pid: process.pid, branch: 'live' }));
    const run = startFake(t, directory, 2, 'wait', finish);
    await until(() => holds(run), 'run holding the dead slot');
    assert.equal(JSON.parse(readFileSync(slotFile(directory, 1), 'utf8')).pid, run.child.pid);
    assert.equal(JSON.parse(readFileSync(slotFile(directory, 2), 'utf8')).pid, process.pid);
    writeFileSync(finish, '');
    assert.equal(await run.exited, 0);
  });

  it('takes over an empty slot older than ten seconds and waits behind a fresh empty one', { timeout: TIME_LIMIT_MS }, async (t) => {
    const { directory, finish } = sandbox(t);
    writeFileSync(slotFile(directory, 1), '');
    writeFileSync(slotFile(directory, 2), JSON.stringify({ pid: process.pid, branch: 'live' }));
    const waiting = startFake(t, directory, 2, 'wait', finish);
    await until(() => waiting.stderr().includes('waiting for a browser slot'), 'run waiting behind the fresh empty slot');
    assert.equal(holds(waiting), false);
    const old = new Date(Date.now() - 60_000);
    utimesSync(slotFile(directory, 1), old, old);
    await until(() => holds(waiting), 'run taking the expired empty slot');
    writeFileSync(finish, '');
    assert.equal(await waiting.exited, 0);
  });

  it('releases its slot after a failed run', { timeout: TIME_LIMIT_MS }, async (t) => {
    const { directory, finish } = sandbox(t);
    const run = startFake(t, directory, 1, 'fail', finish);
    assert.equal(await run.exited, 1);
    assert.equal(existsSync(slotFile(directory, 1)), false);
  });

  it('releases its slot after a thrown error', { timeout: TIME_LIMIT_MS }, async (t) => {
    const { directory, finish } = sandbox(t);
    const run = startFake(t, directory, 1, 'throw', finish);
    assert.equal(await run.exited, 1);
    assert.equal(existsSync(slotFile(directory, 1)), false);
  });

  it('releases its slot after SIGTERM', { timeout: TIME_LIMIT_MS }, async (t) => {
    const { directory, finish } = sandbox(t);
    const holder = startFake(t, directory, 1, 'wait', finish);
    await until(() => holds(holder), 'holder holding');
    assert.equal(existsSync(slotFile(directory, 1)), true);
    holder.child.kill('SIGTERM');
    assert.equal(await holder.exited, 143);
    assert.equal(existsSync(slotFile(directory, 1)), false);
  });

  it('skips the cap when the slot count is zero', { timeout: TIME_LIMIT_MS }, async (t) => {
    const { directory, finish } = sandbox(t);
    const runs = [0, 1, 2].map(() => startFake(t, directory, 0, 'wait', finish));
    for (const run of runs) await until(() => holds(run), 'uncapped run holding');
    assert.equal(existsSync(slotFile(directory, 1)), false);
    writeFileSync(finish, '');
    assert.deepEqual(await Promise.all(runs.map((run) => run.exited)), [0, 0, 0]);
  });

  it('reads the slot count from the environment, defaulting to two', () => {
    assert.equal(slotCount({}), 2);
    assert.equal(slotCount({ PRAKARI_BROWSER_SLOTS: '0' }), 0);
    assert.equal(slotCount({ PRAKARI_BROWSER_SLOTS: '3' }), 3);
    assert.throws(() => slotCount({ PRAKARI_BROWSER_SLOTS: 'many' }), /PRAKARI_BROWSER_SLOTS/);
    assert.throws(() => slotCount({ PRAKARI_BROWSER_SLOTS: '-1' }), /PRAKARI_BROWSER_SLOTS/);
  });
});
