import type {
  ChartSummaryPayload,
  ClaimCoveragePayload,
  OpenPlannedItemPayload,
  PredeterminationItemResponseRequest,
  RecordPredeterminationRequest,
  SummaryPlanItemPayload,
  SummaryPredeterminationRequestPayload,
} from '../api/types.ts';
import { dollars } from '../chart/banner.ts';
import { dueDay } from '../chart/labCase.ts';
import { noChartText } from '../chart/noChart.ts';
import type { MenuController, MenuSurface } from './controller.ts';
import { formatCents } from './ledger.ts';
import type { SelectOption } from './model.ts';
import { ask, confirm, NoteRefused } from './notes.ts';

export class PredeterminationRefused extends NoteRefused {
  constructor(message: string) {
    super(message);
    this.name = 'PredeterminationRefused';
  }
}

export type PredeterminationFlow = {
  menu: Pick<MenuController, 'select' | 'input' | 'typed'> & Pick<MenuSurface, 'wait'>;
  chartId: string | null;
  patientName: string;
  today: string;
  coverages(): Promise<readonly ClaimCoveragePayload[]>;
  items(chartId: string): Promise<readonly OpenPlannedItemPayload[]>;
  summary?: (chartId: string) => Promise<ChartSummaryPayload>;
  record(body: RecordPredeterminationRequest): Promise<void>;
  newKey(): string;
};

export const PROMPT_REQUEST = 'Predetermination request';
export const PROMPT_COVERAGE = 'Coverage';
export const PROMPT_ITEMS = 'Items covered';
export const PROMPT_NUMBER = 'Predetermination number';
export const PROMPT_APPROVED = 'Approved amount';
export const PROMPT_PATIENT_PORTION = 'Patient portion';
export const PROMPT_COINSURANCE = 'Coinsurance %';
export const PROMPT_REDUCTION_REASON = 'Reduction reason';
export const PROMPT_EXPIRES = 'Expires on';
export const PROMPT_RECORD = 'Record predetermination';
export const NO_COVERAGE_IN_FORCE = 'No insurance coverage is in force.';
export const NOTHING_TO_COVER = 'There is no uncompleted plan item to cover.';
export const INVALID_COINSURANCE = 'Coinsurance must be between 0 and 100 percent.';

const SEPARATOR = ' · ';
const OPTION_KEYS = 9;
const OTHER_ITEMS = 'other-items';

export function defaultExpiryDate(today: string): string {
  const [year, month, day] = today.split('-').map(Number);
  const nextYear = year + 1;
  const maxDay = new Date(Date.UTC(nextYear, month, 0)).getUTCDate();
  const clamped = Math.min(day, maxDay);
  return `${String(nextYear).padStart(4, '0')}-${String(month).padStart(2, '0')}-${String(clamped).padStart(2, '0')}`;
}

function keyed(index: number): { key?: string } {
  return index < OPTION_KEYS ? { key: String(index + 1) } : {};
}

function coverageOptions(coverages: readonly ClaimCoveragePayload[]): SelectOption[] {
  return coverages.map((coverage, index) => ({
    id: coverage.coverage_id,
    label: [coverage.carrier, coverage.plan, coverage.ordinal, coverage.member_id ?? 'no member id'].join(SEPARATOR),
    glyph: 'check',
    ...keyed(index),
  }));
}

function requestOptions(requests: readonly SummaryPredeterminationRequestPayload[], today: string): SelectOption[] {
  return [
    ...requests.map((req, index) => ({
      id: req.id,
      label: [req.carrier, req.plan_name, formatCents(req.submitted_cents), `sent ${dueDay(req.sent_on, today)}`].join(
        SEPARATOR,
      ),
      glyph: 'check',
      ...keyed(index),
    })),
    { id: OTHER_ITEMS, label: 'Other plan items', key: 'o', glyph: 'rows' },
  ];
}

export function plannedItemName(item: OpenPlannedItemPayload): string {
  const where = item.target.tooth !== null ? `#${item.target.tooth}` : (item.target.region ?? '');
  return [where, item.label].filter((part) => part !== '').join(' ');
}

