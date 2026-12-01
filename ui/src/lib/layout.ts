import type {
  AppointmentPayload,
  BlockoutPayload,
  DayBookPayload,
  OperatoryColumnPayload,
  ProviderSegmentPayload,
  ReservationRolePayload,
  ZoneBandPayload,
} from './api/types';
import { minutesOfDay } from './time.ts';

export const NOTE_LANE_WIDTH_WEIGHT = 0.6;

export function orderedOperatories(
  operatories: readonly OperatoryColumnPayload[],
): OperatoryColumnPayload[] {
  const chairs: OperatoryColumnPayload[] = [];
  const noteLanes: OperatoryColumnPayload[] = [];
  for (const operatory of operatories) {
    if (operatory.kind === 'note_lane') noteLanes.push(operatory);
    else chairs.push(operatory);
  }
  return [...chairs, ...noteLanes];
}

export type Span = { from: number; to: number };

export const DEFAULT_OPEN: Span = { from: 8 * 60, to: 17 * 60 };

export type Tint = { fill: string; ink: string; border: string };

const LEGEND: Record<string, Tint> = {
  '#e6f4f1': { fill: '#e6f4f1', ink: '#0f5c4f', border: '#cfe7e1' },
  '#e8eefc': { fill: '#e8eefc', ink: '#1e3a8a', border: '#d3defa' },
  '#efeafd': { fill: '#efeafd', ink: '#4c1d95', border: '#ddd3fa' },
  '#fdf3e2': { fill: '#fdf3e2', ink: '#7a4a06', border: '#f4e1be' },
  '#fde8ea': { fill: '#fde8ea', ink: '#8a1c2b', border: '#f7ccd2' },
};

const LEGEND_BY_NAME: Record<string, string> = {
  'hygiene / recall': '#e6f4f1',
  restorative: '#e8eefc',
  'crown / endo': '#efeafd',
  'new patient / exam': '#fdf3e2',
  emergency: '#fde8ea',
};

export function tintFor(color: string | null | undefined): Tint {
  if (!color) {
    return { fill: '#ffffff', ink: '#12151c', border: '#d9dce3' };
  }
  const known = LEGEND[color.toLowerCase()];
  if (known) return known;
  return {
    fill: color,
    ink: '#12151c',
    border: `color-mix(in srgb, ${color} 80%, #12151c)`,
  };
}

export function zoneTint(
  zone: ZoneBandPayload,
  colorsByType: Map<string, string>,
): Tint | null {
  const color =
    colorsByType.get(zone.appointment_type_id) ??
    LEGEND_BY_NAME[zone.appointment_type_name.toLowerCase()];
  return color ? tintFor(color) : null;
}

export function mergeSpans(spans: Span[]): Span[] {
  const sorted = spans
    .filter((span) => span.to > span.from)
    .sort((left, right) => left.from - right.from);
  const merged: Span[] = [];
  for (const span of sorted) {
    const last = merged[merged.length - 1];
    if (last && span.from <= last.to) {
      last.to = Math.max(last.to, span.to);
    } else {
      merged.push({ ...span });
    }
  }
  return merged;
}

export function subtractSpans(spans: Span[], taken: Span[]): Span[] {
  let rest = mergeSpans(spans);
  for (const cut of mergeSpans(taken)) {
    const next: Span[] = [];
    for (const span of rest) {
      if (cut.to <= span.from || cut.from >= span.to) {
        next.push(span);
        continue;
      }
      if (cut.from > span.from) next.push({ from: span.from, to: cut.from });
      if (cut.to < span.to) next.push({ from: cut.to, to: span.to });
    }
    rest = next;
  }
  return rest;
}

export function visibleAppointments(book: DayBookPayload): AppointmentPayload[] {
  return book.appointments.filter((card) => card.status !== 'cancelled');
}

export function appointmentSpan(book: DayBookPayload, card: AppointmentPayload): Span {
  return {
    from: minutesOfDay(book.date, card.starts_local),
    to: minutesOfDay(book.date, card.ends_local),
  };
}

export function gridRange(book: DayBookPayload): Span {
  const edges: number[] = [];
  if (book.open_hours) {
    edges.push(
      minutesOfDay(book.date, book.open_hours.opens_local),
      minutesOfDay(book.date, book.open_hours.closes_local),
    );
  }
  for (const card of visibleAppointments(book)) {
    const span = appointmentSpan(book, card);
    edges.push(span.from, span.to);
  }
  for (const blockout of book.blockouts) {
    edges.push(
      minutesOfDay(book.date, blockout.starts_local),
      minutesOfDay(book.date, blockout.ends_local),
    );
  }
  const low = edges.length > 0 ? Math.min(...edges) : DEFAULT_OPEN.from;
  const high = edges.length > 0 ? Math.max(...edges) : DEFAULT_OPEN.to;
  return {
    from: Math.max(0, Math.floor(low / 60) * 60 - 60),
    to: Math.min(24 * 60, Math.ceil(high / 60) * 60 + 60),
  };
}

