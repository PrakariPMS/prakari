import { shiftDate, shortDate, visitTimes } from '../time.ts';
import { dueDay } from '../chart/labCase.ts';
import { resourceKindLabel } from '../labels.ts';
import type {
  BookAppointmentRequest,
  BookedAppointmentPayload,
  BookingAppointmentTypePayload,
  BookingHistoryPayload,
  BookingOpeningsPayload,
  BookingProvidersPayload,
  PatientReliabilityPayload,
  PredeterminationRequiredPayload,
  RebookAppointmentRequest,
  ReliabilityWarningPayload,
  RescheduleAppointmentRequest,
  SlotConflictPayload,
  ZoneWarningPayload,
} from '../api/types.ts';
import { ApiError } from '../api/api.ts';
import { reliabilityPillText, reliabilityWarningSuffix } from '../reliability.ts';
import { MenuCancel } from './controller.ts';
import type { SelectOption } from './model.ts';

export const OPENING_SPAN_DAYS = 14;
export const RECALL_FROM = 'recall';
const NO_LONGER_OFFERED = 'That appointment type is no longer offered.';

const PREFERRED = 'preferred';
const FIRST_AVAILABLE = 'first_available';
const OTHER_LENGTH = 'other';
const LATER = 'later';
const CHOOSE = 'choose';
const EXAM = 'exam';
const NO_EXAM = 'no-exam';
const SLOT_PREFIX = 'slot:';
export const PICK_ANOTHER = 'pick-another';
export const OVERRIDE = 'override';
const RESERVED_CODE = 'resource_already_reserved';
const OTHER_OFFICE_CODE = 'provider_booked_at_other_office';
const PREDETERMINATION_REQUIRED_CODE = 'predetermination_required';
const CONFIRM_PREDETERMINATION_OVERRIDE = 'confirm-predetermination-override';
const MIN_PREDETERMINATION_OVERRIDE_LEN = 10;
export const PROMPT_PREDETERMINATION_OVERRIDE = 'Override reason (at least 10 characters)';
export const PREDETERMINATION_REASON_TOO_SHORT = 'Enter at least 10 characters for the override reason.';
export const RESERVED_FALLBACK = 'That provider or chair is already booked.';

const PROMPT_TYPE = 'Appointment type';
const PROMPT_PLAN_PICK = 'Phase or item to book';
const PROMPT_PROVIDER = 'Provider';
const PROMPT_EXAM = 'Dentist exam';
const PROMPT_EXAM_DENTIST = 'Exam dentist';
const PROMPT_LENGTH = 'Length';
const PROMPT_PLAN_ITEMS = 'Plan items for this visit';
const PROMPT_OPENING = 'Opening';
const PROMPT_DATE = 'Date';
const PROMPT_TIME = 'Time';
const PROMPT_CHAIR = 'Chair';
export const PROMPT_CONFIRM_BOOK = 'Book';
export const PROMPT_CONFIRM_RESCHEDULE = 'Reschedule';
const CONFIRM_EARLY_SEAT = 'confirm';
export const RESUBMIT_PREDETERMINATION = 'resubmit-predetermination';
export const BOOK_ANYWAY = 'book-anyway';
export const EXPIRED_PREDETERMINATION_OPTIONS: readonly SelectOption[] = [
  { id: RESUBMIT_PREDETERMINATION, label: 'Resubmit predetermination', key: 'r', glyph: 'check' },
  { id: BOOK_ANYWAY, label: 'Book anyway', key: 'b', glyph: 'calendar' },
];
export const PROMPT_REASON = 'Reason for double booking';
export const REASON_REQUIRED = 'A reason is required';
export const NO_ACCEPTED_PLAN_ITEMS = 'No accepted plan items to schedule.';
const SECONDS_SUFFIX = ':00';
const CHAIR_KEY_LIMIT = 9;
const PLAN_OPTION_KEYS = 9;
const PLAN_PHASE_PREFIX = 'phase:';
const PLAN_ALL = 'all';
const PLAN_NONE = 'none';
const PLAN_ITEM_LETTERS = 'bcdefghijklmopqrstuvwxyz';
const NO_EXAM_DENTIST = 'No dentist is available for the exam. Book without the exam or pick another type.';
const NO_COMPLETED_VISIT = 'No completed visit';
const NO_HYGIENIST = 'No hygienist on record';
const NO_RADIOGRAPHS = 'No radiographs';
const NOTE_SEPARATOR = ' · ';
const RESERVED_SLOT_DESCRIPTION = 'Reserved slot';

export class BookingRefused extends Error {
  constructor(message: string) {
    super(message);
    this.name = 'BookingRefused';
  }
}

export type NamedPerson = {
  id: string;
  name: string;
  out_of_network_plan?: string | null;
};

export function outOfNetworkText(plan: string | null | undefined): string | undefined {
  return plan != null && plan !== '' ? `Out of network for ${plan}` : undefined;
}

export type ProviderStep =
  | { kind: 'skip'; providerId: string }
  | { kind: 'choose'; options: SelectOption[] };

export type OpeningWindow = {
  from: string;
  through: string;
};

export type OpeningSearch = {
  appointmentTypeId: string;
  patientId: string;
  minutes: number;
  from: string;
  through: string;
  provider: string;
  examDentist: string;
  appointmentId?: string;
};

export type BookedVisit = {
  appointmentId: string;
  eventId: string;
  date: string;
  message: string;
};

export type VisitSource = {
  appointmentId: string;
  patientId: string;
  patientName: string;
  appointmentTypeId: string | null;
  startsLocal: string;
  endsLocal: string;
  segments: readonly { role: string; providerId: string }[];
};

export type VisitPlacement = {
  appointmentId: string;
  patientId: string;
  patientName: string;
  appointmentTypeId: string;
  minutes: number;
  providerId: string;
  examDentist: string;
};

export type RescheduledVisit = {
  appointmentId: string;
  eventId: string;
  date: string;
  message: string;
  providerId: string;
};

export type RescheduleFlow = {
  officeId: string;
  date: string;
  visit: VisitPlacement;
  labDueOn?: string | null;
  privacy?: boolean;
  chairs: Readonly<Record<string, string>>;
  wait: <T>(read: Promise<T>) => Promise<T>;
  ask: (options: readonly SelectOption[], prompt: string, confirms?: boolean) => Promise<string>;
  askText: (prompt: string) => Promise<string>;
  askDate: (prompt: string) => Promise<string>;
  askTime: (prompt: string) => Promise<string>;
  loadProviders: (appointmentTypeId: string) => Promise<BookingProvidersPayload>;
  loadOpenings: (search: OpeningSearch) => Promise<BookingOpeningsPayload>;
  reschedule: (body: RescheduleAppointmentRequest) => Promise<BookedAppointmentPayload>;
  newKey: () => string;
};

