import type {
  AccumulatorCorrectionPayload,
  AccumulatorScopePayload,
  AnnualMaxSourcePayload,
  ChartEstimatePayload,
  CorrectAccumulatorRequest,
  CoverageOrdinalPayload,
  EstimateCoveragePayload,
  EstimateLinePayload,
} from '../api/types.ts';
import { clockAt, localDateTime, shortDate } from '../time.ts';
import { MenuCancel } from './controller.ts';
import type { MenuController } from './controller.ts';
import { NO_VALUE, formatCents } from './ledger.ts';
import type { CurrentPatient, SelectOption } from './model.ts';
import { NoteRefused, ask, confirm } from './notes.ts';

export class EstimateRefused extends NoteRefused {
  constructor(message: string) {
    super(message);
    this.name = 'EstimateRefused';
  }
}

export const ESTIMATE_DISCLAIMER = 'Insurance coverage is an estimate, not a guarantee of payment.';
export const NO_ESTIMATE_ITEMS = 'No open treatment plan items.';
export const UNCONFIRMED_BENEFITS_WARNING =
  'Benefits not confirmed — verify eligibility before finalizing this estimate.';
export const PROMPT_PRINT_ESTIMATE = 'Print estimate';
export const UNCONFIRMED_PRINT_CONFIRM = 'Benefits are not confirmed for this estimate. Print anyway?';
export const NO_ANNUAL_MAX_COVERAGE = 'No active coverage with an annual maximum on file.';
export const ACCUMULATOR_SOURCE_REQUIRED = 'Enter the source for this correction.';
export const PROMPT_ACCUMULATOR_COVERAGE = 'Coverage to correct';
export const PROMPT_ACCUMULATOR_SCOPE = 'Annual max scope';
export const PROMPT_ACCUMULATOR_USED = 'Annual max used amount';
export const PROMPT_ACCUMULATOR_SOURCE = 'Correction source (for example, EOB number)';
export const PROMPT_CORRECT_MAX_CONFIRM = 'Correct annual max';

const OPTION_KEYS = 9;

const ORDINAL_LABEL: Readonly<Record<CoverageOrdinalPayload, string>> = {
  primary: 'Primary',
  secondary: 'Secondary',
};

export type EstimateView = {
  patient: CurrentPatient;
  estimate: ChartEstimatePayload;
  timeZone: string;
};

export type EstimateCoverageView = {
  id: string;
  text: string;
  annualMax: string | null;
  familyAnnualMax: string | null;
};

export type EstimateRowView = {
  id: string;
  procedure: string;
  fee: string;
  allowed: string;
  writeoff: string;
  insurer: string;
  patient: string;
};

export type EstimatePhaseView = {
  phase: number;
  heading: string;
  rows: EstimateRowView[];
};

export type EstimateTotalsView = {
  fee: string;
  allowed: string;
  writeoff: string;
  insurer: string;
  patient: string;
};

export type CorrectAnnualMaxFlow = {
  menu: Pick<MenuController, 'select' | 'input' | 'typed'>;
  coverages: readonly EstimateCoveragePayload[];
  correct(coverageId: string, body: CorrectAccumulatorRequest): Promise<AccumulatorCorrectionPayload>;
  newKey(): string;
};

function formatMoney(cents: number | null): string {
  return cents === null ? NO_VALUE : formatCents(cents);
}

function targetText(target: string | null): string {
  if (target === null || target === '') return '';
  return /^\d+$/.test(target) ? `#${target}` : target;
}

export function procedureLabel(line: Pick<EstimateLinePayload, 'code' | 'target' | 'label'>): string {
  return [line.code, targetText(line.target), line.label].filter((part) => part !== '').join(' · ');
}

export function coverageVerificationLabel(
  coverage: Pick<EstimateCoveragePayload, 'verified_on' | 'verification_outcome'>,
): string {
  if (coverage.verification_outcome === null || coverage.verified_on === null) return 'Not verified';
  if (coverage.verification_outcome === 'benefits_confirmed') return `Verified ${coverage.verified_on}`;
  if (coverage.verification_outcome === 'benefits_not_confirmed') {
    return `Benefits not confirmed (${coverage.verified_on})`;
  }
  return `Terminated ${coverage.verified_on}`;
}

