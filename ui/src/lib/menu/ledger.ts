import type {
  ApplyCreditRequest,
  CreditAppliedPayload,
  EndPaymentPlanRequest,
  EntryStatePayload,
  LedgerPayload,
  LedgerRowKindPayload,
  LedgerRowPayload,
  OfficePayload,
  PaymentPlanIdPayload,
  PaymentPlanInstallmentKindPayload,
  PaymentPlanInstallmentStandingPayload,
  PaymentTakenPayload,
  RefundRequest,
  RefundedPayload,
  ReverseEntryRequest,
  EntryReversedPayload,
  SetUpPaymentPlanRequest,
  TakePaymentRequest,
  UnappliedPayload,
  UnapplyRequest,
} from '../api/types.ts';
import { officeFor } from '../shellState.ts';
import { shortDate } from '../time.ts';
import { localDateOf } from './notes.ts';
import { ask, confirmWith } from './register.ts';
import { MenuCancel } from './controller.ts';
import type { MenuSurface } from './controller.ts';
import type { SelectOption } from './model.ts';

export class LedgerRefused extends Error {
  constructor(message: string) {
    super(message);
    this.name = 'LedgerRefused';
  }
}

export const NOTHING_TO_CHARGE = 'Nothing to charge.';
export const AMOUNT_ABOVE_ZERO = 'Enter an amount above $0.00.';
export const NO_VALUE = '—';
export const NOTHING_TO_REFUND = 'Nothing to refund.';
export const NOTHING_TO_UNAPPLY = 'Nothing to un-apply.';
export const NO_CREDIT_TO_APPLY = 'No credit can be applied to what this patient owes.';
export const SELECT_A_ROW_FIRST = 'Highlight a row first.';
export const NOT_REVERSIBLE = 'This row cannot be reversed.';
export const NO_LATE_FEE_TO_WAIVE = 'Select a standing late cancellation fee to waive.';
export const PLAN_ALREADY_OPEN = 'This account already has a payment plan. End it first.';
export const NO_OPEN_PLAN = 'This account has no open payment plan.';
export const PLAN_NO_INSTALLMENTS = 'A plan needs at least one monthly payment.';

const CENTS_IN_DOLLAR = 100;
const PROMPT_AMOUNT = 'Amount';
const PROMPT_TENDER = 'Tender';
const PROMPT_FINANCING_SOURCE = 'Financing company';
const PROMPT_RECEIPT = 'Refund which payment';
const PROMPT_ALLOCATION = 'Un-apply which payment';
const PROMPT_REFUND_REASON = 'Reason for the refund';
const PROMPT_UNAPPLY_REASON = 'Reason for taking the payment off the charge';
const PROMPT_PLAN_TOTAL = 'Plan total';
const PROMPT_PLAN_DOWN = 'Down payment';
const PROMPT_PLAN_MONTHLY = 'Monthly payment';
const PROMPT_PLAN_COUNT = 'Number of monthly payments';
const PROMPT_PLAN_FIRST_DATE = 'First monthly payment date';
const PROMPT_END_PLAN_REASON = 'Reason for ending the plan';
const OPTION_KEY_LIMIT = 9;
const POST = 'post';
const FINANCING_TENDER = 'financing';
const ACRONYM_TENDERS = new Set(['hsa', 'eft']);
const TENDERS: readonly (readonly [string, string])[] = [
  ['card', 'c'],
  ['cash', 'a'],
  ['check', 'k'],
  ['hsa', 'h'],
  ['other', 'o'],
  ['financing', 'f'],
];

const KIND_LABEL: Readonly<Record<LedgerRowKindPayload, string>> = {
  charge: 'Charge',
  late_cancel_fee: 'Late cancellation fee',
  fee_waiver: 'Fee waiver',
  payment: 'Payment',
  credit_applied: 'Credit applied',
  unapplied: 'Un-applied',
  refund: 'Refund',
  write_off: 'Write-off',
  insurance_payment: 'Insurance payment',
  insurance_recoupment: 'Insurance recoupment',
  insurance_unposted: 'Insurance payment un-posted',
  reversal: 'Reversal',
};

export type PaymentFlow = {
  menu: Pick<MenuSurface, 'select' | 'input' | 'typed'>;
  take: (body: TakePaymentRequest) => Promise<PaymentTakenPayload>;
  newKey: () => string;
};

