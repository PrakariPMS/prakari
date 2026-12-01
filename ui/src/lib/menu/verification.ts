import type {
  CoveragePayload,
  RecordVerificationRequest,
  RegistrationPayload,
  VerificationOutcomePayload,
  VerificationRecordedPayload,
  VerificationSourcePayload,
} from '../api/types.ts';
import { shortDate } from '../time.ts';
import { MenuCancel } from './controller.ts';
import type { MenuController, MenuSurface } from './controller.ts';
import { formatCents } from './ledger.ts';
import type { SelectOption } from './model.ts';
import { ask, confirm, NoteRefused } from './notes.ts';

export class VerificationRefused extends NoteRefused {
  constructor(message: string) {
    super(message);
    this.name = 'VerificationRefused';
  }
}

export const NO_COVERAGE_ON_FILE = 'No insurance coverage on file.';
export const PROMPT_COVERAGE = 'Coverage to verify';
export const PROMPT_OUTCOME = 'Verification outcome';
export const PROMPT_VERIFIED_ON = 'Verified on';
export const PROMPT_TERMINATED_ON = 'Termination date (coverage ends the next day)';
export const PROMPT_SOURCE = 'Source';
export const PROMPT_REFERENCE = 'Reference or rep name (Enter to skip)';
export const PROMPT_MAX_REMAINING = 'Annual maximum remaining (Enter to skip)';
export const PROMPT_DEDUCTIBLE_REMAINING = 'Deductible remaining (Enter to skip)';
export const PROMPT_CONFIRM = 'Record verification';

const SEPARATOR = ' · ';
const OPTION_KEYS = 9;

const OUTCOME_LABEL: Readonly<Record<VerificationOutcomePayload, string>> = {
  benefits_confirmed: 'benefits confirmed',
  benefits_not_confirmed: 'benefits not confirmed',
  terminated: 'terminated',
};

const SOURCE_LABEL: Readonly<Record<VerificationSourcePayload, string>> = {
  phone: 'phone',
  portal: 'portal',
};

export type VerificationFlow = {
  menu: Pick<MenuController, 'select' | 'input' | 'typed'> & Pick<MenuSurface, 'wait'>;
  patientName: string;
  today: string;
  coverageId?: string;
  registration(): Promise<RegistrationPayload>;
  record(coverageId: string, body: RecordVerificationRequest): Promise<VerificationRecordedPayload>;
  newKey(): string;
};

function isActiveOn(coverage: Pick<CoveragePayload, 'effective_from' | 'effective_to'>, day: string): boolean {
  return coverage.effective_from <= day && (coverage.effective_to === null || day < coverage.effective_to);
}

function isUpcomingOn(coverage: Pick<CoveragePayload, 'effective_from' | 'effective_to'>, day: string): boolean {
  return coverage.effective_from > day && (coverage.effective_to === null || day < coverage.effective_to);
}

export function orderCoverages(coverages: readonly CoveragePayload[], today: string): CoveragePayload[] {
  const active: CoveragePayload[] = [];
  const upcoming: CoveragePayload[] = [];
  const ended: CoveragePayload[] = [];
  for (const coverage of coverages) {
    if (isActiveOn(coverage, today)) active.push(coverage);
    else if (isUpcomingOn(coverage, today)) upcoming.push(coverage);
    else ended.push(coverage);
  }
  return [...active, ...upcoming, ...ended];
}

export function coverageOptionLabel(coverage: CoveragePayload, today: string): string {
  const parts = [coverage.carrier_name, coverage.plan_name, coverage.ordinal];
  if (coverage.member_id !== null && coverage.member_id !== '') parts.push(`Member ${coverage.member_id}`);
  if (coverage.effective_to !== null && today >= coverage.effective_to) {
    parts.push(`ended ${coverage.effective_to}`);
  } else if (coverage.effective_from > today) {
    parts.push(`starts ${coverage.effective_from}`);
  } else {
    parts.push(`active from ${coverage.effective_from}`);
  }
  return parts.join(SEPARATOR);
}

export function coverageOptions(coverages: readonly CoveragePayload[], today: string): SelectOption[] {
  return coverages.map((coverage, index) => ({
    id: coverage.coverage_id,
    label: coverageOptionLabel(coverage, today),
    glyph: 'check',
    ...(index < OPTION_KEYS ? { key: String(index + 1) } : {}),
  }));
}

export function outcomeOptions(): SelectOption[] {
  return [
    { id: 'benefits_confirmed', label: 'Benefits confirmed', key: 'c', glyph: 'check' },
    { id: 'benefits_not_confirmed', label: 'Benefits not confirmed', key: 'u', glyph: 'check' },
    { id: 'terminated', label: 'Terminated', key: 't', glyph: 'x' },
  ];
}

