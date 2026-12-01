import type { ClosureVisitPayload } from '../api/types.ts';
import { displayName, shortDayDate, visitRange } from '../time.ts';
import { MenuCancel, type MenuSurface } from './controller.ts';
import type { SelectOption } from './model.ts';

export const PROMPT_CLOSE_DAY = 'Close which day';
export const PROMPT_CLOSE_REASON = 'Why is the office closed';
const BOOK_PERMISSION = 'schedule.book';
const CLOSE = 'close';
const MOVE = 'move';
const CANCEL = 'cancel';
const LEAVE = 'leave';

const CLOSE_OPTION: SelectOption = {
  id: CLOSE,
  label: 'Close the day',
  description: 'Booked visits stay until each is moved, cancelled or left.',
  key: 'y',
  glyph: 'check',
};

export type CloseDayFlow = {
  officeName: string;
  officePermissions: readonly string[];
  privacy: boolean;
  askDate: (prompt: string) => Promise<string>;
  menu: Pick<MenuSurface, 'select' | 'input'>;
  wait: <T>(read: Promise<T>) => Promise<T>;
  preview: (on: string) => Promise<ClosureVisitPayload[]>;
  close: (on: string, name: string) => Promise<void>;
  move: (visit: ClosureVisitPayload, on: string) => Promise<boolean>;
  cancel: (visit: ClosureVisitPayload, on: string) => Promise<boolean>;
};

export type CloseDayOutcome = {
  on: string;
  name: string;
  moved: number;
  cancelled: number;
  left: number;
};

function bookedSentence(count: number): string {
  if (count === 0) return 'No visits are booked that day.';
  if (count === 1) return '1 booked visit stays until you move or cancel it.';
  return `${count} booked visits stay until you move or cancel each.`;
}

function closeConfirmSentence(officeName: string, on: string, name: string, count: number): string {
  return `Close ${officeName} on ${shortDayDate(on)} for ${name}? ${bookedSentence(count)}`;
}

function visitLine(visit: ClosureVisitPayload, privacy: boolean): string {
  return `${visitRange(visit.starts_local, visit.ends_local)} ${displayName(visit.patient_name, privacy)}`;
}

function visitListNote(visits: readonly ClosureVisitPayload[], privacy: boolean): string {
  return visits.map((visit) => visitLine(visit, privacy)).join('; ');
}

export function closedSummary(officeName: string, outcome: CloseDayOutcome): string {
  const head = `Closed ${officeName} on ${shortDayDate(outcome.on)} for ${outcome.name}.`;
  const total = outcome.moved + outcome.cancelled + outcome.left;
  if (total === 0) return head;
  return `${head} ${outcome.moved} moved, ${outcome.cancelled} cancelled, ${outcome.left} left on the call list.`;
}

const DISPOSITIONS: readonly SelectOption[] = [
  { id: MOVE, label: 'Move', key: 'm', glyph: 'calendar' },
  { id: CANCEL, label: 'Cancel', key: 'x', glyph: 'x' },
  { id: LEAVE, label: 'Leave on the call list', key: 'l', glyph: 'clock' },
];

function dispositionPrompt(visit: ClosureVisitPayload, index: number, total: number, privacy: boolean): string {
  const type = visit.appointment_type === null ? '' : `, ${visit.appointment_type}`;
  return `${visitLine(visit, privacy)}${type} (${index + 1} of ${total})`;
}

async function askReason(flow: CloseDayFlow): Promise<string> {
  let reason = '';
  while (reason === '') reason = (await flow.menu.input(PROMPT_CLOSE_REASON)).trim();
  return reason;
}

async function disposeOne(flow: CloseDayFlow, on: string, visit: ClosureVisitPayload, prompt: string): Promise<'moved' | 'cancelled' | 'left'> {
  const canBook = flow.officePermissions.includes(BOOK_PERMISSION);
  const picked = canBook ? await flow.menu.select(DISPOSITIONS, { prompt }) : LEAVE;
  if (picked === MOVE && (await flow.move(visit, on))) return 'moved';
  if (picked === CANCEL && (await flow.cancel(visit, on))) return 'cancelled';
  return 'left';
}

async function dispose(flow: CloseDayFlow, on: string, visits: readonly ClosureVisitPayload[]): Promise<Omit<CloseDayOutcome, 'on' | 'name'>> {
  const counts = { moved: 0, cancelled: 0, left: 0 };
  for (const [index, visit] of visits.entries()) {
    try {
      counts[await disposeOne(flow, on, visit, dispositionPrompt(visit, index, visits.length, flow.privacy))] += 1;
    } catch (error) {
      if (!(error instanceof MenuCancel)) throw error;
      counts.left += visits.length - index;
      return counts;
    }
  }
  return counts;
}

export async function runCloseDay(flow: CloseDayFlow): Promise<CloseDayOutcome | null> {
  let on: string;
  let name: string;
  let visits: ClosureVisitPayload[];
  try {
    on = await flow.askDate(PROMPT_CLOSE_DAY);
    name = await askReason(flow);
    visits = await flow.wait(flow.preview(on));
    const confirmed = await flow.menu.select([CLOSE_OPTION], {
      prompt: closeConfirmSentence(flow.officeName, on, name, visits.length),
      note: visitListNote(visits, flow.privacy),
      confirms: true,
    });
    if (confirmed !== CLOSE) return null;
  } catch (error) {
    if (error instanceof MenuCancel) return null;
    throw error;
  }
  await flow.wait(flow.close(on, name));
  return { on, name, ...(await dispose(flow, on, visits)) };
}
