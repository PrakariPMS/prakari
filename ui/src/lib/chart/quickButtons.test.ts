import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import {
  applyQuickButtonClick,
  defaultQuickButtons,
  expandQuickButtonTrigger,
  isBackslashArmed,
  loadQuickButtons,
  saveQuickButtons,
  subscribeQuickButtons,
  type QuickButton,
} from './quickButtons.ts';

const SAMPLE: QuickButton[] = [
  { id: 'b1', label: 'Plan Resin', snippet: 'p r' },
  { id: 'b2', label: 'Crown', snippet: 'p crown' },
  { id: 'b3', label: 'Prophy', snippet: 'd prophy' },
];

describe('quickButtons', () => {
  it('returns role-aware defaults for chart, perio, and schedule', () => {
    const dentist = defaultQuickButtons('chart', 'dentist');
    const hygienist = defaultQuickButtons('chart', 'hygienist');
    const perio = defaultQuickButtons('perio', 'hygienist');
    const schedule = defaultQuickButtons('schedule', 'dentist');
    assert.ok(dentist.length >= 6);
    assert.equal(hygienist[0]?.snippet, 'd prophy');
    assert.notEqual(dentist[0]?.snippet, hygienist[0]?.snippet);
    assert.ok(perio.length >= 4);
    assert.equal(schedule[0]?.snippet, 'find');
    assert.ok(schedule.length >= 6);
  });

  it('detects when backslash is armed at start or after whitespace', () => {
    assert.equal(isBackslashArmed('\\', 1), true);
    assert.equal(isBackslashArmed('14 \\', 4), true);
    assert.equal(isBackslashArmed('14\\', 3), false);
    assert.equal(isBackslashArmed('14 p r', 6), false);
  });

  it('expands \\1..\\9 at start of line and inline after a tooth number', () => {
    const start = expandQuickButtonTrigger('\\1', 2, SAMPLE);
    assert.deepEqual(start, { text: 'p r ', caret: 4, button: SAMPLE[0] });

    const inline = expandQuickButtonTrigger('14 \\2', 5, SAMPLE);
    assert.deepEqual(inline, { text: '14 p crown ', caret: 11, button: SAMPLE[1] });

    const outOfRange = expandQuickButtonTrigger('\\9', 2, SAMPLE);
    assert.equal(outOfRange, null);
  });

  it('applies clicked buttons cleanly including replacing a trailing backslash', () => {
    assert.deepEqual(applyQuickButtonClick('', 0, SAMPLE[2]), { text: 'd prophy ', caret: 9 });
    assert.deepEqual(applyQuickButtonClick('14', 2, SAMPLE[0]), { text: '14 p r ', caret: 7 });
    assert.deepEqual(applyQuickButtonClick('14 \\', 4, SAMPLE[1]), { text: '14 p crown ', caret: 11 });
  });

  it('persists, reloads, and notifies subscribers on save', () => {
    const map = new Map<string, string>();
    const storage = {
      getItem: (k: string) => map.get(k) ?? null,
      setItem: (k: string, v: string) => {
        map.set(k, v);
      },
    };
    let notified = 0;
    const unsubscribe = subscribeQuickButtons(() => {
      notified += 1;
    });
    saveQuickButtons('u1', 'chart', SAMPLE, storage);
    unsubscribe();
    assert.equal(notified, 1);
    assert.deepEqual(loadQuickButtons('u1', 'chart', 'dentist', storage), SAMPLE);
    assert.deepEqual(
      loadQuickButtons('u2', 'chart', 'dentist', storage),
      defaultQuickButtons('chart', 'dentist'),
    );
  });
});