export type RebookVisit = {
  appointmentId: string;
  patientId: string;
  patientName: string;
  appointmentTypeId: string;
  minutes: number;
};

export type RebookSource = {
  appointment_id: string;
  patient_id: string;
  patient_name: string;
  appointment_type_id: string | null;
  starts_local: string;
  ends_local: string;
};

export type RebookFlow = {
  visit: RebookVisit;
  officeId: string;
  date: string;
  privacy?: boolean;
  chairs: Readonly<Record<string, string>>;
  wait: <T>(read: Promise<T>) => Promise<T>;
  ask: (options: readonly SelectOption[], prompt: string, confirms?: boolean) => Promise<string>;
  askText: (prompt: string) => Promise<string>;
  askDate: (prompt: string) => Promise<string>;
  askTime: (prompt: string) => Promise<string>;
  loadTypes: () => Promise<readonly BookingAppointmentTypePayload[]>;
  loadProviders: (appointmentTypeId: string) => Promise<BookingProvidersPayload>;
  loadOpenings: (search: OpeningSearch) => Promise<BookingOpeningsPayload>;
  rebook: (body: RebookAppointmentRequest) => Promise<BookedAppointmentPayload>;
  newKey: () => string;
};

export type PlanBookItem = {
  plan_item_id: string;
  code: string;
  label: string;
  phase: number;
  target: string | null;
  appointment_type_id: string | null;
  sent_lab_due_on?: string | null;
  expired_predetermination_on?: string | null;
};

export type PlanBookFlow = Omit<BookFlow, 'loadOpenPlanItems'> & {
  loadPlanItems: () => Promise<readonly PlanBookItem[]>;
};

export type BookFlow = {
  patientId: string;
  patientName: string;
  officeId: string;
  date: string;
  chairs: Readonly<Record<string, string>>;
  wait: <T>(read: Promise<T>) => Promise<T>;
  ask: (
    options: readonly SelectOption[],
    prompt: string,
    confirms?: boolean,
    note?: string,
  ) => Promise<string>;
  askText: (prompt: string, note?: string) => Promise<string>;
  askDate: (prompt: string) => Promise<string>;
  askTime: (prompt: string) => Promise<string>;
  loadTypes: () => Promise<readonly BookingAppointmentTypePayload[]>;
  loadHistory?: () => Promise<BookingHistoryPayload | null>;
  loadReliability?: () => Promise<PatientReliabilityPayload | null>;
  privacy?: boolean;
  loadProviders: (appointmentTypeId: string) => Promise<BookingProvidersPayload>;
  loadOpenings: (search: OpeningSearch) => Promise<BookingOpeningsPayload>;
  loadOpenPlanItems?: () => Promise<
    readonly {
      id: string;
      label: string;
      sentLabDueOn?: string | null;
      expiredPredeterminationOn?: string | null;
    }[]
  >;
  onResubmitPredetermination?: () => void;
  recall?: boolean;
  book: (body: BookAppointmentRequest) => Promise<BookedAppointmentPayload>;
  newKey: () => string;
};

export type RecallBookFlow = BookFlow & { appointmentTypeId: string };

export function historyNote(history: BookingHistoryPayload): string {
  const visit =
    history.last_visit_on === null
      ? NO_COMPLETED_VISIT
      : `Last visit ${shortDate(history.last_visit_on)}`;
  const hygienist =
    history.last_hygienist === null ? NO_HYGIENIST : `Hygienist ${history.last_hygienist}`;
  const radiographs =
    history.last_radiograph_on === null
      ? NO_RADIOGRAPHS
      : `Radiographs ${shortDate(history.last_radiograph_on)}`;
  return [visit, hygienist, radiographs].join(NOTE_SEPARATOR);
}

export function providerStep(input: {
  providers: readonly NamedPerson[];
  defaultProviderId: string | null;
}): ProviderStep {
  if (input.providers.length === 1) {
    const only = input.providers[0];
    if (only !== undefined) return { kind: 'skip', providerId: only.id };
  }
  return { kind: 'choose', options: personOptions(input.providers, input.defaultProviderId) };
}

export function examApplies(examMinutes: number | null): boolean {
  return examMinutes !== null && examMinutes > 0;
}

export function examOptions(): SelectOption[] {
  return [
    { id: EXAM, label: 'Dentist exam', key: 'e', glyph: 'user' },
    { id: NO_EXAM, label: 'No dentist exam', key: 'n', glyph: 'user' },
  ];
}

export function lengthOptions(defaultMinutes: number | null): SelectOption[] | null {
  if (!isLength(defaultMinutes)) return null;
  return [
    { id: String(defaultMinutes), label: String(defaultMinutes) + ' minutes' },
    { id: OTHER_LENGTH, label: 'Other length…', key: 'o' },
  ];
}

export function parseLength(text: string): number | null {
  const trimmed = text.trim();
  if (!/^[1-9]\d*$/.test(trimmed)) return null;
  const minutes = Number(trimmed);
  if (!isLength(minutes)) return null;
  return minutes;
}

export function openingWindow(from: string): OpeningWindow {
  return { from, through: shiftDate(from, OPENING_SPAN_DAYS) };
}

export function nextOpeningWindow(through: string): OpeningWindow {
  return openingWindow(shiftDate(through, 1));
}

export function bookableItemLabel(item: {
  code: string;
  label: string;
  target: string | null;
}): string {
  const target =
    item.target !== null && /^\d+$/.test(item.target) ? `#${item.target}` : (item.target ?? '');
  const name = [item.code, item.label].filter((part) => part !== '').join(' ');
  return [target, name].filter((part) => part !== '').join(' · ');
}

export function planItemOptions(items: readonly { id: string; label: string }[]): SelectOption[] {
  const rows = items.map((item, index) => {
    const option: SelectOption = { id: item.id, label: item.label, glyph: 'rows' };
    const letter = PLAN_ITEM_LETTERS.charAt(index);
    if (letter !== '') option.key = letter;
    return option;
  });
  rows.push({ id: PLAN_ALL, label: 'All', key: 'a', glyph: 'check' });
  rows.push({ id: PLAN_NONE, label: 'None', key: 'n', glyph: 'rows' });
  return rows;
}

function chosenPlanItems(items: readonly { id: string }[], choice: string): string[] {
  if (choice === PLAN_ALL) return items.map((item) => item.id);
  if (choice === PLAN_NONE) return [];
  return [choice];
}

function planItemField(ids: string[] | null): { plan_item_ids?: string[] } {
  return ids === null ? {} : { plan_item_ids: ids };
}

export function latestLabDueOn(dates: readonly (string | null | undefined)[]): string | null {
  let latest: string | null = null;
  for (const date of dates) {
    if (date != null && date !== '' && (latest === null || date > latest)) {
      latest = date;
    }
  }
  return latest;
}