export type UnchargedView = {
  id: string;
  code: string;
  tooth: string;
  surfaces: string;
  provider: string;
  fee: string;
};

export type RowView = {
  id: string;
  key: string;
  highlighted: boolean;
  reversed: boolean;
  label: string;
  code: string;
  tooth: string;
  surfaces: string;
  provider: string;
  tender: string;
  payer: string | null;
  amount: string;
  reason: string | null;
};

export type DayGroup = { date: string; rows: RowView[] };

export function formatCents(cents: number): string {
  const sign = cents < 0 ? '-' : '';
  const magnitude = Math.abs(cents);
  const dollars = Math.floor(magnitude / CENTS_IN_DOLLAR);
  const rest = String(magnitude % CENTS_IN_DOLLAR).padStart(2, '0');
  return `${sign}$${dollars}.${rest}`;
}

function titleCase(word: string): string {
  return word.charAt(0).toUpperCase() + word.slice(1);
}

export function tenderLabel(tender: string): string {
  return ACRONYM_TENDERS.has(tender) ? tender.toUpperCase() : titleCase(tender);
}

export function tenderCell(payer: string | null, tender: string): string {
  return payer === null || payer === '' ? tender : `${payer} · ${tender}`;
}

function receiptTender(tender: string): string {
  return ACRONYM_TENDERS.has(tender) ? tender.toUpperCase() : tender;
}

export function tenderOptions(): SelectOption[] {
  return TENDERS.map(([id, key]) => ({ id, label: tenderLabel(id), key, glyph: 'check' }));
}

function orDash(value: string | null): string {
  return value === null || value === '' ? NO_VALUE : value;
}

function estimateParts(ledger: LedgerPayload): string[] {
  return [
    ...(ledger.insurance_estimate_cents > 0 ? [`Insurance estimate ${formatCents(ledger.insurance_estimate_cents)}`] : []),
    ...(ledger.write_off_estimate_cents > 0 ? [`Write-off estimate ${formatCents(ledger.write_off_estimate_cents)}`] : []),
  ];
}

export function ledgerHeader(ledger: LedgerPayload, timeZone: string): string {
  const submitted = ledger.pending_claims
    .map((claim) => claim.submitted_at)
    .filter((stamp): stamp is string => stamp !== null)
    .map((stamp) => shortDate(localDateOf(timeZone, stamp)));
  const awaiting =
    ledger.insurance_pending_cents > 0 && submitted.length > 0
      ? ` (claim submitted ${submitted.join(', ')})`
      : '';
  return [
    `Patient owes ${formatCents(ledger.patient_due_cents)}`,
    ...estimateParts(ledger),
    `Awaiting insurance ${formatCents(ledger.insurance_pending_cents)}${awaiting}`,
    ...(ledger.write_off_pending_cents > 0 ? [`Write-off pending ${formatCents(ledger.write_off_pending_cents)}`] : []),
    `Credit ${formatCents(ledger.credit_cents)}`,
  ].join(' · ');
}

export function unchargedRows(ledger: LedgerPayload): UnchargedView[] {
  return ledger.uncharged.map((procedure) => ({
    id: procedure.procedure_id,
    code: procedure.code,
    tooth: orDash(procedure.tooth),
    surfaces: orDash(procedure.surfaces),
    provider: procedure.provider,
    fee: procedure.fee_cents === null ? 'No fee' : formatCents(procedure.fee_cents),
  }));
}

export function chargeIds(ledger: LedgerPayload): string[] {
  if (ledger.uncharged.length === 0) throw new LedgerRefused(NOTHING_TO_CHARGE);
  return ledger.uncharged.map((procedure) => procedure.procedure_id);
}

export function rowKey(row: LedgerRowPayload): string {
  return `${row.kind}:${row.entry_id}:${row.procedure_id ?? ''}:${row.allocation_id ?? ''}`;
}

function kindWord(kind: LedgerRowKindPayload): string {
  return KIND_LABEL[kind].toLowerCase();
}

function rowLabel(row: LedgerRowPayload, ledger: LedgerPayload): string {
  if (row.reverses_id === null) return KIND_LABEL[row.kind];
  const original = ledger.rows.find((candidate) => candidate.entry_id === row.reverses_id);
  return original === undefined ? KIND_LABEL[row.kind] : `${KIND_LABEL[row.kind]} of ${shortDate(original.occurred_on)} ${kindWord(original.kind)}`;
}

