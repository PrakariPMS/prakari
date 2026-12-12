import type { AppointmentPayload, ChartHeaderPayload, PatientPayload } from '../api/types.ts';
import { displayName } from '../time.ts';
import type { CurrentPatient, FoundVisit } from './model.ts';

export const NO_PATIENT_LABEL = 'No patient';
export const UNNAMED_PATIENT_LABEL = 'Patient';
export const FIND_A_PATIENT_FIRST = 'Find a patient first';

export type ScheduleIntent = { type: 'book' } | { type: 'book_plan' } | { type: 'next_visit'; visit: FoundVisit };

export type Route = { chartId: string | null; patientId: string | null; view?: 'goals' | null };

const CHART_PARAM = 'chart';
const PATIENT_PARAM = 'patient';
const VIEW_PARAM = 'view';

export function patientFromVisit(
  card: Pick<AppointmentPayload, 'patient_id' | 'chart_id' | 'patient_name' | 'chart_number'> & {
    birth_date?: string | null;
  },
): CurrentPatient {
  return {
    patientId: card.patient_id,
    chartId: card.chart_id,
    name: card.patient_name,
    birthDate: card.birth_date ?? null,
    chartNumber: card.chart_number,
    nextVisit: null,
  };
}

export function patientFromRead(read: PatientPayload): CurrentPatient {
  return {
    patientId: read.patient_id,
    chartId: read.chart_id,
    name: read.display_name,
    birthDate: read.birth_date,
    chartNumber: read.chart_number,
    nextVisit: null,
  };
}

export function chartHeaderPatient(chartId: string, header: ChartHeaderPayload): CurrentPatient {
  return {
    patientId: header.patient_id,
    chartId,
    name: header.patient_name,
    birthDate: header.birth_date,
    chartNumber: header.chart_number,
    nextVisit: null,
  };
}

export function unreadablePatient(patientId: string, chartId: string | null): CurrentPatient {
  return { patientId, chartId, name: null, birthDate: null, chartNumber: null, nextVisit: null };
}

export function adoptPatient(current: CurrentPatient | null, next: CurrentPatient): CurrentPatient {
  if (current === null || current.patientId !== next.patientId) return next;
  return {
    patientId: next.patientId,
    chartId: next.chartId ?? current.chartId,
    name: next.name ?? current.name,
    birthDate: next.birthDate ?? current.birthDate ?? null,
    chartNumber: next.chartNumber ?? current.chartNumber,
    nextVisit: next.nextVisit ?? current.nextVisit,
  };
}

export function chipLabel(current: CurrentPatient | null, privacy: boolean): string {
  if (current === null) return NO_PATIENT_LABEL;
  if (current.name === null) return UNNAMED_PATIENT_LABEL;
  return displayName(current.name, privacy);
}

export function readIsWanted(wanted: string | null, patientId: string): boolean {
  return wanted === patientId;
}

export function wantedAfterSet(wanted: string | null, next: CurrentPatient | null): string | null {
  return next !== null && next.patientId === wanted ? wanted : null;
}

function nonEmpty(value: string | null): string | null {
  return value === null || value === '' ? null : value;
}

export function parseRoute(hash: string): Route {
  const params = new URLSearchParams(hash.startsWith('#') ? hash.slice(1) : hash);
  const rawView = nonEmpty(params.get(VIEW_PARAM));
  const chartId = nonEmpty(params.get(CHART_PARAM));
  const view = rawView === 'goals' && chartId === null ? 'goals' : null;
  return { chartId, patientId: nonEmpty(params.get(PATIENT_PARAM)), view };
}

export function serializeRoute(route: Route): string {
  const parts: string[] = [];
  if (route.chartId !== null) parts.push(`${CHART_PARAM}=${encodeURIComponent(route.chartId)}`);
  else if (route.view === 'goals') parts.push(`${VIEW_PARAM}=goals`);
  if (route.patientId !== null) parts.push(`${PATIENT_PARAM}=${encodeURIComponent(route.patientId)}`);
  return parts.length === 0 ? '' : `#${parts.join('&')}`;
}
