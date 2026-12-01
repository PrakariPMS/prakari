import type {
  ChartNotePayload,
  ChartSummaryPayload,
  ChartVisitPayload,
  HistoryEntryPayload,
  MedicalHistoryPayload,
  SummaryIdentityPayload,
  SummaryResponsiblePayload,
  SummaryVisitPayload,
} from '../api/types.ts';
import { clock, clockAt, meridiem, shiftDate, shortDate, visitTimes } from '../time.ts';
import {
  ASA,
  PREMEDICATION,
  activeEntries,
  activeFlags,
  alertFlagLabel,
  alertFlags,
  asaNeedsWarning,
  bloodPressureNeedsWarning,
  entryText,
  flagText,
  latestVital,
} from './historyCard.ts';
import { LAB_NOT_BACK, labGroups, overdueDetail } from './labCase.ts';

export type ChipKind = 'alert' | 'alert-unknown' | 'warning' | 'status';

export type BannerChip = { key: string; kind: ChipKind; text: string; short: string; testid: string; title?: string };

export const ALERT_SHORT_MINIMUM = 145;

export const NO_VISIT_TODAY = 'No visit today';
const YESTERDAY = 'Yesterday';
export const DOB_NOT_RECORDED = 'DOB —';
export const HISTORY_NOT_REVIEWED = 'History not reviewed';
export const ALLERGIES_NOT_ASKED = 'Allergies not asked';

const SELF = 'self';

const KIND_ORDER: Readonly<Record<ChipKind, number>> = { alert: 0, 'alert-unknown': 0, warning: 1, status: 2 };

export function dollars(cents: number): string {
  const sign = cents < 0 ? '-' : '';
  const whole = Math.abs(cents) % 100 === 0;
  const amount = (Math.abs(cents) / 100).toLocaleString('en-US', {
    minimumFractionDigits: whole ? 0 : 2,
    maximumFractionDigits: whole ? 0 : 2,
  });
  return `${sign}$${amount}`;
}

export function ageOn(birthDate: string, today: string): number {
  const years = Number(today.slice(0, 4)) - Number(birthDate.slice(0, 4));
  return today.slice(5, 10) < birthDate.slice(5, 10) ? years - 1 : years;
}

const LANGUAGE_NAMES: Readonly<Record<string, string>> = {
  ar: 'Arabic',
  de: 'German',
  en: 'English',
  es: 'Spanish',
  fa: 'Persian',
  fr: 'French',
  hi: 'Hindi',
  it: 'Italian',
  ja: 'Japanese',
  ko: 'Korean',
  pl: 'Polish',
  pt: 'Portuguese',
  ru: 'Russian',
  tl: 'Tagalog',
  uk: 'Ukrainian',
  vi: 'Vietnamese',
  zh: 'Chinese',
};

const PART_SEPARATOR = ' \u00B7 ';

export function languageName(code: string): string {
  return LANGUAGE_NAMES[code] ?? code;
}

export function nameTitle(identity: SummaryIdentityPayload | null): string | undefined {
  if (identity === null) return undefined;
  const parts = [
    identity.sex ?? '',
    identity.language === null ? '' : languageName(identity.language),
    identity.provider_of_record === null ? '' : `Provider of record ${identity.provider_of_record.name}`,
  ].filter((part) => part !== '');
  return parts.length === 0 ? undefined : parts.join(PART_SEPARATOR);
}

function responsibleText(party: SummaryResponsiblePayload): string {
  const role = party.is_guardian ? 'Guardian' : 'Guarantor';
  return `${role} ${party.name} (${party.relationship})`;
}

export function identityResponsible(party: SummaryResponsiblePayload | null): string | null {
  if (party === null || party.relationship === SELF) return null;
  return responsibleText(party);
}

export function whoTitleForWidth(base: string | undefined, responsible: string | null, compact: boolean): string | undefined {
  if (!compact || responsible === null || responsible === '') return base;
  if (base === undefined || base === '') return responsible;
  return `${base}${PART_SEPARATOR}${responsible}`;
}

