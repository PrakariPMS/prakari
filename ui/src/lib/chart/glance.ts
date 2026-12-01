import type { ChartSummaryPayload, SummaryCoveragePayload, SummaryMoneyPayload, SummaryPlanItemPayload } from '../api/types.ts';
import { clock, meridiem } from '../time.ts';
import { dollars, recallDay } from './banner.ts';
import { itemState } from './planCard.ts';

export const GLANCE_TITLE = 'At a glance';
export const NONE_BOOKED = 'None booked';
export const BOOK_LABEL = 'Book';
export const ANNUAL_MAX_LABEL = 'Annual max';

const SCHEDULE_BOOK = 'schedule.book';
const PART = ' \u00B7 ';

export type GlanceFigureKey = 'balance' | 'annual-max' | 'unaccepted' | 'next-visit';

export type GlanceFigure = {
  key: GlanceFigureKey;
  label: string;
  value: string;
  detail: string;
  title?: string;
  quiet: boolean;
};

export type GlanceRecall = { text: string; title: string; warning: boolean };

export type GlanceModel = {
  figures: readonly [GlanceFigure, GlanceFigure, GlanceFigure, GlanceFigure];
  recall: GlanceRecall | null;
  book: boolean;
};

function blank(key: GlanceFigureKey, label: string): GlanceFigure {
  return { key, label, value: '', detail: '', quiet: false };
}

export function glanceRecall(due: string | null, today: string): GlanceRecall | null {
  if (due === null) return null;
  return { text: `Recall ${recallDay(due, today)}`, title: `Recall due ${due}`, warning: due <= today };
}

function owedPart(label: string, cents: number): string {
  return cents > 0 ? `${label} ${dollars(cents)}` : '';
}

function balanceFigure(money: SummaryMoneyPayload | null): GlanceFigure {
  if (money === null) return blank('balance', 'Balance');
  const parts = [
    owedPart('due', money.patient_due_cents),
    owedPart('ins. estimate', money.insurance_estimate_cents),
    owedPart('awaiting ins.', money.insurance_pending_cents),
    owedPart('write-off estimate', money.write_off_estimate_cents),
    owedPart('write-off pending', money.write_off_pending_cents),
  ].filter((part) => part !== '');
  const title = [
    `Balance ${dollars(money.balance_cents)}`,
    `due ${dollars(money.patient_due_cents)}`,
    owedPart('ins. estimate', money.insurance_estimate_cents),
    `ins. pending ${dollars(money.insurance_pending_cents)}`,
    owedPart('write-off estimate', money.write_off_estimate_cents),
    owedPart('write-off pending', money.write_off_pending_cents),
  ].filter((part) => part !== '');
  return {
    key: 'balance',
    label: 'Balance',
    value: dollars(money.balance_cents),
    detail: parts.join(PART),
    title: title.join(PART),
    quiet: false,
  };
}

function carrierPlanName(coverage: SummaryCoveragePayload): string {
  return coverage.plan_name.startsWith(coverage.carrier) ? coverage.plan_name : `${coverage.carrier} ${coverage.plan_name}`;
}

function maxClause(coverage: SummaryCoveragePayload): string[] {
  if (coverage.annual_max_kind === 'amount' && coverage.annual_max_cents !== null) return [`max ${dollars(coverage.annual_max_cents)}/yr`];
  return coverage.annual_max_kind === 'unlimited' ? ['no annual max'] : [];
}

function coverageLine(coverage: SummaryCoveragePayload, ordinal: boolean): string {
  return [carrierPlanName(coverage), ...(ordinal ? [coverage.ordinal] : []), ...maxClause(coverage)].join(PART);
}

function maxValue(coverage: SummaryCoveragePayload): string {
  if (coverage.annual_max_kind === 'unlimited') return 'No annual max';
  if (coverage.annual_max_kind === 'amount' && coverage.annual_max_cents !== null) return dollars(coverage.annual_max_cents);
  return '';
}

function annualMaxFigure(rows: readonly SummaryCoveragePayload[]): GlanceFigure {
  const primary = rows.find((row) => row.ordinal === 'primary') ?? rows[0] ?? null;
  if (primary === null) return blank('annual-max', ANNUAL_MAX_LABEL);
  return {
    key: 'annual-max',
    label: ANNUAL_MAX_LABEL,
    value: maxValue(primary),
    detail: carrierPlanName(primary),
    title: rows.map((row) => coverageLine(row, rows.length > 1)).join('; '),
    quiet: false,
  };
}

function unacceptedItems(items: readonly SummaryPlanItemPayload[]): number {
  return items.filter((item) => {
    const state = itemState(item);
    return state === 'planned' || state === 'declined';
  }).length;
}

function unacceptedFigure(plan: ChartSummaryPayload['plan']): GlanceFigure {
  if (plan === null) return blank('unaccepted', 'Unaccepted');
  const count = unacceptedItems(plan.items);
  return {
    key: 'unaccepted',
    label: 'Unaccepted',
    value: dollars(plan.unaccepted_cents),
    detail: `${count} plan ${count === 1 ? 'item' : 'items'}`,
    quiet: false,
  };
}

function clockText(local: string): string {
  const minutes = Number(local.slice(11, 13)) * 60 + Number(local.slice(14, 16));
  return `${clock(minutes)} ${meridiem(minutes)}`;
}

function nextVisitFigure(
  summary: ChartSummaryPayload | null,
  held: readonly string[],
  today: string,
): { figure: GlanceFigure; book: boolean } {
  if (summary === null || summary.next_visit_withheld) return { figure: blank('next-visit', 'Next visit'), book: false };
  const visit = summary.next_visit;
  if (visit === null) {
    return {
      figure: { key: 'next-visit', label: 'Next visit', value: NONE_BOOKED, detail: '', quiet: true },
      book: held.includes(SCHEDULE_BOOK),
    };
  }
  return {
    figure: {
      key: 'next-visit',
      label: 'Next visit',
      value: `${recallDay(visit.date, today)}${PART}${clockText(visit.starts_local)}`,
      detail: '',
      quiet: false,
    },
    book: false,
  };
}

export function atAGlance(summary: ChartSummaryPayload | null, held: readonly string[], today: string): GlanceModel {
  const next = nextVisitFigure(summary, held, today);
  return {
    figures: [
      balanceFigure(summary?.money ?? null),
      annualMaxFigure(summary?.coverage ?? []),
      unacceptedFigure(summary?.plan ?? null),
      next.figure,
    ],
    recall: summary === null ? null : glanceRecall(summary.recall?.due_date ?? null, today),
    book: next.book,
  };
}
