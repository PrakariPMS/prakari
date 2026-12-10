import type { CancelledVisitPayload, CancelReasonPayload, ShortNoticePayload } from './api/types.ts';
import { unscheduledStatusLabel } from './labels.ts';
import type { FoundVisit, SelectOption } from './menu/model.ts';
import { clock, displayName, meridiem, shortDate } from './time.ts';

export const NOTHING_TO_DO = 'No action is available for this visit.';

const CANCELLED_PREFIX = 'cancelled:';
const ASAP_PREFIX = 'asap:';

export type VisitChoice = { list: 'cancelled' | 'asap'; appointmentId: string };

export function rebookAllowed(row: CancelledVisitPayload): boolean {
  return row.allowed_actions.includes('rebook');
}

export function rowActions(row: CancelledVisitPayload): SelectOption[] {
  if (!rebookAllowed(row)) return [];
  return [{ id: 'rebook', label: 'Rebook', glyph: 'calendar', key: 'r' }];
}

function dayAndTime(local: string): string {
  const day = shortDate(local.slice(0, 10)).replace(/, \d{4}$/, '');
  const minutes = Number(local.slice(11, 13)) * 60 + Number(local.slice(14, 16));
  return `${day}, ${clock(minutes)} ${meridiem(minutes)}`;
}

const CANCEL_REASON_WORDS: Readonly<Record<CancelReasonPayload, string>> = {
  schedule_conflict: 'schedule conflict',
  illness: 'illness',
  cost: 'cost',
  office_cancelled: 'office cancelled',
  other: 'other',
};

export function cancelReasonWords(token: string | null): string | undefined {
  if (token === null || !Object.hasOwn(CANCEL_REASON_WORDS, token)) return undefined;
  return CANCEL_REASON_WORDS[token as CancelReasonPayload];
}

export function unscheduledLabel(row: CancelledVisitPayload, privacy: boolean): string {
  const parts = [
    displayName(row.patient_name, privacy),
    dayAndTime(row.starts_local),
    unscheduledStatusLabel(row.status),
  ];
  const words = cancelReasonWords(row.cancel_reason);
  if (words !== undefined) parts.push(words);
  return parts.join(' · ');
}

export function asapLabel(row: ShortNoticePayload): string {
  const count = row.items.length;
  const base = 'ASAP · ' + dayAndTime(row.starts_local);
  if (count === 0) return base;
  return base + ' · ' + String(count) + (count === 1 ? ' procedure' : ' procedures');
}

export function asapRows(rows: readonly ShortNoticePayload[]): FoundVisit[] {
  return rows.map((row) => ({
    appointmentId: row.appointment_id,
    officeId: row.office_id,
    date: row.starts_local.slice(0, 10),
  }));
}

export function chooseOptions(
  cancelled: readonly CancelledVisitPayload[],
  asap: readonly ShortNoticePayload[],
  privacy: boolean,
): SelectOption[] {
  return [
    ...cancelled.map((row) => ({
      id: CANCELLED_PREFIX + row.appointment_id,
      label: unscheduledLabel(row, privacy),
      glyph: 'calendar',
    })),
    ...asap.map((row) => ({ id: ASAP_PREFIX + row.appointment_id, label: asapLabel(row), glyph: 'clock' })),
  ];
}

export function visitChoice(id: string): VisitChoice | null {
  if (id.startsWith(CANCELLED_PREFIX)) return { list: 'cancelled', appointmentId: id.slice(CANCELLED_PREFIX.length) };
  if (id.startsWith(ASAP_PREFIX)) return { list: 'asap', appointmentId: id.slice(ASAP_PREFIX.length) };
  return null;
}