export function identityParts(input: {
  birthDate: string | null;
  today: string;
  preferredName: string | null;
  chartNumber: string | null;
  responsible: SummaryResponsiblePayload | null;
}): string[] {
  const goesBy = input.preferredName === null ? [] : [`\u201C${input.preferredName}\u201D`];
  const parts =
    input.birthDate === null
      ? [...goesBy, DOB_NOT_RECORDED]
      : [...goesBy, `${ageOn(input.birthDate, input.today)} y`, `DOB ${input.birthDate}`];
  if (input.chartNumber !== null && input.chartNumber !== '') parts.push(input.chartNumber);
  if (input.responsible !== null && input.responsible.relationship !== SELF) parts.push(responsibleText(input.responsible));
  return parts;
}

function minutesOf(local: string): number {
  return Number(local.slice(11, 13)) * 60 + Number(local.slice(14, 16));
}

function dayPrefix(local: string, today: string): string {
  const day = local.slice(0, 10);
  if (today === '' || day >= today) return '';
  return day === shiftDate(today, -1) ? `${YESTERDAY} ` : `${shortDate(day)} `;
}

function timeText(local: string, today: string): string {
  const minutes = minutesOf(local);
  return `${dayPrefix(local, today)}${clock(minutes)} ${meridiem(minutes)}`;
}

function lengthText(starts: string, ends: string, timeZone: string): string {
  return `${visitTimes(starts, ends, timeZone).minutes} min`;
}

function flowText(flow: string): string {
  const words = flow.replaceAll('_', ' ');
  return words.charAt(0).toUpperCase() + words.slice(1);
}

function summaryVisitText(visit: SummaryVisitPayload, timeZone: string, today: string): string {
  const reason = [visit.appointment_type ?? '', visit.procedure_codes.join(', ')].filter((part) => part !== '').join(' · ');
  return [
    timeText(visit.starts_local, today),
    visit.operatory ?? '',
    visit.provider ?? '',
    reason,
    lengthText(visit.starts_local, visit.ends_local, timeZone),
    visit.flow === null ? '' : flowText(visit.flow),
  ]
    .filter((part) => part !== '')
    .join(' · ');
}

function readVisitText(visit: ChartVisitPayload, timeZone: string, today: string): string {
  const segments = visit.provider_segments;
  if (segments.length === 0) return 'Visit today';
  const starts = segments.map((segment) => segment.starts_local).sort()[0];
  const ends = segments.map((segment) => segment.ends_local).sort().at(-1) ?? starts;
  const providers = [...new Set(segments.map((segment) => segment.provider_name))].join(' & ');
  return [timeText(starts, today), providers, lengthText(starts, ends, timeZone)].join(' · ');
}

export function visitChip(
  summaryVisit: SummaryVisitPayload | null,
  read: ChartVisitPayload | null,
  absenceKnown: boolean,
  timeZone: string,
  today: string,
): string | null {
  if (summaryVisit === null && read === null && !absenceKnown) return null;
  return visitChipText(summaryVisit, read, timeZone, today);
}

export function visitChipText(
  summaryVisit: SummaryVisitPayload | null,
  read: ChartVisitPayload | null,
  timeZone: string,
  today: string,
): string {
  if (summaryVisit === null) return visitText(null, read, timeZone, today);
  return [timeText(summaryVisit.starts_local, today), summaryVisit.provider ?? ''].filter((part) => part !== '').join(' · ');
}

export function visitChipShort(
  summaryVisit: SummaryVisitPayload | null,
  read: ChartVisitPayload | null,
  timeZone: string,
  today: string,
): string {
  if (summaryVisit !== null) return timeText(summaryVisit.starts_local, today);
  if (read === null) return visitText(null, null, timeZone, today);
  const segments = read.provider_segments;
  if (segments.length === 0) return 'Visit today';
  const starts = segments.map((segment) => segment.starts_local).sort()[0];
  return timeText(starts, today);
}

export function visitText(
  summaryVisit: SummaryVisitPayload | null,
  read: ChartVisitPayload | null,
  timeZone: string,
  today: string,
): string {
  if (summaryVisit !== null) return summaryVisitText(summaryVisit, timeZone, today);
  if (read !== null) return readVisitText(read, timeZone, today);
  return NO_VISIT_TODAY;
}