export function isReversedEntry(entry_state: EntryStatePayload): boolean {
  return entry_state === 'reversed';
}

function rowView(row: LedgerRowPayload, ledger: LedgerPayload, highlightedKey: string | null): RowView {
  return {
    id: row.entry_id,
    key: rowKey(row),
    highlighted: rowKey(row) === highlightedKey,
    reversed: isReversedEntry(row.entry_state),
    label: rowLabel(row, ledger),
    code: orDash(row.code),
    tooth: orDash(row.tooth),
    surfaces: orDash(row.surfaces),
    provider: orDash(row.provider),
    tender: row.tender === null ? NO_VALUE : tenderLabel(row.tender),
    payer: row.payer,
    amount: formatCents(row.amount_cents),
    reason: row.reason,
  };
}

function dayOrder(left: string, right: string): number {
  return left < right ? 1 : left > right ? -1 : 0;
}

function shownRows(ledger: LedgerPayload): LedgerRowPayload[] {
  const groups = new Map<string, LedgerRowPayload[]>();
  for (const row of ledger.rows) groups.set(row.occurred_on, [...(groups.get(row.occurred_on) ?? []), row]);
  return [...groups.entries()].sort(([left], [right]) => dayOrder(left, right)).flatMap(([, rows]) => rows);
}

export function rowHighlight(ledger: LedgerPayload, key: string | null): LedgerRowPayload | null {
  const rows = shownRows(ledger);
  return rows.find((row) => rowKey(row) === key) ?? rows[0] ?? null;
}

export function stepRowHighlight(ledger: LedgerPayload, key: string | null, step: number): string | null {
  const current = rowHighlight(ledger, key);
  if (current === null) return null;
  const rows = shownRows(ledger);
  return rowKey(rows[Math.min(Math.max(rows.indexOf(current) + step, 0), rows.length - 1)]);
}

export function rowActionsOf(row: LedgerRowPayload | null): readonly string[] {
  return row === null ? [] : row.allowed_actions;
}

export function reversibleRow(row: LedgerRowPayload): boolean {
  return row.allowed_actions.includes('reverse');
}

export function dayGroups(ledger: LedgerPayload, highlightedKey: string | null = null): DayGroup[] {
  const shown = rowHighlight(ledger, highlightedKey);
  const key = shown === null ? null : rowKey(shown);
  const groups = new Map<string, DayGroup>();
  for (const row of ledger.rows) {
    const group = groups.get(row.occurred_on) ?? { date: row.occurred_on, rows: [] };
    group.rows.push(rowView(row, ledger, key));
    groups.set(row.occurred_on, group);
  }
  return [...groups.values()].sort((left, right) => dayOrder(left.date, right.date));
}

export function receiptLine(ledger: LedgerPayload, today: string): string | null {
  const byTender = new Map<string, number>();
  for (const row of ledger.rows) {
    if (row.kind !== 'payment' || row.occurred_on !== today || row.tender === null) continue;
    byTender.set(row.tender, (byTender.get(row.tender) ?? 0) + row.amount_cents);
  }
  if (byTender.size === 0) return null;
  const parts = [...byTender].map(([tender, cents]) => `${formatCents(cents)} ${receiptTender(tender)}`);
  const total = [...byTender.values()].reduce((sum, cents) => sum + cents, 0);
  return `Collected today: ${parts.join(', ')} · Total ${formatCents(total)} · Remaining ${formatCents(ledger.balance_cents)}`;
}

export function paymentTaken(amountCents: number, tender: string, name: string): string {
  return `Took ${formatCents(amountCents)} by ${tenderLabel(tender)} for ${name}`;
}

export function chargesPosted(count: number, name: string): string {
  return `Posted ${count} ${count === 1 ? 'charge' : 'charges'} for ${name}`;
}

export function ledgerOffice(offices: readonly OfficePayload[], officeId: string | null): OfficePayload {
  const office = officeFor(offices, officeId);
  if (office === undefined) {
    throw new LedgerRefused('The current office is not available; choose an office on the day book.');
  }
  return office;
}