export function earliestExpiredPredeterminationOn(
  dates: readonly (string | null | undefined)[],
): string | null {
  let earliest: string | null = null;
  for (const date of dates) {
    if (date != null && date !== '' && (earliest === null || date < earliest)) {
      earliest = date;
    }
  }
  return earliest;
}

export function expiredPredeterminationPrompt(expiredOn: string): string {
  return `Predetermination expired ${shortDate(expiredOn)}`;
}

async function confirmExpiredPredeterminationIfNeeded(
  flow: Pick<OverrideAsker, 'ask'>,
  input: {
    expiredOn: string | null;
    onResubmit?: () => void;
  },
): Promise<void> {
  if (input.expiredOn === null || input.expiredOn === '') return;
  const choice = await flow.ask(
    EXPIRED_PREDETERMINATION_OPTIONS,
    expiredPredeterminationPrompt(input.expiredOn),
    true,
  );
  if (choice === RESUBMIT_PREDETERMINATION) {
    input.onResubmit?.();
    throw new MenuCancel();
  }
  if (choice !== BOOK_ANYWAY) throw new MenuCancel();
}

export function earlySeatConfirmSentence(
  verb: 'Book' | 'Reschedule',
  patientName: string,
  slot: string,
  dueText: string,
): string {
  const preposition = verb === 'Reschedule' ? 'to' : 'at';
  return `${verb} ${patientName} ${preposition} ${slot}? Before lab due ${dueText}.`;
}

async function confirmEarlySeatIfNeeded(
  flow: Pick<OverrideAsker, 'ask'>,
  input: {
    prompt: string;
    verb: 'Book' | 'Reschedule';
    patientName: string;
    place: Place;
    names: Readonly<Record<string, string>>;
    labDueOn: string | null;
    today: string;
  },
): Promise<void> {
  if (input.labDueOn === null || input.labDueOn === '') return;
  const slotDate = input.place.startsLocal.slice(0, 10);
  if (slotDate >= input.labDueOn) return;
  const slot = slotLabel(
    {
      starts_local: input.place.startsLocal,
      provider_id: input.place.providerId,
      operatory_id: input.place.operatoryId,
    },
    input.names,
  );
  const dueText = dueDay(input.labDueOn, input.today);
  const sentence = earlySeatConfirmSentence(input.verb, input.patientName, slot, dueText);
  const options: SelectOption[] = [{ id: CONFIRM_EARLY_SEAT, label: sentence, key: 'y', glyph: 'check' }];
  await flow.ask(options, input.prompt, true);
}

async function attachPlanItems(
  flow: BookFlow,
  note?: string,
): Promise<{ ids: string[]; labDueOn: string | null; expiredPredeterminationOn: string | null } | null> {
  if (flow.loadOpenPlanItems === undefined) return null;
  let items: readonly {
    id: string;
    label: string;
    sentLabDueOn?: string | null;
    expiredPredeterminationOn?: string | null;
  }[];
  try {
    items = await flow.wait(flow.loadOpenPlanItems());
  } catch (error) {
    if (error instanceof MenuCancel) throw error;
    return null;
  }
  if (items.length === 0) return null;
  const choice = await flow.ask(planItemOptions(items), PROMPT_PLAN_ITEMS, false, note);
  const ids = chosenPlanItems(items, choice);
  const chosen = items.filter((item) => ids.includes(item.id));
  const labDueOn = latestLabDueOn(chosen.map((item) => item.sentLabDueOn));
  const expiredPredeterminationOn = earliestExpiredPredeterminationOn(
    chosen.map((item) => item.expiredPredeterminationOn),
  );
  return { ids, labDueOn, expiredPredeterminationOn };
}

async function readHistoryNote(
  flow: Pick<BookFlow, 'loadHistory' | 'loadReliability' | 'privacy'>,
): Promise<string | undefined> {
  if (flow.loadHistory === undefined && flow.loadReliability === undefined) return undefined;
  const parts: string[] = [];
  const [history, reliability] = await Promise.all([
    flow.loadHistory === undefined
      ? Promise.resolve(null)
      : flow.loadHistory().catch((error: unknown) => {
          if (error instanceof MenuCancel) throw error;
          return null;
        }),
    flow.loadReliability === undefined
      ? Promise.resolve(null)
      : flow.loadReliability().catch((error: unknown) => {
          if (error instanceof MenuCancel) throw error;
          return null;
        }),
  ]);
  if (history !== null) parts.push(historyNote(history));
  const pill = reliabilityPillText(reliability, flow.privacy === true);
  if (pill !== null) parts.push(pill);
  return parts.length === 0 ? undefined : parts.join(NOTE_SEPARATOR);
}

export function typeOptions(types: readonly { id: string; name: string }[]): SelectOption[] {
  const used = new Set<string>();
  return types.map((type) => {
    const letter = type.name.charAt(0).toLowerCase();
    const key = /^[a-z]$/.test(letter) && !used.has(letter) ? letter : undefined;
    if (key !== undefined) used.add(key);
    const option: SelectOption = { id: type.id, label: type.name, glyph: 'calendar' };
    if (key !== undefined) option.key = key;
    return option;
  });
}

export function openingLength(key: string): number | null {
  if (key === '3') return 30;
  if (key === '6') return 60;
  if (key === '9') return 90;
  return null;
}

export function visitPlacement(visit: VisitSource, timeZone: string): VisitPlacement | null {
  if (visit.appointmentTypeId === null || visit.appointmentTypeId === '') return null;
  const minutes = visitMinutes(visit.startsLocal, visit.endsLocal, timeZone);
  if (minutes === null) return null;
  const hygienist = visit.segments.find((segment) => segment.role === 'hygienist');
  const dentist = visit.segments.find((segment) => segment.role === 'dentist');
  if (hygienist !== undefined) {
    const exam =
      dentist !== undefined && dentist.providerId !== hygienist.providerId
        ? dentist.providerId
        : 'none';
    return {
      appointmentId: visit.appointmentId,
      patientId: visit.patientId,
      patientName: visit.patientName,
      appointmentTypeId: visit.appointmentTypeId,
      minutes,
      providerId: hygienist.providerId,
      examDentist: exam,
    };
  }
  if (dentist === undefined) return null;
  return {
    appointmentId: visit.appointmentId,
    patientId: visit.patientId,
    patientName: visit.patientName,
    appointmentTypeId: visit.appointmentTypeId,
    minutes,
    providerId: dentist.providerId,
    examDentist: 'none',
  };
}

