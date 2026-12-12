import assert from 'node:assert/strict';
import { test } from 'node:test';
import { todayIn } from '../time.ts';
import { parseBirthdate, parseName, parsePhone, parseDate, parseMoney, parseTime, parseTyped, parseWholeNumber } from './parsers.ts';

const TODAY = '2026-11-10';
const DATE_HINT = 'Type YYYY-MM-DD, today, tomorrow, +3d, -2d or a weekday like fri.';
const DATE_UNREAL = 'Not a real date. Type YYYY-MM-DD, today, tomorrow, +3d, -2d or a weekday like fri.';
const TIME_HINT = 'Type a time like 9, 930, 9:30, 14:00 or 2:30pm.';
const NUMBER_HINT = 'Type a whole number like 12.';
const MONEY_HINT = 'Type dollars and cents with at most 2 decimals, like 12.50.';

function dateValue(text: string, today = TODAY): string | null {
  const parsed = parseDate(text, today);
  return parsed.ok ? parsed.value : null;
}

test('dates accept ISO and echo the long date', () => {
  assert.deepEqual(parseDate('2026-11-14', TODAY), {
    ok: true,
    value: '2026-11-14',
    display: 'Saturday, November 14, 2026',
  });
});

test('dates refuse ISO days that do not exist', () => {
  for (const text of ['2026-02-30', '2026-13-01', '2026-00-10', '2026-11-31']) {
    assert.deepEqual(parseDate(text, TODAY), { ok: false, message: DATE_UNREAL }, text);
  }
});

test('dates accept today and tomorrow relative to the given office day', () => {
  assert.equal(dateValue('today'), '2026-11-10');
  assert.deepEqual(parseDate(' Tomorrow ', TODAY), {
    ok: true,
    value: '2026-11-11',
    display: 'Wednesday, November 11, 2026',
  });
});

test('dates accept plus and minus day offsets across month ends', () => {
  assert.equal(dateValue('+3d'), '2026-11-13');
  assert.equal(dateValue('-10d'), '2026-10-31');
  assert.equal(dateValue('+0d'), '2026-11-10');
  assert.equal(dateValue('+25d'), '2026-12-05');
});

test('dates accept plus and minus week, month, and year offsets and clamp month ends', () => {
  assert.equal(dateValue('+4w'), '2026-12-08');
  assert.equal(dateValue('-2w'), '2026-10-27');
  assert.equal(dateValue('+3m'), '2027-02-10');
  assert.equal(dateValue('+6m'), '2027-05-10');
  assert.equal(dateValue('-1m'), '2026-10-10');
  assert.equal(dateValue('+1y'), '2027-11-10');
  assert.equal(dateValue('-1y'), '2025-11-10');
  assert.equal(dateValue('+1m', '2026-01-31'), '2026-02-28');
  assert.equal(dateValue('+1m', '2024-01-31'), '2024-02-29');
  assert.equal(dateValue('+1y', '2024-02-29'), '2025-02-28');
  assert.deepEqual(parseDate('+999999y', TODAY), { ok: false, message: DATE_UNREAL });
});

test('weekday names mean the next such day and never today', () => {
  assert.equal(dateValue('tuesday'), '2026-11-17');
  assert.equal(dateValue('wed'), '2026-11-11');
  assert.equal(dateValue('Monday'), '2026-11-16');
  assert.equal(dateValue('sun'), '2026-11-15');
});

test('dates refuse unknown text with what to type', () => {
  for (const text of ['', 'soon', '3d', '+d', 'someday', '11/14/2026', 'tu']) {
    assert.deepEqual(parseDate(text, TODAY), { ok: false, message: DATE_HINT }, text);
  }
});

test('a date typed just after UTC midnight resolves from the office day', () => {
  const instant = new Date('2026-11-11T04:30:00Z');
  const chicago = todayIn('America/Chicago', instant);
  assert.equal(chicago, '2026-11-10');
  assert.equal(dateValue('today', chicago), '2026-11-10');
  assert.equal(dateValue('tomorrow', chicago), '2026-11-11');
  assert.equal(dateValue('+1d', chicago), '2026-11-11');
  assert.equal(dateValue('tue', chicago), '2026-11-17');
  assert.equal(dateValue('tomorrow', todayIn('UTC', instant)), '2026-11-12');
});

