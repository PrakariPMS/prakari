import { ApiError } from '../api/api.ts';
import type {
  ClosePeriodRequest,
  CloseBlockerPayload,
  DaySheetPayload,
  DepositKindPayload,
  DepositRequest,
  DepositedPayload,
  PeriodClosedPayload,
  ReopenPeriodRequest,
} from '../api/types.ts';
import { shiftDate, shortDate } from '../time.ts';
import { MenuCancel } from './controller.ts';
import type { MenuSurface } from './controller.ts';
import type { SelectOption } from './model.ts';
import { AMOUNT_ABOVE_ZERO, formatCents, tenderLabel } from './ledger.ts';
import { confirmWith } from './register.ts';

export class DayEndRefused extends Error {
  constructor(message: string) {
    super(message);
    this.name = 'DayEndRefused';
  }
}

export const REASON_REQUIRED = 'A reason is required when the deposit differs from undeposited funds.';
export const NOTHING_COLLECTED = 'Nothing collected';
export const NOT_CLOSED_YET = 'not closed yet';
export const NOT_SHOWN = 'not shown to you';

export const CARD_REASON_REQUIRED = 'A reason is required when the settlement differs from card receipts.';

const PROMPT_REASON = 'Reason for the difference';
const PROMPT_THROUGH = 'Close through';
const PROMPT_OVERRIDE_REASON = 'Reason for closing with these outstanding';
const PROMPT_REOPEN_THROUGH = 'Reopen back to';
const PROMPT_REOPEN_REASON = 'Reason for reopening';
const CONTINUE = 'continue';
const POST = 'post';
const CLOSE_BLOCKED = 'close_blocked';
const UNAPPLIED_KIND = 'unapplied_payer_money';
const UNBILLED_KIND = 'unbilled_procedure';
const DIFFERENCE_KIND = 'deposit_difference';
const OVERRIDE = 'override';
export const UNAPPLIED_REPORT = 'unapplied_payments';
export const UNBILLED_REPORT = 'aged_unbilled';

type DepositKindWords = { amount: string; reasonRequired: string; summary: string; against: string; posted: string; label: string; key: string };

const DEPOSIT_WORDS: Record<DepositKindPayload, DepositKindWords> = {
  bank: {
    amount: 'Deposit amount',
    reasonRequired: REASON_REQUIRED,
    summary: 'Deposit',
    against: 'undeposited funds',
    posted: 'Deposited',
    label: 'Bank deposit',
    key: 'b',
  },
  card: {
    amount: 'Card settlement amount',
    reasonRequired: CARD_REASON_REQUIRED,
    summary: 'Card settlement',
    against: 'card receipts',
    posted: 'Card settled',
    label: 'Card settlement',
    key: 'c',
  },
};

export type OfficeBalance = { office: string; undepositedCents: number | null };

export type DepositFlow = {
  menu: Pick<MenuSurface, 'select' | 'input' | 'typed'>;
  sheet: DaySheetPayload;
  deposit: (body: DepositRequest) => Promise<DepositedPayload>;
  newKey: () => string;
};

export type CloseRead = { closedThrough: string | null | undefined; offices: OfficeBalance[] };

export type CloseFlow = {
  menu: Pick<MenuSurface, 'select' | 'input' | 'typed' | 'wait'>;
  today: string;
  read: (day: string) => Promise<CloseRead>;
  close: (body: ClosePeriodRequest) => Promise<PeriodClosedPayload>;
  officeName: (officeId: string) => string;
  newKey: () => string;
};

export type ReopenFlow = {
  menu: Pick<MenuSurface, 'input' | 'typed' | 'select'>;
  today: string;
  reopen: (body: ReopenPeriodRequest) => Promise<PeriodClosedPayload>;
  newKey: () => string;
};

export type CloseFollowUp = typeof UNAPPLIED_REPORT | typeof UNBILLED_REPORT | 'deposit';

export type CloseResult = { closed: string } | { opens: CloseFollowUp };

export type DepositSent = { kind: DepositKindPayload; amount_cents: number; undeposited_cents: number };

export function collectedToday(sheet: DaySheetPayload): string {
  const lines = sheet.collections.lines.map((line) => `${tenderLabel(line.tender)} ${formatCents(line.cents)}`);
  const collected = lines.length === 0 ? NOTHING_COLLECTED : `Collected ${lines.join(', ')}`;
  return `${collected} · Undeposited ${formatCents(sheet.undeposited_cents)}`;
}

export function depositSummary(cents: number, undepositedCents: number, reason: string | null, kind: DepositKindPayload = 'bank'): string {
  const words = DEPOSIT_WORDS[kind];
  const base = `${words.summary} ${formatCents(cents)}`;
  if (cents === undepositedCents) return base;
  const direction = cents < undepositedCents ? 'less' : 'more';
  return `${base} · ${formatCents(Math.abs(undepositedCents - cents))} ${direction} than ${words.against} · ${reason ?? ''}`;
}

