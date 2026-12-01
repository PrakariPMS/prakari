import { ApiError } from '../api/api.ts';
import { failureText } from '../failureText.ts';
import { displayName, longDate, visitRange, waitingText } from '../time.ts';

export type AppointmentAction = 'confirm' | 'left_message' | 'arrive' | 'seat' | 'check_out' | 'no_show' | 'cancel';

const NOTICE: Record<Exclude<AppointmentAction, 'cancel'>, string> = {
  confirm: 'Confirmed',
  left_message: 'Left message',
  arrive: 'Arrived',
  seat: 'Seated',
  check_out: 'Checked out',
  no_show: 'No-show',
};

export const noShowConfirm = 'No-show {patient} {time}?';

export function fillVisitPrompt(template: string, patient: string, time: string): string {
  return template.replaceAll('{patient}', patient).replaceAll('{time}', time);
}

export function appointmentNotice(action: AppointmentAction, patient: string, time: string): string {
  if (action === 'cancel') return `Cancelled ${time} visit: ${patient} · moved to Unscheduled`;
  return `${NOTICE[action]}: ${patient}`;
}

const HELD: Record<string, string> = {
  operatory: 'holds the chair',
  dentist: 'holds the dentist',
  hygienist: 'holds the hygienist',
  patient: 'holds the patient',
};

export type RefusalConflict = {
  role?: string;
  appointment_id: string | null;
  patient_name?: string | null;
  starts_local?: string | null;
  ends_local?: string | null;
  office_id?: string | null;
};

export function refusalText(
  body: {
    error: string;
    message?: string | null;
    conflicts?: ReadonlyArray<RefusalConflict>;
    date?: string | null;
    starts_local?: string | null;
    ends_local?: string | null;
  },
  privacy = false,
  status = 0,
): string {
  const scheduled = replacementSentence(body);
  const text =
    scheduled ??
    failureText(
      new ApiError(status, body.error, {
        error: body.error,
        message: body.message === '' ? null : (body.message ?? null),
      }),
    );
  const clauses = (body.conflicts ?? [])
    .map((conflict) => conflictClause(conflict, privacy))
    .filter((clause): clause is string => clause !== null);
  if (clauses.length === 0) return text;
  const stem = text.endsWith('.') ? text.slice(0, -1) : text;
  return `${stem}: ${clauses.join(', ')}.`;
}

function present(value: string | null | undefined): value is string {
  return value != null && value !== '';
}

function replacementSentence(body: {
  error: string;
  date?: string | null;
  starts_local?: string | null;
  ends_local?: string | null;
}): string | null {
  if (body.error !== 'replacement_still_booked') return null;
  const date = body.date;
  const start = body.starts_local;
  const end = body.ends_local;
  if (!present(date) || !present(start) || !present(end)) return null;
  return `The replacement visit on ${longDate(date)} at ${visitRange(start, end)} is still booked.`;
}

function conflictClause(conflict: RefusalConflict, privacy: boolean): string | null {
  const name = conflict.patient_name;
  const start = conflict.starts_local;
  const end = conflict.ends_local;
  const held = conflict.role == null ? undefined : HELD[conflict.role];
  if (name == null || name === '' || start == null || end == null || held == null) return null;
  return `${displayName(name, privacy)} ${visitRange(start, end)} ${held}`;
}

export function shownConflict(
  conflicts: ReadonlyArray<RefusalConflict> | undefined,
  shown: { officeId: string; date: string },
): string | null {
  for (const conflict of conflicts ?? []) {
    const id = conflict.appointment_id;
    const start = conflict.starts_local;
    const office = conflict.office_id;
    if (id == null || id === '' || start == null || start.length < 10) continue;
    if (office == null || office === '' || office !== shown.officeId) continue;
    if (start.slice(0, 10) !== shown.date) continue;
    return id;
  }
  return null;
}

export function waitingChip(arrivedAt: string | null, now: Date): string {
  return `Waiting · ${waitingText(arrivedAt, now)}`;
}

export function cardUndoEvent(undo: { event_id: string } | null | undefined): string | null {
  if (undo == null) return null;
  return undo.event_id;
}
