import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import { MAX_YEAR, MIN_YEAR, parseScheduleDate, setDateYearMonth } from './dateJump.ts';

describe('parseScheduleDate', () => {
  const today = '2026-12-10';

  it('parses full and single-digit ISO dates', () => {
    const full = parseScheduleDate('2025-07-15', today);
    assert.equal(full.ok, true);
    if (full.ok) assert.equal(full.value, '2025-07-15');

    const padded = parseScheduleDate(' 2026-1-5 ', today);
    assert.equal(padded.ok, true);
    if (padded.ok) assert.equal(padded.value, '2026-01-05');
  });

  it('parses US slash dates with and without year', () => {
    const full = parseScheduleDate('01/13/2026', today);
    assert.equal(full.ok, true);
    if (full.ok) assert.equal(full.value, '2026-01-13');

    const short = parseScheduleDate('1/9', today);
    assert.equal(short.ok, true);
    if (short.ok) assert.equal(short.value, '2026-01-09');

    const twoDigitSlash = parseScheduleDate('12/13/25', today);
    assert.equal(twoDigitSlash.ok, true);
    if (twoDigitSlash.ok) assert.equal(twoDigitSlash.value, '2025-12-13');
  });

  it('parses space-separated, hyphenated MDY, space-ISO, and yesterday forms', () => {
    const compact = parseScheduleDate('12 13 25', today);
    assert.equal(compact.ok, true);
    if (compact.ok) {
      assert.equal(compact.value, '2025-12-13');
      assert.equal(compact.display, 'Saturday, December 13, 2025');
    }

    const paddedSpaces = parseScheduleDate(' 1  5  26 ', today);
    assert.equal(paddedSpaces.ok, true);
    if (paddedSpaces.ok) assert.equal(paddedSpaces.value, '2026-01-05');

    const fullYearSpace = parseScheduleDate('12 13 2025', today);
    assert.equal(fullYearSpace.ok, true);
    if (fullYearSpace.ok) assert.equal(fullYearSpace.value, '2025-12-13');

    const monthDaySpace = parseScheduleDate('12 13', today);
    assert.equal(monthDaySpace.ok, true);
    if (monthDaySpace.ok) assert.equal(monthDaySpace.value, '2026-12-13');

    const hyphenMdy = parseScheduleDate('12-13-25', today);
    assert.equal(hyphenMdy.ok, true);
    if (hyphenMdy.ok) assert.equal(hyphenMdy.value, '2025-12-13');

    const spaceIso = parseScheduleDate('2025 12 13', today);
    assert.equal(spaceIso.ok, true);
    if (spaceIso.ok) assert.equal(spaceIso.value, '2025-12-13');

    const yest = parseScheduleDate('yesterday', today);
    assert.equal(yest.ok, true);
    if (yest.ok) assert.equal(yest.value, '2026-12-09');

    const leapSpace = parseScheduleDate('2 29 24', today);
    assert.equal(leapSpace.ok, true);
    if (leapSpace.ok) assert.equal(leapSpace.value, '2024-02-29');
  });

  it('supports relative date words and offsets via parseDate', () => {
    const rel = parseScheduleDate('+3d', today);
    assert.equal(rel.ok, true);
    if (rel.ok) assert.equal(rel.value, '2026-12-13');

    const weeks = parseScheduleDate('+4w', today);
    assert.equal(weeks.ok, true);
    if (weeks.ok) assert.equal(weeks.value, '2027-01-07');

    const sixMonths = parseScheduleDate('+6m', today);
    assert.equal(sixMonths.ok, true);
    if (sixMonths.ok) assert.equal(sixMonths.value, '2027-06-10');

    const backThreeMonths = parseScheduleDate('-3m', today);
    assert.equal(backThreeMonths.ok, true);
    if (backThreeMonths.ok) assert.equal(backThreeMonths.value, '2026-09-10');

    const oneYear = parseScheduleDate('+1y', today);
    assert.equal(oneYear.ok, true);
    if (oneYear.ok) assert.equal(oneYear.value, '2027-12-10');

    const word = parseScheduleDate('today', today);
    assert.equal(word.ok, true);
    if (word.ok) assert.equal(word.value, '2026-12-10');
  });

  it('anchors offsets, weekday names, and yearless dates to the viewed anchor while keeping today/tomorrow/yesterday anchored to today', () => {
    const officeToday = '2026-12-11';
    const shown = '2025-12-13';

    assert.deepEqual(parseScheduleDate('-6m', officeToday, shown), {
      ok: true,
      value: '2025-06-13',
      display: 'Friday, June 13, 2025',
    });
    assert.deepEqual(parseScheduleDate('+6m', officeToday, shown), {
      ok: true,
      value: '2026-06-13',
      display: 'Saturday, June 13, 2026',
    });
    assert.deepEqual(parseScheduleDate('+4w', officeToday, shown), {
      ok: true,
      value: '2026-01-10',
      display: 'Saturday, January 10, 2026',
    });
    assert.deepEqual(parseScheduleDate('11 5', officeToday, shown), {
      ok: true,
      value: '2025-11-05',
      display: 'Wednesday, November 5, 2025',
    });
    assert.deepEqual(parseScheduleDate('fri', officeToday, shown), {
      ok: true,
      value: '2025-12-19',
      display: 'Friday, December 19, 2025',
    });
    assert.deepEqual(parseScheduleDate('today', officeToday, shown), {
      ok: true,
      value: '2026-12-11',
      display: 'Friday, December 11, 2026',
    });
    assert.deepEqual(parseScheduleDate('tomorrow', officeToday, shown), {
      ok: true,
      value: '2026-12-12',
      display: 'Saturday, December 12, 2026',
    });
    assert.deepEqual(parseScheduleDate('yesterday', officeToday, shown), {
      ok: true,
      value: '2026-12-10',
      display: 'Thursday, December 10, 2026',
    });
    assert.equal(parseScheduleDate('-6m', '').ok, false);
  });

  it('rejects unreal calendar dates, malformed space forms, and out-of-range years', () => {
    assert.equal(parseScheduleDate('2026-02-30', today).ok, false);
    assert.equal(parseScheduleDate('2025-02-29', today).ok, false);
    assert.equal(parseScheduleDate('02 30 26', today).ok, false);
    assert.equal(parseScheduleDate('2 29 25', today).ok, false);
    assert.equal(parseScheduleDate('12 13 2', today).ok, false);
    assert.equal(parseScheduleDate('13 01 25', today).ok, false);
    assert.equal(parseScheduleDate('+200y', today).ok, false);
    assert.equal(parseScheduleDate('2024-02-29', today).ok, true);
    assert.equal(parseScheduleDate(`${MIN_YEAR - 1}-01-01`, today).ok, false);
    assert.equal(parseScheduleDate(`${MAX_YEAR + 1}-01-01`, today).ok, false);
  });
});

describe('setDateYearMonth', () => {
  it('clamps month-end days across non-leap and leap February', () => {
    assert.equal(setDateYearMonth('2026-01-31', 2026, 2), '2026-02-28');
    assert.equal(setDateYearMonth('2024-01-31', 2024, 2), '2024-02-29');
    assert.equal(setDateYearMonth('2026-03-31', 2026, 4), '2026-04-30');
  });

  it('clamps out-of-range year and month arguments', () => {
    assert.equal(setDateYearMonth('2026-06-15', 1800, 15), '1900-12-15');
    assert.equal(setDateYearMonth('2026-06-15', 2500, 0), '2100-01-15');
  });
});
