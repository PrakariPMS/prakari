import type {
  EnrolledMembershipPayload,
  MembershipActionPayload,
  MembershipPlanPayload,
  MembershipTermPayload,
  PatientMembershipPayload,
} from '../api/types.ts';
import { shortDate } from '../time.ts';
import { needsPermission } from '../labels.ts';
import { MenuCancel } from './controller.ts';
import { formatCents } from './ledger.ts';
import type { SelectOption } from './model.ts';

export class MembershipRefused extends Error {
  constructor(message: string) {
    super(message);
    this.name = 'MembershipRefused';
  }
}

export const PROMPT_MEMBERSHIP_PLAN = 'Membership plan';
export const PROMPT_ENROL_MEMBERSHIP = 'Enrol in membership';
export const PROMPT_RENEW_MEMBERSHIP = 'Renew membership';
export const COVERAGE_IN_FORCE =
  'This patient has coverage in force. A membership plan is for a patient without insurance.';
export const NO_MEMBERSHIP_PLANS = 'No membership plans are set up.';
export const NEEDS_MONEY_CHARGE = needsPermission('money.charge');

const CONFIRM = 'confirm';

export type MembershipFlow = {
  menu: {
    select(options: readonly SelectOption[], opts?: { prompt?: string; confirms?: boolean }): Promise<string | readonly string[]>;
    wait<T>(read: Promise<T>): Promise<T>;
  };
  patientName: string;
  today: string;
  canCharge: boolean;
  read(): Promise<PatientMembershipPayload>;
  enrol(discountPlanId: string): Promise<EnrolledMembershipPayload>;
};

function isLeapYear(year: number): boolean {
  return (year % 4 === 0 && year % 100 !== 0) || year % 400 === 0;
}

export function addOneYear(isoDate: string): string {
  const [year, month, day] = isoDate.split('-').map(Number);
  const nextYear = year + 1;
  const clampedDay = month === 2 && day === 29 && !isLeapYear(nextYear) ? 28 : day;
  return `${String(nextYear).padStart(4, '0')}-${String(month).padStart(2, '0')}-${String(clampedDay).padStart(2, '0')}`;
}

export function nextTermDates(term: MembershipTermPayload | null, today: string): { from: string; to: string } {
  const from = term !== null && term.to !== null && term.to > today ? term.to : today;
  return { from, to: addOneYear(from) };
}

export function membershipStatusTitle(term: MembershipTermPayload | null, today: string): string {
  if (term === null) return 'No membership';
  if (term.to !== null && today >= term.to) return `${term.plan} · Lapsed ${shortDate(term.to)}`;
  const active = term.to === null ? 'Active' : `Active through ${shortDate(term.to)}`;
  if (!term.charged) return `${term.plan} · ${active}`;
  const payment = term.fee_open_cents > 0 ? `Unpaid ${formatCents(term.fee_open_cents)}` : 'Paid';
  return `${term.plan} · ${active} · ${payment}`;
}

function blockedReason(data: PatientMembershipPayload, today: string): string {
  if (data.plans.length === 0) return NO_MEMBERSHIP_PLANS;
  if (data.term !== null && data.term.to === null) return 'This membership is already active.';
  if (data.term !== null && data.term.from > today) {
    return `This membership is already renewed through ${shortDate(data.term.to ?? data.term.from)}.`;
  }
  return COVERAGE_IN_FORCE;
}

export function membershipActionOptions(
  data: PatientMembershipPayload,
  today: string,
  canCharge: boolean,
): SelectOption[] {
  if (data.allowed_actions.includes('enrol')) {
    return [
      {
        id: 'enrol',
        label: 'Enrol',
        key: 'e',
        glyph: 'check',
        disabled: canCharge ? undefined : NEEDS_MONEY_CHARGE,
      },
    ];
  }
  if (data.allowed_actions.includes('renew')) {
    return [
      {
        id: 'renew',
        label: 'Renew',
        key: 'r',
        glyph: 'check',
        disabled: canCharge ? undefined : NEEDS_MONEY_CHARGE,
      },
    ];
  }
  const reason = blockedReason(data, today);
  return data.term === null
    ? [{ id: 'enrol', label: 'Enrol', key: 'e', glyph: 'check', disabled: reason }]
    : [{ id: 'renew', label: 'Renew', key: 'r', glyph: 'check', disabled: reason }];
}

function planDescription(plan: MembershipPlanPayload): string | undefined {
  const parts: string[] = [];
  if (plan.fee_cents !== null) parts.push(formatCents(plan.fee_cents));
  if (plan.discount_percent > 0) parts.push(`${plan.discount_percent}% off`);
  return parts.length === 0 ? undefined : parts.join(' · ');
}

export function membershipPlanOptions(plans: readonly MembershipPlanPayload[]): SelectOption[] {
  return plans.map((plan, index) => ({
    id: plan.id,
    label: plan.name,
    description: planDescription(plan),
    key: index < 9 ? String(index + 1) : undefined,
    glyph: 'check',
  }));
}

export function confirmMembershipSentence(
  action: MembershipActionPayload,
  patientName: string,
  plan: MembershipPlanPayload,
  from: string,
  to: string,
): string {
  const verb = action === 'renew' ? 'Renew' : 'Enrol';
  const fee = plan.fee_cents === null ? '' : ` for ${formatCents(plan.fee_cents)}`;
  return `${verb} ${patientName} in ${plan.name}${fee}, ${shortDate(from)} to ${shortDate(to)}?`;
}

async function pickOne(
  flow: MembershipFlow,
  options: readonly SelectOption[],
  prompt: string,
  confirms = false,
): Promise<string> {
  await Promise.resolve();
  const chosen = await flow.menu.select(options, { prompt, confirms });
  if (typeof chosen !== 'string') throw new MenuCancel();
  return chosen;
}

export async function runMembership(flow: MembershipFlow): Promise<string> {
  const data = await flow.menu.wait(flow.read());
  const chosenAction = await pickOne(
    flow,
    membershipActionOptions(data, flow.today, flow.canCharge),
    membershipStatusTitle(data.term, flow.today),
  );
  const action: MembershipActionPayload = chosenAction === 'renew' ? 'renew' : 'enrol';
  let plan: MembershipPlanPayload | undefined;
  if (data.plans.length === 1) {
    plan = data.plans[0];
  } else {
    const planId = await pickOne(flow, membershipPlanOptions(data.plans), PROMPT_MEMBERSHIP_PLAN);
    plan = data.plans.find((entry) => entry.id === planId);
  }
  if (plan === undefined) throw new MembershipRefused(NO_MEMBERSHIP_PLANS);
  const { from, to } = nextTermDates(data.term, flow.today);
  const sentence = confirmMembershipSentence(action, flow.patientName, plan, from, to);
  const prompt = action === 'renew' ? PROMPT_RENEW_MEMBERSHIP : PROMPT_ENROL_MEMBERSHIP;
  await pickOne(flow, [{ id: CONFIRM, label: sentence, key: 'y', glyph: 'check' }], prompt, true);
  const enrolled = await flow.enrol(plan.id);
  return action === 'renew'
    ? `Renewed ${flow.patientName} in ${enrolled.plan} through ${shortDate(enrolled.to)}.`
    : `Enrolled ${flow.patientName} in ${enrolled.plan} through ${shortDate(enrolled.to)}.`;
}
