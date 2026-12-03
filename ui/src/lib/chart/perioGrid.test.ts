import assert from 'node:assert/strict';
import { describe, it } from 'node:test';

import {
  anatomicalToothOverlay,
  depthBand,
  firstPerioFocus,
  movePerioFocus,
  perioCell,
  perioFocusGrid,
  perioLayoutForZoom,
  perioSilhouetteFrames,
  siteOrder,
} from './perioGrid.ts';

describe('perioGrid helpers', () => {
  it('orders buccal and lingual sites symmetrically across the midline', () => {
    assert.deepEqual(siteOrder(8, 'buccal'), ['DB', 'B', 'MB']);
    assert.deepEqual(siteOrder(9, 'buccal'), ['MB', 'B', 'DB']);
    assert.deepEqual(siteOrder(24, 'lingual'), ['ML', 'L', 'DL']);
    assert.deepEqual(siteOrder(25, 'lingual'), ['DL', 'L', 'ML']);
  });

  it('classifies depth bands accurately for default and custom thresholds', () => {
    assert.equal(depthBand(null), 'empty');
    assert.equal(depthBand(3), 'neutral');
    assert.equal(depthBand(4), 'warn');
    assert.equal(depthBand(5), 'warn');
    assert.equal(depthBand(6), 'alert');

    const strict = { warnMm: 3, alertMm: 5 };
    assert.equal(depthBand(2, strict), 'neutral');
    assert.equal(depthBand(3, strict), 'warn');
    assert.equal(depthBand(5, strict), 'alert');
  });

  it('skips missing teeth during keyboard grid focus movement', () => {
    const grid = perioFocusGrid(new Set([1, 2]));
    const first = firstPerioFocus(grid);
    assert.ok(first !== null);
    assert.deepEqual(grid[first.row]?.[first.column], { tooth: 3, site: 'DB' });
    const right = movePerioFocus(grid, first, 'ArrowRight');
    assert.deepEqual(grid[right.row]?.[right.column], { tooth: 3, site: 'B' });
  });

  it('filters arches cleanly for each quadrant zoom', () => {
    assert.equal(perioLayoutForZoom('full').length, 2);
    const ur = perioLayoutForZoom('ur');
    assert.equal(ur.length, 1);
    assert.deepEqual(ur[0].teeth, [1, 2, 3, 4, 5, 6, 7, 8]);
    const ll = perioLayoutForZoom('ll');
    assert.equal(ll.length, 1);
    assert.deepEqual(ll[0].teeth, [24, 23, 22, 21, 20, 19, 18, 17]);
  });

  it('computes mm-scaled PD bars and GM/MGJ trace geometry while skipping missing teeth', () => {
    const frames = perioSilhouetteFrames();
    const readings = [
      { tooth: 3, site: 'DB', depth_mm: 3, bleeding: false, recession_mm: 1, mgj_mm: 5 },
      { tooth: 3, site: 'B', depth_mm: 6, bleeding: true, recession_mm: 2, mgj_mm: 6 },
      { tooth: 3, site: 'MB', depth_mm: 4, bleeding: false, recession_mm: 0, mgj_mm: 4 },
    ];
    const cells = siteOrder(3, 'buccal').map((site) => perioCell(3, site, new Set(), readings));
    const overlay = anatomicalToothOverlay(3, 'upper', frames.upper, cells, false);
    assert.ok(overlay !== null);
    assert.equal(overlay.bars.length, 3);
    assert.equal(overlay.bars[0].band, 'neutral');
    assert.equal(overlay.bars[1].band, 'alert');
    assert.equal(overlay.bars[2].band, 'warn');
    assert.ok(overlay.bars[1].height > overlay.bars[0].height);
    assert.equal(overlay.gmPoints.split(' ').length, 3);
    assert.equal(overlay.mgjPoints.split(' ').length, 3);
    assert.equal(anatomicalToothOverlay(1, 'upper', frames.upper, cells, true), null);
  });
});