function summaryItemName(item: SummaryPlanItemPayload): string {
  const where = item.target !== null && /^\d+$/.test(item.target) ? `#${item.target}` : (item.target ?? '');
  return [where, item.code, item.label].filter((part) => part !== '').join(' ');
}

function itemOptions(items: readonly OpenPlannedItemPayload[]): SelectOption[] {
  return items.map((item, index) => ({
    id: item.plan_item_id,
    label: plannedItemName(item),
    glyph: 'rows',
    ...keyed(index),
  }));
}

async function askItems(flow: PredeterminationFlow, items: readonly OpenPlannedItemPayload[]): Promise<string[]> {
  const picked = await flow.menu.select(itemOptions(items), { multiple: true, prompt: PROMPT_ITEMS });
  return typeof picked === 'string' ? [picked] : [...picked];
}

export function recordSentence(
  flow: Pick<PredeterminationFlow, 'patientName' | 'today'>,
  number: string,
  count: number,
  approvedCents: number,
  expiresOn: string,
): string {
  const items = `${count} ${count === 1 ? 'item' : 'items'}`;
  const expiry = dueDay(expiresOn, flow.today);
  const named = number === '' ? 'with no number' : number;
  return `Record predetermination ${named} for ${flow.patientName}: ${items}, approved ${dollars(approvedCents)}, expires ${expiry}?`;
}

export function structuredRecordSentence(
  flow: Pick<PredeterminationFlow, 'patientName' | 'today'>,
  number: string,
  count: number,
  approvedCents: number,
  patientPortionCents: number,
  expiresOn: string,
): string {
  const items = `${count} ${count === 1 ? 'item' : 'items'}`;
  const expiry = dueDay(expiresOn, flow.today);
  const named = number === '' ? 'with no number' : number;
  return `Record predetermination ${named} for ${flow.patientName}: ${items}, approved ${formatCents(approvedCents)}, patient ${formatCents(patientPortionCents)}, expires ${expiry}?`;
}

async function askExpiry(flow: Pick<PredeterminationFlow, 'menu' | 'today'>): Promise<string> {
  const fallback = defaultExpiryDate(flow.today);
  const typed = await flow.menu.typed(PROMPT_EXPIRES, {
    kind: 'date',
    today: flow.today,
    optional: true,
    blankHint: `Leave blank for ${fallback} (+12 months)`,
  });
  return typed ?? fallback;
}