test('times accept bare hours, packed digits, colons and the 24-hour clock', () => {
  const cases: Array<[string, string, string]> = [
    ['9', '09:00', '9:00 AM'],
    ['930', '09:30', '9:30 AM'],
    ['0930', '09:30', '9:30 AM'],
    ['9:30', '09:30', '9:30 AM'],
    ['14:00', '14:00', '2:00 PM'],
    ['1430', '14:30', '2:30 PM'],
    ['0:05', '00:05', '12:05 AM'],
  ];
  for (const [text, value, display] of cases) {
    assert.deepEqual(parseTime(text), { ok: true, value, display }, text);
  }
});

test('times accept am and pm with and without minutes', () => {
  const cases: Array<[string, string, string]> = [
    ['2pm', '14:00', '2:00 PM'],
    ['2:30pm', '14:30', '2:30 PM'],
    ['2:30 PM', '14:30', '2:30 PM'],
    ['9am', '09:00', '9:00 AM'],
    ['12am', '00:00', '12:00 AM'],
    ['12pm', '12:00', '12:00 PM'],
    ['12:15pm', '12:15', '12:15 PM'],
  ];
  for (const [text, value, display] of cases) {
    assert.deepEqual(parseTime(text), { ok: true, value, display }, text);
  }
});

test('times refuse impossible clock readings with what to type', () => {
  for (const text of ['', '25', '24:00', '9:60', '13pm', '0pm', 'noon', '9:3', '12345', '9:30:00', '960']) {
    assert.deepEqual(parseTime(text), { ok: false, message: TIME_HINT }, text);
  }
});

test('whole numbers accept digits and refuse everything else', () => {
  assert.deepEqual(parseWholeNumber('42'), { ok: true, value: 42, display: '42' });
  assert.deepEqual(parseWholeNumber(' 7 '), { ok: true, value: 7, display: '7' });
  assert.deepEqual(parseWholeNumber('0'), { ok: true, value: 0, display: '0' });
  for (const text of ['', '4.5', '-3', 'abc', '1,000', '1e3']) {
    assert.deepEqual(parseWholeNumber(text), { ok: false, message: NUMBER_HINT }, text);
  }
});

test('money returns integer cents and never a float', () => {
  const cases: Array<[string, number, string]> = [
    ['12.50', 1250, '$12.50'],
    ['$12.5', 1250, '$12.50'],
    ['12', 1200, '$12.00'],
    ['.75', 75, '$0.75'],
    ['0.07', 7, '$0.07'],
    ['0.29', 29, '$0.29'],
    ['19.99', 1999, '$19.99'],
    ['1234567.89', 123456789, '$1234567.89'],
  ];
  for (const [text, value, display] of cases) {
    assert.deepEqual(parseMoney(text), { ok: true, value, display }, text);
  }
});

test('money refuses more than two decimals and malformed amounts', () => {
  for (const text of ['12.345', '', '.', '$', '-5', '1.2.3', 'abc', '12.', '1,250.00']) {
    assert.deepEqual(parseMoney(text), { ok: false, message: MONEY_HINT }, text);
  }
});

test('typed steps dispatch to the parser of their kind and canonicalise the value to text', () => {
  assert.deepEqual(parseTyped({ kind: 'date', today: TODAY }, '+1d'), {
    ok: true,
    value: '2026-11-11',
    display: 'Wednesday, November 11, 2026',
  });
  assert.deepEqual(parseTyped({ kind: 'schedule_date', today: TODAY }, '12 13 25'), {
    ok: true,
    value: '2025-12-13',
    display: 'Saturday, December 13, 2025',
  });
  assert.deepEqual(parseTyped({ kind: 'schedule_date', today: TODAY, anchor: '2025-12-13' }, '-6m'), {
    ok: true,
    value: '2025-06-13',
    display: 'Friday, June 13, 2025',
  });
  assert.deepEqual(parseTyped({ kind: 'time' }, '2pm'), { ok: true, value: '14:00', display: '2:00 PM' });
  assert.deepEqual(parseTyped({ kind: 'number' }, '5'), { ok: true, value: '5', display: '5' });
  assert.deepEqual(parseTyped({ kind: 'money' }, '1.5'), { ok: true, value: '150', display: '$1.50' });
  assert.deepEqual(parseTyped({ kind: 'number' }, 'x'), { ok: false, message: NUMBER_HINT });
  assert.deepEqual(parseTyped({ kind: 'money' }, '1.234'), { ok: false, message: MONEY_HINT });
});

