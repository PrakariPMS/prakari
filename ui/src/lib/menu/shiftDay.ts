import type { AppointmentPayload, ProviderSegmentPayload, ShiftedDayPayload } from '../api/types.ts';
import { clock, displayName, meridiem, minutesOfDay, visitRange } from '../time.ts';
import { MenuCancel, type MenuSurface } from './controller.ts';
import type { SelectOption } from './model.ts';

export const PROMPT_SHIFT_MINUTES = 'Minutes behind (5 to 120, in steps of 5)';
export const PROMPT_SHIFT_UNTIL = 'Move visits that start before';
export const SHIFT_UNTIL_BLANK = 'Press Enter for the rest of the day.';
const MIN_MINUTES = 5;
const MAX_MINUTES = 120;
const STEP_MINUTES = 5;
const SHIFT = 'shift';
const RESCHEDULE = 'reschedule';
const UNNAMED_PROVIDER = 'This provider';

const SHIFT_OPTION: SelectOption = {
  id: SHIFT,
  label: 'Move the visits',
  description: 'Each visit keeps its items and goes on the call list.',
  key: 'y',
  glyph: 'check',
};

export type ShiftDayFlow = {
  selected: AppointmentPayload;
  cards: readonly AppointmentPayload[];
  privacy: boolean;
  menu: Pick<MenuSurface, 'select' | 'typed'>;
  wait: <T>(read: Promise<T>) => Promise<T>;
  shift: (minutes: number, untilLocal: string | null) => Promise<ShiftedDayPayload>;
};

export type ShiftDayOutcome = { provider: string; minutes: number; moved: number };

export function mainProvider(card: AppointmentPayload): ProviderSegmentPayload | null {
  return (
    card.provider_segments.find(
      (segment) => segment.starts_local === card.starts_local && segment.ends_local === card.ends_local,
    ) ?? null
  );
}

export function shiftTargets(
  cards: readonly AppointmentPayload[],
  selected: AppointmentPayload,
  untilLocal: string | null,
): AppointmentPayload[] {
  const provider = mainProvider(selected);
  if (provider === null) return [];
  return cards.filter(
    (card) =>
      card.allowed_actions.includes(RESCHEDULE) &&
      card.starts_local.slice(0, 10) === selected.starts_local.slice(0, 10) &&
      card.starts_local >= selected.starts_local &&
      (untilLocal === null || card.starts_local < untilLocal) &&
      mainProvider(card)?.provider_id === provider.provider_id,
  );
}

function visitsWord(count: number): string {
  return count === 1 ? 'visit' : 'visits';
}

function clockText(local: string): string {
  const minutes = minutesOfDay(local.slice(0, 10), local);
  return clock(minutes) + ' ' + meridiem(minutes);
}

export function shiftConfirmSentence(provider: string, count: number, startsLocal: string, minutes: number): string {
  return `Move ${provider}'s ${count} ${visitsWord(count)} from ${clockText(startsLocal)} by ${minutes} minutes?`;
}

export function shiftedSummary(outcome: ShiftDayOutcome): string {
  return `Moved ${outcome.provider}'s ${outcome.moved} ${visitsWord(outcome.moved)} by ${outcome.minutes} minutes. They are on the Schedule change call list.`;
}

async function askMinutes(flow: ShiftDayFlow): Promise<number> {
  for (;;) {
    const minutes = Number(await flow.menu.typed(PROMPT_SHIFT_MINUTES, { kind: 'number' }));
    if (minutes >= MIN_MINUTES && minutes <= MAX_MINUTES && minutes % STEP_MINUTES === 0) return minutes;
  }
}

async function askUntil(flow: ShiftDayFlow): Promise<string | null> {
  const day = flow.selected.starts_local.slice(0, 10);
  for (;;) {
    const typed = await flow.menu.typed(PROMPT_SHIFT_UNTIL, {
      kind: 'time',
      optional: true,
      blankHint: SHIFT_UNTIL_BLANK,
    });
    if (typed === null) return null;
    const untilLocal = `${day}T${typed}:00`;
    if (untilLocal > flow.selected.starts_local) return untilLocal;
  }
}

function visitListNote(visits: readonly AppointmentPayload[], privacy: boolean): string {
  return visits
    .map((visit) => `${visitRange(visit.starts_local, visit.ends_local)} ${displayName(visit.patient_name, privacy)}`)
    .join('; ');
}

export async function runShiftDay(flow: ShiftDayFlow): Promise<ShiftDayOutcome | null> {
  const provider = mainProvider(flow.selected)?.provider_name ?? UNNAMED_PROVIDER;
  let minutes: number;
  let untilLocal: string | null;
  try {
    minutes = await askMinutes(flow);
    untilLocal = await askUntil(flow);
    const visits = shiftTargets(flow.cards, flow.selected, untilLocal);
    const confirmed = await flow.menu.select([SHIFT_OPTION], {
      prompt: shiftConfirmSentence(provider, visits.length, flow.selected.starts_local, minutes),
      note: visitListNote(visits, flow.privacy),
      confirms: true,
    });
    if (confirmed !== SHIFT) return null;
  } catch (error) {
    if (error instanceof MenuCancel) return null;
    throw error;
  }
  const shifted = await flow.wait(flow.shift(minutes, untilLocal));
  return { provider, minutes, moved: shifted.moved.length };
}
