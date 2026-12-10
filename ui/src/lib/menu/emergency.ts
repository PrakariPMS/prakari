import type {
  BookAppointmentRequest,
  BookedAppointmentPayload,
  BookingAppointmentTypePayload,
  BookingProvidersPayload,
  DayBookPayload,
  SlotConflictPayload,
} from '../api/types.ts';
import { ApiError } from '../api/api.ts';
import { clock, meridiem, minutesNowIn, minutesSince, shiftDate, todayIn } from '../time.ts';
import {
  BookingRefused,
  OVERRIDE,
  PICK_ANOTHER,
  PROMPT_REASON,
  REASON_REQUIRED,
  RESERVED_FALLBACK,
  capableChairs,
  chairOptions,
  isLength,
  overrideField,
  placedMessage,
  readLength,
  refusedBooking,
  typeOptions,
} from './booking.ts';
import type { BookedVisit, NamedPerson } from './booking.ts';
import { MenuCancel } from './controller.ts';
import type { SelectOption } from './model.ts';

export const NO_EMERGENCY_TYPE = 'No emergency visit type is set up.';
export const NO_PROVIDER = 'No provider can take this visit.';
export const NO_CHAIR = 'No chair is set up at this office.';
export const NO_FREE_CHAIR =
  'No chair is free right now. Use Book appointment, then Choose date and time, to book the emergency for a time a chair is free.';
export const READ_FAILED = 'The list could not be loaded.';

const PROMPT_TYPE = 'Appointment type';
const PROMPT_PROVIDER = 'Provider';
const PROMPT_CHAIR = 'Chair';
const PICK_PROVIDER_LABEL = 'Pick another provider';
const PICK_CHAIR_LABEL = 'Pick another chair';
const SLOT_MINUTES = 5;
const KEY_LIMIT = 9;
const SECONDS_SUFFIX = ':00';
const MINUTES_PER_DAY = 24 * 60;
const UNAUTHORIZED = 401;
const FREE_STATUSES = ['cancelled', 'no-show'];
const CHAIR_KIND = 'chair';
const OPERATORY_RESOURCE = 'operatory';
const PATIENT_ROLE = 'patient';
const PROVIDER_ROLES: readonly (SlotConflictPayload['role'])[] = ['dentist', 'hygienist'];
const BUSY_SUFFIX = ' · busy';
const BOOKED_VERB = 'Booked emergency visit for';

export type DayBookView = Pick<DayBookPayload, 'operatories' | 'appointments' | 'blockouts'>;

export type EmergencyStart = {
  date: string;
  startsLocal: string;
  minutes: number;
};

export type EmergencyFlow = {
  patientId: string;
  patientName: string;
  officeId: string;
  timeZone: string;
  now: () => Date;
  privacy?: boolean;
  signedInProviderId: string | null;
  ask: (options: readonly SelectOption[], prompt: string, opts?: { initial?: string; confirms?: boolean }) => Promise<string>;
  askText: (prompt: string) => Promise<string>;
  wait: <T>(read: Promise<T>) => Promise<T>;
  loadTypes: () => Promise<readonly BookingAppointmentTypePayload[]>;
  loadProviders: (appointmentTypeId: string, date: string) => Promise<BookingProvidersPayload>;
  loadDayBook: (date: string) => Promise<DayBookView>;
  book: (body: BookAppointmentRequest) => Promise<BookedAppointmentPayload>;
  newKey: () => string;
};

export type FreeChairSearch = DayBookView & {
  date: string;
  startMinutes: number;
  minutes: number;
};

export function emergencyTypesOf(
  types: readonly BookingAppointmentTypePayload[],
): BookingAppointmentTypePayload[] {
  return types.filter((type) => type.is_emergency);
}

export function emergencyStart(timeZone: string, now: Date): EmergencyStart {
  const date = todayIn(timeZone, now);
  const minutes = minutesNowIn(timeZone, now);
  const floored = minutes - (minutes % SLOT_MINUTES);
  const hours = String(Math.floor(floored / 60)).padStart(2, '0');
  const rest = String(floored % 60).padStart(2, '0');
  return { date, startsLocal: `${date}T${hours}:${rest}${SECONDS_SUFFIX}`, minutes: floored };
}

export function preselectedProvider(
  providers: readonly NamedPerson[],
  signedInProviderId: string | null,
): string | null {
  return providers.find((provider) => provider.id === signedInProviderId)?.id ?? null;
}

export function patientVisitSentence(startsLocal: string, today: string = startsLocal.slice(0, 10)): string {
  const startDay = startsLocal.slice(0, 10);
  const minutes = minutesSince(startDay, startsLocal);
  const time = `${clock(minutes)} ${meridiem(minutes)}`;
  if (startDay < today) {
    return `This patient already has a visit that began at ${time} yesterday and is still booked. Open it on yesterday's schedule, or move it, before booking an emergency.`;
  }
  const day = startDay === today ? 'today' : 'tomorrow';
  return `This patient already has a visit at ${time} ${day}. Open that visit on the schedule, or move it, before booking an emergency.`;
}