export function rebookPlacement(source: RebookSource, timeZone: string): RebookVisit | null {
  if (source.appointment_type_id === null || source.appointment_type_id === '') return null;
  const minutes = visitMinutes(source.starts_local, source.ends_local, timeZone);
  if (minutes === null) return null;
  return {
    appointmentId: source.appointment_id,
    patientId: source.patient_id,
    patientName: source.patient_name,
    appointmentTypeId: source.appointment_type_id,
    minutes,
  };
}

export function openingOptions(input: {
  slots: readonly {
    starts_local: string;
    provider_id: string;
    operatory_id: string;
    exam_dentist_id?: string | null;
    in_matching_zone: boolean;
  }[];
  names: Readonly<Record<string, string>>;
  offerFirstAvailable: boolean;
  preferredName?: string | null;
  outOfNetworkByProvider?: Readonly<Record<string, string>>;
}): SelectOption[] {
  const rows: SelectOption[] = input.slots.map((slot, index) => {
    const option: SelectOption = {
      id: SLOT_PREFIX + String(index),
      label: slotLabel(slot, input.names),
      glyph: 'calendar',
    };
    const parts: string[] = [];
    if (slot.in_matching_zone) parts.push(RESERVED_SLOT_DESCRIPTION);
    const outPlan =
      input.outOfNetworkByProvider?.[slot.provider_id] ??
      (slot.exam_dentist_id != null ? input.outOfNetworkByProvider?.[slot.exam_dentist_id] : undefined);
    const outText = outOfNetworkText(outPlan);
    if (outText !== undefined) parts.push(outText);
    if (parts.length > 0) option.description = parts.join(NOTE_SEPARATOR);
    return option;
  });
  const preferred = input.preferredName?.trim() ?? '';
  if (preferred !== '') rows.push(preferredOption(preferred));
  rows.push(laterOption());
  if (input.offerFirstAvailable) rows.push(firstAvailableOption());
  rows.push(chooseOption());
  return rows;
}

export function bookedMessage(
  patientName: string,
  warnings: readonly ZoneWarningPayload[],
  names: Readonly<Record<string, string>>,
  reliabilityWarning: ReliabilityWarningPayload | null = null,
  privacy = false,
): string {
  return placedMessage('Booked', patientName, warnings, names, reliabilityWarning, privacy);
}

export function rebookedMessage(
  patientName: string,
  warnings: readonly ZoneWarningPayload[],
  names: Readonly<Record<string, string>>,
  reliabilityWarning: ReliabilityWarningPayload | null = null,
  privacy = false,
): string {
  return placedMessage('Rebooked', patientName, warnings, names, reliabilityWarning, privacy);
}

export function rescheduledMessage(
  patientName: string,
  warnings: readonly ZoneWarningPayload[],
  names: Readonly<Record<string, string>>,
  reliabilityWarning: ReliabilityWarningPayload | null = null,
  privacy = false,
): string {
  return placedMessage('Rescheduled', patientName, warnings, names, reliabilityWarning, privacy);
}

export function slotChoice(id: string): number | null {
  if (!id.startsWith(SLOT_PREFIX)) return null;
  const rest = id.slice(SLOT_PREFIX.length);
  if (!/^\d+$/.test(rest)) return null;
  return Number(rest);
}

export async function runBookAppointment(flow: BookFlow): Promise<BookedVisit | null> {
  try {
    return await bookVisit(flow);
  } catch (error) {
    if (error instanceof MenuCancel) return null;
    throw error;
  }
}

export async function runBookNextRecall(flow: RecallBookFlow): Promise<BookedVisit | null> {
  try {
    return await bookNextRecall(flow);
  } catch (error) {
    if (error instanceof MenuCancel) return null;
    throw error;
  }
}

export async function runBookFromPlan(flow: PlanBookFlow): Promise<BookedVisit | null> {
  try {
    return await bookFromPlan(flow);
  } catch (error) {
    if (error instanceof MenuCancel) return null;
    throw error;
  }
}

export async function runRebook(flow: RebookFlow): Promise<BookedVisit | null> {
  try {
    return await rebookVisit(flow);
  } catch (error) {
    if (error instanceof MenuCancel) return null;
    throw error;
  }
}

export async function runReschedule(flow: RescheduleFlow): Promise<RescheduledVisit | null> {
  try {
    return await moveVisit(flow);
  } catch (error) {
    if (error instanceof MenuCancel) return null;
    throw error;
  }
}

function preferredOption(name: string, outOfNetworkPlan?: string | null): SelectOption {
  const option: SelectOption = { id: PREFERRED, label: 'Preferred: ' + name, key: 'p', glyph: 'user' };
  const description = outOfNetworkText(outOfNetworkPlan);
  if (description !== undefined) option.description = description;
  return option;
}

function firstAvailableOption(): SelectOption {
  return { id: FIRST_AVAILABLE, label: 'First available', key: 'f', glyph: 'search' };
}

function chooseOption(): SelectOption {
  return { id: CHOOSE, label: 'Choose date and time…', key: 'c', glyph: 'clock' };
}

function laterOption(): SelectOption {
  return { id: LATER, label: 'Later', key: 'l', glyph: 'arrow-right' };
}

export function placedMessage(
  verb: string,
  patientName: string,
  warnings: readonly ZoneWarningPayload[],
  names: Readonly<Record<string, string>>,
  reliabilityWarning: ReliabilityWarningPayload | null = null,
  privacy = false,
): string {
  const who = patientName.trim();
  const lead = who === '' ? verb + '.' : verb + ' ' + who + '.';
  const suffix = reliabilityWarningSuffix(reliabilityWarning, privacy);
  if (warnings.length === 0) return lead + suffix;
  const parts = warnings.map((warning) => {
    const name = names[warning.resource_id] ?? warning.resource_id;
    return resourceKindLabel(warning.resource_kind) + ' ' + name;
  });
  return lead + ' Outside preference zone: ' + parts.join(', ') + '.' + suffix;
}

function personOptions(people: readonly NamedPerson[], defaultId: string | null): SelectOption[] {
  const options: SelectOption[] = [];
  const preferred = people.find((person) => person.id === defaultId);
  if (preferred !== undefined) options.push(preferredOption(preferred.name, preferred.out_of_network_plan));
  options.push(firstAvailableOption());
  for (const person of people) {
    const option: SelectOption = { id: person.id, label: person.name, glyph: 'user' };
    const description = outOfNetworkText(person.out_of_network_plan);
    if (description !== undefined) option.description = description;
    options.push(option);
  }
  return options;
}

function visitMinutes(startsLocal: string, endsLocal: string, timeZone: string): number | null {
  const minutes = visitTimes(startsLocal, endsLocal, timeZone).minutes;
  if (!Number.isInteger(minutes) || minutes <= 0) return null;
  return minutes;
}