function allergyChips(history: MedicalHistoryPayload | null, headerAlerts: readonly string[]): BannerChip[] {
  if (history === null) {
    return headerAlerts.map((text, index) => ({ key: `alert-${index}`, kind: 'alert', text, short: text, testid: 'banner-allergy' }));
  }
  if (history.allergy_status === 'unknown_history') {
    return [{ key: 'allergies-unknown', kind: 'alert-unknown', text: ALLERGIES_NOT_ASKED, short: ALLERGIES_NOT_ASKED, testid: 'banner-allergy-unknown' }];
  }
  return activeEntries(history.allergies).map((entry) => ({
    key: `allergy-${entry.id}`,
    kind: 'alert',
    text: entryText(entry),
    short: entry.name,
    testid: 'banner-allergy',
  }));
}

function premedChip(entry: HistoryEntryPayload, history: MedicalHistoryPayload, timeZone: string): BannerChip {
  const taken = history.premed_taken_today;
  if (taken === null) {
    const text = flagText(entry);
    return {
      key: `flag-${entry.id}`,
      kind: 'alert',
      text,
      short: alertFlagLabel(entry.name),
      testid: 'banner-premed',
      title: `Recorded by ${entry.recorded_by}`,
    };
  }
  const text = `Premed taken ${clockAt(timeZone, taken.recorded_at)}`;
  return {
    key: `flag-${entry.id}`,
    kind: 'status',
    text,
    short: text,
    testid: 'banner-premed-taken',
    title: `${flagText(entry)} · taken by ${taken.user_name}`,
  };
}

function alertFlagChips(history: MedicalHistoryPayload | null, timeZone: string): BannerChip[] {
  if (history === null) return [];
  return alertFlags(history.risk_flags).map((entry) =>
    entry.name === PREMEDICATION
      ? premedChip(entry, history, timeZone)
      : {
          key: `flag-${entry.id}`,
          kind: 'alert',
          text: flagText(entry),
          short: alertFlagLabel(entry.name),
          testid: `banner-flag-${entry.name.replaceAll('_', '-')}`,
          title: `Recorded by ${entry.recorded_by}`,
        },
  );
}

function asaChips(history: MedicalHistoryPayload | null): BannerChip[] {
  if (history === null) return [];
  return activeFlags(history.risk_flags)
    .filter((entry) => entry.name === ASA)
    .map((entry) => {
      const text = flagText(entry);
      return {
        key: `flag-${entry.id}`,
        kind: asaNeedsWarning(entry) ? 'warning' : 'status',
        text,
        short: text,
        testid: 'banner-asa',
        title: `Recorded by ${entry.recorded_by}`,
      };
    });
}

function bloodPressureChips(history: MedicalHistoryPayload | null, today: string, timeZone: string): BannerChip[] {
  const vital = history === null ? null : latestVital(history.vitals);
  if (vital === null || vital.recorded_on !== today) return [];
  const pulse = vital.detail === null ? [] : [`pulse ${vital.detail}`];
  const text = `BP ${vital.name}`;
  return [
    {
      key: `vital-${vital.id}`,
      kind: bloodPressureNeedsWarning(vital) ? 'warning' : 'status',
      text,
      short: text,
      testid: 'banner-bp',
      title: [...pulse, clockAt(timeZone, vital.recorded_at), `recorded by ${vital.recorded_by}`].join(' · '),
    },
  ];
}

function reviewChip(history: MedicalHistoryPayload | null): BannerChip[] {
  if (history === null || history.last_review !== null) return [];
  return [{ key: 'review', kind: 'warning', text: HISTORY_NOT_REVIEWED, short: HISTORY_NOT_REVIEWED, testid: 'banner-review' }];
}