function spanOverlap(search: { date: string; startMinutes: number; minutes: number }) {
  const from = search.startMinutes;
  const to = from + search.minutes;
  return (starts: string, ends: string): boolean =>
    minutesSince(search.date, starts) < to && from < minutesSince(search.date, ends);
}

export function freeChairs(search: FreeChairSearch): string[] {
  const overlaps = spanOverlap(search);
  const held = new Set<string>();
  for (const visit of search.appointments) {
    if (visit.operatory_id === null || FREE_STATUSES.includes(visit.status)) continue;
    if (overlaps(visit.starts_local, visit.ends_local)) held.add(visit.operatory_id);
  }
  for (const blocked of search.blockouts) {
    if (blocked.resource.kind !== OPERATORY_RESOURCE) continue;
    if (overlaps(blocked.starts_local, blocked.ends_local)) held.add(blocked.resource.id);
  }
  return search.operatories
    .filter((operatory) => operatory.kind === CHAIR_KIND && !held.has(operatory.id))
    .map((operatory) => operatory.id);
}

function patientVisitInSpan(search: FreeChairSearch, patientId: string): string | null {
  const overlaps = spanOverlap(search);
  const starts = search.appointments
    .filter(
      (visit) =>
        visit.patient_id === patientId &&
        !FREE_STATUSES.includes(visit.status) &&
        overlaps(visit.starts_local, visit.ends_local),
    )
    .map((visit) => visit.starts_local)
    .sort();
  return starts[0] ?? null;
}

export async function runEmergencyVisit(flow: EmergencyFlow): Promise<BookedVisit | null> {
  try {
    return await bookEmergency(flow);
  } catch (error) {
    if (error instanceof MenuCancel) return null;
    throw error;
  }
}

async function read<T>(flow: Pick<EmergencyFlow, 'wait'>, load: () => Promise<T>): Promise<T> {
  try {
    return await flow.wait(load());
  } catch (error) {
    if (error instanceof ApiError && error.status !== UNAUTHORIZED) throw new BookingRefused(READ_FAILED);
    throw error;
  }
}

async function bookEmergency(flow: EmergencyFlow): Promise<BookedVisit> {
  const type = await chooseType(flow, emergencyTypesOf(await read(flow, () => flow.loadTypes())));
  const start = emergencyStart(flow.timeZone, flow.now());
  const minutes = isLength(type.default_minutes) ? type.default_minutes : await readLength(flow);
  const span = { date: start.date, startMinutes: start.minutes, minutes };
  const names: Record<string, string> = {};
  let dayBook = await readSpanBook(flow, span);
  const visitStart = patientVisitInSpan({ ...dayBook, ...span }, flow.patientId);
  if (visitStart !== null) throw new BookingRefused(patientVisitSentence(visitStart, start.date));
  const listed = await read(flow, () => flow.loadProviders(type.id, start.date));
  if (listed.providers.length === 0) throw new BookingRefused(NO_PROVIDER);
  for (const person of listed.providers) names[person.id] = person.name;
  let providerId: string | null = null;
  const refusedChairs = new Set<string>();
  for (;;) {
    const chairs = offeredChairs(dayBook, span, refusedChairs, type.operatory_ids);
    const chosenProvider: string = providerId ??(await chooseProvider(flow, listed));
    providerId = chosenProvider;
    const operatoryId = await flow.ask(chairOptions(chairs), PROMPT_CHAIR, { initial: Object.keys(chairs)[0], confirms: true });
    const placed = await sendEmergency(flow, async (override) => {
      const booked = await flow.book({
        idempotency_key: flow.newKey(),
        patient_id: flow.patientId,
        office_id: flow.officeId,
        appointment_type_id: type.id,
        starts_local: start.startsLocal,
        minutes,
        operatory_id: operatoryId,
        provider_id: chosenProvider,
        exam_dentist_id: null,
        ...overrideField(override),
      });
      return {
        appointmentId: booked.appointment_id,
        eventId: booked.event_id,
        date: start.date,
        message: placedMessage(
          BOOKED_VERB,
          flow.patientName,
          booked.warnings,
          { ...names, ...chairNames(dayBook) },
          booked.reliability_warning ?? null,
          flow.privacy === true,
        ),
      };
    });
    if (placed.kind === 'booked') return placed.value;
    if (placed.kind === 'provider') providerId = null;
    if (placed.kind === 'chair') refusedChairs.add(operatoryId);
    dayBook = await readSpanBook(flow, span);
  }
}

