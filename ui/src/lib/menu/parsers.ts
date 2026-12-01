import { clock, longDate, meridiem, shiftDate } from '../time.ts';

export type Parsed<T> = { ok: true; value: T; display: string } | { ok: false; message: string };

export type TypedKind =
  | { kind: 'date'; today: string }
  | { kind: 'birthdate'; today: string }
  | { kind: 'name' }
  | { kind: 'phone' }
  | { kind: 'time' }
  | { kind: 'number' }
  | { kind: 'money' };

export type TypedSpec = TypedKind & { optional?: true; blankHint?: string; confirms?: true };

const WEEKDAYS = ['sunday', 'monday', 'tuesday', 'wednesday', 'thursday', 'friday', 'saturday'];
const DAYS_IN_WEEK = 7;
const MINUTES_IN_HOUR = 60;
const HOURS_IN_DAY = 24;
const CENTS_IN_DOLLAR = 100;
const MIN_WEEKDAY_LETTERS = 3;

const DATE_HINT = 'Type YYYY-MM-DD, today, tomorrow, +3d, -2d or a weekday like fri.';
const DATE_UNREAL = 'Not a real date. Type YYYY-MM-DD, today, tomorrow, +3d, -2d or a weekday like fri.';
const TIME_HINT = 'Type a time like 9, 930, 9:30, 14:00 or 2:30pm.';
const NUMBER_HINT = 'Type a whole number like 12.';
const MONEY_HINT = 'Type dollars and cents with at most 2 decimals, like 12.50.';

const ISO_DATE = /^(\d{4})-(\d{2})-(\d{2})$/;
const OFFSET_DATE = /^([+-])(\d+)d$/;
const CLOCK_TIME = /^(\d{1,2}):(\d{2})$/;
const PACKED_TIME = /^(\d{1,2})(\d{2})$/;
const BARE_HOUR = /^\d{1,2}$/;
const MERIDIEM_TIME = /^(\d{1,2})(?::(\d{2}))?\s*(am|pm)$/;
const MONEY = /^\$?(\d*)(?:\.(\d{1,2}))?$/;

function refused(message: string): { ok: false; message: string } {
  return { ok: false, message };
}

function dateResult(value: string): Parsed<string> {
  return { ok: true, value, display: longDate(value) };
}

function weekdayIndex(date: string): number {
  const [year, month, day] = date.split('-').map(Number);
  return new Date(Date.UTC(year, month - 1, day)).getUTCDay();
}

function namedWeekday(word: string): number {
  if (word.length < MIN_WEEKDAY_LETTERS) return -1;
  return WEEKDAYS.findIndex((name) => name === word || name.slice(0, MIN_WEEKDAY_LETTERS) === word);
}

export function parseDate(text: string, today: string): Parsed<string> {
  const word = text.trim().toLowerCase();
  if (ISO_DATE.test(word)) {
    return shiftDate(word, 0) === word ? dateResult(word) : refused(DATE_UNREAL);
  }
  if (word === 'today') return dateResult(today);
  if (word === 'tomorrow') return dateResult(shiftDate(today, 1));
  const offset = OFFSET_DATE.exec(word);
  if (offset !== null) {
    const days = Number(offset[2]);
    return dateResult(shiftDate(today, offset[1] === '-' ? -days : days));
  }
  const target = namedWeekday(word);
  if (target < 0) return refused(DATE_HINT);
  const ahead = ((target - weekdayIndex(today) + DAYS_IN_WEEK - 1) % DAYS_IN_WEEK) + 1;
  return dateResult(shiftDate(today, ahead));
}

const NAME_HINT = 'Type a first and last name like Maya Chen or Chen, Maya.';
const BIRTH_HINT = 'Type a birthdate as YYYY-MM-DD or MM/DD/YYYY, like 1980-06-15 or 06/15/1980.';
const BIRTH_UNREAL = 'Not a real date. Type a birthdate as YYYY-MM-DD or MM/DD/YYYY.';
const BIRTH_FUTURE = 'A birthdate cannot be after today. Type a birthdate as YYYY-MM-DD or MM/DD/YYYY.';
const PHONE_HINT = 'Type a 10-digit phone like 555-014-2000 or (555) 014-2000.';
const NAME_PART = /^\p{L}+(?:[-']\p{L}+)*(?: \p{L}+(?:[-']\p{L}+)*)*$/u;
const SLASH_DATE = /^(\d{2})\/(\d{2})\/(\d{4})$/;

