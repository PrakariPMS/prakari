import type { PerioExamPayload } from '../api/types.ts';
import { perioCoverageLabel } from '../labels.ts';
import { localDateTime, shortDate } from '../time.ts';
import { PERIO_CAL_FORMULA, UNDER_THRESHOLD_MARK } from './perioGrid.ts';
import { romanStage } from './perioSummary.ts';

export const NO_EXAM_TO_PRINT = 'No perio exam to print.';
export const EXAM_IN_ERROR_NOT_PRINTED = 'This exam was entered in error and is not printed.';
export const READINGS_BEING_SAVED = 'Wait for the readings to be saved.';

const SEPARATOR = ' · ';
const TENTHS_PER_PERCENT = 10;
const EARLIER_EXAM = 'an earlier exam';

export type ReportContext = {
  patientName: string;
  birthDate: string | null;
  chartNumber: string | null;
  today: string;
  timeZone: string;
};

export function printRefusal(exam: PerioExamPayload | null, heldSentence: string, sending: boolean): string | null {
  if (exam === null) return NO_EXAM_TO_PRINT;
  if (exam.status === 'entered_in_error') return EXAM_IN_ERROR_NOT_PRINTED;
  if (heldSentence !== '') return heldSentence;
  if (sending) return READINGS_BEING_SAVED;
  return null;
}

function carriedSource(exam: PerioExamPayload): string {
  return exam.carried_from === null ? EARLIER_EXAM : `the ${shortDate(exam.carried_from.exam_on)} exam`;
}

function patientLine(context: ReportContext): string {
  const born = context.birthDate === null ? [] : [`born ${shortDate(context.birthDate)}`];
  const chart = context.chartNumber === null ? [] : [`chart ${context.chartNumber}`];
  return [context.patientName, ...born, ...chart].join(SEPARATOR);
}

function examLine(exam: PerioExamPayload, timeZone: string): string {
  const heading = `Exam ${shortDate(exam.exam_on)}`;
  if (exam.status !== 'finished' || exam.finished_at === null) return `${heading}${SEPARATOR}In progress`;
  const finished = `Finished ${shortDate(localDateTime(timeZone, exam.finished_at).slice(0, 10))}`;
  const incomplete = exam.coverage === 'partial' ? `${SEPARATOR}incomplete` : '';
  return `${heading}${SEPARATOR}${finished}${incomplete}`;
}

function bleedingLine(exam: PerioExamPayload): string {
  const tenths = exam.bleeding_pct_tenths;
  if (tenths === null) return 'Bleeding on probing — (no site assessed)';
  const percent = `${Math.trunc(tenths / TENTHS_PER_PERCENT)}.${tenths % TENTHS_PER_PERCENT}%`;
  return `Bleeding on probing ${percent} of probed sites (${exam.bleeding_sites} of ${exam.sites_assessed})`;
}

function carriedLine(exam: PerioExamPayload): string {
  const shows = exam.sites_carried === 1 ? 'site shows' : 'sites show';
  return `${exam.sites_carried} ${shows} values carried from ${carriedSource(exam)}, not remeasured`;
}

function stagingLine(exam: PerioExamPayload): string | null {
  const parts = [
    ...(exam.stage === null ? [] : [`Stage ${romanStage(exam.stage)}`]),
    ...(exam.grade === null ? [] : [`Grade ${exam.grade}`]),
    ...(exam.bone_loss_pct === null ? [] : [`bone loss ${exam.bone_loss_pct}%`]),
  ];
  return parts.length === 0 ? null : parts.join(SEPARATOR);
}

function absentLine(exam: PerioExamPayload): string[] {
  if (exam.absent_teeth.length === 0) return [];
  const teeth = exam.absent_teeth.map((tooth) => `#${tooth}`).join(', ');
  return [`No readings on the exam date (missing, unerupted or pontic): ${teeth}`];
}

export function comparisonReportHeader(exam: PerioExamPayload, previousOn: string, context: ReportContext): string[] {
  const lines = reportHeader(exam, context);
  const shown = `Exam ${shortDate(exam.exam_on)}`;
  const compared = `Exam ${shortDate(exam.exam_on)} compared with ${shortDate(previousOn)}`;
  return lines.map((line) => (line.startsWith(shown) ? compared + line.slice(shown.length) : line));
}

export function reportHeader(exam: PerioExamPayload, context: ReportContext): string[] {
  const staging = stagingLine(exam);
  return [
    'Periodontal exam report',
    patientLine(context),
    examLine(exam, context.timeZone),
    `Coverage: ${exam.sites_assessed}/${exam.sites_eligible} sites assessed${SEPARATOR}${perioCoverageLabel(exam.coverage)}`,
    bleedingLine(exam),
    ...absentLine(exam),
    ...(exam.recorded_by.length === 0 ? [] : [`Recorded by ${exam.recorded_by.join(', ')}`]),
    ...(exam.sites_carried === 0 ? [] : [carriedLine(exam)]),
    ...(staging === null ? [] : [staging]),
    `Printed ${shortDate(context.today)}${SEPARATOR}measurements in mm`,
  ];
}

export function reportLegend(exam: PerioExamPayload): string[] {
  const carried = `Italic underlined = carried from ${carriedSource(exam)}, not remeasured. Hollow dot = carried bleeding. Carried values are not counted as assessed.`;
  return [
    'Under each row of sites: Rec mm, then CAL mm.',
    PERIO_CAL_FORMULA,
    `${UNDER_THRESHOLD_MARK} = assessed, exact depth not recorded (under threshold protocol). Blank = not measured. ! = depth and recession inconsistent, no CAL.`,
    'Filled dot = bleeding. Square = suppuration. Small digit lower left = furcation 0–3. Digit under the tooth number = mobility 0–3.',
    'Bold = 4–5 mm. Bold in a heavy box = 6 mm or more.',
    ...(exam.sites_carried === 0 ? [] : [carried]),
    'Struck column = no readings on the exam date.',
  ];
}
