export function minutesOfDay(date: string, local: string): number {
  const day = local.slice(0, 10);
  if (day < date) return 0;
  if (day > date) return 24 * 60;
  return Number(local.slice(11, 13)) * 60 + Number(local.slice(14, 16));
}

export function clock(minutes: number): string {
  const hours = Math.floor(minutes / 60) % 24;
  const rest = minutes % 60;
  const twelve = ((hours + 11) % 12) + 1;
  return `${twelve}:${String(rest).padStart(2, '0')}`;
}

export function meridiem(minutes: number): string {
  return Math.floor(minutes / 60) % 24 >= 12 ? 'PM' : 'AM';
}

export function cardRange(from: number, to: number): string {
  return `${clock(from)}–${clock(to)}`;
}

export function longRange(from: number, to: number): string {
  if (meridiem(from) === meridiem(to)) {
    return `${clock(from)}–${clock(to)} ${meridiem(to)}`;
  }
  return `${clock(from)} ${meridiem(from)}–${clock(to)} ${meridiem(to)}`;
}

export type VisitTimes = { minutes: number; range: string; cardRange: string };

function wallParts(local: string): { date: string; minutes: number } {
  return { date: local.slice(0, 10), minutes: Number(local.slice(11, 13)) * 60 + Number(local.slice(14, 16)) };
}

function wallMs(local: string): number {
  const [year, month, day] = local.slice(0, 10).split('-').map(Number);
  const { minutes } = wallParts(local);
  return Date.UTC(year, month - 1, day, 0, minutes);
}

function zoneOffsetMs(timeZone: string, instantMs: number): number {
  return wallMs(localDateTime(timeZone, new Date(instantMs).toISOString())) - instantMs;
}

function instantOfWall(timeZone: string, local: string): number {
  const guess = wallMs(local);
  return guess - zoneOffsetMs(timeZone, guess - zoneOffsetMs(timeZone, guess));
}

function daysBetween(from: string, to: string): number {
  return Math.round((wallMs(`${to}T00:00`) - wallMs(`${from}T00:00`)) / (24 * 60 * MS_PER_MINUTE));
}

function dayMark(days: number): string {
  if (days <= 0) return '';
  return ` (+${days} ${days === 1 ? 'day' : 'days'})`;
}

export function minutesSince(date: string, local: string): number {
  return daysBetween(date, local.slice(0, 10)) * 24 * 60 + wallParts(local).minutes;
}

export function visitRange(startsLocal: string, endsLocal: string): string {
  const start = wallParts(startsLocal);
  const end = wallParts(endsLocal);
  return longRange(start.minutes, end.minutes) + dayMark(daysBetween(start.date, end.date));
}

export function visitCardRange(startsLocal: string, endsLocal: string): string {
  const start = wallParts(startsLocal);
  const end = wallParts(endsLocal);
  return cardRange(start.minutes, end.minutes);
}

export function visitCardLabel(startsLocal: string, endsLocal: string): string {
  const start = wallParts(startsLocal);
  const end = wallParts(endsLocal);
  return cardRange(start.minutes, end.minutes) + dayMark(daysBetween(start.date, end.date));
}

export function visitTimes(startsLocal: string, endsLocal: string, timeZone: string): VisitTimes {
  return {
    minutes: Math.round(
      (instantOfWall(timeZone, endsLocal) - instantOfWall(timeZone, startsLocal)) / MS_PER_MINUTE,
    ),
    range: visitRange(startsLocal, endsLocal),
    cardRange: visitCardRange(startsLocal, endsLocal),
  };
}

export function hourLabel(minutes: number): string {
  const hours = Math.floor(minutes / 60) % 24;
  return `${((hours + 11) % 12) + 1} ${hours >= 12 ? 'PM' : 'AM'}`;
}

export function instantOf(stamp: string): Date {
  return new Date(stamp.includes('T') ? stamp : `${stamp.replace(' ', 'T')}Z`);
}

export function localDateTime(timeZone: string, stamp: string): string {
  const parts = new Intl.DateTimeFormat('en-CA', {
    timeZone,
    year: 'numeric',
    month: '2-digit',
    day: '2-digit',
    hour: '2-digit',
    minute: '2-digit',
    hourCycle: 'h23',
  }).formatToParts(instantOf(stamp));
  const part = (type: string) => parts.find((entry) => entry.type === type)?.value ?? '';
  return `${part('year')}-${part('month')}-${part('day')} ${part('hour')}:${part('minute')}`;
}

