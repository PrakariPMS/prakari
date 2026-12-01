import assert from 'node:assert/strict';
import { describe, it } from 'node:test';

import { buildViewKeyHints, formatShortcutChord, isKeyHintsChord } from './keyHints.ts';

describe('isKeyHintsChord', () => {
  it('matches Cmd+? and Cmd+Shift+/ on Mac and Ctrl+? on other platforms', () => {
    assert.equal(isKeyHintsChord({ key: '?', metaKey: true, shiftKey: true }), true);
    assert.equal(isKeyHintsChord({ key: '/', code: 'Slash', metaKey: true, shiftKey: true }), true);
    assert.equal(isKeyHintsChord({ key: '?', ctrlKey: true, shiftKey: true }), true);
    assert.equal(isKeyHintsChord({ key: '?', shiftKey: true }), false);
    assert.equal(isKeyHintsChord({ key: '?', metaKey: true, altKey: true }), false);
    assert.equal(isKeyHintsChord({ key: '?', metaKey: true, ctrlKey: true }), false);
    assert.equal(isKeyHintsChord({ key: '/', code: 'Slash', metaKey: true, shiftKey: false }), false);
  });
});

describe('formatShortcutChord', () => {
  it('renders platform-friendly keycap labels', () => {
    assert.equal(formatShortcutChord('Shift+ArrowLeft', 'mac'), '⇧←');
    assert.equal(formatShortcutChord('Shift+ArrowLeft', 'other'), 'Shift+←');
    assert.equal(formatShortcutChord('ArrowUp', 'mac'), '↑');
  });
});

describe('buildViewKeyHints', () => {
  const sampleRoot = [
    { id: 'find', key: 'f', label: 'Find patient' },
    { id: 'patient', key: 'p', label: 'Patient' },
    { id: 'setup', key: 's', label: 'Setup', dimmed: true },
  ];

  it('shows schedule keys including arrows and enabled next-level menu keys on schedule', () => {
    const hints = buildViewKeyHints({
      card: null,
      screen: 'schedule',
      perioTab: false,
      menuOpen: false,
      menuTitle: '',
      menuRows: [],
      rootRows: sampleRoot,
      platform: 'mac',
    });
    assert.equal(hints.title, 'Next keys · Schedule');
    assert.equal(hints.sections.length, 2);
    const scheduleChords = hints.sections[0].items.map((item) => item.chord);
    assert.ok(scheduleChords.includes('↑'));
    assert.ok(scheduleChords.includes('↓'));
    assert.ok(scheduleChords.includes('←'));
    assert.ok(scheduleChords.includes('→'));
    assert.ok(scheduleChords.includes('⇧←'));
    assert.ok(scheduleChords.includes('⇧→'));
    assert.deepEqual(
      hints.sections[1].items.map((item) => item.chord),
      ['f', 'p'],
    );
  });

  it('shows card-specific keys when a specialized card is open', () => {
    const hints = buildViewKeyHints({
      card: 'ledger',
      screen: 'schedule',
      perioTab: false,
      menuOpen: false,
      menuTitle: '',
      menuRows: [],
      rootRows: sampleRoot,
      platform: 'mac',
    });
    assert.equal(hints.title, 'Next keys · Ledger');
    assert.ok(hints.sections[0].items.length > 0);
    assert.equal(hints.sections[0].heading, 'Ledger keys');
  });

  it('shows perio keys when viewing the perio chart tab', () => {
    const hints = buildViewKeyHints({
      card: null,
      screen: 'chart',
      perioTab: true,
      menuOpen: false,
      menuTitle: '',
      menuRows: [],
      rootRows: sampleRoot,
      platform: 'mac',
    });
    assert.equal(hints.title, 'Next keys · Perio chart');
    assert.equal(hints.sections[0].heading, 'Perio chart keys');
    assert.ok(hints.sections[0].items.length > 0);
  });

  it('shows active menu keys when the command menu is open', () => {
    const hints = buildViewKeyHints({
      card: null,
      screen: 'schedule',
      perioTab: false,
      menuOpen: true,
      menuTitle: 'Go to',
      menuRows: [
        { id: 'goto.today', key: 't', label: 'Today' },
        { id: 'goto.recall', key: 'r', label: 'Recall list', dimmed: true },
      ],
      rootRows: sampleRoot,
      platform: 'mac',
    });
    assert.equal(hints.title, 'Next keys · Go to');
    assert.deepEqual(
      hints.sections[0].items.map((item) => item.chord),
      ['t'],
    );
  });
});
