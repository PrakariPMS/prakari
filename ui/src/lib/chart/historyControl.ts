import { longDate, shortDate } from '../time.ts';
import type { TimelineStop } from './timeline';

export function historyLabel(current: string, today: string, lastUpdated?: string | null): string {
  if (current === today) {
    return lastUpdated ? `Updated ${longDate(lastUpdated)}` : 'Updated Today';
  }
  return `Viewing: ${longDate(current)}`;
}

export function historyShortLabel(current: string, today: string, lastUpdated?: string | null): string {
  if (current === today) {
    return lastUpdated ? `Updated ${shortDate(lastUpdated)}` : 'Today';
  }
  return shortDate(current);
}

export function readOnlyLine(asOf: string): string {
  return `Viewing ${longDate(asOf)} · read-only`;
}

export function stopsNewestFirst(stops: readonly TimelineStop[]): TimelineStop[] {
  return [...stops].sort((left, right) => right.date.localeCompare(left.date));
}