export function availabilityFor(book: DayBookPayload, operatoryId: string): Span[] {
  return mergeSpans(
    book.availability
      .filter((band) => band.resource.kind === 'operatory' && band.resource.id === operatoryId)
      .map((band) => ({
        from: minutesOfDay(book.date, band.starts_local),
        to: minutesOfDay(book.date, band.ends_local),
      })),
  );
}

export function blockoutsFor(book: DayBookPayload, operatoryId: string): BlockoutPayload[] {
  return book.blockouts.filter(
    (blockout) => blockout.resource.kind === 'operatory' && blockout.resource.id === operatoryId,
  );
}

export function zonesFor(book: DayBookPayload, operatoryId: string): ZoneBandPayload[] {
  return book.zones.filter(
    (zone) => zone.resource.kind === 'operatory' && zone.resource.id === operatoryId,
  );
}

export function zoneSpan(book: DayBookPayload, zone: ZoneBandPayload): Span {
  return {
    from: minutesOfDay(book.date, zone.starts_local),
    to: minutesOfDay(book.date, zone.ends_local),
  };
}

export function emptyZoneStretches(
  book: DayBookPayload,
  operatoryId: string,
  zone: ZoneBandPayload,
  minimum: number,
): Span[] {
  const busy: Span[] = [
    ...visibleAppointments(book)
      .filter((card) => card.operatory_id === operatoryId)
      .map((card) => appointmentSpan(book, card)),
    ...blockoutsFor(book, operatoryId).map((blockout) => ({
      from: minutesOfDay(book.date, blockout.starts_local),
      to: minutesOfDay(book.date, blockout.ends_local),
    })),
  ];
  return subtractSpans([zoneSpan(book, zone)], busy).filter(
    (span) => span.to - span.from >= minimum,
  );
}

const GAP_GRID_MINUTES = 10;

export function emptyGapAt(
  book: DayBookPayload,
  operatoryId: string,
  clickedMinutes: number,
): Span | null {
  const open = availabilityFor(book, operatoryId);
  if (open.length === 0) return null;
  const busy: Span[] = [
    ...visibleAppointments(book)
      .filter((card) => card.operatory_id === operatoryId && card.status !== 'no-show')
      .map((card) => appointmentSpan(book, card)),
    ...blockoutsFor(book, operatoryId).map((blockout) => ({
      from: minutesOfDay(book.date, blockout.starts_local),
      to: minutesOfDay(book.date, blockout.ends_local),
    })),
  ];
  const free = subtractSpans(open, busy);
  const stretch = free.find(
    (span) => span.from <= clickedMinutes && clickedMinutes < span.to,
  );
  if (stretch === undefined) return null;
  const from = Math.ceil(stretch.from / GAP_GRID_MINUTES) * GAP_GRID_MINUTES;
  const to = Math.floor(stretch.to / GAP_GRID_MINUTES) * GAP_GRID_MINUTES;
  if (to <= from) return null;
  return { from, to };
}

export function outsideZone(book: DayBookPayload, card: AppointmentPayload): boolean {
  if (!card.operatory_id || !card.appointment_type) return false;
  const span = appointmentSpan(book, card);
  return zonesFor(book, card.operatory_id).some((zone) => {
    const zoneSpanValue = zoneSpan(book, zone);
    const overlaps = zoneSpanValue.from < span.to && zoneSpanValue.to > span.from;
    return overlaps && zone.appointment_type_id !== card.appointment_type?.id;
  });
}

export type Lane = { segment: ProviderSegmentPayload; lane: number };

const CLINICIAN_ROLES: ReservationRolePayload[] = ['dentist', 'hygienist'];

export function clinicianLanes(card: AppointmentPayload): Lane[] {
  const segments = card.provider_segments
    .filter((segment) => CLINICIAN_ROLES.includes(segment.role))
    .sort(
      (left, right) =>
        left.starts_local.localeCompare(right.starts_local) ||
        CLINICIAN_ROLES.indexOf(left.role) - CLINICIAN_ROLES.indexOf(right.role),
    );
  const laneEnds: string[] = [];
  return segments.map((segment) => {
    let lane = laneEnds.findIndex((end) => end <= segment.starts_local);
    if (lane === -1) {
      lane = laneEnds.length;
      laneEnds.push(segment.ends_local);
    } else {
      laneEnds[lane] = segment.ends_local;
    }
    return { segment, lane };
  });
}

export function laneCount(lanes: Lane[]): number {
  return lanes.reduce((most, entry) => Math.max(most, entry.lane + 1), 0);
}