export function coverageLine(coverage: EstimateCoveragePayload): string {
  const dhmo: string[] = [];
  if (coverage.plan_kind === 'dhmo') {
    if (!coverage.plan_name.toUpperCase().includes('DHMO')) dhmo.push('DHMO');
    if (coverage.monthly_capitation_cents !== null) {
      dhmo.push(`capitation ${formatCents(coverage.monthly_capitation_cents)}/mo`);
    }
  }
  const member = coverage.member_id !== null && coverage.member_id !== '' ? [`Member ${coverage.member_id}`] : [];
  const network = coverage.in_network ? [] : ['Out of network'];
  return [
    ORDINAL_LABEL[coverage.ordinal],
    coverage.carrier_name,
    coverage.plan_name,
    ...dhmo,
    ...member,
    ...network,
    coverageVerificationLabel(coverage),
  ].join(' · ');
}

export function annualMaxSourceLabel(
  source: AnnualMaxSourcePayload | null,
  detail: string | null,
): string {
  if (source === 'payer') return '(from payer)';
  if (source === 'eob_correction') {
    return detail !== null && detail !== '' ? `(corrected from EOB: ${detail})` : '(corrected from EOB)';
  }
  return '(from practice records)';
}

function familyIsBinding(coverage: EstimateCoveragePayload): boolean {
  if (coverage.family_annual_max_remaining_cents === null) return false;
  if (coverage.annual_max_remaining_cents === null) return true;
  return coverage.family_annual_max_remaining_cents < coverage.annual_max_remaining_cents;
}

export function annualMaxLine(coverage: EstimateCoveragePayload): string | null {
  if (coverage.annual_max_remaining_cents === null) return null;
  if (familyIsBinding(coverage)) {
    return `Annual max remaining ${formatCents(coverage.annual_max_remaining_cents)}`;
  }
  const suffix = annualMaxSourceLabel(coverage.annual_max_source, coverage.annual_max_source_detail);
  return `Annual max remaining ${formatCents(coverage.annual_max_remaining_cents)} ${suffix}`;
}

export function familyAnnualMaxLine(coverage: EstimateCoveragePayload): string | null {
  if (coverage.family_annual_max_remaining_cents === null) return null;
  if (familyIsBinding(coverage) && coverage.annual_max_source !== null) {
    const suffix = annualMaxSourceLabel(coverage.annual_max_source, coverage.annual_max_source_detail);
    return `Family annual max remaining ${formatCents(coverage.family_annual_max_remaining_cents)} ${suffix}`;
  }
  return `Family annual max remaining ${formatCents(coverage.family_annual_max_remaining_cents)}`;
}

export function hasUnconfirmedCoverage(
  coverages: readonly Pick<EstimateCoveragePayload, 'verification_outcome'>[],
): boolean {
  return coverages.some((coverage) => coverage.verification_outcome !== 'benefits_confirmed');
}

export function estimateBasisNotes(lines: readonly Pick<EstimateLinePayload, 'basis'>[]): string[] {
  const seen = new Set<string>();
  const notes: string[] = [];
  for (const line of lines) {
    if (line.basis === null || seen.has(line.basis.note)) continue;
    seen.add(line.basis.note);
    notes.push(line.basis.note);
  }
  return notes;
}

export function estimateCoverages(coverages: readonly EstimateCoveragePayload[]): EstimateCoverageView[] {
  return coverages.map((coverage) => ({
    id: coverage.coverage_id,
    text: coverageLine(coverage),
    annualMax: annualMaxLine(coverage),
    familyAnnualMax: familyAnnualMaxLine(coverage),
  }));
}

export function calculatedLine(calculatedAt: string, timeZone: string): string {
  const day = localDateTime(timeZone, calculatedAt).slice(0, 10);
  return `Calculated ${shortDate(day)} ${clockAt(timeZone, calculatedAt)}`;
}

