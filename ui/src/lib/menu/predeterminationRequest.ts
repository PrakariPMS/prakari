import type {
  ChartSummaryPayload,
  CoveragePayload,
  DocumentPayload,
  RegistrationPayload,
  RequestPredeterminationRequest,
  SummaryPlanItemPayload,
} from '../api/types.ts';
import { monthAndDay } from '../chart/labCase.ts';
import { noChartText } from '../chart/noChart.ts';
import type { MenuController, MenuSurface } from './controller.ts';
import { formatCents } from './ledger.ts';
import type { SelectOption } from './model.ts';
import { ask, confirm, NoteRefused } from './notes.ts';

export class PredeterminationRequestRefused extends NoteRefused {
  constructor(message: string) {
    super(message);
    this.name = 'PredeterminationRequestRefused';
  }
}

export type PredeterminationRequestFlow = {
  menu: Pick<MenuController, 'select' | 'input'> & Pick<MenuSurface, 'wait'>;
  chartId: string | null;
  patientName: string;
  today: string;
  registration(): Promise<RegistrationPayload>;
  summary(chartId: string): Promise<ChartSummaryPayload>;
  documents(chartId: string): Promise<readonly DocumentPayload[]>;
  submit(body: RequestPredeterminationRequest): Promise<void>;
  newKey(): string;
};

export const PROMPT_COVERAGE = 'Coverage';
export const PROMPT_ITEMS = 'Items to request';
export const PROMPT_ATTACHMENTS = 'Attachments';
export const PROMPT_NARRATIVE = 'Clinical narrative';
export const PROMPT_CONFIRM = 'Request predetermination';
export const NO_COVERAGE_ON_FILE = 'No insurance coverage on file.';
export const NO_PRICED_ITEMS = 'No priced plan items to request predetermination for.';
export const NARRATIVE_REQUIRED = 'A clinical narrative is required.';

const SEPARATOR = ' · ';
const OPTION_KEYS = 9;
const REGISTERED = 'registered';
const NO_ATTACHMENT = 'no-attachment';
const NO_ATTACHMENT_LABEL = 'No attachment';
const NO_DATE = 'no date';

const KIND_WORD: Readonly<Record<string, string>> = {
  radiograph: 'Radiograph',
  photo: 'Photo',
  scan: 'Scan',
  form: 'Form',
  perio_chart: 'Periodontal chart',
  narrative: 'Narrative',
  other: 'Other',
};

function keyed(index: number): { key?: string } {
  return index < OPTION_KEYS ? { key: String(index + 1) } : {};
}

export function isCoverageInForce(
  coverage: Pick<CoveragePayload, 'effective_from' | 'effective_to'>,
  today: string,
): boolean {
  return coverage.effective_from <= today && (coverage.effective_to === null || today < coverage.effective_to);
}

export function openPricedItems(summary: Pick<ChartSummaryPayload, 'plan'>): SummaryPlanItemPayload[] {
  if (summary.plan === null) return [];
  return summary.plan.items.filter((item) => item.completed_on === null && item.fee_cents !== null);
}

export function registeredDocuments(documents: readonly DocumentPayload[]): DocumentPayload[] {
  return documents.filter((document) => document.status === REGISTERED);
}

function targetLabel(target: string | null): string {
  if (target === null) return '';
  return /^\d+$/.test(target) ? `#${target}` : target;
}

function coverageOptions(coverages: readonly CoveragePayload[]): SelectOption[] {
  return coverages.map((coverage, index) => ({
    id: coverage.coverage_id,
    label: [coverage.carrier_name, coverage.plan_name, coverage.ordinal, coverage.member_id ?? 'no member id'].join(
      SEPARATOR,
    ),
    glyph: 'check',
    ...keyed(index),
  }));
}

function itemOptionLabel(item: SummaryPlanItemPayload): string {
  const codeAndLabel = [item.code, item.label].filter((part) => part !== '').join(' ');
  const fee = item.fee_cents === null ? '' : formatCents(item.fee_cents);
  return [targetLabel(item.target), codeAndLabel, fee].filter((part) => part !== '').join(SEPARATOR);
}

function itemOptions(items: readonly SummaryPlanItemPayload[]): SelectOption[] {
  return items.map((item, index) => ({
    id: item.plan_item_id,
    label: itemOptionLabel(item),
    glyph: 'rows',
    ...keyed(index),
  }));
}

