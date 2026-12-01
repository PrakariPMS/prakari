import type { CoverageOrderSuggestionQuery } from '../api/api.ts';
import type {
  CoverageCardSidePayload,
  CoverageOrderSuggestionPayload,
  CoverageOrdinalPayload,
  InsurancePlanPayload,
  RegistrationPayload,
  ScanInsuranceCardRequest,
  ScannedCoverageCardPayload,
  SubscriberRelationshipPayload,
} from '../api/types.ts';
import { MenuCancel } from './controller.ts';
import {
  NO_PLANS,
  orderOptions,
  planLabel,
  planOptions,
  relationshipOptions,
  subscriberOptions,
} from './coverage.ts';
import type { SelectOption } from './model.ts';
import { confirm, NoteRefused } from './notes.ts';
import { ask, findPerson, newPerson, type PersonFlow } from './register.ts';

export class CardScanRefused extends NoteRefused {
  constructor(message: string) {
    super(message);
    this.name = 'CardScanRefused';
  }
}

export const PROMPT_CARD_FILE = 'Insurance card file';
export const PROMPT_CARD_SIDE = 'Card side';
export const PROMPT_PLAN = 'Insurance plan';
export const PROMPT_SUBSCRIBER = 'Subscriber';
export const PROMPT_RELATIONSHIP = 'Relationship to the subscriber';
export const PROMPT_MEMBER = 'Member id (Enter to skip)';
export const PROMPT_GROUP = 'Group number (Enter to skip)';
export const PROMPT_EFFECTIVE = 'Effective from';
export const PROMPT_ORDER = 'Order';
export const PROMPT_CONFIRM_SCAN = 'Scan insurance card';
export const PROMPT_AFTER_SCAN = 'Verify new plan now?';

export const NO_NEW_CARD_FILES = "No new files in the patient's folder.";

const SELF = 'self';
const FIND = 'find';
const PRIMARY = 'primary';
const PRIMARY_DEMOTE = 'primary-demote';
const SECONDARY = 'secondary';
const ACTION_VERIFY = 'verify';
const ACTION_DONE = 'done';
const OPTION_KEYS = 9;

export const CARD_SIDE_LABEL: Readonly<Record<CoverageCardSidePayload, string>> = {
  front: 'front',
  back: 'back',
  both: 'front and back',
};

const SIDE_OPTIONS: readonly SelectOption[] = [
  { id: 'front', key: 'f', label: 'Front', glyph: 'rows' },
  { id: 'back', key: 'b', label: 'Back', glyph: 'rows' },
  { id: 'both', key: 'o', label: 'Both sides', glyph: 'rows' },
];

const AFTER_SCAN_OPTIONS: readonly SelectOption[] = [
  { id: ACTION_VERIFY, key: 'v', label: 'Verify new plan now', glyph: 'check' },
  { id: ACTION_DONE, key: 'd', label: 'Done', glyph: 'x' },
];

export type CardScanFlow = PersonFlow & {
  today: string;
  patientName: string;
  files: () => Promise<string[]>;
  plans: () => Promise<InsurancePlanPayload[]>;
  registration: () => Promise<RegistrationPayload>;
  suggestOrder: (query: CoverageOrderSuggestionQuery) => Promise<CoverageOrderSuggestionPayload>;
  scanCard: (body: ScanInsuranceCardRequest) => Promise<ScannedCoverageCardPayload>;
  onScanned: (notice: string) => void;
};

function keyFor(index: number): string | undefined {
  return index < OPTION_KEYS ? String(index + 1) : undefined;
}

function fileName(path: string): string {
  return path.slice(path.lastIndexOf('/') + 1);
}

async function askOptional(flow: Pick<CardScanFlow, 'menu'>, prompt: string): Promise<string | null> {
  await Promise.resolve();
  const text = (await flow.menu.input(prompt)).trim();
  return text === '' ? null : text;
}