export function estimatePhases(lines: readonly EstimateLinePayload[]): EstimatePhaseView[] {
  const groups = new Map<number, EstimateRowView[]>();
  for (const line of lines) {
    const bucket = groups.get(line.phase) ?? [];
    bucket.push({
      id: line.plan_item_id,
      procedure: procedureLabel(line),
      fee: formatMoney(line.fee_cents),
      allowed: formatMoney(line.allowed_cents),
      writeoff: formatMoney(line.writeoff_cents),
      insurer: formatMoney(line.insurer_cents),
      patient: formatMoney(line.patient_cents),
    });
    groups.set(line.phase, bucket);
  }
  return [...groups.entries()]
    .sort(([left], [right]) => left - right)
    .map(([phase, rows]) => ({ phase, heading: `Phase ${phase}`, rows }));
}

function allowedTotalCents(estimate: ChartEstimatePayload): number | null {
  if (estimate.totals.writeoff_cents === null) return null;
  let total = 0;
  for (const line of estimate.lines) {
    if (line.allowed_cents === null) return null;
    total += line.allowed_cents;
  }
  return total;
}

export function estimateTotals(estimate: ChartEstimatePayload): EstimateTotalsView {
  return {
    fee: formatCents(estimate.totals.fee_cents),
    allowed: formatMoney(allowedTotalCents(estimate)),
    writeoff: formatMoney(estimate.totals.writeoff_cents),
    insurer: formatMoney(estimate.totals.insurer_cents),
    patient: formatMoney(estimate.totals.patient_cents),
  };
}

function accumulatorCoverages(coverages: readonly EstimateCoveragePayload[]): EstimateCoveragePayload[] {
  return coverages.filter(
    (coverage) =>
      coverage.annual_max_remaining_cents !== null || coverage.family_annual_max_cents !== null,
  );
}

function scopeOptions(): SelectOption[] {
  return [
    { id: 'patient', label: 'Patient', key: 'p', glyph: 'user' },
    { id: 'family', label: 'Family', key: 'f', glyph: 'rows' },
  ];
}

export function correctAnnualMaxConfirmSentence(
  scope: AccumulatorScopePayload,
  usedCents: number,
  source: string,
): string {
  const label = scope === 'family' ? 'family' : 'patient';
  return `Set ${label} annual max used to ${formatCents(usedCents)} from ${source}?`;
}

export async function runCorrectAnnualMax(flow: CorrectAnnualMaxFlow): Promise<string> {
  await Promise.resolve();
  const eligible = accumulatorCoverages(flow.coverages);
  if (eligible.length === 0) throw new EstimateRefused(NO_ANNUAL_MAX_COVERAGE);
  let coverage = eligible[0];
  if (eligible.length > 1) {
    const options: SelectOption[] = eligible.map((item, index) => ({
      id: item.coverage_id,
      label: `${ORDINAL_LABEL[item.ordinal]} · ${item.carrier_name} · ${item.plan_name}`,
      glyph: 'check',
      ...(index < OPTION_KEYS ? { key: String(index + 1) } : {}),
    }));
    const pickedId = await ask(flow, options, PROMPT_ACCUMULATOR_COVERAGE);
    const matched = eligible.find((item) => item.coverage_id === pickedId);
    if (matched === undefined) throw new MenuCancel();
    coverage = matched;
  }
  const hasPatient = coverage.annual_max_remaining_cents !== null;
  const hasFamily = coverage.family_annual_max_cents !== null;
  let scope: AccumulatorScopePayload;
  if (hasPatient && hasFamily) {
    scope = (await ask(flow, scopeOptions(), PROMPT_ACCUMULATOR_SCOPE)) as AccumulatorScopePayload;
  } else {
    scope = hasFamily ? 'family' : 'patient';
  }
  const typedUsed = await flow.menu.typed(PROMPT_ACCUMULATOR_USED, { kind: 'money' });
  const usedCents = Number(typedUsed);
  const source = (await flow.menu.input(PROMPT_ACCUMULATOR_SOURCE)).trim();
  if (source === '') throw new EstimateRefused(ACCUMULATOR_SOURCE_REQUIRED);
  await confirm(
    flow,
    PROMPT_CORRECT_MAX_CONFIRM,
    correctAnnualMaxConfirmSentence(scope, usedCents, source),
  );
  await flow.correct(coverage.coverage_id, {
    idempotency_key: flow.newKey(),
    scope,
    used_cents: usedCents,
    source,
  });
  const label = scope === 'family' ? 'family' : 'patient';
  return `Updated ${label} annual max used to ${formatCents(usedCents)} from ${source}.`;
}
