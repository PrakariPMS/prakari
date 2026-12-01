import type { CoverageOrderSuggestionQuery } from '../api/api.ts';
import type { OfficePayload } from '../api/types.ts';
import { officeFor } from '../shellState.ts';
import type {
  AddCoverageRequest,
  CoverageAddedPayload,
  CoverageOrderReasonPayload,
  CoverageOrderSuggestionPayload,
  CoverageOrdinalPayload,
  InsurancePlanPayload,
  SubscriberRelationshipPayload,
} from '../api/types.ts';
import { MenuCancel } from './controller.ts';
import { formatCents } from './ledger.ts';
import type { SelectOption } from './model.ts';
import { ask, findPerson, newPerson } from './register.ts';
import type { PersonFlow } from './register.ts';

export class CoverageRefused extends Error {
  constructor(message: string) {
    super(message);
    this.name = 'CoverageRefused';
  }
}

const SELF = 'self';
const FIND = 'find';
const NEW_PERSON = 'new';
const PRIMARY = 'primary';
const PRIMARY_DEMOTE = 'primary-demote';
const SECONDARY = 'secondary';

const PROMPT_PLAN = 'Insurance plan';
const PROMPT_ORDER = 'Order';
const PROMPT_SUBSCRIBER = 'Subscriber';
const PROMPT_RELATIONSHIP = 'Relationship to the subscriber';
const PROMPT_MEMBER = 'Member id (Enter to skip)';
const PROMPT_GROUP = 'Group number (Enter to skip)';
const PROMPT_EFFECTIVE = 'Effective from';
export const NO_PLANS = 'No insurance plans are set up.';

const REASON_DESCRIPTION: Readonly<Record<CoverageOrderReasonPayload, string>> = {
  birthday_rule: 'Suggested — birthday rule',
  medicaid_last: 'Suggested — Medicaid is always last',
  own_plan_first: "Suggested — patient's own plan is primary",
  longer_coverage: 'Suggested — longer coverage is primary',
};

export type CoverageFlow = PersonFlow & {
  today: string;
  patientPersonId: string;
  plans: () => Promise<InsurancePlanPayload[]>;
  suggestOrder: (query: CoverageOrderSuggestionQuery) => Promise<CoverageOrderSuggestionPayload>;
  addCoverage: (body: AddCoverageRequest) => Promise<CoverageAddedPayload>;
};

export function planLabel(plan: InsurancePlanPayload): string {
  const parts = [plan.carrier_name, plan.name];
  if (plan.plan_kind === 'dhmo') {
    if (!plan.name.toUpperCase().includes('DHMO')) parts.push('DHMO');
    if (plan.monthly_capitation_cents !== null) {
      parts.push(`capitation ${formatCents(plan.monthly_capitation_cents)}/mo`);
    }
  }
  return parts.join(' · ');
}

export function planOptions(plans: readonly InsurancePlanPayload[]): SelectOption[] {
  return plans.map((plan) => ({ id: plan.insurance_plan_id, label: planLabel(plan), glyph: 'check' }));
}

export function orderOptions(suggestion: CoverageOrderSuggestionPayload | null = null): SelectOption[] {
  const description = suggestion?.reason != null ? REASON_DESCRIPTION[suggestion.reason] : undefined;
  if (suggestion?.suggested_ordinal === SECONDARY) {
    return [
      { id: SECONDARY, label: 'Secondary', key: 's', glyph: 'check', description },
      { id: PRIMARY, label: 'Primary', key: 'p', glyph: 'check' },
    ];
  }
  if (suggestion?.suggested_ordinal === PRIMARY && suggestion.swap_existing_primary_plan_name !== null) {
    const existing = suggestion.swap_existing_primary_plan_name;
    return [
      {
        id: PRIMARY_DEMOTE,
        label: `Primary (move ${existing} to Secondary)`,
        key: 'p',
        glyph: 'check',
        description,
      },
      { id: SECONDARY, label: 'Secondary', key: 's', glyph: 'check' },
      { id: PRIMARY, label: `Primary (end ${existing})`, key: 'e', glyph: 'check' },
    ];
  }
  return [
    { id: PRIMARY, label: 'Primary', key: 'p', glyph: 'check', description },
    { id: SECONDARY, label: 'Secondary', key: 's', glyph: 'check' },
  ];
}

export function subscriberOptions(): SelectOption[] {
  return [
    { id: SELF, label: 'Self', key: 's', glyph: 'user' },
    { id: FIND, label: 'Find a person…', key: 'f', glyph: 'search' },
    { id: NEW_PERSON, label: 'New person…', key: 'n', glyph: 'user' },
  ];
}

export function relationshipOptions(): SelectOption[] {
  return [
    { id: 'spouse', label: 'Spouse', key: 's', glyph: 'user' },
    { id: 'child', label: 'Child', key: 'c', glyph: 'user' },
    { id: 'other', label: 'Other', key: 'o', glyph: 'user' },
  ];
}

async function askOptional(flow: Pick<CoverageFlow, 'menu'>, prompt: string): Promise<string | null> {
  await Promise.resolve();
  const text = (await flow.menu.input(prompt)).trim();
  return text === '' ? null : text;
}

async function chooseSubscriber(
  flow: CoverageFlow,
): Promise<{ personId: string; relationship: SubscriberRelationshipPayload }> {
  const choice = await ask(flow, subscriberOptions(), PROMPT_SUBSCRIBER);
  if (choice === SELF) return { personId: flow.patientPersonId, relationship: SELF };
  const person = choice === FIND ? await findPerson(flow) : await newPerson(flow);
  const relationship = await ask(flow, relationshipOptions(), PROMPT_RELATIONSHIP);
  return { personId: person.personId, relationship: relationship as SubscriberRelationshipPayload };
}

export async function runCoverage(flow: CoverageFlow): Promise<void> {
  const plans = await flow.menu.wait(flow.plans());
  if (plans.length === 0) throw new CoverageRefused(NO_PLANS);
  const planId = await ask(flow, planOptions(plans), PROMPT_PLAN);
  const subscriber = await chooseSubscriber(flow);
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
  await Promise.resolve();
  const choice = await flow.menu.select(orderOptions(suggestion), { prompt: PROMPT_ORDER, confirms: true });
  if (typeof choice !== 'string') throw new MenuCancel();
  const ordinal: CoverageOrdinalPayload = choice === SECONDARY ? SECONDARY : PRIMARY;
  await flow.addCoverage({
    idempotency_key: flow.newKey(),
    insurance_plan_id: planId,
    subscriber_person_id: subscriber.personId,
    subscriber_relationship: subscriber.relationship,
    member_id: memberId,
    group_number: groupNumber,
    ordinal,
    effective_from: effectiveFrom,
    demote_existing_primary: choice === PRIMARY_DEMOTE,
  });
}

export function coverageOffice(offices: readonly OfficePayload[], officeId: string | null): OfficePayload {
  const office = officeFor(offices, officeId);
  if (office === undefined) {
    throw new CoverageRefused('The current office is not available; choose an office on the day book.');
  }
  return office;
}
