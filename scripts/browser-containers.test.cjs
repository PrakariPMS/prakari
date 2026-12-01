const test = require('node:test');
const assert = require('node:assert/strict');
const path = require('node:path');

const runner = require('./browser-containers');

test('parseArgs applies defaults and reads env overrides', () => {
  const defaults = runner.parseArgs([], {});
  assert.deepEqual(defaults, {
    chunks: 8,
    cpus: 2,
    memory: '2G',
    innerShards: 1,
    waitMs: 15_000,
    image: 'prakari-e2e:latest',
    skipBuild: false,
    mountTests: true,
    files: [],
  });

  const fromEnv = runner.parseArgs(['--skip-build', 'timecop.test.ts'], {
    PRAKARI_CONTAINER_CHUNKS: '6',
    PRAKARI_TEST_WAIT_MS: '20000',
    PRAKARI_E2E_IMAGE: 'custom:tag',
  });
  assert.equal(fromEnv.chunks, 6);
  assert.equal(fromEnv.waitMs, 20_000);
  assert.equal(fromEnv.image, 'custom:tag');
  assert.equal(fromEnv.skipBuild, true);
  assert.deepEqual(fromEnv.files, ['timecop.test.ts']);
});

test('parseArgs validates flags and rejects unknown options or invalid memory', () => {
  const parsed = runner.parseArgs([
    '--chunks',
    '12',
    '--cpus',
    '3',
    '--memory',
    '4096M',
    '--inner-shards',
    '2',
    '--wait-ms',
    '10000',
    '--image',
    'local/e2e:dev',
    '--no-mount-tests',
    'a.test.ts',
    'b.test.ts',
  ], {});
  assert.equal(parsed.chunks, 12);
  assert.equal(parsed.cpus, 3);
  assert.equal(parsed.memory, '4096M');
  assert.equal(parsed.innerShards, 2);
  assert.equal(parsed.waitMs, 10_000);
  assert.equal(parsed.image, 'local/e2e:dev');
  assert.equal(parsed.mountTests, false);
  assert.deepEqual(parsed.files, ['a.test.ts', 'b.test.ts']);

  assert.throws(() => runner.parseArgs(['--chunks', '0'], {}), /positive integer/);
  assert.throws(() => runner.parseArgs(['--memory', 'big'], {}), /--memory/);
  assert.throws(() => runner.parseArgs(['--unknown'], {}), /unknown option/);
});

test('splitWeightedChunks balances heavy files across separate chunks', () => {
  const files = ['/t/a.test.ts', '/t/b.test.ts', '/t/c.test.ts', '/t/d.test.ts'];
  const weights = {
    '/t/a.test.ts': 140,
    '/t/b.test.ts': 130,
    '/t/c.test.ts': 20,
    '/t/d.test.ts': 10,
  };
  const chunks = runner.splitWeightedChunks(files, 2, (file) => weights[file]);
  assert.equal(chunks.length, 2);
  assert.deepEqual(chunks[0], ['/t/a.test.ts', '/t/d.test.ts']);
  assert.deepEqual(chunks[1], ['/t/b.test.ts', '/t/c.test.ts']);
});

test('containerRunArgs mounts logs and readonly tests and passes relative browser-tests paths', () => {
  const args = runner.containerRunArgs({
    name: 'prakari-e2e-1-c0',
    image: 'prakari-e2e:latest',
    cpus: 2,
    memory: '2G',
    innerShards: 1,
    waitMs: 15_000,
    logDir: '/host/logs/c0',
    testsDir: '/host/repo/ui/browser-tests',
    mountTests: true,
    chunkFiles: ['/host/repo/ui/browser-tests/timecop.test.ts', '/host/repo/ui/browser-tests/sign-in.test.ts'],
  });
  assert.ok(args.includes('--rm'));
  assert.ok(args.includes('--init'));
  assert.ok(args.includes('type=bind,source=/host/logs/c0,target=/logs'));
  assert.ok(args.includes('type=bind,source=/host/repo/ui/browser-tests,target=/app/ui/browser-tests,readonly'));
  assert.ok(args.includes('PRAKARI_SKIP_BUILD=1'));
  assert.ok(args.includes('PRAKARI_BROWSER_SLOTS=0'));
  assert.deepEqual(args.slice(-4), ['node', 'browser-tests/run.ts', 'browser-tests/timecop.test.ts', 'browser-tests/sign-in.test.ts']);
});

test('parseChunkResults and formatRunSummary aggregate PASS and FAIL lines cleanly', () => {
  const sample = [
    'worker 0: demo 18400, database 18401, 2 files',
    'PASS timecop.test.ts 2.8s',
    'FAIL sign-in.test.ts 4.1s logs tests /logs/t.log',
    '1 passed, 1 failed of 2 files in 7.0s',
  ].join('\n');
  const parsed = runner.parseChunkResults(sample);
  assert.deepEqual(parsed, [
    { file: 'timecop.test.ts', code: 0, milliseconds: 2800, tail: '' },
    { file: 'sign-in.test.ts', code: 1, milliseconds: 4100, tail: 'logs tests /logs/t.log' },
  ]);
  const summary = runner.formatRunSummary(parsed, 7000);
  assert.match(summary, /FAIL sign-in\.test\.ts 4\.1s logs tests \/logs\/t\.log/);
  assert.match(summary, /PASS timecop\.test\.ts 2\.8s/);
  assert.match(summary, /1 passed, 1 failed of 2 files in 7\.0s/);
  assert.match(summary, /failing files: sign-in\.test\.ts/);
});

test('containerBuildArgs targets arm64 and scripts/e2e.Containerfile', () => {
  const args = runner.containerBuildArgs('prakari-e2e:latest', '/repo');
  assert.deepEqual(args, [
    'build',
    '--arch',
    'arm64',
    '--file',
    path.join('/repo', 'scripts', 'e2e.Containerfile'),
    '--tag',
    'prakari-e2e:latest',
    '/repo',
  ]);
});