function interpreterChip(summary: ChartSummaryPayload | null): BannerChip[] {
  const identity = summary?.identity ?? null;
  if (identity === null || !identity.interpreter_needed || identity.language === null) return [];
  const text = `Interpreter${PART_SEPARATOR}${languageName(identity.language)}`;
  return [
    {
      key: 'interpreter',
      kind: 'warning',
      text,
      short: text,
      testid: 'banner-interpreter',
    },
  ];
}

function labChip(summary: ChartSummaryPayload | null, today: string): BannerChip[] {
  const groups = labGroups(summary?.lab_cases ?? []);
  const overdue = groups.filter((group) => group.overdue);
  const chips: BannerChip[] = [];
  if (overdue.length > 0) {
    const title = overdue.map((group) => overdueDetail(group, today)).join('; ');
    chips.push({ key: 'lab', kind: 'warning', text: LAB_NOT_BACK, short: LAB_NOT_BACK, testid: 'banner-lab', title });
  }
  const dueToday = (summary?.lab_cases ?? []).filter(
    (entry) => entry.stage !== 'received' && !entry.overdue && entry.visit_date === today,
  );
  if (dueToday.length > 0) {
    chips.push({
      key: 'lab-today',
      kind: 'warning',
      text: 'Lab due today',
      short: 'Lab today',
      testid: 'banner-lab-today',
      title: dueToday.map((entry) => `${entry.lab_name} (${entry.stage})`).join('; '),
    });
  }
  return chips;
}

function unsignedHistoryChip(history: MedicalHistoryPayload | null): BannerChip[] {
  if (
    history === null ||
    history.last_review === null ||
    !Array.isArray(history.acknowledgments) ||
    history.acknowledgments.length > 0
  ) {
    return [];
  }
  return [
    {
      key: 'history-unsigned',
      kind: 'warning',
      text: 'History unsigned',
      short: 'History unsigned',
      testid: 'banner-history-unsigned',
    },
  ];
}

function unsignedNotesChip(notes: readonly ChartNotePayload[] | null | undefined): BannerChip[] {
  if (notes == null) return [];
  const count = notes.filter((note) => note.signed === null).length;
  if (count === 0) return [];
  const text = count === 1 ? '1 unsigned note' : `${count} unsigned notes`;
  return [
    {
      key: 'unsigned-notes',
      kind: 'warning',
      text,
      short: `${count} unsigned`,
      testid: 'banner-unsigned-notes',
    },
  ];
}

function formsChip(summary: ChartSummaryPayload | null): BannerChip[] {
  const missing = summary?.missing_forms_count ?? null;
  if (missing === null || missing <= 0) return [];
  const text = `Forms missing${PART_SEPARATOR}${missing}`;
  return [{ key: 'forms', kind: 'warning', text, short: text, testid: 'banner-forms-missing' }];
}

export function recallDay(due: string, today: string): string {
  const text = shortDate(due);
  return due.slice(0, 4) === today.slice(0, 4) ? text.slice(0, text.lastIndexOf(',')) : text;
}

export function bannerChips(input: {
  history: MedicalHistoryPayload | null;
  headerAlerts: readonly string[];
  summary: ChartSummaryPayload | null;
  notes?: readonly ChartNotePayload[] | null;
  today: string;
  timeZone: string;
}): BannerChip[] {
  const chips = [
    ...interpreterChip(input.summary),
    ...allergyChips(input.history, input.headerAlerts),
    ...alertFlagChips(input.history, input.timeZone),
    ...reviewChip(input.history),
    ...unsignedHistoryChip(input.history),
    ...unsignedNotesChip(input.notes),
    ...asaChips(input.history),
    ...labChip(input.summary, input.today),
    ...bloodPressureChips(input.history, input.today, input.timeZone),
    ...formsChip(input.summary),
  ];
  return chips.filter((chip) => chip.kind !== 'status')
    .map((chip, index) => ({ chip, index }))
    .sort((left, right) => KIND_ORDER[left.chip.kind] - KIND_ORDER[right.chip.kind] || left.index - right.index)
    .map(({ chip }) => chip);
}

export function chipsThatFit(widths: readonly number[], gap: number, room: number): number {
  let used = 0;
  for (const [index, width] of widths.entries()) {
    used += width + (index === 0 ? 0 : gap);
    if (used > room) return index;
  }
  return widths.length;
}