export function todayIn(timeZone: string, now: Date): string {
  return new Intl.DateTimeFormat('en-CA', {
    timeZone,
    year: 'numeric',
    month: '2-digit',
    day: '2-digit',
  }).format(now);
}

export function minutesNowIn(timeZone: string, now: Date): number {
  const parts = new Intl.DateTimeFormat('en-US', {
    timeZone,
    hour: '2-digit',
    minute: '2-digit',
    hourCycle: 'h23',
  }).formatToParts(now);
  const part = (type: string) =>
    Number(parts.find((entry) => entry.type === type)?.value ?? 0);
  return part('hour') * 60 + part('minute');
}

export function clockAt(timeZone: string, instant: string): string {
  const minutes = minutesNowIn(timeZone, new Date(instant));
  return `${clock(minutes)} ${meridiem(minutes)}`;
}

export function shiftDate(date: string, days: number): string {
  const [year, month, day] = date.split('-').map(Number);
  const shifted = new Date(Date.UTC(year, month - 1, day + days));
  return shifted.toISOString().slice(0, 10);
}

export function longDate(date: string): string {
  const [year, month, day] = date.split('-').map(Number);
  return new Intl.DateTimeFormat('en-US', {
    timeZone: 'UTC',
    weekday: 'long',
    month: 'long',
    day: 'numeric',
    year: 'numeric',
  }).format(new Date(Date.UTC(year, month - 1, day)));
}

export function shortDate(date: string): string {
  const [year, month, day] = date.split('-').map(Number);
  return new Intl.DateTimeFormat('en-US', {
    timeZone: 'UTC',
    month: 'short',
    day: 'numeric',
    year: 'numeric',
  }).format(new Date(Date.UTC(year, month - 1, day)));
}

export function shortDayDate(date: string): string {
  const [year, month, day] = date.split('-').map(Number);
  return new Intl.DateTimeFormat('en-US', {
    timeZone: 'UTC',
    weekday: 'short',
    month: 'short',
    day: 'numeric',
    year: 'numeric',
  }).format(new Date(Date.UTC(year, month - 1, day)));
}

export function hoursBooked(available: number, open: number): string {
  return `${(Math.round(((available - open) / 60) * 10) / 10).toFixed(1)}h booked`;
}

export function displayName(full: string, privacy: boolean): string {
  if (!privacy) return full;
  const words = full.trim().split(/\s+/);
  if (words.length < 2) return full;
  return `${words[0][0]}. ${words.slice(1).join(' ')}`;
}

export function initials(full: string): string {
  const words = full.trim().split(/\s+/);
  const first = words[0]?.[0] ?? '';
  const last = words.length > 1 ? (words[words.length - 1][0] ?? '') : '';
  return (first + last).toUpperCase();
}

export function waitingText(arrivedAt: string | null, now: Date): string {
  const arrived = arrivedAt === null ? Number.NaN : Date.parse(arrivedAt);
  const minutes = Number.isNaN(arrived) ? 0 : Math.floor((now.getTime() - arrived) / 60_000);
  if (minutes < 60) return `${Math.max(minutes, 0)}m`;
  return `${Math.floor(minutes / 60)}h ${minutes % 60}m`;
}

const SKEW_NOTICE_AFTER_MS = 5 * 60_000;
const MS_PER_MINUTE = 60_000;

let offsetMs = 0;
const listeners = new Set<() => void>();

export function noteServerNow(serverInstant: string, localNowMs: number = Date.now()): void {
  offsetMs = instantOf(serverInstant).getTime() - localNowMs;
  for (const listener of listeners) listener();
}

export function serverNow(localNowMs: number = Date.now()): Date {
  return new Date(localNowMs + offsetMs);
}

export function clockSkewNotice(): string | null {
  if (Math.abs(offsetMs) <= SKEW_NOTICE_AFTER_MS) return null;
  const minutes = Math.ceil(Math.abs(offsetMs) / MS_PER_MINUTE);
  return `This computer's clock is off by ${minutes} minutes.`;
}

export function onServerNoted(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}