async function chooseSubscriber(
  flow: CardScanFlow,
  patientPersonId: string,
): Promise<{ personId: string; relationship: SubscriberRelationshipPayload }> {
  const choice = await ask(flow, subscriberOptions(), PROMPT_SUBSCRIBER);
  if (choice === SELF) return { personId: patientPersonId, relationship: SELF };
  const person = choice === FIND ? await findPerson(flow) : await newPerson(flow);
  const relationship = await ask(flow, relationshipOptions(), PROMPT_RELATIONSHIP);
  return { personId: person.personId, relationship: relationship as SubscriberRelationshipPayload };
}

export function scannedCardNotice(
  patientName: string,
  plan: Pick<InsurancePlanPayload, 'carrier_name' | 'name'>,
  effectiveFrom: string,
): string {
  return `Scanned card for ${patientName} · ${planLabel(plan as InsurancePlanPayload)} effective ${effectiveFrom}.`;
}

export async function runScanInsuranceCard(flow: CardScanFlow): Promise<string | null> {
  const [files, plans, registration] = await flow.menu.wait(
    Promise.all([flow.files(), flow.plans(), flow.registration()]),
  );
  if (files.length === 0) throw new CardScanRefused(NO_NEW_CARD_FILES);
  if (plans.length === 0) throw new CardScanRefused(NO_PLANS);
  const fileOptions: SelectOption[] = files.map((path, index) => ({
    id: path,
    label: fileName(path),
    key: keyFor(index),
    glyph: 'rows',
  }));
  const relativePath = await ask(flow, fileOptions, PROMPT_CARD_FILE);
  const side = (await ask(flow, SIDE_OPTIONS, PROMPT_CARD_SIDE)) as CoverageCardSidePayload;
  const planId = await ask(flow, planOptions(plans), PROMPT_PLAN);
  const plan = plans.find((entry) => entry.insurance_plan_id === planId);
  if (plan === undefined) throw new MenuCancel();
  const subscriber = await chooseSubscriber(flow, registration.person_id);
  const memberId = await askOptional(flow, PROMPT_MEMBER);
  const groupNumber = await askOptional(flow, PROMPT_GROUP);
  await Promise.resolve();
  const effectiveFrom = await flow.menu.typed(PROMPT_EFFECTIVE, { kind: 'date', today: flow.today });
  const suggestion = await flow.menu.wait(
    flow.suggestOrder({
      insurance_plan_id: planId,
      subscriber_person_id: subscriber.personId,
      subscriber_relationship: subscriber.relationship,
      effective_from: effectiveFrom,
    }),
  );
  const orderChoice = await ask(flow, orderOptions(suggestion), PROMPT_ORDER);
  const ordinal: CoverageOrdinalPayload = orderChoice === SECONDARY ? SECONDARY : PRIMARY;
  const ordinalLabel = ordinal === SECONDARY ? 'Secondary' : 'Primary';
  const shortFile = fileName(relativePath);
  await confirm(
    flow,
    PROMPT_CONFIRM_SCAN,
    `Scan ${CARD_SIDE_LABEL[side]} card (${shortFile}) for ${flow.patientName} · ${planLabel(plan)} · ${ordinalLabel} from ${effectiveFrom}?`,
  );
  const scanned = await flow.scanCard({
    idempotency_key: flow.newKey(),
    relative_path: relativePath,
    side,
    insurance_plan_id: planId,
    subscriber_person_id: subscriber.personId,
    subscriber_relationship: subscriber.relationship,
    member_id: memberId,
    group_number: groupNumber,
    ordinal,
    effective_from: effectiveFrom,
    demote_existing_primary: orderChoice === PRIMARY_DEMOTE,
  });
  flow.onScanned(scannedCardNotice(flow.patientName, plan, effectiveFrom));
  try {
    const nextAction = await ask(flow, AFTER_SCAN_OPTIONS, PROMPT_AFTER_SCAN);
    return nextAction === ACTION_VERIFY ? scanned.coverage_id : null;
  } catch (error) {
    if (error instanceof MenuCancel) return null;
    throw error;
  }
}