export function rowWidth(widths: readonly number[], gap: number): number {
  if (widths.length === 0) return 0;
  return widths.reduce((sum, width) => sum + width, 0) + gap * (widths.length - 1);
}

export type AlertFit = {
  form: Array<'full' | 'short'>;
  limits: Array<number | null>;
  rowOne: number[];
  rowTwo: number[];
};

export function fitAlertRow(
  fullWidths: readonly number[],
  shortWidths: readonly number[],
  shrinkable: readonly boolean[],
  gap: number,
  room: number,
  minimum = ALERT_SHORT_MINIMUM,
): AlertFit {
  const form: Array<'full' | 'short'> = fullWidths.map(() => 'full');
  const limits: Array<number | null> = fullWidths.map(() => null);
  for (let index = 0; index < form.length; index += 1) {
    if (shrinkable[index] && shortWidths[index] === fullWidths[index]) form[index] = 'short';
  }
  const shownWidth = (index: number): number => {
    if (!shrinkable[index] || form[index] === 'full') return fullWidths[index];
    return limits[index] ?? shortWidths[index];
  };
  const current = (): number[] => fullWidths.map((_, index) => shownWidth(index));
  while (rowWidth(current(), gap) > room) {
    let pick = -1;
    let widest = -1;
    for (let index = 0; index < form.length; index += 1) {
      if (!shrinkable[index] || form[index] !== 'full' || shortWidths[index] >= fullWidths[index]) continue;
      if (fullWidths[index] > widest) {
        widest = fullWidths[index];
        pick = index;
      }
    }
    if (pick < 0) break;
    form[pick] = 'short';
  }
  while (rowWidth(current(), gap) > room) {
    let pick = -1;
    let widest = minimum;
    for (let index = 0; index < form.length; index += 1) {
      if (!shrinkable[index] || form[index] !== 'short' || shortWidths[index] <= minimum) continue;
      const shown = limits[index] ?? shortWidths[index];
      if (shown <= minimum) continue;
      if (shown > widest) {
        widest = shown;
        pick = index;
      }
    }
    if (pick < 0) break;
    const shown = limits[pick] ?? shortWidths[pick];
    const overflow = rowWidth(current(), gap) - room;
    const drop = Math.min(shown - minimum, Math.ceil(overflow));
    if (drop <= 0) break;
    limits[pick] = shown - drop;
  }
  const alerts: number[] = [];
  const warnings: number[] = [];
  shrinkable.forEach((flag, index) => {
    if (flag) alerts.push(index);
    else warnings.push(index);
  });
  const finish = (rowOne: number[], rowTwo: number[]): AlertFit => {
    const onOne = new Set(rowOne);
    return {
      form: form.map((mode, index) => (onOne.has(index) ? mode : 'full')),
      limits: limits.map((limit, index) => (onOne.has(index) ? limit : null)),
      rowOne,
      rowTwo,
    };
  };
  const display = current();
  if (rowWidth(display, gap) <= room) return finish(display.map((_, index) => index), []);
  const alertWidths = alerts.map((index) => display[index]);
  if (rowWidth(alertWidths, gap) <= room) {
    const used = rowWidth(alertWidths, gap);
    const warningRoom = alerts.length === 0 ? room : room - used - gap;
    const fit = chipsThatFit(
      warnings.map((index) => display[index]),
      gap,
      Math.max(0, warningRoom),
    );
    return finish([...alerts, ...warnings.slice(0, fit)], warnings.slice(fit));
  }
  const fit = chipsThatFit(alertWidths, gap, room);
  return finish(alerts.slice(0, fit), [...alerts.slice(fit), ...warnings]);
}

export function chipTitle(chip: BannerChip): string | undefined {
  if (chip.kind !== 'alert' && chip.kind !== 'alert-unknown') return chip.title;
  if (chip.title === undefined || chip.title === '' || chip.title === chip.text) return chip.text;
  if (chip.title.includes(chip.text)) return chip.title;
  return `${chip.text} · ${chip.title}`;
}
