import type {
  BookingAppointmentTypePayload,
  OfficeProviderPayload,
  ReportCellPayload,
  ReportColumnKindPayload,
  ReportIndexEntryPayload,
  ReportPayload,
  ReportRowPayload,
  SavedWorklistFiltersPayload,
  SavedWorklistPayload,
  StaffPayload,
  ProcedureCodeSummaryPayload,
} from '../api/types.ts';
import { clockAt, localDateTime, shortDate } from '../time.ts';
import { MenuCancel } from './controller.ts';
import { FIND_A_PATIENT_FIRST } from './currentPatient.ts';
import { NO_VALUE, formatCents } from './ledger.ts';
import type { SelectOption } from './model.ts';
import type { TypedSpec } from './parsers.ts';

export const REPORTS_TITLE = 'Reports';
export const NO_REPORTS = 'No reports are available to you.';
export const NO_WORKLISTS = 'No worklist reports are available.';
export const WORKLIST_GROUP = 'worklist';
export const CLOSE_HISTORY_ENTRY: ReportIndexEntryPayload = {
  name: 'close_history',
  key: 'h',
  title: 'Close history',
  group: 'money',
  default_period: 'this_month',
  filters: [],
  required_filters: [],
  group_by: [],
};
export const MONTH_CLOSE_ENTRY: ReportIndexEntryPayload = {
  name: 'month_close',
  key: 'm',
  title: 'Month close',
  group: 'money',
  default_period: 'this_month',
  filters: ['group_by'],
  required_filters: [],
  group_by: [{ value: 'statements', label: 'Statements for closed month' }],
};
export const NOTHING_TO_OPEN = 'Nothing to open on this row.';
export const NO_PATIENT_ON_ROW = 'This row has no patient.';
export const CHOOSE_PATIENT_FIRST = 'Choose a patient first.';
export const REPORT_PERMISSIONS: readonly string[] = [
  'report.production',
  'report.own_production',
  'report.financial',
  'claim.view',
  'schedule.view',
  'security.audit_view',
];

export function hasAnyReportPermission(permissions: readonly string[]): boolean {
  return REPORT_PERMISSIONS.some((permission) => permissions.includes(permission));
}

const PATIENT_FILTER = 'patient_id';

export function openingRequest(entry: ReportIndexEntryPayload, patientId: string | null): ReportRequest | { message: string } {
  if (!entry.required_filters.includes(PATIENT_FILTER)) return { name: entry.name };
  if (patientId === null) return { message: FIND_A_PATIENT_FIRST };
  return { name: entry.name, filters: { patient_id: patientId } };
}

const PERIOD_TITLE = 'Period';
export const TOTALS_LABEL = 'Total';
const CHOOSE_DATES = 'dates';
const FILTER_TITLE = 'Filter';
const REMOVE_TITLE = 'Remove';
const GROUP_BY = 'group_by';
const PROVIDER_FILTER = 'provider_id';
const APPOINTMENT_TYPE_FILTER = 'appointment_type_id';
const WEEKDAY_FILTER = 'weekday';
const USER_FILTER = 'user_id';
const PROCEDURE_CODE_FILTER = 'procedure_code_id';
const MIN_DAYS_FILTER = 'min_days';
const REMOVE_FILTER = 'remove';
const GROUP_BY_LABEL = 'Group by';
const PROVIDER_LABEL = 'Provider';
const APPOINTMENT_TYPE_LABEL = 'Appointment type';
const WEEKDAY_LABEL = 'Weekday';
const PATIENT_LABEL = 'Patient';
const OWNER_LABEL = 'Owner';
const UNSCHEDULED_TREATMENT = 'unscheduled_treatment';
const RECALL_OUTREACH = 'recall_outreach';
const EFFECTIVENESS = 'effectiveness';
const USER_LABEL = 'User';
const PROCEDURE_LABEL = 'Procedure';
const DAYS_LABEL = 'Days';
const MIN_DAYS_PROMPT = 'Days since acceptance, at least';
const OPTION_KEY_LIMIT = 9;
const RIGHT_ALIGNED: readonly ReportColumnKindPayload[] = ['money', 'count', 'percent'];
const BASIS_POINTS_PER_TENTH = 10;