const NAME_HINT = 'Type a first and last name like Maya Chen or Chen, Maya.';
const BIRTH_HINT = 'Type a birthdate as YYYY-MM-DD or MM/DD/YYYY, like 1980-06-15 or 06/15/1980.';
const BIRTH_UNREAL = 'Not a real date. Type a birthdate as YYYY-MM-DD or MM/DD/YYYY.';
const BIRTH_FUTURE = 'A birthdate cannot be after today. Type a birthdate as YYYY-MM-DD or MM/DD/YYYY.';
const PHONE_HINT = 'Type a 10-digit phone like 555-014-2000 or (555) 014-2000.';

test('names accept space comma and collapsed whitespace forms', () => {
  for (const text of ['Maya Chen', 'Chen, Maya', '  Maya    Chen ']) {
    assert.deepEqual(parseName(text), { ok: true, value: { first_name: 'Maya', last_name: 'Chen' }, display: 'Maya CHEN' });
  }
});

test('names preserve multiple first names hyphens apostrophes and Unicode', () => {
  for (const [text, first_name, last_name, display] of [
    ['Chen, Mary Ann', 'Mary Ann', 'Chen', 'Mary Ann CHEN'],
    ["Maya O'Neil", 'Maya', "O'Neil", "Maya O'NEIL"],
    ['Garcia-Lopez, Ana', 'Ana', 'Garcia-Lopez', 'Ana GARCIA-LOPEZ'],
    ['Élodie Li', 'Élodie', 'Li', 'Élodie LI'],
    ['de la Cruz, Mary Ann', 'Mary Ann', 'de la Cruz', 'Mary Ann DE LA CRUZ'],
  ]) assert.deepEqual(parseName(text), { ok: true, value: { first_name, last_name }, display });
});

test('names refuse missing parts and malformed words', () => {
  for (const text of ['', '   ', 'Maya', 'Chen,', ', Maya', 'Maya Chen 2', 'Ma1a Chen', 'Chen, Maya, Ann', '-Maya Chen', 'Maya Chen-']) {
    assert.deepEqual(parseName(text), { ok: false, message: NAME_HINT }, text);
  }
});

test('birthdates accept ISO slash dates and the office day', () => {
  for (const text of ['1980-06-15', '06/15/1980']) {
    assert.deepEqual(parseBirthdate(text, TODAY), { ok: true, value: '1980-06-15', display: 'Sunday, June 15, 1980' });
  }
  assert.deepEqual(parseBirthdate(TODAY, TODAY), { ok: true, value: TODAY, display: 'Tuesday, November 10, 2026' });
});

test('birthdates refuse future dates in both formats', () => {
  for (const text of ['2026-11-11', '11/11/2026']) assert.deepEqual(parseBirthdate(text, TODAY), { ok: false, message: BIRTH_FUTURE }, text);
});

test('birthdates refuse nonexistent dates in both formats', () => {
  for (const text of ['2025-02-30', '02/30/2025']) assert.deepEqual(parseBirthdate(text, TODAY), { ok: false, message: BIRTH_UNREAL }, text);
});

test('birthdates refuse relative words and malformed text', () => {
  for (const text of ['today', 'tomorrow', '+3d', 'fri', 'soon', '', '6/15/1980', '1980-6-15']) assert.deepEqual(parseBirthdate(text, TODAY), { ok: false, message: BIRTH_HINT }, text);
});

test('phones accept punctuation and optional leading country code', () => {
  for (const text of ['(555) 014-2000', '555-014-2000', '555.014.2000', '5550142000', '+1 (555) 014-2000', '+15550142000', '1-555-014-2000']) assert.deepEqual(parsePhone(text), { ok: true, value: '5550142000', display: '555-014-2000' }, text);
});

test('phones refuse wrong lengths country codes and characters', () => {
  for (const text of ['', '555-014-200', '555-014-20001', '+5550142000', '+2 555 014 2000', '1 555 014 2000 1', '555-014-2x00', 'ext 555', '555+0142000']) assert.deepEqual(parsePhone(text), { ok: false, message: PHONE_HINT }, text);
});

test('registration typed steps return canonical date JSON name and phone', () => {
  assert.deepEqual(parseTyped({ kind: 'birthdate', today: TODAY }, '06/15/1980'), { ok: true, value: '1980-06-15', display: 'Sunday, June 15, 1980' });
  assert.deepEqual(parseTyped({ kind: 'name' }, 'Chen, Maya'), { ok: true, value: '{"first_name":"Maya","last_name":"Chen"}', display: 'Maya CHEN' });
  assert.deepEqual(parseTyped({ kind: 'phone' }, '+15550142000'), { ok: true, value: '5550142000', display: '555-014-2000' });
  assert.deepEqual(parseTyped({ kind: 'name' }, ''), { ok: false, message: NAME_HINT });
});