export async function runPayment(flow: PaymentFlow): Promise<PaymentTakenPayload> {
  await Promise.resolve();
  const cents = Number(await flow.menu.typed(PROMPT_AMOUNT, { kind: 'money' }));
  if (cents <= 0) throw new LedgerRefused(AMOUNT_ABOVE_ZERO);
  const tender = await ask(flow, tenderOptions(), PROMPT_TENDER);
  const source = tender === FINANCING_TENDER ? (await flow.menu.input(PROMPT_FINANCING_SOURCE)).trim() : undefined;
  const from = source !== undefined && source !== '' ? ` from ${source}` : '';
  const summary = `Take ${formatCents(cents)} by ${tenderLabel(tender)}${from}`;
  await confirmWith(flow, { id: POST, label: 'Take payment', glyph: 'check' }, summary);
  const body: TakePaymentRequest =
    source === undefined
      ? { idempotency_key: flow.newKey(), tender, amount_cents: cents }
      : { idempotency_key: flow.newKey(), tender, amount_cents: cents, source };
  return flow.take(body);
}

export type RefundFlow = {
  menu: Pick<MenuSurface, 'select' | 'input' | 'typed'>;
  ledger: LedgerPayload;
  refund: (receiptId: string, body: RefundRequest) => Promise<RefundedPayload>;
  newKey: () => string;
};

export type UnapplyFlow = {
  menu: Pick<MenuSurface, 'select' | 'input' | 'typed'>;
  ledger: LedgerPayload;
  unapply: (allocationId: string, body: UnapplyRequest) => Promise<UnappliedPayload>;
  newKey: () => string;
};

export type RefundSent = { amount_cents: number; tender: string };

function numbered(rows: readonly { id: string; label: string }[]): SelectOption[] {
  return rows.map((row, index) => ({ ...row, ...(index < OPTION_KEY_LIMIT ? { key: String(index + 1) } : {}), glyph: 'check' }));
}

function dateOf(row: LedgerRowPayload): string {
  return shortDate(row.occurred_on);
}

function describedProcedure(row: LedgerRowPayload): string {
  return [row.code, row.tooth, row.surfaces].filter((part): part is string => part !== null && part !== '').join(' ');
}

export function refundableReceipts(ledger: LedgerPayload): LedgerRowPayload[] {
  return ledger.rows.filter((row) => row.receipt_id !== null && row.allowed_actions.includes('refund'));
}

export function activeAllocations(ledger: LedgerPayload): LedgerRowPayload[] {
  return ledger.rows.filter((row) => row.allocation_id !== null && row.allowed_actions.includes('unapply'));
}

export async function runRefund(flow: RefundFlow): Promise<RefundSent> {
  await Promise.resolve();
  const receipts = refundableReceipts(flow.ledger);
  if (receipts.length === 0) throw new LedgerRefused(NOTHING_TO_REFUND);
  const options = numbered(
    receipts.map((row) => ({
      id: row.receipt_id ?? '',
      label: `${formatCents(row.amount_cents)} ${row.tender === null ? '' : tenderLabel(row.tender)} on ${dateOf(row)} · ${formatCents(row.refundable_cents ?? 0)} to refund`,
    })),
  );
  const receiptId = await ask(flow, options, PROMPT_RECEIPT);
  const receipt = receipts.find((row) => row.receipt_id === receiptId);
  if (receipt === undefined) throw new MenuCancel();
  const credit = receipt.refundable_cents ?? 0;
  const typed = await flow.menu.typed(PROMPT_AMOUNT, { kind: 'money', optional: true, blankHint: `Press Enter for ${formatCents(credit)}.` });
  const cents = typed === null ? credit : Number(typed);
  if (cents <= 0) throw new LedgerRefused(AMOUNT_ABOVE_ZERO);
  const tender = await ask(flow, tenderOptions(), PROMPT_TENDER);
  const reason = await flow.menu.input(PROMPT_REFUND_REASON);
  const summary = `Refund ${formatCents(cents)} by ${tenderLabel(tender)}`;
  await confirmWith(flow, { id: POST, label: 'Refund payment', glyph: 'check' }, summary);
  await flow.refund(receiptId, { idempotency_key: flow.newKey(), amount_cents: cents, tender, reason });
  return { amount_cents: cents, tender };
}

