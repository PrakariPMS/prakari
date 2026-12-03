import assert from 'node:assert/strict';
import { describe, it } from 'node:test';

import { depthBand, firstPerioFocus, movePerioFocus, perioFocusGrid, siteOrder } from './perioGrid.ts';

describe('perioGrid helpers', () => {
  it('orders buccal and lingual sites symmetrically across the midline', () => {
    assert.deepEqual(siteOrder(8, 'buccal'), ['DB', 'B', 'MB']);
    assert.deepEqual(siteOrder(9, 'buccal'), ['MB', 'B', 'DB']);
    assert.deepEqual(siteOrder(24, 'lingual'), ['ML', 'L', 'DL']);
    assert.deepEqual(siteOrder(25, 'lingual'), ['DL', 'L', 'ML']);
  });

  it('classifies depth bands accurately', () => {
    assert.equal(depthBand(null), 'empty');
    assert.equal(depthBand(3), 'neutral');
    assert.equal(depthBand(4), 'warn');
    assert.equal(depthBand(5), 'warn');
    assert.equal(depthBand(6), 'alert');
  });

  it('skips missing teeth during keyboard grid focus movement', () => {
    const grid = perioFocusGrid(new Set([1, 2]));
    const first = firstPerioFocus(grid);
    assert.ok(first !== null);
    assert.deepEqual(grid[first.row]?.[first.column], { tooth: 3, site: 'DB' });
    const right = movePerioFocus(grid, first, 'ArrowRight');
    assert.deepEqual(grid[right.row]?.[right.column], { tooth: 3, site: 'B' });
  });
});
