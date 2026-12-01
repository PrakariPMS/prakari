import type { AppointmentPayload, DayBookPayload } from './api/types';
import { appointmentSpan, mergeSpans, visibleAppointments, type Span } from './layout.ts';
import { minutesOfDay, shiftDate, visitCardRange } from './time.ts';

export type ScheduleView = 'operatory' | 'provider';

export type ScheduleSpan = 'day' | 'week';

export type ViewPrefs = {
  view: ScheduleView;
  span: ScheduleSpan;
};

export const DEFAULT_PREFS: ViewPrefs = { view: 'operatory', span: 'day' };

const CLINICIAN_ROLES = ['dentist', 'hygienist'];

export type ProviderColumn = {
  id: string;
  name: string;
  bookedMinutes: number;
  availability: Span[];
  cards: AppointmentPayload[];
};

export type ClinicianPlacement = {
  from: number;
  to: number;
  startsLocal: string;
  endsLocal: string;
};

function segmentExtent(
  segments: readonly { starts_local: string; ends_local: string }[],
): { starts_local: string; ends_local: string } {
  let starts_local = segments[0]?.starts_local ?? '';
  let ends_local = segments[0]?.ends_local ?? '';
  for (const segment of segments) {
    if (segment.starts_local < starts_local) starts_local = segment.starts_local;
    if (segment.ends_local > ends_local) ends_local = segment.ends_local;
  }
  return { starts_local, ends_local };
}

export function clinicianPlacement(
  date: string,
  card: AppointmentPayload,
  providerId: string,
): ClinicianPlacement {
  const segments = card.provider_segments.filter((segment) => segment.provider_id === providerId);
  const chosen =
    segments.length === 0
      ? { starts_local: card.starts_local, ends_local: card.ends_local }
      : segmentExtent(segments);
  return {
    from: minutesOfDay(date, chosen.starts_local),
    to: minutesOfDay(date, chosen.ends_local),
    startsLocal: chosen.starts_local,
    endsLocal: chosen.ends_local,
  };
}

export function hygieneExamBlock(card: AppointmentPayload, providerId: string): boolean {
  const dentist = card.provider_segments.some(
    (segment) => segment.provider_id === providerId && segment.role === 'dentist',
  );
  const hygienist = card.provider_segments.some((segment) => segment.role === 'hygienist');
  return dentist && hygienist;
}

export function providerColumns(book: DayBookPayload): ProviderColumn[] {
  const columns = new Map<string, ProviderColumn>();
  for (const card of visibleAppointments(book)) {
    for (const segment of card.provider_segments) {
      if (!CLINICIAN_ROLES.includes(segment.role)) continue;
      let column = columns.get(segment.provider_id);
      if (!column) {
        column = {
          id: segment.provider_id,
          name: segment.provider_name,
          bookedMinutes: 0,
          availability: [],
          cards: [],
        };
        columns.set(segment.provider_id, column);
      }
      column.bookedMinutes +=
        minutesOfDay(book.date, segment.ends_local) - minutesOfDay(book.date, segment.starts_local);
      if (!column.cards.includes(card)) column.cards.push(card);
    }
  }
  for (const column of columns.values()) {
    column.availability = mergeSpans(
      book.availability
        .filter((band) => band.resource.kind === 'provider' && band.resource.id === column.id)
        .map((band) => ({
          from: minutesOfDay(book.date, band.starts_local),
          to: minutesOfDay(book.date, band.ends_local),
        })),
    );
    column.cards.sort(
      (left, right) =>
        appointmentSpan(book, left).from - appointmentSpan(book, right).from ||
        (left.appointment_id < right.appointment_id ? -1 : 1),
    );
  }
  return [...columns.values()].sort(
    (left, right) => left.name.localeCompare(right.name) || (left.id < right.id ? -1 : 1),
  );
}

export function weekDates(date: string): string[] {
  const [year, month, day] = date.split('-').map(Number);
  const sinceMonday = (new Date(Date.UTC(year, month - 1, day)).getUTCDay() + 6) % 7;
  const monday = shiftDate(date, -sinceMonday);
  return Array.from({ length: 7 }, (_, index) => shiftDate(monday, index));
}

export type WeekCard = {
  appointmentId: string;
  patientName: string;
  range: string;
  color: string | null;
  status: string;
};

export type WeekDay = {
  date: string;
  cards: WeekCard[];
};

function weekDay(book: DayBookPayload): WeekDay & { open: boolean } {
  const cards = visibleAppointments(book)
    .map((card) => ({ card, span: appointmentSpan(book, card) }))
    .sort(
      (left, right) =>
        left.span.from - right.span.from ||
        (left.card.appointment_id < right.card.appointment_id ? -1 : 1),
    )
    .map(({ card }) => ({
      appointmentId: card.appointment_id,
      patientName: card.patient_name,
      range: visitCardRange(card.starts_local, card.ends_local),
      color: card.appointment_type?.color ?? null,
      status: card.status,
    }));
  return { date: book.date, cards, open: book.open_hours !== null };
}

export function visibleWeek(books: DayBookPayload[]): WeekDay[] {
  return books
    .map(weekDay)
    .filter((day) => day.open || day.cards.length > 0)
    .sort((left, right) => (left.date < right.date ? -1 : 1))
    .map(({ date, cards }) => ({ date, cards }));
}

function key(userId: string): string {
  return `prakari.schedule-view.${userId}`;
}

export function parsePrefs(raw: string | null): ViewPrefs {
  if (raw === null) return DEFAULT_PREFS;
  try {
    const value: unknown = JSON.parse(raw);
    if (typeof value !== 'object' || value === null) return DEFAULT_PREFS;
    const { view, span } = value as Record<string, unknown>;
    return {
      view: view === 'provider' ? 'provider' : 'operatory',
      span: span === 'week' ? 'week' : 'day',
    };
  } catch {
    return DEFAULT_PREFS;
  }
}

export function loadPrefs(userId: string, storage: () => Storage = () => localStorage): ViewPrefs {
  try {
    return parsePrefs(storage().getItem(key(userId)));
  } catch {
    return DEFAULT_PREFS;
  }
}

export function savePrefs(
  userId: string,
  prefs: ViewPrefs,
  storage: () => Storage = () => localStorage,
): void {
  try {
    storage().setItem(key(userId), JSON.stringify(prefs));
  } catch {
    return;
  }
}
