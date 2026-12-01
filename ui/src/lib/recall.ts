import type { DueRecallPayload, LastContactPayload, RecallKindPayload } from './api/types.ts';
import { OUTCOME_LABEL } from './menu/recallOutcome.ts';

export type RecallView = 'due' | 'unbooked';

export const BOOKED_AT_ANOTHER_OFFICE = 'Booked at another office';
export const NO_VISIT_BOOKED = 'No visit booked';

export function recallKindLabel(kind: RecallKindPayload): string {
  return kind === 'perio_maintenance' ? 'Periodontal maintenance' : 'Prophy';
}

export function recallIntervalText(months: number): string {
  return String(months) + ' mo';
}

export function recallIntervalWords(months: number | null): string {
  if (months === null) return 'practice default';
  return months === 1 ? '1 month' : String(months) + ' months';
}

export function countedFromText(row: Pick<DueRecallPayload, 'counted_from' | 'last_trigger_date'>): string | null {
  return row.counted_from === row.last_trigger_date ? null : 'from ' + row.counted_from;
}

export function overdueText(months: number): string {
  if (months === 0) return 'Due now';
  if (months === 1) return '1 month overdue';
  return String(months) + ' months overdue';
}

export function nextVisitText(row: Pick<DueRecallPayload, 'next_visit' | 'next_visit_withheld'>): string {
  if (row.next_visit_withheld) return BOOKED_AT_ANOTHER_OFFICE;
  if (row.next_visit === null) return NO_VISIT_BOOKED;
  return 'Booked ' + row.next_visit.starts_local.slice(0, 10) + ' ' + row.next_visit.starts_local.slice(11, 16);
}

export function lastContactText(contact: LastContactPayload | null): string {
  return contact === null ? '\u2014' : OUTCOME_LABEL[contact.outcome] + ' ' + contact.contacted_on;
}

export function viewTitle(view: RecallView): string {
  return view === 'due' ? 'All due' : 'Due, no visit booked';
}
