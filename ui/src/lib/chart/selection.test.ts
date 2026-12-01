import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import { clickTooth, emptySelection, moveSelection, pressEscape } from './selection.ts';

const empty = emptySelection();

describe('clickTooth', () => {
  it('replaces the selection with the clicked tooth', () => {
    const first = clickTooth(empty, '8', { shift: false, toggle: false });
    const second = clickTooth(first, '14', { shift: false, toggle: false });
    assert.deepEqual(second.selected, ['14']);
    assert.equal(second.anchor, '14');
    assert.equal(second.focus, '14');
  });

  it('selects the inclusive permanent range on shift-click and keeps it in charting order', () => {
    const anchor = clickTooth(empty, '11', { shift: false, toggle: false });
    const range = clickTooth(anchor, '8', { shift: true, toggle: false });
    assert.deepEqual(range.selected, ['8', '9', '10', '11']);
    assert.equal(range.anchor, '11');
    assert.equal(range.focus, '8');
  });

  it('treats shift-click with no anchor as a plain click', () => {
    const selected = clickTooth(empty, '4', { shift: true, toggle: false });
    assert.deepEqual(selected.selected, ['4']);
  });

  it('adds and removes a tooth on ctrl or meta click and keeps the list sorted', () => {
    const start = clickTooth(empty, '14', { shift: false, toggle: false });
    const added = clickTooth(start, '3', { shift: false, toggle: true });
    assert.deepEqual(added.selected, ['3', '14']);
    const removed = clickTooth(added, '14', { shift: false, toggle: true });
    assert.deepEqual(removed.selected, ['3']);
    assert.equal(removed.focus, '14');
  });
});

describe('moveSelection', () => {
  it('selects tooth 1 when nothing on the grid is focused', () => {
    assert.deepEqual(moveSelection(empty, 'ArrowRight', false).selected, ['1']);
    const extra = clickTooth(empty, '51', { shift: false, toggle: false });
    assert.deepEqual(moveSelection(extra, 'ArrowDown', false).selected, ['1']);
  });

  it('moves to the visual neighbor and replaces the selection', () => {
    const start = clickTooth(empty, '8', { shift: false, toggle: false });
    const right = moveSelection(start, 'ArrowRight', false);
    assert.deepEqual(right.selected, ['9']);
    const down = moveSelection(start, 'ArrowDown', false);
    assert.deepEqual(down.selected, ['25']);
    const up = moveSelection(down, 'ArrowUp', false);
    assert.deepEqual(up.selected, ['8']);
    const stayed = moveSelection(right, 'ArrowUp', false);
    assert.deepEqual(stayed.selected, ['9']);
  });

  it('extends the selection with shift and an arrow without dropping the anchor', () => {
    const start = clickTooth(empty, '8', { shift: false, toggle: false });
    const once = moveSelection(start, 'ArrowRight', true);
    assert.deepEqual(once.selected, ['8', '9']);
    assert.equal(once.anchor, '8');
    assert.equal(once.focus, '9');
    const twice = moveSelection(once, 'ArrowRight', true);
    assert.deepEqual(twice.selected, ['8', '9', '10']);
    const back = moveSelection(twice, 'ArrowLeft', true);
    assert.deepEqual(back.selected, ['8', '9', '10']);
    assert.equal(back.focus, '9');
  });

  it('walks the lower row from the patient\'s right toward the left', () => {
    const start = clickTooth(empty, '32', { shift: false, toggle: false });
    const right = moveSelection(start, 'ArrowRight', false);
    assert.deepEqual(right.selected, ['31']);
  });
});

describe('pressEscape', () => {
  it('clears a selection and leaves only when the selection is already empty', () => {
    const selected = clickTooth(empty, '8', { shift: false, toggle: false });
    const cleared = pressEscape(selected);
    assert.equal(cleared.leave, false);
    assert.deepEqual(cleared.state.selected, []);
    const left = pressEscape(cleared.state);
    assert.equal(left.leave, true);
    assert.deepEqual(left.state.selected, []);
  });
});