function preferredSearchName(
  providers: readonly NamedPerson[],
  defaultId: string | null,
  active: string,
): string | null {
  if (defaultId === null || active === PREFERRED || active === defaultId) return null;
  const person = providers.find((provider) => provider.id === defaultId);
  return person === undefined ? null : person.name;
}

async function moveVisit(flow: RescheduleFlow): Promise<RescheduledVisit> {
  const visit = flow.visit;
  const listed = await flow.wait(flow.loadProviders(visit.appointmentTypeId));
  const names = nameIndex(listed, flow.chairs);
  let window = openingWindow(flow.date);
  let providerChoice = visit.providerId;
  for (;;) {
    const openings = await flow.wait(flow.loadOpenings({
      appointmentTypeId: visit.appointmentTypeId,
      patientId: visit.patientId,
      minutes: visit.minutes,
      from: window.from,
      through: window.through,
      provider: providerChoice,
      examDentist: visit.examDentist,
      appointmentId: visit.appointmentId,
    }));
    const choice = await flow.ask(
      openingOptions({
        slots: openings.slots,
        names,
        offerFirstAvailable: providerChoice !== FIRST_AVAILABLE,
        preferredName: preferredSearchName(
          listed.providers,
          listed.default_provider_id,
          providerChoice,
        ),
      }),
      PROMPT_OPENING,
      true,
    );
    if (choice === LATER) {
      window = nextOpeningWindow(window.through);
      continue;
    }
    if (choice === FIRST_AVAILABLE) {
      providerChoice = FIRST_AVAILABLE;
      continue;
    }
    if (choice === PREFERRED) {
      providerChoice = PREFERRED;
      continue;
    }
    const submit = async (place: Place, override: string | null): Promise<RescheduledVisit> => {
      const moved = await flow.reschedule({
        idempotency_key: flow.newKey(),
        starts_local: place.startsLocal,
        minutes: visit.minutes,
        operatory_id: place.operatoryId,
        provider_id: place.providerId,
        exam_dentist_id: place.examDentistId,
        ...overrideField(override),
      });
      return {
        appointmentId: visit.appointmentId,
        eventId: moved.event_id,
        date: place.startsLocal.slice(0, 10),
        message: rescheduledMessage(
          visit.patientName,
          moved.warnings,
          names,
          moved.reliability_warning ?? null,
          flow.privacy === true,
        ),
        providerId: place.providerId,
      };
    };
    const checkEarly = async (place: Place): Promise<void> => {
      await confirmEarlySeatIfNeeded(flow, {
        prompt: PROMPT_CONFIRM_RESCHEDULE,
        verb: 'Reschedule',
        patientName: visit.patientName,
        place,
        names,
        labDueOn: flow.labDueOn ?? null,
        today: flow.date,
      });
    };
    if (choice === CHOOSE) {
      const examDentistId = visit.examDentist === 'none' ? null : visit.examDentist;
      return typedPlacement(
        flow,
        (chosen, overrides) => submit({ ...chosen, providerId: visit.providerId, examDentistId }, overrides.doubleBooking),
        (chosen) => checkEarly({ ...chosen, providerId: visit.providerId, examDentistId }),
      );
    }
    const place = openingPlace(openings.slots, choice);
    await checkEarly(place);
    const sent = await sendOrOverride(flow, (overrides) => submit(place, overrides.doubleBooking));
    if (sent !== null) return sent.value;
  }
}

export function isLength(minutes: number | null): minutes is number {
  return minutes !== null && Number.isInteger(minutes) && minutes > 0 && minutes % 5 === 0;
}

function slotLabel(
  slot: { starts_local: string; provider_id: string; operatory_id: string },
  names: Readonly<Record<string, string>>,
): string {
  const date = slot.starts_local.slice(0, 10);
  const time = slot.starts_local.slice(11, 16);
  const provider = names[slot.provider_id] ?? slot.provider_id;
  const chair = names[slot.operatory_id] ?? slot.operatory_id;
  return date + ' ' + time + ' · ' + provider + ' · ' + chair;
}

async function chooseType(
  flow: Pick<BookFlow, 'ask'>,
  types: readonly BookingAppointmentTypePayload[],
  note?: string,
): Promise<BookingAppointmentTypePayload> {
  const typeId = await flow.ask(typeOptions(types), PROMPT_TYPE, false, note);
  const type = types.find((item) => item.id === typeId);
  if (type === undefined) throw new Error('unknown appointment type');
  return type;
}

function planItemCount(count: number): string {
  return `${count} ${count === 1 ? 'item' : 'items'}`;
}

function planPhaseGroups(items: readonly PlanBookItem[]): Array<{ phase: number; items: PlanBookItem[] }> {
  const byPhase = new Map<number, PlanBookItem[]>();
  for (const item of items) {
    const group = byPhase.get(item.phase);
    if (group === undefined) byPhase.set(item.phase, [item]);
    else group.push(item);
  }
  return [...byPhase.entries()]
    .sort(([left], [right]) => left - right)
    .map(([phase, group]) => ({ phase, items: group }));
}

function planBookOptions(items: readonly PlanBookItem[]): SelectOption[] {
  const rows: SelectOption[] = planPhaseGroups(items).map((group) => ({
    id: `${PLAN_PHASE_PREFIX}${group.phase}`,
    label: `Phase ${group.phase} · ${planItemCount(group.items.length)}`,
    glyph: 'rows',
  }));
  items.forEach((item, index) => {
    const option: SelectOption = {
      id: item.plan_item_id,
      label: bookableItemLabel(item),
      glyph: 'rows',
    };
    if (index < PLAN_OPTION_KEYS) option.key = String(index + 1);
    rows.push(option);
  });
  return rows;
}

function resolvePlanPick(items: readonly PlanBookItem[], choice: string): PlanBookItem[] {
  if (choice.startsWith(PLAN_PHASE_PREFIX)) {
    const phase = Number(choice.slice(PLAN_PHASE_PREFIX.length));
    return items.filter((item) => item.phase === phase);
  }
  const found = items.find((item) => item.plan_item_id === choice);
  return found === undefined ? [] : [found];
}

function matchedAppointmentType(
  items: readonly Pick<PlanBookItem, 'appointment_type_id'>[],
  types: readonly BookingAppointmentTypePayload[],
): BookingAppointmentTypePayload | null {
  if (items.length === 0) return null;
  let matchedId: string | null = null;
  for (const item of items) {
    if (item.appointment_type_id === null) return null;
    if (matchedId === null) matchedId = item.appointment_type_id;
    else if (matchedId !== item.appointment_type_id) return null;
  }
  if (matchedId === null) return null;
  return types.find((candidate) => candidate.id === matchedId) ?? null;
}

