import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import { formatAnalyticsCents, formatDeltaCents } from './analytics.ts';

describe('formatAnalyticsCents', () => {
  it('formats zero and sub-thousand amounts without extra separators', () => {
    assert.equal(formatAnalyticsCents(0), '$0.00');
    assert.equal(formatAnalyticsCents(5), '$0.05');
    assert.equal(formatAnalyticsCents(99999), '$999.99');
  });

  it('formats thousand and million amounts with commas and sign', () => {
    assert.equal(formatAnalyticsCents(100_000), '$1,000.00');
    assert.equal(formatAnalyticsCents(104_800_450), '$1,048,004.50');
    assert.equal(formatAnalyticsCents(-1_234_567), '-$12,345.67');
  });
});

describe('formatDeltaCents', () => {
  it('formats null, zero, positive, and negative deltas with commas', () => {
    assert.equal(formatDeltaCents(null), '—');
    assert.equal(formatDeltaCents(0), '$0.00');
    assert.equal(formatDeltaCents(125_000), '+$1,250.00');
    assert.equal(formatDeltaCents(-125_000), '-$1,250.00');
  });
});