export function undepositedOf(sheet: DaySheetPayload, kind: DepositKindPayload): number {
  return kind === 'card' ? sheet.card_undeposited_cents : sheet.bank_undeposited_cents;
}

export function balancesLine(balances: readonly OfficeBalance[]): string {
  return balances.map((entry) => `${entry.office} ${entry.undepositedCents === null ? NOT_SHOWN : formatCents(entry.undepositedCents)}`).join(', ');
}

export function closeOverview(closedThrough: string | null | undefined, today: string, balances: readonly OfficeBalance[]): string {
  const rest = `Office day ${shortDate(today)} · Undeposited ${balancesLine(balances)}`;
  if (closedThrough === undefined) return rest;
  const closed = closedThrough === null ? NOT_CLOSED_YET : `closed through ${shortDate(closedThrough)}`;
  return `Books ${closed} · ${rest}`;
}

export function closeConfirmPrompt(through: string, balances: readonly OfficeBalance[]): string {
  return `Undeposited as of ${shortDate(through)}: ${balancesLine(balances)}`;
}

export function closeSummary(through: string): string {
  return `Close the books through ${shortDate(through)}? Nothing can be posted on or before it.`;
}

export function depositPosted(amountCents: number, kind: DepositKindPayload = 'bank'): string {
  return `${DEPOSIT_WORDS[kind].posted} ${formatCents(amountCents)}`;
}

export function booksClosed(through: string): string {
  return `Closed the books through ${shortDate(through)}`;
}

async function pickDepositKind(flow: DepositFlow): Promise<DepositKindPayload> {
  const kinds: DepositKindPayload[] = ['bank', 'card'];
  const options = kinds.map((kind) => ({
    id: kind,
    label: DEPOSIT_WORDS[kind].label,
    key: DEPOSIT_WORDS[kind].key,
    glyph: 'check',
    description: `Undeposited ${formatCents(undepositedOf(flow.sheet, kind))}`,
  }));
  const picked = await flow.menu.select(options, { prompt: collectedToday(flow.sheet) });
  const kind = kinds.find((candidate) => candidate === picked);
  if (kind === undefined) throw new MenuCancel();
  return kind;
}

export async function runDeposit(flow: DepositFlow): Promise<DepositSent> {
  await Promise.resolve();
  const kind = await pickDepositKind(flow);
  const words = DEPOSIT_WORDS[kind];
  const undeposited = undepositedOf(flow.sheet, kind);
  const typed = await flow.menu.typed(words.amount, { kind: 'money', optional: true, blankHint: `Press Enter for ${formatCents(undeposited)}.` });
  const cents = typed === null || typed === '' ? undeposited : Number(typed);
  if (cents <= 0) throw new DayEndRefused(AMOUNT_ABOVE_ZERO);
  const reason = cents === undeposited ? null : (await flow.menu.input(PROMPT_REASON)).trim();
  if (reason === '') throw new DayEndRefused(words.reasonRequired);
  const summary = depositSummary(cents, undeposited, reason, kind);
  await confirmWith(flow, { id: POST, label: kind === 'card' ? 'Record card settlement' : 'Post deposit', glyph: 'check' }, summary);
  await flow.deposit({ idempotency_key: flow.newKey(), office_id: flow.sheet.office_id, kind, amount_cents: cents, reason });
  return { kind, amount_cents: cents, undeposited_cents: undeposited };
}

function blockersOf(error: unknown): readonly CloseBlockerPayload[] | null {
  if (!(error instanceof ApiError) || error.code !== CLOSE_BLOCKED) return null;
  return 'blockers' in error.body ? error.body.blockers : null;
}

function plural(count: number, one: string, many: string): string {
  return count === 1 ? one : many;
}

function totalOf(blockers: readonly CloseBlockerPayload[], kind: string): { count: number; cents: number } {
  const own = blockers.filter((blocker) => blocker.kind === kind);
  return { count: own.reduce((sum, blocker) => sum + blocker.count, 0), cents: own.reduce((sum, blocker) => sum + blocker.cents, 0) };
}

export function notClosedTitle(through: string): string {
  return `Not closed. Outstanding through ${shortDate(through)}`;
}

export function unappliedRow(count: number, cents: number): string {
  return `${count} payer ${plural(count, 'payment', 'payments')}, ${formatCents(cents)} unapplied`;
}

export function unbilledRow(count: number): string {
  return `${count} completed ${plural(count, 'procedure', 'procedures')} never billed`;
}

export function differenceRow(parts: readonly string[]): string {
  return `${parts.join(', ')} not explained`;
}