async function readSpanBook(
  flow: EmergencyFlow,
  span: { date: string; startMinutes: number; minutes: number },
): Promise<DayBookView> {
  const yesterday = await read(flow, () => flow.loadDayBook(shiftDate(span.date, -1)));
  const today = await read(flow, () => flow.loadDayBook(span.date));
  const crosses = span.startMinutes + span.minutes > MINUTES_PER_DAY;
  const tomorrow = crosses ? await read(flow, () => flow.loadDayBook(shiftDate(span.date, 1))) : null;
  return {
    operatories: today.operatories,
    appointments: [...yesterday.appointments, ...today.appointments, ...(tomorrow?.appointments ?? [])],
    blockouts: [...yesterday.blockouts, ...today.blockouts, ...(tomorrow?.blockouts ?? [])],
  };
}

function offeredChairs(
  book: DayBookView,
  window: { date: string; startMinutes: number; minutes: number },
  refused: ReadonlySet<string>,
  capable: readonly string[],
): Record<string, string> {
  const named = capableChairs(chairNames(book), capable);
  if (Object.keys(named).length === 0) throw new BookingRefused(NO_CHAIR);
  const remaining = Object.keys(named).filter((id) => !refused.has(id));
  if (remaining.length === 0) throw new BookingRefused(NO_FREE_CHAIR);
  const free = new Set(freeChairs({ ...book, ...window }));
  const chosen: Record<string, string> = {};
  for (const id of remaining.filter((chair) => free.has(chair))) chosen[id] = named[id];
  for (const id of remaining.filter((chair) => !free.has(chair))) chosen[id] = `${named[id]}${BUSY_SUFFIX}`;
  return chosen;
}

function chairNames(book: DayBookView): Record<string, string> {
  const named: Record<string, string> = {};
  for (const operatory of book.operatories) {
    if (operatory.kind === CHAIR_KIND) named[operatory.id] = operatory.name;
  }
  return named;
}

type Placed =
  | { kind: 'booked'; value: BookedVisit }
  | { kind: 'provider' }
  | { kind: 'chair' };

function refusesProvider(refusal: SlotConflictPayload): boolean {
  return PROVIDER_ROLES.includes(refusal.role);
}

function retryOptions(refusal: SlotConflictPayload): SelectOption[] {
  const pick: SelectOption = refusesProvider(refusal)
    ? { id: PICK_ANOTHER, label: PICK_PROVIDER_LABEL, key: 'p', glyph: 'user' }
    : { id: PICK_ANOTHER, label: PICK_CHAIR_LABEL, key: 'p', glyph: 'rows' };
  if (!refusal.override_allowed) return [pick];
  return [pick, { id: OVERRIDE, label: 'Override with a reason', key: 'o', glyph: 'user' }];
}

async function askRetry(flow: EmergencyFlow, refusal: SlotConflictPayload): Promise<string | null> {
  const options = retryOptions(refusal);
  let title = refusal.message ?? RESERVED_FALLBACK;
  for (;;) {
    const choice = await flow.ask(options, title);
    if (choice !== OVERRIDE) return null;
    const reason = (await flow.askText(PROMPT_REASON)).trim();
    if (reason !== '') return reason;
    title = REASON_REQUIRED;
  }
}

async function sendEmergency(
  flow: EmergencyFlow,
  send: (override: string | null) => Promise<BookedVisit>,
): Promise<Placed> {
  try {
    return { kind: 'booked', value: await send(null) };
  } catch (error) {
    const refusal = refusedBooking(error);
    if (refusal === null) throw error;
    if (refusal.role === PATIENT_ROLE) throw new BookingRefused(refusal.message ?? RESERVED_FALLBACK);
    const reason = await askRetry(flow, refusal);
    if (reason === null) return { kind: refusesProvider(refusal) ? 'provider' : 'chair' };
    return { kind: 'booked', value: await send(reason) };
  }
}

async function chooseType(
  flow: EmergencyFlow,
  types: readonly BookingAppointmentTypePayload[],
): Promise<BookingAppointmentTypePayload> {
  const [only, ...others] = types;
  if (only === undefined) throw new BookingRefused(NO_EMERGENCY_TYPE);
  if (others.length === 0) return only;
  const typeId = await flow.ask(typeOptions(types), PROMPT_TYPE);
  const chosen = types.find((type) => type.id === typeId);
  if (chosen === undefined) throw new Error('unknown appointment type');
  return chosen;
}

async function chooseProvider(flow: EmergencyFlow, listed: BookingProvidersPayload): Promise<string> {
  const options: SelectOption[] = listed.providers.map((person, index) => {
    const option: SelectOption = { id: person.id, label: person.name, glyph: 'user' };
    if (index < KEY_LIMIT) option.key = String(index + 1);
    return option;
  });
  const initial = preselectedProvider(listed.providers, flow.signedInProviderId);
  return flow.ask(options, PROMPT_PROVIDER, { initial: initial ?? undefined });
}
