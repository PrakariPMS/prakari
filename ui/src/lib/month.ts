export const WEEKDAY_INITIALS = ['S', 'M', 'T', 'W', 'T', 'F', 'S'] as const;

export type MonthCell = {
  date: string;
  day: number;
  inMonth: boolean;
  state: 'selected' | 'closed' | 'outside' | 'open';
};

function utcDate(year: number, monthIndex: number, day: number): Date {
  return new Date(Date.UTC(year, monthIndex, day));
}

function iso(date: Date): string {
  return date.toISOString().slice(0, 10);
}

export function monthLabel(date: string): string {
  const [year, month] = date.split('-').map(Number);
  return new Intl.DateTimeFormat('en-US', { timeZone: 'UTC', month: 'long', year: 'numeric' }).format(utcDate(year, month - 1, 1));
}

export function monthDayAriaLabel(date: string, openSlots: number | null, dots: number): string {
  const [year, month, day] = date.split('-').map(Number);
  const shortDate = new Intl.DateTimeFormat('en-US', {
    timeZone: 'UTC',
    month: 'short',
    day: 'numeric',
  }).format(utcDate(year, month - 1, day));
  if (openSlots === null) return shortDate;
  if (dots >= 3 || openSlots >= 3) return `${shortDate}, 3 or more open slots`;
  if (openSlots === 2) return `${shortDate}, 2 open slots`;
  if (openSlots === 1) return `${shortDate}, 1 open slot`;
  return `${shortDate}, no open slots`;
}

export function shiftMonth(date: string, months: number): string {
  const [year, month, day] = date.split('-').map(Number);
  const first = utcDate(year, month - 1 + months, 1);
  const last = utcDate(first.getUTCFullYear(), first.getUTCMonth() + 1, 0).getUTCDate();
  return iso(utcDate(first.getUTCFullYear(), first.getUTCMonth(), Math.min(day, last)));
}

export function monthGrid(selected: string, closed: ReadonlySet<string>): MonthCell[] {
  const [year, month] = selected.split('-').map(Number);
  const first = utcDate(year, month - 1, 1);
  const lead = first.getUTCDay();
  const days = utcDate(year, month, 0).getUTCDate();
  const total = Math.ceil((lead + days) / 7) * 7;
  const start = utcDate(year, month - 1, 1 - lead);
  const cells: MonthCell[] = [];
  for (let index = 0; index < total; index += 1) {
    const date = utcDate(start.getUTCFullYear(), start.getUTCMonth(), start.getUTCDate() + index);
    const value = iso(date);
    const inMonth = date.getUTCMonth() === month - 1;
    const state = value === selected ? 'selected' : !inMonth ? 'outside' : closed.has(value) ? 'closed' : 'open';
    cells.push({ date: value, day: date.getUTCDate(), inMonth, state });
  }
  return cells;
}