async function bookVisit(flow: BookFlow): Promise<BookedVisit> {
  const [types, note] = await flow.wait(Promise.all([flow.loadTypes(), readHistoryNote(flow)]));
  const type = await chooseType(flow, types, note);
  const listed = await flow.wait(flow.loadProviders(type.id));
  const provider = await chooseProvider(flow, listed);
  const examDentist = await chooseExam(flow, type.exam_minutes, listed);
  const minutes = await chooseLength(flow, type.default_minutes);
  const attached = await attachPlanItems(flow, note);
  return finishBooking(
    flow,
    type,
    listed,
    provider,
    examDentist,
    minutes,
    attached?.ids ?? null,
    attached?.labDueOn ?? null,
    attached?.expiredPredeterminationOn ?? null,
  );
}

async function bookNextRecall(flow: RecallBookFlow): Promise<BookedVisit> {
  const types = await flow.wait(flow.loadTypes());
  const type = types.find((item) => item.id === flow.appointmentTypeId);
  if (type === undefined) throw new BookingRefused(NO_LONGER_OFFERED);
  const listed = await flow.wait(flow.loadProviders(type.id));
  const provider = await chooseProvider(flow, listed);
  const examDentist = await chooseExam(flow, type.exam_minutes, listed);
  const minutes = await chooseLength(flow, type.default_minutes);
  return finishBooking({ ...flow, recall: true }, type, listed, provider, examDentist, minutes, null, null, null);
}

async function bookFromPlan(flow: PlanBookFlow): Promise<BookedVisit> {
  const [items, types, note] = await flow.wait(
    Promise.all([flow.loadPlanItems(), flow.loadTypes(), readHistoryNote(flow)]),
  );
  if (items.length === 0) throw new BookingRefused(NO_ACCEPTED_PLAN_ITEMS);
  const choice = await flow.ask(planBookOptions(items), PROMPT_PLAN_PICK, false, note);
  const picked = resolvePlanPick(items, choice);
  if (picked.length === 0) throw new MenuCancel();
  const type = matchedAppointmentType(picked, types) ?? (await chooseType(flow, types, note));
  const listed = await flow.wait(flow.loadProviders(type.id));
  const provider = await chooseProvider(flow, listed);
  const examDentist = await chooseExam(flow, type.exam_minutes, listed);
  const minutes = await chooseLength(flow, type.default_minutes);
  const planItemIds = picked.map((item) => item.plan_item_id);
  const labDueOn = latestLabDueOn(picked.map((item) => item.sent_lab_due_on));
  const expiredPredeterminationOn = earliestExpiredPredeterminationOn(
    picked.map((item) => item.expired_predetermination_on),
  );
  return finishBooking(
    flow,
    type,
    listed,
    provider,
    examDentist,
    minutes,
    planItemIds,
    labDueOn,
    expiredPredeterminationOn,
  );
}

async function finishBooking(
  flow: Omit<BookFlow, 'loadOpenPlanItems'>,
  type: BookingAppointmentTypePayload,
  listed: BookingProvidersPayload,
  provider: string,
  examDentist: string,
  minutes: number,
  planItemIds: string[] | null,
  labDueOn: string | null,
  expiredPredeterminationOn: string | null,
): Promise<BookedVisit> {
  const names = nameIndex(listed, flow.chairs);
  return placeVisit(
    { ...flow, chairs: capableChairs(flow.chairs, type.operatory_ids) },
    {
      appointmentTypeId: type.id,
      patientId: flow.patientId,
      patientName: flow.patientName,
      minutes,
      provider,
      examDentist,
      listed,
      names,
      labDueOn,
      expiredPredeterminationOn,
      onResubmitPredetermination: flow.onResubmitPredetermination,
    },
    async (place, overrides) => {
      const booked = await flow.book({
        idempotency_key: flow.newKey(),
        patient_id: flow.patientId,
        office_id: flow.officeId,
        appointment_type_id: type.id,
        starts_local: place.startsLocal,
        minutes,
        operatory_id: place.operatoryId,
        provider_id: place.providerId,
        exam_dentist_id: place.examDentistId,
        ...planItemField(planItemIds),
        ...overrideField(overrides.doubleBooking),
        ...predeterminationOverrideField(overrides.predetermination),
      });
      return {
        appointmentId: booked.appointment_id,
        eventId: booked.event_id,
        date: place.startsLocal.slice(0, 10),
        message: bookedMessage(
          flow.patientName,
          booked.warnings,
          names,
          booked.reliability_warning ?? null,
          flow.privacy === true,
        ),
      };
    },
  );
}

async function rebookVisit(flow: RebookFlow): Promise<BookedVisit> {
  const visit = flow.visit;
  const types = await flow.wait(flow.loadTypes());
  const type = types.find((item) => item.id === visit.appointmentTypeId);
  const listed = await flow.wait(flow.loadProviders(visit.appointmentTypeId));
  const provider = await chooseProvider(flow, listed);
  const examDentist = await chooseExam(flow, type?.exam_minutes ?? null, listed);
  const names = nameIndex(listed, flow.chairs);
  return placeVisit(
    { ...flow, chairs: capableChairs(flow.chairs, type?.operatory_ids ?? []) },
    {
      appointmentTypeId: visit.appointmentTypeId,
      patientId: visit.patientId,
      patientName: visit.patientName,
      minutes: visit.minutes,
      provider,
      examDentist,
      listed,
      names,
      labDueOn: null,
      expiredPredeterminationOn: null,
    },
    async (place, overrides) => {
      const booked = await flow.rebook({
        idempotency_key: flow.newKey(),
        starts_local: place.startsLocal,
        minutes: visit.minutes,
        operatory_id: place.operatoryId,
        provider_id: place.providerId,
        exam_dentist_id: place.examDentistId,
        ...overrideField(overrides.doubleBooking),
      });
      return {
        appointmentId: booked.appointment_id,
        eventId: booked.event_id,
        date: place.startsLocal.slice(0, 10),
        message: rebookedMessage(
          visit.patientName,
          booked.warnings,
          names,
          booked.reliability_warning ?? null,
          flow.privacy === true,
        ),
      };
    },
  );
}

type Plan = {
  appointmentTypeId: string;
  patientId: string;
  patientName: string;
  minutes: number;
  provider: string;
  examDentist: string;
  listed: BookingProvidersPayload;
  names: Readonly<Record<string, string>>;
  labDueOn: string | null;
  expiredPredeterminationOn: string | null;
  onResubmitPredetermination?: () => void;
};

type Placing = PlaceAsker &
  OverrideAsker & {
    date: string;
    recall?: boolean;
    wait: <T>(read: Promise<T>) => Promise<T>;
    loadOpenings: (search: OpeningSearch) => Promise<BookingOpeningsPayload>;
  };