export function overrideConfirm(through: string, items: number): string {
  return `Close the books through ${shortDate(through)} with ${items} ${plural(items, 'item', 'items')} outstanding? Your name and reason are recorded.`;
}

function blockerOptions(flow: CloseFlow, blockers: readonly CloseBlockerPayload[]): SelectOption[] {
  const options: SelectOption[] = [];
  const unapplied = totalOf(blockers, UNAPPLIED_KIND);
  if (unapplied.count > 0) options.push({ id: UNAPPLIED_KIND, key: 'm', glyph: 'rows', label: unappliedRow(unapplied.count, unapplied.cents) });
  const unbilled = totalOf(blockers, UNBILLED_KIND);
  if (unbilled.count > 0) {
    options.push({ id: UNBILLED_KIND, key: 'b', glyph: 'rows', label: unbilledRow(unbilled.count), description: formatCents(unbilled.cents) });
  }
  const differences = blockers
    .filter((blocker) => blocker.kind === DIFFERENCE_KIND)
    .map((blocker) => `${flow.officeName(blocker.office_id)} ${blocker.deposit_kind ?? 'bank'} ${formatCents(blocker.cents)}`);
  if (differences.length > 0) options.push({ id: DIFFERENCE_KIND, key: 'd', glyph: 'check', label: differenceRow(differences) });
  options.push({ id: OVERRIDE, key: 'o', glyph: 'lock', label: 'Close anyway…' });
  return options;
}

async function closeAnyway(flow: CloseFlow, through: string, items: number): Promise<CloseResult> {
  const reason = (await flow.menu.input(PROMPT_OVERRIDE_REASON)).trim();
  await confirmWith(flow, { id: POST, label: 'Close anyway', glyph: 'check' }, overrideConfirm(through, items));
  await flow.close({ idempotency_key: flow.newKey(), through, override_reason: reason });
  return { closed: through };
}

async function resolveBlocked(flow: CloseFlow, through: string, blockers: readonly CloseBlockerPayload[]): Promise<CloseResult> {
  const picked = await flow.menu.select(blockerOptions(flow, blockers), { prompt: notClosedTitle(through) });
  if (picked === UNAPPLIED_KIND) return { opens: UNAPPLIED_REPORT };
  if (picked === UNBILLED_KIND) return { opens: UNBILLED_REPORT };
  if (picked === DIFFERENCE_KIND) return { opens: 'deposit' };
  if (picked === OVERRIDE) return closeAnyway(flow, through, blockers.reduce((sum, blocker) => sum + blocker.count, 0));
  throw new MenuCancel();
}

export async function runClosePeriod(flow: CloseFlow): Promise<CloseResult> {
  await Promise.resolve();
  const todays = await flow.menu.wait(flow.read(flow.today));
  await confirmWith(flow, { id: CONTINUE, label: 'Close the books', glyph: 'check' }, closeOverview(todays.closedThrough, flow.today, todays.offices));
  const typed = await flow.menu.typed(PROMPT_THROUGH, { kind: 'date', today: flow.today, optional: true, blankHint: `Press Enter for ${shortDate(flow.today)}.` });
  const through = typed === null || typed === '' ? flow.today : typed;
  const asOfThrough = through === flow.today ? todays : await flow.menu.wait(flow.read(through));
  await confirmWith(flow, { id: POST, label: closeSummary(through), glyph: 'check' }, closeConfirmPrompt(through, asOfThrough.offices));
  try {
    await flow.close({ idempotency_key: flow.newKey(), through });
    return { closed: through };
  } catch (error) {
    const blockers = blockersOf(error);
    if (blockers === null) throw error;
    return resolveBlocked(flow, through, blockers);
  }
}

export function monthDay(date: string): string {
  const [year, month, day] = date.split('-').map(Number);
  return new Intl.DateTimeFormat('en-US', { timeZone: 'UTC', month: 'short', day: 'numeric' }).format(new Date(Date.UTC(year, month - 1, day)));
}

export function reopenSummary(through: string): string {
  return `Reopen the books after ${shortDate(through)}? ${monthDay(shiftDate(through, 1))} opens for posting. A correction to an earlier day is still posted today.`;
}

export function booksReopened(through: string): string {
  return `Reopened the books. Closed through ${shortDate(through)}`;
}

export async function runReopen(flow: ReopenFlow): Promise<string> {
  await Promise.resolve();
  const through = await flow.menu.typed(PROMPT_REOPEN_THROUGH, { kind: 'date', today: flow.today });
  if (through === null) throw new MenuCancel();
  const reason = (await flow.menu.input(PROMPT_REOPEN_REASON)).trim();
  await confirmWith(flow, { id: POST, label: 'Reopen the books', glyph: 'check' }, reopenSummary(through));
  await flow.reopen({ idempotency_key: flow.newKey(), through, reason });
  return through;
}
