import assert from 'node:assert/strict';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';

import {
  FAILURES_DIRECTORY,
  FAILURE_KEEP_COUNT,
  failureDirectoryName,
  failureEntriesToPrune,
  failureOutputLine,
  failureSummaryTail,
  retainFailure,
  type FailureIo,
  type FailureKeepInput,
  type FailureLogPaths,
} from './failures.ts';
import { exitCode, formatSummary } from './shards.ts';

const AT = new Date('2026-11-21T15:00:00.000Z');
const STAMP = '2026-11-21T150000.000Z';
const COMMON = '/repo/git';
const FILE = '/wt/ui/browser-tests/keyboard-menu.test.ts';

function scratch(): string {
  return mkdtempSync(join(tmpdir(), 'prakari-failures-'));
}

function writeLog(directory: string, name: string, text: string): string {
  mkdirSync(directory, { recursive: true });
  const path = join(directory, name);
  writeFileSync(path, text);
  return path;
}

function sources(directory: string, label: string, database: boolean): FailureLogPaths {
  return {
    tests: writeLog(directory, `${label}-tests.log`, `${label} tests failed: kept-evidence`),
    demo: writeLog(directory, `${label}-demo.log`, `${label} demo listening`),
    database: database ? writeLog(directory, `${label}-database.log`, `${label} database listening`) : null,
  };
}

function input(fields: Partial<FailureKeepInput> & Pick<FailureKeepInput, 'code' | 'gitCommonDir' | 'logs'>): FailureKeepInput {
  return {
    thrownError: null,
    branch: 'main',
    file: FILE,
    at: AT,
    runnerError: null,
    ...fields,
  };
}

function memoryIo(present: Record<string, string>) {
  const files = new Map<string, string>();
  const made: string[] = [];
  const listed: string[] = [];
  const io: FailureIo = {
    exists(path: string): boolean {
      return Object.hasOwn(present, path);
    },
    copy(from: string, to: string): void {
      if (!Object.hasOwn(present, from)) throw new Error(`missing ${from}`);
      files.set(to, present[from]);
    },
    write(path: string, text: string): void {
      files.set(path, text);
    },
    read(path: string): string {
      throw new Error(`unexpected read ${path}`);
    },
    mkdir(path: string): void {
      made.push(path);
    },
    readNames(directory: string): string[] {
      listed.push(directory);
      return [];
    },
    remove(path: string): void {
      throw new Error(`unexpected remove ${path}`);
    },
  };
  return { io, files, made, listed };
}

function keptEntries(files: Map<string, string>): [string, string][] {
  return [...files.entries()].sort((left, right) => left[0].localeCompare(right[0]));
}

function keptDirectory(stem: string, branch = 'main'): string {
  return join(COMMON, FAILURES_DIRECTORY, `${STAMP}-${branch}-${stem}`);
}

test('a failure directory name is one segment and a slash in the branch does not open another', () => {
  assert.equal(FAILURE_KEEP_COUNT, 30);
  assert.equal(failureDirectoryName(AT, 'feature/x', FILE), `${STAMP}-feature-x-keyboard-menu`);
  assert.equal(failureDirectoryName(AT, 'feature/x', FILE).includes('/'), false);
});

test('prune keeps the newest thirty matching names and never names a foreign entry', () => {
  const matching = Array.from({ length: 31 }, (_, index) => `2026-01-01T000000.${String(index).padStart(3, '0')}Z-main-old`);
  const names = [...matching, 'foreign-notes', 'README.md'];
  assert.deepEqual(failureEntriesToPrune(names), ['2026-01-01T000000.000Z-main-old']);
  assert.deepEqual(failureEntriesToPrune(matching.slice(0, 30)), []);
  assert.deepEqual(failureEntriesToPrune(['foreign-notes']), []);
});

