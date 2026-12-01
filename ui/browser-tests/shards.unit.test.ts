import assert from 'node:assert/strict';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';

import {
  DURATIONS_FILE,
  buildWeighting,
  chooseFiles,
  discoverTestFiles,
  durationsPath,
  exitCode,
  formatSummary,
  mergeDurations,
  parseDurations,
  recordDurations,
  sessionName,
  shardCount,
  splitShards,
} from './shards.ts';

test('discovery picks up every browser test file and no unit test file', () => {
  const root = join(import.meta.dirname, '..', '..', 'target', 'browser-tests');
  mkdirSync(root, { recursive: true });
  const directory = mkdtempSync(join(root, 'shards-unit-'));
  try {
    for (const name of ['a.test.ts', 'b-c.test.ts', 'a.unit.test.ts', 'helper.ts', 'notes.md']) writeFileSync(join(directory, name), '');
    assert.deepEqual(discoverTestFiles(directory), [join(directory, 'a.test.ts'), join(directory, 'b-c.test.ts')]);
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
});

test('every file lands in exactly one shard and all workers are used', () => {
  const files = ['a', 'b', 'c', 'd', 'e', 'f', 'g'];
  const shards = splitShards(files, 3, () => 1);
  assert.equal(shards.length, 3);
  assert.ok(shards.every((shard) => shard.length > 0));
  assert.deepEqual(shards.flat().sort(), files);
});

test('the heaviest files are placed first so shard loads stay balanced', () => {
  const sizes: Record<string, number> = { a: 1, b: 5, c: 6, d: 10 };
  const shards = splitShards(Object.keys(sizes), 2, (file) => sizes[file]);
  assert.deepEqual(shards, [['d', 'a'], ['c', 'b']]);
});

test('no more shards than files are created', () => {
  assert.deepEqual(splitShards(['a', 'b'], 5, () => 1), [['a'], ['b']]);
});

test('shard count defaults to ten and rejects anything but a positive integer', () => {
  assert.equal(shardCount({}), 10);
  assert.equal(shardCount({ PRAKARI_TEST_SHARDS: '2' }), 2);
  assert.throws(() => shardCount({ PRAKARI_TEST_SHARDS: '0' }), /positive integer/);
  assert.throws(() => shardCount({ PRAKARI_TEST_SHARDS: 'x' }), /positive integer/);
});

test('the agent-browser session of a file is its stem, wherever the file lives', () => {
  assert.equal(sessionName('/somewhere/browser-tests/chart-view.test.ts'), 'prakari-chart-view');
});

test('the summary names every failing file and counts passes and failures', () => {
  const summary = formatSummary(
    [
      { file: 'browser-tests/b.test.ts', code: 1, milliseconds: 2500 },
      { file: 'browser-tests/a.test.ts', code: 0, milliseconds: 1000 },
      { file: 'browser-tests/c.test.ts', code: 1, milliseconds: 500 },
    ],
    4000,
  );
  assert.equal(
    summary,
    [
      'PASS a.test.ts 1.0s',
      'FAIL b.test.ts 2.5s',
      'FAIL c.test.ts 0.5s',
      '1 passed, 2 failed of 3 files in 4.0s',
      'failing files: b.test.ts, c.test.ts',
    ].join('\n'),
  );
});

test('the files run by default are exactly the browser specs in the real directory', () => {
  const directory = import.meta.dirname;
  const listed = readdirSync(directory).filter((name) => /\.test\.ts$/.test(name) && !/\.unit\.test\.ts$/.test(name)).map((name) => join(directory, name));
  assert.ok(listed.length > 0);
  assert.deepEqual(chooseFiles([], directory), listed.sort());
});

test('named files win over discovery and absolute paths are kept', () => {
  assert.deepEqual(chooseFiles(['/abs/x.test.ts'], import.meta.dirname), ['/abs/x.test.ts']);
  assert.deepEqual(chooseFiles(['rel/y.test.ts'], import.meta.dirname), [join(process.cwd(), 'rel/y.test.ts')]);
});

test('the exit code is non-zero when any file failed and zero when all passed', () => {
  const pass = { file: 'a', code: 0, milliseconds: 1 };
  const fail = { file: 'b', code: 1, milliseconds: 1 };
  assert.equal(exitCode([pass, pass]), 0);
  assert.equal(exitCode([pass, fail, pass]), 1);
  assert.equal(exitCode([fail]), 1);
});

test('the runner takes its file list and exit code from the tested functions, with no list of its own', () => {
  const source = readFileSync(join(import.meta.dirname, 'run.ts'), 'utf8');
  assert.ok(source.includes('chooseFiles(process.argv.slice(2), import.meta.dirname)'));
  assert.ok(source.includes('return exitCode(results);'));
  assert.ok(!source.includes('.test.ts'));
});

test('the runner starts the demo server with every weekday open so no test depends on the day it runs', () => {
  const runner = readFileSync(join(import.meta.dirname, 'run.ts'), 'utf8');
  const office = readFileSync(join(import.meta.dirname, 'demo-office.ts'), 'utf8');
  assert.ok(runner.includes('demoOfficeArgs(pair.demo, demoShareDirectory)'));
  assert.ok(runner.includes('prepareDemoOffice(repoRoot, uiDir, process.env)'));
  assert.ok(office.includes("['--demo-every-day', '--test-clock', '--bind', `127.0.0.1:${port}`, '--share', shareDirectory]"));
  assert.ok(!runner.includes("'--demo',"));
  assert.ok(!office.includes("'--demo',"));
});

test('recorded slowest thin files land in separate shards', () => {
  const dir = '/wt/ui/browser-tests';
  const files = [
    'big-1.test.ts',
    'big-2.test.ts',
    'big-3.test.ts',
    'role-walk-a.test.ts',
    'role-walk-b.test.ts',
    'role-walk-c.test.ts',
  ].map((name) => join(dir, name));
  const sizes: Record<string, number> = {
    [join(dir, 'big-1.test.ts')]: 10000,
    [join(dir, 'big-2.test.ts')]: 9000,
    [join(dir, 'big-3.test.ts')]: 8000,
    [join(dir, 'role-walk-a.test.ts')]: 480,
    [join(dir, 'role-walk-b.test.ts')]: 480,
    [join(dir, 'role-walk-c.test.ts')]: 480,
  };
  const bySize = splitShards(files, 3, (file) => sizes[file]);
  const thinNames = ['role-walk-a.test.ts', 'role-walk-b.test.ts', 'role-walk-c.test.ts'];
  const thinSizeShards = new Set(thinNames.map((name) => bySize.findIndex((shard) => shard.includes(join(dir, name)))));
  assert.equal(thinSizeShards.size, 1);

  const record = {
    'big-1.test.ts': 20,
    'big-2.test.ts': 18,
    'big-3.test.ts': 16,
    'role-walk-a.test.ts': 130,
    'role-walk-b.test.ts': 110,
    'role-walk-c.test.ts': 95,
  };
  const weighting = buildWeighting(files, record, (file) => sizes[file]);
  assert.equal(weighting.summary, 'weights: measured for 6 of 6 files');
  const byTime = splitShards(files, 3, weighting.weight);
  const thinTimeShards = new Set(thinNames.map((name) => byTime.findIndex((shard) => shard.includes(join(dir, name)))));
  assert.equal(thinTimeShards.size, 3);
  assert.deepEqual(byTime, [
    [join(dir, 'role-walk-a.test.ts')],
    [join(dir, 'role-walk-b.test.ts'), join(dir, 'big-2.test.ts')],
    [join(dir, 'role-walk-c.test.ts'), join(dir, 'big-1.test.ts'), join(dir, 'big-3.test.ts')],
  ]);
});

test('unrecorded files weigh byte size times median seconds per byte of recorded files', () => {
  const dir = '/wt/ui/browser-tests';
  const pathOf = (name: string) => join(dir, name);
  const sizes: Record<string, number> = {
    [pathOf('a.test.ts')]: 1000,
    [pathOf('b.test.ts')]: 1000,
    [pathOf('c.test.ts')]: 1000,
    [pathOf('new.test.ts')]: 500,
    [pathOf('empty.test.ts')]: 0,
  };
  const size = (file: string) => sizes[file];

  const odd = buildWeighting(
    [pathOf('a.test.ts'), pathOf('b.test.ts'), pathOf('c.test.ts'), pathOf('new.test.ts')],
    { 'a.test.ts': 10, 'b.test.ts': 20, 'c.test.ts': 100, 'absent.test.ts': 9999 },
    size,
  );
  assert.equal(odd.summary, 'weights: measured for 3 of 4 files');
  assert.equal(odd.weight(pathOf('a.test.ts')), 10);
  assert.equal(odd.weight(pathOf('new.test.ts')), 10);

  const even = buildWeighting(
    [pathOf('a.test.ts'), pathOf('b.test.ts'), pathOf('new.test.ts')],
    { 'a.test.ts': 10, 'b.test.ts': 30 },
    size,
  );
  assert.equal(even.summary, 'weights: measured for 2 of 3 files');
  assert.equal(even.weight(pathOf('new.test.ts')), 10);

  const single = buildWeighting(
    [pathOf('a.test.ts'), pathOf('new.test.ts')],
    { 'a.test.ts': 40 },
    size,
  );
  assert.equal(single.summary, 'weights: measured for 1 of 2 files');
  assert.equal(single.weight(pathOf('new.test.ts')), 20);
  assert.ok(Number.isFinite(single.weight(pathOf('new.test.ts'))));

  const zero = buildWeighting(
    [pathOf('new.test.ts')],
    { 'other.test.ts': 40 },
    size,
  );
  assert.equal(zero.summary, 'weights: file size');
  assert.equal(zero.weight(pathOf('new.test.ts')), 500);
  assert.ok(Number.isFinite(zero.weight(pathOf('new.test.ts'))));

  const zeroByteMeasured = buildWeighting(
    [pathOf('empty.test.ts'), pathOf('new.test.ts')],
    { 'empty.test.ts': 25 },
    size,
  );
  assert.equal(zeroByteMeasured.summary, 'weights: measured for 1 of 2 files');
  assert.equal(zeroByteMeasured.weight(pathOf('new.test.ts')), 25);
  assert.ok(Number.isFinite(zeroByteMeasured.weight(pathOf('new.test.ts'))));
});

test('missing empty and malformed duration records match the size-only split', () => {
  const dir = '/wt/ui/browser-tests';
  const files = ['a.test.ts', 'b.test.ts', 'c.test.ts', 'd.test.ts', 'e.test.ts'].map((name) => join(dir, name));
  const sizes: Record<string, number> = {
    [files[0]]: 1200,
    [files[1]]: 4800,
    [files[2]]: 3100,
    [files[3]]: 900,
    [files[4]]: 6500,
  };
  const size = (file: string) => sizes[file];
  const expected = splitShards(files, 3, size);

  const cases: unknown[] = [
    undefined,
    null,
    {},
    parseDurations('{not valid json'),
    parseDurations('[]'),
    parseDurations('null'),
    parseDurations('"text"'),
    {
      'a.test.ts': -5,
      'b.test.ts': 0,
      'c.test.ts': Number.NaN,
      'd.test.ts': Number.POSITIVE_INFINITY,
      'e.test.ts': '12',
    },
  ];
  for (const record of cases) {
    const weighting = buildWeighting(files, record, size);
    assert.equal(weighting.summary, 'weights: file size');
    assert.deepEqual(splitShards(files, 3, weighting.weight), expected);
  }
});

test('weighted sharding is deterministic for the same record and file list', () => {
  const dir = '/wt/ui/browser-tests';
  const files = ['a.test.ts', 'b.test.ts', 'c.test.ts', 'd.test.ts', 'e.test.ts', 'f.test.ts'].map((name) => join(dir, name));
  const sizes: Record<string, number> = {
    [files[0]]: 1000,
    [files[1]]: 2000,
    [files[2]]: 2000,
    [files[3]]: 3000,
    [files[4]]: 1500,
    [files[5]]: 2500,
  };
  const record = { 'a.test.ts': 20, 'b.test.ts': 40, 'd.test.ts': 40 };
  const first = splitShards(files, 3, buildWeighting(files, record, (file) => sizes[file]).weight);
  const second = splitShards(files, 3, buildWeighting(files, record, (file) => sizes[file]).weight);
  assert.deepEqual(first, second);
});

test('merging results updates passed files keeps failed and unrun files keeps every other entry and ignores invalid entries', () => {
  const dir = '/wt/ui/browser-tests';
  const existing = {
    'passed.test.ts': 12.5,
    'failed.test.ts': 30,
    'unrun.test.ts': 45,
    'deleted.test.ts': 60,
    'negative.test.ts': -4,
    'zero.test.ts': 0,
    'nan.test.ts': Number.NaN,
    'infinite.test.ts': Number.POSITIVE_INFINITY,
    'text.test.ts': '15',
    'nil.test.ts': null,
  };
  const results = [
    { file: join(dir, 'passed.test.ts'), code: 0, milliseconds: 18250 },
    { file: join(dir, 'new-pass.test.ts'), code: 0, milliseconds: 9500 },
    { file: join(dir, 'failed.test.ts'), code: 1, milliseconds: 1200 },
    { file: join(dir, 'new-fail.test.ts'), code: 1, milliseconds: 800 },
  ];

  assert.deepEqual(mergeDurations(existing, results), {
    'deleted.test.ts': 60,
    'failed.test.ts': 30,
    'new-pass.test.ts': 9.5,
    'passed.test.ts': 18.25,
    'unrun.test.ts': 45,
  });

  assert.deepEqual(mergeDurations('not an object', results), {
    'new-pass.test.ts': 9.5,
    'passed.test.ts': 18.25,
  });
});

test('a record entry for a file missing from this worktree survives a merge', () => {
  const dir = '/wt/ui/browser-tests';
  const existing = {
    'a.test.ts': 10,
    'b.test.ts': 25,
    'c.test.ts': 72.5,
  };
  const results = [
    { file: join(dir, 'a.test.ts'), code: 0, milliseconds: 14000 },
    { file: join(dir, 'b.test.ts'), code: 0, milliseconds: 19500 },
  ];

  const merged = mergeDurations(existing, results);
  assert.deepEqual(merged, {
    'a.test.ts': 14,
    'b.test.ts': 19.5,
    'c.test.ts': 72.5,
  });
  assert.equal(merged['c.test.ts'], 72.5);
});

test('recording durations writes the merged record to disk and leaves no temporary file', () => {
  const directory = mkdtempSync(join(tmpdir(), 'prakari-durations-'));
  try {
    const recordPath = join(directory, DURATIONS_FILE);
    const warning = recordDurations(recordPath, [
      { file: '/wt/ui/browser-tests/b.test.ts', code: 0, milliseconds: 7250 },
      { file: '/wt/ui/browser-tests/a.test.ts', code: 0, milliseconds: 12500 },
      { file: '/wt/ui/browser-tests/c.test.ts', code: 1, milliseconds: 4000 },
    ]);
    assert.equal(warning, null);
    assert.deepEqual(JSON.parse(readFileSync(recordPath, 'utf8')), {
      'a.test.ts': 12.5,
      'b.test.ts': 7.25,
    });
    assert.deepEqual(readdirSync(directory), [DURATIONS_FILE]);
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
});

test('recording durations keeps a failed file previous time on disk and leaves no temporary file', () => {
  const directory = mkdtempSync(join(tmpdir(), 'prakari-durations-'));
  try {
    const recordPath = join(directory, DURATIONS_FILE);
    assert.equal(
      recordDurations(recordPath, [
        { file: '/wt/ui/browser-tests/a.test.ts', code: 0, milliseconds: 12500 },
        { file: '/wt/ui/browser-tests/b.test.ts', code: 0, milliseconds: 30000 },
      ]),
      null,
    );
    assert.equal(
      recordDurations(recordPath, [
        { file: '/wt/ui/browser-tests/a.test.ts', code: 0, milliseconds: 15000 },
        { file: '/wt/ui/browser-tests/b.test.ts', code: 1, milliseconds: 2000 },
      ]),
      null,
    );
    assert.deepEqual(JSON.parse(readFileSync(recordPath, 'utf8')), {
      'a.test.ts': 15,
      'b.test.ts': 30,
    });
    assert.deepEqual(readdirSync(directory), [DURATIONS_FILE]);
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
});

test('recording durations replaces a malformed existing file with a valid record and leaves no temporary file', () => {
  const directory = mkdtempSync(join(tmpdir(), 'prakari-durations-'));
  try {
    const recordPath = join(directory, DURATIONS_FILE);
    writeFileSync(recordPath, '{not json');
    assert.equal(
      recordDurations(recordPath, [
        { file: '/wt/ui/browser-tests/a.test.ts', code: 0, milliseconds: 8500 },
      ]),
      null,
    );
    assert.deepEqual(JSON.parse(readFileSync(recordPath, 'utf8')), {
      'a.test.ts': 8.5,
    });
    assert.deepEqual(readdirSync(directory), [DURATIONS_FILE]);
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
});

test('an unwritable record directory returns one warning naming the path and the error and does not throw', () => {
  const directory = mkdtempSync(join(tmpdir(), 'prakari-durations-'));
  try {
    const missingDirectory = join(directory, 'missing-dir');
    const recordPath = join(missingDirectory, DURATIONS_FILE);
    const warning = recordDurations(recordPath, [
      { file: '/wt/ui/browser-tests/a.test.ts', code: 0, milliseconds: 4000 },
    ]);
    assert.equal(typeof warning, 'string');
    assert.ok(warning !== null);
    assert.ok(warning.includes(recordPath));
    assert.ok(/ENOENT|no such file/i.test(warning));
    assert.ok(!warning.includes('\n') && !warning.includes('\r'));
    assert.equal(existsSync(missingDirectory), false);
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
});

test('a failing rename cleans up the temporary file and returns one warning naming the path and error', () => {
  const directory = mkdtempSync(join(tmpdir(), 'prakari-durations-'));
  try {
    const recordPath = join(directory, DURATIONS_FILE);
    const warning = recordDurations(
      recordPath,
      [{ file: '/wt/ui/browser-tests/a.test.ts', code: 0, milliseconds: 4000 }],
      {
        read: () => null,
        write: (file, text) => writeFileSync(file, text),
        rename: () => {
          throw new Error('disk full\nno space left');
        },
      },
    );
    assert.equal(typeof warning, 'string');
    assert.ok(warning !== null);
    assert.ok(warning.includes(recordPath));
    assert.ok(warning.includes('disk full'));
    assert.ok(!warning.includes('\n') && !warning.includes('\r'));
    assert.deepEqual(readdirSync(directory), []);
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
});

test('the runner uses shared measured weights and atomic duration persistence through shards helpers', () => {
  assert.equal(DURATIONS_FILE, 'prakari-browser-durations.json');
  assert.equal(durationsPath('/repo/.git'), join('/repo/.git', 'prakari-browser-durations.json'));
  const runner = readFileSync(join(import.meta.dirname, 'run.ts'), 'utf8');
  assert.ok(runner.includes('durationsPath('));
  assert.ok(runner.includes('parseDurations('));
  assert.ok(runner.includes('buildWeighting(files, readDurations(recordPath), fileSize)'));
  assert.ok(runner.includes('splitShards(files, shardCount(process.env), weighting.weight)'));
  assert.ok(runner.includes('console.error(weighting.summary)'));
  assert.ok(runner.includes('if (!stopping && recordPath !== null)'));
  assert.ok(runner.includes('const warning = recordDurations(recordPath, results);'));
  assert.ok(runner.includes('if (warning !== null) console.error(warning);'));
  assert.ok(!runner.includes('discoverTestFiles'));
  assert.ok(!runner.includes('splitShards(files, shardCount(process.env), fileSize)'));
});