async function runStructuredForRequest(
  flow: PredeterminationFlow,
  req: SummaryPredeterminationRequestPayload,
  coverages: readonly ClaimCoveragePayload[],
  items: readonly OpenPlannedItemPayload[],
  summary: ChartSummaryPayload,
): Promise<string> {
  const matching = coverages.filter(
    (coverage) => coverage.carrier === req.carrier && coverage.plan === req.plan_name,
  );
  const coverageId =
    matching.length === 1 ? matching[0].coverage_id : await ask(flow, coverageOptions(coverages), PROMPT_COVERAGE);
  const number = (await flow.menu.input(PROMPT_NUMBER)).trim();
  const planItems = summary.plan?.items ?? [];
  const structuredItems: PredeterminationItemResponseRequest[] = [];
  for (const planItemId of req.plan_item_ids) {
    const summaryItem = planItems.find((candidate) => candidate.plan_item_id === planItemId);
    const openItem = items.find((candidate) => candidate.plan_item_id === planItemId);
    const label =
      summaryItem !== undefined
        ? summaryItemName(summaryItem)
        : openItem !== undefined
          ? plannedItemName(openItem)
          : planItemId;
    const approvedCents = Number(await flow.menu.typed(`${PROMPT_APPROVED}${SEPARATOR}${label}`, { kind: 'money' }));
    const patientPortionCents = Number(
      await flow.menu.typed(`${PROMPT_PATIENT_PORTION}${SEPARATOR}${label}`, { kind: 'money' }),
    );
    const coinsuranceRaw = await flow.menu.typed(`${PROMPT_COINSURANCE}${SEPARATOR}${label}`, {
      kind: 'number',
      optional: true,
      blankHint: 'Leave blank to skip',
    });
    const coinsurancePct = coinsuranceRaw === null ? null : Number(coinsuranceRaw);
    if (coinsurancePct !== null && (coinsurancePct < 0 || coinsurancePct > 100)) {
      throw new PredeterminationRefused(INVALID_COINSURANCE);
    }
    const referenceCents = summaryItem?.estimate?.insurer_cents ?? summaryItem?.fee_cents ?? null;
    let reductionReason: string | null = null;
    if (referenceCents !== null && approvedCents < referenceCents) {
      const typedReason = (
        await flow.menu.input(`${PROMPT_REDUCTION_REASON}${SEPARATOR}${label}`, {
          note: 'Optional reason for the reduced approval',
        })
      ).trim();
      reductionReason = typedReason === '' ? null : typedReason;
    }
    structuredItems.push({
      plan_item_id: planItemId,
      approved_cents: approvedCents,
      patient_portion_cents: patientPortionCents,
      coinsurance_pct: coinsurancePct,
      reduction_reason: reductionReason,
    });
  }
  const totalApproved = structuredItems.reduce((sum, item) => sum + item.approved_cents, 0);
  const totalPatient = structuredItems.reduce((sum, item) => sum + item.patient_portion_cents, 0);
  const expiresOn = await askExpiry(flow);
  await confirm(
    flow,
    PROMPT_RECORD,
    structuredRecordSentence(flow, number, structuredItems.length, totalApproved, totalPatient, expiresOn),
  );
  await flow.record({
    idempotency_key: flow.newKey(),
    coverage_id: coverageId,
    plan_item_ids: [...req.plan_item_ids],
    number,
    approved_cents: totalApproved,
    patient_portion_cents: totalPatient,
    expires_on: expiresOn,
    request_id: req.id,
    items: structuredItems,
  });
  return recordedNotice(number, flow.patientName);
}

export async function runPredetermination(flow: PredeterminationFlow): Promise<string> {
  if (flow.chartId === null) throw new PredeterminationRefused(noChartText(flow.patientName));
  const chartId = flow.chartId;
  const coverages = await flow.menu.wait(flow.coverages());
  if (coverages.length === 0) throw new PredeterminationRefused(NO_COVERAGE_IN_FORCE);
  const [items, summary] = await flow.menu.wait(
    Promise.all([flow.items(chartId), flow.summary ? flow.summary(chartId) : Promise.resolve(null)]),
  );
  if (items.length === 0) throw new PredeterminationRefused(NOTHING_TO_COVER);
  const openRequests = summary?.predetermination_requests ?? [];
  if (summary !== null && openRequests.length > 0) {
    const picked = await ask(flow, requestOptions(openRequests, flow.today), PROMPT_REQUEST);
    if (picked !== OTHER_ITEMS) {
      const chosen = openRequests.find((candidate) => candidate.id === picked);
      if (chosen !== undefined) {
        return runStructuredForRequest(flow, chosen, coverages, items, summary);
      }
    }
  }
  const coverageId = await ask(flow, coverageOptions(coverages), PROMPT_COVERAGE);
  const planItemIds = await askItems(flow, items);
  const number = (await flow.menu.input(PROMPT_NUMBER)).trim();
  const approvedCents = Number(await flow.menu.typed(PROMPT_APPROVED, { kind: 'money' }));
  const expiresOn = await askExpiry(flow);
  await confirm(flow, PROMPT_RECORD, recordSentence(flow, number, planItemIds.length, approvedCents, expiresOn));
  await flow.record({
    idempotency_key: flow.newKey(),
    coverage_id: coverageId,
    plan_item_ids: planItemIds,
    number,
    approved_cents: approvedCents,
    expires_on: expiresOn,
  });
  return recordedNotice(number, flow.patientName);
}

export function recordedNotice(number: string, patientName: string): string {
  return `Recorded predetermination ${number} for ${patientName}.`;
}
