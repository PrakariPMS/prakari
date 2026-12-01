import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';

import { announceWait, browserTestEnv, DEFAULT_WAIT_MS, readWaitMs } from './deadline.ts';

const VARIABLE = 'PRAKARI_TEST_WAIT_MS';
const UI_DIR = join(import.meta.dirname, '..');

function rejected(raw: string): string {
  return `${VARIABLE} must be a whole number from 1000 to 120000, not ${JSON.stringify(raw)}`;
}

function runnerEnv(overrides: Record<string, string | undefined>): NodeJS.ProcessEnv {
  const env: NodeJS.ProcessEnv = { ...process.env };
  for (const [key, value] of Object.entries(overrides)) {
    if (value === undefined) delete env[key];
    else env[key] = value;
  }
  return env;
}

function runRunner(env: NodeJS.ProcessEnv): { status: number | null; stdout: string; stderr: string } {
  const result = spawnSync(process.execPath, ['browser-tests/run.ts'], {
    cwd: UI_DIR,
    env,
    encoding: 'utf8',
    timeout: 20_000,
  });
  return { status: result.status, stdout: result.stdout ?? '', stderr: result.stderr ?? '' };
}

function chartWait(wait: string | undefined): { status: number | null; stdout: string; stderr: string } {
  const dir = mkdtempSync(join(tmpdir(), 'prakari-deadline-'));
  const file = join(dir, 'see-wait.ts');
  const browser = join(import.meta.dirname, 'browser.ts');
  writeFileSync(
    file,
    [
      `import { Browser } from ${JSON.stringify(browser)};`,
      "const browser = new Browser('prakari-deadline', 'http://unit.invalid');",
      'const client = (browser as unknown as { client: { execute: (args: string[], timeout?: number) => Promise<Record<string, unknown>> } }).client;',
      'let seen = -1;',
      'client.execute = async (_args: string[], timeout?: number) => {',
      '  seen = timeout ?? -1;',
      '  return {};',
      '};',
      "await browser.getByTestId('chart').waitFor({ state: 'visible' });",
      'process.stdout.write(String(seen));',
      '',
    ].join('\n'),
  );
  try {
    const result = spawnSync(process.execPath, [file], {
      cwd: UI_DIR,
      env: runnerEnv({ [VARIABLE]: wait }),
      encoding: 'utf8',
      timeout: 20_000,
    });
    return { status: result.status, stdout: result.stdout ?? '', stderr: result.stderr ?? '' };
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

test('the wait deadline defaults to 5000 when unset or blank', () => {
  assert.equal(DEFAULT_WAIT_MS, 5000);
  assert.equal(readWaitMs({}), 5000);
  assert.equal(readWaitMs({ [VARIABLE]: '' }), 5000);
});

test('the wait deadline accepts a whole number from 1000 to 120000', () => {
  assert.equal(readWaitMs({ [VARIABLE]: '1000' }), 1000);
  assert.equal(readWaitMs({ [VARIABLE]: '5000' }), 5000);
  assert.equal(readWaitMs({ [VARIABLE]: '15000' }), 15000);
  assert.equal(readWaitMs({ [VARIABLE]: '120000' }), 120000);
  assert.equal(readWaitMs({ [VARIABLE]: '015000' }), 15000);
});

test('the wait deadline rejects a value that is not a whole number from 1000 to 120000', () => {
  for (const raw of ['0', '999', 'abc', '200000', '120001', '1000.0', ' 1000', '+1000', '1e3', '15000 ']) {
    assert.throws(() => readWaitMs({ [VARIABLE]: raw }), { message: rejected(raw) });
  }
});

test('the runner announces a non-default wait deadline and stays quiet at 5000', () => {
  const lines: string[] = [];
  const write = (line: string) => lines.push(line);
  assert.equal(announceWait({}, write), 5000);
  assert.equal(announceWait({ [VARIABLE]: '' }, write), 5000);
  assert.equal(announceWait({ [VARIABLE]: '5000' }, write), 5000);
  assert.deepEqual(lines, []);
  assert.equal(announceWait({ [VARIABLE]: '15000' }, write), 15000);
  assert.deepEqual(lines, ['wait deadline 15000ms']);
  assert.throws(() => announceWait({ [VARIABLE]: 'abc' }, write), { message: rejected('abc') });
  assert.deepEqual(lines, ['wait deadline 15000ms']);
});

test('a test process keeps the caller wait deadline and drops a blank or injected one', () => {
  const extra = { PRAKARI_DEMO_URL: 'http://127.0.0.1:9', [VARIABLE]: '999' };
  assert.deepEqual(browserTestEnv({ OTHER: '1', [VARIABLE]: '15000' }, extra), {
    OTHER: '1',
    [VARIABLE]: '15000',
    PRAKARI_DEMO_URL: 'http://127.0.0.1:9',
  });
  const unset = browserTestEnv({ OTHER: '1' }, extra);
  assert.equal(Object.hasOwn(unset, VARIABLE), false);
  assert.equal(unset.OTHER, '1');
  assert.equal(unset.PRAKARI_DEMO_URL, 'http://127.0.0.1:9');
  const blank = browserTestEnv({ OTHER: '1', [VARIABLE]: '' }, extra);
  assert.equal(Object.hasOwn(blank, VARIABLE), false);
  assert.equal(blank.OTHER, '1');
  assert.equal(blank.PRAKARI_DEMO_URL, 'http://127.0.0.1:9');
});

test('an invalid wait deadline stops the runner before it starts', () => {
  for (const raw of ['0', '999', 'abc', '200000']) {
    const result = runRunner(runnerEnv({ [VARIABLE]: raw }));
    assert.equal(result.status, 1, result.stderr);
    assert.equal(result.stdout, '');
    assert.equal(result.stderr, `${rejected(raw)}\n`);
  }
});

test('the runner prints the wait deadline first when it is not 5000', () => {
  const result = runRunner(runnerEnv({ [VARIABLE]: '15000', PRAKARI_BROWSER_SLOTS: 'nope' }));
  assert.equal(result.status, 1, result.stderr);
  assert.equal(result.stdout, '');
  assert.equal(result.stderr, 'wait deadline 15000ms\nPRAKARI_BROWSER_SLOTS must be a non-negative integer\n');
});

test('the runner prints no wait deadline when the variable is unset', () => {
  const result = runRunner(runnerEnv({ [VARIABLE]: undefined, PRAKARI_BROWSER_SLOTS: 'nope' }));
  assert.equal(result.status, 1, result.stderr);
  assert.equal(result.stdout, '');
  assert.equal(result.stderr, 'PRAKARI_BROWSER_SLOTS must be a non-negative integer\n');
});

test('a chart wait uses 5000 when the deadline variable is unset', () => {
  const result = chartWait(undefined);
  assert.equal(result.status, 0, result.stderr);
  assert.equal(result.stdout, '5000');
});

test('a chart wait uses PRAKARI_TEST_WAIT_MS when it is set', () => {
  const result = chartWait('15000');
  assert.equal(result.status, 0, result.stderr);
  assert.equal(result.stdout, '15000');
});
