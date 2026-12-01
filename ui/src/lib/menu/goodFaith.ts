import type { AppointmentPayload, GoodFaithCopyPayload, GoodFaithItemPayload, GoodFaithReadPayload } from '../api/types.ts';
import { displayName, shortDate } from '../time.ts';
import { formatCents } from './ledger.ts';

export const GOOD_FAITH_TITLE = 'Good Faith Estimate for Health Care Items and Services';
export const PROMPT_GIVE_GOOD_FAITH = 'Give good faith estimate';
export const NOT_GIVEABLE = 'A good faith estimate can be given only for a scheduled visit with planned treatment.';
export const NO_ESTIMATE_GIVEN = 'No estimate has been given for this visit.';
export const COVERAGE_IN_FORCE_NOTICE = 'Coverage in force: an estimate is owed only if the patient will not bill insurance.';
export const DIAGNOSIS_NOT_REQUIRED = 'Not required';
export const SEPARATELY_SCHEDULED_HEADING = 'Health Care Items/Services Expected to Be Separately Scheduled';
export const SEPARATELY_SCHEDULED_DISCLAIMER =
  'DISCLAIMER: For health care items/services listed below, separate good faith estimates will be issued upon scheduling or upon request. Specific information such as the names and identifiers for the providers or facilities that may furnish the services, diagnosis codes (if required for the calculation of the GFE), service codes, and expected charges will be provided in separate good faith estimates once these items or services are scheduled (or upon request).';

export const CMS_DISCLAIMER: readonly string[] = [
  'This Good Faith Estimate shows the costs of items and services that are reasonably expected for your health care needs for an item or service. The estimate is based on information known at the time the estimate was created.',
  'The Good Faith Estimate does not include any unknown or unexpected costs that may arise during treatment. You could be charged more if complications or special circumstances occur. If this happens, and your bill is $400 or more for any provider or facility than your Good Faith Estimate for that provider or facility, federal law allows you to dispute the bill.',
  'The Good Faith Estimate is not a contract and does not require the uninsured (or self-pay) individual to obtain the items or services from any of the providers or facilities identified in the Good Faith Estimate.',
  'If you are billed for more than this Good Faith Estimate, you may have the right to dispute the bill.',
  'You may contact the health care provider or facility listed to let them know the billed charges are higher than the Good Faith Estimate. You can ask them to update the bill to match the Good Faith Estimate, ask to negotiate the bill, or ask if there is financial assistance available.',
  'You may also start a dispute resolution process with the U.S. Department of Health and Human Services (HHS). If you choose to use the dispute resolution process, you must start the dispute process within 120 calendar days (about 4 months) of the date on the original bill.',
  'If you dispute your bill, the provider or facility cannot move the bill for the disputed item or service into collection or threaten to do so, or if the bill has already moved into collection, the provider or facility has to cease collection efforts. The provider or facility must also suspend the accrual of any late fees on unpaid bill amounts until after the dispute resolution process has concluded. The provider or facility cannot take or threaten to take any retributive action against you for disputing your bill.',
  'There is a $25 fee to use the dispute process. If the Selected Dispute Resolution (SDR) entity reviewing your dispute agrees with you, you will have to pay the price on this Good Faith Estimate, reduced by the $25 fee. If the SDR entity disagrees with you and agrees with the health care provider or facility, you will have to pay the higher amount.',
  'To learn more and get a form to start the process, go to www.cms.gov/nosurprises/consumers or call 1-800-985-3059.',
  'For questions or more information about your right to a Good Faith Estimate or the dispute process, visit www.cms.gov/nosurprises/consumers, email FederalPPDRQuestions@cms.hhs.gov, or call 1-800-985-3059.',
  'Keep a copy of this Good Faith Estimate in a safe place or take pictures of it. You may need it if you are billed a higher amount.',
];

export type GoodFaithView = {
  visit: AppointmentPayload;
  read: GoodFaithReadPayload;
};

export type GoodFaithRowView = {
  id: string;
  service: string;
  diagnosis: string;
  code: string;
  quantity: string;
  cost: string;
};