async function placeVisit(
  flow: Placing,
  plan: Plan,
  submit: (place: Place, overrides: BookingOverrides) => Promise<BookedVisit>,
): Promise<BookedVisit> {
  const outOfNetwork = outOfNetworkIndex(plan.listed);
  let window = flow.recall === true ? { from: RECALL_FROM, through: '' } : openingWindow(flow.date);
  let providerChoice = plan.provider;
  for (;;) {
    const openings = await flow.wait(flow.loadOpenings({
      appointmentTypeId: plan.appointmentTypeId,
      patientId: plan.patientId,
      minutes: plan.minutes,
      from: window.from,
      through: window.through,
      provider: providerChoice,
      examDentist: plan.examDentist,
    }));
    const choice = await flow.ask(
      openingOptions({
        slots: openings.slots,
        names: plan.names,
        offerFirstAvailable: providerChoice !== FIRST_AVAILABLE,
        outOfNetworkByProvider: outOfNetwork,
      }),
      PROMPT_OPENING,
      true,
      selectedOutOfNetworkNote(plan.listed, providerChoice, plan.examDentist, outOfNetwork),
    );
    if (choice === LATER) {
      window = nextOpeningWindow(openings.through ?? window.through);
      continue;
    }
    if (choice === FIRST_AVAILABLE) {
      providerChoice = FIRST_AVAILABLE;
      continue;
    }
    const checkEarly = async (place: Place): Promise<void> => {
      await confirmExpiredPredeterminationIfNeeded(flow, {
        expiredOn: plan.expiredPredeterminationOn,
        onResubmit: plan.onResubmitPredetermination,
      });
      await confirmEarlySeatIfNeeded(flow, {
        prompt: PROMPT_CONFIRM_BOOK,
        verb: 'Book',
        patientName: plan.patientName,
        place,
        names: plan.names,
        labDueOn: plan.labDueOn,
        today: flow.date,
      });
    };
    if (choice === CHOOSE) {
      const providerId = await concreteProvider(flow, plan.listed, providerChoice);
      const examDentistId = await concreteExamDentist(flow, plan.listed, plan.examDentist);
      return typedPlacement(
        flow,
        (chosen, overrides) => submit({ ...chosen, providerId, examDentistId }, overrides),
        (chosen) => checkEarly({ ...chosen, providerId, examDentistId }),
        plan.patientName,
      );
    }
    const place = openingPlace(openings.slots, choice);
    await checkEarly(place);
    const sent = await sendOrOverride(flow, (overrides) => submit(place, overrides), plan.patientName);
    if (sent !== null) return sent.value;
  }
}

type Chosen = {
  startsLocal: string;
  operatoryId: string;
};

type Place = Chosen & {
  providerId: string;
  examDentistId: string | null;
};

type PlaceAsker = {
  chairs: Readonly<Record<string, string>>;
  ask: (
    options: readonly SelectOption[],
    prompt: string,
    confirms?: boolean,
    note?: string,
  ) => Promise<string>;
  askDate: (prompt: string) => Promise<string>;
  askTime: (prompt: string) => Promise<string>;
};

function openingPlace(
  slots: readonly { starts_local: string; provider_id: string; operatory_id: string; exam_dentist_id: string | null }[],
  choice: string,
): Place {
  const index = slotChoice(choice);
  const slot = index === null ? undefined : slots[index];
  if (slot === undefined) throw new Error('unknown opening');
  return {
    startsLocal: slot.starts_local,
    operatoryId: slot.operatory_id,
    providerId: slot.provider_id,
    examDentistId: slot.exam_dentist_id,
  };
}

export function capableChairs(
  chairs: Readonly<Record<string, string>>,
  operatoryIds: readonly string[],
): Record<string, string> {
  if (operatoryIds.length === 0) return { ...chairs };
  return Object.fromEntries(Object.entries(chairs).filter(([id]) => operatoryIds.includes(id)));
}

export function chairOptions(chairs: Readonly<Record<string, string>>): SelectOption[] {
  return Object.entries(chairs).map(([id, name], index) => {
    const option: SelectOption = { id, label: name, glyph: 'rows' };
    if (index < CHAIR_KEY_LIMIT) option.key = String(index + 1);
    return option;
  });
}

export type OverrideAsker = {
  ask: (options: readonly SelectOption[], prompt: string, confirms?: boolean, note?: string) => Promise<string>;
  askText: (prompt: string, note?: string) => Promise<string>;
};

type Sent<T> = { value: T } | null;

type BookingOverrides = {
  doubleBooking: string | null;
  predetermination: string | null;
};

export function overrideField(override: string | null): { double_booking_override?: string } {
  return override === null ? {} : { double_booking_override: override };
}

export function predeterminationOverrideField(
  override: string | null,
): { predetermination_override_reason?: string } {
  return override === null ? {} : { predetermination_override_reason: override };
}

export function refusedBooking(error: unknown): SlotConflictPayload | null {
  if (
    !(error instanceof ApiError) ||
    error.status !== 409 ||
    (error.code !== RESERVED_CODE && error.code !== OTHER_OFFICE_CODE)
  ) {
    return null;
  }
  const body = error.body;
  return 'conflicts' in body ? body : null;
}

export function predeterminationRequiredRefusal(error: unknown): PredeterminationRequiredPayload | null {
  if (!(error instanceof ApiError) || error.status !== 409 || error.code !== PREDETERMINATION_REQUIRED_CODE) {
    return null;
  }
  const body = error.body;
  return 'planned_total_cents' in body && 'threshold_cents' in body && 'overridable' in body ? body : null;
}

export function predeterminationOverrideConfirmSentence(patientName: string, reason: string): string {
  return `Book without predetermination for ${patientName}? Reason: ${reason}`;
}

async function askPredeterminationOverride(
  flow: OverrideAsker,
  refusal: PredeterminationRequiredPayload,
  patientName: string,
): Promise<string> {
  if (!refusal.overridable) throw new BookingRefused(refusal.message);
  let note = refusal.message;
  for (;;) {
    const reason = (await flow.askText(PROMPT_PREDETERMINATION_OVERRIDE, note)).trim();
    if (reason.length < MIN_PREDETERMINATION_OVERRIDE_LEN) {
      note = PREDETERMINATION_REASON_TOO_SHORT;
      continue;
    }
    const sentence = predeterminationOverrideConfirmSentence(patientName, reason);
    const options: SelectOption[] = [
      { id: CONFIRM_PREDETERMINATION_OVERRIDE, label: sentence, key: 'y', glyph: 'check' },
    ];
    await flow.ask(options, PROMPT_CONFIRM_BOOK, true);
    return reason;
  }
}

function overrideOptions(allowed: boolean): SelectOption[] {
  const pick: SelectOption = { id: PICK_ANOTHER, label: 'Pick another time', key: 'p', glyph: 'clock' };
  if (!allowed) return [pick];
  return [pick, { id: OVERRIDE, label: 'Override with a reason', key: 'o', glyph: 'user' }];
}

