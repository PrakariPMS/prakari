import { MAX_SCHEDULE_YEAR, MIN_SCHEDULE_YEAR, parseScheduleDate } from './menu/parsers.ts';

export { parseScheduleDate, MAX_SCHEDULE_YEAR as MAX_YEAR, MIN_SCHEDULE_YEAR as MIN_YEAR };

export const MONTH_NAMES = [
  'January',
  'February',
  'March',
  'April',
  'May',
  'June',
  'July',
  'August',
  'September',
  'October',
  'November',
  'December',
] as const;

/** Change the year and month of an ISO date, clamping the day to month length. */
export function setDateYearMonth(iso: string, year: number, month: number): string {
  const clampedYear = Math.min(MAX_SCHEDULE_YEAR, Math.max(MIN_SCHEDULE_YEAR, Math.trunc(year)));
  const clampedMonth = Math.min(12, Math.max(1, Math.trunc(month)));
  const currentDay = Number(iso.split('-')[2]) || 1;
  const lastDay = new Date(Date.UTC(clampedYear, clampedMonth, 0)).getUTCDate();
  const day = Math.min(Math.max(1, currentDay), lastDay);
  return `${String(clampedYear).padStart(4, '0')}-${String(clampedMonth).padStart(2, '0')}-${String(day).padStart(2, '0')}`;
}