export async function runUnapply(flow: UnapplyFlow): Promise<number> {
  await Promise.resolve();
  const allocations = activeAllocations(flow.ledger);
  if (allocations.length === 0) throw new LedgerRefused(NOTHING_TO_UNAPPLY);
  const options = numbered(
    allocations.map((row) => ({
      id: row.allocation_id ?? '',
      label: `${formatCents(row.amount_cents)} on ${describedProcedure(row)} · paid ${dateOf(row)}`,
    })),
  );
  const allocationId = await ask(flow, options, PROMPT_ALLOCATION);
  const allocation = allocations.find((row) => row.allocation_id === allocationId);
  if (allocation === undefined) throw new MenuCancel();
  const reason = await flow.menu.input(PROMPT_UNAPPLY_REASON);
  const summary = `Un-apply ${formatCents(allocation.amount_cents)} from ${describedProcedure(allocation)}`;
  await confirmWith(flow, { id: POST, label: 'Un-apply payment', glyph: 'check' }, summary);
  await flow.unapply(allocationId, { idempotency_key: flow.newKey(), reason });
  return allocation.amount_cents;
}

export type ApplyCreditFlow = {
  menu: Pick<MenuSurface, 'select' | 'input' | 'typed'>;
  ledger: LedgerPayload;
  apply: (body: ApplyCreditRequest) => Promise<CreditAppliedPayload>;
  newKey: () => string;
};

export async function runApplyCredit(flow: ApplyCreditFlow): Promise<number> {
  await Promise.resolve();
  const offered = flow.ledger.applicable_credit_cents;
  if (offered <= 0) throw new LedgerRefused(NO_CREDIT_TO_APPLY);
  const question = `Apply ${formatCents(offered)} of credit to the oldest charges?`;
  await confirmWith(flow, { id: POST, label: 'Apply credit', glyph: 'check' }, question);
  const applied = await flow.apply({ idempotency_key: flow.newKey() });
  return applied.applied_cents;
}

export function creditApplied(amountCents: number, name: string): string {
  return `Applied ${formatCents(amountCents)} of credit to the oldest charges for ${name}`;
}

export function refundPosted(amountCents: number, tender: string, name: string): string {
  return `Refunded ${formatCents(amountCents)} by ${tenderLabel(tender)} to ${name}`;
}

export function unapplied(amountCents: number, name: string): string {
  return `Took ${formatCents(amountCents)} off the charge for ${name}, back to credit`;
}

export type ReverseFlow = {
  menu: Pick<MenuSurface, 'select' | 'input' | 'typed'>;
  row: LedgerRowPayload | null;
  reverse: (entryId: string, body: ReverseEntryRequest) => Promise<EntryReversedPayload>;
  newKey: () => string;
};

export async function runReverse(flow: ReverseFlow): Promise<LedgerRowPayload> {
  await Promise.resolve();
  const { row } = flow;
  if (row === null) throw new LedgerRefused(SELECT_A_ROW_FIRST);
  if (!reversibleRow(row)) throw new LedgerRefused(NOT_REVERSIBLE);
  const summary = `Reverse the ${dateOf(row)} ${kindWord(row.kind)} of ${formatCents(row.entry_total_cents)}`;
  await confirmWith(flow, { id: POST, label: 'Reverse entry', glyph: 'check' }, summary);
  await flow.reverse(row.entry_id, { idempotency_key: flow.newKey() });
  return row;
}

export function reversalPosted(row: LedgerRowPayload, name: string): string {
  return `Reversed the ${dateOf(row)} ${kindWord(row.kind)} of ${formatCents(row.entry_total_cents)} for ${name}`;
}

const STANDING_LABEL: Readonly<Record<PaymentPlanInstallmentStandingPayload, string>> = {
  paid: 'Paid',
  due: 'Due',
  missed: 'Missed',
};

export type PaymentPlanInstallmentView = {
  position: number;
  kind: PaymentPlanInstallmentKindPayload;
  label: string;
  due: string;
  amount: string;
  paid: string;
  standing: PaymentPlanInstallmentStandingPayload;
  standingLabel: string;
};

export type PaymentPlanView = {
  id: string;
  summary: string;
  installments: PaymentPlanInstallmentView[];
};

export function paymentPlanActionsOf(ledger: LedgerPayload | null): readonly string[] | null {
  return ledger?.payment_plan?.allowed_actions ?? null;
}

