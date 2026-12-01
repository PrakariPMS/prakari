import type { CorrectionKindPayload, DaySheetPayload, OfficePayload } from '../api/types.ts';
import { officeFor } from '../shellState.ts';
import { NO_VALUE, formatCents, tenderLabel } from './ledger.ts';

export class DaySheetRefused extends Error {
  constructor(message: string) {
    super(message);
    this.name = 'DaySheetRefused';
  }
}

export const BOOKS_CLOSED = 'Books closed';
export const BOOKS_OPEN = 'Books open';

const CORRECTION_LABEL: Record<CorrectionKindPayload, string> = {
  charge: 'Reversal',
  payment: 'Payment void',
  credit_return: 'Credit return',
  deposit: 'Reversal',
  other: 'Reversal',
};

export type SheetLine = {
  id: string;
  label: string;
  count: string;
  detail: string;
  amount: string;
};

export type SheetBlockId = 'production' | 'adjustments' | 'collections' | 'refunds' | 'deposits' | 'corrections';

export type SheetBlock = {
  id: SheetBlockId;
  title: string;
  lines: SheetLine[];
  total: string;
};

export type SheetSummary = {
  net: string;
  undeposited: string;
  undepositedBank: string;
  undepositedCard: string;
  closed: string;
};

function sentence(code: string): string {
  const words = code.replaceAll('_', ' ');
  return words.charAt(0).toUpperCase() + words.slice(1);
}

function counted(id: string, label: string, count: number, cents: number): SheetLine {
  return { id, label, count: String(count), detail: '', amount: formatCents(cents) };
}

function depositDetail(undepositedCents: number, reason: string | null): string {
  const base = `Undeposited then ${formatCents(undepositedCents)}`;
  return reason === null || reason === '' ? base : `${base} · ${reason}`;
}

export function daySheetBlocks(sheet: DaySheetPayload): SheetBlock[] {
  return [
    {
      id: 'production',
      title: 'Production',
      lines: sheet.production.lines.map((line, index) => counted(String(index), line.provider, line.count, line.cents)),
      total: formatCents(sheet.production.total_cents),
    },
    {
      id: 'adjustments',
      title: 'Adjustments',
      lines: sheet.adjustments.lines.map((line) => counted(line.account_role, sentence(line.account_role), line.count, line.cents)),
      total: formatCents(sheet.adjustments.total_cents),
    },
    {
      id: 'collections',
      title: 'Collections by tender',
      lines: sheet.collections.lines.map((line) => counted(line.tender, tenderLabel(line.tender), line.count, line.cents)),
      total: formatCents(sheet.collections.total_cents),
    },
    {
      id: 'refunds',
      title: 'Refunds by tender',
      lines: sheet.refunds.lines.map((line) => counted(line.tender, tenderLabel(line.tender), line.count, line.cents)),
      total: formatCents(sheet.refunds.total_cents),
    },
    {
      id: 'deposits',
      title: 'Deposits',
      lines: sheet.deposits.lines.map((line) => ({
        id: line.entry_id,
        label: 'Deposit',
        count: NO_VALUE,
        detail: depositDetail(line.undeposited_cents, line.reason),
        amount: formatCents(line.cents),
      })),
      total: formatCents(sheet.deposits.total_cents),
    },
    {
      id: 'corrections',
      title: 'Corrections',
      lines: sheet.corrections.lines.map((line) => ({
        id: line.entry_id,
        label: CORRECTION_LABEL[line.kind],
        count: NO_VALUE,
        detail: '',
        amount: formatCents(line.cents),
      })),
      total: formatCents(sheet.corrections.total_cents),
    },
  ];
}

export function daySheetSummary(sheet: DaySheetPayload): SheetSummary {
  return {
    net: formatCents(sheet.net_production_cents),
    undeposited: formatCents(sheet.undeposited_cents),
    undepositedBank: formatCents(sheet.bank_undeposited_cents),
    undepositedCard: formatCents(sheet.card_undeposited_cents),
    closed: sheet.closed ? BOOKS_CLOSED : BOOKS_OPEN,
  };
}

export function daySheetOffice(offices: readonly OfficePayload[], officeId: string | null): OfficePayload {
  const office = officeFor(offices, officeId);
  if (office === undefined) {
    throw new DaySheetRefused('The current office is not available; choose an office on the day book.');
  }
  return office;
}