function parts(date: string): [number, number, number] {
  const [year, month, day] = date.split('-').map(Number);
  return [year, month, day];
}

function formatted(date: string, options: Intl.DateTimeFormatOptions): string {
  const [year, month, day] = parts(date);
  return new Intl.DateTimeFormat('en-US', { timeZone: 'UTC', ...options }).format(new Date(Date.UTC(year, month - 1, day)));
}

export function monthDay(date: string): string {
  return formatted(date, { month: 'short', day: 'numeric' });
}

export function weekdayMonthDay(date: string): string {
  return formatted(date, { weekday: 'short', month: 'short', day: 'numeric' });
}

export function statusLine(read: GoodFaithReadPayload): string {
  const latest = read.latest;
  if (latest === null) {
    return read.due_on === null
      ? 'None given · No due date: the visit is less than 3 business days away'
      : `None given · Due by ${weekdayMonthDay(read.due_on)}`;
  }
  const late = latest.due_on !== null && latest.provided_on > latest.due_on;
  return late
    ? `Given ${monthDay(latest.provided_on)}, after it was due ${monthDay(latest.due_on ?? latest.provided_on)}`
    : `Given ${monthDay(latest.provided_on)}`;
}

export function keyRefusal(route: 'gfe.give' | 'gfe.print', read: GoodFaithReadPayload): string | null {
  if (route === 'gfe.give') return read.allowed_actions.includes('give') ? null : NOT_GIVEABLE;
  return read.latest === null ? NO_ESTIMATE_GIVEN : null;
}

export function changedNotice(read: GoodFaithReadPayload): string | null {
  if (!read.changed || read.latest === null) return null;
  return `The visit's treatment changed after the estimate of ${monthDay(read.latest.provided_on)}. Give a new one at least 1 business day before the visit.`;
}

export function coverageNotice(read: GoodFaithReadPayload): string | null {
  return read.coverage_in_force ? COVERAGE_IN_FORCE_NOTICE : null;
}

function itemCount(count: number): string {
  return count === 1 ? '1 item' : `${count} items`;
}

export function confirmSentence(view: GoodFaithView, privacy: boolean): string {
  const planned = view.visit.items.filter((item) => item.plan_item_id !== null);
  const fees = planned.map((item) => item.fee_cents);
  const priced = fees.every((fee): fee is number => fee !== null);
  const total = priced ? `, ${formatCents(fees.reduce((sum, fee) => sum + fee, 0))}` : '';
  const name = displayName(view.visit.patient_name, privacy);
  return `Give ${name} a good faith estimate for ${monthDay(view.read.service_on)}: ${itemCount(planned.length)}${total}? It prints now.`;
}

export function gaveToast(copy: GoodFaithCopyPayload, privacy: boolean): string {
  return `Gave a good faith estimate of ${formatCents(copy.total_cents)} to ${displayName(copy.patient_name, privacy)}.`;
}

function toothText(tooth: string | null): string {
  if (tooth === null || tooth === '') return '';
  return /^\d+$/.test(tooth) ? `#${tooth}` : tooth;
}

function serviceText(item: GoodFaithItemPayload): string {
  return [item.description, toothText(item.tooth)].filter((part) => part !== '').join(' · ');
}

export function itemRows(copy: GoodFaithCopyPayload, kind: GoodFaithItemPayload['kind']): GoodFaithRowView[] {
  return copy.items
    .filter((item) => item.kind === kind)
    .map((item) => ({
      id: item.plan_item_id,
      service: serviceText(item),
      diagnosis: DIAGNOSIS_NOT_REQUIRED,
      code: item.code,
      quantity: '1',
      cost: item.fee_cents === null ? '' : formatCents(item.fee_cents),
    }));
}

export function copyDates(copy: GoodFaithCopyPayload): { birth: string; given: string; service: string } {
  return { birth: shortDate(copy.patient_birth_date), given: shortDate(copy.provided_on), service: shortDate(copy.service_on) };
}
