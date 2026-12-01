import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { it } from 'node:test';

import { SCENES, SNAPSHOT_WIDTHS, snapshotName } from './scenes.ts';

function screenStateValues(source: string): string[] {
  const marker = 'type Screen =';
  const start = source.indexOf(marker);
  if (start < 0) throw new Error('App.svelte does not declare a Screen state');
  const end = source.indexOf(';', start);
  if (end < 0) throw new Error('App.svelte Screen state does not end');
  const body = source.slice(start + marker.length, end);
  const values = [...body.matchAll(/['"]([^'"]+)['"]/g)].map((match) => match[1] ?? '');
  if (values.length === 0 || values.some((value) => value === '')) {
    throw new Error('App.svelte Screen state has no values');
  }
  return values;
}

it('a quoted screen value split across lines is still read from the Screen state', () => {
  assert.deepEqual(
    screenStateValues("export type Screen =\n  'checking'\n  | 'sign-in'\n  | \"day-book\";\n"),
    ['checking', 'sign-in', 'day-book'],
  );
});

it('a screen value in App.svelte screen state with no scene fails', () => {
  const source = readFileSync(new URL('../src/App.svelte', import.meta.url), 'utf8');
  const values = screenStateValues(source);
  const covered = new Set(SCENES.map((scene) => scene.screen));
  const missing = values.filter((value) => !covered.has(value));
  assert.deepEqual(missing, ['checking']);
  assert.equal(source.includes("{#if screen === 'checking'}"), false);
  assert.equal(source.includes("{:else if screen === 'checking'}"), false);
  for (const scene of SCENES) assert.ok(values.includes(scene.screen), scene.name);
  assert.deepEqual(
    SCENES.map((scene) => scene.name),
    [
      'sign-in',
      'day-book',
      'day-book-visit',
      'week',
      'chart',
      'chart-menu',
      'perio',
      'ledger',
      'claims',
      'reports',
      'recall',
      'command-bar-toast',
      'patient-card',
      'day-sheet',
      'reviews',
      'keys',
    ],
  );
});

it('each scene is written at 1280 and 1600, and a dark chart scene adds the dark suffix', () => {
  assert.deepEqual(
    SNAPSHOT_WIDTHS.map((size) => [size.width, size.height]),
    [
      [1280, 800],
      [1600, 900],
    ],
  );
  assert.equal(snapshotName('day-book', 1280, false), 'day-book-1280.png');
  assert.equal(snapshotName('day-book', 1600, false), 'day-book-1600.png');
  assert.equal(snapshotName('chart', 1280, false), 'chart-1280.png');
  assert.equal(snapshotName('chart', 1600, true), 'chart-1600-dark.png');
  assert.equal(snapshotName('chart-menu', 1280, true), 'chart-menu-1280-dark.png');
});

it('only a chart scene is captured again under the dark colour scheme', () => {
  for (const scene of SCENES) assert.equal(scene.dark, scene.screen === 'chart', scene.name);
  assert.deepEqual(
    SCENES.filter((scene) => scene.dark).map((scene) => scene.name),
    ['chart', 'chart-menu', 'perio', 'command-bar-toast'],
  );
});