function documentOptionLabel(document: DocumentPayload): string {
  const kind = KIND_WORD[document.kind] ?? document.kind;
  const teeth = document.teeth.map((tooth) => `#${tooth}`).join(' ');
  const day = document.acquired_on === null ? NO_DATE : monthAndDay(document.acquired_on);
  return [kind, teeth, day].filter((part) => part !== '').join(SEPARATOR);
}

function attachmentOptions(documents: readonly DocumentPayload[]): SelectOption[] {
  return [
    { id: NO_ATTACHMENT, label: NO_ATTACHMENT_LABEL, glyph: 'check' },
    ...documents.map((document, index) => ({
      id: document.id,
      label: documentOptionLabel(document),
      glyph: 'check',
      ...keyed(index),
    })),
  ];
}

async function askItems(
  flow: PredeterminationRequestFlow,
  items: readonly SummaryPlanItemPayload[],
): Promise<SummaryPlanItemPayload[]> {
  const picked = await flow.menu.select(itemOptions(items), { multiple: true, prompt: PROMPT_ITEMS });
  const marked = new Set(typeof picked === 'string' ? [picked] : picked);
  return items.filter((item) => marked.has(item.plan_item_id));
}

async function askDocuments(
  flow: PredeterminationRequestFlow,
  documents: readonly DocumentPayload[],
): Promise<string[]> {
  const picked = await flow.menu.select(attachmentOptions(documents), { multiple: true, prompt: PROMPT_ATTACHMENTS });
  const marked = new Set(typeof picked === 'string' ? [picked] : picked);
  return documents.filter((document) => marked.has(document.id)).map((document) => document.id);
}

export function requestSentence(
  patientName: string,
  coverage: Pick<CoveragePayload, 'carrier_name' | 'plan_name'>,
  itemCount: number,
  submittedCents: number,
  documentCount: number,
): string {
  const items = `${itemCount} ${itemCount === 1 ? 'item' : 'items'}`;
  const attachments = `${documentCount} ${documentCount === 1 ? 'attachment' : 'attachments'}`;
  return `Request predetermination from ${coverage.carrier_name}${SEPARATOR}${coverage.plan_name} for ${patientName}: ${items}, ${formatCents(submittedCents)}, ${attachments}?`;
}

export function requestedNotice(
  coverage: Pick<CoveragePayload, 'carrier_name' | 'plan_name'>,
  patientName: string,
): string {
  return `Requested predetermination from ${coverage.carrier_name}${SEPARATOR}${coverage.plan_name} for ${patientName}.`;
}

export async function runRequestPredetermination(flow: PredeterminationRequestFlow): Promise<string> {
  if (flow.chartId === null) throw new PredeterminationRequestRefused(noChartText(flow.patientName));
  const [registration, summary, documents] = await flow.menu.wait(
    Promise.all([flow.registration(), flow.summary(flow.chartId), flow.documents(flow.chartId)]),
  );
  const activeCoverages = registration.coverage.filter((coverage) => isCoverageInForce(coverage, flow.today));
  if (activeCoverages.length === 0) throw new PredeterminationRequestRefused(NO_COVERAGE_ON_FILE);
  const pricedItems = openPricedItems(summary);
  if (pricedItems.length === 0) throw new PredeterminationRequestRefused(NO_PRICED_ITEMS);
  const coverageId = await ask(flow, coverageOptions(activeCoverages), PROMPT_COVERAGE);
  const chosenCoverage = activeCoverages.find((coverage) => coverage.coverage_id === coverageId);
  if (chosenCoverage === undefined) throw new PredeterminationRequestRefused(NO_COVERAGE_ON_FILE);
  const chosenItems = await askItems(flow, pricedItems);
  if (chosenItems.length === 0) throw new PredeterminationRequestRefused(NO_PRICED_ITEMS);
  const attachable = registeredDocuments(documents);
  const documentIds = attachable.length === 0 ? [] : await askDocuments(flow, attachable);
  const narrative = (await flow.menu.input(PROMPT_NARRATIVE)).trim();
  if (narrative === '') throw new PredeterminationRequestRefused(NARRATIVE_REQUIRED);
  const submittedCents = chosenItems.reduce((sum, item) => sum + (item.fee_cents ?? 0), 0);
  await confirm(
    flow,
    PROMPT_CONFIRM,
    requestSentence(flow.patientName, chosenCoverage, chosenItems.length, submittedCents, documentIds.length),
  );
  await flow.submit({
    idempotency_key: flow.newKey(),
    coverage_id: chosenCoverage.coverage_id,
    plan_item_ids: chosenItems.map((item) => item.plan_item_id),
    document_ids: documentIds,
    narrative,
  });
  return requestedNotice(chosenCoverage, flow.patientName);
}