type FilterSpec = { name: string; key: string; label: string; glyph: string; report?: string; groupBy?: string };

const SUPPORTED_FILTERS: readonly FilterSpec[] = [
  { name: GROUP_BY, key: 'g', label: GROUP_BY_LABEL, glyph: 'rows' },
  { name: PROVIDER_FILTER, key: 'p', label: PROVIDER_LABEL, glyph: 'user' },
  { name: APPOINTMENT_TYPE_FILTER, key: 'y', label: APPOINTMENT_TYPE_LABEL, glyph: 'calendar' },
  { name: WEEKDAY_FILTER, key: 'w', label: WEEKDAY_LABEL, glyph: 'calendar' },
  { name: PATIENT_FILTER, key: 'a', label: PATIENT_LABEL, glyph: 'user' },
  { name: USER_FILTER, key: 'o', label: OWNER_LABEL, glyph: 'user', report: UNSCHEDULED_TREATMENT },
  { name: USER_FILTER, key: 'u', label: USER_LABEL, glyph: 'user', report: RECALL_OUTREACH, groupBy: EFFECTIVENESS },
  { name: PROCEDURE_CODE_FILTER, key: 'c', label: PROCEDURE_LABEL, glyph: 'rows' },
  { name: MIN_DAYS_FILTER, key: 'd', label: DAYS_LABEL, glyph: 'calendar' },
];

export const WEEKDAYS: readonly SelectOption[] = [
  { id: 'mon', label: 'Monday', key: 'm', glyph: 'calendar' },
  { id: 'tue', label: 'Tuesday', key: 't', glyph: 'calendar' },
  { id: 'wed', label: 'Wednesday', key: 'w', glyph: 'calendar' },
  { id: 'thu', label: 'Thursday', key: 'h', glyph: 'calendar' },
  { id: 'fri', label: 'Friday', key: 'f', glyph: 'calendar' },
  { id: 'sat', label: 'Saturday', key: 's', glyph: 'calendar' },
  { id: 'sun', label: 'Sunday', key: 'u', glyph: 'calendar' },
];

export type ReportFilterSources = {
  providers: () => Promise<OfficeProviderPayload[]>;
  appointmentTypes: () => Promise<BookingAppointmentTypePayload[]>;
  staff: () => Promise<StaffPayload[]>;
  procedureCodes: () => Promise<ProcedureCodeSummaryPayload[]>;
  currentPatient: { patientId: string; name: string } | null;
};

const NO_FILTER_SOURCES: ReportFilterSources = {
  providers: () => Promise.resolve([]),
  appointmentTypes: () => Promise.resolve([]),
  staff: () => Promise.resolve([]),
  procedureCodes: () => Promise.resolve([]),
  currentPatient: null,
};

export const PERIODS: readonly SelectOption[] = [
  { id: 'this_month', label: 'This month', key: 'm', glyph: 'calendar' },
  { id: 'last_month', label: 'Last month', key: 'l', glyph: 'calendar' },
  { id: 'this_quarter', label: 'This quarter', key: 'q', glyph: 'calendar' },
  { id: 'last_quarter', label: 'Last quarter', key: 'u', glyph: 'calendar' },
  { id: 'this_year', label: 'This year', key: 'y', glyph: 'calendar' },
  { id: 'last_year', label: 'Last year', key: 'a', glyph: 'calendar' },
  { id: 'trailing_90_days', label: 'Trailing 90 days', key: '9', glyph: 'calendar' },
  { id: 'last_6_months', label: 'Last 6 months', key: '6', glyph: 'calendar' },
  { id: 'last_12_months', label: 'Last 12 months', key: '2', glyph: 'calendar' },
  { id: CHOOSE_DATES, label: 'Choose dates', key: 'c', glyph: 'calendar' },
];

export type ReportRequest = {
  name: string;
  period?: string;
  from?: string;
  to?: string;
  filters?: Readonly<Record<string, string>>;
  drill?: string;
};

export type ReportView = {
  report: ReportPayload;
  request: ReportRequest;
  timeZone: string;
  entry: ReportIndexEntryPayload;
  highlightedKey: string | null;
  parent: ReportView | null;
  savedWorklist?: SavedWorklistPayload | null;
};

