import assert from 'node:assert/strict';
import { describe, it } from 'node:test';

import { isApplePlatform, menuAriaShortcut, menuKeyLabel, undoKeyLabel, undoKeyPressed, undoRequested, type UndoKeyEvent } from './undoKey.ts';

function press(overrides: Partial<UndoKeyEvent>): UndoKeyEvent {
  return {
    key: 'z',
    shiftKey: false,
    altKey: false,
    metaKey: false,
    ctrlKey: false,
    isComposing: false,
    defaultPrevented: false,
    ...overrides,
  };
}

describe('undo key label', () => {
  it('is the command symbol on macOS and Ctrl+Z elsewhere', () => {
    assert.equal(undoKeyLabel(true), '⌘Z');
    assert.equal(undoKeyLabel(false), 'Ctrl+Z');
  });

  it('detects macOS from the user agent data platform before the legacy platform', () => {
    assert.equal(isApplePlatform({ platform: 'MacIntel' }), true);
    assert.equal(isApplePlatform({ platform: 'Linux x86_64', userAgentData: { platform: 'macOS' } }), true);
    assert.equal(isApplePlatform({ platform: 'MacIntel', userAgentData: { platform: 'Windows' } }), false);
    assert.equal(isApplePlatform({ platform: 'Win32' }), false);
    assert.equal(isApplePlatform({ platform: 'Linux x86_64' }), false);
    assert.equal(isApplePlatform({}), false);
  });
});

describe('undo key', () => {
  it('is Cmd-Z on macOS and Ctrl-Z elsewhere and nothing else', () => {
    assert.equal(undoKeyPressed(press({ metaKey: true }), true), true);
    assert.equal(undoKeyPressed(press({ ctrlKey: true }), true), false);
    assert.equal(undoKeyPressed(press({ ctrlKey: true }), false), true);
    assert.equal(undoKeyPressed(press({ metaKey: true }), false), false);
    assert.equal(undoKeyPressed(press({}), false), false);
    assert.equal(undoKeyPressed(press({ key: 'u' }), false), false);
  });

  it('matches the physical Z key on non-Latin layouts with the platform modifier', () => {
    assert.equal(undoKeyPressed(press({ key: 'я', code: 'KeyZ', ctrlKey: true }), false), true);
    assert.equal(undoKeyPressed(press({ key: 'я', code: 'KeyZ', metaKey: true }), true), true);
  });

  it('does not undo Dvorak punctuation on physical KeyZ', () => {
    assert.equal(undoKeyPressed(press({ key: ';', code: 'KeyZ', ctrlKey: true }), false), false);
    assert.equal(undoKeyPressed(press({ key: ';', code: 'KeyZ', metaKey: true }), true), false);
  });

  it('matches AZERTY letter Z rather than the Latin letter on physical KeyZ', () => {
    for (const apple of [false, true]) {
      const modifier = apple ? { metaKey: true } : { ctrlKey: true };
      assert.equal(undoKeyPressed(press({ key: 'w', code: 'KeyZ', ...modifier }), apple), false);
      assert.equal(undoKeyPressed(press({ key: 'z', code: 'KeyW', ...modifier }), apple), true);
    }
  });

  it('leaves physical Z with Shift unbound on non-Latin layouts', () => {
    assert.equal(undoKeyPressed(press({ key: 'я', code: 'KeyZ', ctrlKey: true, shiftKey: true }), false), false);
    assert.equal(undoKeyPressed(press({ key: 'я', code: 'KeyZ', metaKey: true, shiftKey: true }), true), false);
  });

  it('leaves physical Z without a modifier unbound on non-Latin layouts', () => {
    assert.equal(undoKeyPressed(press({ key: 'я', code: 'KeyZ' }), false), false);
    assert.equal(undoKeyPressed(press({ key: 'я', code: 'KeyZ' }), true), false);
  });

  it('leaves redo unbound', () => {
    assert.equal(undoKeyPressed(press({ ctrlKey: true, shiftKey: true }), false), false);
    assert.equal(undoKeyPressed(press({ metaKey: true, shiftKey: true }), true), false);
  });

  it('is not requested while a menu is open, in a text field, or when the key was already handled', () => {
    assert.equal(undoRequested(press({ ctrlKey: true }), false, false, false), true);
    assert.equal(undoRequested(press({ ctrlKey: true }), true, false, false), false);
    assert.equal(undoRequested(press({ ctrlKey: true }), false, true, false), false);
    assert.equal(undoRequested(press({ ctrlKey: true, defaultPrevented: true }), false, false, false), false);
  });
});

describe('menu key label', () => {
  it('is one short label on every platform, because the menu key is the same physical keys everywhere and the chart header has no room for more', () => {
    assert.equal(menuKeyLabel(), '^Space');
  });

  it('describes Control+Space on every platform', () => {
    assert.equal(menuAriaShortcut(), 'Control+Space');
  });
});