test('the summary names a kept directory or the original logs and leaves the count lines unchanged', () => {
  const kept = `/repo/.git/${FAILURES_DIRECTORY}/${STAMP}-main-b`;
  assert.equal(failureSummaryTail({ code: 0, keptDirectory: kept }), '');
  assert.equal(failureSummaryTail({ code: 1, keptDirectory: kept }), ` kept ${kept}`);
  assert.equal(
    failureSummaryTail({ code: 1, keptDirectory: null, logs: { tests: '/tmp/c-tests.log', demo: '/tmp/c-demo.log', database: null } }),
    ' logs tests /tmp/c-tests.log demo /tmp/c-demo.log',
  );
  assert.equal(
    failureSummaryTail({ code: 1, keptDirectory: null, logs: { tests: '/tmp/c-tests.log', demo: '/tmp/c-demo.log', database: '/tmp/c-database.log' } }),
    ' logs tests /tmp/c-tests.log demo /tmp/c-demo.log database /tmp/c-database.log',
  );
  assert.equal(
    failureSummaryTail({ code: 1, keptDirectory: null, logs: { tests: null, demo: '/tmp/c-demo.log', database: '/tmp/c-database.log' } }),
    ' logs demo /tmp/c-demo.log database /tmp/c-database.log',
  );
  assert.equal(
    failureOutputLine('browser-tests/b.test.ts', kept),
    `browser-tests/b.test.ts output kept at ${kept}`,
  );
  const summary = formatSummary(
    [
      { file: 'browser-tests/b.test.ts', code: 1, milliseconds: 2500, keptDirectory: kept, logs: { tests: '/tmp/b-tests.log', demo: '/tmp/b-demo.log', database: '/tmp/b-database.log' }, tail: ` kept ${kept}` },
      { file: 'browser-tests/a.test.ts', code: 0, milliseconds: 1000, tail: '' },
      { file: 'browser-tests/c.test.ts', code: 1, milliseconds: 500, keptDirectory: null, logs: { tests: '/tmp/c-tests.log', demo: '/tmp/c-demo.log', database: null }, tail: ' logs tests /tmp/c-tests.log demo /tmp/c-demo.log' },
    ],
    4000,
  );
  assert.equal(
    summary,
    [
      'PASS a.test.ts 1.0s',
      `FAIL b.test.ts 2.5s kept ${kept}`,
      'FAIL c.test.ts 0.5s logs tests /tmp/c-tests.log demo /tmp/c-demo.log',
      '1 passed, 2 failed of 3 files in 4.0s',
      'failing files: b.test.ts, c.test.ts',
    ].join('\n'),
  );
});