export type ReportColumnView = { key: string; label: string; basis: string | null; right: boolean };

export type ReportTable = {
  columns: ReportColumnView[];
  rows: Array<{ key: string; cells: string[] }>;
  totals: string[] | null;
};

export type ReportMenu = {
  wait<T>(read: Promise<T>): Promise<T>;
  select(options: readonly SelectOption[], opts?: { prompt?: string }): Promise<string | readonly string[]>;
  typed(prompt: string, spec: TypedSpec): Promise<string | null>;
};

export type ReportPick =
  | { name: string; entry: ReportIndexEntryPayload }
  | { saved: SavedWorklistPayload; entry: ReportIndexEntryPayload }
  | { message: string };

export function filtersFromReportRequest(request: ReportRequest): SavedWorklistFiltersPayload {
  const filters = request.filters ?? {};
  const minDaysRaw = filters.min_days;
  const minDays = minDaysRaw !== undefined && /^\d+$/.test(minDaysRaw) ? Number(minDaysRaw) : null;
  return {
    period: request.period ?? null,
    from: request.from ?? null,
    to: request.to ?? null,
    office_id: filters.office_id ?? null,
    provider_id: filters.provider_id ?? null,
    carrier_id: filters.carrier_id ?? null,
    appointment_type_id: filters.appointment_type_id ?? null,
    weekday: filters.weekday ?? null,
    patient_id: filters.patient_id ?? null,
    user_id: filters.user_id ?? null,
    procedure_code_id: filters.procedure_code_id ?? null,
    min_days: minDays,
    group_by: filters.group_by ?? null,
    predicates: [],
  };
}

export function exportFilename(report: ReportPayload): string {
  return report.period === null
    ? `${report.name}.csv`
    : `${report.name}-${report.period.from}-${report.period.to}.csv`;
}