export function sourceOptions(): SelectOption[] {
  return [
    { id: 'phone', label: 'Phone', key: 'p', glyph: 'check' },
    { id: 'portal', label: 'Portal', key: 'o', glyph: 'check' },
  ];
}

export function verificationConfirmSentence(input: {
  patientName: string;
  coverage: Pick<CoveragePayload, 'carrier_name' | 'plan_name'>;
  outcome: VerificationOutcomePayload;
  verifiedOn: string;
  terminatedOn: string | null;
  source: VerificationSourcePayload;
  reference: string | null;
  annualMaxRemainingCents: number | null;
  deductibleRemainingCents: number | null;
}): string {
  const parts = [
    `Record ${OUTCOME_LABEL[input.outcome]} for ${input.patientName}`,
    `${input.coverage.carrier_name}${SEPARATOR}${input.coverage.plan_name}`,
    `verified ${input.verifiedOn}`,
  ];
  if (input.terminatedOn !== null) {
    parts.push(`terminated ${input.terminatedOn} (coverage ends next day)`);
  }
  if (input.annualMaxRemainingCents !== null) {
    parts.push(`annual maximum remaining ${formatCents(input.annualMaxRemainingCents)}`);
  }
  if (input.deductibleRemainingCents !== null) {
    parts.push(`deductible remaining ${formatCents(input.deductibleRemainingCents)}`);
  }
  parts.push(SOURCE_LABEL[input.source]);
  if (input.reference !== null) parts.push(`ref ${input.reference}`);
  return `${parts.join(SEPARATOR)}?`;
}

export function recordedVerificationNotice(patientName: string): string {
  return `Recorded verification for ${patientName}.`;
}

async function typedCents(flow: VerificationFlow, prompt: string): Promise<number | null> {
  const typed = await flow.menu.typed(prompt, { kind: 'money', optional: true });
  return typed === null ? null : Number(typed);
}

export async function runVerifyCoverage(flow: VerificationFlow): Promise<string> {
  const registration = await flow.menu.wait(flow.registration());
  if (registration.coverage.length === 0) throw new VerificationRefused(NO_COVERAGE_ON_FILE);
  const ordered = orderCoverages(registration.coverage, flow.today);
  const coverageId =
    flow.coverageId !== undefined
      ? flow.coverageId
      : await ask(flow, coverageOptions(ordered, flow.today), PROMPT_COVERAGE);
  const coverage = ordered.find((item) => item.coverage_id === coverageId);
  if (coverage === undefined) throw new MenuCancel();
  const outcome = (await ask(flow, outcomeOptions(), PROMPT_OUTCOME)) as VerificationOutcomePayload;
  const typedVerified = await flow.menu.typed(PROMPT_VERIFIED_ON, {
    kind: 'date',
    today: flow.today,
    optional: true,
    blankHint: `Press Enter for ${shortDate(flow.today)}.`,
  });
  const verifiedOn = typedVerified ?? flow.today;
  const terminatedOn =
    outcome === 'terminated' ? await flow.menu.typed(PROMPT_TERMINATED_ON, { kind: 'date', today: flow.today }) : null;
  const annualMaxRemainingCents =
    outcome === 'benefits_confirmed' ? await typedCents(flow, PROMPT_MAX_REMAINING) : null;
  const deductibleRemainingCents =
    outcome === 'benefits_confirmed' ? await typedCents(flow, PROMPT_DEDUCTIBLE_REMAINING) : null;
  const source = (await ask(flow, sourceOptions(), PROMPT_SOURCE)) as VerificationSourcePayload;
  const referenceText = (await flow.menu.input(PROMPT_REFERENCE)).trim();
  const reference = referenceText === '' ? null : referenceText;
  await confirm(
    flow,
    PROMPT_CONFIRM,
    verificationConfirmSentence({
      patientName: flow.patientName,
      coverage,
      outcome,
      verifiedOn,
      terminatedOn,
      source,
      reference,
      annualMaxRemainingCents,
      deductibleRemainingCents,
    }),
  );
  await flow.record(coverage.coverage_id, {
    idempotency_key: flow.newKey(),
    outcome,
    verified_on: verifiedOn,
    terminated_on: terminatedOn,
    source,
    reference,
    annual_max_remaining_cents: annualMaxRemainingCents,
    deductible_remaining_cents: deductibleRemainingCents,
  });
  return recordedVerificationNotice(flow.patientName);
}
