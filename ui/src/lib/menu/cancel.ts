import type { CancelAppointmentPayload, CancelReasonPayload } from '../api/types.ts';
import { cancelReasonWords } from '../unscheduled.ts';
import { MenuCancel, type MenuSurface } from './controller.ts';
import type { SelectOption } from './model.ts';

export const PROMPT_CANCEL_REASON = 'Cancel reason';
export const NEXT_OPENINGS_REBOOK = 'rebook';
export const NEXT_OPENINGS_SKIP = 'skip';
const NO_REASON = 'none';
const CONFIRM_CANCEL = 'confirm';
const BOOK_PERMISSION = 'schedule.book';

export const CANCEL_REASON_OPTIONS: readonly SelectOption[] = [
  { id: 'schedule_conflict', label: 'Schedule conflict', key: 's', glyph: 'clock' },
  { id: 'illness', label: 'Illness', key: 'i', glyph: 'user' },
  { id: 'cost', label: 'Cost', key: 'c', glyph: 'rows' },
  { id: 'office_cancelled', label: 'Office cancelled', key: 'f', glyph: 'calendar' },
  { id: 'other', label: 'Other', key: 'o', glyph: 'rows' },
  { id: NO_REASON, label: 'No reason', key: 'n', glyph: 'x' },
];

export const NEXT_OPENINGS_OPTIONS: readonly SelectOption[] = [
  { id: NEXT_OPENINGS_REBOOK, label: 'Offer next openings', key: 'r', glyph: 'calendar' },
  { id: NEXT_OPENINGS_SKIP, label: 'Not now', key: 'n', glyph: 'x' },
];

const CONFIRM_OPTION: SelectOption = {
  id: CONFIRM_CANCEL,
  label: 'Cancel visit',
  description: 'Moves to Unscheduled, history kept.',
  key: 'y',
  glyph: 'check',
};

const CANCEL_REASONS: ReadonlySet<string> = new Set<CancelReasonPayload>([
  'schedule_conflict',
  'illness',
  'cost',
  'office_cancelled',
  'other',
]);

export type CancelAppointmentFlow = {
  patientName: string;
  visitTime: string;
  appointmentTypeId: string | null;
  officePermissions: readonly string[];
  menu: Pick<MenuSurface, 'select'>;
  cancel: (reason: CancelReasonPayload | null) => Promise<CancelAppointmentPayload>;
  onCancelled: (result: CancelAppointmentPayload, reason: CancelReasonPayload | null) => Promise<void>;
  rebook: () => Promise<void>;
};

export type CancelAppointmentOutcome = {
  eventId: string;
  reason: CancelReasonPayload | null;
  rebooked: boolean;
};

function parsedReason(choice: string): CancelReasonPayload | null {
  return CANCEL_REASONS.has(choice) ? (choice as CancelReasonPayload) : null;
}

export function cancelConfirmSentence(
  patientName: string,
  visitTime: string,
  reason: CancelReasonPayload | null,
): string {
  const words = cancelReasonWords(reason);
  if (words !== undefined) return `Cancel ${patientName} at ${visitTime} (${words})?`;
  return `Cancel ${patientName} at ${visitTime}?`;
}

export function nextOpeningsPrompt(patientName: string): string {
  return `Next openings for ${patientName}`;
}

export async function runCancelAppointment(
  flow: CancelAppointmentFlow,
): Promise<CancelAppointmentOutcome | null> {
  let reason: CancelReasonPayload | null;
  try {
    const picked = await flow.menu.select(CANCEL_REASON_OPTIONS, { prompt: PROMPT_CANCEL_REASON });
    if (typeof picked !== 'string') return null;
    if (picked !== NO_REASON && !CANCEL_REASONS.has(picked)) return null;
    reason = parsedReason(picked);
    const confirmed = await flow.menu.select([CONFIRM_OPTION], {
      prompt: cancelConfirmSentence(flow.patientName, flow.visitTime, reason),
      confirms: true,
    });
    if (typeof confirmed !== 'string') return null;
  } catch (error) {
    if (error instanceof MenuCancel) return null;
    throw error;
  }

  const result = await flow.cancel(reason);
  await flow.onCancelled(result, reason);

  const canOfferOpenings =
    flow.appointmentTypeId !== null &&
    flow.appointmentTypeId !== '' &&
    flow.officePermissions.includes(BOOK_PERMISSION);
  if (!canOfferOpenings) {
    return { eventId: result.event_id, reason, rebooked: false };
  }

  let next: string | readonly string[];
  try {
    next = await flow.menu.select(NEXT_OPENINGS_OPTIONS, {
      prompt: nextOpeningsPrompt(flow.patientName),
    });
  } catch (error) {
    if (error instanceof MenuCancel) {
      return { eventId: result.event_id, reason, rebooked: false };
    }
    throw error;
  }

  if (next !== NEXT_OPENINGS_REBOOK) {
    return { eventId: result.event_id, reason, rebooked: false };
  }

  await flow.rebook();
  return { eventId: result.event_id, reason, rebooked: true };
}
