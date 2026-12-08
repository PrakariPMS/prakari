import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import { productionProgress } from './production.ts';

describe('productionProgress', () => {
  it('returns 0% when scheduled is zero or goal is non-positive', () => {
    assert.deepEqual(productionProgress(0, 950_000), {
      scheduled: 0,
      goal: 950_000,
      percent: 0,
      fillPercent: 0,
    });
    assert.deepEqual(productionProgress(100_000, 0), {
      scheduled: 100_000,
      goal: 0,
      percent: 0,
      fillPercent: 0,
    });
  });

  it('rounds displayed percent and preserves exact fill width up to 100%', () => {
    const progress = productionProgress(475_000, 950_000);
    assert.equal(progress.percent, 50);
    assert.equal(progress.fillPercent, 50);

    const partial = productionProgress(105_000, 950_000);
    assert.equal(partial.percent, 11);
    assert.ok(partial.fillPercent > 11 && partial.fillPercent < 11.1);
  });

  it('keeps the true percent above 100% while capping bar fill at 100%', () => {
    const over = productionProgress(1_140_000, 950_000);
    assert.equal(over.percent, 120);
    assert.equal(over.fillPercent, 100);
  });
});