export function paymentPlanView(ledger: LedgerPayload): PaymentPlanView | null {
  const plan = ledger.payment_plan;
  if (plan === null) return null;
  let monthlyNumber = 0;
  const installments = plan.installments.map((installment): PaymentPlanInstallmentView => {
    const label = installment.kind === 'down' ? 'Down payment' : `Monthly #${++monthlyNumber}`;
    return {
      position: installment.position,
      kind: installment.kind,
      label,
      due: shortDate(installment.due_on),
      amount: formatCents(installment.amount_cents),
      paid: formatCents(installment.paid_cents),
      standing: installment.standing,
      standingLabel: STANDING_LABEL[installment.standing],
    };
  });
  return {
    id: plan.id,
    summary: [
      `Total ${formatCents(plan.total_cents)}`,
      `Paid ${formatCents(plan.paid_cents)}`,
      `Plan balance ${formatCents(plan.balance_cents)}`,
      `Started ${shortDate(plan.started_on)}`,
    ].join(' · '),
    installments,
  };
}

export type SetUpPaymentPlanFlow = {
  menu: Pick<MenuSurface, 'select' | 'input' | 'typed'>;
  ledger: LedgerPayload;
  today: string;
  setUp: (body: SetUpPaymentPlanRequest) => Promise<PaymentPlanIdPayload>;
  newKey: () => string;
};

export type EndPaymentPlanFlow = {
  menu: Pick<MenuSurface, 'select' | 'input' | 'typed'>;
  ledger: LedgerPayload;
  end: (planId: string, body: EndPaymentPlanRequest) => Promise<PaymentPlanIdPayload>;
  newKey: () => string;
};

export async function runSetUpPaymentPlan(flow: SetUpPaymentPlanFlow): Promise<SetUpPaymentPlanRequest> {
  await Promise.resolve();
  if (flow.ledger.payment_plan !== null) throw new LedgerRefused(PLAN_ALREADY_OPEN);
  const totalCents = Number(await flow.menu.typed(PROMPT_PLAN_TOTAL, { kind: 'money' }));
  if (totalCents <= 0) throw new LedgerRefused(AMOUNT_ABOVE_ZERO);
  const downTyped = await flow.menu.typed(PROMPT_PLAN_DOWN, {
    kind: 'money',
    optional: true,
    blankHint: 'Press Enter for $0.00.',
  });
  const downCents = downTyped === null ? 0 : Number(downTyped);
  const monthlyCents = Number(await flow.menu.typed(PROMPT_PLAN_MONTHLY, { kind: 'money' }));
  if (monthlyCents <= 0) throw new LedgerRefused(AMOUNT_ABOVE_ZERO);
  const monthlyCount = Number(await flow.menu.typed(PROMPT_PLAN_COUNT, { kind: 'number' }));
  if (monthlyCount <= 0) throw new LedgerRefused(PLAN_NO_INSTALLMENTS);
  const firstMonthlyOn = await flow.menu.typed(PROMPT_PLAN_FIRST_DATE, { kind: 'date', today: flow.today });
  if (firstMonthlyOn === null) throw new MenuCancel();
  const downPart = downCents > 0 ? `${formatCents(downCents)} down, ` : '';
  const summary = `Set up ${formatCents(totalCents)} plan: ${downPart}${monthlyCount} × ${formatCents(monthlyCents)} monthly from ${shortDate(firstMonthlyOn)}`;
  await confirmWith(flow, { id: POST, label: 'Set up payment plan', glyph: 'check' }, summary);
  const body: SetUpPaymentPlanRequest = {
    idempotency_key: flow.newKey(),
    total_cents: totalCents,
    down_cents: downCents,
    monthly_cents: monthlyCents,
    monthly_count: monthlyCount,
    first_monthly_on: firstMonthlyOn,
  };
  await flow.setUp(body);
  return body;
}

export async function runEndPaymentPlan(flow: EndPaymentPlanFlow): Promise<string> {
  await Promise.resolve();
  const plan = flow.ledger.payment_plan;
  if (plan === null || !plan.allowed_actions.includes('end')) throw new LedgerRefused(NO_OPEN_PLAN);
  const reason = (await flow.menu.input(PROMPT_END_PLAN_REASON)).trim();
  const summary = `End ${formatCents(plan.total_cents)} payment plan`;
  await confirmWith(flow, { id: POST, label: 'End payment plan', glyph: 'x' }, summary);
  await flow.end(plan.id, { idempotency_key: flow.newKey(), reason });
  return plan.id;
}

export function paymentPlanSetUp(totalCents: number, name: string): string {
  return `Set up ${formatCents(totalCents)} payment plan for ${name}`;
}

export function paymentPlanEnded(name: string): string {
  return `Ended payment plan for ${name}`;
}