async function askOverride(flow: OverrideAsker, refusal: SlotConflictPayload): Promise<string | null> {
  const options = overrideOptions(refusal.override_allowed);
  let title = refusal.message ?? RESERVED_FALLBACK;
  for (;;) {
    const choice = await flow.ask(options, title);
    if (choice !== OVERRIDE) return null;
    const reason = (await flow.askText(PROMPT_REASON)).trim();
    if (reason !== '') return reason;
    title = REASON_REQUIRED;
  }
}

async function sendOrOverride<T>(
  flow: OverrideAsker,
  send: (overrides: BookingOverrides) => Promise<T>,
  patientName = '',
): Promise<Sent<T>> {
  let overrides: BookingOverrides = { doubleBooking: null, predetermination: null };
  for (;;) {
    try {
      return { value: await send(overrides) };
    } catch (error) {
      const predet = predeterminationRequiredRefusal(error);
      if (predet !== null && overrides.predetermination === null) {
        const reason = await askPredeterminationOverride(flow, predet, patientName);
        overrides = { ...overrides, predetermination: reason };
        continue;
      }
      const refusal = refusedBooking(error);
      if (refusal === null) throw error;
      const reason = await askOverride(flow, refusal);
      if (reason === null) return null;
      overrides = { ...overrides, doubleBooking: reason };
    }
  }
}

async function typedPlacement<T>(
  flow: PlaceAsker & OverrideAsker,
  send: (chosen: Chosen, overrides: BookingOverrides) => Promise<T>,
  beforeSend?: (chosen: Chosen) => Promise<void>,
  patientName = '',
): Promise<T> {
  const date = await flow.askDate(PROMPT_DATE);
  for (;;) {
    const time = await flow.askTime(PROMPT_TIME);
    const operatoryId = await flow.ask(chairOptions(flow.chairs), PROMPT_CHAIR);
    const chosen = { startsLocal: date + 'T' + time + SECONDS_SUFFIX, operatoryId };
    if (beforeSend !== undefined) await beforeSend(chosen);
    const sent = await sendOrOverride(flow, (overrides) => send(chosen, overrides), patientName);
    if (sent !== null) return sent.value;
  }
}

async function concreteProvider(
  flow: OverrideAsker,
  listed: BookingProvidersPayload,
  choice: string,
): Promise<string> {
  if (listed.providers.some((person) => person.id === choice)) return choice;
  if (choice === PREFERRED && listed.default_provider_id !== null) return listed.default_provider_id;
  const options = listed.providers.map((person) => ({ id: person.id, label: person.name, glyph: 'user' }));
  return flow.ask(options, PROMPT_PROVIDER);
}

async function concreteExamDentist(
  flow: OverrideAsker,
  listed: BookingProvidersPayload,
  choice: string,
): Promise<string | null> {
  if (choice === 'none') return null;
  if (listed.dentists.some((person) => person.id === choice)) return choice;
  if (listed.dentists.length === 0) throw new BookingRefused(NO_EXAM_DENTIST);
  if (choice === PREFERRED && listed.default_dentist_id !== null) return listed.default_dentist_id;
  const options = listed.dentists.map((person) => ({ id: person.id, label: person.name, glyph: 'user' }));
  return flow.ask(options, PROMPT_EXAM_DENTIST);
}

async function chooseProvider(flow: OverrideAsker, listed: BookingProvidersPayload): Promise<string> {
  const step = providerStep({
    providers: listed.providers,
    defaultProviderId: listed.default_provider_id,
  });
  if (step.kind === 'skip') return step.providerId;
  return flow.ask(step.options, PROMPT_PROVIDER);
}

async function chooseExam(
  flow: OverrideAsker,
  examMinutes: number | null,
  listed: BookingProvidersPayload,
): Promise<string> {
  if (!examApplies(examMinutes)) return 'none';
  const choice = await flow.ask(examOptions(), PROMPT_EXAM);
  if (choice !== EXAM) return 'none';
  if (listed.dentists.length === 0) return PREFERRED;
  const step = providerStep({
    providers: listed.dentists,
    defaultProviderId: listed.default_dentist_id,
  });
  if (step.kind === 'skip') return step.providerId;
  return flow.ask(step.options, PROMPT_EXAM_DENTIST);
}

async function chooseLength(
  flow: Pick<BookFlow, 'ask' | 'askText'>,
  defaultMinutes: number | null,
): Promise<number> {
  if (isLength(defaultMinutes)) {
    const options = lengthOptions(defaultMinutes);
    if (options !== null) {
      const choice = await flow.ask(options, PROMPT_LENGTH);
      if (choice !== OTHER_LENGTH) {
        const picked = Number(choice);
        if (isLength(picked)) return picked;
      }
    }
  }
  return readLength(flow);
}

export async function readLength(flow: Pick<OverrideAsker, 'askText'>): Promise<number> {
  for (;;) {
    const minutes = parseLength(await flow.askText(PROMPT_LENGTH));
    if (minutes !== null) return minutes;
  }
}

function nameIndex(
  listed: BookingProvidersPayload,
  chairs: Readonly<Record<string, string>>,
): Record<string, string> {
  const names: Record<string, string> = { ...chairs };
  for (const person of listed.providers) names[person.id] = person.name;
  for (const person of listed.dentists) names[person.id] = person.name;
  return names;
}

function outOfNetworkIndex(listed: BookingProvidersPayload): Record<string, string> {
  const index: Record<string, string> = {};
  for (const person of listed.providers) {
    if (person.out_of_network_plan !== null && person.out_of_network_plan !== '') {
      index[person.id] = person.out_of_network_plan;
    }
  }
  for (const person of listed.dentists) {
    if (person.out_of_network_plan !== null && person.out_of_network_plan !== '') {
      index[person.id] = person.out_of_network_plan;
    }
  }
  return index;
}

function resolvedChoiceId(choice: string, defaultId: string | null): string | null {
  if (choice === PREFERRED) return defaultId;
  if (choice === FIRST_AVAILABLE || choice === 'none') return null;
  return choice;
}

function selectedOutOfNetworkNote(
  listed: BookingProvidersPayload,
  providerChoice: string,
  examDentistChoice: string,
  outOfNetwork: Readonly<Record<string, string>>,
): string | undefined {
  const providerId = resolvedChoiceId(providerChoice, listed.default_provider_id);
  const examId = resolvedChoiceId(examDentistChoice, listed.default_dentist_id);
  const plan =
    (providerId !== null ? outOfNetwork[providerId] : undefined) ??
    (examId !== null ? outOfNetwork[examId] : undefined);
  return outOfNetworkText(plan);
}
