import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import { FOUR_KEY_FLOOR, filterQuickButtonKeyItems } from './learnContent.ts';

describe('learnContent', () => {
  it('defines the four-key floor', () => {
    assert.equal(FOUR_KEY_FLOOR.length, 4);
  });

  it('maps and filters live quick buttons for the keybindings overlay', () => {
    const buttons = [
      { id: 'b1', label: 'Find', snippet: 'find' },
      { id: 'b2', label: 'Book', snippet: 'patient.book' },
    ];
    const all = filterQuickButtonKeyItems(buttons, '');
    assert.deepEqual(
      all.map((item) => item.slot),
      ['\\1', '\\2'],
    );
    const filtered = filterQuickButtonKeyItems(buttons, 'book');
    assert.equal(filtered.length, 1);
    assert.equal(filtered[0]?.slot, '\\2');
  });
});
