import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import type { LegendPayload } from '../api/types.ts';
import { dashFor } from './paint.ts';
import { CHART_STATES, legendRows, stateClass } from './chartStates.ts';

const LEGENDS: LegendPayload[] = ['existing', 'completed', 'planned', 'condition'];

describe('chart state table', () => {
  it('holds exactly the legends the API can send, once each', () => {
    assert.deepEqual(
      CHART_STATES.map((state) => state.key).sort(),
      [...LEGENDS].sort(),
    );
  });

  it('gives every legend row for a state the same class the glyphs of that state wear', () => {
    const rows = legendRows();
    for (const legend of LEGENDS) {
      const row = rows.find((candidate) => candidate.key === legend);
      assert.ok(row, `legend row for ${legend}`);
      assert.equal(row.swatch, stateClass(legend));
    }
  });

  it('names a pattern for each state so state reads without colour', () => {
    const rules = new Map(CHART_STATES.map((state) => [state.key, state.rule]));
    assert.match(rules.get('existing') ?? '', /solid/);
    assert.match(rules.get('completed') ?? '', /solid/);
    assert.match(rules.get('planned') ?? '', /hatch/);
    assert.match(rules.get('planned') ?? '', /dashed/);
    assert.match(rules.get('condition') ?? '', /dot/);
  });

  it('adds referred and missing rows after the states without a class of their own', () => {
    const rows = legendRows();
    assert.deepEqual(
      rows.map((row) => row.key),
      ['existing', 'completed', 'planned', 'condition', 'referred', 'missing'],
    );
    assert.equal(rows[4]?.swatch, 'flag');
    assert.equal(rows[5]?.swatch, 'ghost');
  });

  it('draws each legend swatch with the line style the glyphs of that state use', () => {
    for (const row of legendRows()) {
      const legend = LEGENDS.find((candidate) => candidate === row.key);
      if (legend) assert.equal(row.dash, dashFor(legend), row.key);
      else assert.equal(row.dash, 'none', row.key);
    }
    assert.equal(legendRows().find((row) => row.key === 'planned')?.dash, '4 2');
    assert.equal(legendRows().find((row) => row.key === 'condition')?.dash, '1 2');
  });
});