export function parseName(text: string): Parsed<{ first_name: string; last_name: string }> {
  const word = text.trim().replace(/\s+/g, ' ');
  const parts = word.split(',');
  let first_name: string;
  let last_name: string;
  if (parts.length === 2) {
    last_name = parts[0].trim();
    first_name = parts[1].trim();
  } else {
    const words = word.split(' ');
    if (parts.length !== 1 || words.length < 2) return refused(NAME_HINT);
    last_name = words[words.length - 1];
    first_name = words.slice(0, -1).join(' ');
  }
  if (!NAME_PART.test(first_name) || !NAME_PART.test(last_name)) return refused(NAME_HINT);
  return { ok: true, value: { first_name, last_name }, display: first_name + ' ' + last_name.toUpperCase() };
}

export function parseBirthdate(text: string, today: string): Parsed<string> {
  const word = text.trim();
  const slash = SLASH_DATE.exec(word);
  const iso = slash === null ? word : slash[3] + '-' + slash[1] + '-' + slash[2];
  if (!ISO_DATE.test(iso)) return refused(BIRTH_HINT);
  if (shiftDate(iso, 0) !== iso) return refused(BIRTH_UNREAL);
  if (iso > today) return refused(BIRTH_FUTURE);
  return dateResult(iso);
}

export function parsePhone(text: string): Parsed<string> {
  const word = text.trim();
  if (!/^\+?[0-9 ().-]*$/.test(word)) return refused(PHONE_HINT);
  if (word.startsWith('+') && !word.startsWith('+1')) return refused(PHONE_HINT);
  let value = word.replace(/[^0-9]/g, '');
  if (word.startsWith('+1') || (value.length === 11 && value.startsWith('1'))) value = value.slice(1);
  if (value.length !== 10) return refused(PHONE_HINT);
  return { ok: true, value, display: value.slice(0, 3) + '-' + value.slice(3, 6) + '-' + value.slice(6) };
}

function timeResult(hours: number, minutes: number): Parsed<string> {
  if (hours >= HOURS_IN_DAY || minutes >= MINUTES_IN_HOUR) return refused(TIME_HINT);
  const total = hours * MINUTES_IN_HOUR + minutes;
  const value = String(hours).padStart(2, '0') + ':' + String(minutes).padStart(2, '0');
  return { ok: true, value, display: clock(total) + ' ' + meridiem(total) };
}

function twentyFourHour(hour: number, suffix: string): number {
  return (hour % 12) + (suffix === 'pm' ? 12 : 0);
}

export function parseTime(text: string): Parsed<string> {
  const word = text.trim().toLowerCase();
  const suffixed = MERIDIEM_TIME.exec(word);
  if (suffixed !== null) {
    const hour = Number(suffixed[1]);
    if (hour < 1 || hour > 12) return refused(TIME_HINT);
    return timeResult(twentyFourHour(hour, suffixed[3]), Number(suffixed[2] ?? 0));
  }
  const colon = CLOCK_TIME.exec(word);
  if (colon !== null) return timeResult(Number(colon[1]), Number(colon[2]));
  if (BARE_HOUR.test(word)) return timeResult(Number(word), 0);
  const packed = PACKED_TIME.exec(word);
  if (packed !== null) return timeResult(Number(packed[1]), Number(packed[2]));
  return refused(TIME_HINT);
}

export function parseWholeNumber(text: string): Parsed<number> {
  const word = text.trim();
  if (!/^\d+$/.test(word)) return refused(NUMBER_HINT);
  const value = Number(word);
  return { ok: true, value, display: String(value) };
}

export function parseMoney(text: string): Parsed<number> {
  const match = MONEY.exec(text.trim());
  if (match === null || (match[1] === '' && match[2] === undefined)) return refused(MONEY_HINT);
  const dollars = Number(match[1] === '' ? '0' : match[1]);
  const cents = Number((match[2] ?? '').padEnd(2, '0'));
  const total = dollars * CENTS_IN_DOLLAR + cents;
  const whole = Math.floor(total / CENTS_IN_DOLLAR);
  const rest = String(total % CENTS_IN_DOLLAR).padStart(2, '0');
  return { ok: true, value: total, display: '$' + String(whole) + '.' + rest };
}

export function parseTyped(spec: TypedSpec, text: string): Parsed<string> {
  if (spec.kind === 'date') return parseDate(text, spec.today);
  if (spec.kind === 'birthdate') return parseBirthdate(text, spec.today);
  if (spec.kind === 'phone') return parsePhone(text);
  if (spec.kind === 'name') {
    const parsed = parseName(text);
    if (!parsed.ok) return parsed;
    return { ok: true, value: JSON.stringify(parsed.value), display: parsed.display };
  }
  if (spec.kind === 'time') return parseTime(text);
  const parsed = spec.kind === 'number' ? parseWholeNumber(text) : parseMoney(text);
  if (!parsed.ok) return parsed;
  return { ok: true, value: String(parsed.value), display: parsed.display };
}
