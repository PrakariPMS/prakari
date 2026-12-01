import assert from 'node:assert/strict';
import { mkdirSync, mkdtempSync, rmSync, utimesSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';
import { it } from 'node:test';

import { ensureSite, siteIsCurrent } from './site-build.ts';

const BUILT_AT = 2_000;
const BEFORE = 1_000;
const AFTER = 3_000;

function touch(path: string, seconds: number): void {
  utimesSync(path, seconds, seconds);
}

function ui(): { directory: string; lock: string; done: () => void } {
  const root = mkdtempSync(join(tmpdir(), 'pk453-ui-'));
  const directory = join(root, 'ui');
  mkdirSync(join(directory, 'src', 'lib'), { recursive: true });
  mkdirSync(join(directory, 'dist'));
  for (const file of ['index.html', 'package.json', 'package-lock.json', 'vite.config.ts', 'svelte.config.js', 'tsconfig.json', 'src/main.ts', 'src/lib/Card.svelte']) {
    writeFileSync(join(directory, file), '');
    touch(join(directory, file), BEFORE);
  }
  writeFileSync(join(directory, 'dist', 'index.html'), '');
  touch(join(directory, 'dist', 'index.html'), BUILT_AT);
  return { directory, lock: join(root, 'lock'), done: () => rmSync(root, { recursive: true, force: true }) };
}

it('the site is current when the built page is newer than every source', () => {
  const site = ui();
  assert.equal(siteIsCurrent(site.directory), true);
  site.done();
});

it('the site is not current when there is no built page', () => {
  const site = ui();
  rmSync(join(site.directory, 'dist'), { recursive: true });
  assert.equal(siteIsCurrent(site.directory), false);
  site.done();
});

for (const changed of ['src/lib/Card.svelte', 'src/main.ts', 'index.html', 'package.json', 'package-lock.json', 'vite.config.ts', 'svelte.config.js', 'tsconfig.json']) {
  it(`the site is not current when ${changed} is newer than the built page`, () => {
    const site = ui();
    touch(join(site.directory, changed), AFTER);
    assert.equal(siteIsCurrent(site.directory), false);
    site.done();
  });
}

for (const added of ['.env', '.env.production', '.env.local', 'public/favicon.svg', 'public/icons/logo.svg', 'postcss.config.js', 'postcss.config.cjs']) {
  it(`the site is not current when ${added} is newer than the built page`, () => {
    const site = ui();
    const path = join(site.directory, added);
    mkdirSync(dirname(path), { recursive: true });
    writeFileSync(path, '');
    touch(path, BEFORE);
    assert.equal(siteIsCurrent(site.directory), true);
    touch(path, AFTER);
    assert.equal(siteIsCurrent(site.directory), false);
    site.done();
  });
}

it('files that are not vite inputs do not make the site stale', () => {
  const site = ui();
  for (const other of ['.gitignore', 'README.md', 'envelope.txt']) {
    writeFileSync(join(site.directory, other), '');
    touch(join(site.directory, other), AFTER);
  }
  assert.equal(siteIsCurrent(site.directory), true);
  site.done();
});

it('a current site is not rebuilt', async () => {
  const site = ui();
  let builds = 0;
  const code = await ensureSite(site.directory, site.lock, 'main', async () => {
    builds += 1;
    return 0;
  });
  assert.equal(code, 0);
  assert.equal(builds, 0);
  site.done();
});

it('a stale site is built and the build status is returned', async () => {
  const site = ui();
  touch(join(site.directory, 'src', 'main.ts'), AFTER);
  const code = await ensureSite(site.directory, site.lock, 'main', async () => 7);
  assert.equal(code, 7);
  site.done();
});

it('two runs that start together build a stale site once and never at the same time', async () => {
  const site = ui();
  touch(join(site.directory, 'src', 'main.ts'), AFTER);
  let running = 0;
  let overlapped = false;
  let builds = 0;
  const build = async (): Promise<number> => {
    builds += 1;
    running += 1;
    if (running > 1) overlapped = true;
    await delay(150);
    touch(join(site.directory, 'dist', 'index.html'), AFTER + 1_000);
    running -= 1;
    return 0;
  };
  const quiet = (): void => undefined;
  const codes = await Promise.all([
    ensureSite(site.directory, site.lock, 'main', build, quiet),
    ensureSite(site.directory, site.lock, 'main', build, quiet),
  ]);
  assert.deepEqual(codes, [0, 0]);
  assert.equal(builds, 1);
  assert.equal(overlapped, false);
  site.done();
});

it('a second run waits for the lock and says why', async () => {
  const site = ui();
  touch(join(site.directory, 'src', 'main.ts'), AFTER);
  const lines: string[] = [];
  const first = ensureSite(site.directory, site.lock, 'main', async () => {
    await delay(700);
    touch(join(site.directory, 'dist', 'index.html'), AFTER + 1_000);
    return 0;
  });
  await delay(50);
  await ensureSite(site.directory, site.lock, 'main', async () => 0, (line) => lines.push(line));
  await first;
  assert.deepEqual(lines, ['waiting for another run in this worktree to finish building ui/dist']);
  site.done();
});

it('the lock is released when the build fails so the next run can build', async () => {
  const site = ui();
  touch(join(site.directory, 'src', 'main.ts'), AFTER);
  await assert.rejects(
    ensureSite(site.directory, site.lock, 'main', async () => {
      throw new Error('vite exploded');
    }),
    /vite exploded/,
  );
  const code = await ensureSite(site.directory, site.lock, 'main', async () => 5);
  assert.equal(code, 5);
  site.done();
});