export function dispositionFilename(header: string | null): string | null {
  if (header === null) return null;
  const quoted = /filename="([^"]*)"/i.exec(header);
  if (quoted !== null) return quoted[1] !== '' ? quoted[1] : null;
  const bare = /filename=([^";\s]+)/i.exec(header);
  return bare?.[1] !== undefined && bare[1] !== '' ? bare[1] : null;
}

export function exportToast(rowCount: number): string {
  return rowCount === 1 ? 'Exported 1 row.' : `Exported ${rowCount} rows.`;
}

export function downloadCsv(csv: string, filename: string): void {
  const blob = new Blob([csv], { type: 'text/csv;charset=utf-8' });
  const url = URL.createObjectURL(blob);
  const anchor = document.createElement('a');
  anchor.href = url;
  anchor.download = filename;
  document.body.append(anchor);
  anchor.click();
  anchor.remove();
  URL.revokeObjectURL(url);
}

export function reportParams(request: ReportRequest): Record<string, string> {
  const params: Record<string, string> = { ...request.filters };
  if (request.period !== undefined) params.period = request.period;
  if (request.from !== undefined && request.to !== undefined) {
    params.from = request.from;
    params.to = request.to;
  }
  if (request.drill !== undefined) params.drill = request.drill;
  return params;
}

export function drillRequest(request: ReportRequest, token: string): ReportRequest {
  return { ...request, drill: token };
}

export function highlightedReportRow(view: ReportView | null): ReportRowPayload | undefined {
  return view?.report.rows.find((row) => row.key === view.highlightedKey);
}

export function reportRowActions(view: ReportView | null): string[] {
  const row = highlightedReportRow(view);
  if (row === undefined) return [];
  return [...(row.drill !== null && view?.parent === null ? ['drill'] : []), ...(row.patient_id !== null ? ['patient'] : [])];
}

export function formatCell(kind: ReportColumnKindPayload, cell: ReportCellPayload | null): string {
  if (cell === null) return NO_VALUE;
  if (kind === 'money') return formatCents(Number(cell));
  if (kind === 'percent') return formatPercent(Number(cell));
  if (kind === 'date') return shortDate(String(cell));
  return String(cell);
}

function formatPercent(basisPoints: number): string {
  const tenths = Math.round(Math.abs(basisPoints) / BASIS_POINTS_PER_TENTH);
  const sign = basisPoints < 0 ? '-' : '';
  return `${sign}${Math.floor(tenths / 10)}.${tenths % 10}%`;
}

export function reportTable(report: ReportPayload): ReportTable {
  const kinds = report.columns.map((column) => column.kind);
  const shown = (cells: ReadonlyArray<ReportCellPayload | null>) => cells.map((cell, index) => formatCell(kinds[index] ?? 'text', cell));
  return {
    columns: report.columns.map((column) => ({ key: column.key, label: column.label, basis: column.basis, right: RIGHT_ALIGNED.includes(column.kind) })),
    rows: report.rows.map((row) => ({ key: row.key, cells: shown(row.cells) })),
    totals: report.totals === null ? null : shown(report.totals).map((cell, index) => (index === 0 && report.totals?.[0] === null ? TOTALS_LABEL : cell)),
  };
}

export function reportSubtitle(report: ReportPayload): string {
  const period = report.period === null ? [] : [`${shortDate(report.period.from)} to ${shortDate(report.period.to)}`];
  return [...period, ...report.filters.map((filter) => filter.label)].join(' · ');
}

export function generatedLine(report: ReportPayload, timeZone: string): string {
  const day = localDateTime(timeZone, report.generated_at).slice(0, 10);
  return `Generated ${shortDate(day)} ${clockAt(timeZone, report.generated_at)}`;
}

export function keepHighlight(report: ReportPayload, previous: string | null): string | null {
  if (report.rows.some((row) => row.key === previous)) return previous;
  return report.rows[0]?.key ?? null;
}

export function stepReportHighlight(report: ReportPayload, key: string | null, step: 1 | -1): string | null {
  const keys = report.rows.map((row) => row.key);
  const at = key === null ? -1 : keys.indexOf(key);
  if (at === -1) return keys[0] ?? null;
  return keys[Math.min(Math.max(at + step, 0), keys.length - 1)] ?? null;
}

function sentenceCase(word: string): string {
  return word.charAt(0).toUpperCase() + word.slice(1);
}

export function reportOptions(entries: readonly ReportIndexEntryPayload[], group?: string): SelectOption[] {
  return entries
    .filter((entry) => group === undefined || entry.group === group)
    .map((entry) => ({ id: entry.name, label: entry.title, key: entry.key, glyph: 'rows', description: sentenceCase(entry.group) }));
}

const SAVED_PREFIX = 'saved:';

export async function pickReport(
  menu: Pick<ReportMenu, 'wait' | 'select'>,
  read: () => Promise<ReportIndexEntryPayload[]>,
  group?: string,
  readSaved?: () => Promise<SavedWorklistPayload[]>,
): Promise<ReportPick> {
  const [entries, savedList] = await menu.wait(
    Promise.all([read(), readSaved ? readSaved().catch(() => [] as SavedWorklistPayload[]) : Promise.resolve([] as SavedWorklistPayload[])]),
  );
  const options = reportOptions(entries, group);
  const matchingSaved = savedList.filter((item) => {
    const sourceEntry = entries.find((candidate) => candidate.name === item.source_report);
    if (sourceEntry === undefined) return false;
    return group === undefined || group === WORKLIST_GROUP || sourceEntry.group === group;
  });
  for (const [index, saved] of matchingSaved.entries()) {
    options.push({
      id: `${SAVED_PREFIX}${saved.id}`,
      label: saved.name,
      key: index < OPTION_KEY_LIMIT ? String(index + 1) : undefined,
      glyph: 'rows',
      description: `Saved · ${saved.shared ? 'Shared' : 'Personal'} · ${saved.source_title}`,
    });
  }
  if (options.length === 0) return { message: group === WORKLIST_GROUP ? NO_WORKLISTS : NO_REPORTS };
  await Promise.resolve();
  const picked = await menu.select(options, { prompt: REPORTS_TITLE });
  if (typeof picked !== 'string') throw new MenuCancel();
  if (picked.startsWith(SAVED_PREFIX)) {
    const id = picked.slice(SAVED_PREFIX.length);
    const saved = matchingSaved.find((candidate) => candidate.id === id);
    const entry = saved === undefined ? undefined : entries.find((candidate) => candidate.name === saved.source_report);
    if (saved === undefined || entry === undefined) throw new MenuCancel();
    return { saved, entry };
  }
  const entry = entries.find((candidate) => candidate.name === picked);
  if (entry === undefined) throw new MenuCancel();
  return { name: picked, entry };
}

async function askDate(menu: Pick<ReportMenu, 'typed'>, prompt: string, today: string): Promise<string> {
  const day = await menu.typed(prompt, { kind: 'date', today });
  if (day === null) throw new MenuCancel();
  return day;
}

export async function pickPeriod(menu: Pick<ReportMenu, 'select' | 'typed'>, request: ReportRequest, today: string): Promise<ReportRequest> {
  await Promise.resolve();
  const picked = await menu.select(PERIODS, { prompt: PERIOD_TITLE });
  if (typeof picked !== 'string') throw new MenuCancel();
  const base = { name: request.name, ...(request.filters === undefined ? {} : { filters: request.filters }) };
  if (picked !== CHOOSE_DATES) return { ...base, period: picked };
  const from = await askDate(menu, 'From', today);
  return { ...base, from, to: await askDate(menu, 'To', today) };
}

function declaredFilters(entry: ReportIndexEntryPayload, current: Readonly<Record<string, string>>): FilterSpec[] {
  return SUPPORTED_FILTERS.filter(
    (spec) =>
      entry.filters.includes(spec.name) &&
      (spec.report === undefined || spec.report === entry.name) &&
      (spec.groupBy === undefined || spec.groupBy === current[GROUP_BY]) &&
      !entry.required_filters.includes(spec.name) &&
      (spec.name !== GROUP_BY || entry.group_by.length > 0),
  );
}

export function reportFilterable(view: ReportView | null): boolean {
  return view !== null && view.parent === null && declaredFilters(view.entry, view.request.filters ?? {}).length > 0;
}

function specOption(spec: FilterSpec): SelectOption {
  return { id: spec.name, label: spec.label, key: spec.key, glyph: spec.glyph };
}

function filterChoices(
  declared: readonly FilterSpec[],
  hasApplied: boolean,
  currentPatient: ReportFilterSources['currentPatient'],
): SelectOption[] {
  const options = declared.map((spec): SelectOption => {
    if (spec.name !== PATIENT_FILTER) return specOption(spec);
    if (currentPatient === null) return { ...specOption(spec), disabled: CHOOSE_PATIENT_FIRST };
    return { ...specOption(spec), ...(currentPatient.name === '' ? {} : { description: currentPatient.name }) };
  });
  return hasApplied ? [...options, { id: REMOVE_FILTER, label: REMOVE_TITLE, key: 'x', glyph: 'x' }] : options;
}

function numberedOptions(items: ReadonlyArray<{ id: string; name: string }>, glyph: string): SelectOption[] {
  return items.map((item, index) => ({
    id: item.id,
    label: item.name,
    ...(index < OPTION_KEY_LIMIT ? { key: String(index + 1) } : {}),
    glyph,
  }));
}

function withFilters(request: ReportRequest, filters: Record<string, string>): ReportRequest {
  const next: ReportRequest = { ...request };
  delete next.drill;
  const kept = request.name === RECALL_OUTREACH && filters[GROUP_BY] !== EFFECTIVENESS ? withoutFilter(filters, USER_FILTER) : filters;
  if (Object.keys(kept).length === 0) delete next.filters;
  else next.filters = kept;
  return next;
}

function withoutFilter(filters: Readonly<Record<string, string>>, removed: string): Record<string, string> {
  return Object.fromEntries(Object.entries(filters).filter(([name]) => name !== removed));
}

async function pickRemove(
  menu: Pick<ReportMenu, 'select'>,
  applied: readonly FilterSpec[],
): Promise<string> {
  if (applied.length === 0) throw new MenuCancel();
  const only = applied[0];
  if (applied.length === 1 && only !== undefined) return only.name;
  const chosen = await menu.select(applied.map(specOption), { prompt: REMOVE_TITLE });
  if (typeof chosen !== 'string') throw new MenuCancel();
  return chosen;
}

async function chooseOne(menu: Pick<ReportMenu, 'select'>, options: SelectOption[], prompt: string): Promise<string> {
  const value = await menu.select(options, { prompt });
  if (typeof value !== 'string') throw new MenuCancel();
  return value;
}

const GROUP_BY_KEYS: Readonly<Record<string, string>> = { dentist: 'p', office_provider: 'l' };

async function pickFilterValue(
  menu: Pick<ReportMenu, 'wait' | 'select' | 'typed'>,
  view: ReportView,
  chosen: string,
  sources: ReportFilterSources,
): Promise<string> {
  if (chosen === GROUP_BY) {
    const values = view.entry.group_by.map((option) => ({
      id: option.value,
      label: option.label,
      key: GROUP_BY_KEYS[option.value] ?? option.value.charAt(0),
      glyph: 'rows',
    }));
    const value = await menu.select(values, { prompt: GROUP_BY_LABEL });
    if (typeof value !== 'string') throw new MenuCancel();
    return value;
  }
  if (chosen === PROVIDER_FILTER) {
    const providers = await menu.wait(sources.providers());
    const value = await menu.select(numberedOptions(providers, 'user'), { prompt: PROVIDER_LABEL });
    if (typeof value !== 'string') throw new MenuCancel();
    return value;
  }
  if (chosen === APPOINTMENT_TYPE_FILTER) {
    const types = await menu.wait(sources.appointmentTypes());
    const value = await menu.select(numberedOptions(types, 'calendar'), { prompt: APPOINTMENT_TYPE_LABEL });
    if (typeof value !== 'string') throw new MenuCancel();
    return value;
  }
  if (chosen === WEEKDAY_FILTER) {
    const value = await menu.select(WEEKDAYS, { prompt: WEEKDAY_LABEL });
    if (typeof value !== 'string') throw new MenuCancel();
    return value;
  }
  if (chosen === USER_FILTER) {
    const staff = await menu.wait(sources.staff());
    return chooseOne(menu, numberedOptions(staff, 'user'), view.entry.name === UNSCHEDULED_TREATMENT ? OWNER_LABEL : USER_LABEL);
  }
  if (chosen === PROCEDURE_CODE_FILTER) {
    const codes = await menu.wait(sources.procedureCodes());
    const named = codes.map((code) => ({ id: code.id, name: `${code.code} ${code.label}` }));
    return chooseOne(menu, numberedOptions(named, 'rows'), PROCEDURE_LABEL);
  }
  if (chosen === MIN_DAYS_FILTER) {
    const days = await menu.typed(MIN_DAYS_PROMPT, { kind: 'number' });
    if (days === null) throw new MenuCancel();
    return days;
  }
  throw new MenuCancel();
}

export async function pickFilter(
  menu: Pick<ReportMenu, 'wait' | 'select' | 'typed'>,
  view: ReportView,
  sources: ReportFilterSources = NO_FILTER_SOURCES,
): Promise<ReportRequest> {
  await Promise.resolve();
  const currentFilters = view.request.filters ?? {};
  const declared = declaredFilters(view.entry, currentFilters);
  if (declared.length === 0) throw new MenuCancel();
  const applied = declared.filter((spec) => currentFilters[spec.name] !== undefined);
  const chosen = await menu.select(filterChoices(declared, applied.length > 0, sources.currentPatient), {
    prompt: FILTER_TITLE,
  });
  if (typeof chosen !== 'string') throw new MenuCancel();
  if (chosen === REMOVE_FILTER) {
    const removed = await pickRemove(menu, applied);
    return withFilters(view.request, withoutFilter(currentFilters, removed));
  }
  if (chosen === PATIENT_FILTER) {
    if (sources.currentPatient === null) throw new MenuCancel();
    return withFilters(view.request, { ...currentFilters, [PATIENT_FILTER]: sources.currentPatient.patientId });
  }
  const value = await pickFilterValue(menu, view, chosen, sources);
  return withFilters(view.request, { ...currentFilters, [chosen]: value });
}