test('a passing file keeps nothing and a checkout with no git common directory keeps nothing', () => {
  const root = scratch();
  try {
    const common = join(root, 'git');
    const failures = join(common, FAILURES_DIRECTORY);
    mkdirSync(join(failures, '2026-01-01T000000.000Z-main-old'), { recursive: true });
    mkdirSync(join(failures, 'foreign-notes'), { recursive: true });
    writeFileSync(join(failures, 'foreign-notes', 'keep.txt'), 'leave me');
    const before = readdirSync(failures).sort();
    const logs = sources(join(root, 'logs'), 'pass', false);
    const passed = retainFailure(input({ code: 0, gitCommonDir: common, logs }));
    assert.deepEqual(passed, { directory: null, warning: null, tail: '' });
    assert.deepEqual(readdirSync(failures).sort(), before);
    assert.equal(existsSync(join(failures, `${STAMP}-main-keyboard-menu`)), false);
    const outside = retainFailure(input({ code: 1, gitCommonDir: null, logs }));
    assert.deepEqual(outside, {
      directory: null,
      warning: null,
      tail: ` logs tests ${logs.tests} demo ${logs.demo}`,
    });
    assert.deepEqual(readdirSync(failures).sort(), before);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

test('a failure with no git common directory names only the log paths that are known', () => {
  const { io, files, made } = memoryIo({});
  const kept = retainFailure(input({
    code: null,
    thrownError: 'database exited before http://127.0.0.1:18401/ was ready',
    gitCommonDir: null,
    file: '/wt/ui/browser-tests/sign-in.test.ts',
    logs: { tests: null, demo: '/logs/demo.log', database: '/logs/database.log' },
  }), io);
  assert.deepEqual(kept, {
    directory: null,
    warning: null,
    tail: ' logs demo /logs/demo.log database /logs/database.log',
  });
  assert.deepEqual(made, []);
  assert.deepEqual(keptEntries(files), []);
});

test('a passing file keeps nothing and the summary tail is empty', () => {
  const { io, files, made } = memoryIo({
    '/logs/tests.log': 'tests passed',
    '/logs/demo.log': 'demo listening on 18400',
    '/logs/database.log': 'database listening on 18401',
  });
  const kept = retainFailure(input({
    code: 0,
    gitCommonDir: COMMON,
    logs: { tests: '/logs/tests.log', demo: '/logs/demo.log', database: '/logs/database.log' },
  }), io);
  assert.deepEqual(kept, { directory: null, warning: null, tail: '' });
  assert.deepEqual(made, []);
  assert.deepEqual(keptEntries(files), []);
});

test('a failed test keeps the test demo and database logs and no runner log', () => {
  const present = {
    '/logs/tests.log': 'assertion failed: kept-evidence',
    '/logs/demo.log': 'demo listening on 18400',
    '/logs/database.log': 'database listening on 18401',
  };
  const { io, files, made, listed } = memoryIo(present);
  const directory = keptDirectory('chart-entry');
  const kept = retainFailure(input({
    code: 1,
    gitCommonDir: COMMON,
    file: '/wt/ui/browser-tests/chart-entry.test.ts',
    logs: { tests: '/logs/tests.log', demo: '/logs/demo.log', database: '/logs/database.log' },
  }), io);
  assert.deepEqual(kept, { directory, warning: null, tail: ` kept ${directory}` });
  assert.deepEqual(made, [directory]);
  assert.deepEqual(listed, [join(COMMON, FAILURES_DIRECTORY)]);
  assert.deepEqual(keptEntries(files), [
    [join(directory, 'database.log'), 'database listening on 18401'],
    [join(directory, 'demo.log'), 'demo listening on 18400'],
    [join(directory, 'tests.log'), 'assertion failed: kept-evidence'],
  ]);
});

test('a demo that never becomes ready keeps the demo log and the runner log', () => {
  const present = { '/logs/demo.log': 'unknown argument --not-a-real-flag' };
  const { io, files, made } = memoryIo(present);
  const directory = keptDirectory('zz-temp-fail');
  const runner = 'demo exited before http://127.0.0.1:18400/ was ready';
  const kept = retainFailure(input({
    code: null,
    gitCommonDir: COMMON,
    file: '/wt/ui/browser-tests/zz-temp-fail.test.ts',
    logs: { tests: '/logs/tests.log', demo: '/logs/demo.log', database: null },
    runnerError: runner,
  }), io);
  assert.deepEqual(kept, { directory, warning: null, tail: ` kept ${directory}` });
  assert.deepEqual(made, [directory]);
  assert.deepEqual(keptEntries(files), [
    [join(directory, 'demo.log'), 'unknown argument --not-a-real-flag'],
    [join(directory, 'runner.log'), runner],
  ]);
});

test('a database server that exits keeps the demo and database logs and the runner log', () => {
  const present = {
    '/logs/demo.log': 'demo listening on 18400',
    '/logs/database.log': 'database exited before it was listening',
  };
  const { io, files } = memoryIo(present);
  const directory = keptDirectory('sign-in');
  const runner = 'database exited before http://127.0.0.1:18401/ was ready';
  const kept = retainFailure(input({
    code: null,
    gitCommonDir: COMMON,
    file: '/wt/ui/browser-tests/sign-in.test.ts',
    logs: { tests: null, demo: '/logs/demo.log', database: '/logs/database.log' },
    runnerError: runner,
  }), io);
  assert.deepEqual(kept, { directory, warning: null, tail: ` kept ${directory}` });
  assert.deepEqual(keptEntries(files), [
    [join(directory, 'database.log'), 'database exited before it was listening'],
    [join(directory, 'demo.log'), 'demo listening on 18400'],
    [join(directory, 'runner.log'), runner],
  ]);
});

test('a thrown error with no logs keeps only the runner log', () => {
  const { io, files, made } = memoryIo({});
  const directory = keptDirectory('keyboard-menu');
  const kept = retainFailure(input({
    code: null,
    thrownError: 'read of the file list failed',
    gitCommonDir: COMMON,
    logs: { tests: null, demo: null, database: null },
  }), io);
  assert.deepEqual(kept, { directory, warning: null, tail: ` kept ${directory}` });
  assert.deepEqual(made, [directory]);
  assert.deepEqual(keptEntries(files), [[join(directory, 'runner.log'), 'read of the file list failed']]);
});

test('a failure that copied nothing and has no runner text keeps a runner log naming the exit code', () => {
  const { io, files } = memoryIo({});
  const directory = keptDirectory('silent');
  const kept = retainFailure(input({
    code: 2,
    gitCommonDir: COMMON,
    file: '/wt/ui/browser-tests/silent.test.ts',
    logs: { tests: '/logs/tests.log', demo: '/logs/demo.log', database: null },
  }), io);
  assert.deepEqual(kept, { directory, warning: null, tail: ` kept ${directory}` });
  assert.deepEqual(keptEntries(files), [[join(directory, 'runner.log'), 'test process exited with code 2']]);
});

test('two failed files in one run get two directories with the logs copied after the names', () => {
  const root = scratch();
  try {
    const common = join(root, 'git');
    const logs = join(root, 'logs');
    const alpha = sources(logs, 'alpha', true);
    const beta = sources(logs, 'beta', false);
    const first = retainFailure(input({
      code: 1,
      gitCommonDir: common,
      file: '/wt/ui/browser-tests/alpha.test.ts',
      logs: alpha,
    }));
    const second = retainFailure(input({
      code: 1,
      gitCommonDir: common,
      file: '/wt/ui/browser-tests/beta.test.ts',
      logs: beta,
    }));
    const alphaDir = join(common, FAILURES_DIRECTORY, `${STAMP}-main-alpha`);
    const betaDir = join(common, FAILURES_DIRECTORY, `${STAMP}-main-beta`);
    assert.deepEqual(first, { directory: alphaDir, warning: null, tail: ` kept ${alphaDir}` });
    assert.deepEqual(second, { directory: betaDir, warning: null, tail: ` kept ${betaDir}` });
    assert.equal(readFileSync(join(alphaDir, 'tests.log'), 'utf8'), 'alpha tests failed: kept-evidence');
    assert.equal(readFileSync(join(alphaDir, 'demo.log'), 'utf8'), 'alpha demo listening');
    assert.equal(readFileSync(join(alphaDir, 'database.log'), 'utf8'), 'alpha database listening');
    assert.equal(existsSync(join(alphaDir, 'runner.log')), false);
    assert.equal(readFileSync(join(betaDir, 'tests.log'), 'utf8'), 'beta tests failed: kept-evidence');
    assert.equal(readFileSync(join(betaDir, 'demo.log'), 'utf8'), 'beta demo listening');
    assert.equal(existsSync(join(betaDir, 'database.log')), false);
    assert.equal(existsSync(join(betaDir, 'runner.log')), false);
    assert.deepEqual(readdirSync(join(common, FAILURES_DIRECTORY)).sort(), [`${STAMP}-main-alpha`, `${STAMP}-main-beta`]);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

test('the thirty-first matching directory prunes exactly the oldest and leaves a foreign name', () => {
  const root = scratch();
  try {
    const common = join(root, 'git');
    const failures = join(common, FAILURES_DIRECTORY);
    const oldest = '2026-01-01T000000.000Z-main-old';
    const keptOlder = Array.from({ length: 29 }, (_, index) => `2026-01-01T000000.${String(index + 1).padStart(3, '0')}Z-main-old`);
    for (const name of [oldest, ...keptOlder]) mkdirSync(join(failures, name), { recursive: true });
    mkdirSync(join(failures, 'foreign-notes'), { recursive: true });
    writeFileSync(join(failures, 'foreign-notes', 'keep.txt'), 'leave me');
    const logs = sources(join(root, 'logs'), 'new', false);
    const kept = retainFailure(input({
      code: 1,
      gitCommonDir: common,
      file: '/wt/ui/browser-tests/new.test.ts',
      logs,
    }));
    const created = `${STAMP}-main-new`;
    assert.equal(kept.directory, join(failures, created));
    assert.equal(kept.warning, null);
    assert.equal(kept.tail, ` kept ${join(failures, created)}`);
    assert.equal(existsSync(join(failures, oldest)), false);
    assert.equal(existsSync(join(failures, keptOlder[0])), true);
    assert.equal(readFileSync(join(failures, 'foreign-notes', 'keep.txt'), 'utf8'), 'leave me');
    assert.equal(readFileSync(join(failures, created, 'tests.log'), 'utf8'), 'new tests failed: kept-evidence');
    assert.deepEqual(readdirSync(failures).sort(), [...keptOlder, created, 'foreign-notes'].sort());
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

test('a branch with a slash is stored as one directory under the failures root', () => {
  const root = scratch();
  try {
    const common = join(root, 'git');
    const logs = sources(join(root, 'logs'), 'slash', false);
    const kept = retainFailure(input({
      code: 1,
      gitCommonDir: common,
      branch: 'feature/x',
      logs,
    }));
    const name = `${STAMP}-feature-x-keyboard-menu`;
    assert.equal(kept.directory, join(common, FAILURES_DIRECTORY, name));
    assert.equal(kept.warning, null);
    assert.equal(kept.tail, ` kept ${join(common, FAILURES_DIRECTORY, name)}`);
    assert.equal(existsSync(join(common, FAILURES_DIRECTORY, name, 'tests.log')), true);
    assert.equal(existsSync(join(common, FAILURES_DIRECTORY, name, 'runner.log')), false);
    assert.equal(existsSync(join(common, FAILURES_DIRECTORY, 'feature')), false);
    assert.deepEqual(readdirSync(join(common, FAILURES_DIRECTORY)), [name]);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

test('a copy failure returns one warning, keeps no directory, and does not change the file result', () => {
  const root = scratch();
  try {
    const common = join(root, 'git');
    const io: FailureIo = {
      exists: () => true,
      mkdir: (path) => mkdirSync(path, { recursive: true }),
      copy: () => {
        throw new Error('disk full');
      },
      write: () => {
        throw new Error('disk full');
      },
      read: (path) => readFileSync(path, 'utf8'),
      readNames: (directory) => readdirSync(directory),
      remove: (path) => rmSync(path, { recursive: true, force: true }),
    };
    const kept = retainFailure(input({
      code: 1,
      gitCommonDir: common,
      logs: { tests: '/missing/tests.log', demo: '/missing/demo.log', database: null },
    }), io);
    assert.deepEqual(kept, {
      directory: null,
      warning: 'could not keep browser failure logs for keyboard-menu.test.ts: disk full',
      tail: ' logs tests /missing/tests.log demo /missing/demo.log',
    });
    assert.equal(existsSync(join(common, FAILURES_DIRECTORY, `${STAMP}-main-keyboard-menu`)), false);
    assert.equal(exitCode([{ file: 'keyboard-menu.test.ts', code: 1, milliseconds: 10, keptDirectory: kept.directory }]), 1);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

test('a prune failure returns one warning and still names the directory it copied', () => {
  const root = scratch();
  try {
    const common = join(root, 'git');
    const failures = join(common, FAILURES_DIRECTORY);
    for (let index = 0; index < 30; index += 1) {
      mkdirSync(join(failures, `2026-01-01T000000.${String(index).padStart(3, '0')}Z-main-old`), { recursive: true });
    }
    const logs = sources(join(root, 'logs'), 'prune', false);
    const io: FailureIo = {
      exists: (path) => existsSync(path),
      mkdir: (path) => mkdirSync(path, { recursive: true }),
      copy: (from, to) => writeFileSync(to, readFileSync(from)),
      write: (path, text) => writeFileSync(path, text),
      read: (path) => readFileSync(path, 'utf8'),
      readNames: (directory) => readdirSync(directory),
      remove: () => {
        throw new Error('busy\nstill');
      },
    };
    const kept = retainFailure(input({
      code: 1,
      gitCommonDir: common,
      file: '/wt/ui/browser-tests/new.test.ts',
      logs,
    }), io);
    const directory = join(failures, `${STAMP}-main-new`);
    assert.deepEqual(kept, { directory, warning: `could not prune browser failure logs in ${failures}: busy still`, tail: ` kept ${directory}` });
    assert.equal(readFileSync(join(directory, 'tests.log'), 'utf8'), 'prune tests failed: kept-evidence');
    assert.equal(existsSync(join(failures, '2026-01-01T000000.000Z-main-old')), true);
    assert.equal(exitCode([{ file: 'new.test.ts', code: 1, milliseconds: 10, keptDirectory: kept.directory }]), 1);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

test('a failed file keeps its own failure screenshots and not a longer-named sibling shot', () => {
  const root = scratch();
  try {
    const common = join(root, 'git');
    const tests = join(root, 'ui', 'browser-tests');
    const shots = join(root, 'ui', 'test-results', 'browser');
    mkdirSync(tests, { recursive: true });
    mkdirSync(shots, { recursive: true });
    const file = join(tests, 'keyboard-claims.test.ts');
    writeFileSync(file, "const page = new Browser('prakari-users-manager', '');\n");
    writeFileSync(join(tests, 'keyboard-claims-follow.test.ts'), "const page = new Browser('prakari-keyboard-claims-follow', '');\n");
    writeFileSync(join(tests, 'keyboard-claims.unit.test.ts'), "const page = new Browser('prakari-should-not-count', '');\n");
    writeFileSync(join(shots, 'prakari-keyboard-claims-chart.png'), 'owned-chart-png');
    writeFileSync(join(shots, 'prakari-keyboard-claims-follow-row.png'), 'sibling-follow-png');
    writeFileSync(join(shots, 'prakari-users-manager-desk.png'), 'extra-session-png');
    writeFileSync(join(shots, 'prakari-should-not-count-leak.png'), 'unit-session-png');
    writeFileSync(join(shots, 'prakari-day-book-note.png'), 'unrelated-png');
    writeFileSync(join(shots, 'notes.txt'), 'not-a-png');
    const logs = sources(join(root, 'logs'), 'shot', true);
    const kept = retainFailure(input({ code: 1, gitCommonDir: common, file, logs }));
    const directory = join(common, FAILURES_DIRECTORY, `${STAMP}-main-keyboard-claims`);
    assert.deepEqual(kept, { directory, warning: null, tail: ` kept ${directory}` });
    assert.deepEqual(readdirSync(directory).sort(), [
      'database.log',
      'demo.log',
      'prakari-keyboard-claims-chart.png',
      'prakari-users-manager-desk.png',
      'tests.log',
    ]);
    assert.equal(readFileSync(join(directory, 'prakari-keyboard-claims-chart.png'), 'utf8'), 'owned-chart-png');
    assert.equal(readFileSync(join(directory, 'prakari-users-manager-desk.png'), 'utf8'), 'extra-session-png');
    assert.equal(readFileSync(join(directory, 'tests.log'), 'utf8'), 'shot tests failed: kept-evidence');
    assert.equal(readFileSync(join(directory, 'demo.log'), 'utf8'), 'shot demo listening');
    assert.equal(readFileSync(join(directory, 'database.log'), 'utf8'), 'shot database listening');
    assert.equal(existsSync(join(directory, 'prakari-keyboard-claims-follow-row.png')), false);
    assert.equal(existsSync(join(directory, 'prakari-should-not-count-leak.png')), false);
    assert.equal(existsSync(join(directory, 'prakari-day-book-note.png')), false);
    assert.equal(existsSync(join(directory, 'notes.txt')), false);
    assert.equal(existsSync(join(directory, 'runner.log')), false);
    assert.equal(readFileSync(join(shots, 'prakari-keyboard-claims-chart.png'), 'utf8'), 'owned-chart-png');
    assert.equal(readFileSync(join(shots, 'prakari-keyboard-claims-follow-row.png'), 'utf8'), 'sibling-follow-png');
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});
