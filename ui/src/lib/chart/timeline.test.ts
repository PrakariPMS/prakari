import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import { jumpedDate, nearestStopOnOrBefore, stepStop, stopsWithToday } from './timeline.ts';

const today = '2026-11-07';

describe('stepStop', () => {
  it('clamps stepping at the first and last stop', () => {
    const dates = ['2026-08-02', '2026-10-19', today];
    assert.equal(stepStop(dates, '2026-08-02', -1), '2026-08-02');
    assert.equal(stepStop(dates, today, 1), today);
    assert.equal(stepStop(dates, '2026-10-19', -1), '2026-08-02');
    assert.equal(stepStop(dates, '2026-10-19', 1), today);
  });

  it('steps back from today to the latest earlier stop', () => {
    const stops = stopsWithToday(
      [
        { date: '2026-08-02', pinned: false },
        { date: '2026-10-19', pinned: false },
      ],
      today,
    );
    assert.equal(stops.at(-1)?.date, today);
    assert.equal(stops.at(-1)?.pinned, true);
    assert.equal(
      stepStop(
        stops.map((stop) => stop.date),
        today,
        -1,
      ),
      '2026-10-19',
    );
  });

  it('stays on today when no other stop exists', () => {
    const stops = stopsWithToday([], today);
    assert.deepEqual(stops, [{ date: today, pinned: true }]);
    assert.equal(
      stepStop(
        stops.map((stop) => stop.date),
        today,
        -1,
      ),
      today,
    );
  });
});

const stops = ['2026-08-02', '2026-10-19', today];

describe('nearestStopOnOrBefore', () => {
  it('picks the latest stop on or before the typed date', () => {
    assert.equal(nearestStopOnOrBefore(stops, '2026-10-01'), '2026-08-02');
    assert.equal(nearestStopOnOrBefore(stops, '2026-10-19'), '2026-10-19');
    assert.equal(nearestStopOnOrBefore(stops, '2026-12-01'), today);
  });

  it('returns null when every stop is after the typed date', () => {
    assert.equal(nearestStopOnOrBefore(stops, '2026-01-01'), null);
  });
});

describe('jumpedDate', () => {
  it('reads a lone @YYYY-MM-DD and ignores an entry line', () => {
    assert.equal(jumpedDate('@2026-10-19'), '2026-10-19');
    assert.equal(jumpedDate('  @2026-10-19  '), '2026-10-19');
    assert.equal(jumpedDate('m 28'), null);
    assert.equal(jumpedDate('@2026-10-19 extra'), null);
    assert.equal(jumpedDate('@2026-10'), null);
  });
});
