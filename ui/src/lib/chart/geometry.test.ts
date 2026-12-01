import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import {
  CAPTION_Y,
  CHART_H,
  chartHeight,
  chartTop,
  chipFrame,
  formForTooth,
  formOf,
  placeOf,
  PRIMARY_SCALE,
  LOWER_TAG_Y,
  regionLabelY,
  UPPER_TAG_Y,
  rootCount,
  surfaceRegions,
  toothArt,
  type Point,
} from './geometry.ts';

const SPOT: readonly (readonly [number, string, -1 | 1])[] = [
  [1, 'U_m3', -1],
  [3, 'U_m1', -1],
  [8, 'U_cen', -1],
  [9, 'U_cen', 1],
  [14, 'U_m1', 1],
  [17, 'L_m3', 1],
  [19, 'L_m1', 1],
  [24, 'L_cen', 1],
  [25, 'L_cen', -1],
  [30, 'L_m1', -1],
];

function widest(points: Point[]): number {
  return Math.max(...points.map((point) => point.x)) - Math.min(...points.map((point) => point.x));
}

describe('chart top', () => {
  it('starts just above the tag row when nothing hangs over the upper arch', () => {
    assert.equal(chartTop([]), UPPER_TAG_Y - 28);
    assert.equal(chartTop([{ place: 'under', lift: 0 }]), UPPER_TAG_Y - 28);
  });

  it('keeps room above the highest bracket label, and the whole lane for a whole-mouth chip', () => {
    assert.equal(chartTop([{ place: 'over', lift: 0 }]), regionLabelY('over', 0) - 20);
    assert.equal(chartTop([{ place: 'over', lift: 0 }, { place: 'over', lift: 1 }]), regionLabelY('over', 1) - 20);
    assert.equal(chartTop([{ place: 'chip', lift: 0 }, { place: 'over', lift: 0 }]), 0);
  });
});

describe('primary teeth', () => {
  it('places each primary letter on its permanent successor and reuses that form, scaled down', () => {
    assert.equal(placeOf('A', null)?.column, placeOf('4', null)?.column);
    assert.equal(placeOf('A', null)?.arch, 'upper');
    assert.equal(placeOf('J', null)?.column, placeOf('13', null)?.column);
    assert.equal(placeOf('T', null)?.column, placeOf('29', null)?.column);
    assert.equal(placeOf('T', null)?.arch, 'lower');
    assert.equal(placeOf('K', null)?.column, placeOf('20', null)?.column);
    assert.equal(formForTooth('A', null)?.key, 'U_m2');
    assert.equal(formForTooth('K', null)?.key, 'L_m2');
    assert.ok(PRIMARY_SCALE < 1);
  });
});

describe('formOf', () => {
  it('maps each universal number to its arch form and the side that faces the midline', () => {
    for (const [id, key, side] of SPOT) {
      const form = formOf(id);
      assert.equal(form.key, key, String(id));
      assert.equal(form.side, side, String(id));
      assert.equal(form.arch, key.startsWith('U_') ? 'U' : 'L');
    }
  });
});

describe('rootCount', () => {
  it('counts three roots on upper molars, two on lower molars, two on the upper first premolar, and one on every other premolar and every anterior', () => {
    for (const id of [1, 2, 3, 14, 15, 16]) assert.equal(rootCount(formOf(id)), 3, String(id));
    for (const id of [17, 18, 19, 30, 31, 32]) assert.equal(rootCount(formOf(id)), 2, String(id));
    for (const id of [5, 12]) assert.equal(rootCount(formOf(id)), 2, String(id));
    for (const id of [4, 13, 20, 21, 28, 29]) assert.equal(rootCount(formOf(id)), 1, String(id));
    for (const id of [6, 7, 8, 9, 10, 11, 22, 23, 24, 25, 26, 27]) assert.equal(rootCount(formOf(id)), 1, String(id));
  });

  it('draws the third molar as one fused root body with a canal for each counted root', () => {
    const art = toothArt('1', null);
    assert.ok(art);
    assert.equal(art.roots.length, 1);
    assert.equal(art.canals.split('M').length - 1, rootCount(formOf(1)));
    const lower = toothArt('17', null);
    assert.ok(lower);
    assert.equal(lower.roots.length, 1);
    assert.equal(lower.canals.split('M').length - 1, 2);
  });
});

describe('surfaceRegions', () => {
  it('builds a polygon for all five surfaces on an anterior tooth and a posterior tooth', () => {
    for (const id of [8, 3]) {
      const regions = surfaceRegions(id);
      for (const name of ['mesial', 'occlusal', 'distal', 'buccal', 'lingual'] as const) {
        assert.ok(regions[name].length >= 3, `${id} ${name}`);
        assert.ok(widest(regions[name]) > 0.5, `${id} ${name}`);
      }
    }
    assert.ok(widest(surfaceRegions(3).occlusal) > widest(surfaceRegions(8).occlusal));
  });
});

describe('toothArt', () => {
  it('puts the lower occlusal view above the facial view and the upper facial view above the occlusal view', () => {
    const lower = toothArt('30', null);
    const upper = toothArt('8', null);
    assert.ok(lower);
    assert.ok(upper);
    assert.ok(lower.occlusalSpan.bottom <= lower.facialSpan.top);
    assert.ok(upper.facialSpan.bottom <= upper.occlusalSpan.top);
    assert.ok(lower.roots.length >= 1);
    assert.ok(upper.crown.length > 0);
    assert.ok(lower.occlusal.length > 0);
  });
});

describe('chart layout', () => {
  it('keeps the upper arch label below the whole-mouth chip and inside the chart', () => {
    const chip = chipFrame();
    const labelTop = regionLabelY('over', 1) - 8;
    assert.ok(labelTop >= chip.y + chip.height);
    assert.ok(CAPTION_Y - 8 > 0);
    assert.ok(chip.y >= CAPTION_Y);
    assert.ok(CHART_H >= regionLabelY('under', 1) + 8);
  });

  it('leaves no empty lane under the lower tags when no region hangs below the lower arch', () => {
    const bare = chartHeight(false);
    assert.ok(bare >= LOWER_TAG_Y + 8);
    assert.ok(bare <= LOWER_TAG_Y + 16);
    assert.equal(chartHeight(true), CHART_H);
    assert.ok(chartHeight(true) > bare);
  });
});
