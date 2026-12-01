export type TimelineStop = {
  date: string;
  pinned: boolean;
};

export type StepDirection = -1 | 1;

export function stopsWithToday(stops: readonly TimelineStop[], today: string): TimelineStop[] {
  const byDate = new Map<string, TimelineStop>();
  for (const stop of stops) {
    if (!byDate.has(stop.date)) byDate.set(stop.date, { date: stop.date, pinned: stop.pinned });
  }
  byDate.set(today, { date: today, pinned: true });
  return [...byDate.values()].sort((left, right) => left.date.localeCompare(right.date));
}

const DATE_JUMP = /^@(\d{4}-\d{2}-\d{2})$/;

export function nearestStopOnOrBefore(stops: readonly string[], date: string): string | null {
  const eligible = stops.filter((stop) => stop <= date).sort((left, right) => left.localeCompare(right));
  return eligible.at(-1) ?? null;
}

export function jumpedDate(input: string): string | null {
  const match = DATE_JUMP.exec(input.trim());
  return match ? match[1] : null;
}

export function stepStop(dates: readonly string[], current: string, direction: StepDirection): string {
  const ordered = [...new Set(dates)].sort((left, right) => left.localeCompare(right));
  const index = ordered.indexOf(current);
  if (index < 0) return current;
  const next = index + direction;
  if (next < 0 || next >= ordered.length) return ordered[index];
  return ordered[next];
}
